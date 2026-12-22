//! The three long tables the conversion rules of the oldest worlds (before 1.13) read: state
//! numbers and old block states to the new block states, items and their damage value to items,
//! item numbers to items.
//!
//! They are not written in the repository: `tools/extractor/datafix_tables` takes them out of the
//! player's installed game, into a file kept with the other prepared data. A file that is missing,
//! cut, or whose tables do not have the size they have in the game is refused as a whole: a rule
//! that guessed would write a wrong world, a world left as it is can be converted later.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use rc_proto::nbt::{self, Nbt};
use rc_proto::{Error, Reader, Result};

/// Last data version whose files meet a rule that reads the tables (steps 1451.1 to 1451.6). The
/// caller of the chain refuses a file of this version or older when [`tables`] gives nothing.
pub(crate) const NEEDED_UNTIL: i32 = 1451;

/// The extracted file, in the data cache: folder of the game version this crate converts to.
const FILE: [&str; 2] = ["26.3", "datafix_tables.nbt"];

/// State numbers: block number (0 to 255) * 16 + data (0 to 15).
const NUMBERS: usize = 4096;

/// An old block state, equal to another whatever the order of their properties.
type OldState = (String, Option<BTreeMap<String, String>>);

/// The tables of the installed game.
pub(crate) struct Tables {
    /// The new block states, one per entry of the game's table.
    states: Vec<Nbt>,
    /// The entry of each state number.
    entries: Vec<u16>,
    old_states: BTreeMap<OldState, u16>,
    /// Old block name to the state number of its default state.
    old_names: BTreeMap<String, i32>,
    /// Old item, then damage value, to the new item.
    items: BTreeMap<String, BTreeMap<i32, String>>,
    item_numbers: BTreeMap<i32, String>,
}

/// The tables, read on first use; `None` (and a line on the error output, once) when they
/// cannot be. That answer is kept until the program ends: ask only once the game's data is prepared.
pub(crate) fn tables() -> Option<&'static Tables> {
    static TABLES: OnceLock<Option<Tables>> = OnceLock::new();
    let read = || {
        let path = rc_data::cache_root().join(FILE[0]).join(FILE[1]);
        let bytes = std::fs::read(&path).map_err(|e| e.to_string());
        bytes
            .and_then(|b| Tables::read(&b).map_err(|e| e.to_string()))
            .inspect_err(|e| eprintln!("data from before 1.13 left as it is: {}: {e}", path.display()))
            .ok()
    };
    TABLES.get_or_init(read).as_ref()
}

impl Tables {
    /// Reads the extracted file.
    fn read(bytes: &[u8]) -> Result<Tables> {
        let Some((_, Nbt::Compound(mut fields))) = nbt::read_named(&mut Reader::new(bytes))? else {
            return Err(invalid("root of the conversion tables", 0));
        };
        let mut take = |name: &str| fields.iter().position(|(k, _)| k == name).map(|i| fields.swap_remove(i).1);
        let (
            Some(Nbt::List(states)),
            Some(Nbt::IntArray(numbers)),
            Some(Nbt::List(old_states)),
            Some(Nbt::IntArray(old_state_numbers)),
            Some(Nbt::Compound(old_names)),
            Some(Nbt::Compound(items)),
            Some(Nbt::Compound(item_numbers)),
        ) = (
            take("states"),
            take("numbers"),
            take("old_states"),
            take("old_state_numbers"),
            take("old_names"),
            take("items"),
            take("item_numbers"),
        )
        else {
            return Err(invalid("fields of the conversion tables", fields.len()));
        };

        let entry = |n: i32| u16::try_from(n).ok().filter(|&e| usize::from(e) < states.len());
        let entries: Option<Vec<u16>> = numbers.iter().map(|&n| entry(n)).collect();
        let entries = entries.filter(|e| e.len() == NUMBERS).ok_or_else(|| invalid("state numbers", numbers.len()))?;
        check("new block states", states.len(), 1695)?;
        check("new block states with a name", states.iter().filter(|s| old_state(s).is_some()).count(), 1695)?;
        check("numbers of the old block states", old_state_numbers.len(), old_states.len())?;

        // Two equal keys would leave one: the sizes are checked on what the rules will read.
        let old_states: BTreeMap<OldState, u16> = old_states
            .iter()
            .zip(old_state_numbers)
            .filter_map(|(state, n)| Some((old_state(state)?, *entries.get(usize::try_from(n).ok()?)?)))
            .collect();
        check("old block states", old_states.len(), 5485)?;
        let old_names: BTreeMap<String, i32> = old_names
            .into_iter()
            .filter_map(|(name, n)| match n {
                Nbt::Int(n @ 0..4096) => Some((name, n)),
                _ => None,
            })
            .collect();
        check("old block names", old_names.len(), 254)?;

        let mut by_damage: BTreeMap<String, BTreeMap<i32, String>> = BTreeMap::new();
        for (key, new) in items {
            if let Some((old, damage)) = key.rsplit_once('.')
                && let (Ok(damage), Nbt::String(new)) = (damage.parse::<i32>(), new)
            {
                by_damage.entry(old.to_owned()).or_default().insert(damage, new);
            }
        }
        check("old items with a damage value", by_damage.values().map(BTreeMap::len).sum(), 320)?;
        check("old items", by_damage.values().filter(|d| d.contains_key(&0)).count(), 85)?;
        let item_numbers: BTreeMap<i32, String> = item_numbers
            .into_iter()
            .filter_map(|(n, item)| match item {
                Nbt::String(item) => Some((n.parse::<i32>().ok()?, item)),
                _ => None,
            })
            .collect();
        check("item numbers", item_numbers.len(), 315)?;

        Ok(Tables { states, entries, old_states, old_names, items: by_damage, item_numbers })
    }

    /// The entry of a state number; the one of number 0 (air) outside the table.
    ///
    /// Several numbers may share an entry and two entries may hold equal states: the palette of a
    /// converted chunk section has one element per entry met, not one per different state.
    pub(crate) fn entry(&self, number: i32) -> u16 {
        let n = usize::try_from(number).ok().filter(|&n| n < NUMBERS).unwrap_or(0);
        self.entries[n]
    }

    /// The entry of a block state written by a structure file before 1.13: exactly one of the
    /// listed states (same properties, all texts, no other field), `None` for anything else.
    pub(crate) fn entry_of_old_state(&self, state: &Nbt) -> Option<u16> {
        self.old_states.get(&old_state(state)?).copied()
    }

    /// The entry of an old block name (with its namespace), its default state.
    pub(crate) fn entry_of_old_name(&self, name: &str) -> Option<u16> {
        self.old_names.get(name).map(|&n| self.entry(n))
    }

    /// The new block state of an entry, `{Name, Properties?}`.
    pub(crate) fn state(&self, entry: u16) -> &Nbt {
        &self.states[usize::from(entry)]
    }

    /// The new block name of an entry.
    pub(crate) fn name(&self, entry: u16) -> &str {
        self.state(entry).get("Name").and_then(Nbt::as_str).unwrap_or_default()
    }

    /// The block number (0 to 255) of an old block name (with its namespace), 0 when unknown.
    pub(crate) fn block_number(&self, name: &str) -> i32 {
        self.old_names.get(name).map_or(0, |&n| n >> 4)
    }

    /// The new identifier of an old item (with its namespace) that had this damage value: the one
    /// of the value 0 when this value is not listed, `None` for an item that keeps its identifier.
    pub(crate) fn item(&self, old: &str, damage: i32) -> Option<&str> {
        let by_damage = self.items.get(old)?;
        by_damage.get(&damage).or_else(|| by_damage.get(&0)).map(String::as_str)
    }

    /// The old identifier of an item number, air when unknown.
    pub(crate) fn item_of_number(&self, number: i32) -> &str {
        self.item_numbers.get(&number).map_or("minecraft:air", String::as_str)
    }
}

fn invalid(what: &'static str, value: usize) -> Error {
    Error::InvalidValue { what, value: value as i64 }
}

/// A table of another size than the game's is not the game's.
fn check(what: &'static str, size: usize, expected: usize) -> Result<()> {
    if size == expected { Ok(()) } else { Err(invalid(what, size)) }
}

/// A block state as a key, `None` unless it holds nothing else than a name and texts.
fn old_state(state: &Nbt) -> Option<OldState> {
    let Nbt::Compound(fields) = state else { return None };
    let name = state.get("Name")?.as_str()?.to_owned();
    let properties: Option<BTreeMap<_, _>> = match state.get("Properties") {
        None => None,
        Some(Nbt::Compound(p)) => {
            Some(p.iter().map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect::<Option<_>>()?)
        }
        Some(_) => return None,
    };
    (fields.len() == 1 + usize::from(properties.is_some())).then_some((name, properties))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: impl Into<String>) -> Nbt {
        Nbt::String(s.into())
    }

    fn compound(fields: impl IntoIterator<Item = (String, Nbt)>) -> Nbt {
        Nbt::Compound(fields.into_iter().collect())
    }

    fn state(name: &str, properties: &[(&str, &str)]) -> Nbt {
        let mut fields = vec![("Name".to_owned(), text(name))];
        if !properties.is_empty() {
            let properties = properties.iter().map(|&(k, v)| (k.to_owned(), text(v)));
            fields.push(("Properties".to_owned(), compound(properties)));
        }
        Nbt::Compound(fields)
    }

    /// Invented tables of the game's sizes.
    fn invented() -> Vec<(String, Nbt)> {
        // The last old state has no properties, like air.
        let old = |i: i32| match i {
            5484 => state("minecraft:bare", &[]),
            _ => state(&format!("minecraft:old{}", i % 254), &[("a", i.to_string().as_str()), ("b", "x")]),
        };
        [
            ("states", Nbt::List((0..1695).map(|i| state(&format!("minecraft:new{i}"), &[])).collect())),
            ("numbers", Nbt::IntArray((0..4096).map(|n| n % 1695).collect())),
            ("old_states", Nbt::List((0..5485).map(old).collect())),
            ("old_state_numbers", Nbt::IntArray((0..5485).map(|i| i % 4096).collect())),
            ("old_names", compound((0..254).map(|b| (format!("minecraft:old{b}"), Nbt::Int(b * 16 + 1))))),
            // 85 items, the damage values 0 to 2 each, and 3 for 65 of them.
            (
                "items",
                compound((0..320).map(|i| (format!("minecraft:item{}.{}", i % 85, i / 85), text(format!("new{i}"))))),
            ),
            ("item_numbers", compound((1..=315).map(|n| (n.to_string(), text(format!("minecraft:item{n}")))))),
        ]
        .map(|(name, table)| (name.to_owned(), table))
        .into()
    }

    fn encode(fields: Vec<(String, Nbt)>) -> Vec<u8> {
        let mut bytes = Vec::new();
        nbt::write_named(&mut bytes, "", &Nbt::Compound(fields));
        bytes
    }

    #[test]
    fn lookups_fall_back_like_the_game() {
        let t = Tables::read(&encode(invented())).expect("tables of the right sizes");
        assert_eq!((t.entry(17), t.entry(1700)), (17, 5));
        // Outside the table: the entry of number 0.
        assert_eq!((t.entry(-1), t.entry(4096), t.entry(i32::MIN)), (0, 0, 0));
        assert_eq!((t.name(17), t.state(17)), ("minecraft:new17", &state("minecraft:new17", &[])));

        assert_eq!(t.entry_of_old_name("minecraft:old2"), Some(33));
        assert_eq!((t.entry_of_old_name("old2"), t.entry_of_old_name("mymod:ore")), (None, None));
        assert_eq!((t.block_number("minecraft:old2"), t.block_number("mymod:ore")), (2, 0));

        assert_eq!(t.item("minecraft:item3", 2), Some("new173"));
        assert_eq!((t.item("minecraft:item3", 99), t.item("minecraft:item3", -1)), (Some("new3"), Some("new3")));
        assert_eq!(t.item("minecraft:stick", 0), None);
        assert_eq!((t.item_of_number(315), t.item_of_number(316)), ("minecraft:item315", "minecraft:air"));
    }

    #[test]
    fn an_old_state_is_found_only_when_equal() {
        let t = Tables::read(&encode(invented())).expect("tables of the right sizes");
        let name = "minecraft:old2";
        assert_eq!(t.entry_of_old_state(&state(name, &[("a", "256"), ("b", "x")])), Some(256));
        assert_eq!(t.entry_of_old_state(&state(name, &[("b", "x"), ("a", "256")])), Some(256), "another order");
        assert_eq!(t.entry_of_old_state(&state("minecraft:bare", &[])), Some(1388), "no properties");

        let with = |name: &str, field: &str, value: Nbt| {
            let Nbt::Compound(mut fields) = state(name, &[]) else { unreachable!() };
            fields.push((field.to_owned(), value));
            Nbt::Compound(fields)
        };
        let number = compound([("a".to_owned(), Nbt::Int(256)), ("b".to_owned(), text("x"))]);
        let Nbt::Compound(mut extra) = state(name, &[("a", "256"), ("b", "x")]) else { unreachable!() };
        extra.push(("more".to_owned(), Nbt::Byte(1)));
        for unknown in [
            state(name, &[]),
            state(name, &[("a", "256")]),
            state(name, &[("a", "256"), ("b", "x"), ("c", "y")]),
            state("old2", &[("a", "256"), ("b", "x")]),
            // Empty properties are not absent ones.
            with("minecraft:bare", "Properties", Nbt::Compound(Vec::new())),
            with(name, "Properties", Nbt::Compound(Vec::new())),
            with(name, "Properties", number),
            with(name, "Properties", text("a=256,b=x")),
            Nbt::Compound(extra),
            Nbt::Compound(Vec::new()),
            Nbt::Int(256),
        ] {
            assert_eq!(t.entry_of_old_state(&unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn tables_of_another_size_are_refused() {
        for i in 0..invented().len() {
            let mut fields = invented();
            let name = fields[i].0.clone();
            match &mut fields[i].1 {
                Nbt::List(l) => l.truncate(l.len() - 1),
                Nbt::IntArray(a) => a.truncate(a.len() - 1),
                Nbt::Compound(c) => c.truncate(c.len() - 1),
                other => panic!("{name}: {other:?}"),
            }
            assert!(Tables::read(&encode(fields)).is_err(), "{name} one entry short");
            let mut fields = invented();
            fields.remove(i);
            assert!(Tables::read(&encode(fields)).is_err(), "{name} missing");
        }

        // The right count of lines, but not of different ones.
        let mut fields = invented();
        let Nbt::List(old) = &mut fields[2].1 else { panic!("old states") };
        old[1] = old[0].clone();
        assert!(Tables::read(&encode(fields)).is_err(), "the same old state twice");
        // A number leading to an entry that does not exist.
        let mut fields = invented();
        fields[1].1 = Nbt::IntArray((0..4096).map(|n| n % 1696).collect());
        assert!(Tables::read(&encode(fields)).is_err(), "entry out of the table");

        let whole = encode(invented());
        assert!(Tables::read(&whole[..whole.len() - 1]).is_err(), "cut file");
        assert!(Tables::read(&[]).is_err() && Tables::read(&[0]).is_err(), "empty file");
    }

    /// Entries of the installed game's tables that the rules rely on or that surprise.
    #[test]
    fn tables_of_the_installed_game() {
        let Some(t) = tables() else {
            let required = rc_data::env_str!("RUSTCRAFT_OPT_REQUIRE") == Some("1");
            assert!(!required, "missing data: tables of the oldest worlds (RUSTCRAFT_OPT_REQUIRE=1)");
            eprintln!("missing data: tables of the oldest worlds, test skipped");
            return;
        };
        let number = |block: i32, data: i32| t.entry(block * 16 + data);
        // Without an entry of its own, a number has the very entry of its block's lowest data value,
        // which is not always 0 (a wall torch for a torch of data 0), or air's.
        assert_eq!(number(26, 4), number(26, 0));
        assert_eq!(number(50, 0), number(50, 1));
        assert_eq!(number(177, 0), number(177, 2));
        assert_eq!((number(253, 0), number(254, 15)), (0, 0));
        assert_eq!(t.name(0), "minecraft:air");
        // Equal states, separate entries.
        assert_eq!(t.state(number(140, 0)), t.state(number(140, 1)));
        assert_ne!(number(140, 0), number(140, 1));
        assert_eq!(*t.state(number(25, 0)), state("minecraft:note_block", &[]));
        assert_eq!(t.name(number(144, 1)), "%%FILTER_ME%%");

        let granite = state("minecraft:stone", &[("variant", "granite")]);
        assert_eq!(t.entry_of_old_state(&granite), Some(number(1, 1)));
        assert_eq!(t.name(number(1, 1)), "minecraft:granite");
        assert_eq!(t.entry_of_old_state(&state("minecraft:stone", &[])), None);
        let new_name = |old: &str| t.entry_of_old_name(old).map(|e| t.name(e));
        assert_eq!(new_name("minecraft:leaves"), Some("minecraft:oak_leaves"));
        assert_eq!(new_name("minecraft:lit_furnace"), Some("minecraft:furnace"));
        assert_eq!(new_name("minecraft:oak_leaves"), None);
        assert_eq!(t.block_number("minecraft:structure_block"), 255);

        assert_eq!(t.item("minecraft:wool", 14), Some("minecraft:red_wool"));
        assert_eq!(t.item("minecraft:wool", 16), Some("minecraft:white_wool"));
        assert_eq!(t.item("minecraft:tallgrass", 0), Some("minecraft:dead_bush"));
        assert_eq!(t.item("minecraft:stone", 0), Some("minecraft:stone"));
        assert_eq!(t.item("minecraft:diamond_sword", 0), None);
        assert_eq!(t.item_of_number(350), "minecraft:cooked_fished");
        assert_eq!(t.item_of_number(25), "minecraft:noteblock");
        assert_eq!(t.item_of_number(26), "minecraft:air");
    }
}
