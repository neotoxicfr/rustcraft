//! Clicks on a block foreseen by the client: whether the block takes the click, whether the arm
//! swings at once, the state the client gives it, and the shapes of the blocks around. Each row is
//! played by the server too, whose block must end in the very state the client foresaw. Fresh flat
//! world; the 26.3 data cache and the client jar are required (absent: FAILURE).

use crate::blocks::Dir;
use crate::blocks::probe::{Probe, state_string};
use crate::click_prediction::{BlockAnswer, BlockUse, BlockUseEffect, BlockUsePrediction, HeldFacts};
use crate::mobs::brains::InteractSwing;
use crate::other_dimension_send_tests::new_world;
use crate::placement_prediction::PlacementPredictor;
use crate::placement_prediction_tests::ServerWorldSeenByClient;
use crate::player::Stack;
use crate::server::Server;

type P = [i32; 3];
use BlockAnswer::{Item, Quiet, Swing};

/// First layer of air of the flat world.
const Y: i32 = -60;
const AT: P = [3, Y, 3];

fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(&format!("m03-{tag}"));
    p.s.held = 0;
    p.s.life.vit.food = 10;
    p
}

fn set(p: &mut Probe, at: P, block: &str) {
    p.run(&format!("setblock {} {} {} {block}", at[0], at[1], at[2]));
}

fn slot_of(hand: usize) -> usize {
    if hand == 0 { 36 } else { crate::player::OFF_HAND_SLOT }
}

fn hold(p: &mut Probe, hand: usize, item: &str) {
    let stack = Stack { id: format!("minecraft:{item}"), count: 3, components: None };
    p.s.slots[slot_of(hand)] = (!item.is_empty()).then_some(stack);
}

/// A stack of the server, read like the client reads its own.
struct ServerHeld<'a>(&'a Server, Option<Stack>);

impl HeldFacts for ServerHeld<'_> {
    fn in_tag(&self, name: &str) -> bool {
        self.1.as_ref().is_some_and(|s| self.0.life.items.has_tag(name, &s.id))
    }
    fn has(&self, name: &str) -> bool {
        self.1.as_ref().is_some_and(|s| self.0.stack_has(s, name))
    }
    fn campfire_input(&self) -> bool {
        self.1.as_ref().is_some_and(|s| {
            self.0.life.recipes.cooking(&self.0.life.items, crate::recipes::CookKind::Campfire, s).is_some()
        })
    }
    fn water(&self) -> bool {
        self.1.as_ref().is_some_and(|s| format!("{:?}", s.components).contains("minecraft:water"))
    }
    fn banner_layers(&self) -> bool {
        self.1.as_ref().is_some_and(|s| crate::items::component(s, "minecraft:banner_patterns").is_some())
    }
}

/// What the client foresees of a click by `hand` on `face` of the block at `AT`, at `at` in it.
fn foresee(p: &Probe, hand: usize, face: Dir, at: [f32; 3]) -> BlockUsePrediction {
    let stack = |hand: usize| p.s.slots[slot_of(hand)].clone();
    let id = |s: &Option<Stack>| s.as_ref().map_or(String::new(), |s| s.id.clone());
    let held = ServerHeld(&p.s, stack(hand));
    let sign = p.s.be_get(AT).cloned();
    PlacementPredictor::new(&p.s.data).block_use(
        &p.s.data,
        &ServerWorldSeenByClient(&p.s),
        &BlockUse {
            pos: AT,
            face: face as u8,
            at,
            hand,
            item: &id(&held.1),
            held: &held,
            off_item: &id(&stack(1)),
            sneaking: false,
            may_build: p.s.game_mode != 2,
            can_eat: p.s.life.vit.food < 20,
            yaw: p.s.yaw,
            player: [p.s.pos[0], p.s.pos[2]],
            sign: sign.as_ref(),
        },
    )
}

/// State the client gives the clicked block, `None` if it leaves it alone.
fn new_state(p: &Probe, prediction: &BlockUsePrediction) -> Option<String> {
    prediction.effects.iter().find_map(|e| match e {
        BlockUseEffect::SetBlock(at, s) if *at == AT => Some(state_string(&p.s, *s)),
        _ => None,
    })
}

/// Clicks on the north face (south for "s:" items, top for "u:"): block, item, hand, answer, state
/// the client gives the block (properties that must be there; empty: left alone).
const CLICKS: &[(&str, &str, usize, BlockAnswer, &str)] = &[
    // Blocks that take any click.
    ("decorated_pot", "stick", 0, Swing, ""),
    ("decorated_pot", "", 0, Swing, ""),
    ("decorated_pot", "stick", 1, Swing, ""),
    ("light", "stick", 0, Quiet, ""),
    ("campfire", "beef", 0, Quiet, ""),
    ("campfire", "beef", 1, Quiet, ""),
    ("campfire", "wooden_shovel", 0, Swing, "lit=false"),
    ("campfire[lit=false]", "wooden_shovel", 0, Item, ""),
    ("campfire", "stick", 0, Item, ""),
    ("copper_golem_statue", "", 0, Swing, "copper_golem_pose=sitting"),
    ("copper_golem_statue", "stick", 0, Swing, "copper_golem_pose=sitting"),
    ("copper_golem_statue", "honeycomb", 0, Item, ""),
    ("copper_golem_statue", "iron_axe", 0, Swing, "minecraft:air"),
    ("exposed_copper_golem_statue", "iron_axe", 0, Item, ""),
    ("waxed_copper_golem_statue", "honeycomb", 0, Swing, "copper_golem_pose=sitting"),
    ("waxed_copper_golem_statue", "iron_axe", 0, Item, ""),
    // Opened, pressed, set by hand.
    ("oak_trapdoor", "", 0, Swing, "open=true"),
    ("oak_trapdoor", "stick", 0, Swing, "open=true"),
    ("oak_trapdoor", "stick", 1, Item, ""),
    ("iron_trapdoor", "", 0, Item, ""),
    ("oak_door[half=lower]", "", 0, Swing, "open=true"),
    ("iron_door[half=lower]", "", 0, Item, ""),
    ("oak_fence_gate[facing=north]", "", 0, Swing, "facing=south"),
    ("oak_fence_gate[facing=east]", "", 0, Swing, "facing=east"),
    ("oak_fence_gate[open=true]", "", 0, Swing, "open=false"),
    ("stone_button[face=floor]", "", 0, Swing, "powered=true"),
    ("stone_button[face=floor,powered=true]", "", 0, Quiet, ""),
    ("lever[face=floor]", "", 0, Swing, ""),
    ("repeater[delay=4]", "", 0, Swing, "delay=1"),
    ("comparator", "", 0, Swing, "mode=subtract"),
    ("daylight_detector", "", 0, Swing, ""),
    ("note_block", "stick", 0, Swing, ""),
    ("note_block", "u:zombie_head", 0, Item, ""),
    ("note_block", "zombie_head", 0, Swing, ""),
    // Food, candles, pots.
    ("cake", "", 0, Swing, "bites=1"),
    ("cake[bites=6]", "stick", 0, Swing, "minecraft:air"),
    ("cake", "red_candle", 0, Swing, "minecraft:red_candle_cake"),
    ("cake", "red_candle", 1, Swing, "minecraft:red_candle_cake"),
    ("cake[bites=2]", "red_candle", 0, Swing, "bites=3"),
    ("candle_cake[lit=true]", "", 0, Swing, "lit=false"),
    ("candle_cake", "stick", 0, Swing, "minecraft:cake[bites=1]"),
    ("candle_cake", "flint_and_steel", 0, Item, ""),
    ("candle[lit=true]", "", 0, Swing, "lit=false"),
    ("candle[lit=true]", "stick", 0, Item, ""),
    ("flower_pot", "poppy", 0, Swing, "minecraft:potted_poppy"),
    ("flower_pot", "azalea", 1, Swing, "minecraft:potted_azalea_bush"),
    ("flower_pot", "stick", 0, Quiet, ""),
    ("flower_pot", "", 0, Quiet, ""),
    ("potted_poppy", "poppy", 0, Quiet, ""),
    ("potted_flowering_azalea_bush", "", 0, Swing, "minecraft:flower_pot"),
    ("composter[level=8]", "", 0, Swing, "level=0"),
    ("composter[level=2]", "wheat_seeds", 1, Swing, ""),
    ("composter[level=2]", "stick", 0, Item, ""),
    ("bee_nest[honey_level=5]", "glass_bottle", 1, Swing, "honey_level=0"),
    ("bee_nest[honey_level=4]", "glass_bottle", 0, Item, ""),
    // Anchor, books, discs.
    ("respawn_anchor", "glowstone", 0, Swing, "charges=1"),
    ("respawn_anchor", "glowstone", 1, Swing, "charges=1"),
    ("respawn_anchor", "stick", 0, Item, ""),
    ("jukebox", "music_disc_cat", 0, Swing, ""),
    ("jukebox", "stick", 0, Item, ""),
    ("lectern", "writable_book", 0, Swing, ""),
    ("lectern", "stick", 0, Quiet, ""),
    ("lectern", "", 0, Item, ""),
    ("lectern", "stick", 1, Item, ""),
    ("chiseled_bookshelf[facing=north]", "book", 0, Swing, ""),
    ("chiseled_bookshelf[facing=north]", "stick", 0, Quiet, ""),
    ("chiseled_bookshelf[facing=south]", "book", 0, Item, ""),
    ("chiseled_bookshelf[facing=south]", "stick", 0, Item, ""),
    ("oak_shelf[facing=north]", "stick", 0, Quiet, ""),
    ("oak_shelf[facing=north]", "stick", 1, Item, ""),
    ("oak_shelf[facing=south]", "stick", 0, Item, ""),
    // Bell: struck on the side it swings to only.
    ("bell[facing=north,attachment=floor]", "", 0, Swing, ""),
    ("bell[facing=east,attachment=floor]", "", 0, Item, ""),
    ("bell[facing=north,attachment=floor]", "u:stick", 0, Item, ""),
    ("bell[facing=north,attachment=ceiling]", "", 0, Swing, ""),
    // Plants, ore, cauldrons.
    ("sweet_berry_bush[age=3]", "bone_meal", 0, Swing, ""),
    ("sweet_berry_bush[age=2]", "bone_meal", 0, Item, ""),
    ("sweet_berry_bush[age=1]", "", 0, Item, ""),
    ("cave_vines[berries=true]", "stick", 0, Swing, ""),
    ("pumpkin", "shears", 1, Swing, ""),
    ("pumpkin", "stick", 0, Item, ""),
    ("redstone_ore", "stone", 0, Item, ""),
    ("redstone_ore", "stick", 0, Swing, ""),
    ("water_cauldron[level=3]", "bucket", 1, Swing, ""),
    ("water_cauldron[level=2]", "bucket", 0, Item, ""),
    ("lava_cauldron", "glass_bottle", 0, Item, ""),
    ("stone", "stick", 0, Item, ""),
];

#[test]
fn the_client_foresees_the_answer_of_the_clicked_block() {
    let mut p = world("clicks");
    for &(block, item, hand, answer, state) in CLICKS {
        let what = format!("{block}, {item:?}, hand {hand}");
        p.s.slots.fill(None);
        p.run("fill 0 -60 0 7 -57 7 air");
        for (part, above) in [("cave_vines", "dirt"), ("attachment=ceiling", "stone")] {
            if block.contains(part) {
                set(&mut p, [3, Y + 1, 3], above);
            }
        }
        set(&mut p, AT, block);
        let (item, face) = item.strip_prefix("u:").map_or((item, Dir::North), |i| (i, Dir::Up));
        hold(&mut p, hand, item);
        p.s.yaw = 0.0; // looks south
        p.s.life.vit.food = 10;
        let at = if face == Dir::Up { [0.5, 1.0, 0.5] } else { [0.5, 0.6, 0.0] };
        let seen = foresee(&p, hand, face, at);
        assert_eq!(seen.answer, answer, "{what}");
        let given = new_state(&p, &seen);
        match (state, &given) {
            ("", None) => {}
            ("", Some(s)) => panic!("{what}: left alone, not {s}"),
            (_, s) => assert!(s.as_ref().is_some_and(|s| s.contains(state)), "{what}: {state}, not {s:?}"),
        }
        if answer == Item {
            continue;
        }
        p.s.mobs.interaction_swing = InteractSwing::Predicted;
        assert!(p.s.use_hand_on_block(hand as i32, AT, face, at), "{what}: the server takes the click too");
        assert_eq!(
            matches!(p.s.mobs.interaction_swing, InteractSwing::Predicted),
            answer == Swing,
            "{what}: the server asks for a swing the client has not made, only then"
        );
        if let Some(given) = given {
            assert_eq!(given, state_string(&p.s, p.s.get(AT)), "{what}: the server's own state");
        }
    }
}

/// What the click uses up or gives, and what it shows: one unit of the item put in or on the
/// block, the plant taken out of its pot, the slice eaten, the bottle filled even with infinite
/// materials.
#[test]
fn the_client_foresees_what_the_click_uses_and_gives() {
    use BlockUseEffect::*;
    let mut p = world("effects");
    let mut effects = |block: &str, item: &str| -> Vec<BlockUseEffect> {
        set(&mut p, AT, "air");
        set(&mut p, AT, block);
        hold(&mut p, 0, item);
        let mut seen = foresee(&p, 0, Dir::North, [0.5, 0.6, 0.0]).effects;
        seen.retain(|e| !matches!(e, SetBlock(..)));
        seen
    };
    assert_eq!(effects("cake", "candle"), [UseOne]);
    assert_eq!(effects("cake", ""), [EatCake]);
    assert_eq!(effects("flower_pot", "poppy"), [UseOne]);
    assert_eq!(effects("potted_azalea_bush", ""), [Give("minecraft:azalea".into())]);
    assert_eq!(effects("respawn_anchor", "glowstone"), [UseOne]);
    assert_eq!(effects("bee_nest[honey_level=5]", "glass_bottle"), [TurnOneInto("minecraft:honey_bottle"), HoneySound]);
    assert_eq!(effects("redstone_ore", "stick"), [OreDust]);
    assert!(matches!(effects("candle[candles=3,lit=true]", "")[..], [WicksOut(_)]));
    assert!(matches!(effects("campfire", "wooden_shovel")[..], [CampfireOut(_)]));
}

/// In adventure mode a repeater, a comparator and a daylight detector leave the click to the item;
/// a sated player's slice of cake goes to the bare hand, which uses up the click.
#[test]
fn rights_and_hunger_decide_who_acts() {
    let mut p = world("rights");
    let mut answer = |mode: i32, food: i32, block: &str, item: &str| {
        set(&mut p, AT, block);
        hold(&mut p, 0, item);
        p.s.game_mode = mode;
        p.s.life.vit.food = food;
        let answer = foresee(&p, 0, Dir::North, [0.5, 0.6, 0.0]).answer;
        p.s.game_mode = 0;
        answer
    };
    for block in ["repeater", "comparator", "daylight_detector"] {
        assert_eq!(answer(2, 10, block, ""), Item, "{block} in adventure");
    }
    assert_eq!(answer(2, 10, "oak_trapdoor", ""), Swing, "a trapdoor needs no right to build");
    assert_eq!(answer(0, 20, "cake", ""), Quiet, "a sated bare hand");
    assert_eq!(answer(0, 20, "cake", "stick"), Item, "a sated player holding something");
}

/// Signs: the click is used up; the arm swings when a dye, ink or wax may be applied or when the
/// sign is waxed. A hanging sign lets another hang under it.
#[test]
fn signs_take_the_click() {
    let mut p = world("signs");
    let mut answer = |block: &str, waxed: bool, item: &str, face: Dir| {
        set(&mut p, AT, "air");
        set(&mut p, [3, Y + 1, 3], "stone");
        set(&mut p, AT, block);
        let sign = p.s.be_get_mut(AT).expect("a sign");
        crate::nbtio::set(sign, "is_waxed", rc_proto::nbt::Nbt::Byte(i8::from(waxed)));
        hold(&mut p, 0, item);
        foresee(&p, 0, face, [0.5, 0.5, 0.0]).answer
    };
    assert_eq!(answer("oak_sign", false, "", Dir::North), Quiet);
    assert_eq!(answer("oak_sign", false, "red_dye", Dir::North), Swing);
    assert_eq!(answer("oak_sign", false, "glow_ink_sac", Dir::North), Swing);
    assert_eq!(answer("oak_sign", false, "stone", Dir::North), Quiet);
    assert_eq!(answer("oak_sign", true, "", Dir::North), Swing);
    assert_eq!(answer("oak_hanging_sign", false, "oak_hanging_sign", Dir::Down), Item);
    assert_eq!(answer("oak_hanging_sign", false, "oak_hanging_sign", Dir::North), Quiet);
}

/// A comparator switched by hand is lit or not by what its client sees of its input and sides.
#[test]
fn a_comparator_is_relit_when_its_mode_changes() {
    let mut p = world("comparator");
    let mut after = |around: &[(P, &str)], comparator: &str| {
        p.run("fill 0 -60 0 7 -57 7 air");
        for &(at, block) in around {
            set(&mut p, at, block);
        }
        // Without neighbour updates: the state as the client holds it.
        let s = comparator.split(',').fold(p.s.default_state("minecraft:comparator"), |s, kv| {
            let (k, v) = kv.split_once('=').expect("property");
            p.s.view().set_named(s, k, v)
        });
        p.s.set_block(AT, s, crate::blocks::flag::CLIENTS | crate::blocks::flag::KNOWN_SHAPE);
        hold(&mut p, 0, "");
        new_state(&p, &foresee(&p, 0, Dir::Up, [0.5, 0.1, 0.5])).expect("a state")
    };
    let behind = [3, Y, 2];
    // Facing north: its input is at north. A cake gives 14, a redstone block 15.
    let lit = after(&[(behind, "cake")], "facing=north,mode=subtract,powered=false");
    assert!(lit.contains("mode=compare") && lit.contains("powered=true"), "{lit}");
    let dark = after(&[], "facing=north,mode=subtract,powered=true");
    assert!(dark.contains("mode=compare") && dark.contains("powered=false"), "{dark}");
    let kept = after(&[], "facing=north,mode=compare,powered=true");
    assert!(kept.contains("mode=subtract") && kept.contains("powered=true"), "{kept}");
}

/// Blocks around a change take their shape at once, the same as the server gives them; a block
/// that no longer holds stays for the server to break.
#[test]
fn the_blocks_around_a_change_follow_at_once() {
    let mut p = world("shapes");
    let predictor = PlacementPredictor::new(&p.s.data);
    let cases: &[(&str, &[(P, &str)], P, &str, &[P])] = &[
        ("a fence joins its neighbour", &[([2, Y, 3], "oak_fence")], AT, "oak_fence[west=true]", &[[2, Y, 3]]),
        ("a fence left alone", &[(AT, "oak_fence[west=true]"), ([2, Y, 3], "oak_fence[east=true]")], AT, "air", &[[2, Y, 3]]),
        ("a pane against stone", &[([3, Y, 2], "glass_pane")], AT, "stone", &[[3, Y, 2]]),
        ("a wall under a block", &[([3, Y, 2], "cobblestone_wall")], AT, "cobblestone_wall[north=low]", &[[3, Y, 2]]),
        ("a stairs corner", &[([3, Y, 2], "oak_stairs[facing=north]")], AT, "oak_stairs[facing=east]", &[[3, Y, 2]]),
        ("the upper half of a door", &[(AT, "oak_door[half=lower]"), ([3, Y + 1, 3], "oak_door[half=upper]")], AT, "oak_door[half=lower,open=true]", &[[3, Y + 1, 3]]),
        ("dust beside dust", &[([2, Y, 3], "redstone_wire")], AT, "redstone_wire[west=side]", &[[2, Y, 3]]),
        ("dust one step down", &[([3, Y + 1, 3], "air"), (AT, "stone"), ([4, Y, 3], "redstone_wire")], [3, Y + 1, 3], "redstone_wire[east=side]", &[[4, Y, 3]]),
        ("grass under snow", &[], AT, "snow_block", &[[3, Y - 1, 3]]),
        ("a chest pair undone", &[(AT, "chest[type=left,facing=north]"), ([4, Y, 3], "chest[type=right,facing=north]")], AT, "air", &[[4, Y, 3]]),
        ("a chain of tripwires", &[([2, Y, 3], "tripwire")], AT, "tripwire[west=true]", &[[2, Y, 3]]),
        ("a covered vine tip", &[(AT, "air"), ([3, Y + 1, 3], "cave_vines[berries=true]"), ([3, Y + 2, 3], "dirt")], AT, "cave_vines", &[[3, Y + 1, 3]]),
        ("a torch without support", &[(AT, "stone"), ([3, Y + 1, 3], "torch")], AT, "air", &[]),
    ];
    for (what, around, at, becomes, changed) in cases {
        p.run("fill 0 -60 0 7 -57 7 air");
        p.run("fill 0 -61 0 7 -61 7 grass_block");
        for &(q, block) in *around {
            place_raw(&mut p, q, block);
        }
        let (old, new) = (p.s.get(*at), named(&p, becomes));
        let seen = predictor.neighbour_shapes(&p.s.data, &ServerWorldSeenByClient(&p.s), *at, old, new);
        let cells: Vec<P> = seen.iter().map(|c| c.0).collect();
        assert_eq!(cells, *changed, "{what}");
        p.s.set_block(*at, new, 11);
        for (q, state) in seen {
            assert_eq!(state_string(&p.s, state), state_string(&p.s, p.s.get(q)), "{what}: the server's own shape");
        }
    }
}

fn named(p: &Probe, block: &str) -> u32 {
    let (name, props) = block.split_once('[').map_or((block, ""), |(n, rest)| (n, rest.trim_end_matches(']')));
    props.split(',').filter_map(|kv| kv.split_once('=')).fold(
        p.s.default_state(&format!("minecraft:{name}")),
        |s, (k, v)| p.s.view().set_named(s, k, v),
    )
}

/// The state as written, without reshaping it nor its neighbours.
fn place_raw(p: &mut Probe, at: P, block: &str) {
    let s = named(p, block);
    p.s.set_block(at, s, crate::blocks::flag::CLIENTS | crate::blocks::flag::KNOWN_SHAPE);
}
