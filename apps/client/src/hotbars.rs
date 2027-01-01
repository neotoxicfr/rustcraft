//! Saved hotbars (`docs/specs/creative-inventory.md` § 8): `hotbar.nbt` file of the game folder,
//! uncompressed NBT, stacks in persistent form (`{id, count, components}`), converted when it is read
//! if an older version wrote it.
//!
//! Every component is written in the form the game saves, whose names outlive the numbers of the
//! network (`rc_commands::component_net`). The Rustcraft of 26.3 kept some of them as network bytes:
//! [`numbers_26_3`] reads them.
//!
//! The items of the texts and of the server dialogs come in the same form ([`shown_stack`]).

use std::path::PathBuf;

use rc_commands::component_net::{self, RegistryIds};
use rc_commands::component_value;
use rc_data::VersionData;
use rc_data::game::DATA_VERSION;
use rc_datafix::FileKind;
use rc_packets::item::ItemStack;
use rc_proto::Reader;
use rc_proto::nbt::Nbt;

mod numbers_26_3;

/// Start of the key of a component kept as network bytes by the Rustcraft of 26.3.
const SAVED_AS_NETWORK: &str = "rustcraft:network/";
const ITEM: &str = "minecraft:item";
const COMPONENT: &str = "minecraft:data_component_type";

pub type Row = [Option<ItemStack>; 9];

/// Names and numbers of the registry entries, for the conversion of the stacks.
pub struct Names<'a> {
    data: &'a VersionData,
    /// Registries received from the server; the version data number the others.
    received: &'a crate::creative::Received,
    /// Ids in the built-in registries found through their name index
    /// (`RUSTCRAFT_OPT_INDEXED_NAME_LOOKUPS`), otherwise by a walk over the names.
    indexed: bool,
}

impl<'a> Names<'a> {
    /// The names the version data and the received registries give.
    pub fn of(data: &'a VersionData, received: &'a crate::creative::Received, indexed: bool) -> Names<'a> {
        Names { data, received, indexed }
    }

    fn entries(&self, registry: &str) -> &'a [String] {
        match self.received.names(registry) {
            [] => self.data.registry(registry).map_or(&[], |r| &r.entries),
            received => received,
        }
    }
}

impl RegistryIds for Names<'_> {
    fn id(&self, registry: &str, name: &str) -> Option<i32> {
        let id = match self.data.registry(registry) {
            Some(r) if self.indexed && self.received.names(registry).is_empty() => r.id(name).map(|i| i as usize),
            _ => self.entries(registry).iter().position(|n| n == name),
        };
        id.map(|i| i as i32)
    }

    fn name(&self, registry: &str, id: i32) -> Option<&str> {
        self.entries(registry).get(usize::try_from(id).ok()?).map(String::as_str)
    }
}

/// Stack → persistent compound (`{}` if empty). A component the game never saves is left out.
pub fn stack_to_nbt(s: Option<&ItemStack>, n: &Names<'_>) -> Nbt {
    let named = s.filter(|s| s.count > 0).and_then(|s| Some((s, n.name(ITEM, s.item)?)));
    let Some((s, id)) = named else { return Nbt::Compound(Vec::new()) };
    let name = |ty: &u16| n.name(COMPONENT, i32::from(*ty));
    let added = s.added.iter().filter_map(|(ty, b)| {
        let name = name(ty)?;
        Some((name.to_owned(), component_net::decode(name, b, n)?))
    });
    let removed = s.removed.iter().filter_map(|ty| Some((format!("!{}", name(ty)?), Nbt::Compound(Vec::new()))));
    let components = component_value::patch(&Nbt::Compound(added.chain(removed).collect()), None).value;
    let mut out = vec![("id".to_owned(), Nbt::String(id.to_owned())), ("count".to_owned(), Nbt::Int(s.count))];
    out.extend(
        components
            .filter(|c| !matches!(c, Nbt::Compound(c) if c.is_empty()))
            .map(|c| ("components".to_owned(), c)),
    );
    Nbt::Compound(out)
}

/// Persistent compound → stack; empty, or of an unknown item: `None`. A quantity that is not one counts
/// as absent, like in the game.
pub fn stack_from_nbt(v: &Nbt, n: &Names<'_>) -> Option<ItemStack> {
    let count = v.get("count").and_then(Nbt::as_i64).filter(|c| (1..=99).contains(c)).unwrap_or(1);
    shown_stack(v.get("id")?.as_str()?, count as i32, v.get("components"), n)
}

/// Stack in persistent form, as a text or a server dialog shows it. A component that cannot be read is
/// missing from it, like in the game; `None`: unknown item, no item.
pub fn shown_stack(id: &str, count: i32, components: Option<&Nbt>, n: &Names<'_>) -> Option<ItemStack> {
    let item = rc_data::ids::with_full_id(id, |id| n.id(ITEM, id))?;
    if count <= 0 {
        return None;
    }
    let patch = components.and_then(|c| component_value::patch(c, None).value);
    let (added, removed) = component_net::encode_patch(patch.as_ref(), n);
    Some(ItemStack {
        item,
        count,
        added: added.into_iter().map(|(ty, b)| (ty as u16, b.into_boxed_slice())).collect(),
        removed: removed.into_iter().map(|ty| ty as u16).collect(),
    })
}

/// The components of every stack of the rows of `file`.
fn for_each_components(file: &mut Nbt, mut f: impl FnMut(&mut Vec<(String, Nbt)>)) {
    let Nbt::Compound(rows) = file else { return };
    for (_, row) in rows {
        let Nbt::List(stacks) = row else { continue };
        for stack in stacks {
            let Nbt::Compound(fields) = stack else { continue };
            for (key, value) in fields {
                if let ("components", Nbt::Compound(components)) = (key.as_str(), value) {
                    f(components);
                }
            }
        }
    }
}

/// The saved rows as the current version writes them, and whether the file held anything else, which a save
/// would lose: rows that cannot be read or converted, a component left out.
fn read_file(path: &std::path::Path, names: &Names<'_>) -> (Nbt, bool) {
    let none = || Nbt::Compound(Vec::new());
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => return (none(), e.kind() != std::io::ErrorKind::NotFound),
    };
    let Ok(Some((_, mut file))) = rc_proto::nbt::read_named(&mut Reader::new(&bytes)) else { return (none(), true) };
    let mut left_out = rc_datafix::data_version(&file, FileKind::Hotbar) == numbers_26_3::DATA_VERSION
        && numbers_26_3::to_saved_form(&mut file, names);
    // Numbers of a version that is not known: another item could come out of them.
    for_each_components(&mut file, |components| {
        let all = components.len();
        components.retain(|(key, _)| !key.starts_with(SAVED_AS_NETWORK));
        left_out |= components.len() < all;
    });
    let outcome = rc_datafix::upgrade(FileKind::Hotbar, &mut file, &rc_datafix::Context::default());
    if outcome.readable() { (file, left_out) } else { (none(), true) }
}

/// What the rows of the hotbars tab read besides the saved file and the version data, which never
/// change during a session.
pub struct HotbarSources<'a> {
    pub data: &'a VersionData,
    pub received: &'a crate::creative::Received,
    /// The bound keys named on the paper of an empty row.
    pub options: &'a crate::options::Options,
    /// Language of the key names; `None` without a renderer (raw key names then).
    pub language: Option<&'a rc_text::Lang>,
    /// `RUSTCRAFT_OPT_INDEXED_NAME_LOOKUPS`.
    pub indexed: bool,
}

/// What the rows of the hotbars tab were made from besides the saved file, compared whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabRowsInputs {
    /// Generation of the registries received from the server: the names of the saved stacks.
    received_registries: u64,
    /// Revision of the settings: the keys named on the paper of an empty row.
    settings: u64,
    /// Identity of the language of the key names, `None` without a renderer.
    language: Option<u64>,
}

impl HotbarSources<'_> {
    pub fn names(&self) -> Names<'_> {
        Names::of(self.data, self.received, self.indexed)
    }

    /// Name of the key bound to `option` (`key.hotbar.1`…), translated when there is a renderer.
    pub fn key_text(&self, option: &str) -> String {
        let name = self.options.s(&format!("key_{option}")).to_owned();
        match self.language {
            Some(lang) => crate::options::key_label(lang, &name),
            None => name,
        }
    }

    /// "Creative slot lock" paper named `inventory.hotbarInfo`, shown in an empty row `r` (§ 3.4).
    pub fn locked_paper(&self, r: usize) -> Option<ItemStack> {
        let id = |n: &str| crate::stack::component_type_id(self.data, n);
        let names = self.data.items().map_or(&[][..], |items| &items.entries);
        let item = crate::item_ids::item_id(self.data, names, "minecraft:paper", self.indexed)?;
        let name = Nbt::Compound(vec![
            ("translate".into(), Nbt::String("inventory.hotbarInfo".into())),
            (
                "with".into(),
                Nbt::List(vec![
                    Nbt::String(self.key_text("key.saveToolbarActivator")),
                    Nbt::String(self.key_text(&format!("key.hotbar.{}", r + 1))),
                ]),
            ),
        ]);
        let mut b = Vec::new();
        rc_proto::nbt::write(&mut b, Some(&name));
        Some(ItemStack {
            item,
            count: 1,
            added: vec![
                (id("minecraft:creative_slot_lock")?, Vec::new().into_boxed_slice()),
                (id("minecraft:custom_name")?, b.into_boxed_slice()),
            ],
            removed: Vec::new(),
        })
    }

    fn rows_inputs(&self) -> TabRowsInputs {
        TabRowsInputs {
            received_registries: self.received.generation,
            settings: self.options.revision(),
            language: self.language.map(|lang| lang.generation),
        }
    }
}

/// `RUSTCRAFT_OPT_HOTBAR_ROWS_ON_DEMAND` (on; `=0`: the rows of the hotbars tab made again at every
/// tick of the open creative screen and at every call, old path).
pub fn rows_on_demand() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_HOTBAR_ROWS_ON_DEMAND")
}

/// Saved hotbars, read lazily on first access.
#[derive(Default)]
pub struct Hotbars {
    raw: Option<Nbt>,
    /// The file read and written: `hotbar.nbt` of the game folder unless a test gives its own.
    file: Option<PathBuf>,
    /// The rows do not hold all of the file: it is kept beside the one a save writes.
    unconverted: bool,
    /// Rows of the hotbars tab and what they were made from; forgotten when a row is saved.
    tab_rows: Option<(TabRowsInputs, Vec<Option<ItemStack>>)>,
    /// Times [`Self::kept_tab_rows`] made the rows (proofs).
    #[cfg(test)]
    tab_rows_made: usize,
}

impl Hotbars {
    /// Hotbars saved in `file` instead of the game folder's.
    #[cfg(test)]
    pub fn at(file: PathBuf) -> Hotbars {
        Hotbars { file: Some(file), ..Hotbars::default() }
    }

    fn path(&self) -> PathBuf {
        self.file.clone().unwrap_or_else(|| crate::servers::game_dir().join("hotbar.nbt"))
    }

    fn raw(&mut self, names: &Names<'_>) -> &Nbt {
        if self.raw.is_none() {
            let (rows, unconverted) = read_file(&self.path(), names);
            if unconverted {
                eprintln!("hotbar.nbt not read in full");
            }
            self.unconverted = unconverted;
            self.raw = Some(rows);
        }
        self.raw.as_ref().expect("just read")
    }

    /// Contents of the hotbars tab: 9 rows of 9, each saved row or the locked paper of an empty
    /// one (§ 3.4), made now.
    pub fn make_tab_rows(&mut self, sources: &HotbarSources<'_>) -> Vec<Option<ItemStack>> {
        let mut out = Vec::with_capacity(81);
        let names = sources.names();
        for r in 0..9 {
            if self.is_empty(r, &names) {
                let mut row = vec![None; 9];
                row[r] = sources.locked_paper(r);
                out.extend(row);
            } else {
                out.extend(self.row(r, &names));
            }
        }
        out
    }

    /// [`Self::make_tab_rows`], made again only when what they read changed or a row was saved.
    pub fn kept_tab_rows(&mut self, sources: &HotbarSources<'_>) -> &[Option<ItemStack>] {
        let inputs = sources.rows_inputs();
        if self.tab_rows.as_ref().is_none_or(|(made_from, _)| *made_from != inputs) {
            let rows = self.make_tab_rows(sources);
            self.tab_rows = Some((inputs, rows));
            #[cfg(test)]
            {
                self.tab_rows_made += 1;
            }
        }
        self.tab_rows.as_ref().map_or(&[], |(_, rows)| rows)
    }

    /// Hotbar `i` (0..9) decoded; list of size ≠ 9: empty hotbar.
    pub fn row(&mut self, i: usize, n: &Names<'_>) -> Row {
        let mut out: Row = Default::default();
        if let Some(Nbt::List(l)) = self.raw(n).get(&i.to_string())
            && l.len() == 9
        {
            for (o, x) in out.iter_mut().zip(l) {
                *o = stack_from_nbt(x, n);
            }
        }
        out
    }

    /// Empty hotbar: 9 empty compounds (or absent).
    pub fn is_empty(&mut self, i: usize, n: &Names<'_>) -> bool {
        match self.raw(n).get(&i.to_string()) {
            Some(Nbt::List(l)) if l.len() == 9 => l.iter().all(|x| matches!(x, Nbt::Compound(m) if m.is_empty())),
            _ => true,
        }
    }

    /// Saving of hotbar `i` then rewriting of the file.
    pub fn save(&mut self, i: usize, row: &[Option<ItemStack>], n: &Names<'_>) -> std::io::Result<()> {
        let list = Nbt::List(row.iter().map(|s| stack_to_nbt(s.as_ref(), n)).collect());
        self.raw(n);
        self.tab_rows = None;
        let Some(Nbt::Compound(m)) = &mut self.raw else { return Ok(()) };
        m.retain(|(k, _)| k != "DataVersion" && *k != i.to_string());
        m.insert(0, ("DataVersion".into(), Nbt::Int(DATA_VERSION)));
        m.push((i.to_string(), list));
        let mut w = Vec::new();
        rc_proto::nbt::write_named(&mut w, "", self.raw.as_ref().expect("read"));
        let p = self.path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        // Written in full beside the file, then put in its place: a write cut short (full disk)
        // keeps the rows saved before.
        let beside = next_to(&p, ".tmp");
        let written = std::fs::File::create(&beside).and_then(|mut f| {
            std::io::Write::write_all(&mut f, &w)?;
            f.sync_all()
        });
        // A copy, so that the file stays where it is if the new one cannot be placed; never over an
        // earlier one.
        let keep_unconverted = || {
            if !self.unconverted {
                return Ok(());
            }
            let mut kept = next_to(&p, ".unconverted");
            for n in 2.. {
                if !kept.exists() {
                    break;
                }
                kept = next_to(&p, &format!(".unconverted{n}"));
            }
            std::fs::copy(&p, &kept).map(drop).inspect_err(|_| {
                let _ = std::fs::remove_file(&kept);
            })
        };
        let placed = written.and_then(|()| keep_unconverted()).and_then(|()| std::fs::rename(&beside, &p));
        self.unconverted &= placed.is_err();
        placed.inspect_err(|_| {
            let _ = std::fs::remove_file(&beside);
        })
    }
}

/// `file` with `suffix` after its name.
fn next_to(file: &std::path::Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
#[path = "tests_ecarts_m30/hotbars.rs"]
mod tests_ecarts_m30;

#[cfg(test)]
mod tests {
    use super::*;

    mod old_files;

    /// Every kind of component comes back from its saved form with its bytes: those that were kept as
    /// network bytes too, now written like the game's.
    #[test]
    fn components_round_trip() {
        let Some(world) = TabRowsWorld::new() else { return };
        for indexed in [false, true] {
            let n = Names::of(&world.data, &world.received, indexed);
            let book = world.stack("minecraft:enchanted_book", Some(("minecraft:stored_enchantments", vec![1, 0, 5])));
            let nbt = stack_to_nbt(book.as_ref(), &n);
            assert_eq!(
                nbt.get("components")
                    .and_then(|c| c.get("minecraft:stored_enchantments"))
                    .and_then(|e| e.get("minecraft:sharpness")),
                Some(&Nbt::Int(5))
            );
            assert_eq!(stack_from_nbt(&nbt, &n), book);
            // A shulker box whose second slot holds 3 diamonds.
            let mut held = vec![2, 0, 1];
            rc_proto::varint::write_varint(&mut held, world.item("minecraft:diamond"));
            held.extend([3, 0, 0]);
            let full = world.stack("minecraft:shulker_box", Some(("minecraft:container", held)));
            let nbt = stack_to_nbt(full.as_ref(), &n);
            let slot = nbt.get("components").and_then(|c| c.get("minecraft:container")).expect("saved form");
            let Nbt::List(slots) = slot else { panic!("{slot:?}") };
            assert_eq!(slots.len(), 1);
            assert_eq!(slots[0].get("slot"), Some(&Nbt::Int(1)));
            let item = slots[0].get("item").expect("item");
            assert_eq!((item.get("id").and_then(Nbt::as_str), item.get("count")), (Some("minecraft:diamond"), Some(&Nbt::Int(3))));
            assert_eq!(stack_from_nbt(&nbt, &n), full);
            assert_eq!(stack_to_nbt(None, &n), Nbt::Compound(vec![]));
            // A flight of 200 is saved as the byte -56 and sent as 200.
            let rocket = world.stack("minecraft:firework_rocket", Some(("minecraft:fireworks", vec![0xC8, 1, 0])));
            let nbt = stack_to_nbt(rocket.as_ref(), &n);
            let flight = nbt.get("components").and_then(|c| c.get("minecraft:fireworks")?.get("flight_duration"));
            assert_eq!(flight, Some(&Nbt::Byte(-56)));
            assert_eq!(stack_from_nbt(&nbt, &n), rocket);
        }
    }

    /// A save that cannot write its new contents leaves the file saved before whole (the new
    /// contents go beside it first), and a save that succeeds leaves nothing beside it.
    #[test]
    fn failed_save_keeps_the_previous_file() {
        let items = rc_data::Registry::new(ITEM, vec!["minecraft:air".into(), "minecraft:stone".into()]);
        let data = VersionData { registries: vec![items], ..VersionData::default() };
        let received = crate::creative::Received::default();
        let n = Names::of(&data, &received, false);
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-hotbar-save-{}", std::process::id())));
        let file = dir.join("hotbar.nbt");
        let mut row = vec![None; 9];
        row[0] = Some(ItemStack { item: 1, count: 3, added: Vec::new(), removed: Vec::new() });
        let mut hotbars = Hotbars::at(file.clone());
        hotbars.save(0, &row, &n).expect("first save");
        let saved = std::fs::read(&file).expect("hotbar.nbt written");
        assert_eq!(std::fs::read_dir(&dir).expect("test folder").count(), 1, "only hotbar.nbt");
        // The place of the new contents taken (as a full disk would refuse them): the save
        // fails, the rows saved before stay.
        std::fs::create_dir(next_to(&file, ".tmp")).expect("blocking folder");
        assert!(hotbars.save(1, &row, &n).is_err());
        assert_eq!(std::fs::read(&file).expect("hotbar.nbt kept"), saved);
    }

    /// The game's data, the received registries and the settings of the hotbars tab proofs.
    struct TabRowsWorld {
        data: VersionData,
        received: crate::creative::Received,
        options: crate::options::Options,
        english: rc_text::Lang,
        french: rc_text::Lang,
    }

    impl TabRowsWorld {
        fn new() -> Option<TabRowsWorld> {
            let data = rc_testdata::version_data()?;
            let mut options = crate::options::Options::default();
            // A mouse button: its name is translated, unlike a letter key.
            options.set("key_key.saveToolbarActivator", crate::options::Val::S("key.mouse.left".into()));
            let english = br#"{"key.mouse.left": "Left Button"}"#;
            let french = r#"{"key.mouse.left": "Bouton gauche"}"#;
            let mut world = TabRowsWorld {
                data,
                received: crate::creative::Received::default(),
                options,
                english: rc_text::Lang::load(english, None, None),
                french: rc_text::Lang::load(english, Some(french.as_bytes()), None),
            };
            world.enchantments(&["minecraft:sharpness", "minecraft:unbreaking"]);
            Some(world)
        }

        fn enchantments(&mut self, names: &[&str]) {
            let entries: Vec<(String, Option<Nbt>)> = names.iter().map(|n| ((*n).to_owned(), None)).collect();
            self.received.registry("minecraft:enchantment", &entries);
        }

        fn sources<'a>(&'a self, language: Option<&'a rc_text::Lang>, indexed: bool) -> HotbarSources<'a> {
            HotbarSources { data: &self.data, received: &self.received, options: &self.options, language, indexed }
        }

        fn item(&self, name: &str) -> i32 {
            self.data.registry_id(ITEM, name).expect("item") as i32
        }

        fn stack(&self, item: &str, component: Option<(&str, Vec<u8>)>) -> Option<ItemStack> {
            let item = self.item(item);
            let added = component
                .map(|(name, bytes)| {
                    (crate::stack::component_type_id(&self.data, name).expect("component"), bytes.into_boxed_slice())
                })
                .into_iter()
                .collect();
            Some(ItemStack { item, count: 1, added, removed: Vec::new() })
        }

        /// A row holding a stone, a sharpness III book and a stack of 5 arrows.
        fn row(&self) -> Vec<Option<ItemStack>> {
            let mut row = vec![None; 9];
            row[0] = self.stack("minecraft:stone", None);
            row[4] = self.stack("minecraft:enchanted_book", Some(("minecraft:stored_enchantments", vec![1, 0, 3])));
            row[8] = self.stack("minecraft:arrow", None).map(|s| ItemStack { count: 5, ..s });
            row
        }

        /// Hotbars saved in a test folder of their own, rows `saved` filled.
        fn hotbars(&self, folder: &str, saved: &[usize]) -> Hotbars {
            let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("{folder}-{}", std::process::id())));
            let mut hotbars = Hotbars::at(dir.join("hotbar.nbt"));
            let names = Names::of(&self.data, &self.received, true);
            for &r in saved {
                hotbars.save(r, &self.row(), &names).expect("hotbar.nbt written");
            }
            hotbars
        }
    }

    /// The kept rows of the hotbars tab are the rows made at every tick, over 100 ticks during
    /// which a renderer appears, the language changes, a key is bound again, a row is saved, the
    /// server sends other enchantments and the renderer goes; each change shows in the rows, and
    /// the rows are made again at these changes only.
    #[test]
    fn kept_tab_rows_are_the_rows_made_at_every_tick() {
        let Some(mut world) = TabRowsWorld::new() else { return };
        for indexed in [false, true] {
            let mut hotbars = world.hotbars("rc-hotbar-tab-rows", &[0, 4, 8]);
            let (mut changes, mut previous_rows) = (0, Vec::new());
            for tick in 0..100 {
                match tick {
                    40 => {
                        world.options.set("key_key.hotbar.4", crate::options::Val::S("key.keyboard.z".into()));
                    }
                    55 => {
                        let names = Names::of(&world.data, &world.received, indexed);
                        hotbars.save(2, &world.row(), &names).expect("hotbar.nbt written");
                    }
                    75 => world.enchantments(&["minecraft:unbreaking", "minecraft:sharpness"]),
                    _ => {}
                }
                let language = match tick {
                    10..25 | 70..85 => Some(&world.english),
                    25..70 => Some(&world.french),
                    _ => None,
                };
                let sources = world.sources(language, indexed);
                let kept = hotbars.kept_tab_rows(&sources).to_vec();
                let made = hotbars.make_tab_rows(&sources);
                assert_eq!(kept, made, "tick {tick}, indexed {indexed}");
                assert_eq!(made.len(), 81);
                changes += usize::from(tick > 0 && made != previous_rows);
                previous_rows = made;
            }
            let makes = hotbars.tab_rows_made;
            // Renderer at 10, French at 25, key at 40, saved row at 55, English at 70, registries
            // at 75, no renderer at 85.
            assert_eq!(changes, 7, "indexed {indexed}: every change shows in the rows");
            assert_eq!(makes, 8, "indexed {indexed}: rows made at the start and at each change only");
            world.enchantments(&["minecraft:sharpness", "minecraft:unbreaking"]);
            world.options.set("key_key.hotbar.4", crate::options::Val::S("key.keyboard.4".into()));
        }
    }

    /// Micro-bench (ignored): `cargo test --release -p rc-app bench_hotbar_tab_rows -- --ignored
    /// --nocapture`. Rows of the hotbars tab made at every tick against kept, with 0, 1 and 9 saved
    /// rows.
    #[test]
    #[ignore = "micro-bench"]
    fn bench_hotbar_tab_rows() {
        let Some(world) = TabRowsWorld::new() else { return };
        let sources = world.sources(Some(&world.english), true);
        let walk = world.sources(Some(&world.english), false);
        for saved in [0, 1, 9] {
            let mut hotbars = world.hotbars("rc-hotbar-tab-rows-bench", &(0..saved).collect::<Vec<_>>());
            let time = |f: &mut dyn FnMut()| {
                let n = 2_000;
                (0..5)
                    .map(|_| {
                        let start = std::time::Instant::now();
                        for _ in 0..n {
                            f();
                        }
                        start.elapsed().as_nanos() as f64 / f64::from(n)
                    })
                    .fold(f64::MAX, f64::min)
            };
            let made_walk = time(&mut || drop(std::hint::black_box(hotbars.make_tab_rows(&walk))));
            let made = time(&mut || drop(std::hint::black_box(hotbars.make_tab_rows(&sources))));
            let kept = time(&mut || {
                std::hint::black_box(hotbars.kept_tab_rows(&sources).len());
            });
            println!("{saved} saved rows: made (walks) {made_walk:>9.0} ns, made (indexes) {made:>9.0} ns, kept {kept:>6.1} ns");
        }
    }
}
