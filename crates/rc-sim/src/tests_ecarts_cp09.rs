//! Survival of the player against the official game (`tools/compare/scenes/survival`): the order of
//! its tick, its body on the server's side, what its death and its respawn leave.

use rc_client::Event;
use rc_data::PropKey;
use rc_proto::nbt::Nbt;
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

/// While its client loads the world, the player's compass already loses its broken lodestone, its
/// map is already sent and the pearls of its file already fly.
#[test]
fn what_a_loading_player_carries_ticks() {
    let (mut p, _dir) = new_world("cp09-loading-items");
    let _ = run(&mut p, "item replace entity @p hotbar.0 with compass[lodestone_tracker={target:{pos:[I;4,-60,4],dimension:\"overworld\"}}]");
    let map = p.s.map_create(0.0, 0.0, 0, true, false);
    let _ = run(&mut p, &format!("item replace entity @p hotbar.1 with filled_map[map_id={map}]"));
    p.s.held = 1;
    p.s.proj_player.pearls_read = true;
    p.s.proj_player.pending_pearls = vec![Nbt::Compound(vec![(
        "ender_pearl_dimension".into(),
        Nbt::String("t:nowhere".into()),
    )])];
    (p.s.loaded, p.s.joined_tick) = (false, p.s.tick);
    let target = |p: &Probe| {
        let tracker = crate::items::component(p.s.slots[36].as_ref()?, "minecraft:lodestone_tracker")?;
        tracker.get("target").cloned()
    };
    assert!(target(&p).is_some(), "setup: bound");
    let _ = p.take_events();
    p.s.lodestone_compass_tick();
    p.s.maps_tick();
    p.s.proj_restore_pearls();
    let map_sent = p.take_events().iter().any(|e| matches!(e, Event::MapData(m) if m.id == map));
    let done = [target(&p).is_none(), map_sent, p.s.proj_player.pending_pearls.is_empty()];
    assert_eq!(done, [true; 3], "compass, map, pearls");
}

/// A movement packet of the player's client.
fn moves(p: &mut Probe, pos: Option<[f64; 3]>, rot: Option<(f32, f32)>, on_ground: bool) {
    p.s.handle(Input::Move { pos, rot, on_ground, horizontal_collision: false });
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

/// The wear of a hit comes before the protection against it: the piece this very hit breaks takes
/// nothing off it.
#[test]
fn a_piece_the_hit_breaks_does_not_protect_from_it() {
    let (mut p, _dir) = new_world("cp09-armour-hit");
    let _ = run(&mut p, "item replace entity @p armor.chest with iron_chestplate[damage=239]");
    p.s.equipment_tick();
    assert_eq!(p.s.player_attribute("minecraft:armor"), 6.0, "setup: worn");
    assert!(p.s.hurt("minecraft:cactus", 5.0));
    assert!(p.s.slots[6].is_none(), "setup: broken");
    assert_eq!(p.s.life.vit.health, 15.0);
}

/// The equipment is looked at after the effects of the tick: a maximum of health just put in hand
/// lets the regeneration go further from the next tick only.
#[test]
fn the_equipment_counts_after_the_effects_of_its_tick() {
    let (mut p, _dir) = new_world("cp09-equipment-order");
    let _ = run(&mut p, "effect give @p regeneration 100 5");
    let _ = run(
        &mut p,
        "item replace entity @p hotbar.0 with stick[attribute_modifiers=[{type:\"max_health\",id:\"a:b\",amount:2,operation:\"add_value\",slot:\"mainhand\"}]]",
    );
    let mut seen = Vec::new();
    for _ in 0..2 {
        p.s.vitals_tick();
        seen.push(p.s.life.vit.health);
    }
    assert_eq!(seen, [20.0, 21.0]);
}

/// Killed in the air, the player stays where it died for the server, whatever its client goes on
/// sending: its fall, its look, its keys, an item dropped or eaten. Everything counts again once it
/// has respawned and its client has loaded.
#[test]
fn the_dead_stay_where_they_died_until_they_respawn() {
    let (mut p, _dir) = new_world("cp09-dead-moves");
    command(&mut p, "gamerule keep_inventory true");
    let _ = run(&mut p, "tp @p 0.5 -40 0.5");
    accept(&mut p);
    p.s.slots[36] = stack("minecraft:bread");
    let _ = run(&mut p, "kill @p");
    let body = |p: &Probe| (p.s.pos, p.s.yaw, p.s.pitch, p.s.on_ground);
    let ids = p.s.peer.ids();
    let (player_action, player_command) = (ids.player_action, ids.player_command);
    let drop_item = [player_action as u8, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let sprint = [player_command as u8, 0, 1, 0];
    let dead = body(&p);
    assert_eq!(dead.0, [0.5, -40.0, 0.5], "setup: in the air");
    moves(&mut p, Some([0.5, -41.0, 0.5]), None, false);
    moves(&mut p, None, Some((90.0, 45.0)), true);
    moves(&mut p, Some([0.5, G, 0.5]), Some((45.0, 10.0)), true);
    p.s.handle(Input::Keys(32));
    assert!(p.s.life_packet(&drop_item) && p.s.life_packet(&sprint), "setup: packets read");
    assert_eq!(body(&p), dead);
    assert!(!p.s.sneaking && !p.s.life.vit.sprinting);
    assert!(p.s.slots[36].is_some(), "nothing dropped");
    p.s.perform_respawn();
    accept(&mut p);
    let new = body(&p);
    moves(&mut p, None, Some((90.0, 45.0)), true);
    assert_eq!(body(&p), new, "its client still loads");
    p.s.handle(Input::Loaded);
    let there = [new.0[0] + 0.25, new.0[1], new.0[2]];
    moves(&mut p, Some(there), Some((90.0, 45.0)), true);
    p.s.handle(Input::Keys(32));
    assert_eq!(body(&p), (there, 90.0, 45.0, true));
    assert!(p.s.sneaking);
    assert!(p.s.life_packet(&drop_item) && p.s.life_packet(&sprint));
    assert!(p.s.slots[36].is_none() && p.s.life.vit.sprinting);
}

/// The new player holds no key, as far as its client has said: sneaking at its death, it stands.
#[test]
fn the_respawned_player_holds_no_key() {
    let (mut p, _dir) = new_world("cp09-respawn-keys");
    p.s.handle(Input::Keys(32));
    assert!(p.s.sneaking, "setup");
    let _ = run(&mut p, "kill @p");
    p.s.perform_respawn();
    assert_eq!((p.s.sneaking, p.s.prog.keys), (false, 0));
}

/// No command moves a player dead for long enough to have left the world.
#[test]
fn spreadplayers_leaves_the_dead_too() {
    let (mut p, _dir) = new_world("cp09-spread-dead");
    let _ = run(&mut p, "kill @p");
    for _ in 0..20 {
        p.s.vitals_tick();
    }
    let at = p.s.pos;
    command(&mut p, "spreadplayers 30 30 1 4 false @a");
    assert_eq!((p.s.pos, p.s.teleport.is_some()), (at, false));
}

/// A look alone is a movement of nothing: it takes the player's body out of a cobweb.
#[test]
fn a_look_alone_frees_a_held_body() {
    let (mut p, _dir) = new_world("cp09-look-web");
    let _ = run(&mut p, "setblock 0 -60 0 cobweb");
    p.s.vitals_tick();
    p.s.mobs.player_vel = [0.0, -0.5, 0.0];
    moves(&mut p, None, Some((90.0, 45.0)), true);
    assert_eq!(p.s.mobs.player_vel, [0.0; 3]);
}

/// Sent back by a wall, the player is on the ground if the movement down to there met some, not
/// because its client says so.
#[test]
fn a_refused_movement_finds_the_ground_by_itself() {
    let (mut p, _dir) = new_world("cp09-refused");
    let _ = run(&mut p, "fill 2 -60 -3 2 -50 3 stone");
    let from = |p: &mut Probe, y: f64, on_ground: bool| {
        (p.s.pos, p.s.on_ground, p.s.teleport) = ([0.5, y, 0.5], on_ground, None);
        p.s.last_good = p.s.pos;
    };
    for (y, was, to_y, told, then) in [
        (G + 0.2, false, G - 0.1, false, true), // reaches the ground on its way
        (G + 5.0, false, G + 4.5, true, false), // in the air, whatever is said
        (G, true, G, false, true),              // level: as before
    ] {
        from(&mut p, y, was);
        moves(&mut p, Some([4.5, to_y, 0.5]), None, told);
        assert!(p.s.teleport.is_some(), "setup: refused");
        assert_eq!(p.s.on_ground, then, "from {y} to {to_y}");
    }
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
    moves(&mut p, None, Some((90.0, 45.0)), true);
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

/// Seated (minecart on a rail, boat), the player stands on nothing, whatever it stood on when it got in:
/// the magma its feet reach under the vehicle leaves it alone. Before: hurt all along the ride,
/// its client then sending nothing but its look.
#[test]
fn a_seated_player_is_not_on_the_ground() {
    let (mut p, _dir) = new_world("cp09-seated");
    command(&mut p, "fill -1 -61 -1 1 -61 1 minecraft:magma_block");
    command(&mut p, "setblock 0 -60 0 minecraft:rail");
    for vehicle in ["minecart", "oak_boat"] {
        command(&mut p, &format!("summon minecraft:{vehicle} 0.5 {G} 0.5"));
        p.s.pos = [0.5, G, 0.5];
        p.s.on_ground = true;
        command(&mut p, &format!("ride @p mount @e[type=minecraft:{vehicle},limit=1]"));
        accept(&mut p);
        for _ in 0..15 {
            moves(&mut p, None, Some((90.0, 0.0)), false);
            p.s.player_world_rest();
            p.s.vitals_tick();
            assert!(!p.s.on_ground, "{vehicle}");
        }
        assert_eq!(p.s.life.vit.health, 20.0, "{vehicle}");
        command(&mut p, "ride @p dismount");
        command(&mut p, &format!("kill @e[type=minecraft:{vehicle}]"));
        p.s.teleport = None;
    }
}

/// The block under a dead player still feels it until it leaves the world. Before: it no longer
/// did from the death on.
#[test]
fn the_block_under_the_dead_still_feels_them() {
    let (mut p, _dir) = new_world("cp09-dead-ore");
    p.s.pos = [0.5, G, 0.5];
    p.s.on_ground = true;
    let _ = run(&mut p, "kill @p");
    command(&mut p, "setblock 0 -61 0 minecraft:redstone_ore");
    p.s.vitals_tick();
    assert!(p.s.life.vit.dead && p.s.on_ground, "setup: dead on the ground");
    assert_eq!(p.s.prop([0, -61, 0], PropKey::Lit), Some("true"));
}

/// The end credits give a new player too: its client starts from the first slot and nothing tells it
/// another; a change of world does.
#[test]
fn the_end_credits_do_not_send_the_selected_slot() {
    let (mut p, _dir) = new_world("cp09-credits-slot");
    let told = |p: &Probe| p.take_events().iter().any(|e| matches!(e, Event::HeldSlot(4)));
    p.s.held = 4;
    let _ = run(&mut p, "execute in minecraft:the_end run tp @p 100.5 60 0.5");
    p.s.held = 4;
    command(&mut p, "execute in minecraft:the_nether run tp @p 0.5 100 0.5");
    assert!(told(&p), "setup: told after a change of world");
    p.s.respawn_after_credits();
    assert!(!told(&p));
}

/// A teleport the client has not accepted is said again, under the next number, when a movement of
/// that client comes more than 20 ticks later; not to a client which loads, nor to one which says nothing.
#[test]
fn an_awaited_teleport_is_said_again_to_a_client_that_moves() {
    let (mut p, _dir) = new_world("cp09-repeat");
    let _ = run(&mut p, "tp @p 3.5 -60 3.5");
    let first = p.s.teleport.expect("setup: awaited").0;
    let said = |p: &Probe| {
        let of = |e: &Event| if let Event::Teleport(t) = e { Some(t.id) } else { None };
        p.take_events().iter().filter_map(of).collect::<Vec<_>>()
    };
    (p.s.loaded, p.s.joined_tick) = (false, p.s.tick);
    p.s.tick += 21;
    moves(&mut p, None, Some((90.0, 45.0)), true);
    assert!(said(&p).is_empty(), "it loads");
    p.s.loaded = true;
    p.s.game_tick();
    assert!(said(&p).is_empty(), "it says nothing");
    moves(&mut p, Some([0.5, G, 0.5]), Some((90.0, 45.0)), true);
    assert_eq!(said(&p), [first + 1]);
    moves(&mut p, None, Some((80.0, 45.0)), true);
    assert!(said(&p).is_empty(), "said just now");
    assert_eq!((p.s.pos, p.s.yaw), ([3.5, G, 3.5], 80.0));
    p.s.handle(Input::AcceptTeleport { id: first });
    assert!(p.s.teleport.is_some(), "the old number is worth nothing");
    accept(&mut p);
    assert!(p.s.teleport.is_none());
}

/// Takes away whatever is not a player, if anything is there.
fn clear(p: &mut Probe) {
    let src = p.s.server_source();
    let _ = p.s.perform(src, "kill @e[type=!player]");
}

/// Hurts the player with `hit`, then lets it die of a long fall; how that death is told.
fn hurt_then_falls(p: &mut Probe, hit: impl FnOnce(&mut Probe)) -> String {
    told(p, |p| {
        p.s.life.vit.health = 20.0;
        hit(p);
        assert!((0.1..20.0).contains(&p.s.life.vit.health), "setup: hurt, {}", p.s.life.vit.health);
        (p.s.life.vit.health, p.s.life.vit.cooldown, p.s.life.vit.fall) = (1.0, 0, 30.0);
        let _ = p.s.hurt("minecraft:fall", 27.0);
    })
}

/// An arrow, a trident or a fireball nobody shot, a block fallen on the head, the entity of
/// `damage ... by` are their own authors: the long fall that follows is their doing, by their name.
/// Before: "doomed to fall", and no name.
#[test]
fn a_thing_that_is_its_own_author_dooms_to_fall() {
    let (mut p, _dir) = new_world("cp09-doomed");
    let stone = "BlockState:{Name:\"minecraft:anvil\"},HurtEntities:1b,FallHurtAmount:1f,FallHurtMax:5";
    for (what, name) in [
        ("arrow 0.5 -56.5 0.5 {Motion:[0.0,-1.0,0.0],damage:2.0d}", "entity.minecraft.arrow"),
        ("spectral_arrow 0.5 -56.5 0.5 {Motion:[0.0,-1.0,0.0],damage:2.0d}", "entity.minecraft.spectral_arrow"),
        ("trident 0.5 -56.5 0.5 {Motion:[0.0,-1.0,0.0]}", "entity.minecraft.trident"),
        ("small_fireball 0.5 -57 0.5 {Motion:[0.0,-0.5,0.0]}", "entity.minecraft.small_fireball"),
        (
            &format!("falling_block 0.7 -57 0.5 {{Time:1,{stone}}}"),
            "entity.minecraft.falling_block_type(block.minecraft.anvil)",
        ),
    ] {
        let said = hurt_then_falls(&mut p, |p| {
            command(p, &format!("summon {what}"));
            for _ in 0..40 {
                if p.s.life.vit.health < 20.0 {
                    break;
                }
                p.s.tick += 1;
                p.s.game_tick();
            }
            clear(p);
        });
        assert_eq!(said, format!("death.fell.assist(S3;{name})"), "{what}");
    }
    let by_command = hurt_then_falls(&mut p, |p| {
        let _ = run(p, "summon snowball 12.5 -60 2.5 {NoGravity:1b,Motion:[0.1,0.0,0.0]}");
        command(p, "damage @p 2 minecraft:thrown by @e[type=snowball,limit=1]");
    });
    assert_eq!(by_command, "death.fell.assist(S3;entity.minecraft.snowball)", "its own author, whatever it is");
    let armed = hurt_then_falls(&mut p, |p| {
        let _ = run(p, "summon armor_stand 12.5 -60 4.5 {equipment:{mainhand:{id:\"stick\",components:{custom_name:\"Bob\"}}}}");
        command(p, "damage @p 2 minecraft:mob_attack by @e[type=armor_stand,limit=1]");
    });
    assert!(armed.starts_with("death.fell.assist.item(S3;entity.minecraft.armor_stand;"), "{armed}");
}

/// A potion, a cloud, a snowball, a shulker bullet, a rocket, a TNT nobody is behind have no author:
/// the fall that follows names nothing.
#[test]
fn a_thing_of_nobody_does_not_doom_to_fall() {
    let (mut p, _dir) = new_world("cp09-not-doomed");
    let harming = "{id:\"minecraft:splash_potion\",components:{\"minecraft:potion_contents\":\"minecraft:harming\"}}";
    for what in [
        format!("splash_potion 0.5 -57 0.5 {{Motion:[0.0,-0.5,0.0],Item:{harming}}}"),
        "area_effect_cloud 0.5 -60 0.5 {Radius:3f,Duration:40,WaitTime:0,potion_contents:\"minecraft:harming\"}".into(),
        "tnt 0.5 -60 5.5 {fuse:1s}".into(),
    ] {
        let said = hurt_then_falls(&mut p, |p| {
            command(p, &format!("summon {what}"));
            for _ in 0..40 {
                if p.s.life.vit.health < 20.0 {
                    break;
                }
                p.s.tick += 1;
                p.s.game_tick();
            }
            clear(p);
        });
        assert_eq!(said, "death.fell.killer(S3)", "{what}");
    }
    for (ty, kind) in [
        ("minecraft:thrown", PKind::Snowball),
        ("minecraft:mob_projectile", PKind::ShulkerBullet),
        ("minecraft:fireworks", PKind::Firework),
    ] {
        let said = hurt_then_falls(&mut p, |p| {
            let thing = p.s.test_proj(kind);
            assert!(p.s.proj_damage(&thing, Ent::Player, ty, 3.0, None, (1.0, 0.0)));
        });
        assert_eq!(said, "death.fell.killer(S3)", "{ty}");
    }
}

/// The same rule tells the fall of a pet.
#[test]
fn a_pet_is_doomed_to_fall_by_an_arrow_not_by_a_snowball() {
    let (mut p, _dir) = new_world("cp09-pet-doomed");
    let owner = mine(&p);
    for (kind, ty, message) in [
        (PKind::Arrow, "minecraft:arrow", "death.fell.assist(entity.minecraft.wolf;entity.minecraft.arrow)"),
        (PKind::Snowball, "minecraft:thrown", "death.fell.killer(entity.minecraft.wolf)"),
    ] {
        let _ = run(&mut p, &format!("summon wolf 6.5 -60 6.5 {{NoAI:1b,Health:8f,{owner}}}"));
        let wolf = p.s.mobs.list.iter().find(|m| m.alive()).expect("a wolf").id;
        let thing = p.s.test_proj(kind);
        assert!(p.s.proj_damage(&thing, Ent::Mob(wolf), ty, 1.0, None, (1.0, 0.0)));
        let _ = p.take_events();
        let k = p.s.mob_index(wolf).expect("still there");
        let mut m = p.s.mobs.list.take(k).expect("still there");
        (m.fall_distance, m.damage_cooldown) = (30.0, 0);
        assert!(p.s.mob_hurt(&mut m, "minecraft:fall", 50.0, None, None));
        p.s.mobs.list.put(k, m);
        let said = p.take_events().iter().find_map(|e| match e {
            Event::Chat { component, .. } => Some(words(component)),
            _ => None,
        });
        assert_eq!(said.as_deref(), Some(message));
    }
}

/// A movement sent back leaves what the server knew of the player's movement.
#[test]
fn a_refused_movement_is_not_a_known_movement() {
    let (mut p, _dir) = new_world("cp09-refused-known");
    let _ = run(&mut p, "fill 2 -60 -3 2 -50 3 stone");
    (p.s.teleport, p.s.pos, p.s.last_good) = (None, [0.5, G, 0.5], [0.5, G, 0.5]);
    p.s.proj_player.known_move = [0.1, 0.0, 0.0];
    moves(&mut p, Some([4.5, G, 0.5]), None, true);
    assert!(p.s.teleport.is_some(), "setup: refused");
    assert_eq!(p.s.proj_player.known_move, [0.1, 0.0, 0.0]);
    p.s.handle(Input::TickEnd);
    assert_eq!(p.s.proj_player.known_move, [0.0; 3], "nothing moved in that tick of the client");
}

/// Through a portal which turns the player, the momentum turns as well.
#[test]
fn a_portal_that_turns_the_player_turns_its_momentum() {
    let (mut p, _dir) = new_world("cp09-turned");
    p.s.yaw = 0.0;
    p.s.proj_player.known_move = [0.0, -0.2, 0.3];
    let kept = crate::dims::rel::DELTA | crate::dims::rel::X_ROT;
    p.s.send_relative_teleport([4.5, G, 0.5], 90.0, 0.0, kept);
    let v = p.s.mobs.player_vel;
    assert!((v[0] + 0.3).abs() < 1.0e-6 && v[1] == -0.2 && v[2].abs() < 1.0e-6, "forward still: {v:?}");
}

/// Each movement told on soul sand slows the velocity the server holds for the player, as walking
/// there does. Before: only the server's own tick did.
#[test]
fn a_told_movement_on_soul_sand_slows() {
    let (mut p, _dir) = new_world("cp09-told-end");
    let _ = run(&mut p, "setblock 0 -61 5 soul_sand");
    let mut left = |from: [f64; 3], to: [f64; 3], vel: [f64; 3]| {
        (p.s.teleport, p.s.pos, p.s.last_good, p.s.on_ground) = (None, from, from, from[1] == G);
        p.s.mobs.player_vel = vel;
        moves(&mut p, Some(to), None, true);
        assert!(p.s.teleport.is_none(), "setup: accepted");
        p.s.mobs.player_vel
    };
    assert_eq!(left([0.5, G, 0.5], [0.5, G, 0.6], [0.5, 0.0, 0.5]), [0.5, 0.0, 0.5], "grass");
    let slowed = left([0.5, G, 5.4], [0.5, G, 5.5], [0.5, 0.0, 0.5]);
    let factor = f64::from(0.4f32);
    assert_eq!(slowed, [0.5 * factor, 0.0, 0.5 * factor], "soul sand");
}

/// Its eyes under water, the player gets off its horse during its own tick: it stays on the seat until
/// its client accepts where it is set down.
#[test]
fn a_player_whose_horse_dives_stays_on_the_seat_until_its_client_accepts() {
    let (mut p, _dir) = new_world("cp09-dive");
    let _ = run(&mut p, "summon horse 4.5 -60 4.5 {Tame:1b,NoAI:1b}");
    command(&mut p, "ride @p mount @e[type=horse,limit=1]");
    p.s.teleport = None;
    p.s.game_tick();
    p.s.tick += 1;
    let seat = p.s.pos;
    let _ = run(&mut p, "fill 3 -60 3 5 -56 5 water");
    p.s.riding_player_tick();
    assert!(!p.s.player_riding_any(), "setup: got off");
    let (_, down, _) = p.s.teleport.expect("set down");
    assert_ne!(down, seat, "setup: elsewhere");
    assert_eq!(p.s.pos, seat);
    accept(&mut p);
    assert_eq!(p.s.pos, down);
}

/// `damage ... by <projectile>` pushes along the flight of the projectile, not away from it; a
/// potion pushes away from where it is. Before: always away.
#[test]
fn a_command_s_projectile_pushes_along_its_flight() {
    let (mut p, _dir) = new_world("cp09-command-push");
    let _ = run(&mut p, "summon pig 0.5 -60 8.5 {NoAI:1b}");
    let mut push = |what: &str| {
        let _ = run(&mut p, &format!("summon {what} 12.5 -60 0.5 {{NoGravity:1b,Motion:[0.0,0.0,0.1]}}"));
        (p.s.life.vit.health, p.s.life.vit.cooldown, p.s.mobs.player_vel) = (20.0, 0, [0.0; 3]);
        for m in p.s.mobs.list.iter_mut() {
            (m.vel, m.damage_cooldown) = ([0.0; 3], 0);
        }
        let by = format!("1 minecraft:thrown by @e[type={what},limit=1]");
        command(&mut p, &format!("damage @p {by}"));
        command(&mut p, &format!("damage @e[type=pig,limit=1] {by}"));
        let pig = p.s.mobs.list.iter().next().expect("a pig").vel;
        [p.s.mobs.player_vel, pig].map(|v| [v[0], v[2]].map(|c| (c * 10.0).round() as i32))
    };
    assert_eq!(push("snowball"), [[0, 4], [0, 4]], "along its flight");
    assert_eq!(push("splash_potion"), [[-4, 0], [-3, 2]], "away from it");
}
