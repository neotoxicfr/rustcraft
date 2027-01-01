//! Every block and every item the installed game knows, those it has just gained included: placed by
//! a command and by hand on a flat world that goes on ticking.

use crate::blocks::probe::Probe;
use crate::player::Stack;
use crate::tests_g3f13::{finish, open};

const CELL: [i32; 3] = [3, -60, 0];
const GROUND: [i32; 3] = [3, -61, 0];

/// Items of blocks which want another support, a wall, water or an operator, or place a block of
/// another name; the hanging signs too. The mushrooms are not among them: the light of the day keeps
/// them from spreading, no longer from standing.
const NOT_ON_GRASS: &[&str] = &[
    "minecraft:seagrass", "minecraft:spore_blossom",
    "minecraft:shelf_mushroom", "minecraft:weeping_vines", "minecraft:sugar_cane", "minecraft:kelp",
    "minecraft:pale_hanging_moss", "minecraft:hanging_roots", "minecraft:small_dripleaf", "minecraft:bamboo",
    "minecraft:chorus_plant", "minecraft:chorus_flower", "minecraft:ladder", "minecraft:cactus",
    "minecraft:vine", "minecraft:lily_pad", "minecraft:command_block", "minecraft:repeating_command_block",
    "minecraft:chain_command_block", "minecraft:tripwire_hook", "minecraft:structure_block",
    "minecraft:jigsaw", "minecraft:test_block", "minecraft:test_instance_block", "minecraft:wheat",
    "minecraft:nether_wart", "minecraft:frogspawn",
];

fn cmd(p: &mut Probe, c: &str) -> bool {
    let src = p.s.server_source();
    p.s.perform(src, c).0
}

fn ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
    let _ = p.take_events();
}

fn clear(p: &mut Probe) {
    cmd(p, "fill 1 -60 -3 6 -56 3 minecraft:air strict");
    cmd(p, "fill 1 -61 -3 6 -61 3 minecraft:grass_block strict");
    // Away first: a mob holds its place while it dies.
    cmd(p, "tp @e[type=!minecraft:player] 40 -60 0");
    cmd(p, "kill @e[type=!minecraft:player]");
}

/// A block without rules of its own is a plain block: it is there once placed, and ticks.
#[test]
fn every_block_is_placed_and_ticks() {
    let (mut p, dir) = open("every-block");
    p.s.game_mode = 1;
    let data = p.s.data.clone();
    let mut missing = Vec::new();
    for b in &data.blocks {
        clear(&mut p);
        cmd(&mut p, &format!("setblock {} {} {} {} strict", CELL[0], CELL[1], CELL[2], b.name));
        if p.s.get(CELL) != b.default_state {
            missing.push(b.name.as_str());
        }
        ticks(&mut p, 2);
    }
    assert_eq!(missing, [""; 0], "blocks not placed");
    finish(p, dir);
}

/// An item without rules of its own is used on the ground without harm; that of a block which stands
/// there by itself places it.
#[test]
fn every_item_is_used_on_the_ground() {
    let (mut p, dir) = open("every-item");
    p.s.game_mode = 1;
    let data = p.s.data.clone();
    let slot = 36 + p.s.held as usize;
    let mut left = Vec::new();
    let items = &data.registry("minecraft:item").expect("items").entries;
    for (i, id) in items.iter().enumerate() {
        clear(&mut p);
        p.s.slots[slot] = Some(Stack { id: id.as_str().into(), count: 1, components: None });
        p.s.on_use_item_on(0, GROUND, 1, [0.5, 1.0, 0.5], false, i as i32 + 1);
        if data.blocks.iter().any(|b| b.name == *id) && p.s.data.block_of(p.s.get(CELL)).is_none_or(|b| b.name != *id) {
            left.push(id.as_str());
        }
        ticks(&mut p, 1);
    }
    left.retain(|id| !id.ends_with("_hanging_sign"));
    assert_eq!(left, NOT_ON_GRASS);
    finish(p, dir);
}
