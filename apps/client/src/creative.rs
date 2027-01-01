//! Creative inventory, data: lists of the "category" tabs and of the search
//! (`docs/specs/creative-inventory.md` § 3–4), built from the sequences extracted from the jar
//! (`rc_data::CreativeData`) and from the dynamic registries received from the server.

use std::hash::BuildHasher;

use hashbrown::{DefaultHashBuilder, HashMap, HashTable};

use rc_data::{CreativeEntry, CreativeKind, CreativeStack, VersionData};
use rc_proto::varint::write_varint;
use rc_packets::item::ItemStack;

/// Dynamic registries and tags received from the server, useful for the lists.
#[derive(Default)]
pub struct Received {
    /// Painting variants (id order): names, and the size read from the received registry.
    painting_names: Vec<String>,
    painting_sizes: Vec<Option<(i32, i32)>>,
    instruments: Vec<String>,
    /// Enchantments (id order): names, and the max level read from the received registry.
    enchantment_names: Vec<String>,
    enchantment_max_levels: Vec<Option<i32>>,
    banner_patterns: Vec<String>,
    /// Trim materials (id order).
    pub trim_materials: Vec<String>,
    trim_patterns: Vec<String>,
    songs: Vec<String>,
    /// Entries of the other registries (id order), read in the components of the stacks only.
    others: HashMap<String, Vec<String>>,
    /// Tags per registry: registry → (tag → ids).
    tags: HashMap<String, Vec<(String, Vec<i32>)>>,
    /// Incremented on every change (compared with the last parameter set, § 3.1).
    pub generation: u64,
}

impl Received {
    /// Registry received in configuration (content absent for a known pack).
    pub fn registry(&mut self, name: &str, entries: &[(String, Option<rc_proto::nbt::Nbt>)]) {
        let int = |n: &Option<rc_proto::nbt::Nbt>, k: &str| n.as_ref()?.get(k)?.as_i64().map(|v| v as i32);
        let names = || entries.iter().map(|e| e.0.clone()).collect();
        match name {
            "minecraft:painting_variant" => {
                self.painting_names = names();
                self.painting_sizes =
                    entries.iter().map(|(_, nbt)| int(nbt, "width").zip(int(nbt, "height"))).collect();
            }
            "minecraft:instrument" => self.instruments = names(),
            "minecraft:enchantment" => {
                self.enchantment_names = names();
                // The game's registry refuses a maximum level outside 1..=255 (the connection
                // fails); such a value is ignored here, so a hostile one cannot make the book
                // lists unbounded (`creative-inventory.md` § 3.2).
                let level = |n: &Option<rc_proto::nbt::Nbt>| {
                    n.as_ref()?.get("max_level")?.as_i64().filter(|v| (1..=255).contains(v)).map(|v| v as i32)
                };
                self.enchantment_max_levels = entries.iter().map(|(_, nbt)| level(nbt)).collect();
            }
            "minecraft:banner_pattern" => self.banner_patterns = names(),
            "minecraft:trim_material" => self.trim_materials = names(),
            "minecraft:trim_pattern" => self.trim_patterns = names(),
            "minecraft:jukebox_song" => self.songs = names(),
            _ => {
                self.others.insert(name.to_owned(), names());
                return;
            }
        }
        self.generation += 1;
    }

    /// `update_tags`: replaces the tags of the received registries.
    pub fn tags(&mut self, tags: &rc_packets::play::Tags) {
        for (reg, list) in tags {
            self.tags.insert(reg.clone(), list.clone());
        }
        self.generation += 1;
    }

    fn tag(&self, registry: &str, tag: &str) -> Option<&[i32]> {
        let list = self.tags.get(registry)?;
        let t = tag.strip_prefix("minecraft:").unwrap_or(tag);
        list.iter().find(|(n, _)| n.strip_prefix("minecraft:").unwrap_or(n) == t).map(|(_, v)| &v[..])
    }

    /// Names of a received dynamic registry (id order).
    pub fn names(&self, registry: &str) -> &[String] {
        match registry {
            "minecraft:painting_variant" => &self.painting_names,
            "minecraft:instrument" => &self.instruments,
            "minecraft:enchantment" => &self.enchantment_names,
            "minecraft:banner_pattern" => &self.banner_patterns,
            "minecraft:trim_material" => &self.trim_materials,
            "minecraft:trim_pattern" => &self.trim_patterns,
            "minecraft:jukebox_song" => &self.songs,
            _ => self.others.get(registry).map_or(&[], Vec::as_slice),
        }
    }

    /// Item tags: (full name, ids).
    pub fn item_tags(&self) -> &[(String, Vec<i32>)] {
        self.tags.get("minecraft:item").map_or(&[], Vec::as_slice)
    }
}

/// Build parameters (§ 3.1): features, permission, registry generation.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Params {
    pub features: Vec<String>,
    pub permission: bool,
    pub generation: u64,
}

/// Built lists: per tab (registry order), list of the tab and "for the
/// search" list; then the search base (§ 4.1).
#[derive(Default)]
pub struct CreativeLists {
    pub params: Option<Params>,
    pub tab: Vec<Vec<ItemStack>>,
    pub for_search: Vec<Vec<ItemStack>>,
    pub search: Vec<ItemStack>,
}

/// Same stack (item and components), quantity ignored.
pub fn same(a: &ItemStack, b: &ItemStack) -> bool {
    a.item == b.item && a.added == b.added && a.removed == b.removed
}

fn push_unique(list: &mut Vec<ItemStack>, s: &ItemStack) {
    if !list.iter().any(|x| same(x, s)) {
        list.push(s.clone());
    }
}

/// Hash of what [`same`] compares: equal stacks hash alike whatever their count.
fn same_stack_hash(hasher: &DefaultHashBuilder, s: &ItemStack) -> u64 {
    hasher.hash_one((s.item, &s.added, &s.removed))
}

/// Stacks without repeats (same item and components, the count ignored), in the order they were
/// first added.
struct UniqueStacks {
    stacks: Vec<ItemStack>,
    /// Places in `stacks` by hash: an earlier equal stack is found without walking the whole list
    /// (`RUSTCRAFT_OPT_CREATIVE_HASHED_DEDUP`; `None`: the walk, old path).
    places: Option<HashTable<u32>>,
    hasher: DefaultHashBuilder,
}

impl UniqueStacks {
    fn new(hashed: bool) -> UniqueStacks {
        UniqueStacks { stacks: Vec::new(), places: hashed.then(HashTable::new), hasher: DefaultHashBuilder::default() }
    }

    /// Adds a copy of `s` unless an equal stack is already there.
    fn push(&mut self, s: &ItemStack) {
        let Some(places) = &mut self.places else { return push_unique(&mut self.stacks, s) };
        let (stacks, hasher) = (&self.stacks, &self.hasher);
        let hash = same_stack_hash(hasher, s);
        if places.find(hash, |&i| same(&stacks[i as usize], s)).is_some() {
            return;
        }
        places.insert_unique(hash, stacks.len() as u32, |&i| same_stack_hash(hasher, &stacks[i as usize]));
        self.stacks.push(s.clone());
    }
}

/// Context for resolving names to network ids.
struct Resolve<'a> {
    items: HashMap<&'a str, i32>,
    components: HashMap<&'a str, u16>,
    features: Vec<String>,
}

impl Resolve<'_> {
    fn enabled(&self, need: &[String]) -> bool {
        // Received list empty: base set.
        need.iter().all(|f| {
            if self.features.is_empty() { f == "minecraft:vanilla" } else { self.features.iter().any(|x| x == f) }
        })
    }

    fn stack(&self, item: &str, added: Vec<(u16, Box<[u8]>)>) -> Option<ItemStack> {
        Some(ItemStack { item: *self.items.get(item)?, count: 1, added, removed: Vec::new() })
    }

    /// Network stack of a fixed entry of a tab; `None` when a feature, an item, a component or a
    /// banner pattern it needs is missing.
    fn resolve_fixed_stack(&self, s: &CreativeStack, rec: &Received) -> Option<ItemStack> {
        if !self.enabled(&s.features) {
            return None;
        }
        let mut added = Vec::with_capacity(s.added.len() + 1);
        for (t, b) in &s.added {
            added.push((*self.components.get(t.as_str())?, b.clone().into_boxed_slice()));
        }
        if !s.banner.is_empty() {
            let mut b = Vec::new();
            write_varint(&mut b, s.banner.len() as i32);
            for (p, c) in &s.banner {
                let id = rec.banner_patterns.iter().position(|n| n == p)?;
                write_varint(&mut b, id as i32 + 1);
                write_varint(&mut b, i32::from(*c));
            }
            added.push((*self.components.get("minecraft:banner_patterns")?, b.into_boxed_slice()));
        }
        let removed = s.removed.iter().map(|t| self.components.get(t.as_str()).copied()).collect::<Option<Vec<_>>>()?;
        let mut st = self.stack(&s.item, added)?;
        st.removed = removed;
        Some(st)
    }

    fn holder(&self, component: &str, id: usize) -> Option<(u16, Box<[u8]>)> {
        let mut b = Vec::new();
        write_varint(&mut b, id as i32 + 1);
        Some((*self.components.get(component)?, b.into_boxed_slice()))
    }
}

/// Sequence generated for a dynamic registry tag (§ 3.2): (stack, visibility).
fn dynamic(
    reg: &str,
    tab: &str,
    data: &rc_data::CreativeData,
    rec: &Received,
    res: &Resolve<'_>,
) -> Vec<(ItemStack, u8)> {
    let mut out = Vec::new();
    match reg {
        "minecraft:painting_variant" => {
            let placeable = rec.tag("minecraft:painting_variant", "minecraft:placeable").unwrap_or(&[]);
            let want = tab != "minecraft:op_blocks";
            let mut list: Vec<(usize, i32, i32)> = rec
                .painting_names
                .iter()
                .zip(&rec.painting_sizes)
                .enumerate()
                .filter(|(i, _)| placeable.contains(&(*i as i32)) == want)
                .filter_map(|(i, (name, size))| {
                    let (w, h) = size.or_else(|| {
                        data.paintings.iter().find(|p| &p.0 == name).map(|p| (i32::from(p.1), i32::from(p.2)))
                    })?;
                    Some((i, w, h))
                })
                .collect();
            list.sort_by_key(|&(_, w, h)| (w * h, w));
            for (i, _, _) in list {
                if let Some(c) = res.holder("minecraft:painting/variant", i)
                    && let Some(s) = res.stack("minecraft:painting", vec![c])
                {
                    out.push((s, 0));
                }
            }
        }
        "minecraft:instrument" => {
            for &i in rec.tag("minecraft:instrument", "minecraft:goat_horns").unwrap_or(&[]) {
                if let Some(c) = res.holder("minecraft:instrument", i as usize)
                    && let Some(s) = res.stack("minecraft:goat_horn", vec![c])
                {
                    out.push((s, 0));
                }
            }
        }
        "minecraft:enchantment" => {
            let Some(&ty) = res.components.get("minecraft:stored_enchantments") else { return out };
            let book = |id: usize, level: i32| {
                let mut b = Vec::new();
                write_varint(&mut b, 1);
                write_varint(&mut b, id as i32);
                write_varint(&mut b, level);
                res.stack("minecraft:enchanted_book", vec![(ty, b.into_boxed_slice())])
            };
            let levels = |name: &str, nbt_max: Option<i32>| {
                let base = data.enchantments.iter().find(|e| e.0 == name);
                let min = base.map_or(1, |e| i32::from(e.1)).max(1);
                let max = nbt_max.or_else(|| base.map(|e| i32::from(e.2))).unwrap_or(1);
                (min, max.max(min))
            };
            let enchantments = || rec.enchantment_names.iter().zip(&rec.enchantment_max_levels).enumerate();
            for (i, (name, max)) in enchantments() {
                if let Some(s) = book(i, levels(name, *max).1) {
                    out.push((s, 1));
                }
            }
            for (i, (name, max)) in enchantments() {
                let (lo, hi) = levels(name, *max);
                for l in lo..=hi {
                    if let Some(s) = book(i, l) {
                        out.push((s, 2));
                    }
                }
            }
        }
        _ => {}
    }
    out
}

impl CreativeLists {
    /// The lists were built with `params`: nothing to rebuild.
    pub fn is_built_for(&self, params: &Params) -> bool {
        self.params.as_ref() == Some(params)
    }

    /// Rebuilds the lists if the parameters changed (§ 3.1); true if rebuilt. `hashed_dedup`:
    /// repeats found through a hash table (`RUSTCRAFT_OPT_CREATIVE_HASHED_DEDUP`), otherwise by a
    /// walk over the list at each addition.
    pub fn update(&mut self, data: &VersionData, rec: &Received, params: Params, hashed_dedup: bool) -> bool {
        if self.is_built_for(&params) {
            return false;
        }
        let names = data.registry("minecraft:item").map(|r| &r.entries[..]).unwrap_or(&[]);
        let comps = data.registry("minecraft:data_component_type").map(|r| &r.entries[..]).unwrap_or(&[]);
        let res = Resolve {
            items: names.iter().enumerate().map(|(i, n)| (n.as_str(), i as i32)).collect(),
            components: comps.iter().enumerate().map(|(i, n)| (n.as_str(), i as u16)).collect(),
            features: params.features.clone(),
        };
        let tabs = &data.creative.tabs;
        self.tab.clear();
        self.for_search.clear();
        for t in tabs {
            let (mut tab, mut search) = (UniqueStacks::new(hashed_dedup), UniqueStacks::new(hashed_dedup));
            let shown = t.kind == CreativeKind::Category && (t.name != "minecraft:op_blocks" || params.permission);
            let mut add = |s: &ItemStack, v: u8| {
                if v != 2 {
                    tab.push(s);
                }
                if v != 1 {
                    search.push(s);
                }
            };
            for e in t.entries.iter().filter(|_| shown) {
                match e {
                    CreativeEntry::Stack(s) => {
                        if let Some(st) = res.resolve_fixed_stack(s, rec) {
                            add(&st, s.visibility);
                        }
                    }
                    CreativeEntry::Dynamic(reg) => {
                        for (st, v) in dynamic(reg, &t.name, &data.creative, rec, &res) {
                            add(&st, v);
                        }
                    }
                }
            }
            self.tab.push(tab.stacks);
            self.for_search.push(search.stacks);
        }
        let mut search = UniqueStacks::new(hashed_dedup);
        for (k, t) in tabs.iter().enumerate() {
            if t.kind != CreativeKind::Search {
                for s in &self.for_search[k] {
                    search.push(s);
                }
            }
        }
        self.search = search.stacks;
        self.params = Some(params);
        true
    }
}

/// Search index (§ 4.1): lowercase tooltip lines, id, tags.
#[derive(Default)]
pub struct SearchIndex {
    pub lines: Vec<Vec<String>>,
    pub ids: Vec<String>,
    /// Item tags of each stack: places in the received item tag list the index was built with.
    pub tags: Vec<Vec<u32>>,
}

fn split(q: &str) -> Option<(&str, &str)> {
    q.split_once(':').map(|(a, b)| (a.trim(), b.trim()))
}

fn ns_path(id: &str) -> (&str, &str) {
    id.split_once(':').unwrap_or(("minecraft", id))
}

impl SearchIndex {
    /// Indices of the stacks kept by the query (list order, § 4.2) and, for a `#` query, the
    /// visible tags among `all_tags`, the item tag list the index was built with.
    /// `tags_matched_once`: each tag is matched against the query once
    /// (`RUSTCRAFT_OPT_CREATIVE_TAGS_MATCHED_ONCE`), otherwise once per stack that carries it.
    pub fn query(
        &self,
        query: &str,
        all_tags: &[(String, Vec<i32>)],
        tags_matched_once: bool,
    ) -> (Vec<usize>, Vec<String>) {
        let q = query.to_lowercase();
        let n = self.ids.len();
        if q.is_empty() {
            return ((0..n).collect(), Vec::new());
        }
        if let Some(t) = q.strip_prefix('#') {
            return self.tag_query(t, all_tags, tags_matched_once);
        }
        let in_lines = |i: usize, s: &str| self.lines[i].iter().any(|l| l.contains(s));
        let hits = match split(&q) {
            None => (0..n).filter(|&i| in_lines(i, &q)).collect(),
            Some((a, b)) => (0..n)
                .filter(|&i| {
                    let (ns, path) = ns_path(&self.ids[i]);
                    ns.contains(a) && (path.contains(b) || in_lines(i, b))
                })
                .collect(),
        };
        (hits, Vec::new())
    }

    /// `#` query: stacks carrying a matching tag, and the matching tags. A tag name without a
    /// namespace matches like its `minecraft:` form (both read the same namespace and path).
    fn tag_query(&self, t: &str, all_tags: &[(String, Vec<i32>)], matched_once: bool) -> (Vec<usize>, Vec<String>) {
        let wanted = split(t);
        let matches = |tag: &str| {
            let (ns, path) = ns_path(tag);
            match wanted {
                None => path.contains(t),
                Some((a, b)) => ns.contains(a) && path.contains(b),
            }
        };
        let n = self.ids.len();
        if !matched_once {
            let name = |place: u32| all_tags.get(place as usize).map_or("", |g| g.0.as_str());
            let hits = (0..n).filter(|&i| self.tags[i].iter().any(|&g| matches(name(g)))).collect();
            let visible = all_tags.iter().map(|(g, _)| g.clone()).filter(|g| matches(g)).collect();
            return (hits, visible);
        }
        // About 200 tags against about 1,800 stacks carrying a few each: the text test runs once
        // per tag, each stack then only reads its tags' answers.
        let matching: Vec<bool> = all_tags.iter().map(|(g, _)| matches(g)).collect();
        let hits = (0..n).filter(|&i| self.tags[i].iter().any(|&g| matching.get(g as usize) == Some(&true))).collect();
        let visible = all_tags.iter().zip(&matching).filter(|(_, m)| **m).map(|((g, _), _)| g.clone()).collect();
        (hits, visible)
    }
}

/// Item tags by item id: places in the received item tag list ([`Received::item_tags`]).
pub fn tags_by_item(rec: &Received) -> HashMap<i32, Vec<u32>> {
    let mut out: HashMap<i32, Vec<u32>> = HashMap::new();
    for (place, (_, ids)) in rec.item_tags().iter().enumerate() {
        for &i in ids {
            out.entry(i).or_default().push(place as u32);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag_list() -> Vec<(String, Vec<i32>)> {
        ["minecraft:swords", "minecraft:stone_bricks", "logs"].map(|g| (g.to_owned(), Vec::new())).to_vec()
    }

    fn index() -> SearchIndex {
        SearchIndex {
            lines: vec![vec!["diamond sword".into()], vec!["stone".into()], vec!["diamond".into()]],
            ids: vec!["minecraft:diamond_sword".into(), "minecraft:stone".into(), "other:gem".into()],
            tags: vec![vec![0], vec![1], vec![2]],
        }
    }

    #[test]
    fn query_by_name_namespace_and_tag() {
        let idx = index();
        let tags = tag_list();
        for once in [false, true] {
            assert_eq!(idx.query("", &tags, once).0, vec![0, 1, 2]);
            assert_eq!(idx.query("Diamond", &tags, once).0, vec![0, 2]);
            // With ":": namespace, then path or tooltip line.
            assert_eq!(idx.query("minecraft:sto", &tags, once).0, vec![1]);
            assert_eq!(idx.query("other:", &tags, once).0, vec![2]);
            let (hits, visible) = idx.query("#sword", &tags, once);
            assert_eq!(hits, vec![0]);
            assert_eq!(visible, vec!["minecraft:swords".to_owned()]);
            assert_eq!(idx.query("#minecraft:stone", &tags, once).0, vec![1]);
            // A bare tag name reads the `minecraft` namespace.
            assert_eq!(idx.query("#minecraft:log", &tags, once), (vec![2], vec!["logs".to_owned()]));
        }
    }

    /// Maximum enchantment levels outside the game's 1..=255 are ignored: a hostile server cannot
    /// make the per-level book lists unbounded.
    #[test]
    fn received_enchantment_levels_stay_in_the_game_range() {
        use rc_proto::nbt::Nbt::{Compound, Int, Long};
        let entry = |name: &str, level| (name.to_owned(), Some(Compound(vec![("max_level".into(), level)])));
        let mut r = Received::default();
        r.registry("minecraft:enchantment", &[
            entry("a:huge", Int(i32::MAX)),
            entry("a:zero", Int(0)),
            entry("a:over", Int(256)),
            entry("a:wrapped", Long((1 << 32) + 5)),
            entry("a:ok", Int(255)),
            (String::from("a:none"), None),
        ]);
        assert_eq!(r.enchantment_max_levels, [None, None, None, None, Some(255), None]);
    }

    /// Stacks differing by an added or a removed component stay apart, the count does not count,
    /// with the walk and with the hash table.
    #[test]
    fn dedupe_on_item_and_components() {
        let a = ItemStack { item: 3, count: 1, added: vec![], removed: vec![] };
        let mut b = a.clone();
        b.added.push((1, vec![2].into_boxed_slice()));
        let mut more = a.clone();
        more.count = 5;
        let mut without = a.clone();
        without.removed.push(1);
        for hashed in [false, true] {
            let mut l = UniqueStacks::new(hashed);
            for s in [&a, &b, &a, &more, &without, &b, &without] {
                l.push(s);
            }
            assert_eq!(l.stacks, [a.clone(), b.clone(), without.clone()], "hashed {hashed}");
        }
    }
}
