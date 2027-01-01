//! The container screens keep their texts, stack renderings and lists from one frame to the next:
//! whatever changed in the menu, the language or the fonts since, they must place exactly what a
//! screen that has just opened on the same menu places.

use super::*;
use crate::gui::tests_opt;
use crate::hud::HotbarItems;
use crate::inventory::PlayerInventory;
use crate::menu::Kind;
use crate::screens::Screens;
use crate::tooltips::test_fixture::{TooltipWorld, world_inputs_lock};

/// Puts a menu in one of its states, whatever its state before.
pub(crate) type Step = Box<dyn Fn(&TooltipWorld, &mut Container)>;

pub(crate) fn stack(world: &TooltipWorld, item: &str, count: i32) -> Option<ItemStack> {
    Some(ItemStack { count, ..world.stack(&format!("minecraft:{item}"), Vec::new()) })
}

/// Offers of a merchant of `level`; the second one asks for two stacks and is discounted.
pub(crate) fn merchant(level: i32, show_progress: bool) -> Step {
    use rc_packets::special::{MerchantOffers, Offer};
    Box::new(move |world, c| {
        let offer = |cost_a: Option<ItemStack>, cost_b, uses, special_diff| Offer {
            cost_a: cost_a.expect("cost"),
            result: stack(world, "bread", 6),
            cost_b,
            out_of_stock: false,
            uses,
            max_uses: 12,
            xp: 5,
            special_diff,
            price_multiplier: 0.05,
            demand: 0,
        };
        let offers = vec![
            offer(stack(world, "wheat", 20), None, 0, 0),
            offer(stack(world, "emerald", 9), stack(world, "book", 1), 12, -4),
        ];
        c.extra.trade.set_offers(MerchantOffers { window: 1, offers, level, xp: 12, show_progress, can_restock: true });
        c.slots[0] = stack(world, "wheat", 20 + level);
    })
}

/// Costs and seed of an enchanting table; the player has `level` levels and 2 lapis lazuli.
pub(crate) fn enchanting(costs: [i32; 3], seed: i32, level: i32) -> Step {
    Box::new(move |world, c| {
        c.props[..3].copy_from_slice(&costs);
        c.props[3] = seed;
        c.slots[0] = stack(world, "diamond_sword", 1);
        c.slots[1] = stack(world, "lapis_lazuli", 2);
        c.extra.work.level = level;
    })
}

fn anvil(cost: i32, creative: bool) -> Step {
    Box::new(move |world, c| {
        c.props[0] = cost;
        c.slots[0] = stack(world, "diamond_sword", 1);
        c.slots[2] = if cost == 0 { None } else { stack(world, "diamond_sword", 1) };
        (c.extra.work.level, c.extra.work.creative) = (10, creative);
    })
}

pub(crate) fn beacon(levels: i32, primary: Option<&'static str>) -> Step {
    Box::new(move |world, c| {
        let w = &mut c.extra.work;
        w.effects = world.data.registry("minecraft:mob_effect").expect("effects").entries.clone();
        w.primary = primary.and_then(|name| effect_id(w, name));
        w.secondary = w.primary;
        c.props[0] = levels;
        c.slots[0] = stack(world, "emerald", 1);
    })
}

/// A loom whose result carries `layers` (network bytes of `banner_patterns`), as does its banner
/// when `full`; the first patterns are offered.
pub(crate) fn loom(layers: &'static [u8], full: bool) -> Step {
    Box::new(move |world, c| {
        let banner = |item: &str| Some(world.stack(item, vec![("minecraft:banner_patterns", layers.to_vec())]));
        c.slots[0] = if full { banner("minecraft:red_banner") } else { stack(world, "white_banner", 1) };
        c.slots[1] = stack(world, "red_dye", 64);
        c.slots[3] = banner("minecraft:white_banner");
        let w = &mut c.extra.work;
        w.patterns = vec![0, 2, 1];
        w.show_patterns = !full;
        c.props[0] = 1;
    })
}

/// A stonecutter with `recipes` recipes for its input, the first one chosen; its bar held or not.
pub(crate) fn stonecutter(recipes: usize, dragging: bool) -> Step {
    Box::new(move |world, c| {
        c.slots[0] = stack(world, "stone", 1);
        c.props[0] = 0;
        c.extra.work.recipes = vec![stack(world, "stone_bricks", 1); recipes];
        c.extra.work.scroll = if dragging { Scroll::grabbed() } else { Scroll::default() };
    })
}

/// The loom of [`loom`] offering `patterns` patterns; its bar held or not.
pub(crate) fn full_loom(patterns: usize, dragging: bool) -> Step {
    Box::new(move |world, c| {
        loom(&[0], false)(world, c);
        c.extra.work.patterns = vec![0; patterns];
        c.extra.work.scroll = if dragging { Scroll::grabbed() } else { Scroll::default() };
    })
}

/// An anvil holding an item or not, its name in the field.
pub(crate) fn naming(filled: bool) -> Step {
    Box::new(move |world, c| {
        c.slots[0] = if filled { stack(world, "diamond_sword", 1) } else { None };
        let mut name = crate::widgets::TextField::new(Vec::new());
        name.set_value("Sting");
        c.extra.work.name = Some(name);
    })
}

fn second_slot(item: &'static str) -> Step {
    Box::new(move |world, c| c.slots[1] = stack(world, item, 1))
}

fn smithing(template: Option<&'static str>) -> Step {
    Box::new(move |world, c| {
        c.slots[0] = template.and_then(|item| stack(world, item, 1));
        for (cycle, icons) in c.extra.work.icons.iter_mut().zip(smithing_icons(template)) {
            cycle.set(icons);
        }
    })
}

/// A chest whose stacks change count then item, one of them with an added component.
fn chest(count: i32, item: &'static str) -> Step {
    Box::new(move |world, c| {
        c.slots[0] = stack(world, item, count);
        c.slots[1] = Some(world.stack("minecraft:diamond_pickaxe", vec![("minecraft:damage", vec![count as u8])]));
        c.slots[2] = stack(world, "stone", 64);
    })
}

fn screens() -> Vec<(Kind, Vec<Step>)> {
    // Three registered patterns, one of an unknown resource, one colour out of range.
    const LAYERS: &[u8] = &[5, 1, 0, 2, 14, 3, 4, 0, 1, b'a', 1, b'b', 3, 1, 99];
    let special = |s, steps| (Kind::Special(s), steps);
    vec![
        special(
            Sp::Merchant,
            vec![merchant(1, true), merchant(1, true), merchant(2, true), merchant(2, false), merchant(5, true)],
        ),
        special(
            Sp::Enchant,
            vec![
                enchanting([5, 12, 30], 12_345, 40),
                enchanting([5, 12, 30], 12_345, 8),
                enchanting([5, 12, 30], -987_654_321, 40),
                enchanting([0, 9, 0], -987_654_321, 40),
                enchanting([0, 0, 0], 0, 40),
            ],
        ),
        special(
            Sp::Anvil,
            vec![
                anvil(3, false),
                anvil(12, false),
                anvil(12, true),
                anvil(45, false),
                anvil(45, true),
                anvil(0, false),
            ],
        ),
        special(
            Sp::Beacon,
            vec![beacon(1, None), beacon(4, Some("haste")), beacon(4, Some("strength")), beacon(4, Some("poison"))],
        ),
        special(Sp::Loom, vec![loom(LAYERS, false), loom(&[0], false), loom(&[1, 1, 0], false), loom(LAYERS, true)]),
        special(Sp::Loom, vec![loom(&[6, 1, 0, 1, 1, 1, 2, 1, 3, 1, 4, 1, 5], true)]),
        special(
            Sp::Cartography,
            vec![second_slot("map"), second_slot("paper"), second_slot("glass_pane"), second_slot("stone")],
        ),
        special(
            Sp::Smithing,
            vec![
                smithing(None),
                smithing(Some("netherite_upgrade_smithing_template")),
                smithing(Some("coast_armor_trim_smithing_template")),
            ],
        ),
        special(Sp::Grindstone, vec![second_slot("stone")]),
        special(Sp::Stonecutter, vec![second_slot("stone")]),
        special(Sp::Crafter, vec![second_slot("stone")]),
        special(Sp::Shulker, vec![second_slot("stone")]),
        (Kind::Chest(3), vec![chest(3, "stone"), chest(3, "stone"), chest(17, "stone"), chest(17, "emerald")]),
    ]
}

/// The tooltip of an offer and that of a sold-out one are drawn with an item in hand too: more is
/// placed over a stack of the offer than between two of them, over the arrow than beside it.
#[test]
fn offer_tooltips_are_shown_with_an_item_in_hand() {
    let Some(e) = tests_opt::env() else { return };
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let models = rc_assets::item::ItemModels::load(&e.assets, world.data.items.iter().map(|i| i.model.as_str()));
    let mut gui = tests_opt::gui_with_item_models(&e, tests_opt::ALL, Some(models));
    let mut inventory = PlayerInventory::default();
    inventory.open(1, Kind::Special(Sp::Merchant), Some(rc_text::Component::text("Farmer")));
    let c = inventory.container.as_mut().expect("menu");
    merchant(1, true)(&world, c);
    // The second offer is sold out.
    c.extra.trade.selected = 1;
    let mut placed = |carried: Option<ItemStack>, (x, y): (i32, i32)| {
        inventory.carried = carried;
        gui.begin(1600, 900);
        let mouse = Some((((gui.width as i32 - 276) / 2 + x) as f32, ((gui.height as i32 - 166) / 2 + y) as f32));
        let mut screen = Screens::default();
        screen.open = true;
        let env = crate::stack::HudEnv::empty();
        let it = HotbarItems { inv: &inventory, env: &env, ..world.items() };
        screen.draw(&mut gui, &e.queue, &inventory, &it, mouse);
        tests_opt::layer_bytes(&gui).len()
    };
    for carried in [None, stack(&world, "wheat", 7)] {
        let held = carried.is_some();
        // First offer: cost at 5, nothing from 25 to 35.
        let (cost, between) = (placed(carried.clone(), (10, 28)), placed(carried.clone(), (30, 28)));
        assert!(cost > between, "offer, item in hand: {held} ({cost}, {between})");
        let (arrow, beside) = (placed(carried.clone(), (190, 40)), placed(carried.clone(), (190, 60)));
        assert!(arrow > beside, "sold out, item in hand: {held} ({arrow}, {beside})");
    }
}

/// The map of a cartography table held open over a reload of the resources: the new interface shows it like the old one. Its
/// slot stayed empty until the map changed.
#[test]
fn the_map_of_the_cartography_table_is_there_after_a_reload() {
    use rc_packets::map::{MapItemData, MapPatch};
    let Some(e) = tests_opt::env() else { return };
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let (id, grass) = (77, 1 << 2 | 2);
    let patch = Some(MapPatch { x0: 0, y0: 0, width: 128, height: 128, colors: vec![grass; 128 * 128] });
    crate::maps::store().apply(MapItemData { id, scale: 0, locked: false, decorations: None, patch });
    let mut inventory = PlayerInventory::default();
    inventory.open(1, Kind::Special(Sp::Cartography), Some(rc_text::Component::text("Table")));
    inventory.container.as_mut().expect("menu").slots[0] =
        Some(world.stack("minecraft:filled_map", vec![("minecraft:map_id", vec![77])]));
    let mut up = crate::render::upload::Uploader::new(&e.device, true);
    let color = crate::maps::palette()[usize::from(grass)];
    for interface in ["first", "after a reload"] {
        let mut gui = tests_opt::gui(&e, tests_opt::ALL);
        gui.begin(tests_opt::W, tests_opt::H);
        let mut screen = Screens::default();
        screen.open = true;
        let env = crate::stack::HudEnv::empty();
        let it = HotbarItems { inv: &inventory, env: &env, ..world.items() };
        screen.draw(&mut gui, &e.queue, &inventory, &it, None);
        gui.overlays_here();
        gui.models_here();
        let image = tests_opt::render(&e, &mut gui, &mut up);
        let shown = image.as_chunks::<4>().0.iter().filter(|texel| **texel == color).count();
        assert!(shown > 1000, "{interface}: {shown} pixels of the map");
    }
}

/// Mouse positions relative to the middle of the interface: none, over the options, over a slot.
const MOUSE_SPOTS: [Option<(f32, f32)>; 3] = [None, Some((10.0, -50.0)), Some((-78.0, -62.0))];

/// Every container screen, state after state, tick after tick: the screen kept open since the
/// first state places what a new one places, byte for byte; again with the texts of another
/// language, then with other fonts. Without an installed game or a GPU: skipped
/// (`RUSTCRAFT_OPT_REQUIRE=1`: failure).
#[test]
fn a_screen_kept_open_draws_what_a_new_one_draws() {
    let Some(e) = tests_opt::env() else { return };
    let _one_at_a_time = world_inputs_lock();
    set_patterns(&["stripe_top", "cross", "creeper"].map(|name| (format!("minecraft:{name}"), None)));
    let world = TooltipWorld::new();
    let models = rc_assets::item::ItemModels::load(&e.assets, world.data.items.iter().map(|i| i.model.as_str()));
    let mut gui = tests_opt::gui_with_item_models(&e, tests_opt::ALL, Some(models));
    let new_screen = || {
        let hasher =
            rc_packets::container::ComponentHasher { components: vec![], enchantments: vec![], potions: vec![] };
        let mut screen = Screens::new(hasher);
        screen.open = true;
        screen
    };
    let menu = |kind: Kind| {
        let mut inventory = PlayerInventory::default();
        inventory.open(1, kind, Some(rc_text::Component::translate("block.minecraft.chest", vec![])));
        inventory.carried = stack(&world, "wheat", 7);
        inventory
    };
    let mut kept: Vec<(Screens, PlayerInventory, Vec<Step>)> =
        screens().into_iter().map(|(kind, steps)| (new_screen(), menu(kind), steps)).collect();
    let mut tick = 0;
    let (mut frames, mut previous, mut differing) = (0, Vec::new(), 0);
    for context in 0..3 {
        match context {
            1 => {
                let base = e.assets.read("assets/minecraft/lang/en_us.json").unwrap_or_default();
                let other = br#"{"merchant.level.1": "Debutant", "merchant.trades": "Echanges",
                    "container.repair.cost": "Cout : %1$s", "container.repair.expensive": "Trop cher",
                    "container.inventory": "Inventaire", "block.minecraft.beacon.primary": "Pouvoir",
                    "block.minecraft.chest": "Coffre"}"#;
                gui.lang = Arc::new(rc_text::Lang::load(&base, Some(other), None));
            }
            2 => {
                let options = rc_assets::font::FontOptions { uniform: true, jp: false };
                let load = |id: &&str| ((*id).to_owned(), rc_assets::font::Font::load(&e.assets, id, options));
                gui.set_fonts(crate::resources::FONT_IDS.iter().map(load).collect());
            }
            _ => {}
        }
        // The first round fills the atlases, whose growth moves what a frame has already placed.
        for check in [false, true] {
            for (screen, inventory, steps) in &mut kept {
                let kind = inventory.container.as_ref().expect("menu").kind;
                // The titles of an ordinary container are made when it opens.
                if context > 0 && matches!(kind, Kind::Chest(_)) {
                    continue;
                }
                for (k, step) in steps.iter().enumerate() {
                    let (mut fresh_screen, mut fresh) = (new_screen(), menu(kind));
                    for inventory in [&mut *inventory, &mut fresh] {
                        step(&world, inventory.container.as_mut().expect("menu"));
                    }
                    // Two frames of a tick, then one of the next.
                    for (frame, spot) in MOUSE_SPOTS.iter().enumerate() {
                        tick += i64::from(frame == 2);
                        let mouse = spot.map(|(x, y)| (gui.width / 2.0 + x, gui.height / 2.0 + y));
                        let mut draw = |screen: &mut Screens, inventory: &PlayerInventory| {
                            let mut env = crate::stack::HudEnv::empty();
                            env.tick = tick;
                            let it = HotbarItems { inv: inventory, env: &env, pt: 0.5, ..world.items() };
                            gui.begin(1600, 900);
                            screen.draw(&mut gui, &e.queue, inventory, &it, mouse);
                            tests_opt::layer_bytes(&gui)
                        };
                        let drawn = draw(screen, inventory);
                        let expected = draw(&mut fresh_screen, &fresh);
                        if !check {
                            continue;
                        }
                        assert!(drawn == expected, "{kind:?}, state {k}, frame {frame}, context {context}");
                        frames += 1;
                        differing += usize::from(previous != drawn);
                        previous = drawn;
                    }
                }
            }
        }
    }
    set_patterns(&[]);
    assert!(frames > 200 && differing * 2 > frames, "the scenes barely move: {differing} of {frames} frames differ");
}
