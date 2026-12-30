//! The rules 3818 to 3833 around the one that turns the `tag` of an item stack into components
//! (3818.5, in `item_components`).

use std::str::FromStr;

use crate::ranges::v1_20::item_components::{name_of, owner_to_profile};
use crate::ranges::v1_21_2::json::Json;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(3818, 0, Kind::BlockEntity, beehive_fields).layouts(&[Kind::BlockEntity]),
    rule(3818, 0, Kind::Hotbar, empty_hotbar_stacks).nth(1),
    rule(3818, 1, Kind::BlockEntity, banner_patterns),
    fallible_rule(3818, 2, Kind::Entity, arrow_potion),
    // Components become known: they are only read again.
    rule(3818, 3, Kind::DataComponents, |_, _| {}).layouts(&[Kind::DataComponents]).whole(),
    rule(3818, 4, Kind::Particle, particle_compound).layouts(&[Kind::Particle]).whole(),
    rule(3818, 6, Kind::Entity, cloud_potion),
    rule(3820, 0, Kind::BlockEntity, skull_profile),
    rule(3820, 0, Kind::DataComponents, lodestone_tracker).nth(1),
    fallible_rule(3825, 0, Kind::ItemStack, translated_item_name),
    fallible_rule(3825, 0, Kind::BlockEntity, ominous_banner_name).nth(1),
    fallible_rule(3825, 0, Kind::BlockEntity, trial_spawner_config).nth(2),
    rule(3828, 0, Kind::VillagerTrade, |trade, _| remove_empty_stack(trade, "buyB")).whole(),
    fallible_rule(3833, 0, Kind::BlockEntity, brushable_item),
];

const AIR: &str = "minecraft:air";

/// Whether an entity or a block entity is of the type `id`.
fn is(value: &Nbt, id: &str) -> bool {
    text_or(value, "id", "") == id
}

/// Changes a value of the type `id` where the game writes it out whole and reads it again, even
/// when nothing in it changes.
fn rewrite(kind: Kind, id: &str, value: &mut Nbt, step: &Step<'_>, change: impl FnOnce(&mut Nbt)) -> Fixed {
    if !is(value, id) {
        return Ok(());
    }
    step.write_out(kind, value, &[])?;
    change(value);
    step.read_again(kind, value, &[])
}

/// Takes fields (an old name, a new one) out of `value`: a compound of those that were there under
/// their new names, `None` when none was.
fn take_fields(value: &mut Nbt, names: &[(&str, &'static str)]) -> Option<Nbt> {
    let taken: Vec<_> = names.iter().filter_map(|&(old, new)| Some((new, remove(value, old)?))).collect();
    (!taken.is_empty()).then(|| compound(taken))
}

// ---- Block entities ----

/// Moves a field the map lists under both names, the old one until this rule and the new one after
/// it. What did not read under the old name is lost; what was already under the new one is
/// replaced, or stays unvisited.
fn move_listed(value: &mut Nbt, old: &str, new: &str) {
    remove_unread(value, old);
    set_aside(value, new);
    rename(value, old, new);
}

/// 3818: the bees of a hive, and what is known of each, get new names.
fn beehive_fields(hive: &mut Nbt, _: &Step<'_>) {
    if !is(hive, "minecraft:beehive") {
        return;
    }
    move_listed(hive, "Bees", "bees");
    for bee in list_mut(hive, "bees").into_iter().flatten() {
        move_listed(bee, "EntityData", "entity_data");
        rename(bee, "TicksInHive", "ticks_in_hive");
        rename(bee, "MinOccupationTicks", "min_ticks_in_hive");
    }
}

/// The codes of the banner patterns, and their names without the namespace.
#[rustfmt::skip]
const PATTERNS: &[(&str, &str)] = &[
    ("b", "base"), ("bl", "square_bottom_left"), ("br", "square_bottom_right"), ("tl", "square_top_left"),
    ("tr", "square_top_right"), ("bs", "stripe_bottom"), ("ts", "stripe_top"), ("ls", "stripe_left"),
    ("rs", "stripe_right"), ("cs", "stripe_center"), ("ms", "stripe_middle"), ("drs", "stripe_downright"),
    ("dls", "stripe_downleft"), ("ss", "small_stripes"), ("cr", "cross"), ("sc", "straight_cross"),
    ("bt", "triangle_bottom"), ("tt", "triangle_top"), ("bts", "triangles_bottom"), ("tts", "triangles_top"),
    ("ld", "diagonal_left"), ("rd", "diagonal_up_right"), ("lud", "diagonal_up_left"), ("rud", "diagonal_right"),
    ("mc", "circle"), ("mr", "rhombus"), ("vh", "half_vertical"), ("hh", "half_horizontal"),
    ("vhr", "half_vertical_right"), ("hhb", "half_horizontal_bottom"), ("bo", "border"), ("cbo", "curly_border"),
    ("gra", "gradient"), ("gru", "gradient_up"), ("bri", "bricks"), ("glb", "globe"), ("cre", "creeper"),
    ("sku", "skull"), ("flo", "flower"), ("moj", "mojang"), ("pig", "piglin"),
];

/// 3818.1: the layers of a banner name their pattern and their color, a code and a number until
/// then.
fn banner_patterns(banner: &mut Nbt, _: &Step<'_>) {
    if !is(banner, "minecraft:banner") {
        return;
    }
    let Some(mut layers) = remove(banner, "Patterns") else { return };
    array_to_list(&mut layers);
    let mut layers = if let Nbt::List(layers) = layers { layers } else { Vec::new() };
    for layer in &mut layers {
        if let Some(mut pattern) = remove(layer, "Pattern") {
            let known = PATTERNS.iter().find(|(code, _)| pattern.as_str() == Some(*code));
            if let Some((_, name)) = known {
                pattern = text(format!("minecraft:{name}"));
            }
            set(layer, "pattern", pattern);
        }
        let color = name_of(COLORS, int_or(layer, "Color", 0));
        remove(layer, "Color");
        set(layer, "color", text(color));
    }
    set(banner, "patterns", Nbt::List(layers));
}

/// 3820: the owner of a skull, a name or an old profile, becomes a profile.
fn skull_profile(skull: &mut Nbt, _: &Step<'_>) {
    if !is(skull, "minecraft:skull") {
        return;
    }
    let [owner, older] = ["SkullOwner", "ExtraType"].map(|field| remove(skull, field));
    if let Some(owner) = owner.or(older) {
        set(skull, "profile", owner_to_profile(&owner));
    }
}

/// 3825: a placed ominous banner has its name, and nothing in its tooltip, as components.
fn ominous_banner_name(banner: &mut Nbt, step: &Step<'_>) -> Fixed {
    if !is(banner, "minecraft:banner") {
        return Ok(());
    }
    let name = banner.get("CustomName").filter(|name| translates(name, &[OMINOUS_BANNER])).cloned();
    let Some(name) = name else { return Ok(()) };
    step.write_out(Kind::BlockEntity, banner, &[])?;
    remove(banner, "CustomName");
    let components = [("minecraft:item_name", name), ("minecraft:hide_additional_tooltip", compound([]))];
    set(banner, "components", compound(components));
    step.read_again(Kind::BlockEntity, banner, &[])
}

/// 3825: the settings of a trial spawner go together, as those of its normal state.
fn trial_spawner_config(spawner: &mut Nbt, step: &Step<'_>) -> Fixed {
    rewrite(Kind::BlockEntity, "minecraft:trial_spawner", spawner, step, |spawner| {
        let settings = [
            "spawn_range",
            "total_mobs",
            "simultaneous_mobs",
            "total_mobs_added_per_player",
            "simultaneous_mobs_added_per_player",
            "ticks_between_spawn",
            "spawn_potentials",
            "loot_tables_to_eject",
            "items_to_drop_when_ominous",
        ];
        if let Some(config) = take_fields(spawner, &settings.map(|name| (name, name))) {
            set(spawner, "normal_config", config);
        }
    })
}

/// 3833: suspicious sand and gravel do not hold an empty stack any more.
fn brushable_item(block: &mut Nbt, step: &Step<'_>) -> Fixed {
    rewrite(Kind::BlockEntity, "minecraft:brushable_block", block, step, |block| remove_empty_stack(block, "item"))
}

// ---- Entities ----

/// 3818.2: what a shot arrow has of a potion goes to its item, still in the old layout. It is lost
/// when the arrow has no item.
fn arrow_potion(arrow: &mut Nbt, step: &Step<'_>) -> Fixed {
    rewrite(Kind::Entity, "minecraft:arrow", arrow, step, |arrow| {
        let names =
            [("Potion", "Potion"), ("custom_potion_effects", "custom_potion_effects"), ("Color", "CustomPotionColor")];
        if let Some(Nbt::Compound(potion)) = take_fields(arrow, &names)
            && let Some(tag) = field_mut(arrow, "item").and_then(|item| child_mut(item, "tag"))
        {
            for (name, value) in potion {
                set(tag, &name, value);
            }
        }
    })
}

/// 3818.6: what an area effect cloud has of a potion goes together.
fn cloud_potion(cloud: &mut Nbt, _: &Step<'_>) {
    if !is(cloud, "minecraft:area_effect_cloud") {
        return;
    }
    let names = [("Color", "custom_color"), ("effects", "custom_effects"), ("Potion", "potion")];
    if let Some(contents) = take_fields(cloud, &names) {
        set(cloud, "potion_contents", contents);
    }
}

// ---- Item stacks and their components ----

/// 3818: the empty stacks of the saved hotbars hold nothing at all. The stacks inside other ones
/// are not concerned.
fn empty_hotbar_stacks(hotbar: &mut Nbt, _: &Step<'_>) {
    let Nbt::Compound(rows) = hotbar else { return };
    for (name, row) in rows {
        // What did not read is left alone.
        if let Nbt::List(stacks) = row
            && !name.starts_with('\u{1}')
        {
            for stack in stacks {
                if text_or(stack, "id", AIR) == AIR || int_or(stack, "Count", 0) <= 0 {
                    *stack = compound([]);
                }
            }
        }
    }
}

/// 3820: the lodestone of a compass is its target only when both its place and its dimension are
/// known.
fn lodestone_tracker(components: &mut Nbt, step: &Step<'_>) {
    step.rename_component(components, "minecraft:lodestone_target", &["minecraft:lodestone_tracker"], false);
    let Some(mut tracker) = remove(components, "minecraft:lodestone_target") else { return };
    let [pos, dimension] = ["pos", "dimension"].map(|field| remove(&mut tracker, field));
    if let (Some(pos), Some(dimension)) = (pos, dimension) {
        set(&mut tracker, "target", compound([("pos", pos), ("dimension", dimension)]));
    }
    set(components, "minecraft:lodestone_tracker", tracker);
}

const OMINOUS_BANNER: &str = "block.minecraft.ominous_banner";

/// The names of the maps that lead to a structure.
const EXPLORER_MAPS: &[&str] = &[
    "filled_map.buried_treasure",
    "filled_map.explorer_jungle",
    "filled_map.explorer_swamp",
    "filled_map.mansion",
    "filled_map.monument",
    "filled_map.trial_chambers",
    "filled_map.village_desert",
    "filled_map.village_plains",
    "filled_map.village_savanna",
    "filled_map.village_snowy",
    "filled_map.village_taiga",
];

/// Whether a text component, written as JSON, is the translation of one of `keys`.
fn translates(name: &Nbt, keys: &[&str]) -> bool {
    let name = name.as_str().and_then(Json::parse);
    let key = name.as_ref().and_then(|name| name.get("translate")).and_then(Json::as_text);
    key.is_some_and(|key| keys.contains(&key))
}

/// 3825: the name the game gave to ominous banners and explorer maps is the one of the item, not
/// one a player chose.
fn translated_item_name(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    let keys: &[&str] = match text_or(stack, "id", "") {
        "minecraft:white_banner" => &[OMINOUS_BANNER],
        "minecraft:filled_map" => EXPLORER_MAPS,
        _ => return Ok(()),
    };
    step.write_out(Kind::ItemStack, stack, &["components"])?;
    if let Some(components) = field_mut(stack, "components")
        && components.get("minecraft:custom_name").is_some_and(|name| translates(name, keys))
    {
        rename(components, "minecraft:custom_name", "minecraft:item_name");
    }
    step.read_again(Kind::ItemStack, stack, &["components"])
}

/// Removes the stack `name` of `holder` when it is empty, for the rules 3828 (the second price of a
/// trade) and 3833.
fn remove_empty_stack(holder: &mut Nbt, name: &str) {
    let empty = |stack: &Nbt| namespaced_id(text_or(stack, "id", AIR)) == AIR || int_or(stack, "count", 0) == 0;
    if holder.get(name).is_some_and(empty) {
        remove(holder, name);
    }
}

// ---- Particles ----

/// 3818.4: a particle, written like in the command until then, becomes a compound.
fn particle_compound(particle: &mut Nbt, _: &Step<'_>) {
    let Nbt::String(written) = particle else { return };
    let (name, options) = written.split_at(written.find(' ').unwrap_or(written.len()));
    let name = namespaced_id(name);
    let mut new = particle_options(&name, options).unwrap_or_else(|| compound([]));
    set(&mut new, "type", Nbt::String(name.into_owned()));
    *particle = new;
}

/// The options of the particle `name`, `written` after it with the space between them. `None` when
/// it has none, or when they do not read: they are lost, like in the game.
fn particle_options(name: &str, written: &str) -> Option<Nbt> {
    let mut numbers = Reader(written);
    let options = match name {
        "minecraft:item" => {
            let written = written.strip_prefix(' ')?;
            // The game no longer reads the NBT that may follow: it is lost.
            let id = &written[..written.find('{').unwrap_or(written.len())];
            compound([("item", compound([("id", text(id)), ("Count", Nbt::Int(1))]))])
        }
        "minecraft:block" | "minecraft:block_marker" | "minecraft:falling_dust" | "minecraft:dust_pillar" => {
            let written = written.strip_prefix(' ')?;
            let (block, properties) = written.split_at(written.find('[').unwrap_or(written.len()));
            let mut state = compound([("Name", text(namespaced_id(block)))]);
            let properties = Reader(properties).properties().filter(|read| *read != compound([]));
            if let Some(properties) = properties {
                set(&mut state, "Properties", properties);
            }
            compound([("block_state", state)])
        }
        "minecraft:dust" => compound([("color", numbers.vector()?), ("scale", Nbt::Float(numbers.number()?))]),
        "minecraft:dust_color_transition" => compound([
            ("from_color", numbers.vector()?),
            ("scale", Nbt::Float(numbers.number()?)),
            ("to_color", numbers.vector()?),
        ]),
        "minecraft:sculk_charge" => compound([("roll", Nbt::Float(numbers.number()?))]),
        "minecraft:vibration" => {
            let mut coordinate = || numbers.number::<f64>().map(|at| (at as f32).floor() as i32);
            let pos = Nbt::IntArray(vec![coordinate()?, coordinate()?, coordinate()?]);
            compound([
                ("destination", compound([("type", text("minecraft:block")), ("pos", pos)])),
                ("arrival_in_ticks", Nbt::Int(numbers.number()?)),
            ])
        }
        "minecraft:shriek" => compound([("delay", Nbt::Int(numbers.number()?))]),
        _ => return None,
    };
    Some(options)
}

// ---- Texts ----

/// What is left to read of a text.
struct Reader<'a>(&'a str);

/// A space, as Java sees it.
fn is_space(c: char) -> bool {
    matches!(c, '\u{1c}'..='\u{1f}')
        || (c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}'))
}

/// A character of a text without quotes.
fn is_plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')
}

impl<'a> Reader<'a> {
    /// The characters up to the first one that is not `wanted`.
    fn run(&mut self, wanted: impl Fn(char) -> bool) -> &'a str {
        let (run, left) = self.0.split_at(self.0.find(|c: char| !wanted(c)).unwrap_or(self.0.len()));
        self.0 = left;
        run
    }

    /// The next character.
    fn take(&mut self) -> Option<char> {
        let c = self.0.chars().next()?;
        self.0 = &self.0[c.len_utf8()..];
        Some(c)
    }

    /// What `read` reads; when it is nothing, nothing is passed either.
    fn maybe<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let start = self.0;
        let found = read(self);
        if found.is_none() {
            self.0 = start;
        }
        found
    }

    /// The next character, spaces passed, when it is one of `wanted`.
    fn symbol(&mut self, wanted: &str) -> Option<char> {
        self.maybe(|reader| {
            reader.run(is_space);
            reader.take().filter(|c| wanted.contains(*c))
        })
    }

    // The options of particles, read like those of a command.

    /// The space before a number, then the number.
    fn number<T: FromStr>(&mut self) -> Option<T> {
        self.take().filter(|c| *c == ' ')?;
        self.run(|c| c.is_ascii_digit() || matches!(c, '.' | '-')).parse().ok()
    }

    /// Three numbers.
    fn vector(&mut self) -> Option<Nbt> {
        let numbers = [self.number()?, self.number()?, self.number()?];
        Some(Nbt::List(numbers.map(Nbt::Float).into()))
    }

    /// The properties of a block state, `[name=value,...]`.
    fn properties(&mut self) -> Option<Nbt> {
        let mut properties = compound([]);
        self.symbol("[")?;
        self.run(is_space);
        // After a comma, a space starts a property, even before the end.
        while !self.0.is_empty() && !self.0.starts_with(']') {
            let name = self.argument()?;
            self.symbol("=")?;
            let value = self.argument()?;
            set(&mut properties, &name, Nbt::String(value));
            if self.symbol(",").is_none() {
                break;
            }
        }
        self.symbol("]")?;
        Some(properties)
    }

    /// A text of a command: between quotes, where `\` goes before that quote or itself only, or
    /// without quotes and then maybe empty.
    fn argument(&mut self) -> Option<String> {
        let Some(quote) = self.symbol("\"'") else {
            self.run(is_space);
            return Some(self.run(is_plain).to_owned());
        };
        let mut argument = String::new();
        loop {
            match self.take()? {
                '\\' => argument.push(self.take().filter(|c| *c == quote || *c == '\\')?),
                c if c == quote => return Some(argument),
                c => argument.push(c),
            }
        }
    }
}

/// What is expected here is what the game's converter gave for the same data.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::snbt::{difference, nbt, sorted};
    use crate::{Context, Failure, FileKind, Outcome, upgrade_to};

    #[test]
    fn particle_options_read_like_the_games() {
        let stone = r#"{block_state: {Name: "minecraft:stone"}}"#;
        for (name, written, expected) in [
            ("item", " stone{a:1}", Some("{item: {id: stone, Count: 1}}")),
            ("item", " stone{a:}", Some("{item: {id: stone, Count: 1}}")),
            (
                "block",
                r#" stone["a\"b\\"=1,'c'='d"e']"#,
                Some(r#"{block_state: {Name: "minecraft:stone", Properties: {"a\"b\\": "1", c: "d\"e"}}}"#),
            ),
            (
                "block",
                " stone[a = 1 , b=2 ]",
                Some(r#"{block_state: {Name: "minecraft:stone", Properties: {a: "1", b: "2"}}}"#),
            ),
            ("block", " stone[a=1,a=2]", Some(r#"{block_state: {Name: "minecraft:stone", Properties: {a: "2"}}}"#)),
            ("block", " stone[ ]", Some(stone)),
            ("block", " stone[,]", Some(stone)),
            ("block", " stone[a=1 b=2]", Some(stone)),
            ("block", " stone[a=1,,b=2]", Some(stone)),
            ("block", " stone[a:1]", Some(stone)),
            ("block", r#" stone[a="x\n"]"#, Some(stone)),
            ("block", r#" stone[a="x]"#, Some(stone)),
            ("block", "  stone", Some(r#"{block_state: {Name: "minecraft: stone"}}"#)),
            ("dust", "", None),
            ("dust", " -1 .5 -.5 5.", Some("{color: [-1.0f, 0.5f, -0.5f], scale: 5.0f}")),
            ("dust", " 1-2 0 0 1", None),
            ("shriek", " -5", Some("{delay: -5}")),
            ("shriek", " 5.0", None),
            ("shriek", "  5", None),
            (
                "vibration",
                " 99999999999 -99999999999 0.99 -1",
                Some(
                    r#"{destination: {type: "minecraft:block", pos: [I; 2147483647, -2147483648, 0]},
                        arrival_in_ticks: -1}"#,
                ),
            ),
        ] {
            let read = particle_options(&format!("minecraft:{name}"), written);
            assert_eq!(read, expected.map(nbt), "{name}{written}");
        }
    }

    /// A chunk from just before these rules, with the given block entity, through them all: what
    /// became of its block entities.
    fn converted(block_entity: &str) -> (Outcome, Option<Nbt>) {
        let mut chunk = nbt(&format!("{{xPos: 0, zPos: 0, block_entities: [{block_entity}]}}"));
        let outcome = upgrade_to(FileKind::Chunk, &mut chunk, 3817, 3833, &Context::default());
        (outcome, chunk.get("block_entities").map(sorted))
    }

    #[test]
    fn unexpected_values_in_block_entities_end_up_like_in_the_game() {
        for (old, new) in [
            (
                r#"{id: "minecraft:skull", SkullOwner: {Name: "a b", Properties: {x: 5, y: [I; 1, 2],
                    z: [{Signature: 5}, 7, {Value: 3, Signature: "s"}]}}}"#,
                r#"{id: "minecraft:skull", profile: {properties: [{name: "y", value: ""}, {name: "y", value: ""},
                    {name: "z", value: ""}, {name: "z", value: ""}, {name: "z", value: "", signature: "s"}]}}"#,
            ),
            (r#"{id: "minecraft:skull", SkullOwner: ""}"#, r#"{id: "minecraft:skull", profile: {name: ""}}"#),
            (r#"{id: "minecraft:banner", Patterns: [I; 1, 2]}"#, r#"{id: "minecraft:banner", patterns: [1, 2]}"#),
            (
                r#"{id: "minecraft:banner", Patterns: [{Pattern: " b"}, {pattern: "b"}, {Color: 3000000000L}]}"#,
                r#"{id: "minecraft:banner", patterns: [{pattern: " b", color: "white"}, {pattern: "b", color: "white"},
                    {color: "white"}]}"#,
            ),
            // What was already under a new name is replaced, or stays as it is.
            (
                r#"{id: "minecraft:beehive", bees: 6, Bees: [
                    {entity_data: {id: "minecraft:arrow", Color: 1, item: {id: "minecraft:arrow", Count: 1b}}},
                    {EntityData: {id: "bee"}, entity_data: 5},
                    {EntityData: 7, entity_data: {id: "minecraft:arrow", Color: 1}}]}"#,
                r#"{id: "minecraft:beehive", bees: [
                    {entity_data: {id: "minecraft:arrow", Color: 1, item: {id: "minecraft:arrow", Count: 1b}}},
                    {entity_data: {id: "minecraft:bee"}},
                    {entity_data: {id: "minecraft:arrow", Color: 1}}]}"#,
            ),
            (
                r#"{id: "minecraft:beehive", bees: [{entity_data: {id: "minecraft:arrow", Color: 1}}]}"#,
                r#"{id: "minecraft:beehive", bees: [{entity_data: {id: "minecraft:arrow", Color: 1}}]}"#,
            ),
            (
                r#"{id: "minecraft:trial_spawner", normal_config: 5, spawn_data: 3, total_mobs: [], spawn_range: {}}"#,
                r#"{id: "minecraft:trial_spawner", normal_config: {spawn_range: {}, total_mobs: []}, spawn_data: 3}"#,
            ),
        ] {
            let (outcome, ours) = converted(old);
            assert_eq!(outcome, Outcome::Upgraded(3817), "{old}");
            let ours = ours.expect("the block entities");
            let game = sorted(&nbt(&format!("[{new}]")));
            assert_eq!(difference(&game, &ours), None, "{old}");
        }
    }

    /// The game stops where it reads such components for the first time, and so do we.
    #[test]
    fn components_that_are_not_a_compound_stop_the_conversion() {
        for components in ["5", r#""x""#, "[]"] {
            let (outcome, _) = converted(&format!(r#"{{id: "minecraft:chest", components: {components}}}"#));
            let here = matches!(outcome, Outcome::Failed(Failure { version: 3818, step: 3, .. }));
            assert!(here, "{components}: {outcome:?}");
        }
    }
}
