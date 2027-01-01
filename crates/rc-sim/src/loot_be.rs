//! W8c: passage between the data of a block entity and item components — "collected"
//! components (contents, name, lock, sealed loot, banner patterns, bees, sherds,
//! head profile) read for `copy_components`, and applied to the block entity on placement from the
//! stack (the other components stay stored in `components`). Rules of game 26.3.

use rc_proto::nbt::Nbt;

use crate::nbtio::{get_mut, list, set};
use crate::player::Stack;

/// Families of block entities by identifier.
fn is_container(id: &str) -> bool {
    matches!(
        id,
        "minecraft:chest"
            | "minecraft:trapped_chest"
            | "minecraft:barrel"
            | "minecraft:shulker_box"
            | "minecraft:hopper"
            | "minecraft:dispenser"
            | "minecraft:dropper"
            | "minecraft:furnace"
            | "minecraft:blast_furnace"
            | "minecraft:smoker"
            | "minecraft:brewing_stand"
            | "minecraft:crafter"
    ) || id.ends_with("copper_chest")
}

/// Name carried by the `CustomName` field (the head keeps its own under `custom_name`).
pub(crate) fn nameable(id: &str) -> bool {
    is_container(id)
        || matches!(
            id,
            "minecraft:banner" | "minecraft:enchanting_table" | "minecraft:beacon" | "minecraft:command_block"
        )
}

/// Containers without lock or name whose `Items` become the `container` component.
fn holds_items(id: &str) -> bool {
    matches!(id, "minecraft:campfire" | "minecraft:chiseled_bookshelf" | "minecraft:shelf")
}

fn is_sign(id: &str) -> bool {
    matches!(id, "minecraft:sign" | "minecraft:hanging_sign")
}

/// Containers that also carry sealed loot (`LootTable`, `LootTableSeed`).
pub(crate) fn randomizable(id: &str) -> bool {
    is_container(id)
        && !matches!(id, "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker" | "minecraft:brewing_stand")
}

/// Is the loot of this container still sealed? A table name with a character no identifier allows
/// counts as none, like in the game.
fn is_sealed(be: &Nbt) -> bool {
    let allowed = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'/' | b':');
    be.get("id").and_then(Nbt::as_str).is_some_and(randomizable)
        && be.get("LootTable").and_then(Nbt::as_str).is_some_and(|table| table.bytes().all(allowed))
}

/// Block entity fields that its collected components replace, specific to each type: they
/// are removed from the data copied onto the item (block pick with Ctrl).
pub fn carried(id: &str) -> &'static [&'static str] {
    match id {
        _ if randomizable(id) => &["CustomName", "lock", "Items", "LootTable", "LootTableSeed"],
        _ if is_container(id) => &["CustomName", "lock", "Items"],
        "minecraft:banner" => &["patterns", "CustomName"],
        "minecraft:beacon" => &["CustomName", "lock"],
        "minecraft:beehive" => &["bees"],
        _ if holds_items(id) => &["Items"],
        "minecraft:command_block" => &["CustomName", "conditionMet", "powered"],
        "minecraft:decorated_pot" => &["sherds", "item"],
        _ if is_sign(id) => &["front_text", "back_text", "is_waxed"],
        "minecraft:skull" => &["profile", "note_block_sound", "custom_name"],
        "minecraft:enchanting_table" => &["CustomName"],
        _ => &[],
    }
}

/// Number of slots of the contents (`Items`) a block entity reads, by type.
fn stored_slots(id: &str) -> Option<usize> {
    Some(match id {
        "minecraft:hopper" | "minecraft:brewing_stand" => 5,
        "minecraft:dispenser" | "minecraft:dropper" | "minecraft:crafter" => 9,
        "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker" | "minecraft:shelf" => 3,
        "minecraft:campfire" => 4,
        "minecraft:chiseled_bookshelf" => 6,
        _ if is_container(id) => 27,
        _ => return None,
    })
}

/// Field of the block entities that keep a single stack, by type.
fn single_stack(id: &str) -> Option<&'static str> {
    Some(match id {
        "minecraft:jukebox" => "RecordItem",
        "minecraft:decorated_pot" | "minecraft:brushable_block" => "item",
        "minecraft:lectern" => "Book",
        _ => return None,
    })
}

/// The stacks of a block entity just read (chunk, command, placed item) in the form every other
/// stack has (`Stack::from_nbt`): the contents are kept as NBT and compared as such, so a chest
/// written by hand or by an older version would otherwise never stack with the same item thrown
/// in. Like the game's own reading, a stack it refuses goes, the last entry of a slot wins, and
/// the slots end up in order.
pub(crate) fn settle_stacks(be: &mut Nbt) {
    let id = be.get("id").and_then(Nbt::as_str).unwrap_or("");
    let (size, single) = (stored_slots(id), single_stack(id));
    let Nbt::Compound(fields) = be else { return };
    if let Some(size) = size
        && let Some((_, Nbt::List(items))) = fields.iter_mut().find(|(k, _)| k == "Items")
        && !already_settled(items, size)
    {
        let mut slots: Vec<Option<Nbt>> = vec![None; size];
        for it in items.iter() {
            // An unsigned byte, 0 when absent; anything else refuses the entry.
            let slot = it.get("Slot").map_or(Some(0), Nbt::as_i64).map(|s| usize::from(s as u8));
            let Some(slot) = slot.filter(|&s| s < size) else { continue };
            match Stack::from_nbt(it) {
                Some(st) => slots[slot] = Some(st.to_nbt(Some(slot as i8))),
                None => crate::items::tell_unknown("block entity", it),
            }
        }
        *items = slots.into_iter().flatten().collect();
    }
    if let Some(key) = single
        && let Some(i) = fields.iter().position(|(k, _)| k == key)
    {
        match Stack::from_nbt(&fields[i].1) {
            Some(st) => fields[i].1 = st.to_nbt(None),
            None => drop(fields.remove(i)),
        }
    }
}

/// [`settle_stacks`] of a block entity read whole (chunk, `/data`): a container whose loot is still
/// sealed is then empty, whatever is written beside its table.
pub(crate) fn settle_read(be: &mut Nbt) {
    if is_sealed(be) {
        crate::nbtio::remove(be, "Items");
    }
    settle_stacks(be);
    settle_spawns(be);
}

/// The spawn data of a block entity just read, of a monster or a trial spawner, settled
/// ([`settle_spawn_data`]).
fn settle_spawns(be: &mut Nbt) {
    match be.get("id").and_then(Nbt::as_str) {
        Some("minecraft:mob_spawner") => settle_cage(be),
        Some("minecraft:trial_spawner") => {
            get_mut(be, "spawn_data").into_iter().for_each(settle_spawn_data);
            for key in ["normal_config", "ominous_config"] {
                get_mut(be, key).into_iter().for_each(|config| settle_potentials(config, "spawn_potentials"));
            }
        }
        _ => {}
    }
}

/// Spawn data of a monster spawner just read, in its block or in a minecart, settled.
pub(crate) fn settle_cage(cage: &mut Nbt) {
    get_mut(cage, "SpawnData").into_iter().for_each(settle_spawn_data);
    settle_potentials(cage, "SpawnPotentials");
}

fn settle_potentials(n: &mut Nbt, key: &str) {
    if let Some(Nbt::List(potentials)) = get_mut(n, key) {
        potentials.iter_mut().filter_map(|p| get_mut(p, "data")).for_each(settle_spawn_data);
    }
}

/// One spawn data as the game reads it: the type of its entity gets the namespace it was written
/// without; a name that cannot be one goes.
pub(crate) fn settle_spawn_data(data: &mut Nbt) {
    let Some(entity) = get_mut(data, "entity") else { return };
    let Some(id) = entity.get("id") else { return };
    match id.as_str().and_then(crate::commands::schedule::identifier) {
        Some(full) if Some(full.as_str()) == id.as_str() => {}
        Some(full) => set(entity, "id", Nbt::String(full)),
        None => crate::nbtio::remove(entity, "id"),
    }
}

/// Contents `settle_stacks` would leave as they are, told without decoding: the usual case, no
/// stack with components.
fn already_settled(items: &[Nbt], size: usize) -> bool {
    let mut next = 0;
    items.iter().all(|it| {
        let Nbt::Compound(f) = it else { return false };
        let (Some(Nbt::Byte(slot)), Some(Nbt::String(id)), Some(Nbt::Int(count))) =
            (it.get("Slot"), it.get("id"), it.get("count"))
        else {
            return false;
        };
        let slot = i64::from(*slot);
        let in_order = slot >= next && slot < size as i64;
        next = slot + 1;
        f.len() == 3 && in_order && *count > 0 && id.contains(':') && crate::items::exists(id)
    })
}

/// `Items` list (`Slot` slots) → `container` component (`slot`, `item`).
fn items_to_container(items: &[Nbt]) -> Nbt {
    let mut v: Vec<(i32, Nbt)> = items
        .iter()
        .filter_map(|it| {
            let slot = it.get("Slot").and_then(Nbt::as_i64)? as i32;
            let mut item = it.clone();
            crate::nbtio::remove(&mut item, "Slot");
            Some((slot, item))
        })
        .collect();
    v.sort_by_key(|x| x.0);
    Nbt::List(
        v.into_iter().map(|(s, i)| Nbt::Compound(vec![("slot".into(), Nbt::Int(s)), ("item".into(), i)])).collect(),
    )
}

/// `container` component → `Items` list.
fn container_to_items(c: &Nbt) -> Nbt {
    Nbt::List(
        list(Some(c))
            .iter()
            .filter_map(|e| {
                let slot = e.get("slot").and_then(Nbt::as_i64)?;
                let mut item = e.get("item")?.clone();
                set(&mut item, "Slot", Nbt::Byte(slot as i8));
                Some(item)
            })
            .collect(),
    )
}

/// Collected components of a block entity, then those it keeps as is
/// (`components`).
pub fn collect(be: &Nbt) -> Vec<(String, Nbt)> {
    let id = be.get("id").and_then(Nbt::as_str).unwrap_or("");
    let mut out: Vec<(String, Nbt)> = Vec::new();
    if let Some(Nbt::Compound(c)) = be.get("components") {
        out.extend(c.iter().cloned());
    }
    let mut put = |k: &str, v: Nbt| {
        out.retain(|(x, _)| x != k);
        out.push((k.to_owned(), v));
    };
    if nameable(id)
        && let Some(n) = be.get("CustomName")
    {
        put("minecraft:custom_name", n.clone());
    }
    if (is_container(id) || id == "minecraft:beacon")
        && let Some(l) = be.get("lock")
    {
        put("minecraft:lock", l.clone());
    }
    if holds_items(id) && !list(be.get("Items")).is_empty() {
        put("minecraft:container", items_to_container(list(be.get("Items"))));
    }
    if is_sign(id) {
        if let Some(t) = be.get("front_text") {
            put("minecraft:sign_text_front", t.clone());
        }
        if let Some(t) = be.get("back_text") {
            put("minecraft:sign_text_back", t.clone());
        }
        if be.get("is_waxed").and_then(Nbt::as_i64).unwrap_or(0) != 0 {
            put("minecraft:waxed", Nbt::Compound(Vec::new()));
        }
    }
    if is_container(id) {
        if let Some(t) = be.get("LootTable") {
            let mut f = vec![("loot_table".to_owned(), t.clone())];
            if let Some(seed) = be.get("LootTableSeed").filter(|s| s.as_i64() != Some(0)) {
                f.push(("seed".into(), seed.clone()));
            }
            put("minecraft:container_loot", Nbt::Compound(f));
        } else if !list(be.get("Items")).is_empty() {
            // Empty contents = default value of the item: nothing to set.
            put("minecraft:container", items_to_container(list(be.get("Items"))));
        }
    }
    match id {
        "minecraft:banner" => {
            if let Some(p) = be.get("patterns").filter(|p| !list(Some(p)).is_empty()) {
                put("minecraft:banner_patterns", p.clone());
            }
        }
        "minecraft:beehive" => {
            if let Some(b) = be.get("bees").filter(|b| !list(Some(b)).is_empty()) {
                put("minecraft:bees", b.clone());
            }
        }
        "minecraft:decorated_pot" => {
            // Always there, even without a face (a command, a structure): the pot given back says so. One
            // placed by hand has the four bricks of its item, and gives a stack which says nothing.
            put("minecraft:pot_decorations", be.get("sherds").cloned().unwrap_or(Nbt::Compound(Vec::new())));
            if let Some(it) = be.get("item") {
                let one =
                    Nbt::List(vec![Nbt::Compound(vec![("slot".into(), Nbt::Int(0)), ("item".into(), it.clone())])]);
                put("minecraft:container", one);
            }
        }
        "minecraft:skull" => {
            if let Some(p) = be.get("profile") {
                put("minecraft:profile", p.clone());
            }
            if let Some(s) = be.get("note_block_sound") {
                put("minecraft:note_block_sound", s.clone());
            }
            if let Some(n) = be.get("custom_name") {
                put("minecraft:custom_name", n.clone());
            }
        }
        _ => {}
    }
    out
}

/// The empty value of component `name` a block entity still carries when it has nothing in it
/// (contents, patterns, bees): a predicate reads it, a copied stack does not need it.
pub(crate) fn empty_of(be: &Nbt, name: &str) -> Option<Nbt> {
    let id = be.get("id").and_then(Nbt::as_str).unwrap_or("");
    let carried = match name {
        "minecraft:container" => is_container(id) || holds_items(id) || id == "minecraft:decorated_pot",
        "minecraft:banner_patterns" => id == "minecraft:banner",
        "minecraft:bees" => id == "minecraft:beehive",
        _ => false,
    };
    carried.then(|| Nbt::List(Vec::new()))
}

/// Block entity types whose item data only applies for an operator in
/// creative.
const OP_ONLY: [&str; 6] = [
    "minecraft:command_block",
    "minecraft:lectern",
    "minecraft:sign",
    "minecraft:hanging_sign",
    "minecraft:mob_spawner",
    "minecraft:trial_spawner",
];

/// Components of a stack applied to the placed block entity;
/// `block_entity_data` merged first, only if it is of the type of the placed block entity and, for
/// a reserved type, if `op` (operator in creative; never for a dispenser).
pub fn apply(be: &mut Nbt, comps: &Nbt, op: bool) {
    let Nbt::Compound(fields) = comps else { return };
    let id = be.get("id").and_then(Nbt::as_str).unwrap_or("").to_owned();
    if let Some(Nbt::Compound(data)) = comps.get("minecraft:block_entity_data") {
        let ty = data.iter().find(|(k, _)| k == "id").and_then(|(_, v)| v.as_str()).unwrap_or("");
        let same = if ty.contains(':') { ty == id } else { id.strip_prefix("minecraft:") == Some(ty) };
        if same && (op || !OP_ONLY.contains(&id.as_str())) {
            // What a component stands for (contents, name, lock, texts of a sign…) is the stack's own
            // component or its default, never its data; sealed loot alone waits for one to change it.
            let own = |k: &str| {
                carried(&id).contains(&k) && !matches!(k, "LootTable" | "LootTableSeed" | "conditionMet" | "powered")
            };
            for (k, v) in data {
                if !matches!(k.as_str(), "id" | "x" | "y" | "z") && !own(k) {
                    set(be, k, v.clone());
                }
            }
        }
    }
    let mut kept = Vec::new();
    for (k, v) in fields {
        if k.starts_with('!') || matches!(k.as_str(), "minecraft:block_entity_data" | "minecraft:block_state") {
            continue;
        }
        let used = match k.as_str() {
            "minecraft:custom_name" if nameable(&id) => {
                set(be, "CustomName", v.clone());
                true
            }
            "minecraft:custom_name" if id == "minecraft:skull" => {
                set(be, "custom_name", v.clone());
                true
            }
            "minecraft:lock" if is_container(&id) || id == "minecraft:beacon" => {
                set(be, "lock", v.clone());
                true
            }
            "minecraft:container" if holds_items(&id) => {
                set(be, "Items", container_to_items(v));
                true
            }
            "minecraft:sign_text_front" if is_sign(&id) => {
                set(be, "front_text", v.clone());
                true
            }
            "minecraft:sign_text_back" if is_sign(&id) => {
                set(be, "back_text", v.clone());
                true
            }
            "minecraft:waxed" if is_sign(&id) => {
                set(be, "is_waxed", Nbt::Byte(1));
                true
            }
            "minecraft:container_loot" if is_container(&id) => {
                if let Some(t) = v.get("loot_table") {
                    set(be, "LootTable", t.clone());
                }
                if let Some(s) = v.get("seed") {
                    set(be, "LootTableSeed", s.clone());
                }
                true
            }
            "minecraft:container" if is_container(&id) => {
                set(be, "Items", container_to_items(v));
                true
            }
            "minecraft:container" if id == "minecraft:decorated_pot" => {
                if let Some(it) = list(Some(v)).first().and_then(|e| e.get("item")) {
                    set(be, "item", it.clone());
                }
                true
            }
            "minecraft:banner_patterns" if id == "minecraft:banner" => {
                set(be, "patterns", v.clone());
                true
            }
            "minecraft:bees" if id == "minecraft:beehive" => {
                set(be, "bees", v.clone());
                true
            }
            "minecraft:pot_decorations" if id == "minecraft:decorated_pot" => {
                match v {
                    Nbt::Compound(faces) if faces.is_empty() => crate::nbtio::remove(be, "sherds"),
                    _ => set(be, "sherds", v.clone()),
                }
                true
            }
            "minecraft:profile" if id == "minecraft:skull" => {
                set(be, "profile", v.clone());
                true
            }
            "minecraft:note_block_sound" if id == "minecraft:skull" => {
                set(be, "note_block_sound", v.clone());
                true
            }
            _ => false,
        };
        if !used {
            kept.push((k.clone(), v.clone()));
        }
    }
    if kept.is_empty() {
        crate::nbtio::remove(be, "components");
    } else {
        set(be, "components", Nbt::Compound(kept));
    }
    settle_stacks(be);
    settle_spawns(be);
}
