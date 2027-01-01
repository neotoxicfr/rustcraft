//! Vex without physics only during its own tick, what an opening shulker pushes and its place on
//! the grid, silent mobs, a warden's anger at an unloaded suspect, evoker fangs, the iron golem's
//! gift, the sea level, structure starts on disk, the scale of a mob, a young villager. Fresh flat
//! world each time.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;

use crate::blocks::probe::{Probe, state_string};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::nether::{blaze, ghast, strider};
use crate::mobs::species::{Category, Kind};
use crate::projectiles::PKind;
use crate::tests_g3f13::{finish, open, reopen};

fn cmd(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    let (ok, _) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

/// Result of a command that must succeed.
fn result(p: &mut Probe, c: &str) -> i32 {
    let src = p.s.server_source();
    let (ok, n) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
    n
}

fn game_ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

fn the(p: &Probe, k: Kind) -> &Mob {
    p.s.mobs.of_kind(k).next().unwrap_or_else(|| panic!("no {k:?}"))
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1.0e-4, "{what}: {got} instead of {want}");
}

/// Mob of kind `k` taken out of the list for `f`, then put back.
fn with_mob<R>(p: &mut Probe, k: Kind, f: impl FnOnce(&mut Probe, &mut Mob) -> R) -> R {
    let i = p.s.mob_index(the(p, k).id).expect("slot");
    let mut m = p.s.mobs.list.take(i).expect("mob");
    let r = f(p, &mut m);
    p.s.mobs.list.put(i, m);
    r
}

fn level_events(events: &[Event], wanted: i32) -> usize {
    events.iter().filter(|e| matches!(e, Event::LevelEvent { kind, .. } if *kind == wanted)).count()
}

/// Outside its own tick a vex is like any mob: a wind charge bursts on it, a piston or an opening
/// shulker moves it; and what it flies through acts on it (a cactus), but it pushes nobody. Before:
/// without physics all the time, the charge went through it and the cactus did nothing.
#[test]
fn vex_is_hit_by_a_wind_charge_and_hurt_by_a_cactus() {
    let (mut p, dir) = open("m15-vex");
    cmd(&mut p, "summon minecraft:vex 4.5 -55 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(&mut p, "summon minecraft:wind_charge 4.5 -54.8 4.5 {Motion:[0.0d,0.0d,-1.0d]}");
    game_ticks(&mut p, 6);
    let flying = p.s.proj.list.iter().any(|c| c.kind == PKind::WindCharge && !c.removed);
    assert!(!flying, "the wind charge went through the vex");
    cmd(&mut p, "kill @e[type=minecraft:vex]");
    game_ticks(&mut p, 25);
    cmd(&mut p, "setblock 12 -61 0 minecraft:sand");
    cmd(&mut p, "setblock 12 -60 0 minecraft:cactus");
    cmd(&mut p, "summon minecraft:vex 12.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    let full = the(&p, Kind::Vex).health;
    game_ticks(&mut p, 3);
    assert!(the(&p, Kind::Vex).health < full, "a vex inside a cactus is not hurt");
    // Its own tick: it pushes nobody; any other time, it is pushed like the others.
    cmd(&mut p, "summon minecraft:cow 20.7 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    with_mob(&mut p, Kind::Vex, |p, vex| {
        vex.set_pos([20.5, -60.0, 0.5]);
        for (own, moved) in [(true, false), (false, true)] {
            vex.ill.in_own_tick = own;
            p.s.mob_push_entities(vex);
            assert_eq!(the(p, Kind::Cow).vel != [0.0; 3], moved, "cow pushed, own tick {own}");
        }
        vex.ill.in_own_tick = false;
    });
    finish(p, dir);
}

/// The lid of an opening shulker carries a stuck arrow like any other entity. Before: projectiles
/// never moved.
#[test]
fn shulker_push_moves_a_stuck_arrow() {
    let (mut p, dir) = open("m15-arrow");
    cmd(&mut p, "summon minecraft:shulker 4.5 -60 0.5 {NoAI:1b,Peek:100b,PersistenceRequired:1b}");
    cmd(&mut p, "summon minecraft:arrow 4.5 -59 0.5 {inGround:1b,NoGravity:1b}");
    game_ticks(&mut p, 25);
    assert_eq!(the(&p, Kind::Shulker).end.peek_amount, 1.0, "shulker not open");
    let arrow = p.s.proj.list.iter().find(|a| a.kind == PKind::Arrow).expect("arrow");
    close(arrow.pos[1], -58.0, "arrow on the lid");
    finish(p, dir);
}

/// An opening or closing shulker is heard by a sculk sensor, like a container.
#[test]
fn opening_shulker_wakes_a_sensor() {
    let (mut p, dir) = open("m15-sensor");
    cmd(&mut p, "setblock 8 -60 0 minecraft:sculk_sensor");
    cmd(&mut p, "summon minecraft:shulker 4.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    game_ticks(&mut p, 5);
    let active = |p: &Probe| state_string(&p.s, p.s.get([8, -60, 0])).contains("sculk_sensor_phase=active");
    assert!(!active(&p), "sensor awake before the shulker opens");
    with_mob(&mut p, Kind::Shulker, |p, m| p.s.shulker_set_peek(m, 30));
    let heard = (0..10).any(|_| {
        game_ticks(&mut p, 1);
        active(&p)
    });
    assert!(heard, "opening not heard");
    finish(p, dir);
}

/// A shulker sits on the grid wherever it is put: x and z at the middle of the block, y rounded. A
/// push into another block closes it at once; a teleport only does if the rounding ends in another
/// block than the one asked for. Boarding turns it upright, getting off turns its body to the
/// south. Before: `/summon` and `/tp` left it across blocks, open.
#[test]
fn shulker_snaps_to_the_grid_and_resets_when_riding() {
    let (mut p, dir) = open("m15-grid");
    cmd(&mut p, "summon minecraft:shulker 4.2 -60 4.9 {NoAI:1b,Peek:100b,PersistenceRequired:1b}");
    assert_eq!(the(&p, Kind::Shulker).pos(), [4.5, -60.0, 4.5], "summoned");
    game_ticks(&mut p, 2);
    cmd(&mut p, "tp @e[type=minecraft:shulker] 5.45 -60.2 4.1");
    let s = the(&p, Kind::Shulker);
    assert_eq!((s.pos(), s.end.peek), ([5.5, -60.0, 4.5], 0), "the asked block is below the grid's");
    with_mob(&mut p, Kind::Shulker, |_, m| m.end.peek = 100);
    cmd(&mut p, "tp @e[type=minecraft:shulker] 7.45 -59.8 4.1");
    let s = the(&p, Kind::Shulker);
    assert_eq!((s.pos(), s.end.peek), ([7.5, -60.0, 4.5], 100), "teleported within the asked block");
    with_mob(&mut p, Kind::Shulker, |_, m| m.add_pos([0.6, 0.0, 0.0]));
    let s = the(&p, Kind::Shulker);
    assert_eq!((s.pos(), s.end.peek), ([8.5, -60.0, 4.5], 0), "pushed into the next block");
    with_mob(&mut p, Kind::Shulker, |_, m| {
        m.end.attach = 1;
        m.body_yaw = 90.0;
    });
    cmd(&mut p, "summon minecraft:oak_boat 20.5 -60 4.5");
    cmd(&mut p, "ride @e[type=minecraft:shulker,limit=1] mount @e[type=minecraft:oak_boat,limit=1]");
    assert_eq!(the(&p, Kind::Shulker).end.attach, 0, "upright in the boat");
    with_mob(&mut p, Kind::Shulker, |_, m| m.body_yaw = 90.0);
    cmd(&mut p, "ride @e[type=minecraft:shulker,limit=1] dismount");
    let s = the(&p, Kind::Shulker);
    assert_eq!(s.body_yaw, 0.0, "body turned back");
    assert_eq!(
        [s.pos()[0].fract().abs(), s.pos()[1].fract(), s.pos()[2].fract().abs()],
        [0.5, 0.0, 0.5],
        "on the grid"
    );
    finish(p, dir);
}

/// A shulker of a team attacks the hostile mobs that are not its allies; without a team, none.
#[test]
fn team_shulker_targets_a_hostile() {
    let (mut p, dir) = open("m15-team");
    p.s.game_mode = 1;
    cmd(&mut p, "summon minecraft:shulker 4.5 -60 0.5 {PersistenceRequired:1b}");
    cmd(&mut p, "summon minecraft:slime 9.5 -60 0.5 {NoAI:1b,Size:1,PersistenceRequired:1b}");
    cmd(&mut p, "summon minecraft:zombie_horse 6.5 -60 2.5 {NoAI:1b,PersistenceRequired:1b}");
    let ever_targets = |p: &mut Probe| {
        (0..200).any(|_| {
            game_ticks(p, 1);
            the(p, Kind::Shulker).target.is_some()
        })
    };
    assert!(!ever_targets(&mut p), "a shulker without a team picked a target");
    cmd(&mut p, "team add guards");
    let shulker = crate::nbtio::uuid_text(the(&p, Kind::Shulker).uuid);
    cmd(&mut p, &format!("team join guards {shulker}"));
    assert!(ever_targets(&mut p), "no target with a team");
    let slime = the(&p, Kind::Slime);
    assert_eq!(the(&p, Kind::Shulker).target, Some(Ent::Mob(slime.id)), "a zombie horse is no enemy");
    // On its floor face the box searched is 4 high: a slime 6 blocks up is not found.
    let reach = crate::mobs::end::shulker::defense_reach(the(&p, Kind::Shulker), 16.0);
    assert_eq!(reach, [16.0, 4.0, 16.0]);
    finish(p, dir);
}

/// No world event and no sound for what a silent mob does; the same act by one that is not silent
/// is heard. Before: each of these was heard whatever the mob's silence.
#[test]
fn silent_mobs_make_no_world_events() {
    let (mut p, dir) = open("m15-silent");
    p.s.level.difficulty = "hard".into();
    p.s.pos = [8.5, -60.0, 8.5];
    let player = Some(Ent::Player);
    // What a mob of `kind` at `at` does (`act`) must send the event `wanted`, unless silent.
    let mut check = |kind: Kind, at: [f64; 3], wanted: i32, act: &mut dyn FnMut(&mut Probe, &mut Mob)| {
        for silent in [false, true] {
            let mut m = p.s.new_mob(kind, at, 0.0);
            m.target = player;
            m.x.silent = silent;
            let _ = p.take_events();
            act(&mut p, &mut m);
            let events = p.take_events();
            let heard = level_events(&events, wanted);
            assert_eq!(heard, usize::from(!silent), "{kind:?}, event {wanted}, silent {silent}");
            if silent {
                let sounds = events.iter().filter(|e| matches!(e, Event::Sound(_))).count();
                assert_eq!(sounds, 0, "{kind:?}: sounds of a silent mob");
            }
        }
    };
    check(Kind::Enderman, [4.5, -60.0, 4.5], 2018, &mut |p, m| {
        assert!(p.s.enderman_teleport(m, [20.5, -58.0, 4.5]), "teleport refused");
    });
    let near = [8.5, -60.0, 14.5];
    check(Kind::Blaze, near, 1018, &mut |p, m| blaze::attack_tick(&mut p.s, m, &mut 1, &mut 0, &mut 0));
    check(Kind::Ghast, [8.5, -56.0, 24.5], 1015, &mut |p, m| ghast::shoot_tick(&mut p.s, m, &mut 9));
    check(Kind::Ghast, [8.5, -56.0, 24.5], 1016, &mut |p, m| ghast::shoot_tick(&mut p.s, m, &mut 19));
    check(Kind::Phantom, [8.5, -60.0, 8.7], 1039, &mut |p, m| p.s.phantom_sweep_tick(m));
    let villager_bitten = |p: &mut Probe, m: &mut Mob| {
        p.s.mobs.killer = Some(crate::mobs::Killer::of(m));
        let mut v = p.s.new_mob(Kind::Villager, [30.5, -60.0, 4.5], 0.0);
        v.x.silent = true; // only the killer's silence counts
        assert!(p.s.killed_by_zombie(&mut v, Some(Ent::Mob(m.id))), "not infected");
        p.s.mobs.killer = None;
    };
    check(Kind::Zombie, [30.5, -60.0, 5.5], 1026, &mut { villager_bitten });
    finish(p, dir);
}

/// What an entity changes in a tick reaches the clients in that tick. Before 26.4: at the next one.
#[test]
fn a_change_is_sent_in_the_tick_that_made_it() {
    let (mut p, dir) = open("m15-same-tick");
    p.s.sent.insert((0, 0));
    cmd(&mut p, "summon minecraft:tnt 4.5 -60 8.5 {fuse:40}");
    game_ticks(&mut p, 3);
    let _ = p.take_events();
    game_ticks(&mut p, 1);
    let fuses: Vec<_> = p.take_events().into_iter().filter_map(|e| match e {
        Event::Entity(EntityEvent::Data { values, .. }) => values.into_iter().find(|v| v.0 == 8).map(|v| v.1),
        _ => None,
    }).collect();
    assert_eq!(fuses, [rc_packets::entity::Meta::Int(36)]);
    cmd(&mut p, "kill @e[type=minecraft:tnt]");

    cmd(&mut p, "summon minecraft:item 4.5 -50 8.5 {Item:{id:\"minecraft:stone\"}}");
    let _ = p.take_events();
    game_ticks(&mut p, 1);
    let item = &p.s.life.drops[0];
    let (id, vel) = (item.id, item.vel);
    assert!(vel[1] < 0.0, "the item does not fall");
    let told: Vec<_> = p.take_events().into_iter().filter_map(|e| match e {
        Event::Entity(EntityEvent::Motion { id: of, velocity }) if of == id => Some(velocity[1]),
        _ => None,
    }).collect();
    assert_eq!(told.len(), 1, "{told:?}");
    close(told[0], vel[1], "velocity sent");
    finish(p, dir);
}

/// The explosion of a silent creeper or primed TNT comes without its sound.
#[test]
fn a_silent_explosion_has_no_sound() {
    let (mut p, dir) = open("m15-explosion");
    cmd(&mut p, "gamerule minecraft:mob_griefing false");
    for entity in ["creeper", "tnt"] {
        for (tag, sounds) in [("", [true]), (",Silent:1b", [false])] {
            let _ = p.take_events();
            cmd(&mut p, &format!("summon minecraft:{entity} 8.5 -60 8.5 {{fuse:1s,Fuse:1s,ignited:1b{tag}}}"));
            game_ticks(&mut p, 40);
            let heard = |e: &Event| if let Event::Explode(x) = e { Some(x.sound.is_some()) } else { None };
            assert_eq!(p.take_events().iter().filter_map(heard).collect::<Vec<_>>(), sounds, "{entity}{tag}");
        }
    }
    finish(p, dir);
}

/// Same rule for a conversion (the silence is handed over to the mob it becomes), a cure and a fed
/// strider. Before: always heard.
#[test]
fn silent_conversions_and_meals() {
    let (mut p, dir) = open("m15-silent2");
    cmd(&mut p, "fill 3 -60 3 5 -57 5 minecraft:water");
    for (tag, heard) in [("", 1), (",Silent:1b", 0)] {
        cmd(&mut p, &format!("summon minecraft:husk 4.5 -60 4.5 {{DrownedConversionTime:1{tag}}}"));
        cmd(&mut p, &format!("summon minecraft:zombie_villager 12.5 -60 4.5 {{NoAI:1b,ConversionTime:1{tag}}}"));
        let _ = p.take_events();
        game_ticks(&mut p, 3);
        let events = p.take_events();
        assert_eq!(p.s.mobs.of_kind(Kind::Zombie).count(), 1, "husk not turned");
        assert_eq!(p.s.mobs.of_kind(Kind::Villager).count(), 1, "zombie villager not cured");
        assert_eq!(level_events(&events, 1041), heard, "husk{tag}");
        assert_eq!(level_events(&events, 1027), heard, "cure{tag}");
        cmd(&mut p, "tp @e[type=!minecraft:player] 4.5 -300 4.5");
        cmd(&mut p, "kill @e[type=!minecraft:player]");
        game_ticks(&mut p, 25);
        let mut m = p.s.new_mob(Kind::Strider, [2.5, -60.0, 2.5], 0.0);
        m.x.silent = heard == 0;
        p.s.slots[36] = Some(crate::player::Stack { id: "minecraft:warped_fungus".into(), count: 3, components: None });
        let _ = p.take_events();
        assert!(strider::interact(&mut p.s, &mut m, 36, "minecraft:warped_fungus"), "strider not fed");
        let sounds = p.take_events().iter().filter(|e| matches!(e, Event::Sound(_))).count();
        assert_eq!(sounds, heard, "strider{tag}");
    }
    finish(p, dir);
}

/// A warden whose suspect's chunk is unloaded keeps its anger against it by UUID, one point less
/// per second, and turns on it again once it is back; the mobs that leave with a guest likewise.
/// Before: a mob out of the loaded chunks stayed its first suspect.
#[test]
fn warden_keeps_the_anger_of_an_unloaded_suspect() {
    let (mut p, dir) = open("m15-warden");
    p.s.game_mode = 1;
    cmd(&mut p, "summon minecraft:warden 4.5 -60 0.5 {PersistenceRequired:1b}");
    let z = p.s.new_mob(Kind::Zombie, [500.5, -60.0, 0.5], 0.0);
    let (id, uuid) = (z.id, z.uuid);
    p.s.add_mob(z);
    with_mob(&mut p, Kind::Warden, |_, w| w.rec.anger.suspects.push((Ent::Mob(id), uuid, 50)));
    let mut ticks = 0;
    while the(&p, Kind::Warden).rec.anger.by_uuid.is_empty() {
        game_ticks(&mut p, 1);
        ticks += 1;
        assert!(ticks <= 20, "still a suspect: {:?}", the(&p, Kind::Warden).rec.anger);
    }
    let anger = &the(&p, Kind::Warden).rec.anger;
    assert_eq!((anger.by_uuid.as_slice(), anger.suspects.len()), ([(uuid, 49)].as_slice(), 0));
    p.s.mobs.get_mut(id).expect("zombie").set_pos([9.5, -60.0, 0.5]);
    game_ticks(&mut p, 41);
    let anger = &the(&p, Kind::Warden).rec.anger;
    assert!(anger.suspects.iter().any(|s| s.0 == Ent::Mob(id)), "not a suspect again: {anger:?}");
    p.s.wardens_remember(uuid);
    let anger = &the(&p, Kind::Warden).rec.anger;
    assert!(anger.suspects.is_empty() && anger.by_uuid.iter().any(|s| s.0 == uuid), "left with a guest: {anger:?}");
    finish(p, dir);
}

/// Who breaks a decoration near a warden is heard, even with a shot; an armor stand that dies is a
/// living thing no warden targets. 26.3 only heard the projectile.
#[test]
fn a_warden_hears_who_broke_a_frame_not_the_end_of_a_stand() {
    use crate::mobs::recent::{vibration::Src, warden};
    let (mut p, dir) = open("m15-broken");
    let w = p.s.new_mob(Kind::Warden, [4.5, -60.0, 0.5], 0.0);
    let broken = |stand| Src::Broken { by: Some(Ent::Player), stand };
    assert!(warden::can_receive_vibration(&p.s, &w, Some(broken(false))), "frame");
    assert!(!warden::can_receive_vibration(&p.s, &w, Some(broken(true))), "stand");
    assert_eq!(broken(false).responsible(), Some(Ent::Player), "who is blamed");
    finish(p, dir);
}

/// The anger kept against a player who left the game and came back in another world waits until it
/// stands in the warden's. Before: read back at once as a suspect the warden may not target, so
/// forgotten.
#[test]
fn warden_keeps_the_anger_of_a_player_in_another_world() {
    let (mut p, dir) = open("m15-warden-away");
    cmd(&mut p, "summon minecraft:warden 8.5 -60 0.5 {PersistenceRequired:1b}");
    let uuid = p.s.uuid;
    for (home, suspect) in [(Some("minecraft:the_nether".to_string()), false), (None, true)] {
        p.s.dims.home = home;
        let anger = with_mob(&mut p, Kind::Warden, |p, w| {
            w.rec.anger.suspects.clear();
            w.rec.anger.by_uuid = vec![(uuid, 50)];
            w.rec.anger.conversion_delay = 0;
            w.tick_count = 19; // its anger is seen to every twentieth tick
            p.s.tick_mob(w);
            w.rec.anger.clone()
        });
        let is_suspect = anger.suspects.iter().any(|s| s.0 == Ent::Player);
        assert_eq!((is_suspect, anger.by_uuid.is_empty()), (suspect, suspect), "{anger:?}");
    }
    finish(p, dir);
}

/// Fangs come out on a block whose top face is sturdy: soul sand (lower than a block) is, leaves
/// (a full box) are not. Before: 2/16 too low in soul sand, and on top of the trees.
#[test]
fn evoker_fangs_stand_on_soul_sand_not_on_leaves() {
    let (mut p, dir) = open("m15-fangs");
    cmd(&mut p, "setblock 4 -60 0 minecraft:soul_sand");
    cmd(&mut p, "fill 8 -60 0 8 -50 0 minecraft:oak_leaves");
    let evoker = p.s.new_mob(Kind::Evoker, [0.5, -60.0, 4.5], 0.0);
    p.s.create_fangs(&evoker, 8.5, 0.5, -55.0, -54.0, 0.0, 0);
    assert!(p.s.mobs.ill.fangs.is_empty(), "fangs on leaves");
    p.s.create_fangs(&evoker, 4.5, 0.5, -60.0, -58.0, 0.0, 0);
    let ys: Vec<f64> = p.s.mobs.ill.fangs.iter().map(|f| f.pos[1]).collect();
    assert_eq!(ys, [-59.0]);
    finish(p, dir);
}

/// `/summon evoker_fangs` with its delay: the bite is shown on the tick after the delay (41st) and
/// hurts seven ticks later (48th), also when the world is saved and read back in between; the
/// caster is spared. Before: a frozen entity, never saved by an evoker.
#[test]
fn evoker_fangs_summon_and_save() {
    let (mut p, dir) = open("m15-fangs2");
    cmd(&mut p, "summon minecraft:cow 4.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(&mut p, "summon minecraft:pig 4.5 -60 0.6 {NoAI:1b,PersistenceRequired:1b}");
    let caster = crate::nbtio::uuid_nbt(the(&p, Kind::Pig).uuid);
    let Nbt::IntArray(u) = caster else { panic!("uuid") };
    let owner = format!("[I;{},{},{},{}]", u[0], u[1], u[2], u[3]);
    cmd(&mut p, &format!("summon minecraft:evoker_fangs 4.5 -60 0.5 {{Warmup:40,Owner:{owner},Tags:[\"kept\"]}}"));
    let id = p.s.mobs.ill.fangs[0].id;
    let (cow, pig) = (the(&p, Kind::Cow).health, the(&p, Kind::Pig).health);
    game_ticks(&mut p, 20);
    p.s.save(true);
    let data = p.s.data.clone();
    drop(p);
    let mut p = reopen(&dir, data);
    assert_eq!(p.s.mobs.ill.fangs.len(), 1, "fangs not read back");
    let loaded: Vec<(i32, i32)> = p.s.chunks.keys().copied().collect();
    p.s.sent.extend(loaded); // the client is told of the entities of the chunks it holds
    let _ = (id, p.take_events());
    let (mut bite, mut hurt) = (None, None);
    for tick in 21..=60 {
        game_ticks(&mut p, 1);
        let shown = |e: &Event| matches!(e, Event::Entity(EntityEvent::Event { event: 4, .. }));
        if p.take_events().iter().any(shown) {
            bite.get_or_insert(tick);
        }
        if the(&p, Kind::Cow).health < cow {
            hurt.get_or_insert(tick);
        }
        if tick == 30 {
            assert_eq!(result(&mut p, "execute if entity @e[type=evoker_fangs,tag=kept]"), 1, "tag not saved");
        }
    }
    assert_eq!((bite, hurt), (Some(41), Some(48)));
    assert_eq!(the(&p, Kind::Pig).health, pig, "the caster is spared");
    finish(p, dir);
}

/// The iron golem's flower goes to the species of the tag, whatever a data pack puts there.
#[test]
fn the_iron_golem_gift_follows_its_tag() {
    let (mut p, dir) = open("m15-gift");
    cmd(&mut p, "summon minecraft:pig 6.5 -60 0.5 {NoAI:1b}");
    let mut golem = p.s.new_mob(Kind::IronGolem, [4.5, -60.0, 0.5], 0.0);
    assert_eq!(p.s.flower_candidate(&mut golem), None, "a pig is no candidate");
    let pig_type = p.s.entity_kind_index("minecraft:pig").expect("pig");
    let (_, tags) = p.s.regs.tags.iter_mut().find(|(r, _)| r == "minecraft:entity_type").expect("entity tags");
    let (_, candidates) =
        tags.iter_mut().find(|(t, _)| t == "minecraft:candidate_for_iron_golem_gift").expect("tag of the gift");
    candidates.push(pig_type as i32);
    let pig = the(&p, Kind::Pig).id;
    assert_eq!(p.s.flower_candidate(&mut golem), Some(Ent::Mob(pig)), "added by a pack");
    finish(p, dir);
}

/// One sea level for all, the generator's of the dimension: a phantom of the Nether waits above a
/// low target from 33 up, not from the overworld's 64.
#[test]
fn phantom_anchor_follows_the_sea_level_of_the_dimension() {
    let (mut p, dir) = open("m15-sea");
    assert_eq!(crate::mobs::surface::sea_level(&p.s), -63, "flat world");
    p.s.in_world(crate::dims::NETHER, |s| {
        assert_eq!(crate::mobs::surface::sea_level(s), 32);
        let z = s.new_mob(Kind::Zombie, [4.5, 10.0, 4.5], 0.0);
        let target = Some(Ent::Mob(z.id));
        s.add_mob(z);
        let mut m = s.new_mob(Kind::Phantom, [4.5, 60.0, 4.5], 0.0);
        m.target = target;
        let mut heights = std::collections::BTreeSet::new();
        for _ in 0..200 {
            m.x.anchor = Some([0, 0, 0]);
            s.phantom_anchor_above_target(&mut m);
            heights.insert(m.x.anchor.expect("anchor")[1]);
        }
        assert_eq!((heights.first(), heights.last()), (Some(&32), Some(&49)));
    });
    finish(p, dir);
}

/// A chunk far in a fortress, whose start lies in a chunk on disk that is not loaded: its mobs are
/// the fortress's, and the start is read once. Before: the start was ignored, the biome's list
/// applied.
#[test]
fn fortress_wing_far_from_its_unloaded_start() {
    let (mut p, dir) = open("m15-start");
    let fortress = "minecraft:fortress";
    let start_chunk = (30, 0);
    p.s.load_now(&[start_chunk]);
    let piece = Nbt::Compound(vec![("BB".into(), Nbt::IntArray(vec![100, -62, -10, 480, 80, 10]))]);
    let start =
        Nbt::Compound(vec![("id".into(), Nbt::String(fortress.into())), ("Children".into(), Nbt::List(vec![piece]))]);
    let refs = Nbt::Compound(vec![(fortress.into(), Nbt::LongArray(vec![30]))]);
    for (at, key, value) in
        [(start_chunk, "starts", Nbt::Compound(vec![(fortress.into(), start)])), ((9, 0), "References", refs)]
    {
        let Some(Some(c)) = p.s.chunks.get_mut(&at) else { panic!("chunk {at:?} not loaded") };
        crate::nbtio::set(&mut c.root, "structures", Nbt::Compound(vec![(key.into(), value)]));
        c.dirty = true;
    }
    cmd(&mut p, "setblock 150 -61 4 minecraft:nether_bricks");
    p.s.save(true);
    let data = p.s.data.clone();
    drop(p);
    let p = reopen(&dir, data);
    assert!(!matches!(p.s.chunks.get(&start_chunk), Some(Some(_))), "setup: the start must not be loaded");
    let at = [150, -60, 4];
    for _ in 0..100 {
        assert!(p.s.in_structure(at, fortress), "outside the fortress");
        let list = p.s.spawn_list_at(Category::Monster, "monster", at);
        assert!(list.iter().any(|e| e["type"] == "minecraft:blaze"), "not the fortress's list: {list:?}");
    }
    assert_eq!(p.s.mobs.unloaded_starts.reads.get(), 1, "disk reads");
    // The location condition (advancements, loot, variant of a spawned mob) finds the same start.
    let condition = serde_json::json!({ "structures": fortress });
    assert!(p.s.p_location(&condition, 150.5, -60.0, 4.5), "in a piece of the fortress");
    assert!(!p.s.p_location(&condition, 150.5, 100.0, 4.5), "above the piece");
    finish(p, dir);
}

/// During a first exploration, the start of a structure lies in a chunk the generator has not
/// written yet: its far wing is the structure's all the same. Before: no start on disk, no structure.
#[test]
fn structure_wing_whose_start_is_not_written_yet() {
    let (mut p, dir) = open("m15-start-unwritten");
    let dimension = p.s.dim.name.clone();
    let generator = p.s.generator.as_ref().and_then(|g| g.thread_generator(&dimension, true)).expect("generator");
    // A village of this flat world and a block of one of its pieces, out of its starting chunk.
    let mut chunks = (40..140).flat_map(|x| (40..140).map(move |z| (x, z)));
    let (start_chunk, at) = chunks
        .find_map(|c| {
            let starts = generator.structure_starts(c.0, c.1);
            let mut corners = starts.iter().flat_map(|s| &s.pieces).map(|piece| piece.bbox().min);
            corners.find(|b| (b[0] >> 4, b[2] >> 4) != c).map(|b| (c, b))
        })
        .expect("a village");
    let Nbt::Compound(starts) = generator.starts_nbt(start_chunk.0, start_chunk.1) else { panic!("starts") };
    let village = starts[0].0.as_str();
    assert!(p.s.dim.load_raw("region", &[start_chunk])[0].1.is_none(), "setup: the start must not be on disk");

    let wing = (at[0] >> 4, at[2] >> 4);
    let mut c = p.s.chunks.get(&(0, 0)).and_then(|c| c.as_deref()).expect("chunk loaded").clone();
    (c.x, c.z) = wing;
    let key = i64::from(start_chunk.0) | i64::from(start_chunk.1) << 32;
    let refs = Nbt::Compound(vec![(village.into(), Nbt::LongArray(vec![key]))]);
    crate::nbtio::set(&mut c.root, "structures", Nbt::Compound(vec![("References".into(), refs)]));
    p.s.chunks.insert(wing, Some(Box::new(c)));
    for _ in 0..100 {
        assert!(p.s.in_structure(at, village), "outside {village}");
        assert!(p.s.p_structure_at(at, &serde_json::json!(village)), "in no piece of {village}");
    }
    assert_eq!(p.s.mobs.unloaded_starts.reads.get(), 1, "searches");
    p.s.chunks.remove(&wing);
    finish(p, dir);
}

/// A spider sits lower on a vehicle no wider than itself. Before: at the height of any other mob.
#[test]
fn spider_sits_lower_on_a_narrow_vehicle() {
    let (mut p, dir) = open("m15-spider-seat");
    let mob = |p: &mut Probe, kind: Kind| p.s.new_mob(kind, [4.5, -60.0, 0.5], 0.0);
    let (spider, cave, pig) = (mob(&mut p, Kind::Spider), mob(&mut p, Kind::CaveSpider), mob(&mut p, Kind::Pig));
    let height = |v: &Mob, r: &Mob| p.s.seat_of(v, 0, Some(r))[1];
    close(height(&pig, &pig) - height(&pig, &spider), 0.3125, "spider on a pig");
    close(height(&pig, &cave), height(&pig, &pig), "a pig is wider than a cave spider");
    close(height(&cave, &pig) - height(&cave, &cave), 0.218_75, "cave spider on its like");
    close(height(&spider, &cave), height(&spider, &pig), "cave spider on a spider");
    finish(p, dir);
}

/// The `scale` attribute multiplies the box and the eyes of a mob from its next tick on, a shulker's
/// push, the seat on a mount and a wither's heads; a shulker stops at 3, a happy ghast at 1, the
/// dragon never changes. Before: only the client drew the mob bigger, `/attribute` refused it.
#[test]
fn mob_scale_attribute_grows_the_hitbox() {
    let (mut p, dir) = open("m15-scale");
    cmd(&mut p, "summon minecraft:zombie 4.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    game_ticks(&mut p, 2);
    cmd(&mut p, "attribute @e[type=minecraft:zombie,limit=1] minecraft:scale base set 2");
    game_ticks(&mut p, 1);
    let z = the(&p, Kind::Zombie);
    let b = z.bbox();
    close(b.max[0] - b.min[0], 1.2, "width");
    close(b.max[1] - b.min[1], 3.9, "height");
    close(z.eye_height(), 3.48, "eyes");
    close(z.pos()[1], -60.0, "still on the ground");
    // An arrow at the height of the grown chest hits it, the species bound does not hide it.
    let high = rc_physics::Aabb { min: [5.05, -56.5, 0.4], max: [5.2, -56.4, 0.6] };
    assert!(z.touches(&high), "out of the species' box, in the grown one");
    // Saved and read back with its size.
    let nbt = p.s.mob_nbt(z);
    let mut back = p.s.new_mob(Kind::Zombie, [0.0; 3], 0.0);
    back.load(&nbt);
    back.refresh_scale();
    assert_eq!(back.scale, 2.0, "size read back");

    let scaled = |p: &mut Probe, kind: Kind, scale: f64| {
        let mut m = p.s.new_mob(kind, [40.5, -50.0, 0.5], 0.0);
        m.attrs.by_name_mut("minecraft:scale").expect("scale").base = scale;
        m.refresh_scale();
        m
    };
    assert_eq!(scaled(&mut p, Kind::Shulker, 9.0).scale, 3.0);
    assert_eq!(scaled(&mut p, Kind::HappyGhast, 9.0).scale, 1.0);
    assert_eq!(scaled(&mut p, Kind::HappyGhast, 0.5).scale, 0.5);
    assert_eq!(scaled(&mut p, Kind::EnderDragon, 9.0).scale, 1.0);
    assert_eq!(scaled(&mut p, Kind::Cow, 99.0).scale, 16.0, "bounds of the attribute");
    let mut shulker = scaled(&mut p, Kind::Shulker, 2.0);
    shulker.end.peek_amount = 1.0;
    let b = shulker.bbox();
    assert_eq!((b.min, b.max), ([39.5, -50.0, -0.5], [41.5, -46.0, 1.5]), "open shulker, twice as big");
    close(shulker.eye_height(), 2.0, "eyes of the open shulker");
    let pig = scaled(&mut p, Kind::Pig, 2.0);
    let rider = scaled(&mut p, Kind::Zombie, 0.5);
    let seat = p.s.seat_of(&pig, 0, Some(&rider));
    close(seat[1], -50.0 + 2.0 * 0.868_75 - 0.5 * 0.7, "small zombie on a big pig");
    p.s.time += 100; // past its rising
    let camel = scaled(&mut p, Kind::Camel, 2.0);
    let seat = p.s.seat_of(&camel, 0, None);
    close(seat[1], -50.0 + 2.0 * 2.375 - 0.375 - 0.6, "saddle of a big camel");
    close(seat[2], 0.5 + 2.0 * 0.5, "saddle forward of its middle");
    let wither = scaled(&mut p, Kind::Wither, 2.0);
    close(crate::mobs::wither::boss::head_y(&wither, 0), -44.0, "middle head");
    close(crate::mobs::wither::boss::head_x(&wither, 1) - 40.5, 2.6, "side head");
    finish(p, dir);
}

/// A shulker of size 2 pushes twice as far, over an area twice as big.
#[test]
fn a_big_shulker_pushes_further() {
    let (mut p, dir) = open("m15-big-shulker");
    cmd(
        &mut p,
        "summon minecraft:shulker 4.5 -60 0.5 \
         {NoAI:1b,PersistenceRequired:1b,attributes:[{id:\"minecraft:scale\",base:2.0d}]}",
    );
    game_ticks(&mut p, 2);
    cmd(&mut p, "summon minecraft:cow 4.5 -58 0.5 {NoAI:1b,PersistenceRequired:1b}");
    with_mob(&mut p, Kind::Shulker, |p, m| p.s.shulker_set_peek(m, 100));
    game_ticks(&mut p, 25);
    close(the(&p, Kind::Cow).pos()[1], -56.0, "cow carried by the lid");
    finish(p, dir);
}

/// At the same priority a young villager plays before its core behaviors (it walks to its last
/// target, then swims); an adult's work comes after them. Before: the core always first.
#[test]
fn a_young_villager_plays_before_its_core_behaviors() {
    use crate::mobs::villager::{behave::packages, brain::Act};
    let first = |baby: bool| packages(baby, 0).iter().filter(|n| n.0 == 0).map(|n| n.1).collect::<Vec<_>>();
    let (young, adult) = (first(true), first(false));
    assert_eq!(young[..2], [Act::Play, Act::Core]);
    assert_eq!(adult[0], Act::Core);
    assert!(young[1..].iter().all(|a| *a != Act::Play));
}

/// A vex that grows with a wall against it stays where it is: the game resizes it inside its
/// own tick, where it has no physics. A zombie in the same place is moved away from the wall. Before: so
/// was the vex.
#[test]
fn a_vex_growing_into_a_wall_stays_there() {
    let (mut p, dir) = open("m15-vex-grows");
    cmd(&mut p, "fill 2 -60 2 6 -56 6 minecraft:stone");
    cmd(&mut p, "fill 4 -59 4 4 -57 4 minecraft:air");
    for (kind, name, x, moved) in [(Kind::Vex, "vex", 4.25, false), (Kind::Zombie, "zombie", 4.35, true)] {
        let at = [x, -58.8, 4.5];
        cmd(&mut p, &format!("summon minecraft:{name} {x} -58.8 4.5 {{NoAI:1b,NoGravity:1b,PersistenceRequired:1b}}"));
        let there = with_mob(&mut p, kind, |p, m| {
            p.s.mob_refit(m);
            m.attrs.by_name_mut("minecraft:scale").expect("scale").base = 1.4;
            p.s.mob_refit(m);
            assert!(m.scale > 1.3, "{name} did not grow");
            m.pos()
        });
        assert_eq!(there != at, moved, "{name} at {there:?}");
        cmd(&mut p, &format!("kill @e[type=minecraft:{name}]"));
    }
    finish(p, dir);
}

/// Summoned fangs live on their own and the commands still reach them: named by `/summon`, found,
/// tagged, read, changed, moved and killed. Before: nothing found them once they were live.
#[test]
fn commands_reach_summoned_fangs() {
    use crate::commands::ents::E;
    let (mut p, dir) = open("m15-fangs-commands");
    cmd(&mut p, "summon minecraft:evoker_fangs 4.5 -60 0.5 {Warmup:40}");
    let id = p.s.mobs.ill.fangs[0].id;
    let name = format!("{:?}", p.s.ent_display(E::Other(id)));
    assert!(name.contains("entity.minecraft.evoker_fangs"), "no name: {name}");
    let fangs = "@e[type=minecraft:evoker_fangs,limit=1]";
    assert_eq!(result(&mut p, &format!("execute if entity {fangs}")), 1);
    assert_eq!(result(&mut p, &format!("data get entity {fangs} Warmup")), 40);
    let owner = "[I;1,2,3,4]";
    cmd(&mut p, &format!("data merge entity {fangs} {{Warmup:7,Owner:{owner}}}"));
    cmd(&mut p, &format!("tp {fangs} 6.5 -60 0.5"));
    cmd(&mut p, &format!("tag {fangs} add mine"));
    let f = &p.s.mobs.ill.fangs[0];
    assert_eq!((f.warmup, f.pos, f.owner), (7, [6.5, -60.0, 0.5], Some(0x1_0000_0002_0000_0003_0000_0004)));
    cmd(&mut p, "execute summon minecraft:evoker_fangs run tag @s add second");
    assert_eq!(result(&mut p, "execute if entity @e[type=minecraft:evoker_fangs,tag=second]"), 1);
    assert_eq!(result(&mut p, "kill @e[type=minecraft:evoker_fangs]"), 2);
    assert!(p.s.mobs.ill.fangs.is_empty(), "fangs not killed");
    finish(p, dir);
}

/// An evoker killed right after its spell is still the caster while it falls: its allies are
/// spared, the others hurt. Before: its fangs hurt the vindicator beside it.
#[test]
fn fangs_of_a_dying_evoker_spare_its_allies() {
    let (mut p, dir) = open("m15-dying-caster");
    cmd(&mut p, "summon minecraft:evoker 12.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(&mut p, "summon minecraft:vindicator 4.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(&mut p, "summon minecraft:cow 4.5 -60 0.6 {NoAI:1b,PersistenceRequired:1b}");
    let evoker = the(&p, Kind::Evoker).clone();
    p.s.create_fangs(&evoker, 4.5, 0.5, -60.0, -58.0, 0.0, 0);
    let healths = |p: &Probe| (the(p, Kind::Vindicator).health, the(p, Kind::Cow).health);
    let before = healths(&p);
    game_ticks(&mut p, 7);
    assert_eq!(healths(&p), before, "bitten too early");
    cmd(&mut p, "kill @e[type=minecraft:evoker]");
    game_ticks(&mut p, 1);
    assert!(!the(&p, Kind::Evoker).alive(), "the evoker lives");
    let after = healths(&p);
    assert!(after.1 < before.1, "the fangs did not bite");
    assert_eq!(after.0, before.0, "the ally is hurt");
    finish(p, dir);
}

/// The rider of a cube sits 1/64 of a block into it for each step of its size.
#[test]
fn a_cube_carries_its_rider_a_little_lower() {
    let (mut p, dir) = open("m15-cube-seat");
    let mut slime = p.s.new_mob(Kind::Slime, [4.5, -60.0, 0.5], 0.0);
    slime.cube.size = 4;
    let seat = p.s.seat_of(&slime, 0, None);
    close(seat[1], -60.0 + f64::from(slime.height()) - 4.0 / 64.0 - 0.6, "seat on a big slime");
    finish(p, dir);
}

/// What a lid moves besides a stuck arrow: a snowball in flight and a bobber, not a shulker's
/// bullet, which has no physics.
#[test]
fn a_lid_moves_a_snowball_and_a_bobber_but_no_bullet() {
    let (mut p, dir) = open("m15-lid-projectiles");
    cmd(&mut p, "summon minecraft:shulker 4.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    cmd(&mut p, "summon minecraft:snowball 4.3 -58.9 0.5 {NoGravity:1b}");
    cmd(&mut p, "summon minecraft:shulker_bullet 4.7 -58.9 0.5");
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] =
        Some(crate::player::Stack { id: "minecraft:fishing_rod".into(), count: 1, components: None });
    assert!(p.s.fishing_rod_use(0), "bobber not cast");
    p.s.proj.hooks[0].as_mut().expect("bobber").p.pos = [4.5, -58.9, 0.5];
    let area = rc_physics::Aabb { min: [4.0, -59.0, 0.0], max: [5.0, -58.5, 1.0] };
    with_mob(&mut p, Kind::Shulker, |p, m| p.s.shulker_shove(Some(m), &area, [0.0, 0.25, 0.0]));
    let y = |k: PKind| p.s.proj.list.iter().find(|a| a.kind == k).expect("projectile").pos[1];
    close(y(PKind::Snowball), -58.65, "snowball");
    close(y(PKind::ShulkerBullet), -58.9, "bullet");
    close(p.s.proj.hooks[0].as_ref().expect("bobber").p.pos[1], -58.65, "bobber");
    finish(p, dir);
}

/// A mob that comes with a scale is measured without it while its compound is read: it grows at the
/// end of its first tick, moved out of the wall it was put against, whether summoned, read back
/// from the disk or arrived from another world. One the game measures again while reading (a baby, a
/// large phantom, salmon or puffed pufferfish) is already that big: it stays in the wall. Before:
/// all of them stayed in it.
#[test]
fn a_mob_that_comes_with_a_scale_is_moved_out_of_the_wall() {
    const ALONE: &str = "NoAI:1b,NoGravity:1b,PersistenceRequired:1b";
    let (mut p, dir) = open("m15-scale-at-first");
    cmd(&mut p, "fill 6 -60 -8 8 -50 8 minecraft:stone");
    // Newest mob, and where its grown half width puts it against the wall.
    let newest = |p: &Probe| p.s.mobs.list.iter().max_by_key(|m| m.id).expect("a mob").clone();
    for (name, own, scale, moved) in [
        ("zombie", "", 2.0, true),
        ("zombie", "", 3.0, false), // more than 4 blocks high: the game looks for no place
        ("zombie", "", 1.0, false),
        ("zombie", "IsBaby:1b", 2.0, false),
        ("cow", "Age:-1000", 3.0, false),
        ("cow", "", 2.0, true),
        ("phantom", "size:0", 3.0, true),
        ("phantom", "size:2", 2.0, false),
        ("salmon", "type:\"large\"", 3.0, false),
        ("salmon", "type:\"medium\"", 3.0, true),
        ("pufferfish", "PuffState:0", 3.0, true),
        ("pufferfish", "PuffState:1", 3.0, false),
    ] {
        let what = format!("{name} {own} scale {scale}");
        let comma = if own.is_empty() { "" } else { "," };
        cmd(
            &mut p,
            &format!(
                "summon minecraft:{name} 5.5 -60 0.5 \
                 {{{ALONE},{own}{comma}attributes:[{{id:\"minecraft:scale\",base:{scale}d}}]}}"
            ),
        );
        assert_eq!(newest(&p).scale, 1.0, "{what}: measured before its first tick");
        game_ticks(&mut p, 1);
        let m = newest(&p);
        assert_eq!(m.scale, scale, "{what}");
        let edge = if moved { 6.0 - f64::from(m.width()) / 2.0 } else { 5.5 };
        close(m.pos()[0], edge, &what);
        close(m.pos()[1], -60.0, &what);
        p.s.mobs.get_mut(m.id).expect("mob").removed = true;
        game_ticks(&mut p, 1);
    }

    cmd(
        &mut p,
        &format!("summon minecraft:zombie 5.5 -60 0.5 {{{ALONE},attributes:[{{id:\"minecraft:scale\",base:2.0d}}]}}"),
    );
    p.s.save(true);
    let data = p.s.data.clone();
    drop(p);
    let mut p = reopen(&dir, data);
    close(the(&p, Kind::Zombie).pos()[0], 5.5, "read back");
    game_ticks(&mut p, 1);
    close(the(&p, Kind::Zombie).pos()[0], 5.4, "after its first tick back");
    // Grown for good: put in the wall it stays there, until another world makes it again.
    for (again, x) in [(false, 5.5), (true, 5.4)] {
        with_mob(&mut p, Kind::Zombie, |_, m| {
            m.set_pos([5.5, -60.0, 0.5]);
            if again {
                m.made_again();
            }
        });
        game_ticks(&mut p, 1);
        close(the(&p, Kind::Zombie).pos()[0], x, "put back in the wall");
    }
    finish(p, dir);
}

/// The sonic boom of a warden leaves from its chest, twice as high on one twice as big: the line of
/// particles and the push on the target start there. Before: always 1.6 above its feet.
#[test]
fn the_sonic_boom_leaves_from_the_chest_of_a_big_warden() {
    let (mut p, dir) = open("m15-sonic");
    for scale in [1.0, 2.0] {
        let mut w = p.s.new_mob(Kind::Warden, [4.5, -60.0, 0.5], 0.0);
        w.attrs.by_name_mut("minecraft:scale").expect("scale").base = scale;
        w.refresh_scale();
        let cow = p.s.new_mob(Kind::Cow, [10.5, -60.0, 0.5], 0.0);
        let id = cow.id;
        // What the hit alone does to its speed.
        let mut hit = cow.clone();
        assert!(p.s.mob_hurt_by(&mut hit, &w, "minecraft:sonic_boom", 10.0), "setup: not hurt");
        let chest = [4.5, -60.0 + f64::from(1.6f32) * scale, 0.5];
        let to = [10.5 - chest[0], cow.eye_y() - chest[1], 0.0];
        let way = crate::mobs::mth::normalize(to);
        p.s.add_mob(cow);
        let mut b = w.bm.brain.take().expect("brain");
        b.mem.attack.set(Ent::Mob(id));
        let _ = p.take_events();
        crate::mobs::recent::warden::sonic_tick(&mut p.s, &mut w, &mut b);
        let events = p.take_events();
        let first = events.iter().find_map(|e| if let Event::Particles(l) = e { Some(l.pos) } else { None });
        let first = first.expect("no particle");
        let cow = p.s.mobs.get_mut(id).expect("cow");
        for (k, push) in [2.5, 0.5, 2.5].into_iter().enumerate() {
            close(first[k], chest[k] + way[k], "first particle");
            close(cow.vel[k] - hit.vel[k], way[k] * push, "push");
        }
        cow.removed = true;
        game_ticks(&mut p, 1);
    }
    finish(p, dir);
}
