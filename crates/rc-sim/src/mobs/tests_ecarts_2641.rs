//! Small rules of the creatures and projectiles that 26.4.1 changed. The world tests require the
//! test world (`RUSTCRAFT_SOLO_WORLD`, zone 200..231).

use rc_client::{EntityEvent, Event};
use rc_packets::play::SoundRef;
use rc_proto::nbt::Nbt;

use super::end::phases::Phase;
use super::mob::{Ent, Mob, Passenger};
use super::species::Kind;
use crate::blocks::probe::Probe;
use crate::commands::ents::E;
use crate::player::Stack;
use crate::projectiles::physics::{EntityHit, Target};
use crate::projectiles::{PKind, Proj};
use crate::server::Server;

fn world(tag: &str) -> Option<Probe> {
    let (world, data) = (crate::tests::test_world()?, rc_testdata::version_data()?);
    let dir = super::tests::prep(&world, tag, 0, "normal", &[]);
    let mut p = Probe::open(&dir, std::sync::Arc::new(data));
    p.run(
        "fill 200 -60 200 231 -60 231 minecraft:stone\nfill 200 -59 200 231 -45 231 minecraft:air\n\
         player 216.5 -59 202.5 0 0\n",
    );
    p.s.game_mode = 0;
    p.s.loaded = true;
    crate::nbtio::set(&mut p.s.rules, "minecraft:spawn_mobs", Nbt::Byte(0));
    Some(p)
}

fn stack(id: &str) -> Stack {
    Stack { id: id.into(), count: 1, components: None }
}

fn thing(kind: PKind, pos: [f64; 3]) -> Proj {
    Proj::new(kind, 900_641, pos, stack("minecraft:snowball"))
}

fn cmd(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    assert!(p.s.perform(src, c).0, "command refused: {c}");
}

fn rule_off(p: &mut Probe, name: &str) {
    crate::nbtio::set(&mut p.s.rules, name, Nbt::Byte(0));
}

/// A mob at `pos`, out of the list.
fn mob(p: &mut Probe, k: Kind, pos: [f64; 3]) -> Mob {
    p.s.new_mob(k, pos, 0.0)
}

fn level_events(p: &Probe) -> Vec<i32> {
    let kind = |e| if let Event::LevelEvent { kind, .. } = e { Some(kind) } else { None };
    p.take_events().into_iter().filter_map(kind).collect()
}

/// A perched dragon no longer minds anything thrown (tag `cannot_hurt_perching_ender_dragon`);
/// flying, it does.
#[test]
fn a_perched_dragon_ignores_what_is_thrown() {
    let Some(mut p) = world("2641-perched") else { return };
    for ty in ["minecraft:arrow", "minecraft:trident", "minecraft:wind_charge", "minecraft:thrown"] {
        for (phase, hurt) in [(Phase::SittingScanning, false), (Phase::HoldingPattern, true)] {
            let mut m = mob(&mut p, Kind::EnderDragon, [216.5, -40.0, 216.5]);
            m.end.dragon.as_mut().expect("dragon").set_phase(phase);
            let before = m.health;
            p.s.mob_hurt(&mut m, ty, 10.0, Some(Ent::Player), None);
            assert_eq!(m.health < before, hurt, "{ty}, {phase:?}");
        }
    }
}

/// The armor of a wither at half health stops ice balls; above, one takes 2 points, 12 % less for its
/// armor.
#[test]
fn the_armor_of_a_wither_stops_ice_balls() {
    let Some(mut p) = world("2641-wither") else { return };
    for (health, left) in [(151.0, 149.24), (150.0, 150.0)] {
        let mut m = mob(&mut p, Kind::Wither, [216.5, -59.0, 216.5]);
        m.health = health;
        let id = m.id;
        p.s.add_mob(m);
        let (from, ball) = ([216.5, -57.5, 212.5], stack("minecraft:ice_ball"));
        p.s.throw_ball(PKind::IceBall, ball, 0, from, [0.0, 0.0, 1.0], (1.5, 0.0));
        for _ in 0..10 {
            p.s.proj_visit(0);
        }
        assert_eq!(p.s.mob_ref(id).expect("wither").health, left, "at {health}");
        p.s.proj.list.clear();
        let i = p.s.mob_index(id).expect("wither");
        let _ = p.s.mobs.list.take(i);
        p.s.mobs.drop_empty_slots();
    }
}

/// A diving phantom that touches its target goes back up, but bites only what it sees.
#[test]
fn a_phantom_bites_only_what_it_sees() {
    let Some(mut p) = world("2641-phantom") else { return };
    p.s.pos = [216.9, -59.0, 202.5];
    for (wall, bites) in [(false, true), (true, false)] {
        if wall {
            p.run("fill 217 -59 201 217 -56 203 minecraft:glass_pane\nfill 217 -59 201 217 -56 203 minecraft:stone\n");
        }
        let mut m = mob(&mut p, Kind::Phantom, [217.8, -58.0, 202.5]);
        (m.target, m.x.swoop) = (Some(Ent::Player), true);
        let _ = p.take_events();
        p.s.phantom_sweep_tick(&mut m);
        assert!(!m.x.swoop, "back up, wall {wall}");
        assert_eq!(level_events(&p).contains(&1039), bites, "wall {wall}");
    }
}

/// Lightning leaves a waxed copper golem as it is.
#[test]
fn lightning_leaves_a_waxed_golem() {
    let Some(mut p) = world("2641-golem") else { return };
    for (next, stage) in [(-1, 1), (-2, 2)] {
        let mut m = mob(&mut p, Kind::CopperGolem, [216.5, -59.0, 216.5]);
        (m.golem.weather, m.golem.next_weather) = (2, next);
        super::golems::copper::thunder_hit(&mut m, 7);
        assert_eq!((m.golem.weather, m.golem.next_weather), (stage, next), "next {next}");
    }
}

/// More than 30 blocks above the top of the world, what flies by itself is gone, exploding if it
/// explodes.
#[test]
fn what_flies_too_high_is_gone() {
    let Some(mut p) = world("2641-high") else { return };
    for (kind, blasts) in [(PKind::LargeFireball, 1), (PKind::WitherSkull, 1), (PKind::SmallFireball, 0)] {
        let mut q = thing(kind, [216.5, 349.9, 216.5]);
        assert!(!p.s.proj_gone_too_high(&mut q) && !q.removed, "{kind:?} at the limit");
        let mut q = thing(kind, [216.5, 350.1, 216.5]);
        let _ = p.take_events();
        assert!(p.s.proj_gone_too_high(&mut q) && q.removed, "{kind:?}");
        let heard = p.take_events().iter().filter(|e| matches!(e, Event::Explode(_))).count();
        // Nobody is close enough to be told of a blast up there.
        p.s.pos = [216.5, 340.0, 216.5];
        let mut q = thing(kind, [216.5, 350.1, 216.5]);
        assert!(p.s.proj_gone_too_high(&mut q));
        let near = p.take_events().iter().filter(|e| matches!(e, Event::Explode(_))).count();
        assert_eq!((heard, near), (0, blasts), "{kind:?}");
        p.s.pos = [216.5, -59.0, 202.5];
    }
}

/// A sulfur cube that swallowed something cold freezes the still water around its feet, once it
/// stands on the ground.
#[test]
fn a_cold_cube_freezes_the_water_around_it() {
    let Some(mut p) = world("2641-cold-cube") else { return };
    p.run(
        "fill 210 -61 210 222 -61 222 minecraft:stone\nfill 210 -60 210 222 -60 222 minecraft:water\n\
         setblock 216 -60 216 minecraft:stone\nsetblock 217 -60 216 minecraft:water[level=1]\n",
    );
    let mut m = mob(&mut p, Kind::SulfurCube, [216.5, -59.0, 216.5]);
    m.equipment[super::cubes::BODY] = Some(stack("minecraft:blue_ice"));
    m.on_ground = false;
    p.s.cube_item_location(&mut m, None);
    assert_eq!(p.s.bname([215, -60, 216]), "minecraft:water", "in the air");
    m.on_ground = true;
    m.worn = Default::default();
    p.s.cube_item_location(&mut m, None);
    assert_eq!(p.s.bname([215, -60, 216]), "minecraft:frosted_ice");
    assert_eq!(p.s.bname([216, -60, 218]), "minecraft:frosted_ice");
    assert_eq!(p.s.bname([217, -60, 216]), "minecraft:water", "not a source");
    assert_eq!(p.s.bname([212, -60, 216]), "minecraft:water", "too far");
}

/// What a mob shoots breaks blocks like the rest of what it does: under `mob_griefing`.
#[test]
fn arrows_of_mobs_break_blocks_under_mob_griefing() {
    let Some(mut p) = world("2641-griefing") else { return };
    let m = mob(&mut p, Kind::Skeleton, [216.5, -59.0, 216.5]);
    let uuid = m.uuid;
    p.s.add_mob(m);
    let mut arrow = thing(PKind::Arrow, [216.5, -57.0, 214.5]);
    arrow.owner = Some(uuid);
    let at = [216, -59, 214];
    assert!(p.s.proj_may_break(&arrow, true, at));
    rule_off(&mut p, "minecraft:mob_griefing");
    assert!(!p.s.proj_may_break(&arrow, true, at));
    arrow.owner = Some(p.s.uuid);
    assert!(p.s.proj_may_break(&arrow, true, at), "a player's");
    p.s.game_mode = 2;
    assert!(!p.s.proj_may_break(&arrow, true, at), "a player's in adventure");
}

/// A dragon fireball leaves its cloud even when it hits the one who threw it.
#[test]
fn a_dragon_fireball_bursts_on_its_thrower() {
    let Some(mut p) = world("2641-breath") else { return };
    let mut q = thing(PKind::DragonFireball, [216.5, -58.0, 202.5]);
    q.owner = Some(p.s.uuid);
    p.s.dragon_fireball_impact(&mut q);
    assert!(q.removed);
    assert_eq!(p.s.proj.clouds.len(), 1);
}

/// An explosion pushes neither a passenger, nor on the server a mount its player steers: that
/// player is told, and moves it.
#[test]
fn an_explosion_tells_the_pilot() {
    let Some(mut p) = world("2641-blast-mount") else { return };
    let push = [0.5, 0.25, 0.0];
    let me = p.s.player_id;
    let mut horse = mob(&mut p, Kind::Horse, [216.5, -59.0, 216.5]);
    let _ = p.take_events();
    p.s.blast_pushes_mob(&mut horse, push);
    assert_eq!(horse.vel, push, "nobody on it");
    horse.vel = [0.0; 3];
    horse.equipment[super::mounts::SADDLE] = Some(stack("minecraft:saddle"));
    horse.mount.passengers = vec![Passenger::Player(me)];
    p.s.blast_pushes_mob(&mut horse, push);
    assert_eq!(horse.vel, [0.0; 3], "steered");
    let told: Vec<_> = p
        .take_events()
        .into_iter()
        .filter_map(|e| if let Event::Entity(EntityEvent::Push { id, .. }) = e { Some(id) } else { None })
        .collect();
    assert_eq!(told, [horse.id]);

    let mut rider = mob(&mut p, Kind::Zombie, [216.5, -58.0, 216.5]);
    rider.mount.vehicle = Some(horse.id);
    p.s.blast_pushes_mob(&mut rider, push);
    assert_eq!(rider.vel, [0.0; 3], "a passenger");
}

/// `rotate` holds for the coming tick: the mob walks on without turning towards where it goes, and
/// turns again the tick after.
#[test]
fn a_mob_turned_by_command_keeps_its_yaw_for_a_tick() {
    let Some(mut p) = world("2641-rotate") else { return };
    let m = mob(&mut p, Kind::Cow, [216.5, -59.0, 216.5]);
    let id = m.id;
    p.s.add_mob(m);
    p.s.command_rotate(E::Mob(id), [90.0, 0.0], [false, false]);
    let i = p.s.mob_index(id).expect("cow");
    let mut yaws = Vec::new();
    for _ in 0..2 {
        let mut m = p.s.mobs.list.take(i).expect("cow");
        // Asked every tick to walk towards +z (yaw 0).
        m.goals.goals.clear();
        m.move_ctl.op = super::mob::MoveOp::MoveTo;
        (m.move_ctl.wanted, m.move_ctl.speed_mod) = ([216.5, -59.0, 226.5], 1.0);
        p.s.tick_mob(&mut m);
        yaws.push(m.yaw);
        p.s.mobs.list.put(i, m);
    }
    assert_eq!(yaws, [90.0, 0.0]);
}

/// The hiss of what the water puts out is heard once a second at most for one entity, never from
/// a silent one.
#[test]
fn a_hiss_waits_twenty_ticks() {
    let Some(mut p) = world("2641-hiss") else { return };
    let now = p.s.time;
    assert!(!p.s.may_hiss(4, true), "silent");
    assert!(!p.s.may_hiss(4, false), "the hiss nobody heard counts");
    assert!(p.s.may_hiss(5, false));
    p.s.time = now + 19;
    assert!(!p.s.may_hiss(5, false), "too soon");
    assert!(p.s.may_hiss(6, false), "another one");
    p.s.time = now + 20;
    assert!(p.s.may_hiss(5, false));
}

/// A silent creeper explodes without a sound.
#[test]
fn a_silent_creeper_explodes_in_silence() {
    let Some(mut p) = world("2641-silent-blast") else { return };
    let mut m = mob(&mut p, Kind::Creeper, [216.5, -59.0, 212.5]);
    let mut heard = Vec::new();
    for silent in [false, true] {
        m.x.silent = silent;
        let _ = p.take_events();
        p.s.mob_explode(&m, m.pos(), 1.0);
        heard.extend(p.take_events().into_iter().filter_map(|e| match e {
            Event::Explode(x) => Some(x.sound.is_some()),
            _ => None,
        }));
    }
    assert_eq!(heard, [true, false]);
}

/// Shears take a saddle off a back, not out of the paws of a fox that holds it, and nothing off a
/// villager or a wandering trader.
#[test]
fn shears_take_what_is_worn_not_what_is_held() {
    let Some(mut p) = world("2641-shears") else { return };
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(stack("minecraft:shears"));
    let cases = [
        (Kind::Fox, 0, false),
        (Kind::Zombie, 1, false),
        (Kind::Pig, 7, true),
        (Kind::Villager, 7, false),
        (Kind::WanderingTrader, 7, false),
    ];
    for (kind, worn, sheared) in cases {
        let mut m = mob(&mut p, kind, [216.5, -59.0, 206.5]);
        m.equipment[worn] = Some(stack("minecraft:saddle"));
        assert_eq!(p.s.shear_equipment(&mut m, slot), sheared, "{kind:?}");
        assert_eq!(m.equipment[worn].is_none(), sheared, "{kind:?}");
    }
}

/// An arrow or a trident that a seated dragon stops burns for a second; a flying one lights neither.
#[test]
fn a_seated_dragon_lights_the_trident_it_stops() {
    let Some(mut p) = world("2641-dragon-trident") else { return };
    for (phase, fire) in [(Phase::SittingScanning, 20), (Phase::HoldingPattern, 0)] {
        let mut d = mob(&mut p, Kind::EnderDragon, [216.5, -40.0, 216.5]);
        d.end.dragon.as_mut().expect("dragon").set_phase(phase);
        let id = d.id;
        p.s.add_mob(d);
        for (kind, item) in [(PKind::Trident, "minecraft:trident"), (PKind::Arrow, "minecraft:arrow")] {
            let mut thrown = Proj::new(kind, 900_642, [216.5, -39.0, 214.0], stack(item));
            thrown.vel = [0.0, 0.0, 1.0];
            let hit = EntityHit { ent: Target::Part(id, 0), loc: [216.5, -39.0, 215.0] };
            p.s.proj_hit_entity(&mut thrown, hit);
            assert_eq!(thrown.fire, fire, "{kind:?}, {phase:?}");
        }
        let i = p.s.mob_index(id).expect("dragon");
        let _ = p.s.mobs.list.take(i);
        p.s.mobs.drop_empty_slots();
    }
}

/// A wandering trader clicked with a villager's spawn egg opens its trades, like with anything else.
#[test]
fn a_villager_egg_opens_the_trades_of_the_trader() {
    let Some(mut p) = world("2641-trader-egg") else { return };
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(stack("minecraft:villager_spawn_egg"));
    let m = mob(&mut p, Kind::WanderingTrader, [216.5, -59.0, 204.5]);
    let id = m.id;
    p.s.add_mob(m);
    assert!(p.s.player_interact(id, 0), "click refused");
    assert!(p.s.life.menu.as_ref().is_some_and(|m| m.merchant.is_some()), "no trades");
    assert!(p.s.slots[slot].is_some(), "egg spent");
}

/// A snowball that hurts nobody still lands on a player: it pushes, and a raised shield parries it
/// whole. An egg does neither.
#[test]
fn a_snowball_pushes_a_player_unless_parried() {
    let Some(mut p) = world("2641-snowball") else { return };
    let mut throw = |kind, shield: bool| {
        p.s.life.vit.cooldown = 0;
        p.s.mobs.player_vel = [0.0; 3];
        // In the off hand, raised for long, towards +z.
        p.s.slots[45] = shield.then(|| stack("minecraft:shield"));
        p.s.life.vit.using = shield.then_some((1, 71_000));
        p.s.yaw = 0.0;
        let mut ball = p.s.test_proj(kind);
        ball.pos = [216.5, -58.0, 204.5];
        let hurt = p.s.proj_damage(&ball, Ent::Player, "minecraft:thrown", 0.0, None, (0.0, 1.0));
        assert_eq!(p.s.life.vit.health, 20.0);
        (hurt, p.s.mobs.player_vel[2] < -0.1)
    };
    assert_eq!(throw(PKind::Snowball, false), (true, true));
    assert_eq!(throw(PKind::Snowball, true), (false, false), "parried");
    assert_eq!(throw(PKind::Egg, false), (false, false));
}

/// Without `entity_drops`, what a broken chest minecart held is lost with it.
#[test]
fn a_chest_minecart_drops_nothing_without_entity_drops() {
    let Some(mut p) = world("2641-chest-cart") else { return };
    for (rule, kept) in [(true, 5), (false, 0)] {
        if !rule {
            rule_off(&mut p, "minecraft:entity_drops");
        }
        p.s.life.drops.clear();
        cmd(&mut p, "summon minecraft:chest_minecart 216.5 -59 210.5 {Items:[{Slot:0b,id:\"minecraft:dirt\",count:5}]}");
        let id = p.s.carts.list.iter().flatten().map(|c| c.id).max().expect("cart");
        let (i, mut c) = p.s.cart_take(id).expect("cart");
        p.s.cart_kill(&mut c);
        p.s.cart_put(i, c);
        let dirt: i32 = p.s.life.drops.iter().filter(|d| d.stack.id == "minecraft:dirt").map(|d| d.stack.count).sum();
        assert_eq!(dirt, kept, "entity_drops {rule}");
    }
}

/// Hit, a mount or a boat its player pilots is thrown by that player's client alone: told its new
/// velocity, which the server does not keep.
#[test]
fn a_hit_on_a_piloted_vehicle_goes_to_its_pilot() {
    let Some(mut p) = world("2641-piloted-hit") else { return };
    let me = p.s.player_id;
    let told = |p: &Probe| -> Vec<i32> {
        let id = |e| if let Event::Entity(EntityEvent::Motion { id, .. }) = e { Some(id) } else { None };
        p.take_events().into_iter().filter_map(id).collect()
    };
    let mut horse = mob(&mut p, Kind::Horse, [216.5, -59.0, 204.5]);
    horse.equipment[super::mounts::SADDLE] = Some(stack("minecraft:saddle"));
    horse.mount.passengers = vec![Passenger::Player(me)];
    p.s.mobs.attack_ticker = 100;
    let _ = p.take_events();
    p.s.player_attack_mob(&mut horse);
    assert!(horse.health < horse.max_health());
    assert_eq!((horse.vel, horse.track.sync_velocity), ([0.0; 3], false));
    assert_eq!(told(&p), [horse.id]);

    cmd(&mut p, "summon minecraft:oak_boat 216.5 -59 206.5");
    let id = p.s.carts.list.iter().flatten().map(|c| c.id).max().expect("boat");
    let (i, mut c) = p.s.cart_take(id).expect("boat");
    c.passengers.push(Passenger::Player(me));
    p.s.cart_put(i, c);
    p.s.mobs.attack_ticker = 100;
    let _ = p.take_events();
    p.s.cart_attacked(id);
    let c = p.s.cart_ref(id).expect("still there");
    assert_eq!((c.vel, c.track.sync_velocity), ([0.0; 3], false));
    assert_eq!(told(&p), [id]);
}

fn sounds(p: &Probe) -> Vec<String> {
    let reg = p.s.data.registry("minecraft:sound_event").expect("sounds");
    let name = |e| match e {
        Event::Sound(s) => Some(match s.sound {
            SoundRef::Id(i) => reg.entries.get(i as usize).cloned().unwrap_or_default(),
            SoundRef::Named(n, _) => n,
        }),
        _ => None,
    };
    p.take_events().into_iter().filter_map(name).collect()
}

/// A silent mob keeps quiet when thorns prick it, when it breaks an egg or strikes with a mace; the
/// egg's pitch is then not even drawn.
#[test]
fn a_silent_mob_makes_none_of_these_sounds() {
    let Some(mut p) = world("2641-silent") else { return };
    let at = [216.5, -59.0, 216.5];
    let cell = [216, -59, 216];
    for silent in [false, true] {
        let heard = |p: &Probe, name: &str| {
            let all = sounds(p);
            assert_eq!(all.iter().any(|s| s == name), !silent, "{name}, silent {silent}: {all:?}");
        };
        let mut m = mob(&mut p, Kind::Zombie, at);
        m.x.silent = silent;
        let _ = p.take_events();
        assert!(p.s.mob_hurt(&mut m, "minecraft:thorns", 1.0, None, None));
        heard(&p, "minecraft:enchant.thorns.hit");

        cmd(&mut p, "setblock 216 -59 216 minecraft:turtle_egg");
        let _ = p.take_events();
        let draws = p.s.mobs.rng.clone().next_float();
        p.s.egg_eat(&mut m, cell, true, 61);
        assert_eq!(p.s.mobs.rng.clone().next_float() == draws, silent, "pitch drawn, silent {silent}");
        heard(&p, "minecraft:entity.turtle.egg_break");

        let struck = crate::mace::Struck {
            ent: Ent::Player,
            uuid: 1,
            pos: at,
            bbox: m.bbox(),
            on_ground: false,
            on_pos: [216, -60, 216],
        };
        p.s.mob_smash(&mut m, &struck);
        heard(&p, "minecraft:item.mace.smash_air");
    }
}

/// An effect that has a sound of its own is heard on the mob that catches it, not on one that has it
/// already, nor on a silent one.
#[test]
fn an_effect_is_heard_on_the_mob_that_catches_it() {
    let Some(mut p) = world("2641-effect-sound") else { return };
    let mut m = mob(&mut p, Kind::Zombie, [216.5, -59.0, 216.5]);
    let caught = |m: &mut Mob, id: &str, time: i32| {
        let _ = p.take_events();
        assert!(p.s.add_mob_effect(m, crate::effects::Inst::new(id, time, 0)));
        sounds(&p)
    };
    assert_eq!(caught(&mut m, "minecraft:trial_omen", 100), ["minecraft:event.mob_effect.trial_omen"]);
    assert!(caught(&mut m, "minecraft:trial_omen", 200).is_empty(), "already caught");
    assert!(caught(&mut m, "minecraft:speed", 100).is_empty(), "no sound of its own");
    m.x.silent = true;
    assert!(caught(&mut m, "minecraft:raid_omen", 100).is_empty(), "silent");
}

/// The sounds of a variant may be left out or written in full: without one the mob keeps quiet (and
/// draws no pitch), it does not take the usual sound of its species.
#[test]
fn a_variant_may_leave_a_sound_out() {
    let Some(mut p) = world("2641-variant-sound") else { return };
    p.s.life.pack.insert_test_file(
        "pig_sound_variant/classic",
        r#"{"adult_sounds":{"ambient_sound":{"sound_id":"test:oink"}},"baby_sounds":{}}"#,
    );
    let mut m = mob(&mut p, Kind::Pig, [216.5, -59.0, 216.5]);
    let classic = |e: &String| e == "minecraft:classic";
    m.sound_variant = p.s.regs.entries("minecraft:pig_sound_variant").iter().position(classic).expect("classic") as i32;
    let oink = p.s.variant_sound(&m, "ambient_sound").expect("written in full");
    let _ = p.take_events();
    p.s.make_sound(&mut m, &oink);
    assert_eq!(sounds(&p), ["test:oink"]);
    assert_eq!(p.s.variant_sound(&m, "death_sound").as_deref(), Some(""));
    let _ = p.take_events();
    let draws = m.rng.clone().next_float();
    p.s.make_sound(&mut m, "");
    assert_eq!(m.rng.clone().next_float(), draws, "pitch drawn");
    assert!(sounds(&p).is_empty());
    // A cat never names a step: the block it walks on is heard.
    let cat = mob(&mut p, Kind::Cat, [216.5, -59.0, 216.5]);
    assert_eq!(p.s.variant_sound(&cat, "step_sound"), None);
}

/// In water and lava at once, what flies is slowed by the one that slows the most.
#[test]
fn two_fluids_slow_like_the_thicker_one() {
    let Some(mut p) = world("2641-two-fluids") else { return };
    for (kind, travel) in [
        (Kind::Ghast, super::nether::ghast::travel as fn(&mut Server, &mut Mob)),
        (Kind::Allay, super::brainy::allay::travel),
        (Kind::Phantom, |s, m| s.phantom_travel(m)),
    ] {
        for (water, lava, kept) in [(true, 0.0, 0.8f32), (false, 0.5, 0.5), (true, 0.5, 0.5)] {
            let mut m = mob(&mut p, kind, [216.5, -53.0, 216.5]);
            (m.in_water, m.lava_height, m.vel) = (water, lava, [0.1, 0.0, 0.0]);
            travel(&mut p.s, &mut m);
            assert!((m.vel[0] - 0.1 * f64::from(kept)).abs() < 1.0e-9, "{kind:?} {water} {lava}: {:?}", m.vel);
        }
    }
}

/// Standing in two fluids, a mob swims up in either that is deep enough; a magma cube leaps out of
/// lava alone.
#[test]
fn a_mob_jumps_in_any_fluid_deep_enough() {
    let Some(mut p) = world("2641-jump-fluids") else { return };
    let mut up = |kind, on_ground, water: f64, lava: f64| {
        let mut m = mob(&mut p, kind, [216.5, -59.0, 216.5]);
        (m.jumping, m.on_ground, m.nav.can_float) = (true, on_ground, true);
        (m.in_water, m.water_height, m.lava_height) = (water > 0.0, water, lava);
        p.s.mob_jump(&mut m);
        m.vel[1]
    };
    let swims = f64::from(0.04f32);
    assert_eq!(up(Kind::Pig, true, 0.9, 0.1), swims, "deep water, a film of lava");
    assert_eq!(up(Kind::Pig, true, 0.1, 0.9), swims, "deep lava, a film of water");
    assert!(up(Kind::Pig, true, 0.1, 0.1) > 0.3, "two films: a jump from the ground");
    assert_eq!(up(Kind::Pig, false, 0.1, 0.0), swims, "off the ground, any water");
    let lava_leap = up(Kind::MagmaCube, true, 0.0, 0.9);
    assert!(lava_leap > swims);
    assert_eq!(up(Kind::MagmaCube, true, 0.1, 0.9), swims, "so low, any water counts");
}

/// What a mob wears comes off worn: worn to its very end, it is lost instead of dropped.
#[test]
fn equipment_worn_to_its_end_is_lost() {
    let Some(mut p) = world("2641-broken") else { return };
    let with = |damage: i32| Stack {
        components: Some(Nbt::Compound(vec![("minecraft:damage".into(), Nbt::Int(damage))])),
        ..stack("minecraft:iron_sword")
    };
    let max = p.s.life.items.max_damage(&stack("minecraft:iron_sword"));
    let m = mob(&mut p, Kind::Zombie, [216.5, -59.0, 216.5]);
    for (damage, dropped) in [(max - 1, true), (max, false)] {
        let before = p.s.life.drops.len();
        assert_eq!(p.s.drop_mob_item(&m, with(damage)), dropped, "damage {damage}");
        assert_eq!(p.s.life.drops.len() - before, usize::from(dropped), "damage {damage}");
    }
    // Shears take it off all the same; what a cube held goes without its eject sound.
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(stack("minecraft:shears"));
    for (damage, dropped) in [(9, 1), (10, 0)] {
        let worn = ["max_damage", "damage"].iter().zip([10, damage]);
        let worn = worn.map(|(k, v)| (format!("minecraft:{k}"), Nbt::Int(v))).collect();
        let worn = Stack { components: Some(Nbt::Compound(worn)), ..stack("minecraft:saddle") };
        let mut pig = mob(&mut p, Kind::Pig, [216.5, -59.0, 206.5]);
        pig.equipment[7] = Some(worn.clone());
        let before = p.s.life.drops.len();
        assert!(p.s.shear_equipment(&mut pig, slot), "damage {damage}");
        assert_eq!((pig.equipment[7].is_none(), p.s.life.drops.len() - before), (true, dropped), "damage {damage}");
        let before = p.s.life.drops.len();
        p.s.mount_spawn_at(&pig, worn.clone());
        p.s.drop_at_height(&pig, worn.clone(), 0.0);
        p.s.proj_spawn_at([216.5, -59.0, 206.5], worn.clone(), 0.1);
        assert_eq!(p.s.life.drops.len() - before, 3 * dropped, "damage {damage}");
        let mut cube = mob(&mut p, Kind::SulfurCube, [216.5, -59.0, 206.5]);
        cube.equipment[6] = Some(worn);
        let before = p.s.life.drops.len();
        p.s.sulfur_shear(&mut cube);
        assert!(cube.equipment[6].is_none(), "damage {damage}");
        assert_eq!(p.s.life.drops.len() - before, dropped, "damage {damage}");
        assert_eq!(cube.cube.pickup_timer, if dropped == 1 { 100 } else { 0 }, "damage {damage}");
    }
}

/// So is the armor that shears take off a wolf.
#[test]
fn sheared_equipment_worn_to_its_end_is_lost() {
    let Some(mut p) = world("2641-shears-broken") else { return };
    let slot = 36 + p.s.held as usize;
    let body = super::mob::slot_index("body").expect("slot");
    let max = p.s.life.items.max_damage(&stack("minecraft:wolf_armor"));
    assert_eq!(max, 64);
    for (damage, dropped) in [(max - 1, 1), (max, 0)] {
        p.s.slots[slot] = Some(stack("minecraft:shears"));
        let mut m = mob(&mut p, Kind::Wolf, [216.5, -59.0, 216.5]);
        m.owner = Some(p.s.uuid);
        m.equipment[body] = Some(Stack {
            components: Some(Nbt::Compound(vec![("minecraft:damage".into(), Nbt::Int(damage))])),
            ..stack("minecraft:wolf_armor")
        });
        let before = p.s.life.drops.len();
        assert!(p.s.shear_equipment(&mut m, slot), "damage {damage}");
        assert!(m.equipment[body].is_none(), "damage {damage}");
        assert_eq!(p.s.life.drops.len() - before, dropped, "damage {damage}");
    }
}

/// The dust of a landing is that of the block as it was before the mob stepped on it: ore still
/// unlit.
#[test]
fn landing_dust_shows_the_block_before_it_reacts() {
    let Some(mut p) = world("2641-landing") else { return };
    cmd(&mut p, "fill 215 -60 215 217 -60 217 minecraft:redstone_ore");
    let unlit = p.s.get([216, -60, 216]);
    let mut m = mob(&mut p, Kind::Zombie, [216.5, -52.0, 216.5]);
    m.on_ground = false;
    let _ = p.take_events();
    for _ in 0..40 {
        p.s.tick_mob(&mut m);
    }
    assert!(m.on_ground, "never landed");
    assert_ne!(p.s.get([216, -60, 216]), unlit, "the ore lights up");
    let dust = |e| if let Event::Particles(d) = e { Some(d.particle.state) } else { None };
    let dust: Vec<i32> = p.take_events().into_iter().filter_map(dust).filter(|s| *s > 0).collect();
    assert_eq!(dust, [unlit as i32]);
}

/// An entity that only turns tells it, in the steps of its interval; one that stands still tells
/// nothing.
#[test]
fn an_entity_that_only_turns_tells_it() {
    let Some(p) = world("2641-turn") else { return };
    let mut t = super::track::Tracker::default();
    let at = [216.5, -59.0, 216.5];
    let mut told = |yaw: f32, x: f64| {
        let pos = [at[0] + x, at[1], at[2]];
        p.s.track_turned(&mut t, 900_700, pos, [0.0; 3], true, 1, [yaw, 0.0], false, super::track::Exact::Never);
        let moves = |e| if let Event::Entity(EntityEvent::Move(m)) = e { Some((m.delta.is_some(), m.rot)) } else { None };
        p.take_events().into_iter().filter_map(moves).collect::<Vec<_>>()
    };
    told(0.0, 0.0);
    assert_eq!(told(0.0, 0.0), []);
    assert_eq!(told(90.0, 0.0), [(false, Some((90.0, 0.0)))]);
    assert_eq!(told(90.0, 0.0), []);
    assert_eq!(told(180.0, 1.0), [(true, Some((-180.0, 0.0)))]);
    assert_eq!(told(180.0, 2.0), [(true, None)]);
}

/// A pearl that goes through an End gateway counts for its thrower: they entered the gateway and
/// their fall is forgotten.
#[test]
fn a_pearl_in_a_gateway_counts_for_its_thrower() {
    let Some(mut p) = world("2641-pearl-gateway") else { return };
    let gateway = serde_json::json!({ "block": "minecraft:end_gateway" });
    let criterion = serde_json::json!({ "trigger": "minecraft:enter_block", "conditions": gateway });
    let raw = std::collections::BTreeMap::from([(
        "test:gateway".to_owned(),
        serde_json::json!({ "criteria": { "enter": criterion } }),
    )]);
    p.s.prog.reload(std::sync::Arc::new(crate::progress::Tree::build(raw)));
    cmd(&mut p, "setblock 216 -55 216 minecraft:end_gateway");
    for (kind, counts) in [(PKind::Snowball, false), (PKind::EnderPearl, true)] {
        p.s.life.vit.fall = 7.0;
        let mut pearl = thing(kind, [216.5, -54.5, 216.5]);
        pearl.owner = Some(p.s.uuid);
        p.s.proj_blocks_effects_from(&mut pearl, [216.5, -54.5, 214.0]);
        assert_eq!(p.s.life.vit.fall == 0.0, counts, "{kind:?}");
        let gateway = p.s.prog.tree.index["test:gateway"];
        assert_eq!(p.s.prog.done(gateway), counts, "{kind:?}");
    }
}
