//! Items shown in the interface: moon, Shift, cooldown, contents of a bundle and crossbow at rest
//! read by the definitions of a pack; icons that belong to nobody; team colour of the holders; lid
//! and half of the chest model of a pack. Those that read the game's items are skipped without the
//! version data (`RUSTCRAFT_OPT_REQUIRE=1`: failure).

use rc_assets::item::{EvalEnv, ItemModels, Layer, StackView};
use rc_proto_v777::item::ItemStack;

use crate::hud::HotbarItems;
use crate::stack::{ComponentIds, Hold, HudEnv, NoHolder, StackRef};

/// The game's items, and definitions of a pack written in a folder of this test.
struct Pack {
    data: rc_data::VersionData,
    names: Vec<String>,
    ids: ComponentIds,
    inventory: crate::inventory::PlayerInventory,
    models: ItemModels,
}

impl Pack {
    fn new(name: &str, definitions: &[(&str, &str)]) -> Option<Pack> {
        let mut data = rc_testdata::version_data()?;
        let names = data.registry("minecraft:item").expect("item registry").entries.clone();
        let root = std::env::temp_dir().join(format!("rc-m33-{name}-{}", std::process::id()));
        let root = rc_testdata::scratch(root);
        let dir = root.join("assets/pack/items");
        std::fs::create_dir_all(&dir).expect("folder");
        for (item, definition) in definitions {
            std::fs::write(dir.join(format!("{item}.json")), format!(r#"{{"model":{definition}}}"#)).expect("write");
            let i = names.iter().position(|n| n == &format!("minecraft:{item}")).expect("item");
            data.items[i].model = format!("pack:{item}");
        }
        let assets = rc_assets::Assets::new(vec![rc_assets::source::Source::dir(&root)]);
        let models: Vec<String> = definitions.iter().map(|(item, _)| format!("pack:{item}")).collect();
        let models = ItemModels::load(&assets, models.iter().map(String::as_str));
        let ids = ComponentIds::new(&data);
        Some(Pack { data, names, ids, inventory: Default::default(), models })
    }

    fn stack(&self, item: &str) -> ItemStack {
        let item = self.names.iter().position(|n| n == &format!("minecraft:{item}")).expect("item") as i32;
        ItemStack { item, count: 1, added: vec![], removed: vec![] }
    }

    fn view<'a>(&'a self, stack: &'a ItemStack, hold: Hold) -> StackRef<'a> {
        let info = self.data.items.get(stack.item as usize);
        StackRef { stack, info, ids: &self.ids, data: &self.data, hold }
    }

    fn layers(&self, view: &StackRef<'_>, env: &dyn EvalEnv) -> Vec<Layer> {
        let (mut layers, mut key) = (Vec::new(), Vec::new());
        let name = self.names[view.stack.item as usize].as_str();
        self.models.layers(name, &view.model().expect("model"), view, env, 0, &mut layers, &mut key);
        layers
    }
}

/// `range_dispatch` on `property` (with its own fields) whose entry number `n` (1 to `count`) starts at `n` × `step`.
fn dispatch(property: &str, step: f32, count: usize) -> String {
    let model = |n: usize| format!(r#"{{"type":"model","model":"pack:m{n}"}}"#);
    let entries: Vec<String> =
        (1..=count).map(|n| format!(r#"{{"threshold":{},"model":{}}}"#, n as f32 * step, model(n))).collect();
    format!(
        r#"{{"type":"range_dispatch","property":{property},"entries":[{}],"fallback":{}}}"#,
        entries.join(","),
        model(0)
    )
}

/// The definitions of a pack read the moon, Shift (in the interface only), the contents of a bundle,
/// the cooldown of the local player and the pull of a crossbow at rest. All were zero before.
#[test]
fn pack_properties_are_no_longer_zero() {
    let shift = r#"{"type":"condition","property":"extended_view","on_true":{"type":"model","model":"pack:yes"},"on_false":{"type":"model","model":"pack:no"}}"#;
    let definitions = [
        ("clock", dispatch(r#""time","source":"moon_phase","wobble":false"#, 0.125, 7)),
        ("stick", shift.to_owned()),
        ("bundle", dispatch(r#""bundle/fullness""#, 0.25, 4)),
        ("ender_pearl", dispatch(r#""cooldown""#, 0.5, 2)),
        ("crossbow", dispatch(r#""crossbow/pull""#, 0.5, 2)),
    ];
    let definitions = definitions.each_ref().map(|(item, d)| (*item, d.as_str()));
    let Some(p) = Pack::new("properties", &definitions) else { return };
    let env = |edit: &dyn Fn(&mut HudEnv)| {
        let mut e = HudEnv { dimension: "minecraft:overworld".into(), ..HudEnv::empty() };
        edit(&mut e);
        e
    };
    let plain = env(&|_| {});
    let shown = |stack: &ItemStack, env: &dyn EvalEnv| p.layers(&p.view(stack, Hold::NONE), env)[0].model;

    let clock = p.stack("clock");
    let moons: Vec<u32> = (0..8).map(|phase| shown(&clock, &env(&|e| e.moon_phase = phase as f32))).collect();
    let distinct: hashbrown::HashSet<_> = moons.iter().collect();
    assert_eq!(distinct.len(), 8, "one model per moon phase");

    let stick = p.stack("stick");
    let held = env(&|e| e.shift = true);
    assert_ne!(shown(&stick, &plain), shown(&stick, &held), "Shift in the interface");
    let ground = NoHolder(&held, "ground");
    assert_eq!(shown(&stick, &plain), shown(&stick, &ground), "Shift counts in the interface only");

    let sticks = |count| ItemStack { count, ..p.stack("stick") };
    let ctx = crate::bundle::Ctx { ids: &p.ids, data: &p.data };
    let fullness = |count| {
        let bundle = ctx.with_contents(&p.stack("bundle"), &[sticks(count)]);
        p.view(&bundle, Hold::NONE).bundle_fullness()
    };
    assert_eq!([16, 48, 64].map(fullness), [0.25, 0.75, 1.0]);
    let bundle = |count| ctx.with_contents(&p.stack("bundle"), &[sticks(count)]);
    assert_ne!(shown(&p.stack("bundle"), &plain), shown(&bundle(16), &plain));
    assert_ne!(shown(&bundle(16), &plain), shown(&bundle(64), &plain));

    let pearl = p.stack("ender_pearl");
    let ready = shown(&pearl, &plain);
    let mut cooldowns = rc_client::cooldowns::Cooldowns::default();
    cooldowns.apply("minecraft:ender_pearl", 20);
    crate::hud::set_item_cooldowns(&cooldowns, 0.0, &p.names, None);
    assert_ne!(shown(&pearl, &plain), ready, "pearl on cooldown");
    assert_eq!(shown(&pearl, &NoHolder(&plain, "gui")), ready, "cooldowns of the local player only");

    // At rest in a hand: past the last threshold; held by nobody or loaded: zero.
    let crossbow = p.stack("crossbow");
    let nobody = shown(&crossbow, &NoHolder(&plain, "gui"));
    assert_ne!(shown(&crossbow, &plain), nobody);
    let drawn = |ticks| {
        let hold = Hold::worn(0, false, false, Some((ticks, 72000 - ticks)));
        p.layers(&p.view(&crossbow, hold), &plain)[0].model
    };
    assert_eq!(drawn(1), nobody, "barely drawn");
    assert_eq!(drawn(25), shown(&crossbow, &plain), "fully drawn");
}

/// Icon of an offer, a recipe, an advancement or a crafting result: it belongs to nobody, its clock
/// rests at zero; the same stack in the inventory follows the sun.
#[test]
fn icons_of_nobody_do_not_follow_the_player() {
    let clock = r#"{"type":"range_dispatch","property":"time","source":"daytime","entries":[{"threshold":0.25,"model":{"type":"model","model":"pack:evening"}}],"fallback":{"type":"model","model":"pack:morning"}}"#;
    let Some(p) = Pack::new("nobody", &[("clock", clock)]) else { return };
    let at = |sun_angle: f32, tick: i64| HudEnv {
        dimension: "minecraft:overworld".into(),
        sun_angle,
        tick,
        game_time: tick,
        ..HudEnv::empty()
    };
    let stack = p.stack("clock");
    let shown = |env: &HudEnv, fake: bool| {
        let it = HotbarItems {
            inv: &p.inventory,
            ids: &p.ids,
            data: &p.data,
            infos: &p.data.items,
            names: &p.names,
            env,
            pt: 0.0,
        };
        let mut cache = None;
        if fake {
            crate::screens::refresh_fake(&mut cache, &stack, &it, &p.models);
        } else {
            crate::screens::refresh(&mut cache, &stack, &it, &p.models, 0);
        }
        cache.expect("rendered").layers[0].model
    };
    let noon = shown(&at(0.0, 0), false);
    assert_ne!(shown(&at(180.0, 1), false), noon, "the clock of the player turns");
    assert_eq!(shown(&at(180.0, 2), true), noon, "nobody's clock does not");
}

/// Entities carrying an item, in a coloured team: their colour, for the `team` tint of the packs.
#[test]
fn team_colours_of_the_holders() {
    use crate::entities::Entity;
    let held = ItemStack { item: 1, count: 1, added: vec![], removed: vec![] };
    let mut ents = crate::entities::Entities { type_names: vec!["minecraft:zombie".into()], ..Default::default() };
    for id in 1..=3 {
        let add = rc_proto_v777::entity::AddEntity {
            id,
            uuid: id as u128,
            kind: 0,
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        };
        ents.apply(rc_client::EntityEvent::Add(Box::new(add)));
    }
    let give = |e: &mut Entity| e.equipment[0] = Some(held.clone());
    give(ents.map.get_mut(&1).expect("zombie"));
    give(ents.map.get_mut(&2).expect("zombie"));
    let mut scores = crate::scoreboard::Scoreboard::default();
    let params = rc_proto_v777::scores::TeamParams {
        display: None,
        prefix: None,
        suffix: None,
        nametag: 0,
        collision: 0,
        color: Some(12),
        options: 0,
    };
    // The entities 1 (armed) and 3 (bare hands) are in the red team.
    let members = [1, 3].map(|id| format!("00000000-0000-0000-0000-{id:012x}")).to_vec();
    scores.apply(rc_proto_v777::scores::ScoreEvent::Team { name: "red".into(), mode: 0, params: Some(params), members });
    let mut colours = hashbrown::HashMap::from([(9u128, 0u32)]);
    let players = crate::players::PlayerList::default();
    crate::app_entity_sets::fill_team_colors(&mut colours, &ents, &players, &scores);
    assert_eq!(colours, hashbrown::HashMap::from([(1, 0xff_5555)]));
}

/// The chest model of a pack: its lid opens by a quarter turn times the opening, straight (the chest
/// of the world eases it), and a half of a double chest has its own shape.
#[test]
fn chest_model_of_a_pack_opens() {
    let installed = rc_data::locate("26.3").ok();
    let installed = installed.and_then(|i| rc_assets::Assets::for_install(&i.client_jar, &[], None).ok());
    let (assets, data) = (rc_testdata::need(installed, "installed game 26.3"), rc_testdata::version_data());
    let (Some(assets), Some(data)) = (assets, data) else { return };
    let special = crate::item_special::SpecialAssets::load(&assets, &data);
    let chest = |data: &[u32]| {
        let mut quads = Vec::new();
        special.quads(5, data, &mut quads);
        quads
    };
    let closed = chest(&[0]);
    let leaning = |quads: &[crate::item_special::SQuad]| {
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        let leaning = |q: &&crate::item_special::SQuad| {
            (q.normal[1].abs() - diagonal).abs() < 1e-5 && (q.normal[2].abs() - diagonal).abs() < 1e-5
        };
        quads.iter().filter(leaning).count()
    };
    assert_eq!(leaning(&closed), 0);
    let half_open = chest(&[0, 0.5f32.to_bits(), 0]);
    // Four faces of the lid and four of the lock turn around X.
    assert_eq!((half_open.len(), leaning(&half_open)), (closed.len(), 8));
    let width = |quads: &[crate::item_special::SQuad]| {
        let xs = || quads.iter().flat_map(|q| q.pos).map(|p| p[0]);
        xs().fold(f32::MIN, f32::max) - xs().fold(f32::MAX, f32::min)
    };
    let [single, left, right] = [0, 1, 2].map(|half| width(&chest(&[0, 0, half])));
    assert!(left > single && right > single, "{single} {left} {right}");
    // Texture no resource gives: the checkerboard, not the normal chest.
    let missing = chest(&[u32::MAX]);
    assert_eq!(special.names[missing[0].image], crate::item_special::MISSING);
}

/// `condition` on a component predicate, then `select` on a component: as many layers as answers
/// (none without the predicate, one or two for the first or second case).
#[test]
fn component_conditions_and_choices_of_a_pack() {
    let fast = r##"{"type":"condition","property":"component","predicate":"potion_contents",
        "value":{"potions":"#pack:fast"},"on_true":{"type":"model","model":"item/a"},"on_false":{"type":"empty"}}"##;
    let sharp = r#"{"type":"condition","property":"component","predicate":"enchantments",
        "value":[{"enchantments":"minecraft:sharpness","levels":{"min":3}}],
        "on_true":{"type":"model","model":"item/a"},"on_false":{"type":"empty"}}"#;
    let by_rarity = r#"{"type":"select","property":"component","component":"rarity","cases":[
        {"when":["common","uncommon"],"model":{"type":"model","model":"item/a"}},
        {"when":"epic","model":{"type":"composite","models":[
            {"type":"model","model":"item/a"},{"type":"model","model":"item/b"}]}}],
        "fallback":{"type":"empty"}}"#;
    let by_name = r#"{"type":"select","property":"component","component":"custom_name","cases":[
        {"when":{"text":"Excalibur"},"model":{"type":"model","model":"item/a"}}],"fallback":{"type":"empty"}}"#;
    let definitions = [("potion", fast), ("iron_sword", sharp), ("stick", by_rarity), ("paper", by_name)];
    let Some(p) = Pack::new("component", &definitions) else { return };
    let id = |name: &str| crate::stack::component_type_id(&p.data, name).expect("component");
    let entry = |registry: &str, name: &str| {
        let entries = &p.data.registry(registry).expect("registry").entries;
        entries.iter().position(|e| e == name).expect("entry") as i32
    };
    let with = |item: &str, component: &str, bytes: Vec<u8>| {
        let mut s = p.stack(item);
        s.added.push((id(component), bytes.into_boxed_slice()));
        s
    };
    let count = |stack: &ItemStack| p.layers(&p.view(stack, Hold::NONE), &NoHolder(&HudEnv::empty(), "gui")).len();
    // Contents of a potion: the potion, no colour, no effect, no name.
    let potion = |name: &str| {
        let mut bytes = vec![1];
        rc_proto::varint::write_varint(&mut bytes, entry("minecraft:potion", name));
        bytes.extend([0, 0, 0]);
        with("potion", "minecraft:potion_contents", bytes)
    };
    let enchanted = |level: u8| with("iron_sword", "minecraft:enchantments", vec![1, 1, level]);
    let named = |name: &str| {
        let mut bytes = Vec::new();
        rc_proto::nbt::write(&mut bytes, Some(&rc_proto::nbt::Nbt::String(name.into())));
        with("paper", "minecraft:custom_name", bytes)
    };
    let swiftness = potion("minecraft:swiftness");
    assert_eq!(count(&swiftness), 0, "before the tags of the server");

    let received = &p.ids.received;
    received.registry("minecraft:enchantment", &["mending", "sharpness"].map(|e| (format!("minecraft:{e}"), ())));
    let data = std::sync::Arc::new(p.data.clone());
    let tags = |potions: Vec<i32>| vec![("minecraft:potion".to_owned(), vec![("pack:fast".to_owned(), potions)])];
    received.tags(&data, &tags(vec![entry("minecraft:potion", "minecraft:swiftness")]));
    assert_eq!([count(&swiftness), count(&potion("minecraft:healing")), count(&p.stack("potion"))], [1, 0, 0]);
    // Tags sent again by the server: the answers kept in the definition are not used.
    received.tags(&data, &tags(vec![entry("minecraft:potion", "minecraft:healing")]));
    assert_eq!([count(&swiftness), count(&potion("minecraft:healing"))], [0, 1]);
    assert_eq!([count(&enchanted(2)), count(&enchanted(3)), count(&p.stack("iron_sword"))], [0, 1, 0]);

    let rarity = |n: u8| count(&with("stick", "minecraft:rarity", vec![n]));
    assert_eq!([1, 2, 3].map(rarity), [1, 0, 2], "uncommon, rare, epic");
    // The rarity of the item itself, read in the reports kept beside the version data.
    let reports = rc_data::cache_root().join(&p.data.version).join("generated/reports/minecraft/components/item");
    if reports.is_dir() {
        assert_eq!(count(&p.stack("stick")), 1, "common by default");
    }
    let mut bare = p.stack("stick");
    bare.removed.push(id("minecraft:rarity"));
    assert_eq!(count(&bare), 0, "component taken away");
    // The same text written in another way.
    assert_eq!([count(&named("Excalibur")), count(&named("Durandal"))], [1, 0]);
}
