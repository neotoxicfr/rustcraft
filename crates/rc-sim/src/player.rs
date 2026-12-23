//! Singleplayer player (`anvil-world.md` § 5, `integrated-server.md` § 2.3): file
//! `players/data/<uuid>.dat` read and kept (unknown fields copied), state useful to the server.

use std::path::{Path, PathBuf};

use rc_proto::nbt::Nbt;

use crate::nbtio::{self, f32s, f64s, int, list};

/// Stack from disk: identifier, quantity, components kept as is.
#[derive(Debug, PartialEq)]
pub struct Stack {
    pub id: String,
    pub count: i32,
    pub components: Option<Nbt>,
}

// Written by hand for `clone_from`: the derived one drops the target and copies anew, this one
// keeps the target's identifier buffer (a menu's copy of what the client holds is overwritten
// this way at each change).
impl Clone for Stack {
    fn clone(&self) -> Stack {
        Stack { id: self.id.clone(), count: self.count, components: self.components.clone() }
    }

    fn clone_from(&mut self, source: &Stack) {
        self.id.clone_from(&source.id);
        self.count = source.count;
        self.components.clone_from(&source.components);
    }
}

impl Stack {
    pub fn from_nbt(v: &Nbt) -> Option<Stack> {
        let id = v.get("id")?.as_str()?.to_owned();
        let count = int(v, "count").unwrap_or(1) as i32;
        // Patch reduced to the differences from the prototype, like the game on each application of a patch.
        (count > 0 && id != "minecraft:air").then(|| {
            let mut s = Stack { id, count, components: v.get("components").cloned() };
            crate::items::normalize_patch(&mut s);
            s
        })
    }

    /// Whether `from_nbt(v)` would give exactly `held`, told without building the stack (an open
    /// menu compares its copy with the saved contents every tick). `None`: the components are
    /// not in reduced form, only the decoding can tell.
    pub fn decodes_to(v: &Nbt, held: Option<&Stack>) -> Option<bool> {
        let count = int(v, "count").unwrap_or(1) as i32;
        let id = v.get("id").and_then(Nbt::as_str).filter(|&id| count > 0 && id != "minecraft:air");
        let (Some(id), Some(held)) = (id, held) else { return Some(id.is_none() && held.is_none()) };
        if held.id != id || held.count != count {
            return Some(false);
        }
        let raw = v.get("components");
        if raw.is_some_and(|c| !crate::items::patch_already_reduced(id, c)) {
            return None;
        }
        Some(held.components.as_ref() == raw)
    }

    pub fn to_nbt(&self, slot: Option<i8>) -> Nbt {
        let mut f = Vec::new();
        if let Some(s) = slot {
            f.push(("Slot".to_owned(), Nbt::Byte(s)));
        }
        f.push(("id".into(), Nbt::String(self.id.clone())));
        f.push(("count".into(), Nbt::Int(self.count)));
        if let Some(c) = &self.components {
            f.push(("components".into(), c.clone()));
        }
        Nbt::Compound(f)
    }
}

/// Slots of menu 0 (player inventory): 0 result, 1–4 grid, 5–8 armour (head → feet),
/// 9–35 bag, 36–44 hotbar, 45 off hand.
pub const MENU_SLOTS: usize = 46;

/// The off hand's slot of menu 0.
pub const OFF_HAND_SLOT: usize = 45;

/// Disk equipment → slot of menu 0.
const EQUIPMENT: [(&str, usize); 5] = [("head", 5), ("chest", 6), ("legs", 7), ("feet", 8), ("offhand", 45)];

/// Disk bag slot (0–35) → slot of menu 0.
pub fn menu_slot(disk: i32) -> Option<usize> {
    match disk {
        0..=8 => Some(36 + disk as usize),
        9..=35 => Some(disk as usize),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct PlayerData {
    pub path: PathBuf,
    /// File read (empty for a new player), rewritten with the managed fields replaced.
    pub root: Nbt,
    pub exists: bool,
    pub dimension: Option<String>,
    pub pos: Option<[f64; 3]>,
    pub rotation: Option<[f32; 2]>,
    pub game_mode: Option<i32>,
    pub previous_game_mode: Option<i32>,
    pub selected: i32,
    pub slots: Vec<Option<Stack>>,
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
    pub xp_level: i32,
    pub xp_progress: f32,
    pub xp_total: i32,
    pub flying: bool,
    pub fly_speed: f32,
    pub walk_speed: f32,
    /// Screen effects (`post_effects`) to send at the next player tick: set at creation, like
    /// the game (the list always goes out once after joining).
    pub post_effects_dirty: bool,
}

/// A player file that cannot be read, kept aside before its older copy takes its place (and the
/// next save its name): `<uuid>_corrupted_<local date>.dat`, like the game. Nothing without such a
/// file; a failed copy only reaches the log.
fn keep_damaged_file(dir: &Path, name: &str) {
    let path = dir.join(format!("{name}.dat"));
    if !path.is_file() {
        return;
    }
    let date = crate::storage::file_name_date(crate::storage::local_datetime(crate::progress::now_ms()));
    let kept = dir.join(format!("{name}_corrupted_{date}.dat"));
    match std::fs::copy(&path, &kept) {
        Ok(_) => eprintln!("singleplayer: {} unreadable, kept as {}", path.display(), kept.display()),
        Err(e) => eprintln!("singleplayer: {} unreadable, not kept aside: {e}", path.display()),
    }
}

impl PlayerData {
    /// The player's file, otherwise its `.dat_old` (the damaged one then kept aside, see
    /// [`keep_damaged_file`]), otherwise a new player.
    pub fn read(world: &Path, uuid: u128) -> PlayerData {
        let dir = world.join("players").join("data");
        let name = nbtio::uuid_text(uuid);
        let path = dir.join(format!("{name}.dat"));
        let root = nbtio::read_dat(&path)
            .or_else(|_| {
                keep_damaged_file(&dir, &name);
                nbtio::read_dat(&dir.join(format!("{name}.dat_old")))
            })
            .ok();
        let exists = root.is_some();
        let mut root = root.unwrap_or(Nbt::Compound(Vec::new()));
        // Converted when older, like the game (one older than the conversion covers is read as
        // it is, as before the conversion existed).
        if exists {
            rc_datafix::upgrade(rc_datafix::FileKind::Player, &mut root, &rc_datafix::Context::default());
        }
        let mut slots = vec![None; MENU_SLOTS];
        for s in list(root.get("Inventory")) {
            if let (Some(i), Some(st)) = (int(s, "Slot").and_then(|i| menu_slot(i as i32)), Stack::from_nbt(s)) {
                slots[i] = Some(st);
            }
        }
        if let Some(eq) = root.get("equipment") {
            for (k, i) in EQUIPMENT {
                slots[i] = eq.get(k).and_then(Stack::from_nbt);
            }
        }
        let ab = root.get("abilities");
        PlayerData {
            path,
            exists,
            dimension: root.get("Dimension").and_then(Nbt::as_str).map(str::to_owned),
            pos: f64s::<3>(root.get("Pos")),
            rotation: f32s::<2>(root.get("Rotation")),
            game_mode: int(&root, "playerGameType").map(|v| v as i32),
            previous_game_mode: int(&root, "previousPlayerGameType").map(|v| v as i32).filter(|&v| v >= 0),
            selected: int(&root, "SelectedItemSlot").unwrap_or(0).clamp(0, 8) as i32,
            slots,
            health: nbtio::float(&root, "Health").unwrap_or(20.0),
            food: int(&root, "foodLevel").unwrap_or(20) as i32,
            saturation: nbtio::float(&root, "foodSaturationLevel").unwrap_or(5.0),
            xp_level: int(&root, "XpLevel").unwrap_or(0) as i32,
            xp_progress: nbtio::float(&root, "XpP").unwrap_or(0.0),
            xp_total: int(&root, "XpTotal").unwrap_or(0) as i32,
            flying: ab.and_then(|a| int(a, "flying")) == Some(1),
            fly_speed: ab.and_then(|a| nbtio::float(a, "flySpeed")).unwrap_or(0.05),
            walk_speed: ab.and_then(|a| nbtio::float(a, "walkSpeed")).unwrap_or(0.1),
            post_effects_dirty: true,
            root,
        }
    }
}
