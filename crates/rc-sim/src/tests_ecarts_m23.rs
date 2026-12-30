//! Brush aim, boats refused from inside an entity, frames (border, overloaded map, sound of the
//! item read again), bees in and out of a hive. Fresh flat world (ground at y = -61): the 26.3
//! data cache and the client jar are required, the tests fail without them. No draw decides
//! anything here.

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_packets::play::SoundRef;

use crate::bench_kit::cmd;
use crate::blocks::probe::{Probe, state_string};
use crate::items::set_component;
use crate::mobs::mob::Ent;
use crate::mobs::recent::vibration::Src;
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::tests_g3f13::open;

fn stack(id: &str, count: i32) -> Stack {
    Stack { id: id.into(), count, components: None }
}

fn hold(p: &mut Probe, s: Stack) -> usize {
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(s);
    slot
}

// ---------- Brush ----------

const SAND: [i32; 3] = [0, -61, 0];

fn dusted(p: &Probe) -> String {
    state_string(&p.s, p.s.get(SAND))
}

/// Suspicious sand under the player's feet, `above` blocks lower, looked at, a brush in the hand
/// (its slot).
fn over_the_sand(p: &mut Probe, above: f64) -> usize {
    cmd(p, "setblock 0 -61 0 minecraft:suspicious_sand");
    p.s.pos = [0.5, -60.0 + above, 0.5];
    p.s.pitch = 90.0;
    hold(p, stack("minecraft:brush", 1))
}

/// What one walks through does not stop the brush, as on the client. Fails on the code before:
/// the torch was aimed at, the sand never brushed.
#[test]
fn brush_reaches_through_a_torch() {
    let (mut p, _dir) = open("m23-brush-torch");
    let slot = over_the_sand(&mut p, 0.0);
    cmd(&mut p, "setblock 0 -60 0 minecraft:torch");
    assert!(p.s.brush_use_on(slot) && p.s.life.vit.using.is_some());
    p.s.brush_use_tick(0, 196);
    assert_eq!(dusted(&p), "minecraft:suspicious_sand[dusted=1]");
}

/// An entity before the block keeps the use from starting and releases the one in progress. Fails
/// on the code before: entities did not count.
#[test]
fn brush_stops_behind_an_entity() {
    let (mut p, _dir) = open("m23-brush-cart");
    let slot = over_the_sand(&mut p, 2.0);
    assert!(p.s.brush_use_on(slot) && p.s.life.vit.using.is_some(), "nothing in the way");
    cmd(&mut p, "summon minecraft:minecart 0.5 -60 0.5");
    p.s.brush_use_tick(0, 196);
    assert!(p.s.life.vit.using.is_none(), "still brushing behind the minecart");
    assert_eq!(dusted(&p), "minecraft:suspicious_sand[dusted=0]");
    assert!(p.s.brush_use_on(slot), "the click is consumed all the same");
    assert!(p.s.life.vit.using.is_none(), "use started behind the minecart");
}

/// Which entities hide the block from the brush: one summoned at the feet of a player floating two
/// blocks above the ground, in a column of its own.
#[test]
fn entities_that_hide_a_block_from_the_brush() {
    let (mut p, _dir) = open("m23-brush-kinds");
    p.s.pitch = 90.0;
    let cases = [
        ("minecraft:pig", "", true),
        ("minecraft:oak_boat", "", true),
        ("minecraft:armor_stand", "", true),
        ("minecraft:armor_stand", "{Marker:1b}", false),
        ("minecraft:mannequin", "", true),
        ("minecraft:interaction", "{height:0.5f}", true),
        ("minecraft:end_crystal", "", true),
        // The eyes are inside it: it does not count.
        ("minecraft:interaction", "{height:9f}", false),
        ("minecraft:tnt", "", true),
        ("minecraft:falling_block", "{BlockState:{Name:\"minecraft:sand\"},Time:1}", true),
        ("minecraft:leash_knot", "", true),
        ("minecraft:cushion", "{color:\"red\"}", true),
        ("minecraft:item_frame", "{Facing:1b}", true),
        ("minecraft:shulker_bullet", "", true),
        ("minecraft:fireball", "", true),
        ("minecraft:small_fireball", "", false),
        ("minecraft:arrow", "", false),
        ("minecraft:item", "{Item:{id:\"minecraft:stone\",count:1}}", false),
        ("minecraft:experience_orb", "", false),
        ("minecraft:block_display", "{block_state:{Name:\"minecraft:stone\"}}", false),
        // Its box covers the whole row, but it stands two sections away: the game misses it.
        ("minecraft:interaction", "{width:100f,height:0.5f}", false),
    ];
    for (k, (kind, data, hides)) in cases.iter().enumerate() {
        let x = 6 * k as i32;
        p.s.pos = [f64::from(x) + 0.5, -58.0, 0.5];
        let ground = Some(([x, -61, 0], 1));
        assert_eq!(p.s.brush_aim(), ground, "{kind}{data}: before it is there");
        let z = if data.contains("width") { "40.5" } else { "0.5" };
        cmd(&mut p, format!("summon {kind} {x}.5 -60 {z} {data}").trim_end());
        assert_eq!(p.s.brush_aim(), if *hides { None } else { ground }, "{kind}{data}");
    }
}

/// A painting hides the wall behind it.
#[test]
fn a_painting_hides_its_wall_from_the_brush() {
    let (mut p, _dir) = open("m23-brush-painting");
    cmd(&mut p, "setblock 0 -59 0 minecraft:stone");
    (p.s.pos, p.s.yaw, p.s.pitch) = ([0.5, -60.0, 3.5], 180.0, 0.0);
    assert_eq!(p.s.brush_aim(), Some(([0, -59, 0], 3)), "the bare wall");
    cmd(&mut p, "summon minecraft:painting 0 -59 1 {facing:0b,variant:\"minecraft:kebab\"}");
    assert_eq!(kept(&p, "minecraft:painting").len(), 1, "painting hung");
    assert_eq!(p.s.brush_aim(), None);
}

/// The Ender dragon hides a block by its parts, not by its large box; a dead mob still does.
#[test]
fn dragon_parts_and_dead_mobs_hide_a_block() {
    let (mut p, _dir) = open("m23-brush-dragon");
    p.s.pitch = 90.0;
    p.s.pos = [0.5, -58.0, 0.5];
    let ground = Some((SAND, 1));
    // Sunk into the ground, its large box still reaches 1.5 blocks above it.
    let mut dragon = p.s.new_mob(Kind::EnderDragon, [0.5, -66.5, 0.5], 0.0);
    dragon.end.dragon.as_mut().expect("dragon state").parts = [[60.0, -60.0, 0.5]; 8];
    let id = dragon.id;
    p.s.add_mob(dragon);
    assert_eq!(p.s.brush_aim(), ground, "the dragon's large box");
    let i = p.s.mob_index(id).expect("dragon");
    p.s.mobs.list.get_mut(i).expect("dragon").end.dragon.as_mut().expect("dragon state").parts[3] = [0.5, -60.0, 0.5];
    assert_eq!(p.s.brush_aim(), None, "a part of the dragon");

    p.s.pos = [30.5, -58.0, 0.5];
    cmd(&mut p, "summon minecraft:pig 30.5 -60 0.5");
    let pig = p.s.mobs.list.iter_mut().find(|m| m.kind == Kind::Pig).expect("pig");
    (pig.health, pig.dead) = (0.0, true);
    assert_eq!(p.s.brush_aim(), None, "a dead pig still in the world");
}

// ---------- Boats ----------

/// No boat is placed with the eyes inside an entity one can aim at, a projectile that a hit sends
/// back counting one block around it. Fails on the code before: only mobs and vehicles counted.
#[test]
fn no_boat_from_inside_an_entity() {
    let (mut p, _dir) = open("m23-boat-eyes");
    p.s.pitch = 45.0;
    let kind = crate::boat::placement::boat_kind_of_item("minecraft:oak_boat").expect("boat kind");
    let cases = [
        ("minecraft:interaction 0.5 -60 0.5 {width:1f,height:3f}", true),
        ("minecraft:end_crystal 0.5 -60 0.5", true),
        ("minecraft:shulker_bullet 1.2 -58.5 0.5", true),
        ("minecraft:arrow 0.5 -58.6 0.5", false),
    ];
    for (k, (entity, refused)) in cases.iter().enumerate() {
        // One column of its own per case.
        let x = 8 * k as i32;
        p.s.pos = [f64::from(x) + 0.5, -60.0, 0.5];
        let mut words = entity.splitn(3, ' ');
        let (name, at_x, rest) = (words.next().unwrap(), words.next().unwrap(), words.next().unwrap());
        let at_x = at_x.parse::<f64>().unwrap() + f64::from(x);
        cmd(&mut p, &format!("summon {name} {at_x} {rest}"));
        let boat = stack("minecraft:oak_boat", 1);
        let slot = hold(&mut p, boat.clone());
        let before = p.s.carts.list.iter().flatten().count();
        p.s.boat_item_use(slot, &boat, kind);
        let placed = p.s.carts.list.iter().flatten().count() - before;
        assert_eq!(placed, usize::from(!refused), "{entity}");
        assert_eq!(p.s.slots[slot].is_some(), *refused, "{entity}: the item");
    }
}

// ---------- Frames ----------

fn kept(p: &Probe, id: &str) -> Vec<Nbt> {
    let is = |e: &Nbt| e.get("id").and_then(Nbt::as_str) == Some(id);
    p.s.entities.values().flatten().filter(|(_, e)| is(e)).map(|(_, e)| e.clone()).collect()
}

/// A frame stays up well beyond the world border and across it: since 26.4.1 only hanging one minds the
/// border. Fails on the code before: the one across it fell.
#[test]
fn a_frame_beyond_the_border_stays_up() {
    let (mut p, _dir) = open("m23-frame-border");
    p.s.game_mode = 1;
    p.s.pos = [40.5, -60.0, 8.5];
    // The border's edge is at x = 5: the first frame hangs just past it, the second far from it.
    for x in [5, 60] {
        cmd(&mut p, &format!("setblock {x} -60 0 minecraft:stone"));
        cmd(&mut p, &format!("summon minecraft:item_frame {x} -60 1 {{Facing:3b}}"));
    }
    cmd(&mut p, "worldborder set 10");
    for _ in 0..=100 {
        p.s.game_tick();
        p.s.tick += 1;
    }
    let mut left: Vec<i32> =
        kept(&p, "minecraft:item_frame").iter().map(|e| crate::decoration::block_pos_of(e)[0]).collect();
    left.sort_unstable();
    assert_eq!(left, [5, 60]);
}

fn frame_id(p: &Probe) -> i32 {
    let is = |e: &Nbt| e.get("id").and_then(Nbt::as_str) == Some("minecraft:item_frame");
    p.s.entities.values().flatten().find(|(_, e)| is(e)).map(|(id, _)| *id).expect("frame")
}

/// A map with more than 256 markers does not go into a frame, whatever item carries its number.
/// Fails on the code before: it was framed.
#[test]
fn a_map_with_too_many_markers_is_not_framed() {
    let (mut p, _dir) = open("m23-frame-map");
    cmd(&mut p, "setblock 2 -60 0 minecraft:stone");
    cmd(&mut p, "summon minecraft:item_frame 2 -60 1 {Facing:3b}");
    let frame = frame_id(&p);
    let map = p.s.map_create(0.0, 0.0, 0, true, false);
    let framed = |p: &Probe| kept(p, "minecraft:item_frame")[0].get("Item").is_some();
    for (tracked, item) in [(257, "minecraft:filled_map"), (257, "minecraft:stick"), (256, "minecraft:filled_map")] {
        p.s.maps.maps.get_mut(&map).expect("map").tracked = tracked;
        let mut held = stack(item, 1);
        set_component(&mut held, "minecraft:map_id", Nbt::Int(map));
        let slot = hold(&mut p, held);
        p.s.deco_interact(frame, 0, [0.0; 3], false);
        let taken = p.s.slots[slot].is_none();
        assert_eq!((framed(&p), taken), (tracked == 256, tracked == 256), "{item}, {tracked} markers");
    }
}

/// Where sound `name` was made since the last look.
fn sounds_at(p: &mut Probe, name: &str) -> Vec<[f64; 3]> {
    let id = p.s.sound_id(name).expect("known sound");
    let made = |e: &Event| match e {
        Event::Sound(s) if s.sound == SoundRef::Id(id) => s.pos,
        _ => None,
    };
    p.take_events().iter().filter_map(made).collect()
}

fn sounds(p: &mut Probe, name: &str) -> usize {
    sounds_at(p, name).len()
}

/// Reading a frame that holds something makes the sound of the item again: summoned, changed by a
/// command (even without a word on its item), loaded with its chunk near a player. Fails on the
/// code before: only a click made it.
#[test]
fn a_frame_read_again_makes_its_sound() {
    const ADDED: &str = "minecraft:entity.item_frame.add_item";
    let (mut p, _dir) = open("m23-frame-sound");
    let _ = p.take_events();
    let stick = "Item:{id:\"minecraft:stick\",count:1}";
    let frame = "@e[type=minecraft:item_frame,limit=1]";
    cmd(&mut p, "summon minecraft:item_frame 2 -60 1 {Facing:3b,Fixed:1b}");
    assert_eq!(sounds(&mut p, ADDED), 0, "empty frame summoned");
    cmd(&mut p, &format!("data merge entity {frame} {{ItemRotation:1b}}"));
    assert_eq!(sounds(&mut p, ADDED), 0, "empty frame read again");
    cmd(&mut p, &format!("data merge entity {frame} {{{stick}}}"));
    assert_eq!(sounds(&mut p, ADDED), 1, "item given by a command");
    cmd(&mut p, &format!("data merge entity {frame} {{ItemRotation:2b}}"));
    assert_eq!(sounds(&mut p, ADDED), 1, "item left alone");
    cmd(&mut p, &format!("data merge entity {frame} {{Silent:1b}}"));
    assert_eq!(sounds(&mut p, ADDED), 0, "silent frame");
    cmd(&mut p, &format!("summon minecraft:glow_item_frame 4 -60 1 {{Facing:3b,Fixed:1b,{stick}}}"));
    let _ = p.take_events();

    // The chunk of a loaded frame, 24 blocks away then 8, while a world opens then in the game.
    let loaded = kept(&p, "minecraft:glow_item_frame")[0].clone();
    let chunk = (40, 40);
    let mut far = loaded;
    crate::nbtio::set(&mut far, "Pos", Nbt::List([648.5, -59.5, 640.03].map(Nbt::Double).to_vec()));
    p.s.entities.insert(chunk, vec![(900_000, far)]);
    let load = |p: &mut Probe, x: f64| {
        p.s.pos = [x, -60.0, 640.5];
        p.s.deco.adopted.remove(&chunk);
        p.s.deco_adopt(&[chunk]);
        sounds(p, "minecraft:entity.glow_item_frame.add_item")
    };
    assert_eq!(load(&mut p, 624.5), 0, "24 blocks away");
    assert_eq!(load(&mut p, 640.5), 1, "8 blocks away");
    p.s.prep_open(Default::default());
    assert_eq!(load(&mut p, 640.5), 0, "world still opening");
}

/// A frame summoned with an item makes its sound where it is read, before it is placed: at the
/// `Pos` of its data, at the world's origin without one, in the block's middle against its north
/// side whatever its `Facing`. Fails on the code before: the sound came from the summoned frame.
#[test]
fn a_summoned_frame_sounds_where_its_data_puts_it() {
    const ADDED: &str = "minecraft:entity.item_frame.add_item";
    let (mut p, _dir) = open("m23-frame-summon");
    let mut summoned = |near: [f64; 3], pos: &str| {
        p.s.pos = near;
        let _ = p.take_events();
        let fields = format!("Facing:4b,Fixed:1b,{pos}Item:{{id:\"minecraft:stick\",count:1}}");
        cmd(&mut p, &format!("summon minecraft:item_frame 4 -60 1 {{{fields}}}"));
        sounds_at(&mut p, ADDED)
    };
    assert_eq!(summoned([4.5, -60.0, 1.5], ""), [[0.0; 3]; 0], "next to the frame, far from the origin");
    assert_eq!(summoned([8.5, 0.0, 0.5], ""), [[0.5, 0.5, 0.031_25]], "near the origin");
    let there = "Pos:[4.5d,-59.5d,1.5d],";
    assert_eq!(summoned([4.5, -60.0, 1.5], there), [[4.5, -59.5, 1.031_25]], "position in the data");
    assert_eq!(summoned([8.5, 0.0, 0.5], there), [[0.0; 3]; 0], "far from the position in the data");
    let block = "Pos:[4.5d,-59.5d,1.5d],block_pos:[I;6,-60,3],";
    assert_eq!(summoned([4.5, -60.0, 1.5], block), [[6.5, -59.5, 3.031_25]], "block in the data");
}

/// A frame whose `Pos` a command changes keeps its block when that one is less than 16 blocks away:
/// the sound comes from there, against the side it was hung on before the reading. Fails on the code
/// before: it came from the `Pos` written.
#[test]
fn a_frame_moved_by_a_command_sounds_from_its_block() {
    const ADDED: &str = "minecraft:entity.item_frame.add_item";
    let (mut p, _dir) = open("m23-frame-moved");
    cmd(&mut p, "summon minecraft:item_frame 2 -60 1 {block_pos:[I;2,-60,1],Facing:3b,Fixed:1b,Item:{id:\"minecraft:stick\",count:1}}");
    let mut moved = |fields: &str| {
        let _ = p.take_events();
        cmd(&mut p, &format!("data merge entity @e[type=minecraft:item_frame,limit=1] {{{fields}}}"));
        sounds_at(&mut p, ADDED)
    };
    assert_eq!(moved("ItemRotation:1b"), [[2.5, -59.5, 1.031_25]], "left where it is");
    assert_eq!(moved("Pos:[6.5d,-59.5d,1.5d],Facing:4b"), [[2.5, -59.5, 1.031_25]], "four blocks away");
}

/// A frame or a painting hangs on a block, not at the `Pos` a command writes: summoned, on the block
/// it is summoned in; changed by `/data`, on the one it had, unless `Pos` is 16 blocks away or more.
/// Fails on the code before: the `Pos` written was kept and moved it.
#[test]
fn a_hung_entity_stays_on_its_block() {
    let (mut p, _dir) = open("m23-hung-block");
    for (kind, facing) in [("item_frame", "Facing:3b,Fixed:1b"), ("painting", "facing:0b,variant:\"minecraft:kebab\"")] {
        cmd(&mut p, &format!("summon minecraft:{kind} 2 -60 1 {{block_pos:[I;4,-60,1],{facing}}}"));
        let place = |p: &Probe| {
            let e = &kept(p, &format!("minecraft:{kind}"))[0];
            let Some(Nbt::IntArray(block)) = e.get("block_pos") else { panic!("{kind}: no block") };
            (block.clone(), crate::nbtio::f64s::<3>(e.get("Pos")).expect("position"))
        };
        let on_its_block = (vec![2, -60, 1], [2.5, -59.5, 1.031_25]);
        assert_eq!(place(&p), on_its_block, "{kind} summoned");
        let mut data = |fields: &str| {
            cmd(&mut p, &format!("data merge entity @e[type=minecraft:{kind},limit=1] {{{fields}}}"));
            place(&p)
        };
        assert_eq!(data("Pos:[6.5d,-59.5d,1.5d]"), on_its_block, "{kind}: four blocks away");
        assert_eq!(data("block_pos:[I;3,-60,1]"), (vec![3, -60, 1], [3.5, -59.5, 1.031_25]), "{kind}: another block");
        assert_eq!(data("Pos:[23.5d,-59.5d,1.5d]"), (vec![23, -60, 1], [23.5, -59.5, 1.031_25]), "{kind}: too far");
    }
}

/// Block and position of the only entity `id`.
fn attached_at(p: &Probe, id: &str) -> (Vec<i32>, [f64; 3]) {
    let e = &kept(p, id)[0];
    let Some(Nbt::IntArray(block)) = e.get("block_pos") else { panic!("{id}: no block") };
    (block.clone(), crate::nbtio::f64s::<3>(e.get("Pos")).expect("position"))
}

/// Last position the client was given by a teleport since the last look.
fn told(p: &mut Probe) -> Option<[f64; 3]> {
    use rc_client::EntityEvent::Teleport;
    p.take_events().iter().rev().find_map(|e| if let Event::Entity(Teleport(t)) = e { Some(t.pos) } else { None })
}

/// What is attached to a block and teleported by a command is attached to the block of the point it
/// arrives at, back in its place there, whether it was summoned or put by hand, and the client is
/// told that place (the block itself for a painting). Fails on the code before: it stayed on its
/// former block.
#[test]
fn a_teleported_attached_entity_changes_blocks() {
    let (mut p, _dir) = open("m23-attached-tp");
    // The painting is two blocks wide: its middle lies on the edge of the next block.
    let wide = "facing:0b,variant:\"minecraft:pool\"";
    for (kind, fields, place, seen) in [
        ("item_frame", "Facing:3b,Fixed:1b", [0.5, 0.5, 0.031_25], [0.5, 0.5, 0.031_25]),
        ("painting", wide, [1.0, 0.5, 0.031_25], [0.0; 3]),
        ("cushion", "", [0.25, 0.0, 0.75], [0.25, 0.0, 0.75]),
    ] {
        let id = format!("minecraft:{kind}");
        let at = |block: [i32; 3], d: [f64; 3]| std::array::from_fn::<f64, 3, _>(|i| f64::from(block[i]) + d[i]);
        cmd(&mut p, &format!("summon {id} 2.25 -60 1.75 {{block_pos:[I;4,-60,1],{fields}}}"));
        assert_eq!(attached_at(&p, &id), (vec![2, -60, 1], at([2, -60, 1], place)), "{kind} summoned");
        let _ = told(&mut p);
        cmd(&mut p, &format!("tp @e[type={id}] 5.25 -60 1.75"));
        assert_eq!(attached_at(&p, &id), (vec![5, -60, 1], at([5, -60, 1], place)), "{kind} teleported");
        assert_eq!(told(&mut p), Some(at([5, -60, 1], seen)), "{kind}: told to the client");
        cmd(&mut p, &format!("spreadplayers 20 20 1 2 false @e[type={id}]"));
        let (block, pos) = attached_at(&p, &id);
        assert!(block[0] > 10 && block[2] > 10, "{kind} spread: {block:?}");
        assert_eq!(pos.map(|v| v.floor() as i32)[2], block[2], "{kind} spread");
    }
}

/// The same for a frame hung by hand on a wall: its next check looks at the new block.
#[test]
fn a_frame_hung_by_hand_follows_its_teleport() {
    let (mut p, _dir) = open("m23-hand-frame-tp");
    for x in [2, 5] {
        cmd(&mut p, &format!("setblock {x} -60 0 minecraft:stone"));
    }
    hold(&mut p, stack("minecraft:item_frame", 1));
    assert!(p.s.use_hand_on_block(0, [2, -60, 0], crate::blocks::Dir::South, [0.5, 0.5, 1.0]));
    assert_eq!(attached_at(&p, "minecraft:item_frame").0, [2, -60, 1]);
    cmd(&mut p, "tp @e[type=minecraft:item_frame] 5 -60 1");
    assert_eq!(attached_at(&p, "minecraft:item_frame"), (vec![5, -60, 1], [5.5, -59.5, 1.031_25]));
    let checks = |p: &mut Probe| {
        for _ in 0..=100 {
            p.s.game_tick();
            p.s.tick += 1;
        }
        kept(p, "minecraft:item_frame").len()
    };
    cmd(&mut p, "setblock 2 -60 0 minecraft:air");
    assert_eq!(checks(&mut p), 1, "its former wall gone");
    cmd(&mut p, "setblock 5 -60 0 minecraft:air");
    assert_eq!(checks(&mut p), 0, "its wall gone");
}

/// Turned by `/rotate`, a painting two blocks wide keeps its block, for the server and for the
/// client, though its middle lies in the next one. Fails on the code before for the client: it was
/// told the middle, and hung the painting one block further.
#[test]
fn a_turned_painting_keeps_its_block() {
    let (mut p, _dir) = open("m23-painting-rotate");
    cmd(&mut p, "summon minecraft:painting 2 -60 1 {facing:0b,variant:\"minecraft:pool\"}");
    let hung = (vec![2, -60, 1], [3.0, -59.5, 1.031_25]);
    assert_eq!(attached_at(&p, "minecraft:painting"), hung);
    for turn in ["90 0", "facing 8 -60 8"] {
        let _ = told(&mut p);
        cmd(&mut p, &format!("rotate @e[type=minecraft:painting,limit=1] {turn}"));
        assert_eq!(attached_at(&p, "minecraft:painting"), hung, "{turn}");
        assert!(told(&mut p).is_none_or(|at| at == [2.0, -60.0, 1.0]), "{turn}: told to the client");
    }
}

/// A frame whose block `/data` changes is shown on it at once. Fails on the code before: the client
/// kept it on the former one.
#[test]
fn a_frame_moved_by_data_is_told_to_the_client() {
    let (mut p, _dir) = open("m23-frame-data-told");
    cmd(&mut p, "summon minecraft:item_frame 2 -60 1 {Facing:3b,Fixed:1b}");
    let mut data = |fields: &str| {
        let _ = told(&mut p);
        cmd(&mut p, &format!("data merge entity @e[type=minecraft:item_frame,limit=1] {{{fields}}}"));
        told(&mut p)
    };
    assert_eq!(data("block_pos:[I;3,-60,1]"), Some([3.5, -59.5, 1.031_25]));
    assert_eq!(data("ItemRotation:1b"), None, "left on its block");
}

/// The frame a new structure hangs with its item (elytra of an end ship) makes its sound too, from
/// its place. Fails on the code before: silent.
#[test]
fn a_frame_hung_by_a_structure_makes_its_sound() {
    let (mut p, _dir) = open("m23-frame-structure");
    p.s.pos = [4.5, -60.0, 4.5];
    cmd(&mut p, "summon minecraft:item_frame 4 -60 1 {Facing:3b,Fixed:1b,Item:{id:\"minecraft:elytra\",count:1}}");
    let hung = kept(&p, "minecraft:item_frame")[0].clone();
    let _ = p.take_events();
    p.s.gen_arrived(vec![((0, 0), vec![hung])], Vec::new(), Vec::new());
    assert_eq!(sounds_at(&mut p, "minecraft:entity.item_frame.add_item"), [[4.5, -59.5, 1.031_25]]);
}

// ---------- Items used on a block ----------

/// A map noting a banner and a rocket launched from a block are uses of an item on a block for the
/// advancements; a map refused by the banner is not, and no arm swings. Fails on the code before:
/// the refused map counted.
#[test]
fn a_map_or_a_rocket_used_on_a_block_counts_for_the_advancements() {
    let (mut p, _dir) = open("m23-used-on-block");
    cmd(&mut p, "setblock 3 -60 3 minecraft:red_banner");
    let near = p.s.map_create(0.0, 0.0, 0, true, false);
    let far = p.s.map_create(1000.0, 0.0, 0, true, false);
    let map = |id: i32| {
        let mut held = stack("minecraft:filled_map", 1);
        set_component(&mut held, "minecraft:map_id", Nbt::Int(id));
        held
    };
    let uses = [
        (map(far), [3, -60, 3], false),
        (map(near), [3, -60, 3], true),
        (stack("minecraft:firework_rocket", 1), [5, -61, 5], true),
    ];
    for (held, at, counts) in uses {
        let used = "test:used";
        let criterion = serde_json::json!({"criteria": {"c": {"trigger": "minecraft:item_used_on_block"}}});
        let tree = crate::progress::Tree::build([(used.to_owned(), criterion)].into());
        p.s.prog.reload(std::sync::Arc::new(tree));
        let label = format!("{} at {at:?}", held.id);
        hold(&mut p, held);
        let worked = p.s.use_hand_on_block(0, at, crate::blocks::Dir::Up, [0.5; 3]);
        assert_eq!(worked, counts, "{label}: the click, told by a swing of the arm");
        assert_eq!(p.s.prog.done(p.s.prog.tree.index[used]), counts, "{label}");
    }
}

// ---------- Hives ----------

const HIVE: [i32; 3] = [8, -60, 8];

/// Hive facing south with one bee inside, due out at its second tick.
fn hive_with_a_bee(p: &mut Probe) {
    cmd(p, "time set 1000");
    cmd(
        p,
        "setblock 8 -60 8 minecraft:beehive[facing=south]{bees:[{entity_data:{id:\"minecraft:bee\"},min_ticks_in_hive:600,ticks_in_hive:601}]}",
    );
    p.s.mobs.rec.vib.log.clear();
}

/// Source and state of the events "block changed" at the hive's centre, forgotten once read.
fn hive_changes(p: &mut Probe) -> Vec<(Option<Src>, Option<u32>)> {
    let centre = HIVE.map(|v| f64::from(v) + 0.5);
    let log = std::mem::take(&mut p.s.mobs.rec.vib.log);
    log.into_iter().filter(|e| e.0 == "minecraft:block_change" && e.1 == centre).map(|e| (e.2, e.3)).collect()
}

/// A bee leaving or entering its hive is heard by the sculk, as the bee's doing. Fails on the code
/// before: no event.
#[test]
fn a_bee_in_or_out_of_its_hive_is_heard() {
    let (mut p, _dir) = open("m23-hive-events");
    hive_with_a_bee(&mut p);
    let hive = p.s.get(HIVE);
    p.s.hive_tick(HIVE);
    let id = p.s.mobs.list.iter().find(|m| m.kind == Kind::Bee).expect("bee out").id;
    let by_the_bee = vec![(Some(Src::Living(Ent::Mob(id))), Some(hive))];
    assert_eq!(hive_changes(&mut p), by_the_bee, "out");
    let i = p.s.mob_index(id).expect("bee");
    let mut bee = p.s.mobs.list.take(i).expect("bee");
    crate::mobs::wild::hive::add_occupant(&mut p.s, HIVE, &mut bee);
    p.s.mobs.list.put(i, bee);
    assert_eq!(hive_changes(&mut p), by_the_bee, "in");
}

/// The bees of a hive the wither breaks around itself come out before its loot, all alive. Fails on
/// the code before: they went with the hive.
#[test]
fn the_wither_frees_the_bees_of_a_hive() {
    let (mut p, _dir) = open("m23-hive-wither");
    hive_with_a_bee(&mut p);
    let mut wither = p.s.new_mob(Kind::Wither, [8.5, -60.0, 9.5], 0.0);
    wither.wither.inv = 0;
    wither.wither.destroy_blocks_tick = 1;
    p.s.add_mob(wither);
    p.s.game_tick();
    assert_eq!(state_string(&p.s, p.s.get(HIVE)), "minecraft:air", "hive still there");
    let bees = p.s.mobs.list.iter().filter(|m| m.kind == Kind::Bee && !m.removed).count();
    assert_eq!(bees, 1);
}
