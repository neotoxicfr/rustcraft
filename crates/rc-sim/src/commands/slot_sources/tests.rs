//! Slot sources of the commands: what each kind chooses, in which order, and what is written in the
//! slots or inside the stacks they hold. The values follow the rules of the game's version 26.4.1,
//! written by hand. Fresh flat world: the data cache and the client jar are required (absent:
//! FAILURE).

use rc_proto::nbt::Nbt;

use crate::blocks::probe::Probe;
use crate::other_dimension_send_tests::new_world;
use crate::player::Stack;

/// The command run by an operator: success, result, and what it sent.
fn operator(p: &mut Probe, text: &str) -> (bool, i32, String) {
    let _ = p.take_events();
    let mut src = p.s.player_source();
    src.level = 4;
    let (ok, n) = p.s.perform(src, text);
    let sent: Vec<String> = p.take_events().iter().map(|e| format!("{e:?}")).collect();
    (ok, n, sent.join("\n"))
}

/// Result of a command that must succeed.
#[track_caller]
fn result(p: &mut Probe, text: &str) -> i32 {
    let (ok, n, sent) = operator(p, text);
    assert!(ok, "{text}: {sent}");
    n
}

/// A command that must fail with message `key`, followed by `then`.
#[track_caller]
fn refused(p: &mut Probe, text: &str, key: &str) {
    let (ok, _, sent) = operator(p, text);
    assert!(!ok && sent.contains(&format!("{key}\"")), "{text}: {ok} {sent}");
}

fn stack(id: &str, count: i32) -> Stack {
    Stack { id: format!("minecraft:{id}"), count, components: None }
}

/// The hotbar, as `id count`.
fn hotbar(p: &Probe) -> [String; 9] {
    std::array::from_fn(|i| shown(p.s.slots[36 + i].as_ref()))
}

fn shown(s: Option<&Stack>) -> String {
    s.map_or_else(|| "-".to_owned(), |s| format!("{} {}", s.id.trim_start_matches("minecraft:"), s.count))
}

fn fill_hotbar(p: &mut Probe, stacks: &[(&str, i32)]) {
    p.s.slots.fill(None);
    for (i, &(id, n)) in stacks.iter().enumerate() {
        p.s.slots[36 + i] = (n > 0).then(|| stack(id, n));
    }
}

/// What hotbar slot `i` holds in `component`, as `id count`, by place.
fn inside(p: &Probe, i: usize, component: &str) -> Vec<String> {
    let holder = p.s.slots[36 + i].as_ref().expect("no stack");
    crate::loot::held_stacks(holder, component).iter().map(|s| shown(s.as_ref())).collect()
}

const HOTBAR: &str = "{type:slot_range,slots:\"hotbar.*\"}";

fn contents(of: &str, component: &str) -> String {
    format!("{{type:contents,component:{component},slot_source:{of}}}")
}

fn only(of: &str, items: &str) -> String {
    format!("{{type:filtered,item_filter:{{items:{items}}},slot_source:{of}}}")
}

fn first(of: &str, n: i32) -> String {
    format!("{{type:limit_slots,limit:{n},slot_source:{of}}}")
}

/// Filters and limits choose in the order they are written, the innermost first, and the stacks go
/// one by one to the slots chosen. Before: a source named no slot and every one was refused.
#[test]
fn filters_and_limits_choose_the_slots_written() {
    let (mut p, _dir) = new_world("slot-source-filters");
    let start = [("dirt", 1), ("stone", 2), ("dirt", 3), ("stone", 4), ("stone", 5)];

    fill_hotbar(&mut p, &start);
    let stones = only(HOTBAR, "stone");
    assert_eq!(result(&mut p, &format!("item fill entity @s {stones} with apple 7")), 3);
    assert_eq!(hotbar(&p), ["dirt 1", "apple 7", "dirt 3", "apple 7", "apple 7", "-", "-", "-", "-"]);

    // The first two stones, then the stones of the first two slots.
    fill_hotbar(&mut p, &start);
    let two_stones = first(&stones, 2);
    assert_eq!(result(&mut p, &format!("item fill entity @s {two_stones} with apple")), 2);
    assert_eq!(hotbar(&p), ["dirt 1", "apple 1", "dirt 3", "apple 1", "stone 5", "-", "-", "-", "-"]);
    fill_hotbar(&mut p, &start);
    let of_two = only(&first(HOTBAR, 2), "stone");
    assert_eq!(result(&mut p, &format!("item fill entity @s {of_two} with apple")), 1);
    assert_eq!(hotbar(&p), ["dirt 1", "apple 1", "dirt 3", "stone 4", "stone 5", "-", "-", "-", "-"]);

    // `replace` gives each stack once; `override` empties the slots left.
    fill_hotbar(&mut p, &start);
    assert_eq!(result(&mut p, &format!("item replace entity @s {stones} with apple")), 1);
    assert_eq!(hotbar(&p), ["dirt 1", "apple 1", "dirt 3", "stone 4", "stone 5", "-", "-", "-", "-"]);
    fill_hotbar(&mut p, &start);
    assert_eq!(result(&mut p, &format!("item override entity @s {stones} with apple")), 3);
    assert_eq!(hotbar(&p), ["dirt 1", "apple 1", "dirt 3", "-", "-", "-", "-", "-", "-"]);

    // Several sources share the stacks given, one after the other.
    fill_hotbar(&mut p, &start);
    let group = "[{type:slot_range,slots:\"hotbar.8\"},{type:slot_range,slots:\"hotbar.6\"}]";
    let dirts = only(HOTBAR, "dirt");
    assert_eq!(result(&mut p, &format!("item replace entity @s {group} from entity @s {dirts}")), 2);
    assert_eq!(hotbar(&p), ["dirt 1", "stone 2", "dirt 3", "stone 4", "stone 5", "-", "dirt 3", "-", "dirt 1"]);

    // The modifier only passes over the slots chosen.
    let one_more = "{type:set_count,count:1,add:true}";
    assert_eq!(result(&mut p, &format!("item modify entity @s {two_stones} {one_more}")), 2);
    assert_eq!(hotbar(&p), ["dirt 1", "stone 3", "dirt 3", "stone 5", "stone 5", "-", "dirt 3", "-", "dirt 1"]);
}

/// A source without any slot is told by its id, or without a name when it is written in place;
/// `override` takes an empty source and empties its slots.
#[test]
fn a_source_without_a_slot_is_refused() {
    let (mut p, dir) = new_world("slot-source-none");
    let file = dir.join("datapacks/x/data/x/slot_source/swords.json");
    std::fs::create_dir_all(file.parent().expect("folder")).expect("pack folder");
    let swords = r#"{"type":"filtered","item_filter":{"items":"iron_sword"},"slot_source":{"type":"slot_range","slots":"hotbar.*"}}"#;
    std::fs::write(&file, swords).expect("pack file");
    let meta = r#"{"pack":{"description":"x","min_format":129,"max_format":129}}"#;
    std::fs::write(dir.join("datapacks/x/pack.mcmeta"), meta).expect("pack file");
    let server = p.s.server_source();
    assert!(p.s.perform(server, "reload").0, "reload refused");

    fill_hotbar(&mut p, &[("dirt", 1)]);
    let written = only(HOTBAR, "iron_sword");
    refused(&mut p, "item replace entity @s x:swords with apple", "commands.item.target.no_such_slot");
    refused(&mut p, &format!("item replace entity @s {written} with apple"), "commands.item.target.no_such_slot.unnamed");
    refused(&mut p, "item replace entity @s hotbar.3 from entity @s x:swords", "commands.item.source.no_such_slot");
    refused(
        &mut p,
        &format!("item fill entity @s hotbar.3 from entity @s {written}"),
        "commands.item.source.no_such_slot.unnamed",
    );
    assert_eq!(hotbar(&p)[0], "dirt 1");
    assert_eq!(result(&mut p, "item override entity @s hotbar.0 from entity @s x:swords"), 1);
    assert_eq!(hotbar(&p)[0], "-");

    p.s.slots[38] = Some(stack("iron_sword", 1));
    assert_eq!(result(&mut p, "item replace entity @s x:swords with apple"), 1);
    assert_eq!(hotbar(&p)[2], "apple 1", "the source of the pack");
}

/// A source badly written, or that reads what a command does not give, is refused: taken for a source
/// without slots, `item override` emptied its target.
#[test]
fn a_source_badly_written_moves_nothing() {
    let (mut p, _dir) = new_world("slot-source-wrong");
    let unread = "argument.resource_or_id.failed_to_parse";
    for (wrong, key) in [
        ("{type:slot_rnge,slots:\"hotbar.*\"}".to_owned(), unread),
        ("{type:slot_range,slots:\"hotbr.*\"}".to_owned(), unread),
        ("{type:slot_range}".to_owned(), unread),
        (format!("{{type:filtered,slot_source:{HOTBAR}}}"), unread),
        ("{type:filtered,item_filter:{}}".to_owned(), unread),
        (first(HOTBAR, 0), unread),
        (contents(HOTBAR, "damage"), unread),
        (format!("[{HOTBAR},{{}}]"), unread),
        ("[\"x:none\"]".to_owned(), unread),
        (
            "{type:slot_range,source:attacker,slots:\"hotbar.*\"}".to_owned(),
            "argument.resource.validation_failed",
        ),
    ] {
        fill_hotbar(&mut p, &[("dirt", 1), ("stone", 2)]);
        refused(&mut p, &format!("item override entity @s hotbar.* from entity @s {wrong}"), key);
        refused(&mut p, &format!("item override entity @s {wrong} with apple"), key);
        assert_eq!(hotbar(&p)[..3], ["dirt 1", "stone 2", "-"], "{wrong}");
    }
    assert_eq!(result(&mut p, "item override entity @s hotbar.0 from entity @s {type:empty}"), 1);
    assert_eq!(hotbar(&p)[..2], ["-", "stone 2"], "the empty source is one");
}

/// The stacks a stack holds are read, changed, replaced and added in place: a shulker box keeps its
/// positions and takes stacks up to 256 slots, a bundle what its weight allows.
#[test]
fn the_contents_of_a_stack_are_slots() {
    let (mut p, _dir) = new_world("slot-source-contents");
    let shulker = "minecraft:shulker_box[container=[{slot:0,item:{id:dirt,count:5}},{slot:2,item:{id:stone,count:6}}]]";
    result(&mut p, &format!("item replace entity @s hotbar.0 with {shulker}"));
    let held = contents("{type:slot_range,slots:\"hotbar.0\"}", "container");
    assert_eq!(result(&mut p, &format!("execute if items entity @s {held} *")), 11, "items in the box");
    assert_eq!(result(&mut p, &format!("execute if slots entity @s {held}")), 3, "its empty slot counts");

    assert_eq!(result(&mut p, &format!("item modify entity @s {} {{type:set_count,count:9}}", only(&held, "stone"))), 1);
    assert_eq!(inside(&p, 0, "minecraft:container"), ["dirt 5", "-", "stone 9"]);

    // The stacks go to the slots there are, then to new ones.
    fill_from(&mut p, &[("apple", 1), ("apple", 2), ("apple", 3), ("apple", 4)]);
    let from = "{type:slot_range,slots:\"inventory.*\"}";
    let apples = only(from, "apple");
    assert_eq!(result(&mut p, &format!("item replace entity @s {held} from entity @s {apples}")), 4);
    assert_eq!(inside(&p, 0, "minecraft:container"), ["apple 1", "apple 2", "apple 3", "apple 4"]);
    assert_eq!(result(&mut p, &format!("item fill entity @s {held} with dirt")), 256);
    assert_eq!(inside(&p, 0, "minecraft:container").len(), 256);

    // 40 of 64 are taken: 20 more fit, then not 20 more. The same item makes one stack.
    result(&mut p, "item replace entity @s hotbar.1 with bundle[bundle_contents=[{id:dirt,count:40}]]");
    let bag = contents("{type:slot_range,slots:\"hotbar.1\"}", "bundle_contents");
    fill_from(&mut p, &[("stone", 40), ("stone", 24)]);
    let stones = only(from, "stone");
    assert_eq!(result(&mut p, &format!("item replace entity @s {bag} from entity @s {stones}")), 2);
    assert_eq!(inside(&p, 1, "minecraft:bundle_contents"), ["stone 64"], "40 instead of the dirt, then 24");
    result(&mut p, "item replace entity @s hotbar.1 with bundle[bundle_contents=[{id:dirt,count:40}]]");
    fill_from(&mut p, &[("apple", 50), ("stone", 20)]);
    let any = only(from, "[apple,stone]");
    assert_eq!(result(&mut p, &format!("item replace entity @s {bag} from entity @s {any}")), 1);
    assert_eq!(inside(&p, 1, "minecraft:bundle_contents"), ["apple 50"], "the stone does not fit");
    // A shulker box never goes in: the slot keeps its stack.
    refused(&mut p, &format!("item replace entity @s {bag} with shulker_box"), "commands.item.target.failed.known_item");
    assert_eq!(inside(&p, 1, "minecraft:bundle_contents"), ["apple 50"]);

    // A box in a chest, through the block, and the bundle inside it.
    result(&mut p, "setblock 2 -60 2 chest");
    let nested = "shulker_box[container=[{slot:0,item:{id:bundle,components:{bundle_contents:[{id:dirt,count:3}]}}}]]";
    result(&mut p, &format!("item replace block 2 -60 2 container.4 with {nested}"));
    let deep = contents(&contents("{type:slot_range,slots:\"container.*\"}", "container"), "bundle_contents");
    assert_eq!(result(&mut p, &format!("item modify block 2 -60 2 {deep} {{type:set_count,count:8}}")), 1);
    assert_eq!(result(&mut p, &format!("execute if items block 2 -60 2 {deep} dirt")), 8);
}

/// Stacks in the first slots of the player's bag, the rest of it empty.
fn fill_from(p: &mut Probe, stacks: &[(&str, i32)]) {
    p.s.slots[9..36].fill(None);
    for (i, &(id, n)) in stacks.iter().enumerate() {
        p.s.slots[9 + i] = Some(stack(id, n));
    }
}

/// `this` is the entity that runs the command, not the one it names.
#[test]
fn a_source_reads_the_entity_that_runs_the_command() {
    let (mut p, _dir) = new_world("slot-source-this");
    result(&mut p, "summon minecraft:armor_stand 2 -60 2");
    fill_hotbar(&mut p, &[("apple", 3)]);
    let stand = "@e[type=minecraft:armor_stand,limit=1]";
    let mine = "{type:slot_range,source:this,slots:\"hotbar.0\"}";
    assert_eq!(result(&mut p, &format!("item replace entity {stand} weapon.mainhand from entity {stand} {mine}")), 1);
    assert_eq!(result(&mut p, &format!("execute if items entity {stand} weapon.mainhand apple")), 3);
    assert_eq!(result(&mut p, &format!("item modify entity {stand} {mine} {{type:set_count,count:7}}")), 1);
    assert_eq!(hotbar(&p)[0], "apple 7");
    // The stand has no hotbar (a failure under `execute as` is not told).
    let (ok, ..) = operator(&mut p, &format!("execute as {stand} run item modify entity @s {mine} {{type:set_count,count:1}}"));
    assert!(!ok);
    assert_eq!(hotbar(&p)[0], "apple 7");
}

/// An empty slot goes through `/item modify` too. Before: it was passed over, and a command that
/// found nothing else failed.
#[test]
fn an_empty_slot_is_modified_too() {
    let (mut p, _dir) = new_world("slot-modify-empty");
    p.s.slots.fill(None);
    let modifier = "{type:set_count,count:5}";
    assert_eq!(result(&mut p, &format!("item modify entity @s hotbar.0 {modifier}")), 1);
    assert_eq!(result(&mut p, &format!("item modify entity @s {HOTBAR} {modifier}")), 9);
    assert!(p.s.slots.iter().all(Option::is_none), "still empty");
}

/// Counting the slots of a sealed chest leaves its loot sealed; filtering them opens it.
#[test]
fn a_count_does_not_open_a_sealed_chest() {
    let (mut p, _dir) = new_world("slot-source-sealed");
    result(&mut p, "setblock 2 -60 2 chest{LootTable:\"minecraft:chests/simple_dungeon\",LootTableSeed:1L}");
    let sealed = |p: &Probe| p.s.be_get([2, -60, 2]).and_then(|be| be.get("LootTable")).and_then(Nbt::as_str).is_some();
    let all = "{type:slot_range,slots:\"container.*\"}";
    assert_eq!(result(&mut p, &format!("execute if slots block 2 -60 2 {}", first(all, 5))), 5);
    assert!(sealed(&p), "opened by a count");
    let _ = operator(&mut p, &format!("execute if slots block 2 -60 2 {}", only(all, "dirt")));
    assert!(!sealed(&p), "not opened by a read");
}

/// `this` in another world than the command: its slots are read, and written, where it is.
#[test]
fn this_is_read_in_its_own_world() {
    let (mut p, _dir) = new_world("slot-source-worlds");
    fill_hotbar(&mut p, &[("apple", 3)]);
    let mine = "{type:slot_range,source:this,slots:\"hotbar.0\"}";
    let there = "execute in minecraft:the_nether run";
    assert_eq!(result(&mut p, &format!("{there} execute if items entity @s {mine} apple")), 3);
    assert_eq!(result(&mut p, &format!("{there} item modify entity @s {mine} {{type:set_count,count:7}}")), 1);
    assert_eq!(hotbar(&p)[0], "apple 7");
    // A stand of the overworld, the command in the Nether.
    result(&mut p, "summon minecraft:armor_stand 2 -60 2");
    result(&mut p, "item replace entity @e[type=minecraft:armor_stand,limit=1] weapon.mainhand with stone 5");
    let held = "{type:slot_range,source:this,slots:\"weapon.mainhand\"}";
    let stand = "execute as @e[type=minecraft:armor_stand,limit=1] in minecraft:the_nether";
    assert_eq!(result(&mut p, &format!("{stand} if items entity @s {held} stone")), 5);
}
