//! Survival of the player against the official game (`tools/compare/scenes/survival`): the order of
//! its tick, its body on the server's side, what its death and its respawn leave.

use rc_client::Event;
use rc_text::{Arg, Component, Content};

use crate::blocks::probe::Probe;
use crate::input::Input;
use crate::mobs::explode::Blast;
use crate::mobs::mob::Ent;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::projectiles::{PKind, Pickup};

/// The ground of a flat world.
const G: f64 = -60.0;

fn stack(id: &str) -> Option<Stack> {
    Some(Stack { id: id.into(), count: 1, components: None })
}

/// Key of a translated text and what fills it, colours and clicks aside.
fn words(c: &Component) -> String {
    match &c.content {
        Content::Translate { key, with, .. } => {
            let with: Vec<String> =
                with.iter().map(|a| if let Arg::Component(c) = a { words(c) } else { "?".into() }).collect();
            if with.is_empty() { key.to_string() } else { format!("{key}({})", with.join(";")) }
        }
        Content::Text(t) => t.clone(),
        _ => "?".into(),
    }
}

fn died_of(events: &[Event]) -> Option<String> {
    events.iter().find_map(|e| match e {
        Event::Died { message: Some(m), .. } => Some(words(m)),
        _ => None,
    })
}

fn accept(p: &mut Probe) {
    let id = p.s.teleport.expect("a teleport to accept").0;
    p.s.handle(Input::AcceptTeleport { id });
}

/// Hunger is worked out last: hurt at full health, the player counts towards its healing from that
/// very tick. Before: from the next one, every natural healing one tick late.
#[test]
fn hunger_sees_the_damage_of_its_own_tick() {
    let (mut p, _dir) = new_world("cp09-hunger");
    p.s.life.vit.fire = 20;
    p.s.vitals_tick();
    assert_eq!(p.s.life.vit.health, 19.0, "setup: burnt");
    assert_eq!(p.s.life.vit.food_timer, 1);
}

/// Healing by hunger costs exhaustion to the invulnerable too, unlike what they do.
#[test]
fn healing_tires_the_invulnerable_too() {
    let (mut p, _dir) = new_world("cp09-creative-heal");
    p.s.game_mode = 1;
    (p.s.life.vit.health, p.s.life.vit.food, p.s.life.vit.saturation) = (10.0, 20, 6.0);
    p.s.life.vit.food_timer = 9;
    p.s.vitals_tick();
    assert_eq!(p.s.life.vit.health, 11.0, "setup: healed");
    assert_eq!(p.s.life.vit.exhaustion, 6.0);
}

/// The effects of a dead player run down on its death screen, as long as it has not respawned.
#[test]
fn the_effects_of_the_dead_run_down() {
    let (mut p, _dir) = new_world("cp09-dead-effects");
    let _ = run(&mut p, "effect give @p minecraft:speed 100 0");
    let _ = run(&mut p, "kill @p");
    let left = |p: &Probe| p.s.life.fx.get("minecraft:speed").expect("still under speed").dur;
    let before = left(&p);
    for _ in 0..5 {
        p.s.vitals_tick();
    }
    assert_eq!(left(&p), before - 5);
}

/// Dead, the player no longer burns, but a counter under zero (before the first burn) stays; its frost is gone and its level of experience is on the death screen until it respawns, lost then
/// unless the inventory is kept. Before: the level fell to 0 at once.
#[test]
fn what_death_takes_at_once_and_what_the_respawn_takes() {
    let (mut p, _dir) = new_world("cp09-death");
    for (keep, fire) in [("false", 100), ("true", -20)] {
        // Not `run`: the command returns the value, 0 when it is "false".
        let src = p.s.server_source();
        let _ = p.s.perform(src, &format!("gamerule keep_inventory {keep}"));
        let v = &mut p.s.life.vit;
        (v.xp_level, v.xp_progress, v.xp_total, v.fire, v.ticks_frozen) = (7, 0.5, 80, fire, 30);
        p.s.held = 3;
        let _ = run(&mut p, "kill @p");
        let v = &p.s.life.vit;
        assert!(v.dead, "setup: dead");
        assert_eq!((v.xp_level, v.fire, v.ticks_frozen), (7, fire.min(0), 0), "dead, keep {keep}");
        p.s.perform_respawn();
        let kept = keep == "true";
        assert_eq!((p.s.life.vit.xp_level, p.s.held), if kept { (7, 3) } else { (0, 0) }, "back, keep {keep}");
        p.s.teleport = None;
        p.s.loaded = true;
    }
}

/// The invulnerability left by a hit stops counting once the dead player has left the world, and
/// the respawned one is another: no last damage, a new age.
#[test]
fn the_respawned_player_is_a_new_one() {
    let (mut p, _dir) = new_world("cp09-new-player");
    let _ = run(&mut p, "damage @p 100 minecraft:magic");
    assert!(p.s.life.vit.dead && p.s.life.vit.cooldown == 20, "setup: just dead");
    p.s.life.vit.cooldown = 40;
    for _ in 0..30 {
        p.s.player_world_rest();
        p.s.vitals_tick();
    }
    assert_eq!(p.s.life.vit.cooldown, 20, "stopped with the removal, 20 ticks after the death");
    p.s.life.vit.last_hurt = 100.0;
    p.s.perform_respawn();
    let v = &p.s.life.vit;
    assert_eq!((v.last_hurt, v.age, v.cooldown), (0.0, 0, 0));
}

/// Its client keeps the first slot of a respawned player: nothing tells it another, not even with
/// the inventory kept.
#[test]
fn a_respawn_does_not_send_the_selected_slot() {
    let (mut p, _dir) = new_world("cp09-slot");
    p.s.held = 4;
    let _ = run(&mut p, "kill @p");
    p.s.perform_respawn();
    assert!(!p.take_events().iter().any(|e| matches!(e, Event::HeldSlot(_))));
}

/// A dead player gone from the world is not moved by a teleport command, which still names it.
#[test]
fn tp_leaves_the_dead_where_they_fell() {
    let (mut p, _dir) = new_world("cp09-tp-dead");
    let _ = run(&mut p, "kill @p");
    let _ = run(&mut p, "tp @p 3.5 -60 0.5");
    assert_eq!(p.s.pos, [3.5, G, 0.5], "dead but still in the world: moved");
    for _ in 0..20 {
        p.s.vitals_tick();
    }
    let _ = run(&mut p, "tp @p 8.5 -60 0.5");
    assert_eq!(p.s.pos, [3.5, G, 0.5]);
}

/// Once its client has accepted a teleport, the player is in the air until its own tick finds the
/// ground under it: a fall is over, a jump asked in between is none.
#[test]
fn the_ground_is_found_again_after_a_teleport() {
    let (mut p, _dir) = new_world("cp09-ground");
    for _ in 0..2 {
        p.s.vitals_tick(); // its weight on the ground
    }
    p.s.teleport_to([4.5, G, 0.5]);
    accept(&mut p);
    assert!(!p.s.on_ground, "accepted: nothing says it stands");
    p.s.vitals_tick();
    assert!(!p.s.on_ground, "its velocity gone, its body has not moved");
    p.s.vitals_tick();
    assert!(p.s.on_ground, "its body stands on the ground");
    assert_eq!(p.s.pos, [4.5, G, 0.5], "and moved nothing for its client");
}

/// A teleport asked by the player's own tick (chorus fruit, a bed left at dawn) only counts once its
/// client accepts it.
#[test]
fn a_teleport_of_its_own_tick_waits_for_the_client() {
    let (mut p, _dir) = new_world("cp09-chorus");
    p.s.slots[36] = stack("minecraft:chorus_fruit");
    p.s.held = 0;
    p.s.life.vit.food = 10;
    let from = p.s.pos;
    if !p.s.w8c_use_item(0) {
        p.s.on_use_item(0);
    }
    assert!(p.s.life.vit.using.is_some(), "setup: eating");
    let mut n = 0;
    while p.s.teleport.is_none() && n < 40 {
        p.s.vitals_tick();
        n += 1;
    }
    let to = p.s.teleport.expect("eaten: sent elsewhere").1;
    assert_ne!(to, from, "setup: elsewhere");
    assert_eq!(p.s.pos, from, "not yet");
    accept(&mut p);
    assert_eq!(p.s.pos, to);
}

/// Scaffolding lets through who is inside it: neither a movement down it nor standing up in it
/// meets an obstacle. Before: the player was sent back at each block of the descent.
#[test]
fn a_scaffolding_is_no_obstacle_to_who_is_in_it() {
    let (mut p, _dir) = new_world("cp09-scaffolding");
    p.run("setblock 2 -60 0 minecraft:scaffolding[distance=0]\nsetblock 2 -59 0 minecraft:scaffolding[distance=0]\nsetblock 2 -58 0 minecraft:scaffolding[distance=0]\n");
    p.s.pos = [2.5, -57.0, 0.5];
    p.s.last_good = p.s.pos;
    p.s.sneaking = true;
    let mut y = -57.0;
    while y > -59.9 {
        y -= 0.15;
        p.s.handle(Input::Move { pos: Some([2.5, y, 0.5]), rot: None, on_ground: false, horizontal_collision: false });
        assert!(p.s.teleport.is_none(), "sent back at {y}");
        assert_eq!(p.s.pos[1], y);
        p.s.vitals_tick();
    }
    p.s.sneaking = false;
    p.s.vitals_tick();
    assert_eq!(p.s.player_pose(), crate::mobs::PlayerPose::Standing, "room to stand up in it");
}

/// A ladder left in the air is where a deadly fall began, even when no movement was made on it.
#[test]
fn a_fall_remembers_the_ladder_of_the_last_tick() {
    let (mut p, _dir) = new_world("cp09-ladder");
    p.run("setblock 2 -30 0 minecraft:ladder[facing=west]\n");
    p.s.pos = [2.5, -30.0, 0.5];
    p.s.last_good = p.s.pos;
    p.s.on_ground = false;
    p.s.vitals_tick();
    p.s.pos = [2.5, -33.0, 0.5];
    p.s.life.vit.fall = 40.0;
    p.s.handle(Input::Move { pos: Some([2.5, -36.0, 0.5]), rot: None, on_ground: false, horizontal_collision: false });
    p.s.pos = [2.5, G + 0.5, 0.5];
    p.s.last_good = p.s.pos;
    let _ = p.take_events();
    p.s.handle(Input::Move { pos: Some([2.5, G, 0.5]), rot: None, on_ground: true, horizontal_collision: false });
    assert_eq!(died_of(&p.take_events()).as_deref(), Some("death.fell.accident.ladder(S3)"));
}

/// A broken piece of armour protects no more from the very next hit, before the tick which looks
/// at the equipment again.
#[test]
fn a_broken_armour_stops_protecting_at_once() {
    let (mut p, _dir) = new_world("cp09-armour");
    p.s.slots[6] = stack("minecraft:iron_chestplate");
    p.s.equipment_tick();
    let armor = |p: &Probe| p.s.player_attribute("minecraft:armor");
    assert_eq!(armor(&p), 6.0, "setup: worn");
    p.s.hurt_item(6, 10_000);
    assert!(p.s.slots[6].is_none(), "setup: broken");
    assert_eq!(armor(&p), 0.0);
}

/// Items leave the player's hand with the game's single-precision constants and sines.
#[test]
fn a_dropped_item_starts_like_the_game_s() {
    let (mut p, _dir) = new_world("cp09-drop");
    p.s.drop_from_player_with(stack("minecraft:dirt").expect("a stack"), true);
    let d = p.s.life.drops.last().expect("dropped");
    assert_eq!(d.pos[1], p.s.player_eye_y() - f64::from(0.3f32));
    assert_eq!(d.vel[1], f64::from(0.2f32));
}

/// Runs `kills` on a player of one health point; how its death is told ("" when it lives).
fn told(p: &mut Probe, kills: impl FnOnce(&mut Probe)) -> String {
    p.s.life.vit.health = 1.0;
    p.s.life.vit.cooldown = 0;
    p.s.life.vit.fire = -20;
    let _ = p.take_events();
    kills(p);
    let died = died_of(&p.take_events()).unwrap_or_default();
    p.s.mobs.player_hurt_by_player = None;
    p.s.mobs.player_hurt_by = None;
    if p.s.life.vit.dead {
        p.s.perform_respawn();
    }
    (p.s.teleport, p.s.loaded, p.s.pos) = (None, true, [0.5, G, 0.5]);
    let _ = p.take_events();
    died
}

/// Runs a server command, its events left to be read.
fn command(p: &mut Probe, text: &str) {
    let src = p.s.server_source();
    assert!(p.s.perform(src, text).0, "command refused: {text}");
}

/// Summons `what` and ticks the world until the player dies of it, 40 ticks at most.
fn summoned(p: &mut Probe, what: &str) {
    command(p, &format!("summon {what}"));
    for _ in 0..40 {
        if p.s.life.vit.dead {
            break;
        }
        p.s.tick += 1;
        p.s.game_tick();
    }
}

/// A zombie kept away from the player, and its hit: for five seconds it gets the credit of the
/// deaths nothing else explains.
fn zombie(p: &mut Probe) {
    let _ = run(p, "summon zombie 12.5 -60 12.5 {NoAI:1b,Silent:1b,PersistenceRequired:1b,equipment:{head:{id:\"minecraft:stone\"}}}");
}

fn zombie_hits(p: &mut Probe) {
    p.s.life.vit.health = 20.0;
    let _ = run(p, "damage @p 1 minecraft:mob_attack by @e[type=zombie,limit=1]");
    p.s.life.vit.health = 1.0;
    p.s.life.vit.cooldown = 0;
}

fn mine(p: &Probe) -> String {
    let u = p.s.uuid;
    let [a, b, c, d] = [96, 64, 32, 0].map(|s| (u >> s) as u32 as i32);
    format!("Owner:[I;{a},{b},{c},{d}]")
}

/// Killed by a thing nobody is behind, the death message names that very thing: the spectral arrow
/// of a dispenser and not just an arrow, a shulker bullet, whatever name it was given. Before: the
/// name was guessed from the kind of damage.
#[test]
fn a_death_names_the_thing_nobody_is_behind() {
    let (mut p, _dir) = new_world("cp09-named");
    let down = "0.5 -56.5 0.5 {Motion:[0.0,-1.0,0.0],damage:6.0d";
    for (what, message) in [
        (format!("arrow {down}}}"), "death.attack.arrow(S3;entity.minecraft.arrow)"),
        (format!("spectral_arrow {down}}}"), "death.attack.arrow(S3;entity.minecraft.spectral_arrow)"),
        (format!("arrow {down},CustomName:\"Bob\"}}"), "death.attack.arrow(S3;Bob)"),
        (format!("trident {down}}}"), "death.attack.trident(S3;entity.minecraft.trident)"),
    ] {
        assert_eq!(told(&mut p, |p| summoned(p, &what)), message, "{what}");
    }
    let nobody = told(&mut p, |p| {
        let _ = p.s.hurt("minecraft:arrow", 5.0);
    });
    assert_eq!(nobody, "death.attack.arrow(S3)", "no thing: nothing named");
    let by_command = told(&mut p, |p| {
        let _ = run(p, "summon arrow 12.5 -60 2.5");
        command(p, "damage @p 5 minecraft:arrow by @e[type=arrow,limit=1]");
    });
    assert_eq!(by_command, "death.attack.arrow(S3;entity.minecraft.arrow)");
}

/// The mob that hurt the player just before is never named in the place of the thing that kills:
/// only a death without any thing goes to it. Before: "burned to death while fighting Zombie" for the
/// fireball of a dispenser, "blown up by Zombie" for the TNT of a circuit.
#[test]
fn a_thing_that_kills_hides_the_last_attacker() {
    let (mut p, _dir) = new_world("cp09-thing-first");
    zombie(&mut p);
    let hit_then = |p: &mut Probe, what: &str| {
        told(p, |p| {
            zombie_hits(p);
            summoned(p, what);
        })
    };
    let fireball = hit_then(&mut p, "small_fireball 0.5 -57 0.5 {Motion:[0.0,-0.5,0.0]}");
    assert_eq!(fireball, "death.attack.onFire(S3;entity.minecraft.small_fireball)");
    let tnt = hit_then(&mut p, "tnt 0.5 -60 1.5 {fuse:1s}");
    assert_eq!(tnt, "death.attack.explosion(S3;entity.minecraft.tnt)");
    let cart = hit_then(&mut p, "tnt_minecart 0.5 -60 2.5 {TNTFuse:1,CustomName:\"Bob\"}");
    assert_eq!(cart, "death.attack.explosion(S3;Bob)");
    let mut hurt_by = |ty: &'static str, kind| {
        told(&mut p, |p| {
            zombie_hits(p);
            let thing = p.s.test_proj(kind);
            let _ = p.s.proj_damage(&thing, Ent::Player, ty, 5.0, None, (1.0, 0.0));
        })
    };
    let bullet = hurt_by("minecraft:mob_projectile", PKind::ShulkerBullet);
    assert_eq!(bullet, "death.attack.mob(S3;entity.minecraft.shulker_bullet)");
    let skull = hurt_by("minecraft:magic", PKind::WitherSkull);
    assert_eq!(skull, "death.attack.magic.player(S3;entity.minecraft.zombie)", "nobody's magic");
    let crystal = told(&mut p, |p| {
        zombie_hits(p);
        let _ = run(p, "summon end_crystal 0.5 -60 3.5");
        command(p, "damage @e[type=end_crystal,limit=1] 1");
    });
    assert_eq!(crystal, "death.attack.explosion(S3;entity.minecraft.end_crystal)");
    // No entity explodes: still the zombie's.
    let centre = [0.5, G, 3.5];
    let nothing = told(&mut p, |p| {
        zombie_hits(p);
        p.s.explode_with(None, None, None, centre, 5.0, false, "minecraft:explosion", Blast::None(false));
    });
    assert_eq!(nothing, "death.attack.explosion.player(S3;entity.minecraft.zombie)");
}

/// Its own arrow, potion or cloud kills the player: it is the author of its death, named with the
/// item it holds when that has a name. Before: "shot by Arrow".
#[test]
fn a_player_is_the_author_of_its_own_projectiles() {
    let (mut p, _dir) = new_world("cp09-own");
    let owner = mine(&p);
    let arrow = format!("arrow 0.5 -56.5 0.5 {{Motion:[0.0,-1.0,0.0],damage:6.0d,LeftOwner:1b,{owner}}}");
    assert_eq!(told(&mut p, |p| summoned(p, &arrow)), "death.attack.arrow(S3;S3)");
    let harming = "{id:\"minecraft:splash_potion\",components:{\"minecraft:potion_contents\":\"minecraft:harming\"}}";
    let potion = format!("splash_potion 0.5 -57 0.5 {{Motion:[0.0,-0.5,0.0],LeftOwner:1b,Item:{harming},{owner}}}");
    assert_eq!(told(&mut p, |p| summoned(p, &potion)), "death.attack.indirectMagic(S3;S3)");
    let cloud = "area_effect_cloud 0.5 -60 0.5 {Radius:3f,Duration:40,WaitTime:0,potion_contents:\"minecraft:harming\"";
    assert_eq!(told(&mut p, |p| summoned(p, &format!("{cloud},{owner}}}"))), "death.attack.indirectMagic(S3;S3)");
    assert_eq!(
        told(&mut p, |p| summoned(p, &format!("{cloud}}}"))),
        "death.attack.indirectMagic(S3;entity.minecraft.area_effect_cloud)",
        "nobody's"
    );
    let thrown = potion.replace(&format!(",{owner}"), "");
    assert_eq!(
        told(&mut p, |p| summoned(p, &thrown)),
        "death.attack.indirectMagic(S3;entity.minecraft.splash_potion)",
        "nobody's"
    );
    let named = told(&mut p, |p| {
        let _ = run(p, "item replace entity @p weapon.mainhand with bow[custom_name=\"Bow of Bob\"]");
        summoned(p, &arrow);
    });
    assert!(named.starts_with("death.attack.arrow.item(S3;S3;"), "{named}");
}

/// Hurt by its own arrow, the player is its own last attacker for five seconds: what kills it then is
/// told "whilst fighting" itself, and counts as killed by a player without a kill for anybody.
#[test]
fn a_player_gets_the_credit_of_its_own_arrow() {
    let (mut p, _dir) = new_world("cp09-own-credit");
    let mut arrow = p.s.test_proj(PKind::Arrow);
    arrow.owner = Some(p.s.uuid);
    p.s.life.vit.health = 20.0;
    assert!(p.s.proj_damage(&arrow, Ent::Player, "minecraft:arrow", 1.0, Some(Ent::Player), (1.0, 0.0)));
    p.s.life.vit.cooldown = 0;
    let _ = p.take_events();
    let _ = p.s.hurt("minecraft:cactus", 50.0);
    assert_eq!(died_of(&p.take_events()).as_deref(), Some("death.attack.cactus.player(S3;S3)"));
    assert_eq!(p.s.stat_value("minecraft:killed_by", "minecraft:player"), 1);
    assert_eq!(p.s.stat_value("minecraft:custom", "minecraft:player_kills"), 0);
}

/// Players may not hurt each other: nor themselves. The player's own arrow flies through it, its
/// potion does nothing.
#[test]
fn without_pvp_a_player_does_not_hurt_itself() {
    let (mut p, _dir) = new_world("cp09-own-pvp");
    crate::nbtio::set(&mut p.s.rules, "minecraft:pvp", rc_proto::nbt::Nbt::Byte(0));
    let mut arrow = p.s.test_proj(PKind::Arrow);
    (arrow.owner, arrow.left_owner) = (Some(p.s.uuid), true);
    (arrow.pos, arrow.vel) = ([0.5, G + 3.5, 0.5], [0.0, -0.5, 0.0]);
    let id = arrow.id;
    p.s.proj_add(arrow);
    let mut landed = false;
    for _ in 0..30 {
        p.s.game_tick();
        p.s.tick += 1;
        let Some(a) = p.s.proj.list.iter().find(|a| a.id == id && !a.removed) else { break };
        assert!(a.vel[1] <= 0.0, "bounced off the player: {:?}", a.vel);
        landed |= a.in_ground;
    }
    assert!(landed, "in the ground under the player");
    p.s.instant_on(Ent::Player, "minecraft:instant_damage", 0, 1.0, Some(Some(Ent::Player)), None);
    assert_eq!(p.s.life.vit.health, 20.0);
}

/// The death of a pet is told to its owner by the same rule: the thing that killed it, by its name.
#[test]
fn the_death_of_a_pet_names_the_thing() {
    let (mut p, _dir) = new_world("cp09-pet");
    let owner = mine(&p);
    let _ = run(&mut p, &format!("summon wolf 6.5 -60 6.5 {{NoAI:1b,Health:1f,{owner}}}"));
    let wolf = p.s.mobs.list.iter().next().expect("a wolf").id;
    let arrow = p.s.test_proj(PKind::SpectralArrow);
    let _ = p.take_events();
    assert!(p.s.proj_damage(&arrow, Ent::Mob(wolf), "minecraft:arrow", 50.0, None, (1.0, 0.0)));
    let said = p.take_events().iter().find_map(|e| match e {
        Event::Chat { component, .. } => Some(words(component)),
        _ => None,
    });
    assert_eq!(said.as_deref(), Some("death.attack.arrow(entity.minecraft.wolf;entity.minecraft.spectral_arrow)"));
}

/// A player whose client still loads the world picks up what lies at its feet and draws the orbs:
/// the wait only spares it damage. One who is not in the world takes nothing.
#[test]
fn a_player_whose_client_loads_picks_up() {
    let (mut p, _dir) = new_world("cp09-loading-pickup");
    let at = [0.5, G, 0.5];
    let lay = |p: &mut Probe| {
        p.s.spawn_item(at, [0.0; 3], stack("minecraft:dirt").expect("a stack"), 0);
        p.s.spawn_orbs(at, 1);
        let mut arrow = p.s.test_proj(PKind::Arrow);
        (arrow.pos, arrow.in_ground, arrow.shake, arrow.pickup) = (at, true, 0, Pickup::Allowed);
        p.s.proj_add(arrow);
    };
    let left = |p: &Probe| {
        let s = &p.s;
        let drops = s.life.drops.iter().filter(|d| !d.is_removed()).count();
        let orbs = s.life.orbs.iter().filter(|o| !o.is_removed()).count();
        (drops, orbs, s.proj.list.iter().filter(|a| !a.removed).count())
    };
    lay(&mut p);
    p.s.with_player_absent(|s| {
        s.pos = at;
        s.pick_up_touched_drops();
        s.proj_player_touch();
    });
    assert_eq!(left(&p), (1, 1, 1), "absent");
    p.s.loaded = false;
    p.s.joined_tick = p.s.tick;
    let mut seen = Vec::new();
    p.s.orb_followers(&mut seen);
    assert!(!seen[0].spectator, "orbs fly to it");
    p.s.pick_up_touched_drops();
    p.s.proj_player_touch();
    assert_eq!(left(&p), (0, 0, 0), "still loading");
}

/// A block fallen on the head pushes the player like any blow, and the death message holds its name.
/// Before: no push, no name.
#[test]
fn a_block_fallen_on_the_head_pushes_and_is_named() {
    let (mut p, _dir) = new_world("cp09-anvil");
    let mut falls = |health: f32| {
        (p.s.life.vit.health, p.s.life.vit.cooldown, p.s.on_ground) = (health, 0, true);
        p.s.mobs.player_vel = [0.0; 3];
        let _ = run(
            &mut p,
            "summon falling_block 0.7 -57 0.5 {Time:1,BlockState:{Name:\"minecraft:pointed_dripstone\"},HurtEntities:1b,FallHurtAmount:1f,FallHurtMax:5}",
        );
        for _ in 0..30 {
            p.s.tick_sim_entities();
        }
        (p.s.life.vit.health < health, p.s.mobs.player_vel, died_of(&p.take_events()))
    };
    let (hurt, pushed, _) = falls(20.0);
    assert!(hurt, "setup: hurt by the fall");
    assert!(pushed[0] < 0.0 && pushed[1] > 0.3, "away from the block and up: {pushed:?}");
    let (_, _, told) = falls(1.0);
    let name = "entity.minecraft.falling_block_type(block.minecraft.pointed_dripstone)";
    assert_eq!(told, Some(format!("death.attack.fallingStalactite(S3;{name})")));
}

/// A teleport takes away the velocity the server holds for the player, but for what the client last
/// moved by on the axes it keeps.
#[test]
fn a_teleport_restarts_the_velocity() {
    let (mut p, _dir) = new_world("cp09-teleport-velocity");
    p.s.mobs.player_vel = [0.5, -1.5, 0.5];
    p.s.proj_player.known_move = [0.1, -0.2, 0.3];
    p.s.send_relative_teleport([4.5, G, 0.5], 0.0, 0.0, crate::dims::rel::DELTA);
    assert_eq!(p.s.mobs.player_vel, [0.1, -0.2, 0.3], "momentum kept: the client's");
    p.s.teleport_to([4.5, G, 0.5]);
    assert_eq!(p.s.mobs.player_vel, [0.0; 3]);
}

/// A body which does not move vertically keeps its ground: just respawned, the player stands on none
/// until its weight finds it, one tick later.
#[test]
fn the_ground_of_a_new_player_takes_a_tick() {
    let (mut p, _dir) = new_world("cp09-respawn-ground");
    p.s.on_ground = true;
    p.s.vitals_tick();
    assert!(p.s.on_ground, "no speed yet: nothing learnt");
    let _ = run(&mut p, "kill @p");
    p.s.perform_respawn();
    let mut seen = Vec::new();
    for _ in 0..2 {
        p.s.vitals_tick();
        seen.push(p.s.on_ground);
    }
    assert_eq!(seen, [false, true]);
}

/// A bolt draws its UUID from its own generator, as every entity of the game: two bolts are told
/// apart by it from one world to the next.
#[test]
fn a_bolt_draws_its_uuid() {
    let (mut p, _dir) = new_world("cp09-bolt");
    let _ = run(&mut p, "summon lightning_bolt 9.5 -60 9.5");
    let uuid = p.s.mobs.mounts.bolts.last().expect("struck").uuid;
    assert_eq!((uuid >> 76 & 15, uuid >> 62 & 3), (4, 2), "version and variant of a drawn one: {uuid:032x}");
    assert_ne!(uuid as u64 & (u64::MAX >> 2), 0);
}

/// The next movement its client tells takes the player out of what holds it for the server too: its
/// velocity is lost, so its body finds no ground in that tick.
#[test]
fn a_told_movement_frees_a_held_body() {
    let (mut p, _dir) = new_world("cp09-held");
    let _ = run(&mut p, "setblock 0 -60 0 sweet_berry_bush[age=0]");
    p.s.on_ground = false;
    p.s.pos = [0.5, G + 0.5, 0.5];
    p.s.last_good = p.s.pos;
    p.s.mobs.player_vel = [0.0, -0.5, 0.0];
    p.s.vitals_tick();
    assert!(p.s.mobs.player_vel[1] < 0.0, "setup: falling into the bush");
    p.s.on_move(Some([0.5, G + 0.4, 0.5]), None, false, false);
    assert_eq!(p.s.mobs.player_vel, [0.0; 3]);
    p.s.vitals_tick();
    assert!(!p.s.on_ground);
}

/// Accepting a teleport counts as a movement to the same place: the client is known to stand still,
/// and what held its body lets it go at once.
#[test]
fn a_teleport_accepted_is_a_movement_of_nothing() {
    let (mut p, _dir) = new_world("cp09-accept");
    let _ = run(&mut p, "setblock 0 -60 0 cobweb");
    p.s.vitals_tick();
    p.s.teleport_to([4.5, G, 0.5]);
    p.s.proj_player.known_move = [0.1, -0.2, 0.3];
    p.s.mobs.player_vel = [0.0, -0.5, 0.0];
    accept(&mut p);
    assert_eq!(p.s.proj_player.known_move, [0.0; 3]);
    assert_eq!(p.s.mobs.player_vel, [0.0; 3], "out of the web");
}

/// The look a client sends while it still loads the world is ignored like its movements.
#[test]
fn a_look_sent_while_loading_is_ignored() {
    let (mut p, _dir) = new_world("cp09-loading-look");
    (p.s.loaded, p.s.joined_tick) = (false, p.s.tick);
    (p.s.yaw, p.s.pitch, p.s.on_ground) = (0.0, 0.0, false);
    p.s.on_move(None, Some((90.0, 45.0)), true, false);
    assert_eq!((p.s.yaw, p.s.pitch, p.s.on_ground), (0.0, 0.0, false));
}

/// Before its client has loaded the world, a player only takes no damage: its effects, its hunger
/// and its body already tick.
#[test]
fn a_player_whose_client_loads_still_ticks() {
    let (mut p, _dir) = new_world("cp09-loading");
    let _ = run(&mut p, "effect give @p speed 10");
    p.s.loaded = false;
    p.s.joined_tick = p.s.tick;
    let left = |p: &Probe| p.s.life.fx.get("minecraft:speed").map(|e| e.dur);
    let before = left(&p);
    p.s.vitals_tick();
    assert_eq!(left(&p), before.map(|t| t - 1));
    assert!(!p.s.hurt("minecraft:generic", 1.0), "but is not hurt");
}
