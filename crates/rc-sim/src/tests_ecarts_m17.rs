//! Projectiles, fishing bobber and lightning: the blocks they cross, everything they can hit, what
//! a strike does to them. Fresh flat world; the 26.3 data cache and the client jar are required
//! (absent: FAILURE).

use rc_client::{EntityEvent, Event};
use rc_data::PropKey;
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;
use rc_proto_v777::play::SoundRef;

use crate::blocks::probe::Probe;
use crate::commands::ents::E;
use crate::mobs::mob::Ent;
use crate::mobs::recent::vibration::Src;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::projectiles::cloud::Cloud;
use crate::projectiles::physics::Target;
use crate::projectiles::{PKind, Proj};

/// First layer of air of the flat world.
const G: f64 = -60.0;

fn stack(id: &str) -> Stack {
    Stack { id: id.into(), count: 1, components: None }
}

/// A projectile of nobody at `pos`, moving at `vel`: its id.
fn shot(p: &mut Probe, kind: PKind, pos: [f64; 3], vel: [f64; 3]) -> i32 {
    shot_with(p, kind, pos, vel, |_| {})
}

fn shot_with(p: &mut Probe, kind: PKind, pos: [f64; 3], vel: [f64; 3], set: impl FnOnce(&mut Proj)) -> i32 {
    let id = p.s.proj_new_id();
    let mut q = Proj::new(kind, id, pos, stack(kind.default_item()));
    q.vel = vel;
    set(&mut q);
    p.s.proj_add(q);
    id
}

fn proj(p: &Probe, id: i32) -> Option<&Proj> {
    p.s.proj.list.iter().find(|q| q.id == id && !q.removed)
}

fn there(p: &Probe, id: i32) -> &Proj {
    proj(p, id).expect("projectile still there")
}

fn summon(p: &mut Probe, what: &str) -> i32 {
    let before = p.s.next_entity;
    run(p, &format!("summon minecraft:{what}"));
    let new = |e: &E| p.s.ent_id(*e) > before;
    let born = p.s.all_ents().into_iter().find(new).map(|e| p.s.ent_id(e));
    born.or_else(|| p.s.bs.entities.list.iter().map(|e| e.id).find(|&id| id > before)).expect("summoned")
}

fn name_at(p: &Probe, at: [i32; 3]) -> String {
    p.s.data.block_of(p.s.get(at)).expect("block").name.clone()
}

fn lit(p: &Probe, at: [i32; 3], k: PropKey) -> bool {
    p.s.view().get_bool(p.s.get(at), k)
}

fn heard(p: &Probe, event: &str) -> Vec<Option<Src>> {
    p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == event).map(|e| e.2).collect()
}

fn sounds(p: &Probe, events: &[Event], name: &str) -> usize {
    let id = p.s.sound_id(name).expect("known sound");
    events.iter().filter(|e| matches!(e, Event::Sound(s) if s.sound == SoundRef::Id(id))).count()
}

/// The player's bobber at `pos`, moving at `vel`.
fn bobber(p: &mut Probe, pos: [f64; 3], vel: [f64; 3]) {
    p.s.slots[36] = Some(stack("minecraft:fishing_rod"));
    p.s.held = 0;
    assert!(p.s.fishing_rod_use(0), "rod used");
    let h = p.s.own_hook_mut().expect("bobber cast");
    (h.p.pos, h.p.old_pos, h.p.vel) = (pos, pos, vel);
}

// ---------- Blocks crossed ----------

/// A bubble column pushes what is thrown into it, the first tick included: without a limit for a
/// snowball, up to 0.7 for a pearl. An arrow stuck in a block stays still. Before: nothing moved.
#[test]
fn bubble_columns_push_projectiles() {
    let (mut p, _dir) = new_world("m17-bubbles");
    run(&mut p, "fill 3 -60 0 3 -40 0 minecraft:bubble_column[drag=false]");
    let snowball = shot(&mut p, PKind::Snowball, [3.5, -58.0, 0.5], [0.0, 3.0, 0.0]);
    let pearl = shot(&mut p, PKind::EnderPearl, [3.5, -58.0, 0.5], [0.0, 3.0, 0.0]);
    run(&mut p, "setblock 4 -51 0 minecraft:stone");
    let arrow = shot(&mut p, PKind::Arrow, [3.5, -50.5, 0.5], [1.5, 0.0, 0.0]);
    p.s.projectiles_tick();
    // 3 − gravity, slowed by the air, then one push per cell entered.
    let alone = (3.0 + 0.06 - 0.03) * 0.99;
    let vy = there(&p, snowball).vel[1];
    assert!((vy - alone - 4.0 * 0.06).abs() < 1.0e-6, "snowball {vy}");
    assert_eq!(there(&p, pearl).vel[1], 0.7, "pearl limited");
    let stuck = there(&p, arrow).pos;
    for _ in 0..3 {
        p.s.projectiles_tick();
    }
    let a = there(&p, arrow);
    assert!(a.in_ground, "arrow not stuck");
    assert_eq!((a.pos, a.vel), (stuck, [0.0; 3]), "stuck arrow moved");

    let (mut p, _dir) = new_world("m17-bubbles-down");
    run(&mut p, "fill 3 -60 0 3 -40 0 minecraft:bubble_column[drag=true]");
    let snowball = shot(&mut p, PKind::Snowball, [3.5, -45.0, 0.5], [0.0, -1.0, 0.0]);
    p.s.projectiles_tick();
    assert!(there(&p, snowball).vel[1] < -1.04, "dragged down, {:?}", there(&p, snowball).vel);
}

/// The stasis machine: a pearl thrown into a rising column stays there and its owner is not moved.
/// Before: it sank and took its player along within a second.
#[test]
fn a_pearl_stays_in_a_rising_column() {
    let (mut p, _dir) = new_world("m17-stasis");
    run(&mut p, "fill 3 -61 0 3 -61 0 minecraft:soul_sand");
    run(&mut p, "fill 2 -60 -1 4 -54 1 minecraft:glass");
    run(&mut p, "fill 3 -60 0 3 -55 0 minecraft:bubble_column[drag=false]");
    run(&mut p, "setblock 3 -54 0 minecraft:air");
    let (me, home) = (p.s.uuid, p.s.pos);
    let pearl = shot_with(&mut p, PKind::EnderPearl, [3.5, -56.5, 0.5], [0.0; 3], |q| q.owner = Some(me));
    for tick in 0..200 {
        p.s.projectiles_tick();
        assert!(proj(&p, pearl).is_some(), "landed after {tick} ticks");
    }
    assert_eq!(p.s.pos, home, "player taken along");
}

/// A burning arrow is put out by a water cauldron, which loses a level, with the sound of a fire put
/// out; before, it burned on. One that crosses powder snow melts it.
#[test]
fn a_burning_arrow_meets_water_and_snow() {
    let (mut p, _dir) = new_world("m17-quench");
    run(&mut p, "setblock 3 -60 0 minecraft:water_cauldron[level=3]");
    run(&mut p, "setblock 7 -60 0 minecraft:powder_snow");
    let burning = |q: &mut Proj| q.fire = 100;
    let down = [0.0, -0.4, 0.0];
    let wet = shot_with(&mut p, PKind::Arrow, [3.5, -59.0, 0.5], down, burning);
    let snowy = shot_with(&mut p, PKind::Arrow, [7.5, -58.9, 0.5], down, burning);
    let _ = p.take_events();
    let mut said = 0;
    for _ in 0..4 {
        p.s.projectiles_tick();
        said += sounds(&p, &p.take_events(), "minecraft:entity.generic.extinguish_fire");
    }
    assert_eq!(there(&p, wet).fire, 0, "still burning in the cauldron");
    assert_eq!(p.s.view().get_int(p.s.get([3, -60, 0]), PropKey::Level), 2, "cauldron level");
    assert_eq!(there(&p, snowy).fire, 0, "still burning in the snow");
    assert_eq!(name_at(&p, [7, -60, 0]), "minecraft:air", "snow melted");
    assert!(said >= 1, "no sound of a fire put out");
}

/// A cobweb holds back a rocket for one movement; before, it flew through.
#[test]
fn a_cobweb_slows_a_rocket() {
    let (mut p, _dir) = new_world("m17-web");
    run(&mut p, "setblock 3 -58 0 minecraft:cobweb");
    let at = [3.5, -57.9, 0.5];
    let rocket = |q: &mut Proj| q.fw_lifetime = 60;
    let id = shot_with(&mut p, PKind::Firework, at, [0.0, 0.05, 0.0], rocket);
    p.s.projectiles_tick();
    let first = there(&p, id).pos[1];
    p.s.projectiles_tick();
    let second = there(&p, id).pos[1];
    assert!(second - first < 0.01, "moved {} in the web", second - first);
}

/// Cactus, fire and lava break a shulker bullet, as any damage does, and a sensor hears it; before,
/// it flew through all three.
#[test]
fn harmful_blocks_break_a_shulker_bullet() {
    let (mut p, _dir) = new_world("m17-bullet");
    // Beside the cactus (its cell is enough), through the fire and the lava: no wall on the way.
    for (x, block, below, z) in [(3, "cactus", "sand", 1.1), (7, "fire", "netherrack", 0.5), (11, "lava", "stone", 0.5)] {
        run(&mut p, &format!("setblock {x} -61 0 minecraft:{below}"));
        run(&mut p, &format!("setblock {x} -60 0 minecraft:{block}"));
        let id = shot(&mut p, PKind::ShulkerBullet, [f64::from(x) - 0.7, -59.6, z], [0.4, 0.0, 0.0]);
        p.s.mobs.rec.vib.log.clear();
        for _ in 0..6 {
            // Straight on: no target steers it.
            if let Some(q) = p.s.proj.list.iter_mut().find(|q| q.id == id && !q.removed) {
                q.vel = [0.4, 0.0, 0.0];
            }
            p.s.projectiles_tick();
        }
        assert!(proj(&p, id).is_none(), "{block}: bullet unharmed");
        assert_eq!(heard(&p, "minecraft:entity_damage"), [Some(Src::Projectile(None))], "{block}");
    }
    // Control: nothing in the way.
    let id = shot(&mut p, PKind::ShulkerBullet, [20.5, -50.0, 0.5], [0.0; 3]);
    p.s.projectiles_tick();
    assert!(proj(&p, id).is_some(), "bullet in the air");
}

/// A bobber lying on a wooden plate presses it, never a stone one, and lets it go once reeled in;
/// before, it touched no block at all.
#[test]
fn a_bobber_presses_a_wooden_plate() {
    let (mut p, _dir) = new_world("m17-bobber-plate");
    for (plate, pressed) in [("oak_pressure_plate", true), ("stone_pressure_plate", false)] {
        run(&mut p, &format!("setblock 3 -60 0 minecraft:{plate}"));
        bobber(&mut p, [3.5, -59.8, 0.5], [0.0, -0.2, 0.0]);
        for _ in 0..3 {
            p.s.own_hook_tick();
        }
        assert_eq!(lit(&p, [3, -60, 0], PropKey::Powered), pressed, "{plate}");
        assert!(p.s.fishing_rod_use(0), "reeled in");
        for _ in 0..25 {
            p.s.game_tick();
        }
        assert!(!lit(&p, [3, -60, 0], PropKey::Powered), "{plate} released");
        run(&mut p, "setblock 3 -60 0 minecraft:air");
    }
}

/// Lava lights a bobber, and the clients are told so.
#[test]
fn lava_lights_a_bobber() {
    let (mut p, _dir) = new_world("m17-bobber-lava");
    p.s.sent.insert((0, 0));
    run(&mut p, "setblock 3 -61 0 minecraft:lava");
    bobber(&mut p, [3.5, -60.05, 0.5], [0.0, -0.1, 0.0]);
    let id = p.s.own_hook().expect("bobber").p.id;
    let _ = p.take_events();
    for _ in 0..3 {
        p.s.own_hook_tick();
    }
    assert!(p.s.own_hook().expect("bobber").p.fire > 0, "not lit");
    let flag = |e: &Event| matches!(e, Event::Entity(EntityEvent::Data { id: i, values }) if *i == id && values.contains(&(0, Meta::Byte(1))));
    assert!(p.take_events().iter().any(flag), "clients not told");
}

// ---------- Everything a projectile can hit ----------

/// An arrow breaks an armor stand at once, goes through a marker one, and bounces off an invisible
/// one. Before: it went through all three.
#[test]
fn arrows_and_armor_stands() {
    let (mut p, _dir) = new_world("m17-stand");
    let fast = [1.5, 0.0, 0.0];
    let plain = summon(&mut p, "armor_stand 5.5 -60 0.5");
    let arrow = shot(&mut p, PKind::Arrow, [3.5, -59.0, 0.5], fast);
    for _ in 0..3 {
        p.s.projectiles_tick();
    }
    assert!(p.s.deco_place(plain).is_none(), "stand unharmed");
    assert!(proj(&p, arrow).is_none(), "arrow still there");
    assert!(p.s.life.drops.iter().any(|d| d.stack.id == "minecraft:armor_stand"), "stand item dropped");

    let marker = summon(&mut p, "armor_stand 5.5 -58 4.5 {Marker:1b,NoGravity:1b}");
    let arrow = shot(&mut p, PKind::Arrow, [3.5, -57.9, 4.5], fast);
    p.s.projectiles_tick();
    p.s.projectiles_tick();
    assert!(p.s.deco_place(marker).is_some() && there(&p, arrow).vel[0] > 1.0, "marker stand hit");

    let hidden = summon(&mut p, "armor_stand 5.5 -60 8.5 {Invisible:1b}");
    let arrow = shot(&mut p, PKind::Arrow, [3.5, -59.0, 8.5], fast);
    p.s.projectiles_tick();
    p.s.projectiles_tick();
    assert!(p.s.deco_place(hidden).is_some(), "invisible stand broken");
    let v = there(&p, arrow).vel[0];
    assert!((-0.16..-0.13).contains(&v), "bounce {v}");
}

/// A snowball pops the item of a frame, then the frame, and takes a painting down; thrown by a
/// mob while `mob_griefing` is off, it does nothing. Before: it went through and hit the wall.
#[test]
fn a_snowball_takes_down_what_hangs() {
    let (mut p, _dir) = new_world("m17-hung");
    run(&mut p, "fill 6 -60 -4 6 -56 4 minecraft:stone");
    let frame =
        summon(&mut p, "item_frame 5 -59 0 {Facing:4b,block_pos:[I;5,-59,0],Item:{id:\"minecraft:apple\",count:1}}");
    let throw = |p: &mut Probe, z: f64, owner: Option<u128>| {
        let id = shot_with(p, PKind::Snowball, [3.5, -58.5, z], [1.4, 0.03, 0.0], |q| q.owner = owner);
        for _ in 0..4 {
            p.s.projectiles_tick();
        }
        assert!(proj(p, id).is_none(), "snowball still flying");
    };
    let golem = p.s.new_mob(Kind::SnowGolem, [-10.5, G, 10.5], 0.0);
    let thrower = golem.uuid;
    p.s.add_mob(golem);
    let has = |p: &Probe| p.s.deco_nbt(frame).map(|e| e.get("Item").and_then(Stack::from_nbt).is_some());
    run(&mut p, "gamerule minecraft:mob_griefing false");
    throw(&mut p, 0.5, None);
    assert_eq!(has(&p), Some(false), "item popped, frame kept");
    throw(&mut p, 0.5, Some(thrower));
    assert_eq!(has(&p), Some(false), "a mob's snowball without the rule");
    // The rule guards the frame, not what it holds.
    let apple = stack("minecraft:apple").to_nbt(None);
    p.s.deco_edit(frame, |n| crate::nbtio::set(n, "Item", apple));
    assert_eq!(has(&p), Some(true));
    throw(&mut p, 0.5, Some(thrower));
    assert_eq!(has(&p), Some(false), "a mob's snowball on the item");
    throw(&mut p, 0.5, None);
    assert_eq!(has(&p), None, "frame broken");

    let painting = summon(&mut p, "painting 5 -59 3 {facing:1b,block_pos:[I;5,-59,3],variant:\"minecraft:kebab\"}");
    throw(&mut p, 3.5, None);
    assert!(p.s.deco_place(painting).is_none(), "painting still hung");
}

/// Primed TNT is never hurt: an arrow bounces off it, a snowball breaks on it. A falling block
/// too. Before: both went through.
#[test]
fn projectiles_meet_tnt_and_falling_blocks() {
    let (mut p, _dir) = new_world("m17-sim");
    let tnt = summon(&mut p, "tnt 5.5 -60 0.5 {fuse:80s}");
    let sand = summon(&mut p, "falling_block 5.5 -57 4.5 {NoGravity:1b}");
    for (id, y, z) in [(tnt, -59.5, 0.5), (sand, -56.5, 4.5)] {
        let arrow = shot(&mut p, PKind::Arrow, [3.5, y, z], [1.5, 0.0, 0.0]);
        let snowball = shot(&mut p, PKind::Snowball, [3.5, y, z], [1.5, 0.0, 0.0]);
        p.s.projectiles_tick();
        p.s.projectiles_tick();
        let v = there(&p, arrow).vel[0];
        assert!((-0.16..-0.13).contains(&v), "arrow {v} on {id}");
        assert!(proj(&p, snowball).is_none(), "snowball through {id}");
        assert!(p.s.bs.entities.list.iter().any(|e| e.id == id && !e.removed), "{id} gone");
    }
}

/// A mannequin is hurt by an arrow, which lights it for 5 s when it burns.
#[test]
fn an_arrow_hurts_a_mannequin() {
    let (mut p, _dir) = new_world("m17-mannequin");
    let id = summon(&mut p, "mannequin 5.5 -60 0.5");
    let burning = |q: &mut Proj| q.fire = 100;
    let arrow = shot_with(&mut p, PKind::Arrow, [3.5, -59.0, 0.5], [1.5, 0.0, 0.0], burning);
    p.s.projectiles_tick();
    p.s.projectiles_tick();
    assert!(proj(&p, arrow).is_none(), "arrow still there");
    let e = p.s.deco_nbt(id).expect("mannequin");
    assert!(matches!(e.get("Health"), Some(Nbt::Float(h)) if *h < 20.0), "unhurt: {:?}", e.get("Health"));
    assert!(p.s.living_deco_burns(id), "not lit");
}

fn motion(p: &Probe, id: i32) -> [f64; 3] {
    p.s.deco_nbt(id).and_then(|e| crate::nbtio::motion(e.get("Motion"))).unwrap_or_default()
}

/// A mannequin hit off its centre goes back along the flight, never sideways, and farther with
/// Punch. Before: away from the point hit, some 40 degrees off.
#[test]
fn an_arrow_pushes_a_mannequin_along_its_flight() {
    let (mut p, _dir) = new_world("m17-mannequin-push");
    let mut pushed = |z: f64, bow: Option<Stack>| {
        let id = summon(&mut p, &format!("mannequin 5.5 -60 {z}"));
        let set = |q: &mut Proj| q.weapon = bow;
        shot_with(&mut p, PKind::Arrow, [3.5, -59.0, z + 0.25], [1.5, 0.0, 0.0], set);
        p.s.projectiles_tick();
        p.s.projectiles_tick();
        motion(&p, id)
    };
    let plain = pushed(0.5, None);
    assert!((plain[0] - 0.4).abs() < 1.0e-6 && plain[2].abs() < 1.0e-9, "pushed to {plain:?}");
    let mut bow = stack("minecraft:bow");
    let level = Nbt::Compound(vec![("minecraft:punch".into(), Nbt::Int(1))]);
    crate::items::set_component(&mut bow, "minecraft:enchantments", level);
    let punch = pushed(8.5, Some(bow));
    assert!((punch[0] - plain[0] - 0.6).abs() < 1.0e-6 && punch[2].abs() < 1.0e-9, "punched to {punch:?}");
}

/// A rocket with a star hurts the armor stands and the mannequins around it like any living being:
/// it breaks the first, wounds the second, and spares what a wall hides. Before: neither felt it.
#[test]
fn a_rocket_blast_reaches_stands_and_mannequins() {
    let (mut p, _dir) = new_world("m17-rocket");
    run(&mut p, "fill 7 -60 -4 7 -55 4 minecraft:stone");
    let hit = summon(&mut p, "armor_stand 5.5 -60 0.5");
    let near = summon(&mut p, "mannequin 5.5 -60 3.5");
    let hidden = summon(&mut p, "armor_stand 8.5 -60 0.5");
    let far = summon(&mut p, "armor_stand 5.5 -60 7.5");
    let star = |q: &mut Proj| {
        q.fw_lifetime = 60;
        let ball = Nbt::Compound(vec![("shape".into(), Nbt::String("small_ball".into()))]);
        let stars = Nbt::Compound(vec![("explosions".into(), Nbt::List(vec![ball]))]);
        crate::items::set_component(&mut q.item, "minecraft:fireworks", stars);
    };
    let rocket = shot_with(&mut p, PKind::Firework, [3.5, -59.0, 0.5], [1.5, 0.0, 0.0], star);
    p.s.projectiles_tick();
    p.s.projectiles_tick();
    assert!(proj(&p, rocket).is_none(), "rocket still flying");
    assert!(p.s.deco_place(hit).is_none(), "stand unharmed");
    let e = p.s.deco_nbt(near).expect("mannequin");
    assert!(matches!(e.get("Health"), Some(Nbt::Float(h)) if *h < 20.0), "unhurt: {:?}", e.get("Health"));
    assert!(motion(&p, near)[2] > 0.3, "not pushed away: {:?}", motion(&p, near));
    assert!(p.s.deco_place(hidden).is_some(), "hidden stand broken");
    assert!(p.s.deco_place(far).is_some(), "far stand broken");
}

/// Sitting on a cushion, the player shoots without hitting it; from elsewhere it breaks.
#[test]
fn a_seated_shooter_spares_its_cushion() {
    let (mut p, _dir) = new_world("m17-cushion");
    let id = summon(&mut p, "cushion 5.5 -60 0.5");
    let me = p.s.uuid;
    p.s.pos = [5.5, -59.75, 0.5];
    p.s.deco.seat = Some(id);
    let mine = |q: &mut Proj| q.owner = Some(me);
    let first = shot_with(&mut p, PKind::Snowball, [5.5, -59.6, 0.5], [0.0, -0.3, 0.0], mine);
    p.s.projectiles_tick();
    assert!(p.s.deco_place(id).is_some(), "own cushion broken");
    let _ = first;
    p.s.deco.seat = None;
    p.s.pos = [0.5, G, 0.5];
    shot(&mut p, PKind::Snowball, [5.5, -59.0, 0.5], [0.0, -0.4, 0.0]);
    p.s.projectiles_tick();
    p.s.projectiles_tick();
    assert!(p.s.deco_place(id).is_none(), "cushion unharmed");
}

/// The hook takes anything that can be clicked: a stand is pulled, a painting stays in place
/// unbroken, a crystal and a fireball are hooked. The rod wears by 5. Before: it caught none.
#[test]
fn a_hook_takes_every_entity() {
    let (mut p, _dir) = new_world("m17-hook");
    run(&mut p, "setblock 6 -58 8 minecraft:stone");
    let stand = summon(&mut p, "armor_stand 5.5 -60 0.5");
    let tnt = summon(&mut p, "tnt 5.5 -60 4.5 {fuse:80s}");
    let painting = summon(&mut p, "painting 5 -58 8 {facing:1b,block_pos:[I;5,-58,8],variant:\"minecraft:kebab\"}");
    let crystal = p.s.spawn_crystal([5.5, -60.0, 12.5], 0.0, false);
    let ball = shot(&mut p, PKind::LargeFireball, [5.5, -59.5, 16.5], [0.0; 3]);
    let cases = [
        (Target::Deco(stand), -59.0, 0.5),
        (Target::Sim(tnt), -59.5, 4.5),
        (Target::Deco(painting), -57.5, 8.5),
        (Target::Crystal(crystal), -59.0, 12.5),
        (Target::Proj(ball), -59.2, 16.5),
    ];
    for (target, y, z) in cases {
        p.s.pos = [0.5, G, z];
        bobber(&mut p, [3.5, y, z], [3.0, 0.0, 0.0]);
        p.s.own_hook_tick();
        assert_eq!(p.s.own_hook().expect("bobber").hooked, Some(target));
        // Follows it at 0.8 of its height.
        p.s.own_hook_tick();
        p.s.own_hook_tick();
        assert!(p.s.own_hook().expect("bobber").hooked.is_some(), "{target:?} let go");
        let rod = stack("minecraft:fishing_rod");
        assert_eq!(p.s.hook_retrieve(&rod), 5, "{target:?}: wear");
    }
    assert!(p.s.deco_place(painting).is_some(), "painting pulled down");
    let pulled = motion(&p, stand);
    assert!(pulled[0] < -0.3, "stand not pulled: {pulled:?}");
    let tnt = p.s.bs.entities.list.iter().find(|e| e.id == tnt).expect("tnt");
    assert!(tnt.vel[0] < -0.3, "tnt not pulled: {:?}", tnt.vel);
}

/// A bobber sends a fireball or a wind charge back along the gaze of its player, its new author,
/// then hooks it; a player's wind charge refuses it for 5 ticks. Before: hooked, it flew on.
#[test]
fn a_hook_sends_a_fireball_back() {
    let (mut p, _dir) = new_world("m17-hook-redirect");
    (p.s.yaw, p.s.pitch) = (30.0, -20.0);
    let me = p.s.uuid;
    let gaze = crate::mobs::nether::ghast::view_vector(p.s.pitch, p.s.yaw);
    let cases = [
        (PKind::LargeFireball, 0, true),
        (PKind::BreezeWindCharge, 0, true),
        (PKind::WindCharge, 4, false),
        (PKind::WindCharge, 5, true),
    ];
    for (k, (kind, age, sent_back)) in cases.into_iter().enumerate() {
        let z = 0.5 + 4.0 * k as f64;
        let flight = [-0.2, 0.0, 0.0];
        let id = shot_with(&mut p, kind, [5.5, -59.5, z], flight, |q| q.tick_count = age);
        p.s.pos = [0.5, G, z];
        bobber(&mut p, [3.5, -59.45, z], [3.0, 0.0, 0.0]);
        p.s.own_hook_tick();
        assert_eq!(p.s.own_hook().expect("bobber").hooked, Some(Target::Proj(id)), "{kind:?}");
        let expected = if sent_back { (gaze, Some(me)) } else { (flight, None) };
        assert_eq!((there(&p, id).vel, there(&p, id).owner), expected, "{kind:?} aged {age}");
        assert_eq!(p.s.hook_retrieve(&stack("minecraft:fishing_rod")), 5);
    }
}

/// A breeze sends the bobber back with its sound instead of being hooked; a fireball it sends back
/// loses half its thrust. Before: the bobber stayed in it.
#[test]
fn a_breeze_sends_the_hook_back() {
    let (mut p, _dir) = new_world("m17-hook-breeze");
    summon(&mut p, "breeze 5.5 -60 0.5 {NoAI:1b}");
    p.s.pos = [0.5, G, 0.5];
    bobber(&mut p, [3.5, -59.0, 0.5], [3.0, 0.0, 0.0]);
    let _ = p.take_events();
    p.s.own_hook_tick();
    let events = p.take_events();
    let h = p.s.own_hook().expect("bobber");
    assert_eq!(h.hooked, None, "breeze hooked");
    assert!((h.p.vel[0] + 1.5 * 0.92).abs() < 1.0e-6, "flight {:?}", h.p.vel);
    assert_eq!(sounds(&p, &events, "minecraft:entity.breeze.deflect"), 1);

    let ball = shot(&mut p, PKind::SmallFireball, [3.5, -59.0, 0.5], [1.5, 0.0, 0.0]);
    let thrust = there(&p, ball).accel;
    p.s.projectiles_tick();
    p.s.projectiles_tick();
    assert!(there(&p, ball).vel[0] < 0.0, "fireball not sent back");
    assert_eq!(there(&p, ball).accel, thrust * 0.5, "thrust");
}

// ---------- Blocks reacting to an impact ----------

/// Water poured on a lit candle puts it out with the candle's own sound, heard as nobody's; a
/// campfire is put out by the thrower. Before: the hiss of a fire for both and no vibration.
#[test]
fn a_water_potion_puts_out_a_candle_and_a_campfire() {
    let (mut p, _dir) = new_world("m17-douse");
    run(&mut p, "setblock 3 -60 0 minecraft:candle[lit=true]");
    run(&mut p, "setblock 7 -60 0 minecraft:campfire[lit=true]");
    let me = p.s.uuid;
    let water = |q: &mut Proj| {
        q.owner = Some(me);
        q.item = stack("minecraft:splash_potion");
        let contents = Nbt::Compound(vec![("potion".into(), Nbt::String("minecraft:water".into()))]);
        crate::items::set_component(&mut q.item, "minecraft:potion_contents", contents);
    };
    let _ = p.take_events();
    p.s.mobs.rec.vib.log.clear();
    shot_with(&mut p, PKind::SplashPotion, [3.5, -59.3, 0.5], [0.0, -0.5, 0.0], water);
    p.s.projectiles_tick();
    p.s.projectiles_tick();
    let events = p.take_events();
    assert!(!lit(&p, [3, -60, 0], PropKey::Lit), "candle still lit");
    assert_eq!(sounds(&p, &events, "minecraft:block.candle.extinguish"), 1);
    let hisses = events.iter().filter(|e| matches!(e, Event::LevelEvent { kind: 1009, .. })).count();
    assert_eq!(hisses, 0, "hiss of a fire for a candle");
    assert_eq!(heard(&p, "minecraft:block_change"), [None], "candle heard as nobody's");
    p.s.mobs.rec.vib.log.clear();
    shot_with(&mut p, PKind::SplashPotion, [7.5, -59.0, 0.5], [0.0, -0.5, 0.0], water);
    p.s.projectiles_tick();
    p.s.projectiles_tick();
    assert!(!lit(&p, [7, -60, 0], PropKey::Lit), "campfire still lit");
    assert_eq!(heard(&p, "minecraft:block_change"), [Some(Src::Living(Ent::Player))], "campfire's author");
}

/// A burning arrow lights a campfire only where its shooter may act: never for a mob without
/// `mob_griefing`, nor for a player past the world border (TNT alike). A candle has no such rule.
#[test]
fn a_burning_arrow_respects_its_shooters_rights() {
    let (mut p, _dir) = new_world("m17-rights");
    let golem = p.s.new_mob(Kind::Skeleton, [-10.5, G, 10.5], 0.0);
    let (mob, me) = (golem.uuid, p.s.uuid);
    p.s.add_mob(golem);
    let shoot = |p: &mut Probe, block: &str, owner: u128| {
        run(p, &format!("setblock 5 -60 0 minecraft:{block}"));
        let at = [5.5, -58.8, 0.5];
        let id = shot_with(p, PKind::Arrow, at, [0.0, -1.5, 0.0], |q| {
            q.owner = Some(owner);
            q.fire = 100;
        });
        p.s.projectiles_tick();
        p.s.projectiles_tick();
        p.s.proj.list.retain(|q| q.id != id);
        let now = (name_at(p, [5, -60, 0]), lit(p, [5, -60, 0], PropKey::Lit));
        run(p, "setblock 5 -60 0 minecraft:air");
        now
    };
    let unlit = "campfire[lit=false]";
    assert!(shoot(&mut p, unlit, mob).1, "a mob with the rule");
    run(&mut p, "gamerule minecraft:mob_griefing false");
    assert!(!shoot(&mut p, unlit, mob).1, "a mob without the rule");
    assert!(shoot(&mut p, "candle[lit=false]", mob).1, "a candle asks for nothing");
    assert!(shoot(&mut p, unlit, me).1, "the player");
    p.s.cmd.border.center = [-20.0, 0.0];
    p.s.cmd.border.size = 48.0;
    assert!(!shoot(&mut p, unlit, me).1, "the player past the border");
    assert_eq!(shoot(&mut p, "tnt", me).0, "minecraft:tnt", "TNT past the border");
}

/// In adventure mode, a burning arrow primes TNT when the arrow's stack may break it; before,
/// never.
#[test]
fn an_adventure_arrow_primes_tnt_it_may_break() {
    let (mut p, _dir) = new_world("m17-adventure");
    p.s.game_mode = 2;
    let me = p.s.uuid;
    let shoot = |p: &mut Probe, may: bool| {
        run(p, "setblock 5 -60 0 minecraft:tnt");
        assert_eq!(name_at(p, [5, -60, 0]), "minecraft:tnt");
        shot_with(p, PKind::Arrow, [5.5, -58.5, 0.5], [0.0, -1.5, 0.0], |q| {
            q.owner = Some(me);
            q.fire = 100;
            if may {
                let blocks = Nbt::Compound(vec![("blocks".into(), Nbt::String("minecraft:tnt".into()))]);
                crate::items::set_component(&mut q.item, "minecraft:can_break", blocks);
            }
        });
        p.s.projectiles_tick();
        p.s.projectiles_tick();
        let now = name_at(p, [5, -60, 0]);
        p.s.set_block([5, -60, 0], 0, 2);
        now
    };
    assert_eq!(shoot(&mut p, false), "minecraft:tnt", "without the component");
    assert_eq!(shoot(&mut p, true), "minecraft:air", "with it");
}

// ---------- Player items ----------

/// An empty bottle used within two blocks of a dragon's breath fills with it, before any water, and
/// the cloud shrinks by half a block. Another cloud gives nothing. Before: never.
#[test]
fn a_bottle_takes_the_dragons_breath() {
    let (mut p, _dir) = new_world("m17-breath");
    let me = p.s.uuid;
    let dragon = p.s.new_mob(Kind::EnderDragon, [40.5, -20.0, 40.5], 0.0);
    let dragon_id = dragon.uuid;
    p.s.add_mob(dragon);
    let id = p.s.proj_new_id();
    let mut cloud = Cloud::new(id, [4.5, G, 0.5]);
    cloud.radius = 3.0;
    cloud.owner = Some(me);
    p.s.proj.clouds.push(cloud);
    p.s.slots[36] = Some(stack("minecraft:glass_bottle"));
    p.s.held = 0;
    p.s.pitch = -90.0;
    let _ = p.s.ray_item_use(0);
    assert_eq!(p.s.slots[36].as_ref().map(|s| s.id.as_str()), Some("minecraft:glass_bottle"), "a player's cloud");
    p.s.proj.clouds[0].owner = Some(dragon_id);
    run(&mut p, "setblock 0 -59 0 minecraft:water");
    p.s.mobs.rec.vib.log.clear();
    let _ = p.take_events();
    assert!(p.s.ray_item_use(0), "bottle not handled");
    assert_eq!(p.s.slots[36].as_ref().map(|s| s.id.as_str()), Some("minecraft:dragon_breath"));
    assert_eq!(p.s.proj.clouds[0].radius, 2.5, "cloud not shrunk");
    assert_eq!(sounds(&p, &p.take_events(), "minecraft:item.bottle.fill_dragonbreath"), 1);
    assert_eq!(heard(&p, "minecraft:fluid_pickup"), [Some(Src::Living(Ent::Player))]);
}

/// A chorus fruit moves the player without stopping it: the packet keeps the momentum (a pearl's
/// does not). Before: every fruit stopped the player dead.
#[test]
fn a_chorus_fruit_keeps_the_momentum() {
    let (mut p, _dir) = new_world("m17-chorus");
    p.s.proj_player.known_move = [0.3, -0.5, 0.1]; // told by its client
    let _ = p.take_events();
    let moved = (0..32).any(|_| {
        p.s.pos = [0.5, G, 0.5];
        p.s.chorus_teleport(16.0, true)
    });
    assert!(moved, "no fruit moved the player");
    let sent: Vec<i32> =
        p.take_events().iter().filter_map(|e| if let Event::Teleport(t) = e { Some(t.relative) } else { None }).collect();
    assert_eq!(sent, [crate::dims::rel::DELTA | crate::dims::rel::ROTATION]);
    assert_eq!(p.s.mobs.player_vel, [0.3, -0.5, 0.1]);
}

/// A cooldown added to an eye of Ender holds it back after a use; before, it was ignored.
#[test]
fn an_eye_of_ender_obeys_its_cooldown() {
    let (mut p, _dir) = new_world("m17-eye");
    let mut eye = stack("minecraft:ender_eye");
    eye.count = 3;
    let secs = Nbt::Compound(vec![("seconds".into(), Nbt::Float(5.0))]);
    crate::items::set_component(&mut eye, "minecraft:use_cooldown", secs);
    p.s.slots[36] = Some(eye.clone());
    p.s.held = 0;
    p.s.pitch = -90.0;
    assert!(!p.s.on_cooldown(&eye));
    // No stronghold in this world: the use alone starts the cooldown, as in the game.
    assert!(p.s.proj_use_item(0), "eye not handled");
    assert!(p.s.on_cooldown(&eye), "no cooldown");
}

// ---------- Lightning ----------

/// Lightning breaks a shulker bullet and an End crystal in its box, sends the velocity of an arrow
/// and of a falling block again, and spares a crystal farther away. Before: nothing at all.
#[test]
fn lightning_strikes_crystals_bullets_and_arrows() {
    let (mut p, _dir) = new_world("m17-bolt");
    p.s.game_mode = 1;
    p.s.pos = [-20.5, G, -20.5];
    let bullet = shot(&mut p, PKind::ShulkerBullet, [12.5, -58.0, 0.5], [0.0; 3]);
    let sand = summon(&mut p, "falling_block 10.5 -56 0.5 {NoGravity:1b}");
    run(&mut p, "summon minecraft:lightning_bolt 12.5 -60 0.5");
    p.s.mobs.rec.vib.log.clear();
    let still = |q: &mut Proj| q.in_ground = true;
    let arrow = shot_with(&mut p, PKind::Arrow, [13.5, -58.0, 0.5], [0.0; 3], still);
    let bolts = crate::walk::bit(crate::walk::Fam::Bolt);
    p.s.walk_alone(bolts, |_| {}, |_| {});
    assert!(proj(&p, bullet).is_none(), "bullet unharmed");
    assert_eq!(heard(&p, "minecraft:entity_damage"), [Some(Src::Projectile(None))]);
    assert!(there(&p, arrow).sync_velocity && there(&p, arrow).fire > 0, "arrow unmarked");
    let sand = p.s.bs.entities.list.iter().find(|e| e.id == sand).expect("falling block");
    assert!(sand.track.sync_velocity, "falling block unmarked");

    let (mut p, _dir) = new_world("m17-bolt-crystal");
    p.s.game_mode = 1;
    p.s.pos = [-20.5, G, -20.5];
    p.s.spawn_crystal([12.5, G, 0.5], 0.0, false);
    p.s.spawn_crystal([12.5, G, 25.5], 0.0, false);
    run(&mut p, "summon minecraft:lightning_bolt 12.5 -60 0.5");
    p.s.walk_alone(bolts, |_| {}, |_| {});
    let left: Vec<f64> = p.s.mobs.end.crystals.iter().filter(|c| !c.removed).map(|c| c.pos[2]).collect();
    assert_eq!(left, [25.5], "crystals left");
}

// ---------- Llama spit ----------

/// A still llama far from the shots: its id.
fn llama(p: &mut Probe) -> i32 {
    summon(p, "llama 0.5 -60 12.5 {NoAI:1b}")
}

/// A spit lights a target block and is heard, at its start as at its landing, as its llama's.
/// Before: neither signal nor vibration.
#[test]
fn a_spit_rings_a_target_block_and_is_heard() {
    let (mut p, _dir) = new_world("m17-spit-target");
    let owner = llama(&mut p);
    run(&mut p, "setblock 5 -59 0 minecraft:target");
    p.s.mobs.rec.vib.log.clear();
    let id = p.s.put_spit(owner, [3.5, -58.5, 0.5], [2.0, 0.0, 0.0], 0, true);
    p.s.projectiles_tick();
    assert!(p.s.view().get_int(p.s.get([5, -59, 0]), PropKey::Power) > 0, "target silent");
    assert!(proj(&p, id).is_none(), "spit still there");
    assert_eq!(heard(&p, "minecraft:projectile_shoot"), [Some(Src::Living(Ent::Mob(owner)))], "start");
    assert_eq!(heard(&p, "minecraft:projectile_land"), [Some(Src::Projectile(Some(Ent::Mob(owner))))], "landing");
}

/// A spit hurts a minecart and goes on; without its llama it hurts nothing. Before: it went
/// through everything but the mobs and the players.
#[test]
fn a_spit_hurts_a_minecart_and_goes_on() {
    let (mut p, _dir) = new_world("m17-spit-cart");
    let owner = llama(&mut p);
    let cart = summon(&mut p, "minecart 5.5 -60 0.5");
    let damage = |p: &Probe| p.s.cart_ref(cart).expect("minecart").damage;
    p.s.put_spit(-1, [3.5, -59.7, 0.5], [2.0, 0.0, 0.0], 0, true);
    p.s.projectiles_tick();
    assert_eq!(damage(&p), 0.0, "hurt by the spit of no one");
    p.s.proj.list.clear();
    let id = p.s.put_spit(owner, [3.5, -59.7, 0.5], [2.0, 0.0, 0.0], 0, true);
    p.s.projectiles_tick();
    assert!(damage(&p) > 0.0, "minecart unharmed");
    let q = there(&p, id);
    assert_eq!((q.pos[0], q.vel[0]), (5.5, 2.0 * f64::from(0.99f32)), "spit stopped");
}

/// A llama in a boat: its spit, not out of it yet, touches neither the boat nor its neighbour.
#[test]
fn a_spit_spares_the_boat_of_its_llama() {
    let (mut p, _dir) = new_world("m17-spit-boat");
    let boat = summon(&mut p, "oak_boat 5.5 -60 0.5");
    let (owner, hen) = (llama(&mut p), summon(&mut p, "chicken 0.5 -60 14.5 {NoAI:1b}"));
    for id in [owner, hen] {
        let (k, mut c) = p.s.cart_take(boat).expect("boat");
        let i = p.s.mob_index(id).expect("mob");
        let mut m = p.s.mobs.list.take(i).expect("mob");
        assert!(p.s.cart_mob_start_riding(&mut c, &mut m), "not aboard");
        p.s.mobs.list.put(i, m);
        p.s.cart_put(k, c);
    }
    let at = p.s.mob_ref(hen).expect("chicken").pos();
    for (left, spared) in [(false, true), (true, false)] {
        p.s.proj.list.clear();
        p.s.put_spit(owner, [5.5, -56.5, 0.5], [0.0, -4.0, 0.0], 5, left);
        p.s.put_spit(owner, [at[0], at[1] + 1.5, at[2]], [0.0, -1.4, 0.0], 5, left);
        // On the ground beside the boat: only the boat is in the way.
        p.s.put_spit(owner, [5.5, -59.8, 2.4], [0.0, 0.0, -1.5], 5, left);
        p.s.projectiles_tick();
        assert_eq!(p.s.cart_ref(boat).expect("boat").damage == 0.0, spared, "boat, left {left}");
        let hen = p.s.mob_ref(hen).expect("chicken");
        assert_eq!(hen.health == 4.0, spared, "neighbour, left {left}");
    }
}

/// What a spit crosses does nothing to it (tripwire, fire), it has no age limit, dies once no air
/// touches it, and is saved with its llama and no item. Before: gone after a minute, never saved.
#[test]
fn a_spit_lives_like_a_projectile() {
    let (mut p, _dir) = new_world("m17-spit-life");
    let owner = llama(&mut p);
    run(&mut p, "setblock 3 -60 0 minecraft:fire");
    run(&mut p, "setblock 4 -60 0 minecraft:tripwire");
    let id = p.s.put_spit(owner, [2.5, -59.95, 0.5], [2.5, 0.0, 0.0], 0, true);
    p.s.projectiles_tick();
    assert_eq!(there(&p, id).fire, 0, "lit by the fire it crossed");
    assert!(!lit(&p, [4, -60, 0], PropKey::Powered), "tripwire pulled");

    let old = p.s.put_spit(owner, [8.5, -50.0, 0.5], [0.0; 3], 1300, true);
    let i = p.s.proj.list.iter().position(|q| q.id == old).expect("spit");
    p.s.proj.list[i].kept.update(|k| k.no_gravity = true);
    p.s.projectiles_tick();
    let saved = p.s.proj_to_nbt(there(&p, old));
    assert_eq!(saved.get("id").and_then(Nbt::as_str), Some("minecraft:llama_spit"));
    assert!(saved.get("Item").is_none(), "item saved: {saved:?}");
    let back = p.s.proj_from_nbt(&saved).expect("read back");
    assert_eq!((back.kind, back.owner), (PKind::LlamaSpit, p.s.mob_ref(owner).map(|m| m.uuid)));

    run(&mut p, "setblock 8 -50 0 minecraft:cobweb");
    run(&mut p, "setblock 8 -51 0 minecraft:cobweb");
    p.s.projectiles_tick();
    assert!(proj(&p, old).is_none(), "alive without any air");
}

/// A breeze spins a spit and keeps it off itself, but does not turn its flight back.
#[test]
fn a_breeze_only_spins_a_spit() {
    let (mut p, _dir) = new_world("m17-spit-breeze");
    let owner = llama(&mut p);
    let breeze = summon(&mut p, "breeze 5.5 -60 0.5 {NoAI:1b}");
    let full = p.s.mob_ref(breeze).expect("breeze").health;
    let _ = p.take_events();
    let id = p.s.put_spit(owner, [3.5, -59.0, 0.5], [2.0, 0.0, 0.0], 5, true);
    p.s.projectiles_tick();
    let events = p.take_events();
    assert_eq!(sounds(&p, &events, "minecraft:entity.breeze.deflect"), 1, "not turned away");
    assert_eq!(p.s.mob_ref(breeze).expect("breeze").health, full, "breeze hurt");
    assert_eq!(there(&p, id).vel[0], 2.0 * f64::from(0.99f32), "sent back");
}

/// The velocity of a spit is only told again when something pushes it: an opening lid moves it, an
/// explosion changes its speed.
#[test]
fn a_spit_tells_its_velocity_when_pushed() {
    let (mut p, _dir) = new_world("m17-spit-track");
    let owner = llama(&mut p);
    p.s.sent.insert((0, 0));
    let id = p.s.put_spit(owner, [3.5, -40.0, 0.5], [0.1, 0.0, 0.0], 0, true);
    let told = |p: &mut Probe| {
        let of = |e: &Event| matches!(e, Event::Entity(EntityEvent::Motion { id: i, .. }) if *i == id);
        p.take_events().iter().filter(|e| of(e)).count()
    };
    let _ = told(&mut p);
    for _ in 0..12 {
        p.s.projectiles_tick();
    }
    assert!(there(&p, id).track.observers.any(), "not shown to the player");
    assert_eq!(told(&mut p), 0, "velocity told in free flight");
    let from = there(&p, id).pos;
    let area = there(&p, id).bbox();
    p.s.shulker_shove(None, &area, [0.0, 0.5, 0.0]);
    assert_eq!(there(&p, id).pos[1], from[1] + 0.5, "not moved by the lid");
    p.s.explosion_projectiles([from[0] - 1.0, from[1], from[2]], 3.0, None, 1.0, false);
    p.s.projectiles_tick();
    assert_eq!(told(&mut p), 1, "push not told");
}
