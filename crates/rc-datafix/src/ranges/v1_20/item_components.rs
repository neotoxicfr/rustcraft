//! Rule 3818.5: an item stack's free `tag` becomes typed `components`.

use std::fmt::{Debug, LowerExp};

use crate::ranges::v1_21_2::json::Json;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] =
    &[fallible_rule(3818, 5, Kind::ItemStack, tag_to_components).layouts(&[Kind::ItemStack]).whole()];

/// 3818.5: what is known of the `tag` becomes components, the rest one of them; `Count` is now
/// `count`. A stack without a name or a count stays in the old form for good.
fn tag_to_components(stack: &mut Nbt, _: &Step<'_>) -> Fixed {
    let item = stack.get("id").and_then(Nbt::as_str).map(|id| namespaced_id(id).into_owned());
    let count = stack.get("Count").and_then(as_i32);
    let (Some(item), Some(count)) = (item, count) else { return Ok(()) };
    remove(stack, "Count");
    let tag = remove(stack, "tag").unwrap_or_else(|| compound([]));
    let mut parts = Parts { tag, components: compound([]) };
    components_of_any_item(&item, &mut parts)?;
    components_of_item(&item, &mut parts)?;
    let Parts { tag, mut components } = parts;
    if !is_empty(&tag) {
        set(&mut components, "minecraft:custom_data", tag);
    }
    set(stack, "id", Nbt::String(item));
    set(stack, "count", Nbt::Int(count));
    if !is_empty(&components) {
        set(stack, "components", components);
    }
    Ok(())
}

/// A stack being converted: what is left of its tag, and the components made so far.
struct Parts {
    tag: Nbt,
    components: Nbt,
}

impl Parts {
    /// Takes a field out of the tag.
    fn take(&mut self, field: &str) -> Option<Nbt> {
        remove(&mut self.tag, field)
    }

    /// Sets a component, when there is a value for it.
    fn put(&mut self, component: &str, value: impl Into<Option<Nbt>>) {
        if let Some(value) = value.into() {
            set(&mut self.components, component, value);
        }
    }

    /// Moves a field of the tag to a component, as it is.
    fn move_to(&mut self, field: &str, component: &str) {
        let value = self.take(field);
        self.put(component, value);
    }

    /// [`Parts::move_to`], but the value `dropped` gives no component.
    fn move_unless(&mut self, dropped: &Nbt, field: &str, component: &str) {
        let value = self.take(field).filter(|value| value != dropped);
        self.put(component, value);
    }

    /// Gives back to the tag what is left of a field, unless nothing is.
    fn put_back(&mut self, field: &str, left: Nbt) {
        if !is_empty(&left) {
            set(&mut self.tag, field, left);
        }
    }
}

// ---- Fields of any item ----

fn components_of_any_item(item: &str, stack: &mut Parts) -> Fixed {
    // Parts of the tooltip hidden, one bit each: now a mark on the component itself.
    let flags = number(stack.take("HideFlags")).unwrap_or(0);
    let hidden = |bit: i32| flags & bit != 0;

    stack.move_unless(&Nbt::Int(0), "Damage", "minecraft:damage");
    stack.move_unless(&Nbt::Int(0), "RepairCost", "minecraft:repair_cost");
    stack.move_to("CustomModelData", "minecraft:custom_model_data");
    if let Some(mut state) = stack.take("BlockStateTag") {
        state_values_to_texts(&mut state);
        stack.put("minecraft:block_state", state);
    }
    stack.move_to("EntityTag", "minecraft:entity_data");
    block_entity(stack);
    if stack.take("Unbreakable").as_ref().and_then(as_f64).is_some_and(|flag| flag != 0.0) {
        stack.put("minecraft:unbreakable", in_tooltip(compound([]), hidden(4)));
    }
    enchantments(stack, "Enchantments", "minecraft:enchantments", hidden(1));
    if item == "minecraft:enchanted_book" {
        enchantments(stack, "StoredEnchantments", "minecraft:stored_enchantments", hidden(32));
    }
    display(item, stack, hidden(64));
    adventure_mode(stack, "CanDestroy", "minecraft:can_break", hidden(8))?;
    adventure_mode(stack, "CanPlaceOn", "minecraft:can_place_on", hidden(16))?;
    if let Some(modifiers) = stack.take("AttributeModifiers") {
        let modifiers = elements(Some(modifiers)).into_iter().map(attribute_modifier).collect();
        let modifiers = compound([("modifiers", Nbt::List(modifiers))]);
        stack.put("minecraft:attribute_modifiers", in_tooltip(modifiers, hidden(2)));
    }
    if let Some(trim) = stack.take("Trim") {
        stack.put("minecraft:trim", in_tooltip(trim, hidden(128)));
    }
    if hidden(32) {
        stack.put("minecraft:hide_additional_tooltip", compound([]));
    }
    Ok(())
}

/// `component`, marked when it is hidden from the item's tooltip.
fn in_tooltip(mut component: Nbt, hidden: bool) -> Nbt {
    if hidden {
        set(&mut component, "show_in_tooltip", Nbt::Byte(0));
    }
    component
}

/// The block state properties that are true or false: a number stood for them.
#[rustfmt::skip]
const FLAGS: &[&str] = &[
    "attached", "berries", "bloom", "bottom", "can_summon", "conditional", "cracked", "crafting", "disarmed", "down",
    "drag", "east", "enabled", "extended", "eye", "falling", "hanging", "has_book", "has_bottle_0", "has_bottle_1",
    "has_bottle_2", "has_record", "in_wall", "inverted", "lit", "locked", "north", "occupied", "open", "persistent",
    "powered", "short", "shrieking", "signal_fire", "slot_0_occupied", "slot_1_occupied", "slot_2_occupied",
    "slot_3_occupied", "slot_4_occupied", "slot_5_occupied", "snowy", "south", "triggered", "unstable", "up",
    "waterlogged", "west",
];

/// The values of a block state's properties are all texts now.
fn state_values_to_texts(state: &mut Nbt) {
    let Nbt::Compound(properties) = state else { return };
    for (name, value) in properties {
        if let Some(number) = as_f64(value) {
            let is_flag = FLAGS.contains(&name.as_str());
            *value = Nbt::String(if is_flag { (number != 0.0).to_string() } else { number_text(value) });
        }
    }
}

/// A number as Java prints it.
fn number_text(number: &Nbt) -> String {
    match *number {
        Nbt::Float(v) => decimal_text(v + 0.0, f64::from(v)),
        Nbt::Double(v) => decimal_text(v + 0.0, v),
        ref v => v.as_i64().unwrap_or_default().to_string(),
    }
}

/// A decimal (`value`: the same as a double) as Java prints it: with an exponent below a thousandth
/// and from ten million, and always a digit after the point.
fn decimal_text<T: Debug + LowerExp>(decimal: T, value: f64) -> String {
    if !value.is_finite() || value == 0.0 || (1e-3..1e7).contains(&value.abs()) {
        return format!("{decimal:?}").replace("inf", "Infinity");
    }
    let shortest = format!("{decimal:e}");
    // Two digits at least: the closest ones, which only differ for the smallest numbers of all.
    let text = if shortest.contains('.') { shortest } else { format!("{decimal:.1e}") };
    text.replace('e', "E")
}

/// The block entities whose `Items` are their content.
#[rustfmt::skip]
const CONTAINERS: &[&str] = &[
    "minecraft:barrel", "minecraft:blast_furnace", "minecraft:brewing_stand", "minecraft:campfire", "minecraft:chest",
    "minecraft:chiseled_bookshelf", "minecraft:crafter", "minecraft:dispenser", "minecraft:dropper",
    "minecraft:ender_chest", "minecraft:furnace", "minecraft:hopper", "minecraft:shulker_box", "minecraft:smoker",
    "minecraft:trapped_chest",
];

/// Takes the components out of the block entity of an item, by its own type; what is left of it is
/// a component as well, unless it is only a type.
fn block_entity(stack: &mut Parts) {
    let Some(mut data) = stack.take("BlockEntityTag") else { return };
    stack.put("minecraft:lock", remove(&mut data, "Lock"));
    if let Some(table) = remove(&mut data, "LootTable") {
        let mut loot = compound([("loot_table", table)]);
        let seed = remove(&mut data, "LootTableSeed").as_ref().and_then(as_i64).unwrap_or(0);
        if seed != 0 {
            set(&mut loot, "seed", Nbt::Long(seed));
        }
        stack.put("minecraft:container_loot", loot);
    }
    let kind = namespaced_id(text_or(&data, "id", "")).into_owned();
    match kind.as_str() {
        "minecraft:skull" => stack.put("minecraft:note_block_sound", remove(&mut data, "note_block_sound")),
        "minecraft:decorated_pot" => {
            stack.put("minecraft:pot_decorations", remove(&mut data, "sherds"));
            if let Some(item) = remove(&mut data, "item") {
                stack.put("minecraft:container", Nbt::List(vec![in_slot(0, item)]));
            }
        }
        "minecraft:banner" => {
            stack.put("minecraft:banner_patterns", remove(&mut data, "patterns"));
            if let Some(base) = number(remove(&mut data, "Base")) {
                stack.put("minecraft:base_color", text(name_of(DYES, base)));
            }
        }
        "minecraft:beehive" => stack.put("minecraft:bees", remove(&mut data, "bees")),
        kind if CONTAINERS.contains(&kind) => {
            let items = elements(remove(&mut data, "Items")).into_iter().map(|mut item| {
                let slot = number(remove(&mut item, "Slot")).unwrap_or(0);
                in_slot(slot as u8, item)
            });
            let items: Vec<Nbt> = items.collect();
            if !items.is_empty() {
                stack.put("minecraft:container", Nbt::List(items));
            }
        }
        _ => {}
    }
    let only_a_type = matches!(&data, Nbt::Compound(left) if left.iter().all(|(name, _)| name == "id"));
    if !only_a_type {
        stack.put("minecraft:block_entity_data", data);
    }
}

fn in_slot(slot: u8, item: Nbt) -> Nbt {
    compound([("slot", Nbt::Int(i32::from(slot))), ("item", item)])
}

/// A list of enchantments becomes their levels by name. One where none counts was a trick to have
/// the item shine, which has its own component.
fn enchantments(stack: &mut Parts, field: &str, component: &str, hidden: bool) {
    let old = stack.take(field);
    let was_there = old.is_some();
    let mut levels = compound([]);
    for enchantment in elements(old) {
        if let Some(id) = enchantment.get("id").and_then(Nbt::as_str)
            && let Some(level) = enchantment.get("lvl").and_then(as_i32)
            && level > 0
        {
            set(&mut levels, id, Nbt::Int(level.min(255)));
        }
    }
    let none = is_empty(&levels);
    if !none || hidden {
        stack.put(component, in_tooltip(compound([("levels", levels)]), hidden));
    }
    if none && was_there {
        stack.put("minecraft:enchantment_glint_override", Nbt::Byte(1));
    }
}

/// The color of leather that is not dyed.
const LEATHER: i32 = 0xa06540;

/// The name, the lore and the colors. Texts that are not strict JSON are lost.
fn display(item: &str, stack: &mut Parts, hidden_dye: bool) {
    let strict_json = |value: &Nbt| value.as_str().is_some_and(Json::is_strict);
    let mut display = stack.take("display").unwrap_or_else(|| compound([]));
    stack.put("minecraft:custom_name", remove(&mut display, "Name").filter(strict_json));
    if let Some(lore) = remove(&mut display, "Lore") {
        let lines = elements(Some(lore)).into_iter().filter(strict_json).collect();
        stack.put("minecraft:lore", Nbt::List(lines));
    }
    let color = number(remove(&mut display, "color"));
    if color.is_some() || hidden_dye {
        let dyed = compound([("rgb", Nbt::Int(color.unwrap_or(LEATHER)))]);
        stack.put("minecraft:dyed_color", in_tooltip(dyed, hidden_dye));
    }
    if let Some(Nbt::String(key)) = remove(&mut display, "LocName") {
        let name = Json::Object(vec![("translate".to_owned(), Json::Text(key))]);
        stack.put("minecraft:item_name", text(name.write(false)));
    }
    if item == "minecraft:filled_map" {
        stack.put("minecraft:map_color", remove(&mut display, "MapColor"));
    }
    stack.put_back("display", display);
}

/// The blocks an item can break, or be placed on, in adventure mode: one predicate each.
fn adventure_mode(stack: &mut Parts, field: &str, component: &str, hidden: bool) -> Fixed {
    if let Some(blocks) = stack.take(field) {
        let predicates = elements(Some(blocks)).iter().map(block_predicate).collect::<Result<Vec<_>, _>>()?;
        stack.put(component, in_tooltip(compound([("predicates", Nbt::List(predicates))]), hidden));
    }
    Ok(())
}

/// A predicate written `block[property=value]{tag}`. Like the game, cut at the first of each mark
/// anywhere in the text (a tag that holds another one is cut short), and fails on reversed ones.
fn block_predicate(old: &Nbt) -> Result<Nbt, &'static str> {
    let Some(old) = old.as_str() else { return Ok(old.clone()) };
    let (block, _) = old.split_at(old.find(['[', '{']).unwrap_or(old.len()));
    let mut predicate = compound([("blocks", text(trimmed(block)))]);
    if let (Some(from), Some(to)) = (old.find('['), old.find(']')) {
        let properties = old.get(from + 1..to).ok_or("a block predicate with reversed brackets")?;
        let mut state = compound([]);
        for (property, value) in properties.split(',').filter_map(|property| property.split_once('=')) {
            set(&mut state, trimmed(property), text(trimmed(value)));
        }
        set(&mut predicate, "state", state);
    }
    if let (Some(from), Some(to)) = (old.find('{'), old.find('}')) {
        let tag = old.get(from..to + 1).ok_or("a block predicate with reversed braces")?;
        set(&mut predicate, "nbt", text(tag));
    }
    Ok(predicate)
}

/// `text` without the spaces around it, in Java's sense: every control character is one.
fn trimmed(text: &str) -> &str {
    text.trim_matches(|c: char| c <= ' ')
}

fn attribute_modifier(mut old: Nbt) -> Nbt {
    let operations = &["add_value", "add_multiplied_base", "add_multiplied_total"];
    let operation = name_of(operations, int_or(&old, "Operation", 0));
    let mut new = compound([("name", text("")), ("amount", Nbt::Double(0.0)), ("operation", text(operation))]);
    let names = [("AttributeName", "type"), ("Slot", "slot"), ("UUID", "uuid"), ("Name", "name"), ("Amount", "amount")];
    move_fields(&mut old, &mut new, &names);
    new
}

// ---- Fields of one item ----

/// The fields only `item` gives a meaning to; on another one they are custom data.
fn components_of_item(item: &str, stack: &mut Parts) -> Fixed {
    let empty = Nbt::List(Vec::new());
    match item {
        "minecraft:crossbow" => {
            stack.take("Charged");
            stack.move_unless(&empty, "ChargedProjectiles", "minecraft:charged_projectiles");
        }
        "minecraft:bundle" => stack.move_unless(&empty, "Items", "minecraft:bundle_contents"),
        "minecraft:filled_map" => {
            stack.move_to("map", "minecraft:map_id");
            map_decorations(stack)?;
        }
        "minecraft:potion" | "minecraft:splash_potion" | "minecraft:lingering_potion" | "minecraft:tipped_arrow" => {
            potion_contents(stack);
        }
        "minecraft:writable_book" => {
            if let Some(pages) = book_pages(stack) {
                stack.put("minecraft:writable_book_content", compound([("pages", pages)]));
            }
        }
        "minecraft:written_book" => written_book(stack),
        "minecraft:suspicious_stew" => stack.move_to("effects", "minecraft:suspicious_stew_effects"),
        "minecraft:debug_stick" => stack.move_to("DebugProperty", "minecraft:debug_stick_state"),
        "minecraft:pufferfish_bucket"
        | "minecraft:salmon_bucket"
        | "minecraft:cod_bucket"
        | "minecraft:tropical_fish_bucket"
        | "minecraft:axolotl_bucket"
        | "minecraft:tadpole_bucket" => bucketed_entity(stack),
        "minecraft:goat_horn" => stack.move_to("instrument", "minecraft:instrument"),
        "minecraft:knowledge_book" => stack.move_to("Recipes", "minecraft:recipes"),
        "minecraft:compass" => lodestone(stack),
        "minecraft:firework_rocket" => firework_rocket(stack),
        "minecraft:firework_star" => {
            if let Some(mut star) = stack.take("Explosion") {
                stack.put("minecraft:firework_explosion", explosion(star.clone()));
                for field in ["Type", "Colors", "FadeColors", "Trail", "Flicker"] {
                    remove(&mut star, field);
                }
                stack.put_back("Explosion", star);
            }
        }
        "minecraft:player_head" => {
            let owner = stack.take("SkullOwner");
            stack.put("minecraft:profile", owner.as_ref().map(owner_to_profile));
        }
        _ => {}
    }
    Ok(())
}

/// The marks of a map, by the number they were saved as.
#[rustfmt::skip]
const MAP_DECORATIONS: &[&str] = &[
    "player", "frame", "red_marker", "blue_marker", "target_x", "target_point", "player_off_map", "player_off_limits",
    "mansion", "monument", "banner_white", "banner_orange", "banner_magenta", "banner_light_blue", "banner_yellow",
    "banner_lime", "banner_pink", "banner_gray", "banner_light_gray", "banner_cyan", "banner_purple", "banner_blue",
    "banner_brown", "banner_green", "banner_red", "banner_black", "red_x", "village_desert", "village_plains",
    "village_savanna", "village_snowy", "village_taiga", "jungle_temple", "swamp_hut",
];

/// A map's list of marks becomes a compound, by `id`: the first one of each.
fn map_decorations(stack: &mut Parts) -> Fixed {
    let mut decorations = compound([]);
    for old in elements(stack.take("Decorations")) {
        let id = match old.get("id") {
            None => "",
            Some(Nbt::String(id)) => id.as_str(),
            Some(_) => return Err("a map decoration whose id is not a text"),
        };
        if decorations.get(id).is_none() {
            let decoration = compound([
                ("type", text(name_of(MAP_DECORATIONS, int_or(&old, "type", 0)))),
                ("x", Nbt::Double(double_or(&old, "x", 0.0))),
                ("z", Nbt::Double(double_or(&old, "z", 0.0))),
                ("rotation", Nbt::Float(double_or(&old, "rot", 0.0) as f32)),
            ]);
            set(&mut decorations, id, decoration);
        }
    }
    if !is_empty(&decorations) {
        stack.put("minecraft:map_decorations", decorations);
    }
    Ok(())
}

fn potion_contents(stack: &mut Parts) {
    let mut contents = compound([]);
    if let Some(Nbt::String(potion)) = stack.take("Potion")
        && potion != "minecraft:empty"
    {
        set(&mut contents, "potion", Nbt::String(potion));
    }
    let names = [("CustomPotionColor", "custom_color"), ("custom_potion_effects", "custom_effects")];
    move_fields(&mut stack.tag, &mut contents, &names);
    if !is_empty(&contents) {
        stack.put("minecraft:potion_contents", contents);
    }
}

fn written_book(stack: &mut Parts) {
    let pages = book_pages(stack);
    let (title, filtered) = (stack.take("title"), stack.take("filtered_title"));
    let title = filterable(title.as_ref().and_then(Nbt::as_str), filtered.as_ref().and_then(Nbt::as_str));
    let mut book = compound([("title", title)]);
    let names = [("author", "author"), ("resolved", "resolved"), ("generation", "generation")];
    move_fields(&mut stack.tag, &mut book, &names);
    if let Some(pages) = pages {
        set(&mut book, "pages", pages);
    }
    stack.put("minecraft:written_book_content", book);
}

/// The pages of a book, each with its filtered text, kept apart until now under the page's number;
/// `None` when it has no page.
fn book_pages(stack: &mut Parts) -> Option<Nbt> {
    let pages = elements(stack.take("pages"));
    let filtered = stack.take("filtered_pages").unwrap_or_else(|| compound([]));
    let page = |(number, page): (usize, &Nbt)| {
        let filtered = filtered.get(&number.to_string()).map(|text| text.as_str().unwrap_or_default());
        filterable(page.as_str(), filtered)
    };
    let new: Vec<Nbt> = pages.iter().enumerate().map(page).collect();
    if new.is_empty() { None } else { Some(Nbt::List(new)) }
}

/// A text players wrote, and what a filter made of it.
fn filterable(raw: Option<&str>, filtered: Option<&str>) -> Nbt {
    let mut new = compound([("raw", text(raw.unwrap_or_default()))]);
    if let Some(filtered) = filtered {
        set(&mut new, "filtered", text(filtered));
    }
    new
}

/// What a bucket keeps of the animal in it.
fn bucketed_entity(stack: &mut Parts) {
    let mut entity = compound([]);
    for field in [
        "NoAI",
        "Silent",
        "NoGravity",
        "Glowing",
        "Invulnerable",
        "Health",
        "Age",
        "Variant",
        "HuntingCooldown",
        "BucketVariantTag",
    ] {
        move_fields(&mut stack.tag, &mut entity, &[(field, field)]);
    }
    if !is_empty(&entity) {
        stack.put("minecraft:bucket_entity_data", entity);
    }
}

/// The lodestone a compass points to; without both its place and its dimension it has none.
fn lodestone(stack: &mut Parts) {
    let (pos, dimension) = (stack.take("LodestonePos"), stack.take("LodestoneDimension"));
    if pos.is_none() && dimension.is_none() {
        return;
    }
    let tracked = bool_or(&stack.tag, "LodestoneTracked", true);
    stack.take("LodestoneTracked");
    let mut tracker = compound([]);
    if let (Some(pos), Some(dimension)) = (pos, dimension) {
        set(&mut tracker, "target", compound([("pos", pos), ("dimension", dimension)]));
    }
    if !tracked {
        set(&mut tracker, "tracked", Nbt::Byte(0));
    }
    stack.put("minecraft:lodestone_tracker", tracker);
}

fn firework_rocket(stack: &mut Parts) {
    let Some(mut fireworks) = stack.take("Fireworks") else { return };
    let explosions = elements(remove(&mut fireworks, "Explosions")).into_iter().map(explosion).collect();
    let flight = number(remove(&mut fireworks, "Flight")).unwrap_or(0) as i8;
    let new = compound([("explosions", Nbt::List(explosions)), ("flight_duration", Nbt::Byte(flight))]);
    stack.put("minecraft:fireworks", new);
    stack.put_back("Fireworks", fireworks);
}

fn explosion(mut explosion: Nbt) -> Nbt {
    let shapes = &["small_ball", "large_ball", "star", "creeper", "burst"];
    let shape = name_of(shapes, number(remove(&mut explosion, "Type")).unwrap_or(0));
    set(&mut explosion, "shape", text(shape));
    rename(&mut explosion, "Colors", "colors");
    rename(&mut explosion, "FadeColors", "fade_colors");
    rename(&mut explosion, "Trail", "has_trail");
    rename(&mut explosion, "Flicker", "has_twinkle");
    explosion
}

/// The owner of a head, a name or an old profile, as a profile. Rule 3820 does the same to the
/// skulls placed in the world.
pub(crate) fn owner_to_profile(owner: &Nbt) -> Nbt {
    let mut profile = compound([]);
    let name = owner.as_str().unwrap_or_else(|| text_or(owner, "Name", ""));
    // An empty name is a valid one.
    if name.len() <= 16 && name.bytes().all(|c| c.is_ascii_graphic()) {
        set(&mut profile, "name", text(name));
    }
    if let Some(id) = owner.get("Id") {
        set(&mut profile, "id", id.clone());
    }
    if let Some(Nbt::Compound(lists)) = owner.get("Properties")
        && !lists.is_empty()
    {
        let mut lists = lists.clone();
        sort_like_the_game(&mut lists, 16);
        let mut properties = Vec::new();
        for (name, list) in lists {
            for old in elements(Some(list)) {
                let mut new = compound([("name", text(name.as_str())), ("value", text(text_or(&old, "Value", "")))]);
                if let Some(signature) = old.get("Signature").and_then(Nbt::as_str) {
                    set(&mut new, "signature", text(signature));
                }
                properties.push(new);
            }
        }
        set(&mut profile, "properties", Nbt::List(properties));
    }
    profile
}

// ---- Values ----

/// The sixteen dyes, by their number.
#[rustfmt::skip]
pub(crate) const DYES: &[&str] = &[
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple",
    "blue", "brown", "green", "red", "black",
];

/// The name of a number among `names`: the first one stands for any number they do not have.
pub(crate) fn name_of(names: &[&'static str], number: i32) -> &'static str {
    let at = usize::try_from(number).ok().filter(|at| *at < names.len()).unwrap_or(0);
    names.get(at).copied().unwrap_or_default()
}

fn is_empty(value: &Nbt) -> bool {
    matches!(value, Nbt::Compound(fields) if fields.is_empty())
}

fn number(value: Option<Nbt>) -> Option<i32> {
    value.as_ref().and_then(as_i32)
}

/// The elements of a list or of a number array, none for any other value.
fn elements(value: Option<Nbt>) -> Vec<Nbt> {
    let Some(mut value) = value else { return Vec::new() };
    array_to_list(&mut value);
    if let Nbt::List(items) = value { items } else { Vec::new() }
}

/// Moves the fields of `from` that are there to `to`, under their new names.
fn move_fields(from: &mut Nbt, to: &mut Nbt, names: &[(&str, &str)]) {
    for (old, new) in names {
        if let Some(value) = remove(from, old) {
            set(to, new, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::snbt::nbt;
    use crate::{Context, Failure, FileKind, Outcome, convert};

    /// What the game's converter writes for a block state's numbers.
    #[test]
    fn numbers_are_written_like_java_writes_them() {
        let double = |v: f64| number_text(&Nbt::Double(v));
        assert_eq!([1.0, -0.0, 1e-3, 9999999.0].map(double), ["1.0", "0.0", "0.001", "9999999.0"]);
        assert_eq!([1e-4, 1e7, 123456789.0].map(double), ["1.0E-4", "1.0E7", "1.23456789E8"]);
        assert_eq!([-5e-5, 1e23, f64::MAX].map(double), ["-5.0E-5", "1.0E23", "1.7976931348623157E308"]);
        assert_eq!([1, 2, 4].map(|bits| double(f64::from_bits(bits))), ["4.9E-324", "9.9E-324", "2.0E-323"]);
        let float = |v: f32| number_text(&Nbt::Float(v));
        assert_eq!([0.1, 1e-3, 16777216.0].map(float), ["0.1", "0.001", "1.6777216E7"]);
        assert_eq!([1, 2].map(|bits| float(f32::from_bits(bits))), ["1.4E-45", "2.8E-45"]);
        assert_eq!([Nbt::Byte(-1), Nbt::Long(i64::MAX)].map(|v| number_text(&v)), ["-1", "9223372036854775807"]);
    }

    /// The malformed values that stop the game's conversion stop ours, at this rule; the ones close
    /// to them do not.
    #[test]
    fn malformed_values_stop_the_conversion_where_the_games_stops() {
        let outcome = |item: &str, tag: &str| {
            let player = format!(r#"{{Inventory: [{{id: "{item}", Count: 1b, tag: {tag}}}]}}"#);
            convert(FileKind::Player, &mut nbt(&player), 3818, 3819, &Context::default())
        };
        for (item, tag) in [
            ("stick", r#"{CanDestroy: ["stone]a[b"]}"#),
            ("stick", r#"{CanDestroy: ["stone]["]}"#),
            ("stick", r#"{CanPlaceOn: ["stone}a{b"]}"#),
            ("filled_map", "{Decorations: [{id: 5}]}"),
        ] {
            let outcome = outcome(item, tag);
            let here = matches!(outcome, Outcome::Failed(Failure { version: 3818, step: 5, .. }));
            assert!(here, "{item} {tag}: {outcome:?}");
        }
        for (item, tag) in
            [("stick", r#"{CanPlaceOn: ["stone}{", "a[b", "a]"]}"#), ("stick", "{Decorations: [{id: 5}]}")]
        {
            assert_eq!(outcome(item, tag), Outcome::Upgraded(3818), "{item} {tag}");
        }
    }
}
