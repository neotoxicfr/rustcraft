//! Rules on the world's saved data, among 4081 to 4311.

use super::entities::join_position;
use crate::SavedData;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(4180, 0, Kind::LevelSummary, |level, _| remove_feature_flags(level, &["minecraft:winter_drop"])),
    rule(4297, 0, Kind::SavedData(SavedData::Tickets), forced_chunks_to_tickets),
    rule(4309, 0, Kind::SavedData(SavedData::Raids), raids_field_names),
    rule(4309, 0, Kind::SavedData(SavedData::Tickets), unpack_ticket_positions).nth(1),
    fallible_rule(4311, 0, Kind::Advancements, |file, _| rename_advancements(file, USE_LODESTONE)),
];

/// 4297: the positions of the forced chunks become tickets.
fn forced_chunks_to_tickets(file: &mut Nbt, _: &Step<'_>) {
    let Some(data) = field_mut(file, "data") else { return };
    let Some(forced) = remove(data, "Forced") else { return };
    // One entry that is no number, and none of them counts.
    let positions: Option<Vec<i64>> = elements(Some(&forced)).iter().map(as_i64).collect();
    let ticket = |position: i64| {
        compound([
            ("type", text("minecraft:forced")),
            ("level", Nbt::Int(31)),
            ("ticks_left", Nbt::Long(0)),
            ("chunk_pos", Nbt::Long(position)),
        ])
    };
    set(data, "tickets", Nbt::List(positions.unwrap_or_default().into_iter().map(ticket).collect()));
}

/// The fields of a raid that take a new name.
const RAID_FIELDS: &[(&str, &str)] = &[
    ("Id", "id"),
    ("Started", "started"),
    ("Active", "active"),
    ("TicksActive", "ticks_active"),
    ("BadOmenLevel", "raid_omen_level"),
    ("GroupsSpawned", "groups_spawned"),
    ("PreRaidTicks", "cooldown_ticks"),
    ("PostRaidTicks", "post_raid_ticks"),
    ("TotalHealth", "total_health"),
    ("NumGroups", "group_count"),
    ("Status", "status"),
    ("HeroesOfTheVillage", "heroes_of_the_village"),
];

/// 4309: the raids and their fields take their new names.
fn raids_field_names(file: &mut Nbt, _: &Step<'_>) {
    let Some(data) = field_mut(file, "data") else { return };
    if let Some(raids) = remove(data, "Raids") {
        let mut raids = into_elements(Some(raids));
        for raid in &mut raids {
            join_position(raid, ["CX", "CY", "CZ"], "center");
            RAID_FIELDS.iter().for_each(|(old, new)| rename(raid, old, new));
        }
        set(data, "raids", Nbt::List(raids));
    }
    rename(data, "Tick", "tick");
    rename(data, "NextAvailableID", "next_id");
}

/// 4309: a ticket's chunk is no longer packed in one number (x in the low half): `[x, z]`.
fn unpack_ticket_positions(file: &mut Nbt, _: &Step<'_>) {
    let Some(data) = field_mut(file, "data") else { return };
    let Some(tickets) = remove(data, "tickets") else { return };
    let mut tickets = into_elements(Some(tickets));
    for position in tickets.iter_mut().filter_map(|ticket| field_mut(ticket, "chunk_pos")) {
        let packed = as_i64(position).unwrap_or(0);
        *position = Nbt::IntArray(vec![packed as i32, (packed >> 32) as i32]);
    }
    set(data, "tickets", Nbt::List(tickets));
}

/// 4311: the lodestone advancement moved to another tab.
const USE_LODESTONE: Renames = &[("minecraft:nether/use_lodestone", "minecraft:adventure/use_lodestone")];
