//! Singleplayer player (`anvil-world.md` § 5, `integrated-server.md` § 2.3): file
//! `players/data/<uuid>.dat` read and kept (unknown fields copied), state useful to the server.

use std::path::{Path, PathBuf};

use rc_datafix::Outcome;
use rc_proto::nbt::Nbt;

use crate::Error;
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
    /// `None`: no stack there, or one of an item this version does not have, which the game loses.
    pub fn from_nbt(v: &Nbt) -> Option<Stack> {
        let id = v.get("id")?.as_str()?;
        let id = if id.contains(':') { id.to_owned() } else { format!("minecraft:{id}") };
        let count = int(v, "count").unwrap_or(1) as i32;
        // Components in the form the game keeps them, one it refuses lost alone; then the patch
        // reduced to the differences from the prototype, like the game on each application of a patch.
        (count > 0 && crate::items::exists(&id)).then(|| {
            let known = crate::items::known_items();
            let components = v.get("components").and_then(|c| rc_commands::component_value::patch(c, known).value);
            let mut s = Stack { id, count, components };
            crate::items::normalize_patch(&mut s);
            s
        })
    }

    /// Whether `from_nbt(v)` would give a stack, told without building it.
    pub fn readable(v: &Nbt) -> bool {
        int(v, "count").unwrap_or(1) as i32 > 0 && v.get("id").and_then(Nbt::as_str).is_some_and(crate::items::exists)
    }

    /// Whether `from_nbt(v)` would give exactly `held`, told without building the stack (an open
    /// menu compares its copy with the saved contents every tick). `None`: the components are
    /// not written like those of `held` (which are in the game's form), only the decoding can tell.
    pub fn decodes_to(v: &Nbt, held: Option<&Stack>) -> Option<bool> {
        let count = int(v, "count").unwrap_or(1) as i32;
        let id = v.get("id").and_then(Nbt::as_str).filter(|&id| count > 0 && crate::items::exists(id));
        let (Some(id), Some(held)) = (id, held) else { return Some(id.is_none() && held.is_none()) };
        if !id.contains(':') {
            return None;
        }
        if held.id != id || held.count != count {
            return Some(false);
        }
        let Some(raw) = v.get("components") else { return Some(held.components.is_none()) };
        (held.components.as_ref() == Some(raw) && crate::items::patch_already_reduced(id, raw)).then_some(true)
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

/// Body armor and saddle of a player, after the slots of menu 0: no menu shows them, a command or
/// an item equipped there fills them.
pub const BODY_SLOT: usize = 46;
pub const SADDLE_SLOT: usize = 47;

/// Slots a player holds (`Server::slots`): those of menu 0, then the two above.
pub const PLAYER_SLOTS: usize = 48;

/// Player slot of equipment slot `k` (order of `SLOT_NAMES`), with the hotbar slot `held` selected.
pub fn equipment_slot(held: i32, k: usize) -> usize {
    match k {
        0 => 36 + held as usize,
        1 => OFF_HAND_SLOT,
        2..=5 => 10 - k,
        6 => BODY_SLOT,
        _ => SADDLE_SLOT,
    }
}

/// Player slot of the equipment slot called `name`.
pub fn equipment_slot_named(held: i32, name: &str) -> Option<usize> {
    crate::mobs::mob::slot_index(name).map(|k| equipment_slot(held, k))
}

/// Disk equipment → player slot.
pub(crate) const EQUIPMENT: [(&str, usize); 7] = [
    ("head", 5),
    ("chest", 6),
    ("legs", 7),
    ("feet", 8),
    ("offhand", OFF_HAND_SLOT),
    ("body", BODY_SLOT),
    ("saddle", SADDLE_SLOT),
];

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
    /// [`keep_damaged_file`]), otherwise a new player. An error: the file is there and could not be
    /// brought to this version; the player does not enter the world, for the file would be written
    /// over at the next save.
    pub fn read(world: &Path, uuid: u128) -> Result<PlayerData, Error> {
        PlayerData::read_as(world, uuid, uuid)
    }

    /// The file of `owner`, taken over by the player `uuid`, under whose name it is then saved: the host
    /// of a world that another account played last, or that knows its player by no identifier.
    pub fn read_as(world: &Path, owner: u128, uuid: u128) -> Result<PlayerData, Error> {
        let dir = world.join("players").join("data");
        let name = nbtio::uuid_text(owner);
        let path = dir.join(format!("{name}.dat"));
        let root = nbtio::read_dat(&path)
            .or_else(|_| {
                keep_damaged_file(&dir, &name);
                nbtio::read_dat(&dir.join(format!("{name}.dat_old")))
            })
            .ok();
        let exists = root.is_some();
        let mut root = root.unwrap_or(Nbt::Compound(Vec::new()));
        // Converted when older, like the game, whose older copy is of no help when that fails: it is
        // for a file the disk does not give.
        if exists {
            match nbtio::upgrade(rc_datafix::FileKind::Player, &mut root, &rc_datafix::Context::default()) {
                Outcome::Current | Outcome::Newer(_) | Outcome::Upgraded(_) => {}
                Outcome::Failed(failure) => return Err(Error::PlayerNotConverted { path, failure: Box::new(failure) }),
                Outcome::TooOld(version) => {
                    return Err(Error::Refused(format!(
                        "player with data version {version}: enter the world first with the official game {}",
                        rc_data::game::VERSION
                    )));
                }
            }
        }
        let worn = if let Some(Nbt::Compound(worn)) = root.get("equipment") { &worn[..] } else { &[] };
        let bags = list(root.get("Inventory")).iter().chain(list(root.get("EnderItems")));
        for stack in bags.chain(worn.iter().map(|(_, s)| s)) {
            crate::items::tell_unknown("player", stack);
        }
        crate::effects::take_saved_modifiers(&mut root);
        let mut slots = vec![None; PLAYER_SLOTS];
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
        Ok(PlayerData {
            path: dir.join(format!("{}.dat", nbtio::uuid_text(uuid))),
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
        })
    }
}
