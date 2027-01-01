//! Rust singleplayer (`docs/architecture.md` § 14): server integrated into the client, in the same process.
//! Reading and writing worlds in the official game's format (`docs/specs/anvil-world.md`),
//! tick loop and player (`docs/specs/integrated-server.md`). No graphics dependency.

// Test scripts read their settings directly (at launch, off the hot path). The game
// code stays checked: the clippy pass without `cfg(test)` forbids any read outside rc_data::env_*!.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod blocks;
mod fluid_use;
mod player_footsteps; // footsteps of a player as the others hear them
mod arm_swing; // the arm swing of a player: when one may start, who sees it
pub mod chunk;
mod biome_rerun; // the step the chunks of worlds older than 26.4 go through again as they are read
mod chunk_disk;
mod stored_light; // the game's reading of a chunk's light sheets, shared by every server reader
mod relight_on_load; // light of the chunks saved without it
mod light_async; // the end-of-tick relight on its own thread, joined before the first reader of its outputs
pub mod debug_chunks;
pub mod debug_report;
pub mod demo;
pub mod gen_debug;
pub mod generation;
pub mod generation_nbt;
pub mod generation_timing;
pub mod input;
pub mod level;
mod loader;
pub mod lock;
mod lz4_blocks; // chunk streams of a server set to LZ4
pub mod mem_stats;
pub mod nbtio;
pub mod newworld;
mod play;
mod aimable; // entities a player can aim at (brush, boat placement)
mod building_blockers; // entities in the way of a block placement or a mob spawn
mod spectator_camera; // a spectator's camera on an entity: followed, given back on sneak, death, mode or teleport
#[cfg(test)]
mod spectator_camera_tests;
#[cfg(test)]
mod old_world_tests; // worlds of older versions: converted as read, never overwritten when too old
mod solid_entities; // the solid entities (shulkers, still happy ghasts) in the server's free-room tests
#[cfg(test)]
mod solid_entities_tests;
pub mod placement_prediction; // the client's block placement at the click, with the server's rules
pub mod component_test; // component conditions of the item definitions, with the server's predicates
pub mod click_prediction; // the client's reaction to a right click on a block, with the server's states
pub mod item_on_block_prediction; // what the held item then does to the block, for the client
mod neighbour_shapes; // the blocks around a change of the client, reshaped by the client itself
pub mod entity_use_prediction; // the client's reaction to a right click on an entity, with the server's tables
#[cfg(test)]
mod placement_prediction_tests;
#[cfg(test)]
mod movement_collisions_tests; // movements against the solid entities, one test per family of sites
pub mod player;
pub mod prep;
pub mod region;
pub mod registries;
mod save;
pub mod server;
pub mod states;
pub mod storage;
pub mod storage_alerts; // chunks not read or written, disk nearly full: told to the host
mod chunk_entities; // entities a chunk brings itself (worlds of 1.16.5 and older, structures)
mod unread_chunks; // chunks the disk failed to give: read again until it does
pub mod version_info;
pub mod world;
// W8a: equipment attributes, client packets specific to singleplayer.
pub mod attrs;
pub mod contact; // G5-F02e: crossed blocks, enchanted boots
mod footing; // steps of the vehicles, bounces heard
mod vehicle_contacts; // what boats and minecarts bump into, the players that push them
mod solo_packets;
mod tech_blocks; // G6-F14: structure, jigsaw and test blocks, live templates
#[cfg(test)]
mod tests_g6f14;
mod gametest; // G3-F06: test instances, environments, `/test` runner
#[cfg(test)]
mod tests_g3f06;
// Survival loop (milestone 2, S2).
pub mod book;
pub mod containers;
pub mod datapack;
pub mod packs;
mod world_presets; // world types, flat presets and biomes offered by the creation screen, data packs included
mod pack_types; // dimension types, biomes and timelines in force, data packs included
pub mod pack_check;
pub mod drops;
mod block_loot;
mod display; // G5-F05: display and interaction entities
pub mod life;
pub mod items;
pub mod item_use;
pub mod loot;
pub mod menus;
pub mod netstack;
pub mod recipes;
pub mod rng;
pub mod vitals;
pub(crate) mod inside_blocks; // G5-F02a: shared crossed-block pass
pub(crate) mod usercache; // L9-COMBAT: profile name cache (`usercache.json`)
pub mod weather;
pub(crate) mod waypoints; // locator bar waypoints: transmitters, receivers, connections
#[cfg(test)]
mod waypoints_tests;
pub(crate) mod world_clocks; // clocks of the world_clock registry: pace, time packets, save file
pub mod tickrate;
mod tick_stages; // composition of the slowest ticks (`RUSTCRAFT_PERFLOG_STAGES`)
mod helper_pool; // short parallel jobs of the server, on threads kept apart from chunk generation
// Mobs (S4).
pub mod mobs;
mod common_fields;
mod zone_loading; // chunks loaded around the players without being sent to them
mod walk; // L10-ORDER: one entity walk for every family, in list order
mod rides; // riders and vehicles of every kind of entity
mod loose_tracking; // who sees the entities that are only shown and hidden (clouds, fangs, primed TNT…)
pub(crate) mod decoration;
// Dimensions and portals (S6).
pub(crate) mod dims;
mod portal;
mod portal_site;
pub(crate) mod portal_shape;
mod respawn;
// Effects, potions, enchanting, stations, loot chests (S7).
pub mod brewing;
pub mod effects;
mod env_attr;
pub mod enchanting;
pub mod lootchest;
mod lootfn;
pub mod potions;
pub mod special;
pub mod stations;
mod stations_srv;
mod beacon; // G5-F11: beacon
pub(crate) mod tag_bits; // C6-M02: block tags as bits
mod crafter; // G5-F11: crafter menu
#[cfg(test)]
mod tests_beacon_crafter_recipe_book;
#[cfg(test)]
mod tests_debug_report; // F3 values answered by the server
#[cfg(test)]
mod tests_ecarts_m29; // F3 views and lines of the server's chunks
#[cfg(test)]
mod tests_g4f09; // G4-F09: turtle helmet, 1.21 effects, hurt sound, statistics
#[cfg(test)]
mod tests_g4f12; // G4-F12: iron and copper golems
#[cfg(test)]
mod tests_g5f02c; // G5-F02c: fall (wind charge, per-block rules, multiplier, sound, dust)
#[cfg(test)]
mod tests_g5f02e; // G5-F02e: contacts with crossed blocks, enchanted boots
#[cfg(test)]
mod tests_ecarts_m01; // falls forgotten or taken, gliding, movement known on a mount, blocks the box touches
#[cfg(test)]
mod tests_ecarts_m02; // clicks on a block: block then item, triggers, limits, spectators, lecterns
#[cfg(test)]
mod tests_ecarts_m03; // clicks on a block foreseen by the client, shapes around a change
#[cfg(test)]
mod tests_ecarts_m04; // hoppers on double chests and shelves, dispensers on mobs, stands and rails
#[cfg(test)]
mod tests_ecarts_cp11; // recipes, stations, loot and fishing: what the comparison with the game showed
#[cfg(test)]
mod tests_ecarts_m14; // clicks and care on the mobs: babies from an egg, leftovers, orbs, reach, vibrations
#[cfg(test)]
mod tests_ecarts_m15; // vex, shulker, silent mobs, warden, fangs, structure starts on disk
#[cfg(test)]
mod tests_ecarts_cp02r; // cubes, rabbit, ominous item spawner, guardians, blown-up TNT, tiny movements
#[cfg(test)]
mod tests_ecarts_m17; // projectiles in blocks, everything they hit, bobber, dragon's breath, lightning
mod thorns; // G5-F02d: player thorns
mod tests_g5f02d;
mod tests_g5f05; // G5-F05: orbs, ground items, displays, interaction, marker
#[cfg(test)]
mod tests_kept_entity_chunks; // kept compounds: dirty chunk on change, refiled on chunk change
mod ench_fx; // G5-F04: enchantment effects (protection, armor effectiveness, after-hit effects)
mod mace; // G5-F04: smash attack
mod player_spear; // the player's spear: stab, charge of a held use
mod spear_objects; // what a spear does to everything that is neither a mob nor a player
#[cfg(test)]
mod tests_g5f04;
#[cfg(test)]
mod tests_damage_tag_names; // short damage tag and damage type names, read in `minecraft`
pub mod randsrc;
// Commands (S5).
pub mod commands;
// Advancements and statistics (S9).
pub mod progress;
pub(crate) mod sound_word; // sounds named by data: a registry entry, or one described in place
mod resource_id; // identifiers compared and completed with their default namespace, without allocating
pub mod stats;
pub mod score_criteria;
// Local network (S9).
pub mod lan;
// Points of interest (F05).
pub mod poi;
// Player projectiles, fishing, sealed loot read by redstone (S8).
mod lootseal;
pub mod maps;
pub mod projectiles;
mod eye_of_ender;
pub(crate) mod brush;
// Minecarts (G5-F06).
pub mod minecart;
pub mod boat; // boats and rafts, a kind of the minecarts' vehicle structure

pub use blocks::adventure::value_rank;
pub use blocks::entities::block_entity_id;
pub use blocks::fluid::shape_face_full;
pub use blocks::piston_plan::{MovingBlock, PistonReplay, PistonWorld, ReplayOp, ReplayWorld};
pub use blocks::redstone::{button_sound, openable_sound_name};
pub use server::{Handle, Options, start, start_in_language};

/// Tests on the game's allocator (mimalloc, that of `rc-app`). With Windows' system heap,
/// the simultaneous server openings of the suite (unpacked jar, generation) stalled the
/// whole process for tens of seconds, processor almost idle. Feature `memstats`: the same
/// allocator behind an allocation counter (`bench_kit`).
#[cfg(all(test, not(feature = "memstats")))]
#[global_allocator]
static TEST_ALLOC: test_alloc::Counting = test_alloc::Counting;

/// The tests' allocator counts the allocations of each thread (each test has its own), so that
/// a test can prove a path does not allocate.
#[cfg(test)]
pub(crate) mod test_alloc {
    use std::alloc::{GlobalAlloc, Layout};
    use std::cell::Cell;

    thread_local! {
        static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
        static REQUESTED_BYTES: Cell<u64> = const { Cell::new(0) };
    }

    /// Allocations made by the current thread so far.
    pub(crate) fn allocations() -> u64 {
        ALLOCATIONS.with(Cell::get)
    }

    /// Bytes the current thread asked the allocator for so far (frees not subtracted): the heap
    /// of a value is what its copy asks for.
    pub(crate) fn requested_bytes() -> u64 {
        REQUESTED_BYTES.with(Cell::get)
    }

    /// One allocation of `bytes` by the current thread (called by the allocator in place: `Counting`,
    /// or that of `bench_kit` with the `memstats` feature).
    pub(crate) fn count(bytes: usize) {
        let _ = ALLOCATIONS.try_with(|c| c.set(c.get() + 1));
        let _ = REQUESTED_BYTES.try_with(|c| c.set(c.get() + bytes as u64));
    }

    pub(crate) struct Counting;

    // Delegates to mimalloc; the counters are const-initialised thread-locals (no allocation,
    // no destructor), safe to touch from inside the allocator.
    #[allow(unsafe_code)]
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count(layout.size());
            // SAFETY: same contract as the caller's, passed on unchanged.
            unsafe { mimalloc::MiMalloc.alloc(layout) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            count(layout.size());
            // SAFETY: same contract as the caller's, passed on unchanged.
            unsafe { mimalloc::MiMalloc.alloc_zeroed(layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            count(new_size.saturating_sub(layout.size()));
            // SAFETY: same contract as the caller's, passed on unchanged.
            unsafe { mimalloc::MiMalloc.realloc(ptr, layout, new_size) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: same contract as the caller's, passed on unchanged.
            unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_s2;
#[cfg(test)]
mod newworld_tests;
#[cfg(test)]
mod chunk_disk_tests;
#[cfg(test)]
mod disk_read_threads_tests; // which threads read the saved chunks: never the shared pool in the tick
#[cfg(test)]
mod portal_tests;
#[cfg(test)]
mod portal_search_tests; // the portal chosen without reading chunks again, the exit of an End gateway
#[cfg(test)]
mod portal_site_tests;
#[cfg(test)]
mod tests_s7;
#[cfg(test)]
mod tests_s8;
#[cfg(test)]
mod parity_tests;
#[cfg(test)]
mod tests_tick;
#[cfg(test)]
mod tests_w8a;
#[cfg(test)]
mod tests_air;
#[cfg(test)]
mod tests_opt;
#[cfg(test)]
mod tests_c6m02;
#[cfg(test)]
mod collision_walk_tests;
#[cfg(test)]
mod tests_ecarts_m06;
#[cfg(test)]
mod tests_light_update_sections;
#[cfg(test)]
mod tests_solo_relight_cut;
#[cfg(test)]
mod jar_index_tests;
#[cfg(test)]
mod tests_w8c;
#[cfg(test)]
mod tests_g3f02;
#[cfg(test)]
mod tests_item_use;
#[cfg(test)]
mod tests_g3f03;
#[cfg(test)]
mod tests_g6f11;
#[cfg(test)]
mod tests_g3f11;
#[cfg(test)]
mod tests_every_block; // every block and item of the installed game placed, used and ticked
#[cfg(test)]
mod tests_g3f13;
#[cfg(test)]
mod tests_chunk_tickets; // pearl and fight tickets, state kept with its dimension
#[cfg(test)]
mod tests_ecarts_m24; // saves: LZ4 chunks, storage failures told to the host, level.dat, damaged player file
#[cfg(test)]
mod tests_ecarts_zs1; // living zone around the players on every view and simulation distance
#[cfg(test)]
mod tests_ecarts_zs2; // the whole square loaded around the players, sent or not
#[cfg(test)]
mod compare_guest; // players who come by the network in a scene of `compare_probe`
#[cfg(test)]
mod compare_probe; // scenes of the reference server played here, same record (`tools/compare`)
#[cfg(test)]
mod compare_worldgen; // new terrain in the order the reference decorated it (`tools/compare`)
#[cfg(test)]
mod compare_probe_tests; // the probe itself: repeatable, seeds, numbers, imposed values, mistakes
#[cfg(test)]
mod tests_entity_tick_order; // one entity walk, every kind in the order of arrival
#[cfg(test)]
mod bench_l10order; // L10-ORDER: server tick with 1,000 entities of five families
#[cfg(test)]
mod tests_ground_items; // ground items and orbs: pickup and recycled bodies, both ways of each switch
#[cfg(test)]
mod bench_ground_items; // ground items: merges of a dropped pile, births and removals per tick
#[cfg(test)]
mod bench_kit; // common kit of the micro-benches: flat world, perf pack, timed ticks, `[bench]` lines
#[cfg(test)]
mod bench_free_room; // free-room tests with their solid entities: index, whole-list walk, blocks alone
#[cfg(test)]
mod bench_movement_collisions; // a mob's movement on the plain world against the world made for it
#[cfg(test)]
mod bench_spawn_obstruction; // the default spawn obstruction test with and without its entities
#[cfg(test)]
mod bench_spear_reach_search; // the player's spear search among 1,000 mobs, with and without its search box
#[cfg(test)]
mod bench_datapack_tick; // tick of the bench's `datapack` scene (crowd, #tick workload, command blocks)
#[cfg(test)]
mod bench_path_search; // mob path search on the village of the bench model world, each lead alone
#[cfg(test)]
mod bench_scores; // scoreboard switches: writes over every holder, save, entity removals, team lookups
#[cfg(test)]
mod bench_function_tick; // command switches: functions per tick, macros, command blocks, schedule, parse
#[cfg(test)]
mod bench_command_suggestions; // suggestion requests: tree shared, lists deduplicated in one pass, criteria kept
#[cfg(test)]
mod bench_selectors; // selector switches: one search, the quadratic `execute as … at @s`, families, `@s`
#[cfg(test)]
mod bench_player_selectors; // `@a`, `@p`, names and player options, alone and with seven LAN guests
#[cfg(test)]
mod bench_execute_across_worlds; // `execute` steps in one world, with an empty or a holding other world
#[cfg(test)]
mod bench_data_world_slot_commands; // silent replies, a large storage, filtered fill, container slots, particles
#[cfg(test)]
mod bench_spawner_blocks; // trial spawners, vaults, monster spawners, natural spawn pass, structure lists
#[cfg(test)]
mod tests_menu_switches; // menu switches: open chest fed and drained by hoppers, every combination
#[cfg(test)]
mod bench_menus; // menus: broadcast with a full inventory, open chest re-read, clicks
#[cfg(test)]
mod bench_advancement_triggers; // advancement switches: inventory and recipe indexes, location, file and tree loading
#[cfg(test)]
mod bench_tnt_heap; // mass explosion: 1,728 TNT blocks set off at once, visible parts and object pass
#[cfg(test)]
mod bench_visible_part; // visible part of 1 to 1,000 explosion targets, per call and together
#[cfg(test)]
mod bench_player_effect_data; // player effect data: sync of the particle list and ambient flag, spectator tick
#[cfg(test)]
mod tests_pack_worlds; // worlds under data packs: terrain, dimensions, types, creation, reload
#[cfg(test)]
mod tests_perf_pack; // the scene bench's `perf` data pack compiles with our command parser
#[cfg(test)]
mod tests_test_map; // the test map's data pack builds a complete, lasting map (docs/test-map.md)
#[cfg(test)]
mod tests_g4f08; // G4-F08: shulker push, TNT, sulfur cube, creaking, warden, smaller mob gaps
#[cfg(test)]
mod tests_g3f08; // G3-F08: compute, posteffect, fetchprofile, attribute reset, loot targets
#[cfg(test)]
mod tests_ecarts_m18; // shulker box lids, End crystals and armor stands pushed
#[cfg(test)]
mod tests_ecarts_m22; // loot of blocks nobody breaks, looting, names, what predicates read, attributes
#[cfg(test)]
mod tests_l10ent; // L10-ENT: pistons and shulkers on stands, mannequins, minecarts; item fields; raids per dimension
#[cfg(test)]
mod tests_combat_and_entity_commands; // smash and wind reach, hurt trigger, stand attributes, summon, profile cache
#[cfg(test)]
mod tests_ecarts_m23; // brush aim, boats placed from inside an entity, frames, bees in and out of a hive
#[cfg(test)]
mod tests_ecarts_m11; // hardcore death, waking of a sleeper, equip sounds of the swap key, player boxes
#[cfg(test)]
mod tests_ecarts_m13; // items used by creatures: start and end, food and drink, spears
#[cfg(test)]
mod tests_ecarts_m12; // combat: allies, critical hits, totems, absorption, credit of a death, pushes
#[cfg(test)]
mod tests_ecarts_m12_pack; // combat: the enchantments of a data pack
#[cfg(test)]
mod tests_ecarts_m08; // chunks becoming active: marked fluids, saved ticks, forced chunks; clone, schedule
#[cfg(test)]
mod tests_ecarts_m26; // improved minecarts: speed rule, dips, contacts, placement, steps sent
#[cfg(test)]
mod tests_ecarts_m41; // what the narrator says of the messages
#[cfg(test)]
mod tests_ecarts_m27; // vehicles: boarding, blocks stepped on, bounces, collisions
#[cfg(test)]
mod tests_ecarts_m19; // `/data`, text data, selector rotations, `/spectate`, `/datapack`, refused reloads
#[cfg(test)]
mod tests_ecarts_cp09; // survival of the player: order of its tick, body on the server's side, death, respawn
#[cfg(test)]
mod tests_ecarts_m35; // dragon parts named by the client's packets
#[cfg(test)]
mod tests_ecarts_m16; // spawners read all their data, riders and vehicles of every family, spawn yaw
#[cfg(test)]
mod tests_ecarts_m20; // commands on items and attributes, credited recipes, components of the stack
#[cfg(test)]
mod tests_ecarts_m05; // portals taken with everything a vehicle carries, leads of boats and across worlds
#[cfg(test)]
mod tests_ecarts_m21; // clone, place, locate poi, structure and test blocks, border precision
#[cfg(test)]
mod tests_ecarts_m39; // name and type of the world told on login and on a change of world
#[cfg(test)]
mod tests_ecarts_m43; // team damage, a player's own boat, summoned yaw, spears on what is no creature
#[cfg(test)]
mod tests_ecarts_cp4; // new terrain against the game: first animals, structure mobs, names of the ticks
#[cfg(test)]
mod tests_ecarts_m34; // a tamed animal is in the team of its owner
#[cfg(test)]
mod tests_l10combat; // L10-COMBAT: blast reach and direct entity, decoration sizes, sweep, vector normalization
#[cfg(test)]
mod world_clock_tests; // world clocks: registry clocks, pace steps, save file, time packets, wake-up
#[cfg(test)]
mod data_reload_tests; // /reload: recipes, loot and tags read again, resent to the host and LAN guests
#[cfg(test)]
mod registry_contents_tests; // a data pack's registry entries carry their contents; painting sizes from the stack
#[cfg(test)]
mod block_change_order_tests; // block packets of a tick: changed blocks before block events, light after its relight
#[cfg(test)]
mod light_async_tests; // real loop turns with the relight on its thread: every join, the old outputs
#[cfg(test)]
mod dimension_height_tests; // a world and its generator at the height of the declared type, data packs included
#[cfg(test)]
mod other_dimension_send_tests; // `execute in`: player and server-wide packets leave, the other world's stay
#[cfg(test)]
mod per_dimension_tests; // forced chunks, world-limited selectors, `execute at`, global events per world
#[cfg(test)]
mod living_entity_rules_tests; // equipment reaction, conversion team, enemy test, ghast invulnerability
#[cfg(test)]
mod execute_across_worlds_tests; // `execute` steps find and read each entity in its own world
#[cfg(test)]
mod tests_ecarts_m07; // item data: predicates on absent components, canonical values, every component sent and read
#[cfg(test)]
mod tests_ecarts_am3; // old worlds: light computed on reading, portals of unfinished chunks, points of interest rebuilt
#[cfg(test)]
mod tests_ecarts_am1; // old data left unconverted: player, level.dat, optimisation, points of interest; generator's type
#[cfg(test)]
mod tests_ecarts_am6; // entities and marked blocks of the chunks of older versions
#[cfg(test)]
mod tests_ecarts_am2; // saved data, statistics, advancements, templates and structure starts of older versions
pub mod saved_data; // the one reading of the files kept beside the chunks, the players' data and level.dat
pub mod world_upgrade; // files of an old world moved to today's places ("upgrade and play")
mod upgrade_data; // blocks a converted old chunk marked for a shape update

use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path} : {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("invalid format: {0}")]
    Format(String),
    #[error("{0}")]
    Refused(String),
    /// A player's file whose conversion failed: the player is turned away, the file stays as it is.
    #[error("player file {path}: {failure}")]
    PlayerNotConverted { path: PathBuf, failure: Box<rc_datafix::Failure> },
    /// The same for a player's statistics or advancements, which the game reads later.
    #[error("player file {path}: {failure}")]
    PlayerProgressNotConverted { path: PathBuf, failure: Box<rc_datafix::Failure> },
}

impl Error {
    /// What a player turned away by this error is told.
    pub(crate) fn told(&self) -> rc_text::Component {
        match self {
            Error::PlayerNotConverted { .. } => {
                rc_text::Component::translate("multiplayer.disconnect.configuration_error", Vec::new())
            }
            Error::PlayerProgressNotConverted { .. } => {
                rc_text::Component::translate("multiplayer.disconnect.invalid_player_data", Vec::new())
            }
            e => rc_text::Component::text(e.to_string()),
        }
    }

    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Error::Io { path: path.to_owned(), source }
    }
}

/// Height of a dimension from its type (version data), surface by default.
pub fn dimension_height(data: &rc_data::VersionData, dimension_type: &str) -> chunk::Height {
    let t = data.dimension_types.iter().find(|t| t.name == dimension_type);
    let (min_y, height) = t.map_or((-64, 384), |t| (t.min_y, t.height));
    chunk::Height { min_y, sections: (height / 16) as usize }
}

/// Ignition chances of a block (fire table, from its name): the fire animation on the
/// client reads the flammable sides there.
pub fn fire_ignite_odds(name: &str) -> u8 {
    blocks::table::fire_odds(name).0
}

/// The Nether portal frame rule a fire lit by flint and steel follows, shared with the client's
/// prediction (what a cell is for the frame search, the axis tried first, the rule itself).
pub use portal_shape::{
    Axis as PortalAxis, Cell as PortalCell, axis_across_facing as portal_axis_across_facing,
    frame_allows_fire as portal_frame_allows_fire,
};
