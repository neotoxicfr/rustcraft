//! The rules 3818 to 3833 around the one that turns the `tag` of an item stack into components
//! (3818.5, in `item_components`).

use std::str::FromStr;

use rc_proto::nbt::MAX_DEPTH;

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
fn lodestone_tracker(components: &mut Nbt, _: &Step<'_>) {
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
            let (id, tag) = written.split_at(written.find('{').unwrap_or(written.len()));
            let mut item = compound([("id", text(id)), ("Count", Nbt::Int(1))]);
            if let Some(tag) = parse_nbt(tag) {
                set(&mut item, "tag", tag);
            }
            compound([("item", item)])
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

    // NBT written as a text.

    /// A value, inside `depth` other ones.
    fn value(&mut self, depth: usize) -> Option<Nbt> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.run(is_space);
        match self.0.chars().next()? {
            '0'..='9' | '+' | '-' | '.' => self.maybe(Self::decimal).or_else(|| self.whole_number("bsil", 'i')),
            '"' | '\'' => self.quoted().map(Nbt::String),
            '{' => {
                self.symbol("{")?;
                let mut fields = compound([]);
                // Of fields with the same name, the last one stays.
                for (name, value) in self.items("}", |reader| reader.field(depth + 1))? {
                    set(&mut fields, &name, value);
                }
                Some(fields)
            }
            '[' => self.list(depth),
            _ => self.word(depth),
        }
    }

    /// The values that `read` reads up to `close`, with a comma after each, optional for the last.
    fn items<T>(&mut self, close: &str, read: impl Fn(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let mut items = Vec::new();
        while let Some(item) = self.maybe(&read) {
            items.push(item);
            if self.symbol(",").is_none() {
                break;
            }
        }
        self.symbol(close)?;
        Some(items)
    }

    /// A field of a compound: any name but an empty one, and its value.
    fn field(&mut self, depth: usize) -> Option<(String, Nbt)> {
        let name = self.maybe(Self::quoted).unwrap_or_else(|| {
            self.run(is_space);
            self.run(is_plain).to_owned()
        });
        if name.is_empty() {
            return None;
        }
        self.symbol(":")?;
        Some((name, self.value(depth)?))
    }

    /// A list, or an array of numbers, which starts with their type.
    fn list(&mut self, depth: usize) -> Option<Nbt> {
        self.symbol("[")?;
        let array = self.maybe(|reader| {
            let array = reader.symbol("BIL")?;
            reader.symbol(";").map(|_| array)
        });
        // The types an array takes, and the one of its numbers without a suffix.
        let (types, default) = match array {
            None => return self.items("]", |reader| reader.value(depth + 1)).map(Nbt::List),
            Some('B') => ("b", 'b'),
            Some('I') => ("bsi", 'i'),
            Some(_) => ("bsil", 'l'),
        };
        let numbers = self.items("]", |reader| reader.whole_number(types, default))?;
        let numbers = numbers.iter().filter_map(as_i64);
        Some(match default {
            'b' => Nbt::ByteArray(numbers.map(|number| number as u8).collect()),
            'i' => Nbt::IntArray(numbers.map(|number| number as i32).collect()),
            _ => Nbt::LongArray(numbers.collect()),
        })
    }

    /// A text without quotes, a flag, or one of the two functions, `bool(...)` and `uuid(...)`.
    fn word(&mut self, depth: usize) -> Option<Nbt> {
        let word = self.run(is_plain);
        if word.is_empty() {
            return None;
        }
        let arguments = self.maybe(|reader| {
            reader.symbol("(")?;
            reader.items(")", |reader| reader.value(depth + 1))
        });
        if let Some(arguments) = arguments {
            return match (word, arguments.as_slice()) {
                ("bool", [value]) => as_f64(value).map(|value| Nbt::Byte((value != 0.0).into())),
                ("uuid", [value]) => value.as_str().and_then(uuid),
                _ => None,
            };
        }
        for (name, flag) in [("true", 1), ("false", 0)] {
            if word.eq_ignore_ascii_case(name) {
                return Some(Nbt::Byte(flag));
            }
        }
        Some(text(word))
    }

    /// The digits of a number, without the `_` that may lie between them.
    fn digits(&mut self, radix: u32) -> Option<String> {
        self.run(is_space);
        let digits = self.run(|c| c.is_digit(radix) || c == '_');
        let whole = !digits.is_empty() && !digits.starts_with('_') && !digits.ends_with('_');
        whole.then(|| digits.replace('_', ""))
    }

    /// A number with a point, an exponent or the suffix of a decimal: `f` for a float, else a
    /// double.
    fn decimal(&mut self) -> Option<Nbt> {
        let mut number = String::new();
        if self.symbol("+-") == Some('-') {
            number.push('-');
        }
        number += &self.maybe(|reader| reader.digits(10)).unwrap_or_default();
        let point = self.symbol(".").is_some();
        if point && let Some(fraction) = self.maybe(|reader| reader.digits(10)) {
            number.push('.');
            number += &fraction;
        }
        let exponent = self.maybe(|reader| {
            reader.symbol("eE")?;
            let sign = if reader.symbol("+-") == Some('-') { "e-" } else { "e" };
            Some(sign.to_owned() + &reader.digits(10)?)
        });
        let suffix = self.symbol("fFdD");
        if !point && exponent.is_none() && suffix.is_none() {
            return None;
        }
        number += &exponent.unwrap_or_default();
        // Without a digit before the exponent, it does not parse.
        match suffix {
            Some('f' | 'F') => number.parse().ok().filter(|number: &f32| number.is_finite()).map(Nbt::Float),
            _ => number.parse().ok().filter(|number: &f64| number.is_finite()).map(Nbt::Double),
        }
    }

    /// A whole number: a sign, digits (after `0x` in base 16, after `0b` in base 2), then maybe `u`
    /// or `s` for unsigned or signed, and a type among `types`, `default` when it has none.
    fn whole_number(&mut self, types: &str, default: char) -> Option<Nbt> {
        let minus = self.symbol("+-") == Some('-');
        let (digits, radix) = if self.symbol("0").is_none() {
            (self.digits(10)?, 10)
        } else if self.symbol("xX").is_some() {
            (self.digits(16)?, 16)
        } else if let Some(digits) = self.maybe(|reader| reader.symbol("bB").and_then(|_| reader.digits(2))) {
            (digits, 2)
        } else if self.maybe(|reader| reader.digits(10)).is_some() {
            // No digit may follow a leading zero.
            return None;
        } else {
            ("0".to_owned(), 10)
        };
        let suffix = self.maybe(|reader| Some((reader.symbol("uUsS")?, reader.symbol("bBsSiIlL")?)));
        let (unsigned, kind) = match suffix {
            Some((sign, kind)) => (matches!(sign, 'u' | 'U'), kind),
            None => (radix != 10, self.symbol("bBsSiIlL").unwrap_or(default)),
        };
        let kind = kind.to_ascii_lowercase();
        if !types.contains(kind) || (unsigned && minus) {
            return None;
        }
        let bits = match kind {
            'b' => 8,
            's' => 16,
            'i' => 32,
            _ => 64,
        };
        let number = i128::from_str_radix(&digits, radix).ok()?;
        let number = if minus { -number } else { number };
        let range = if unsigned { 0..1i128 << bits } else { -(1i128 << (bits - 1))..1i128 << (bits - 1) };
        range.contains(&number).then_some(match kind {
            'b' => Nbt::Byte(number as i8),
            's' => Nbt::Short(number as i16),
            'i' => Nbt::Int(number as i32),
            _ => Nbt::Long(number as i64),
        })
    }

    /// A text between quotes, with its escapes.
    fn quoted(&mut self) -> Option<String> {
        let quote = self.symbol("\"'")?;
        // Two escapes can make one character.
        let mut units: Vec<u16> = Vec::new();
        loop {
            let code = match self.take()? {
                '\\' => self.escape()?,
                c if c == quote => return Some(String::from_utf16_lossy(&units)),
                c => u32::from(c),
            };
            match u16::try_from(code) {
                Ok(unit) => units.push(unit),
                Err(_) => units.extend_from_slice(char::from_u32(code)?.encode_utf16(&mut [0; 2])),
            }
        }
    }

    /// What follows a `\`, as a code point. The game also has `\N{name of a character}`, which
    /// takes the table of all their names and which no game that kept particles as texts wrote:
    /// here such a text does not read.
    fn escape(&mut self) -> Option<u32> {
        let size = match self.symbol("bstnfr\\'\"xuU")? {
            'b' => return Some(0x08),
            's' => return Some(0x20),
            't' => return Some(0x09),
            'n' => return Some(0x0a),
            'f' => return Some(0x0c),
            'r' => return Some(0x0d),
            'x' => 2,
            'u' => 4,
            'U' => 8,
            c => return Some(c.into()),
        };
        let digits = self.0.get(..size).filter(|digits| digits.bytes().all(|c| c.is_ascii_hexdigit()))?;
        self.0 = &self.0[size..];
        u32::from_str_radix(digits, 16).ok()
    }
}

/// NBT written as a text. The game reads the texts of old particles with its present grammar, which
/// takes more than the old one did. `None` when it is malformed, or when something follows it.
fn parse_nbt(written: &str) -> Option<Nbt> {
    let mut reader = Reader(written);
    let value = reader.value(0)?;
    reader.run(is_space);
    reader.0.is_empty().then_some(value)
}

/// An identifier written as five numbers in base 16, as four ints. Each number is cut to the size
/// of its place, whatever its digits.
fn uuid(written: &str) -> Option<Nbt> {
    if written.len() > 36 {
        return None;
    }
    let numbers = written.split('-').map(|number| i64::from_str_radix(number, 16).ok());
    let numbers = numbers.collect::<Option<Vec<_>>>()?;
    let [a, b, c, d, e] = numbers[..] else { return None };
    let pair = |high: i64, low: i64| ((high << 16) | (low & 0xffff)) as i32;
    Some(Nbt::IntArray(vec![a as i32, pair(b, c), pair(d, e >> 32), e as i32]))
}

/// What is expected here is what the game's converter gave for the same data.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::snbt::{difference, nbt, sorted};
    use crate::{Context, Failure, FileKind, Outcome, upgrade_to};

    #[test]
    fn textual_nbt_reads_like_the_games() {
        for (written, expected) in [
            (
                "{a:1b,b:2S,c:3I,d:4l,e:5f,f:6D,g:7.,h:.5,i:1e3,j:1E-3f,l:+8,m:-9}",
                "{a: 1b, b: 2s, c: 3, d: 4L, e: 5.0f, f: 6.0d, g: 7.0d, h: 0.5d, i: 1000.0d, j: 0.001f, l: 8, m: -9}",
            ),
            (
                "{a:0x1F,b:0XFFub,c:0b101,d:0b,e:0B1s,f:0xFFb,g:0,h:-0}",
                "{a: 31, b: -1b, c: 5, d: 0b, e: 1s, f: 4091, g: 0, h: 0}",
            ),
            ("{a:200ub,b:65535us,c:4294967295ui,d:0xFFFFFFFF,e:-128sb}", "{a: -56b, b: -1s, c: -1, d: -1, e: -128b}"),
            ("{a:18446744073709551615ul,b:-9223372036854775808l}", "{a: -1L, b: -9223372036854775808L}"),
            ("{a:1_000,b:1_0.5_0e1_0}", "{a: 1000, b: 105000000000.0d}"),
            ("{ a : - 5 , b : 1 . 5 f , c : 7 b , d : [ I ; 1 , 2 ] , }", "{a: -5, b: 1.5f, c: 7b, d: [I; 1, 2]}"),
            (
                "{a:[B;1,2b,-1],b:[I;1b,2s,3],c:[L;1,2b,3i,4l,],d:[I;],h:[I;0xFFub]}",
                "{a: [B; 1, 2, -1], b: [I; 1, 2, 3], c: [L; 1, 2, 3, 4], d: [I;], h: [I; -1]}",
            ),
            (r#"{e:[],f:[1,2b,"x",{}],g:[B]}"#, r#"{e: [], f: [1, 2b, "x", {}], g: ["B"]}"#),
            (
                r#"{a:"\n\t\s\x41\u00e9\U0001F600\ud83d\ude00\'\"\\\b\f\r",b:"\ n",c:'x"y\'',d:"it's"}"#,
                r#"{a: "\n\t A\u00e9\ud83d\ude00\ud83d\ude00'\"\\\u0008\u000c\r", b: "\n", c: "x\"y'", d: "it's"}"#,
            ),
            ("{a:\"raw\nline\",b:b-c.d+e}", r#"{a: "raw\nline", b: "b-c.d+e"}"#),
            (
                "{a:bool(2),b:bool(0.0),c:BOOL,e:TRUE,f:False,g:bool ( 0.5 , )}",
                r#"{a: 1b, b: 0b, c: "BOOL", e: 1b, f: 0b, g: 1b}"#,
            ),
            (
                r#"{a:uuid("00000001-0002-0003-0004-000000000005"),b:uuid('1-2-+3-4-5'),c:uuid('ffffffffff-2-3-4-5')}"#,
                "{a: [I; 1, 131075, 262144, 5], b: [I; 1, 131075, 262144, 5], c: [I; -1, 131075, 262144, 5]}",
            ),
            (r#"{"a b":1,'c':2,1d:3,-x:4}"#, r#"{"a b": 1, c: 2, "1d": 3, "-x": 4}"#),
            ("{a:1,b:3,a:2}\u{1c} \t", "{a: 2, b: 3}"),
        ] {
            assert_eq!(parse_nbt(written), Some(nbt(expected)), "{written}");
        }
    }

    #[test]
    fn malformed_textual_nbt_does_not_read() {
        #[rustfmt::skip]
        let values = [
            "200b", "0xFFsb", "-5ub", "01", "1_", "0_1", "1e999", "1e99f", "9f9", "5x", "-x", "-", ".", "1.5e", "",
            "1,,", "[I;1l]", "[B;300]", "[x;1]", "[,]", "[1 2]", "[1", r#""\q""#, r#""\u12""#, r#""\UFFFFFFFF""#,
            "minecraft:stone", "uuid('1-2-3-4')", "uuid(x)", r#"bool("x")"#, "bool()", "foo(1)", "true (",
        ];
        let fields = values.map(|value| format!("{{a:{value}}}"));
        let others = [r#"{"":1}"#, "{a 1}", "{,}", "{a:1}{b:2}", "{a:1}\u{a0}", "{a:1}\u{85}", ""];
        for written in fields.iter().map(String::as_str).chain(others) {
            assert_eq!(parse_nbt(written), None, "{written}");
        }
    }

    /// Ours, not the game's: a text cannot hold what no file can.
    #[test]
    fn textual_nbt_has_a_depth() {
        assert_eq!(Reader("[]").value(MAX_DEPTH), Some(Nbt::List(Vec::new())));
        assert_eq!(Reader("[]").value(MAX_DEPTH + 1), None);
    }

    #[test]
    fn particle_options_read_like_the_games() {
        let stone = r#"{block_state: {Name: "minecraft:stone"}}"#;
        for (name, written, expected) in [
            ("item", " stone{a:1}", Some("{item: {id: stone, Count: 1, tag: {a: 1}}}")),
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
            ("block", "  stone", Some(r#"{block_state: {Name: " stone"}}"#)),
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
