//! Clicks on a block, world side: which of the block and the item acts, what the player's
//! advancements and statistics hear of it, what a spectator may open, the build limit messages, the
//! lectern shared by several readers. Fresh flat world; the 26.3 data cache and the client jar are
//! required (absent: FAILURE).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_client::Event;
use rc_data::PropKey;
use rc_proto::nbt::Nbt;
use rc_proto::varint::write_varint;
use rc_proto::{BlockPos, Encode};
use rc_packets::play::{SoundPacket, SoundRef};
use serde_json::{Value, json};

use crate::blocks::probe::{Probe, state_string};
use crate::blocks::{Dir, flag};
use crate::mobs::brains::InteractSwing;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::OFF_HAND_SLOT;

type P = [i32; 3];

/// First layer of air of the flat world.
const Y: i32 = -60;

/// Survival player in the middle of the world, whose client holds the chunks around.
fn world_and_folder(tag: &str) -> (Probe, PathBuf) {
    let (mut p, dir) = new_world(&format!("m02-{tag}"));
    p.s.held = 0;
    for x in -1..=1 {
        for z in -1..=1 {
            p.s.sent.insert((x, z));
        }
    }
    (p, dir)
}

fn world(tag: &str) -> Probe {
    world_and_folder(tag).0
}

fn set(p: &mut Probe, at: P, block: &str) {
    run(p, &format!("setblock {} {} {} {block}", at[0], at[1], at[2]));
}

/// `item` (its components written as in a command) in the main or off hand.
fn hold(p: &mut Probe, hand: i32, item: &str, count: i32) {
    let slot = if hand == 0 { "weapon.mainhand" } else { "weapon.offhand" };
    run(p, &format!("item replace entity @a {slot} with {item} {count}"));
}

/// Number of items left in the main hand.
fn left(p: &Probe) -> i32 {
    p.s.slots[36].as_ref().map_or(0, |s| s.count)
}

fn name(p: &Probe, at: P) -> String {
    state_string(&p.s, p.s.get(at)).split('[').next().unwrap_or("").to_owned()
}

fn is_on(p: &Probe, at: P, key: PropKey) -> bool {
    p.s.view().get_bool(p.s.get(at), key)
}

/// The packet of a click on the middle of a face of `at`, as the client sends it; what the client
/// is told.
fn click_face(p: &mut Probe, hand: i32, at: P, face: Dir) -> Vec<Event> {
    let _ = p.take_events();
    p.s.mobs.interaction_swing = InteractSwing::None;
    let mut packet = Vec::new();
    write_varint(&mut packet, p.s.peer.ids().use_item_on);
    write_varint(&mut packet, hand);
    BlockPos { x: at[0], y: at[1], z: at[2] }.encode(&mut packet);
    write_varint(&mut packet, face as i32);
    face.step().iter().for_each(|&d| (0.5 + 0.5 * d as f32).encode(&mut packet));
    packet.extend([0, 0]); // not inside the block, not on the world border
    write_varint(&mut packet, 1);
    p.s.dispatch_packet(&packet);
    p.take_events()
}

/// Same on the top face.
fn click(p: &mut Probe, hand: i32, at: P) -> Vec<Event> {
    click_face(p, hand, at, Dir::Up)
}

/// Closes the menu a click opened; false if none was.
fn menu_opened(p: &mut Probe) -> bool {
    p.s.life.menu.take().is_some()
}

fn done(p: &Probe, id: &str) -> bool {
    p.s.prog.done(p.s.prog.tree.get(id).expect("advancement"))
}

/// Keys of the messages above the hotbar.
fn bars(evs: &[Event]) -> Vec<String> {
    evs.iter()
        .filter_map(|e| match e {
            Event::ActionBar(c) => match &c.content {
                rc_text::Content::Translate { key, .. } => Some(key.to_string()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Sounds named `name` the player's client was sent since the last look.
fn sounds(p: &Probe, name: &str) -> Vec<SoundPacket> {
    let id = p.s.sound_id(name).expect("known sound");
    let all = p.take_events().into_iter().filter_map(|e| if let Event::Sound(s) = e { Some(s) } else { None });
    all.filter(|s| matches!(s.sound, SoundRef::Id(i) if i == id)).collect()
}

/// The player's advancements replaced by `list`, none obtained.
fn only(p: &mut Probe, list: BTreeMap<String, Value>) {
    p.s.prog.got.iter_mut().flatten().for_each(|date| *date = None);
    p.s.prog.reload(Arc::new(crate::progress::Tree::build(list)));
}

/// From now on the triggers of a use are counted in experience: 1 for each block placed, 10 for
/// each item used on a block, 100 for each block used by an empty hand, 1000 for any use of a
/// block. Each has an advancement worth that much, taken back at once by its own reward.
fn count_triggers(p: &mut Probe, dir: &Path) {
    let mut list = BTreeMap::new();
    let pack = dir.join("datapacks").join("m02");
    let (functions, advancements) = (pack.join("data/m02/function"), pack.join("data/m02/advancement"));
    for folder in [&functions, &advancements] {
        std::fs::create_dir_all(folder).expect("pack folder");
    }
    for (i, t) in ["placed_block", "item_used_on_block", "default_block_use", "any_block_use"].iter().enumerate() {
        std::fs::write(functions.join(format!("{t}.mcfunction")), format!("advancement revoke @s only m02:{t}\n"))
            .expect("function");
        let rewards = json!({ "experience": 10_i64.pow(i as u32), "function": format!("m02:{t}") });
        let criteria = json!({ "c": { "trigger": format!("minecraft:{t}") } });
        let advancement = json!({ "criteria": criteria, "rewards": rewards });
        // In the pack too: a function is read with the names of the advancements known.
        std::fs::write(advancements.join(format!("{t}.json")), advancement.to_string()).expect("advancement");
        list.insert(format!("m02:{t}"), advancement);
    }
    let meta = r#"{"pack":{"description":"m02","min_format":129,"max_format":129}}"#;
    std::fs::write(pack.join("pack.mcmeta"), meta).expect("pack");
    run(p, "reload");
    only(p, list);
}

/// Triggers heard during a click of the main hand on `at` (see `count_triggers`).
fn heard(p: &mut Probe, at: P) -> i32 {
    let before = p.s.life.vit.xp_total;
    click(p, 0, at);
    p.s.life.vit.xp_total - before
}

// ---------------------------------------------------------------------------------------------
// The block first, then the item.

/// A rocket, an End crystal, a spawn egg or a bucketed cube held in front of a chest: the click
/// opens the chest and the item stays; sneaking, the item acts. Before, those items took the click
/// over from the block, whatever it was.
#[test]
fn the_block_answers_before_the_item() {
    let mut p = world("block-first");
    let chest = [2, Y, 0];
    set(&mut p, chest, "minecraft:chest");
    for item in ["firework_rocket", "end_crystal", "pig_spawn_egg", "sulfur_cube_bucket"] {
        hold(&mut p, 0, &format!("minecraft:{item}"), 1);
        click(&mut p, 0, chest);
        assert!(menu_opened(&mut p), "{item}: the chest stayed shut");
        assert_eq!(left(&p), 1, "{item}: used up");
    }
    let lever = [2, Y, 2];
    set(&mut p, lever, "minecraft:lever[face=floor]");
    hold(&mut p, 0, "minecraft:pig_spawn_egg", 1);
    click(&mut p, 0, lever);
    assert!(is_on(&p, lever, PropKey::Powered), "lever not pulled");
    assert_eq!(left(&p), 1, "egg used on a lever");
    p.s.sneaking = true;
    click(&mut p, 0, lever);
    assert_eq!(left(&p), 0, "sneaking, the egg is used");
    assert!(p.s.mobs.list.iter().any(|m| m.kind == Kind::Pig), "no pig");
    hold(&mut p, 0, "minecraft:firework_rocket", 2);
    click(&mut p, 0, chest);
    assert!(!menu_opened(&mut p), "chest opened while sneaking");
    assert_eq!(left(&p), 1, "sneaking, the rocket goes off");
}

/// A wooden shelf only takes what the main hand holds. Before, it took the off hand's item too.
#[test]
fn a_shelf_ignores_the_off_hand() {
    let mut p = world("shelf");
    let shelf = [2, Y, 0];
    set(&mut p, shelf, "minecraft:oak_shelf[facing=west]");
    hold(&mut p, 1, "minecraft:stick", 1);
    click_face(&mut p, 1, shelf, Dir::West);
    assert!(p.s.slots[OFF_HAND_SLOT].is_some(), "the shelf took the off hand's item");
    p.s.slots[OFF_HAND_SLOT] = None;
    hold(&mut p, 0, "minecraft:stick", 1);
    click_face(&mut p, 0, shelf, Dir::West);
    assert_eq!(left(&p), 0, "the shelf left the main hand's item");
}

/// A sign takes the ink of the hand that clicks. Before, it only looked at the main hand.
#[test]
fn a_sign_takes_the_ink_of_the_off_hand() {
    let mut p = world("sign");
    let sign = [2, Y, 0];
    set(&mut p, sign, "minecraft:oak_sign[rotation=0]{front_text:{messages:[\"a\",\"\",\"\",\"\"]}}");
    p.s.pos = [2.5, f64::from(Y), 3.5];
    hold(&mut p, 1, "minecraft:glow_ink_sac", 2);
    click(&mut p, 1, sign);
    assert_eq!(p.s.slots[OFF_HAND_SLOT].as_ref().map(|s| s.count), Some(1), "one ink sac used");
    assert!(done(&p, "minecraft:husbandry/make_a_sign_glow"));
}

/// An item cooling down does nothing on a block either. Before, a block item was placed all the
/// same.
#[test]
fn an_item_cooling_down_is_not_used_on_a_block() {
    let mut p = world("cooldown");
    hold(&mut p, 0, "minecraft:stone[minecraft:use_cooldown={seconds:5}]", 5);
    click(&mut p, 0, [2, Y - 1, 0]);
    assert_eq!((name(&p, [2, Y, 0]).as_str(), left(&p)), ("minecraft:stone", 4));
    click(&mut p, 0, [3, Y - 1, 0]);
    assert_eq!((name(&p, [3, Y, 0]).as_str(), left(&p)), ("minecraft:air", 4), "placed while cooling down");
    let lever = [2, Y, 2];
    set(&mut p, lever, "minecraft:lever[face=floor]");
    click(&mut p, 0, lever);
    assert!(is_on(&p, lever, PropKey::Powered), "the block still answers");
}

// ---------------------------------------------------------------------------------------------
// Advancements and statistics.

/// Advancements of the base game earned by an item the block itself takes: the last charge of a
/// respawn anchor, honey above a campfire, a vault's key. Before, those uses went unnoticed.
#[test]
fn uses_a_block_takes_earn_their_advancements() {
    let mut p = world("advancements");
    let anchor = [2, Y, 0];
    set(&mut p, anchor, "minecraft:respawn_anchor[charges=3]");
    hold(&mut p, 0, "minecraft:glowstone", 1);
    click(&mut p, 0, anchor);
    assert!(done(&p, "minecraft:nether/charge_respawn_anchor"));

    let hive = [2, Y + 1, 2];
    set(&mut p, [2, Y, 2], "minecraft:campfire");
    set(&mut p, hive, "minecraft:beehive[honey_level=5]");
    hold(&mut p, 0, "minecraft:glass_bottle", 1);
    click(&mut p, 0, hive);
    assert!(done(&p, "minecraft:husbandry/safely_harvest_honey"));

    let vault = [2, Y, -2];
    set(&mut p, vault, "minecraft:vault[vault_state=active]");
    hold(&mut p, 0, "minecraft:trial_key", 1);
    click(&mut p, 0, vault);
    assert_eq!(left(&p), 0, "key refused");
    assert!(done(&p, "minecraft:adventure/under_lock_and_key"));
}

/// Each use is told once: a block placed, an item the block takes, a hand on the block, a minecart
/// on its rail. Only what the game itself also tells before the change is told twice (a log
/// stripped). Before, uses a block took were not told at all, others twice.
#[test]
fn one_click_tells_each_trigger_once() {
    let (mut p, dir) = world_and_folder("triggers");
    count_triggers(&mut p, &dir);
    let cases = [
        ("minecraft:stone", "minecraft:stone", 1011),
        ("minecraft:stone", "minecraft:stick", 0),
        ("minecraft:lever[face=floor]", "minecraft:stick", 1100),
        ("minecraft:lever[face=floor]", "minecraft:air", 1100),
        ("minecraft:respawn_anchor", "minecraft:glowstone", 1010),
        ("minecraft:rail", "minecraft:minecart", 1010),
        ("minecraft:lodestone", "minecraft:compass", 1010),
        ("minecraft:oak_log", "minecraft:iron_axe", 1020),
    ];
    for (i, (block, item, expected)) in cases.into_iter().enumerate() {
        let at = [2 + (i as i32 % 2), Y, i as i32 - 3];
        set(&mut p, at, block);
        hold(&mut p, 0, item, 1);
        assert_eq!(heard(&mut p, at), expected, "{item} on {block}");
    }
}

/// The stack told with any use of a block is what the click left in the hand: nothing of the last
/// glowstone, the rest of a larger stack.
#[test]
fn any_block_use_sees_what_is_left_of_the_stack() {
    let mut p = world("left-stack");
    let holds = json!([{ "condition": "minecraft:match_tool", "predicate": { "items": "minecraft:glowstone" } }]);
    let use_of = json!({ "trigger": "minecraft:any_block_use", "conditions": { "location": holds } });
    let at = [2, Y, 0];
    for (count, expected) in [(1, false), (2, true)] {
        only(&mut p, BTreeMap::from([("m02:left".to_owned(), json!({ "criteria": { "c": use_of } }))]));
        set(&mut p, at, "minecraft:respawn_anchor[charges=0]");
        hold(&mut p, 0, "minecraft:glowstone", count);
        click(&mut p, 0, at);
        assert_eq!(done(&p, "m02:left"), expected, "stack of {count}");
    }
}

/// A shelf swaps whole stacks: the one told with this use of a block is the stack that clicked,
/// still full, whatever the shelf gave back. Before, nothing was told when the shelf was empty or
/// held another item, and the stack it gave back when it held the same one.
#[test]
fn any_block_use_sees_the_stack_a_shelf_took() {
    let mut p = world("shelf-stack");
    let holds = json!([{ "condition": "minecraft:match_tool", "predicate": { "items": "minecraft:glowstone", "count": 5 } }]);
    let use_of = json!({ "trigger": "minecraft:any_block_use", "conditions": { "location": holds } });
    let at = [2, Y, 0];
    set(&mut p, [2, Y - 1, 0], "minecraft:redstone_block");
    p.s.held = 7; // the slot a powered shelf on its own swaps with its middle
    for powered in [false, true] {
        for (inside, back) in [(None, 0), (Some("stick"), 1), (Some("glowstone"), 1)] {
            only(&mut p, BTreeMap::from([("m02:took".to_owned(), json!({ "criteria": { "c": use_of } }))]));
            let items = inside.map_or(String::new(), |i| format!("{{Slot:1b,id:\"minecraft:{i}\",count:1}}"));
            set(&mut p, at, "minecraft:stone"); // the last shelf gone
            set(&mut p, at, &format!("minecraft:oak_shelf[facing=west,powered={powered}]{{Items:[{items}]}}"));
            hold(&mut p, 0, "minecraft:glowstone", 5);
            click_face(&mut p, 0, at, Dir::West);
            let case = format!("powered: {powered}, inside: {inside:?}");
            assert_eq!(p.s.slots[36 + 7].as_ref().map_or(0, |s| s.count), back, "swapped, {case}");
            assert!(done(&p, "m02:took"), "{case}");
        }
    }
}

/// Without hunger the carrot is not eaten either: that click does nothing and tells nothing.
#[test]
fn a_full_player_does_not_eat_off_a_block() {
    let (mut p, dir) = world_and_folder("full");
    count_triggers(&mut p, &dir);
    let floor = [2, Y - 1, 0];
    set(&mut p, floor, "minecraft:stone");
    p.s.life.vit.food = 20;
    hold(&mut p, 0, "minecraft:carrot", 3);
    assert_eq!(heard(&mut p, floor), 0);
    assert!(p.s.life.vit.using.is_none(), "eating");
    assert_eq!((left(&p), p.s.stat_value("minecraft:used", "minecraft:carrot")), (3, 0));
}

/// A carrot that cannot be planted is eaten off the block: this click already counts as a use and
/// starts the item's cooldown, the end of the meal counts again; no arm swings. Before, nothing was
/// told and only the end counted.
#[test]
fn eating_off_a_block_counts_at_both_ends() {
    let (mut p, dir) = world_and_folder("eat");
    count_triggers(&mut p, &dir);
    let floor = [2, Y - 1, 0];
    set(&mut p, floor, "minecraft:stone");
    p.s.life.vit.food = 6;
    let used = |p: &Probe| p.s.stat_value("minecraft:used", "minecraft:carrot");
    hold(&mut p, 0, "minecraft:carrot[minecraft:use_cooldown={seconds:30}]", 3);
    assert_eq!(heard(&mut p, floor), 1010, "item used on a block, any use of a block");
    assert!(p.s.life.vit.using.is_some(), "not eating");
    assert!(matches!(p.s.mobs.interaction_swing, InteractSwing::None), "arm swung");
    assert_eq!((left(&p), used(&p)), (3, 1), "count and statistic at the start");
    let carrot = p.s.slots[36].clone().expect("carrots");
    assert!(p.s.on_cooldown(&carrot), "no cooldown at the start");
    for _ in 0..40 {
        p.s.vitals_tick();
    }
    assert_eq!((left(&p), used(&p)), (2, 2), "count and statistic at the end");

    // Eaten at once: both counts in one click, one carrot fewer.
    p.s.life.vit.food = 6;
    hold(&mut p, 0, "minecraft:carrot[minecraft:consumable={consume_seconds:0.0}]", 3);
    p.s.proj_player.cooldowns.clear();
    click(&mut p, 0, floor);
    assert!(p.s.life.vit.using.is_none(), "still eating");
    assert_eq!((left(&p), used(&p)), (2, 4), "eaten at once");
}

// ---------------------------------------------------------------------------------------------
// Placement.

/// Scaffolding goes where the player stands: nothing is ever in its way, in what the client
/// foresees as on the server. Before, the player's own body refused it.
#[test]
fn scaffolding_is_placed_where_the_player_stands() {
    use crate::placement_prediction::{BlockClick, PlacementPredictor, PlacingPlayer};
    let mut p = world("scaffolding");
    let floor = [0, Y - 1, 0];
    let predictor = PlacementPredictor::new(&p.s.data);
    let player = PlacingPlayer { yaw: 0.0, pitch: 90.0, sneaking: false, hit_inside: false, game_master: false };
    for (item, expected) in [("minecraft:stone", "minecraft:air"), ("minecraft:scaffolding", "minecraft:scaffolding")] {
        let at = [0.5, f64::from(Y), 0.5];
        let foreseen = predictor.predict(
            &p.s.data,
            &crate::placement_prediction_tests::ServerWorldSeenByClient(&p.s),
            &player,
            &BlockClick { item, clicked: floor, face: Dir::Up as u8, at },
        );
        assert_eq!(foreseen.is_some(), expected == item, "{item} foreseen by the client");
        hold(&mut p, 0, item, 1);
        click(&mut p, 0, floor);
        assert_eq!(name(&p, [0, Y, 0]), expected, "{item} placed");
    }
}

/// Wheat, the harvest, plants nothing, in what the client foresees as on the server: only its seeds
/// do. Before, it was taken for the item of the crop, whose name it bears.
#[test]
fn wheat_is_not_planted() {
    use crate::placement_prediction::{BlockClick, PlacementPredictor, PlacingPlayer};
    let mut p = world("wheat");
    let predictor = PlacementPredictor::new(&p.s.data);
    let player = PlacingPlayer { yaw: 0.0, pitch: 90.0, sneaking: false, hit_inside: false, game_master: false };
    for (x, item, planted) in [(2, "minecraft:wheat", false), (3, "minecraft:wheat_seeds", true)] {
        let field = [x, Y - 1, 0];
        set(&mut p, field, "minecraft:farmland");
        let at = [f64::from(x) + 0.5, f64::from(Y), 0.5];
        let foreseen = predictor.predict(
            &p.s.data,
            &crate::placement_prediction_tests::ServerWorldSeenByClient(&p.s),
            &player,
            &BlockClick { item, clicked: field, face: Dir::Up as u8, at },
        );
        assert_eq!(foreseen.is_some(), planted, "{item} foreseen by the client");
        hold(&mut p, 0, item, 3);
        click(&mut p, 0, field);
        let expected = if planted { ("minecraft:wheat", 2) } else { ("minecraft:air", 3) };
        assert_eq!((name(&p, [x, Y, 0]).as_str(), left(&p)), expected, "{item}");
    }
}

/// Farmland and a dirt path under a solid block are placed as dirt straight away.
#[test]
fn farmland_and_path_under_a_block_are_placed_as_dirt() {
    let mut p = world("farmland");
    for (z, item) in [(0, "minecraft:farmland"), (1, "minecraft:dirt_path")] {
        set(&mut p, [2, Y + 1, z], "minecraft:stone");
        for (x, expected) in [(2, "minecraft:dirt"), (3, item)] {
            hold(&mut p, 0, item, 1);
            click(&mut p, 0, [x, Y - 1, z]);
            assert_eq!(name(&p, [x, Y, z]), expected, "{item} at x = {x}");
        }
    }
}

/// A path that becomes dirt as it is placed lifts onto it what stands in its last sixteenth;
/// farmland, or a path that stays one, lifts nothing.
#[test]
fn a_path_placed_as_dirt_lifts_what_stands_in_it() {
    let mut p = world("path-lift");
    let (path, farmland) = ("minecraft:dirt_path", "minecraft:farmland");
    for (z, item, covered, lift) in [(0, path, true, 0.02), (1, path, false, 0.0), (2, farmland, true, 0.0)] {
        if covered {
            set(&mut p, [2, Y + 1, z], "minecraft:stone");
        }
        // An item on the ground never keeps a block from being placed.
        let from = f64::from(Y) + 0.98;
        let stick = "{NoGravity:1b,Item:{id:\"minecraft:stick\"}}";
        run(&mut p, &format!("summon minecraft:item 2.5 {from} {}.5 {stick}", z));
        hold(&mut p, 0, item, 1);
        click(&mut p, 0, [2, Y - 1, z]);
        assert_eq!(left(&p), 0, "{item} not placed");
        let drop = p.s.life.drops.last().expect("item on the ground");
        assert!((drop.pos[1] - from - lift).abs() < 1.0e-6, "{item} at z = {z}: stick at {}", drop.pos[1]);
    }
}

/// A jukebox placed with a disc in its data shows it; a lectern with a book only for an operator in
/// creative mode.
#[test]
fn jukebox_and_lectern_are_placed_with_what_their_item_holds() {
    let mut p = world("contents");
    let holding = |block: &str, contents: &str| {
        format!("minecraft:{block}[minecraft:block_entity_data={{id:\"minecraft:{block}\",{contents}}}]")
    };
    let disc = holding("jukebox", "RecordItem:{id:\"minecraft:music_disc_13\",count:1}");
    let book = holding("lectern", "Book:{id:\"minecraft:writable_book\",count:1},Page:0");
    for (x, item, expected) in [(2, disc.as_str(), true), (3, "minecraft:jukebox", false)] {
        hold(&mut p, 0, item, 1);
        click(&mut p, 0, [x, Y - 1, 0]);
        assert_eq!(name(&p, [x, Y, 0]), "minecraft:jukebox");
        assert_eq!(is_on(&p, [x, Y, 0], PropKey::HasRecord), expected, "{item}");
    }
    p.s.cmd.op = 2;
    for (x, mode, expected) in [(2, 0, false), (3, 1, true)] {
        p.s.game_mode = mode;
        hold(&mut p, 0, &book, 1);
        click(&mut p, 0, [x, Y - 1, 2]);
        assert_eq!(name(&p, [x, Y, 2]), "minecraft:lectern");
        assert_eq!(is_on(&p, [x, Y, 2], PropKey::HasBook), expected, "mode {mode}");
    }
}

/// Clicks that do nothing at the edge of the world tell the limit: a block or a bucketed liquid,
/// twice at the ceiling and once at the floor. A sulfur cube's bucket holds no liquid, a block
/// cooling down is not being placed, a chest that opens did something.
#[test]
fn build_limit_is_told_for_what_would_be_placed() {
    let mut p = world("limits");
    let ceiling = [2, p.s.top_y() - 1, 0];
    p.s.pos = [0.5, f64::from(ceiling[1]), 0.5];
    set(&mut p, ceiling, "minecraft:stone");
    let cooling = "minecraft:dirt[minecraft:use_cooldown={seconds:60}]";
    hold(&mut p, 0, cooling, 1);
    let dirt = p.s.slots[36].clone().expect("dirt");
    p.s.apply_use_cooldown(&dirt);
    for (item, told) in [
        ("minecraft:stone", 2),
        ("minecraft:water_bucket", 2),
        ("minecraft:cod_bucket", 2),
        ("minecraft:powder_snow_bucket", 2),
        ("minecraft:flint_and_steel", 2),
        ("minecraft:fire_charge", 2),
        ("minecraft:sulfur_cube_bucket", 0),
        ("minecraft:bucket", 0),
        ("minecraft:stick", 0),
        ("minecraft:wheat", 0),
        (cooling, 0),
    ] {
        hold(&mut p, 0, item, 1);
        let evs = click(&mut p, 0, ceiling);
        assert_eq!(bars(&evs), vec!["build.tooHigh"; told], "{item} at the ceiling");
    }
    set(&mut p, ceiling, "minecraft:chest");
    hold(&mut p, 0, "minecraft:stone", 1);
    let evs = click(&mut p, 0, ceiling);
    assert!(menu_opened(&mut p) && bars(&evs).is_empty(), "chest at the ceiling: {:?}", bars(&evs));

    let floor = [2, p.s.dim.height.min_y, 0];
    p.s.pos = [0.5, f64::from(floor[1]), 0.5];
    let evs = click_face(&mut p, 0, floor, Dir::Down);
    assert_eq!(bars(&evs), ["build.tooLow"], "under the floor");
}

/// Either half of a tall plant that does not hold (a plant on stone, an upper half on its own) goes
/// at the first change beside it. Before, only the lower one did, when the block under it changed.
#[test]
fn both_halves_of_a_tall_plant_test_their_support() {
    let mut p = world("double-plant");
    for (z, halves) in [(0, &["lower", "upper"][..]), (3, &["upper"])] {
        set(&mut p, [2, Y - 1, z], "minecraft:stone");
        for (y, half) in (Y..).zip(halves) {
            let v = p.s.view();
            let plant = v.default_state(p.s.table().block_id("minecraft:sunflower"));
            let state = v.set_named(plant, "half", half);
            p.s.set_block([2, y, z], state, flag::CLIENTS | flag::KNOWN_SHAPE);
        }
        assert_eq!(name(&p, [2, Y, z]), "minecraft:sunflower");
        set(&mut p, [3, Y, z], "minecraft:stone");
        for y in [Y, Y + 1] {
            assert_eq!(name(&p, [2, y, z]), "minecraft:air", "{halves:?} on stone, y = {y}");
        }
    }
}

/// A grown pitcher crop left without light goes at the first change beside it. Before, it waited for
/// the block under it to change.
#[test]
fn a_grown_pitcher_crop_goes_in_the_dark() {
    let mut p = world("pitcher");
    for (z, wall, stays) in [(-4, "minecraft:stone", false), (4, "minecraft:glowstone", true)] {
        let at = [2, Y, z];
        set(&mut p, [2, Y - 1, z], "minecraft:farmland");
        run(&mut p, &format!("fill 1 {Y} {} 3 {} {} {wall}", z - 1, Y + 2, z + 1));
        for (y, half) in [(Y, "lower"), (Y + 1, "upper")] {
            let v = p.s.view();
            let crop = v.default_state(p.s.table().block_id("minecraft:pitcher_crop"));
            let state = v.set_named(v.set_named(crop, "age", "4"), "half", half);
            p.s.set_block([2, y, z], state, flag::CLIENTS | flag::KNOWN_SHAPE);
        }
        p.s.flush_block_changes(); // light included
        assert_eq!(p.s.raw_brightness(at) >= 8, stays, "light within {wall}");
        assert_eq!(name(&p, at), "minecraft:pitcher_crop");
        set(&mut p, [3, Y, z], "minecraft:andesite");
        assert_eq!(name(&p, at) == "minecraft:pitcher_crop", stays, "within {wall}");
    }
}

// ---------------------------------------------------------------------------------------------
// End crystals, buckets, ghastlings.

/// Anything in the two cells above keeps an End crystal from being placed, an armor stand or an
/// arrow as well as a mob; a crystal placed is heard as an entity placed, in the cell above.
#[test]
fn an_end_crystal_needs_its_room_empty() {
    let mut p = world("crystal");
    for (z, entity) in [(0, "minecraft:armor_stand 2.5 -58.2 0.5"), (2, "minecraft:arrow 2.5 -58.5 2.5 {inGround:1b}")]
    {
        let base = [2, Y, z];
        set(&mut p, base, "minecraft:obsidian");
        run(&mut p, &format!("summon {entity}"));
        hold(&mut p, 0, "minecraft:end_crystal", 2);
        click(&mut p, 0, base);
        assert_eq!((left(&p), p.s.mobs.end.crystals.len()), (2, 0), "placed on {entity}");
    }
    let base = [2, Y, -2];
    set(&mut p, base, "minecraft:obsidian");
    p.s.mobs.rec.vib.log.clear();
    click(&mut p, 0, base);
    assert_eq!((left(&p), p.s.mobs.end.crystals.len()), (1, 1), "nothing in the way");
    let placed = p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:entity_place").map(|e| e.1);
    assert_eq!(placed.collect::<Vec<_>>(), [[2.5, f64::from(Y) + 1.5, -1.5]], "entity placed in the cell above");
}

/// Adventure mode: a bucket works on a block its `can_place_on` accepts, and only there. Before,
/// buckets did nothing at all in this mode.
#[test]
fn buckets_follow_can_place_on_in_adventure() {
    let mut p = world("adventure");
    p.s.game_mode = 2;
    // Looking at the floor two blocks to the south.
    (p.s.yaw, p.s.pitch) = (0.0, 38.0);
    let floor = [0, Y - 1, 2];
    let on = |item: &str, block: &str| {
        format!("minecraft:{item}[minecraft:can_place_on=[{{blocks:\"minecraft:{block}\"}}]]")
    };
    let after_use = |p: &mut Probe, item: &str| {
        hold(p, 0, item, 1);
        assert!(p.s.ray_item_use(0), "{item} not handled");
        p.s.slots[36].clone().map(|s| s.id).unwrap_or_default()
    };
    set(&mut p, floor, "minecraft:stone");
    assert_eq!(after_use(&mut p, "minecraft:water_bucket"), "minecraft:water_bucket", "no block accepted");
    assert_eq!(after_use(&mut p, &on("water_bucket", "dirt")), "minecraft:water_bucket", "another block accepted");
    assert_eq!(after_use(&mut p, &on("water_bucket", "stone")), "minecraft:bucket");
    assert_eq!(name(&p, [0, Y, 2]), "minecraft:water");
    set(&mut p, [0, Y, 2], "minecraft:air");
    set(&mut p, floor, "minecraft:water");
    assert_eq!(after_use(&mut p, &on("bucket", "stone")), "minecraft:bucket");
    assert_eq!(after_use(&mut p, &on("bucket", "water")), "minecraft:water_bucket");
    assert_eq!(name(&p, floor), "minecraft:air");
    set(&mut p, floor, "minecraft:stone");
    assert_eq!(after_use(&mut p, &on("sulfur_cube_bucket", "dirt")), "minecraft:sulfur_cube_bucket");
    assert_eq!(after_use(&mut p, &on("sulfur_cube_bucket", "stone")), "minecraft:bucket");
    for (accepted, cell) in [("dirt", "minecraft:air"), ("stone", "minecraft:water")] {
        hold(&mut p, 0, &on("cod_bucket", accepted), 1);
        assert!(p.s.w8c_use_item(0), "fish bucket not handled");
        assert_eq!(name(&p, [0, Y, 2]), cell, "{accepted} accepted");
    }
    // An egg used on water asks for the block behind the water.
    set(&mut p, [0, Y, 2], "minecraft:air");
    set(&mut p, [0, Y - 2, 2], "minecraft:stone");
    set(&mut p, floor, "minecraft:water");
    assert_eq!(after_use(&mut p, &on("pig_spawn_egg", "water")), "minecraft:pig_spawn_egg");
    assert_eq!(after_use(&mut p, &on("pig_spawn_egg", "stone")), "", "egg not used");
}

/// A sulfur cube comes out of its bucket by the ray of the item; the player hears the bucket from
/// its own client, not from the server.
#[test]
fn a_bucketed_sulfur_cube_comes_out_on_the_block_aimed_at() {
    let mut p = world("cube-bucket");
    (p.s.yaw, p.s.pitch) = (0.0, 38.0);
    hold(&mut p, 0, "minecraft:sulfur_cube_bucket", 1);
    let _ = p.take_events();
    p.s.mobs.interaction_swing = InteractSwing::None;
    assert!(p.s.ray_item_use(0), "not handled");
    assert!(matches!(p.s.mobs.interaction_swing, InteractSwing::Predicted), "arm not swung for the others");
    assert_eq!(p.s.slots[36].as_ref().map(|s| s.id.as_str()), Some("minecraft:bucket"));
    let cube = p.s.mobs.list.iter().find(|m| m.kind == Kind::SulfurCube).expect("no cube");
    assert_eq!(cube.pos().map(|v| v.floor() as i32), [0, Y, 2]);
    assert!(sounds(&p, "minecraft:item.bucket.empty_sulfur_cube").is_empty(), "heard twice");
}

/// The ghastling's birth cry follows it, among the sounds of the blocks.
#[test]
fn a_ghastling_cries_from_where_it_is() {
    let mut p = world("ghastling");
    let at = [2, Y, 0];
    set(&mut p, at, "minecraft:dried_ghast[hydration=3,waterlogged=true]");
    let _ = p.take_events();
    let state = p.s.get(at);
    assert!(p.s.rec_block_tick(state, at), "tick not handled");
    let baby = p.s.mobs.list.iter().find(|m| m.kind == Kind::HappyGhast).expect("no ghastling").id;
    let cries = sounds(&p, "minecraft:entity.ghastling.spawn");
    assert_eq!(cries.iter().map(|s| (s.entity, s.category)).collect::<Vec<_>>(), [(Some(baby), 4)]);
}

// ---------------------------------------------------------------------------------------------
// Spectators.

/// A spectator opens what a block offers whatever they carry, sneaking or not, and changes nothing:
/// no lever, no block placed, no statistic; a lectern opens, an Ender chest and a blocked chest do
/// not.
#[test]
fn a_spectator_only_opens_menus() {
    let mut p = world("spectator");
    let (barrel, lectern, blocked, ender, lever) = ([2, Y, 0], [2, Y, -1], [2, Y, 1], [2, Y, 3], [2, Y, -2]);
    set(&mut p, barrel, "minecraft:barrel[facing=up]");
    set(&mut p, lectern, &format!("minecraft:lectern[has_book=true]{}", written(2, 0)));
    set(&mut p, blocked, "minecraft:chest[facing=east]");
    set(&mut p, [2, Y + 1, 1], "minecraft:stone");
    set(&mut p, ender, "minecraft:ender_chest");
    set(&mut p, lever, "minecraft:lever[face=floor]");
    hold(&mut p, 0, "minecraft:stone", 1);
    p.s.game_mode = 3;
    for sneaking in [false, true] {
        p.s.sneaking = sneaking;
        for (at, opens) in [(barrel, true), (lectern, true), (blocked, false), (ender, false), (lever, false)] {
            click(&mut p, 0, at);
            assert_eq!(menu_opened(&mut p), opens, "{} (sneaking: {sneaking})", name(&p, at));
        }
    }
    assert!(!is_on(&p, lever, PropKey::Powered), "lever pulled");
    assert_eq!(left(&p), 1, "stone placed");
    assert_eq!(p.s.stat_value("minecraft:custom", "minecraft:interact_with_lectern"), 0, "lectern counted");
}

// ---------------------------------------------------------------------------------------------
// Lectern and bookshelf.

/// Lectern block data: a written book of `pages` pages open at `page`.
fn written(pages: i32, page: i32) -> String {
    let text = (1..=pages).map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(",");
    format!(
        "{{Book:{{id:\"minecraft:written_book\",count:1,components:{{\"minecraft:written_book_content\":\
         {{title:\"Novel\",author:\"a\",pages:[{text}]}}}}}},Page:{page}}}"
    )
}

/// Page the lectern's data hold.
fn page_of(p: &Probe, at: P) -> i64 {
    p.s.be_get(at).and_then(|b| b.get("Page")).and_then(Nbt::as_i64).unwrap_or(0)
}

/// Page on the player's screen.
fn page_shown(s: &crate::server::Server) -> Option<i32> {
    s.life.menu.as_ref().map(|m| m.data[0])
}

/// Two readers of one lectern: the second one turns the page from where the first left it, and
/// their screen follows. Before, each turned from the page their own screen had opened at.
#[test]
fn readers_of_a_lectern_share_its_page() {
    let mut p = world("lectern-two");
    let (_packets, _keep) =
        crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [1.5, f64::from(Y), 1.5]);
    let at = [2, Y, 0];
    set(&mut p, at, &format!("minecraft:lectern[has_book=true]{}", written(5, 0)));
    let evs = click(&mut p, 0, at);
    let title = evs.iter().find_map(|e| match e {
        Event::OpenScreen { title, .. } => Some(format!("{title:?}")),
        _ => None,
    });
    assert!(title.as_ref().is_some_and(|t| t.contains("container.lectern")), "title of the screen: {title:?}");
    p.s.as_guest(0, |s| s.on_use_item_on(0, at, Dir::Up as i32, [0.5, 1.0, 0.5], false, 1));
    p.s.lectern_button(2);
    p.s.lectern_button(2);
    assert_eq!((page_of(&p, at), page_shown(&p.s)), (2, Some(2)));
    p.s.as_guest(0, |s| s.lectern_button(2));
    assert_eq!(page_of(&p, at), 3, "turned from the page the first reader left");
    let _ = p.take_events();
    p.s.broadcast_menus();
    assert_eq!(page_shown(&p.s), Some(3), "page on the first reader's screen");
    assert_eq!(pages_sent(&p.take_events()), [3], "page the first reader's client is told at the next tick");
}

/// Pages of the open lectern sent to the player's client.
fn pages_sent(evs: &[Event]) -> Vec<i32> {
    evs.iter()
        .filter_map(|e| match e {
            Event::ContainerData { prop: 0, value, .. } => Some(i32::from(*value)),
            _ => None,
        })
        .collect()
}

/// Lectern on which `book` was placed by hand, its screen open.
fn lectern_with(p: &mut Probe, at: P, book: &str) {
    set(p, at, "minecraft:lectern");
    hold(p, 0, book, 1);
    click(p, 0, at);
    assert!(is_on(p, at, PropKey::HasBook) && left(p) == 0, "{book} not placed");
    click(p, 0, at);
}

/// What asking for a page does: page kept, pulse, page turning events (1043).
fn ask_page(p: &mut Probe, at: P, button: i32) -> (i64, bool, usize) {
    let _ = p.take_events();
    p.s.lectern_button(button);
    let turned = p.take_events().iter().filter(|e| matches!(e, Event::LevelEvent { kind: 1043, .. })).count();
    (page_of(p, at), is_on(p, at, PropKey::Powered), turned)
}

/// A book without pages placed by hand lies open at page 0; the first page asked for, either way,
/// moves it to -1 with one pulse and one sound, the next ones do nothing. The page is only brought
/// back among the pages when the block is read: after a reload it is -1 from the start.
#[test]
fn a_book_without_pages_turns_once() {
    let mut p = world("lectern-no-page");
    let signed = "minecraft:written_book[written_book_content={title:\"Novel\",author:\"a\",pages:[]}]";
    for (x, book) in [(2, signed), (3, "minecraft:writable_book")] {
        for (z, button) in [(0, 2), (2, 1)] {
            let at = [x, Y, z];
            lectern_with(&mut p, at, book);
            assert_eq!((page_of(&p, at), page_shown(&p.s)), (0, Some(0)), "{book}: page it opens at");
            assert_eq!(ask_page(&mut p, at, button), (-1, true, 1), "{book}: first press of {button}");
            assert_eq!(page_shown(&p.s), Some(-1), "{book}: page on the screen");
            p.tick();
            p.tick();
            assert_eq!(ask_page(&mut p, at, button), (-1, false, 0), "{book}: second press of {button}");
            assert!(menu_opened(&mut p));
        }
        let at = [x, Y, 4];
        lectern_with(&mut p, at, book);
        assert!(menu_opened(&mut p));
        p.s.register_chunk_tickers((0, 0));
        click(&mut p, 0, at);
        assert_eq!(page_shown(&p.s), Some(-1), "{book}: page after a reload");
        assert_eq!(ask_page(&mut p, at, 2), (-1, false, 0), "{book}: first press after a reload");
        assert!(menu_opened(&mut p));
    }
}

/// A book and quill never written in holds nothing on its stack, its item has an empty content: on
/// a lectern it stays open, counts as a book for the comparator and is taken back.
#[test]
fn a_blank_book_is_read_on_a_lectern() {
    let mut p = world("lectern-blank");
    let at = [2, Y, 0];
    lectern_with(&mut p, at, "minecraft:writable_book");
    p.s.life_player_tick();
    assert_eq!(page_shown(&p.s), Some(0), "screen closed at the next tick");
    assert_eq!(p.s.analog_output(p.s.get(at), at, Dir::North), 15, "comparator");
    p.s.lectern_button(3);
    assert!(!is_on(&p, at, PropKey::HasBook), "book left on the lectern");
    assert!(p.s.slots.iter().flatten().any(|s| s.id == "minecraft:writable_book"), "book not given back");
}

/// A page past the end, given by a command, is brought back to the last one.
#[test]
fn a_lectern_page_stays_among_the_pages() {
    let mut p = world("lectern-clamp");
    let at = [2, Y, 0];
    set(&mut p, at, &format!("minecraft:lectern[has_book=true]{}", written(4, 40)));
    assert_eq!(page_of(&p, at), 3);
    click(&mut p, 0, at);
    assert_eq!(page_shown(&p.s), Some(3));
    p.s.lectern_button(1);
    assert_eq!(page_of(&p, at), 2, "previous page");
}

/// A lectern broken during the pulse of a page tells the block under it, whose neighbours lose
/// their power; a page turned while the lectern is already powered reaches the comparators at once.
#[test]
fn a_lectern_tells_its_neighbours() {
    let mut p = world("lectern-power");
    let (at, lamp) = ([2, Y + 1, 0], [3, Y, 0]);
    set(&mut p, [2, Y, 0], "minecraft:stone");
    set(&mut p, lamp, "minecraft:redstone_lamp");
    set(&mut p, at, &format!("minecraft:lectern[has_book=true]{}", written(4, 0)));
    click(&mut p, 0, at);
    p.s.lectern_button(2);
    assert!(is_on(&p, lamp, PropKey::Lit), "lamp beside the block under the lectern");
    set(&mut p, at, "minecraft:air");
    for _ in 0..6 {
        p.tick();
    }
    assert!(!is_on(&p, lamp, PropKey::Lit), "lamp left on by a lectern that is gone");

    // With the redstone experiments, the dust under that block works from the side the lectern faced,
    // then the opposite one, whatever the random of the world.
    p.s.redstone_experiments = true;
    let dust = [2, Y, 6];
    set(&mut p, dust, "minecraft:redstone_wire[north=side,south=side,east=side,west=side]");
    set(&mut p, [2, Y + 1, 6], "minecraft:stone");
    let beside = |d: Dir| [2 + d.step()[0], Y, 6 + d.step()[2]];
    let sides = [(Dir::North, "north"), (Dir::East, "east"), (Dir::South, "south"), (Dir::West, "west")];
    for (faces, faced) in sides {
        set(&mut p, [2, Y + 2, 6], &format!("minecraft:lectern[facing={faced},has_book=true,powered=true]"));
        for (d, side) in sides {
            set(&mut p, beside(d), &format!("minecraft:piston[facing={side}]"));
        }
        (0..6).for_each(|_| p.tick());
        p.s.bs.events.clear();
        set(&mut p, [2, Y + 2, 6], "minecraft:air");
        let first: Vec<_> = p.s.bs.events.iter().map(|e| e.pos).take(2).collect();
        assert_eq!(first, [beside(faces), beside(faces.opposite())], "lectern facing {faced}");
        (0..6).for_each(|_| p.tick());
        sides.iter().for_each(|&(d, _)| set(&mut p, beside(d), "minecraft:air"));
    }
    p.s.redstone_experiments = false;

    // Already powered (state set by a command): the page alone changes.
    let (read, comparator) = ([2, Y, 3], [3, Y, 3]);
    set(&mut p, read, &format!("minecraft:lectern[has_book=true,powered=true]{}", written(4, 0)));
    set(&mut p, comparator, "minecraft:comparator[facing=west]");
    for _ in 0..6 {
        p.tick();
    }
    let id = p.s.table().block_id("minecraft:comparator");
    assert!(!p.s.has_scheduled_tick(comparator, id), "comparator at rest");
    click(&mut p, 0, read);
    p.s.lectern_button(2);
    assert!(p.s.has_scheduled_tick(comparator, id), "comparator not told of the page");
}

/// A bookshelf slot shown full but holding nothing (contents changed by a command): the click takes
/// nothing out and leaves the state alone.
#[test]
fn an_empty_bookshelf_slot_shown_full_stays_so() {
    let mut p = world("bookshelf");
    let at = [2, Y, 0];
    let full = (0..6).map(|i| format!("slot_{i}_occupied=true")).collect::<Vec<_>>().join(",");
    set(&mut p, at, &format!("minecraft:chiseled_bookshelf[facing=west,{full}]"));
    let before = state_string(&p.s, p.s.get(at));
    click_face(&mut p, 0, at, Dir::West);
    assert_eq!(state_string(&p.s, p.s.get(at)), before);
}
