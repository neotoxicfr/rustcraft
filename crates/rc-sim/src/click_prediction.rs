//! Reaction of a clicked block, predicted by the client at the click.
//!
//! The game's client runs a right click on a block by itself, on its own copy of the world: it
//! decides at once whether the block takes the click and whether the arm swings, turns the block
//! to the state it knows (door, repeater, cake…) and uses up the item. The server's answer then
//! confirms or undoes it. What only the server can know (a container, a jukebox's disc, a loot
//! draw) changes nothing here. The states come from the server's own rules wherever they exist.

use rc_data::{PropKey, VersionData};
use rc_proto::nbt::Nbt;

use crate::blocks::placement::horizontal_facing;
use crate::blocks::redstone::client_comparator_state;
use crate::blocks::rules::{BlockReader, PlacementRules};
use crate::blocks::shelf::hit_slot;
use crate::blocks::{Dir, Kind, P, rel};
use crate::placement_prediction::{ClientReader, ClientWorld, PlacementPredictor};

/// The held stack as the reactions of blocks read it.
pub trait HeldFacts {
    /// Item in the item tag `name` (`minecraft:` included), as the server sent it.
    fn in_tag(&self, name: &str) -> bool;
    /// The stack carries the component `name` (`minecraft:` included), its item's own included.
    fn has(&self, name: &str) -> bool;
    /// Item a campfire cooks (recipe set sent by the server).
    fn campfire_input(&self) -> bool;
    /// The stack is water (its `potion_contents`).
    fn water(&self) -> bool;
    /// The banner has at least one pattern.
    fn banner_layers(&self) -> bool;
    /// More than one of the item fits in a slot.
    fn stacks(&self) -> bool;
}

/// Main-hand or off-hand click on a block.
pub struct BlockUse<'a> {
    pub pos: [i32; 3],
    /// Clicked face, game order (down, up, north, south, west, east).
    pub face: u8,
    /// Clicked point relative to the block's corner.
    pub at: [f32; 3],
    /// 0 main hand, 1 off hand.
    pub hand: usize,
    /// Identifier of the item in this hand (`minecraft:cake`), empty for a bare hand.
    pub item: &'a str,
    pub held: &'a dyn HeldFacts,
    /// Identifier of the item in the off hand, empty without one.
    pub off_item: &'a str,
    pub sneaking: bool,
    /// Outside adventure mode.
    pub may_build: bool,
    /// The player is hungry, or cannot be hurt.
    pub can_eat: bool,
    pub yaw: f32,
    /// Horizontal position of the player (x, z).
    pub player: [f64; 2],
    /// Data of the clicked sign as the client knows them, `None` before they arrive.
    pub sign: Option<&'a Nbt>,
}

/// Who acts, and whether the arm swings at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockAnswer {
    /// The block takes the click and the arm swings.
    Swing,
    /// The block takes the click, the arm stays still (the server may ask for a swing).
    Quiet,
    /// The held item acts next.
    Item,
}

/// Something the client does by itself for the click.
#[derive(Debug, Clone, PartialEq)]
pub enum BlockUseEffect {
    /// The block of the cell becomes this state.
    SetBlock([i32; 3], u32),
    /// One unit of the stack is used, outside infinite materials.
    UseOne,
    /// One unit of the stack becomes this item, even with infinite materials: in hand once the
    /// stack is empty, in the inventory otherwise.
    TurnOneInto(&'static str),
    /// The item goes to the inventory.
    Give(String),
    /// A slice of cake is eaten.
    EatCake,
    /// The lit wicks of this state smoke.
    WicksOut(u32),
    /// The campfire of this state goes out in smoke.
    CampfireOut(u32),
    /// The redstone ore gives off its dust.
    OreDust,
    /// The honey bottle is filled at the player's feet.
    HoneySound,
}

/// Answer of a clicked block, with what the client does.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockUsePrediction {
    pub answer: BlockAnswer,
    pub effects: Vec<BlockUseEffect>,
}

/// Answer to the held item, before the bare hand of the main hand tries.
enum ToItem {
    Swing,
    Quiet,
    /// The main hand tries the block as if it were empty.
    BareHand,
    /// The held item acts next.
    Item,
}

use BlockUseEffect::{CampfireOut, EatCake, Give, HoneySound, OreDust, SetBlock, TurnOneInto, UseOne, WicksOut};

impl PlacementPredictor {
    /// What the block at `click.pos` answers to the click, as the game's client works it out.
    pub fn block_use(
        &self,
        data: &VersionData,
        world: &(impl ClientWorld + ?Sized),
        click: &BlockUse,
    ) -> BlockUsePrediction {
        let reader = ClientReader { world, table: self.table(), data, changed: Default::default() };
        let mut use_ = Use { s: reader.get(click.pos), r: &reader, c: click, effects: Vec::new() };
        let answer = match use_.item_answer() {
            ToItem::Swing => BlockAnswer::Swing,
            ToItem::Quiet => BlockAnswer::Quiet,
            ToItem::BareHand if click.hand == 0 => use_.bare_hand_answer(),
            ToItem::BareHand | ToItem::Item => BlockAnswer::Item,
        };
        BlockUsePrediction { answer, effects: use_.effects }
    }
}

struct Use<'a, R> {
    r: &'a R,
    c: &'a BlockUse<'a>,
    /// Clicked state.
    s: u32,
    effects: Vec<BlockUseEffect>,
}

impl<R: BlockReader> Use<'_, R> {
    fn name(&self) -> &str {
        let name = self.r.state_name(self.s);
        name.strip_prefix("minecraft:").unwrap_or(name)
    }

    fn item(&self) -> &str {
        self.c.item.strip_prefix("minecraft:").unwrap_or(self.c.item)
    }

    fn is(&self, key: PropKey) -> bool {
        self.r.view().get_bool(self.s, key)
    }

    fn int(&self, key: PropKey) -> i32 {
        self.r.view().get_int(self.s, key)
    }

    fn set(&mut self, state: u32) {
        self.effects.push(SetBlock(self.c.pos, state));
    }

    /// Default state of block `name`, `None` in a version without it.
    fn block(&self, name: &str) -> Option<u32> {
        let block = self.r.table().block_id(name);
        (block != u16::MAX).then(|| self.r.view().default_state(block))
    }

    fn face(&self) -> Dir {
        Dir::from_index(usize::from(self.c.face))
    }

    fn item_answer(&mut self) -> ToItem {
        let name = self.name().to_owned();
        let bare = self.c.item.is_empty();
        let igniter = matches!(self.item(), "flint_and_steel" | "fire_charge");
        match name.as_str() {
            "redstone_ore" | "deepslate_redstone_ore" => {
                self.effects.push(OreDust);
                let c = self.c;
                let placeable = self.r.block_item_placeable(c.item, c.pos, self.face(), c.at, c.sneaking);
                if placeable { ToItem::Item } else { ToItem::Swing }
            }
            "tnt" if igniter => ToItem::Swing,
            "cake" => self.candle_on_cake(),
            "respawn_anchor" => self.charge_anchor(),
            "pumpkin" if self.item() == "shears" => ToItem::Swing,
            "flower_pot" => self.pot_plant(true),
            "composter" if self.int(PropKey::Level) < 8 && self.c.held.has("minecraft:compostable") => ToItem::Swing,
            "vault" if !bare && self.r.view().get(self.s, PropKey::VaultState) == Some("active") => ToItem::Quiet,
            "cauldron" | "water_cauldron" | "lava_cauldron" | "powder_snow_cauldron" => self.cauldron(&name),
            "beehive" | "bee_nest" if self.item() == "glass_bottle" && self.int(PropKey::HoneyLevel) >= 5 => {
                self.effects.extend([TurnOneInto("minecraft:honey_bottle"), HoneySound]);
                self.set(self.r.view().set_int(self.s, PropKey::HoneyLevel, 0));
                ToItem::Swing
            }
            "jukebox" if !self.is(PropKey::HasRecord) && self.c.held.has("minecraft:jukebox_playable") => ToItem::Swing,
            "lectern" if !self.is(PropKey::HasBook) => {
                if self.c.held.in_tag("minecraft:lectern_books") {
                    ToItem::Swing
                } else if bare && self.c.hand == 0 {
                    ToItem::Item
                } else {
                    ToItem::BareHand
                }
            }
            "chiseled_bookshelf" => self.book_on_shelf(),
            "decorated_pot" => ToItem::Swing,
            "note_block" if self.c.face == 1 && self.c.held.in_tag("minecraft:noteblock_top_instruments") => {
                ToItem::Item
            }
            "sweet_berry_bush" if self.int(PropKey::Age) != 3 && self.item() == "bone_meal" => ToItem::Item,
            _ if name.starts_with("potted_") => self.pot_plant(false),
            _ if name.ends_with("candle_cake") => {
                if igniter {
                    ToItem::Item
                } else if self.c.at[1] > 0.5 && bare && self.is(PropKey::Lit) {
                    self.wicks_out()
                } else {
                    ToItem::BareHand
                }
            }
            _ if name.ends_with("candle") && bare && self.c.may_build && self.is(PropKey::Lit) => self.wicks_out(),
            _ if name.ends_with("campfire") => self.campfire(),
            _ if name.ends_with("copper_golem_statue") => self.statue(&name),
            _ if name.ends_with("_shelf") => {
                let front = hit_slot(self.c.pos, self.face(), self.c.at, self.r.view().facing(self.s), 1, 3);
                if self.c.hand == 0 && !bare && front.is_some() { ToItem::Quiet } else { ToItem::Item }
            }
            _ if name.ends_with("_sign") => self.sign(&name),
            _ => ToItem::BareHand,
        }
    }

    fn candle_on_cake(&mut self) -> ToItem {
        if !self.c.held.in_tag("minecraft:candles") || self.int(PropKey::Bites) != 0 {
            return ToItem::BareHand;
        }
        let Some(cake) = self.block(&format!("{}_cake", self.c.item)) else { return ToItem::BareHand };
        self.effects.push(UseOne);
        self.set(cake);
        ToItem::Swing
    }

    fn charge_anchor(&mut self) -> ToItem {
        let chargeable = self.int(PropKey::Charges) < 4;
        if chargeable && self.item() == "glowstone" {
            self.set(self.r.view().cycle(self.s, PropKey::Charges));
            self.effects.push(UseOne);
            return ToItem::Swing;
        }
        // The off hand's glowstone gets its turn.
        if chargeable && self.c.hand == 0 && self.c.off_item == "minecraft:glowstone" {
            return ToItem::Item;
        }
        ToItem::BareHand
    }

    /// Flower pot and the item: a plant that has its own potted block goes into an empty pot; a
    /// full pot takes the click without changing.
    fn pot_plant(&mut self, empty: bool) -> ToItem {
        if self.c.item.is_empty() {
            return ToItem::BareHand;
        }
        let Some(potted) = self.block(&potted_plant(self.item())) else { return ToItem::BareHand };
        if !empty {
            return ToItem::Quiet;
        }
        self.set(potted);
        self.effects.push(UseOne);
        ToItem::Swing
    }

    /// Cauldrons: a success for the client as soon as the item suits, the level and the stack
    /// being the server's.
    fn cauldron(&self, name: &str) -> ToItem {
        let level =
            if matches!(name, "water_cauldron" | "powder_snow_cauldron") { self.int(PropKey::Level) } else { 0 };
        let water = name == "water_cauldron";
        let held = self.c.held;
        let item = self.item();
        let takes = match item {
            "water_bucket" => true,
            // Lava or powder snow under water: nothing happens, the click is used up.
            "lava_bucket" | "powder_snow_bucket" => {
                let above = self.r.fluid_at([self.c.pos[0], self.c.pos[1] + 1, self.c.pos[2]]);
                if above.kind == 1 {
                    return ToItem::Quiet;
                }
                true
            }
            "bucket" => name == "lava_cauldron" || level == 3,
            "glass_bottle" => water,
            // Only a water bottle acts; any other potion goes to use (drinking).
            "potion" => (name == "cauldron" || (water && level < 3)) && held.water(),
            _ if !water => false,
            _ if held.in_tag("minecraft:cauldron_can_remove_dye") => held.has("minecraft:dyed_color"),
            _ if item.ends_with("_banner") => held.banner_layers(),
            _ => item.ends_with("_shulker_box"),
        };
        if takes { ToItem::Swing } else { ToItem::BareHand }
    }

    fn book_on_shelf(&self) -> ToItem {
        if !self.c.held.in_tag("minecraft:bookshelf_books") {
            return ToItem::BareHand;
        }
        match self.shelf_slot_taken() {
            None => ToItem::Item,
            Some(true) => ToItem::BareHand,
            Some(false) => ToItem::Swing,
        }
    }

    /// The aimed slot of a chiseled bookshelf holds a book; `None` when the front is missed.
    fn shelf_slot_taken(&self) -> Option<bool> {
        let slot = hit_slot(self.c.pos, self.face(), self.c.at, self.r.view().facing(self.s), 2, 3)?;
        Some(PropKey::slot_occupied(slot).is_some_and(|key| self.is(key)))
    }

    fn wicks_out(&mut self) -> ToItem {
        self.effects.push(WicksOut(self.s));
        self.set(self.r.view().set_bool(self.s, PropKey::Lit, false));
        ToItem::Swing
    }

    fn campfire(&mut self) -> ToItem {
        if self.c.held.campfire_input() {
            return ToItem::Quiet;
        }
        if !self.c.held.in_tag("minecraft:douses_campfires") || !self.is(PropKey::Lit) {
            return ToItem::BareHand;
        }
        self.effects.push(CampfireOut(self.s));
        self.set(self.r.view().set_bool(self.s, PropKey::Lit, false));
        ToItem::Swing
    }

    /// Copper golem statue: an axe on a plain one frees the golem; wax and axes otherwise act on
    /// the metal; anything else, bare hand included, changes the pose.
    fn statue(&mut self, name: &str) -> ToItem {
        let axe = self.c.held.in_tag("minecraft:axes");
        let waxed = name.starts_with("waxed_");
        if axe && name == "copper_golem_statue" {
            let fluid = if self.is(PropKey::Waterlogged) { self.block("minecraft:water") } else { None };
            self.set(fluid.unwrap_or_else(|| self.r.air_state()));
            return ToItem::Swing;
        }
        if axe || (!waxed && self.item() == "honeycomb") {
            return ToItem::Item;
        }
        self.set(self.r.view().cycle(self.s, PropKey::CopperGolemPose));
        ToItem::Swing
    }

    /// Sign: a hanging one lets another hang under it (unless its text runs a command); otherwise
    /// the click is used up, with a swing when something may be applied to it or it is waxed. One
    /// whose data have not arrived yet (just placed) is blank and not waxed.
    fn sign(&self, name: &str) -> ToItem {
        let sign = self.c.sign;
        let waxed = sign.and_then(|s| s.get("is_waxed")).and_then(Nbt::as_i64).unwrap_or(0) != 0;
        if self.c.item.ends_with("_hanging_sign") && name.ends_with("_hanging_sign") {
            let chains = if name.ends_with("_wall_hanging_sign") {
                self.face().axis() != self.r.view().facing(self.s).axis()
            } else {
                self.face() == Dir::Down
            };
            let front =
                crate::solo_packets::sign_front_towards(&self.r.view(), self.s, name, self.c.pos, self.c.player);
            if chains && !(waxed && sign.is_some_and(|s| crate::solo_packets::sign_runs_command(s, front))) {
                return ToItem::Item;
            }
        }
        let applies =
            matches!(self.item(), "honeycomb" | "ink_sac" | "glow_ink_sac") || self.c.held.has("minecraft:dye");
        if waxed || (applies && self.c.may_build) { ToItem::Swing } else { ToItem::Quiet }
    }

    /// Main hand on a block that did not answer to its item.
    fn bare_hand_answer(&mut self) -> BlockAnswer {
        let v = self.r.view();
        match v.kind(self.s) {
            Kind::Door { hand } | Kind::Trapdoor { hand } => {
                if !hand {
                    return BlockAnswer::Item;
                }
                self.set(self.r.opened_by_hand(self.s, self.c.yaw));
                return BlockAnswer::Swing;
            }
            Kind::FenceGate => {
                self.set(self.r.opened_by_hand(self.s, self.c.yaw));
                return BlockAnswer::Swing;
            }
            _ => {}
        }
        let name = self.name().to_owned();
        match name.as_str() {
            "chest" | "trapped_chest" | "ender_chest" | "barrel" | "furnace" | "blast_furnace" | "smoker"
            | "crafting_table" | "crafter" | "enchanting_table" | "brewing_stand" | "beacon" | "hopper"
            | "dispenser" | "dropper" | "loom" | "cartography_table" | "grindstone" | "smithing_table"
            | "stonecutter" | "lever" | "note_block" | "dragon_egg" => BlockAnswer::Swing,
            "light" => BlockAnswer::Quiet,
            "daylight_detector" if self.c.may_build => BlockAnswer::Swing,
            "repeater" if self.c.may_build => {
                self.set(self.r.view().cycle(self.s, PropKey::Delay));
                BlockAnswer::Swing
            }
            "comparator" if self.c.may_build => {
                self.set(client_comparator_state(self.r, self.c.pos, self.r.view().cycle(self.s, PropKey::Mode)));
                BlockAnswer::Swing
            }
            "respawn_anchor" if self.int(PropKey::Charges) > 0 => BlockAnswer::Quiet,
            "lectern" => {
                if self.is(PropKey::HasBook) {
                    BlockAnswer::Swing
                } else {
                    BlockAnswer::Quiet
                }
            }
            "jukebox" if self.is(PropKey::HasRecord) => BlockAnswer::Swing,
            "chiseled_bookshelf" => match self.shelf_slot_taken() {
                None => BlockAnswer::Item,
                Some(true) => BlockAnswer::Swing,
                Some(false) => BlockAnswer::Quiet,
            },
            "bell" if self.r.bell_struck_properly(self.s, self.face(), f64::from(self.c.at[1])) => BlockAnswer::Swing,
            "cake" => self.eat_cake(self.s),
            "flower_pot" => BlockAnswer::Quiet,
            "composter" if self.int(PropKey::Level) == 8 => {
                self.set(self.r.view().set_int(self.s, PropKey::Level, 0));
                BlockAnswer::Swing
            }
            "sweet_berry_bush" if self.int(PropKey::Age) > 1 => BlockAnswer::Swing,
            "cave_vines" | "cave_vines_plant" if self.is(PropKey::Berries) => BlockAnswer::Swing,
            _ if name.starts_with("potted_") => {
                let Some(pot) = self.block("minecraft:flower_pot") else { return BlockAnswer::Item };
                self.effects.push(Give(plant_of_pot(&name)));
                self.set(pot);
                BlockAnswer::Swing
            }
            // Its candle falls: eaten as a whole cake.
            _ if name.ends_with("candle_cake") && self.c.can_eat => {
                let cake = self.block("minecraft:cake").unwrap_or(self.s);
                self.eat_cake(cake)
            }
            _ if name.ends_with("_button") => {
                if self.is(PropKey::Powered) {
                    return BlockAnswer::Quiet;
                }
                self.set(self.r.view().set_bool(self.s, PropKey::Powered, true));
                BlockAnswer::Swing
            }
            // The server alone lays the player down: it asks for the swing.
            _ if name.ends_with("_bed") => BlockAnswer::Quiet,
            _ if ["anvil", "shulker_box", "copper_chest"].iter().any(|menu| name.ends_with(menu)) => BlockAnswer::Swing,
            _ => BlockAnswer::Item,
        }
    }

    /// Slice of `cake` eaten; a sated player's click is used up by an empty main hand only.
    fn eat_cake(&mut self, cake: u32) -> BlockAnswer {
        if !self.c.can_eat {
            return if self.c.item.is_empty() { BlockAnswer::Quiet } else { BlockAnswer::Item };
        }
        self.effects.push(EatCake);
        self.set(self.r.cake_after_a_slice(cake));
        BlockAnswer::Swing
    }
}

/// Block of a flower pot holding plant item `item` (without namespace).
pub(crate) fn potted_plant(item: &str) -> String {
    match item {
        "azalea" | "flowering_azalea" => format!("minecraft:potted_{item}_bush"),
        _ => format!("minecraft:potted_{item}"),
    }
}

/// Plant taken out of the pot block `potted` (without namespace).
pub(crate) fn plant_of_pot(potted: &str) -> String {
    let plant = potted.strip_prefix("potted_").unwrap_or(potted);
    match plant {
        "azalea_bush" | "flowering_azalea_bush" => format!("minecraft:{}", plant.trim_end_matches("_bush")),
        _ => format!("minecraft:{plant}"),
    }
}

/// States a used block turns to, shared by the server's own use and the client's prediction.
pub(crate) trait UsedStateRules: BlockReader {
    /// Door, trapdoor or fence gate `s` opened or closed by a player looking along `yaw`: a gate
    /// that faced them opens away from them.
    fn opened_by_hand(&self, s: u32, yaw: f32) -> u32 {
        let v = self.view();
        if v.kind(s) != Kind::FenceGate {
            return v.cycle(s, PropKey::Open);
        }
        if v.get_bool(s, PropKey::Open) {
            return v.set_bool(s, PropKey::Open, false);
        }
        let look = horizontal_facing(yaw);
        let turned = if v.facing(s) == look.opposite() { v.set_dir(s, PropKey::Facing, look) } else { s };
        v.set_bool(turned, PropKey::Open, true)
    }

    /// Cake `s` once a slice is eaten: air after the last one.
    fn cake_after_a_slice(&self, s: u32) -> u32 {
        let v = self.view();
        let bites = v.get_int(s, PropKey::Bites);
        if bites < 6 { v.set_int(s, PropKey::Bites, bites + 1) } else { self.air_state() }
    }

    /// Bell `s` hit on `face` at height `rel_y` of its block: on the side its attachment lets
    /// swing, never on top, below or above 0.8124.
    fn bell_struck_properly(&self, s: u32, face: Dir, rel_y: f64) -> bool {
        if face.axis() == 1 || rel_y > f64::from(0.8124f32) {
            return false;
        }
        let v = self.view();
        let facing = v.facing(s);
        match v.get(s, PropKey::Attachment).unwrap_or("floor") {
            "floor" => facing.axis() == face.axis(),
            "single_wall" | "double_wall" => facing.axis() != face.axis(),
            "ceiling" => true,
            _ => false,
        }
    }

    /// Item `id` places a block, and its placement context finds a cell for it: the clicked
    /// block replaced, or the neighbour on the clicked face (shape and survival rules aside).
    fn block_item_placeable(&self, id: &str, clicked: P, face: Dir, at: [f32; 3], sneaking: bool) -> bool {
        if id.is_empty() || self.table().block_id(rc_data::rules::placed_block(id)) == u16::MAX {
            return false;
        }
        let upper = at[1] > 0.5;
        self.replaceable_by(self.get(clicked), id, true, face, upper, sneaking)
            || self.replaceable_by(self.get(rel(clicked, face)), id, false, face, upper, sneaking)
    }
}

impl<T: BlockReader + ?Sized> UsedStateRules for T {}
