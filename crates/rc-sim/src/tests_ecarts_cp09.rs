//! Survival of the player against the official game (`tools/compare/scenes/survival`): the order of
//! its tick, its body on the server's side, what its death and its respawn leave.

use rc_client::Event;
use rc_text::{Arg, Component, Content};

use crate::blocks::probe::Probe;
use crate::input::Input;
use crate::mobs::mob::Ent;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;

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

/// Killed by a thing nobody is behind, the death message names the thing: arrow of a dispenser,
/// splash potion of a dispenser, falling dripstone. Before: "shot by" nobody.
#[test]
fn a_death_names_the_thing_nobody_is_behind() {
    let (mut p, _dir) = new_world("cp09-named");
    let mut dies = |hit: &dyn Fn(&mut Probe)| {
        p.s.life.vit.health = 1.0;
        p.s.life.vit.cooldown = 0;
        hit(&mut p);
        let died = died_of(&p.take_events());
        p.s.perform_respawn();
        (p.s.teleport, p.s.loaded) = (None, true);
        let _ = p.take_events();
        died.unwrap_or_default()
    };
    let shot = dies(&|p| {
        let _ = p.s.proj_damage(Ent::Player, "minecraft:arrow", 5.0, None, (1.0, 0.0));
    });
    assert_eq!(shot, "death.attack.arrow(S3;entity.minecraft.arrow)");
    let told = dies(&|p| {
        let _ = p.s.hurt("minecraft:arrow", 5.0);
    });
    assert_eq!(told, "death.attack.arrow(S3)", "no thing: nothing named");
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
