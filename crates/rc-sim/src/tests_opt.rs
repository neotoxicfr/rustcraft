//! Equivalence of the integrated server's optimizations: a world simulated N ticks in the normal
//! world then in the Nether, all its saveable state (chunks, entities, points of
//! interest, player, weather, random sequences, rules…) reduced to a SHA-256 fingerprint,
//! COMPARED to an expected fingerprint written here. An optimization must never change it
//! (same game code, same result down to the bit); an intended behavior fix changes it
//! and replaces the constant (the failure message gives the new value).
//! The expected fingerprints are recorded and compared under Windows only: another system's C
//! library may round the sine and cosine that move thrown items and strolling mobs differently.
//! There, the runs are compared with each other.
//!
//! Two worlds:
//! - a NEW world created by the test (fixed seed, all generation awaited before the first
//!   tick: nothing depends on the clock), always available as soon as the game data is;
//! - the model world of the bench `tools/bench/scenes.py` (`RUSTCRAFT_OPT_WORLD`, otherwise
//!   `target/perf/model` of the repository), recognized by the fingerprint of its files.
//!
//! Without game data, the tests skip like the others; with `RUSTCRAFT_OPT_REQUIRE=1`
//! (integration bench), missing data or an unknown model is an explicit FAILURE.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_data::PropKey;
use rc_testdata::{need, required};

use crate::save::Job;
use crate::server::Server;

/// Seed of the new world.
pub(crate) const SEED: i64 = 0x0B7_1C0DE;
/// Expected fingerprint of the new world: (total, number of files). New world, mechanisms and
/// regions re-recorded at the final integration of series 2 (fidelity batch 1: saves and
/// behaviors fixed; series 2: raids.dat and the dragon fight in the fingerprint), identical
/// values with all optimization switches at 0. G5-F03: initial fire of the mobs
/// at 0 (not −1) in the three fingerprints, the only cause of the change (checked by restoring it).
/// G5-F02c: the player's `current_impulse_context_reset_grace_time` key, always written like the
/// game, the only cause of the change of the "new world" and "mechanisms" fingerprints (checked
/// by removing it).
/// G5-F02a: resting fire of the player at −20 after each crossed-block pass (saved in
/// `Fire`), the only cause of the change of the new world (checked by disabling that reset alone).
/// G5-F02b: entity sound seeds drawn from the sound generator (not from the mobs' world random
/// source): spawns and finalizations no longer move with the number of sounds played.
/// G5-F02b review: flyers with an empty fall check (bat, parrot, bee, allay, ghasts, phantom) no
/// longer accumulate a fall (saved field), the only cause of the change (checked by restoring the
/// old accumulation: b7433a1e…, 823).
/// Lot 6 integration: the three changes above together (alone: G5-F02c 267b491a…, 815;
/// G5-F02a 6ffe4a73…, 815; G5-F02b c855a20f…, 823), merged with the rest of lot 6 (24fde67e…, 823).
/// G6-F08: mushrooms spread at their random ticks, the only cause of the change (checked by
/// turning each G6-F08 fix on alone: every other one keeps 24fde67e…): 11bc6372…, 823.
/// G5-F04: the player file carries `spawn_extra_particles_on_fall` like the game's (only change:
/// without this key, 24fde67e… again): 33144ada…, 823. Lot 7 integration: both together.
/// G3-F08: the player file always carries `post_effects` like the game's (alone: b993b7aa…, 823),
/// and zombies, husks, zombie villagers, drowned, spiders, cave spiders and endermen move at
/// their single-precision speed widened like the game's; without both: 5092e230… again.
/// L9-TICK: a generated chunk resumes its scheduled ticks and registers its block entities'
/// tickers (before: never during the session), the only cause of the change (checked by putting
/// the old marking back: 521f08db…, 823 again); the mobs then end in other entity chunks.
/// G4-F08: fire-immune species may spawn in a fire cell like the game's (Nether entity chunks;
/// before: 521f08db…, 823).
/// G4-F08 resumption: mobs write their live `PortalCooldown` (the game writes it for every
/// entity), the only cause of the change (without it: 360ac84c…, 807 again).
/// Lot 9 integration: all together (700c26d9…, 820).
/// L10-ENT: ground items and orbs written with the game's common entity part (fall distance,
/// air, invulnerability, portal delay; UUID the one `/data` shows), alone b36c37ff…, 820; raids
/// kept per dimension (the Nether's raids file carries the Nether's own counter instead of the
/// one that followed the player), alone 0947daba…, 820; both reverted: 700c26d9… again.
/// Structure entities of a generated chunk marked for the save, the only cause of the change:
/// four entity chunks more, each a mineshaft chest minecart never written before (without the
/// marking: 8af6e543…, 820 again; every other file identical).
/// G5-F17: three natural spawn rules, the only causes of the change (each fix behind a temporary
/// switch: all off 972d121d…, 824 again; alone, the biome of a block read through the zoom
/// 34ff1c5f…, 819; no spawn within 24 blocks of the world spawn 8e4030ba…, 825; a group start
/// blocked by redstone conductors only 752bcd7a…, 824; the per-player cap, the ambient light, the
/// world border, the copper grates, the spawn eggs and the spawners move nothing here).
/// G6-F20: a strider standing in lava starts its paths from the top lava cell like the game's
/// (the Nether stretch of the run has striders on its lava sea), the only cause of the change
/// (with that start rule off, the camels' fence rule and the map rules still on: 972d121d…,
/// 824 again), 0fe30349…, 824. Then the paths a steering rider asks are searched for its mount
/// (its cell, body, step and follow range) like the game's: that stretch has a young strider
/// riding an adult, whose strolls are now searched for the adult; the only cause of the change
/// (with the rider's own body searched again: 0fe30349…, 824 again).
/// Both lots together (integration of the wave; G5-F17 alone 49b8a635…, 835; G6-F20 alone
/// dbe43c16…, 824; the wave's optimisations alone move nothing): 43a2c6a2…, 835.
/// Then the server reads its stored light like the game (`stored_light.rs`): a missing sky sheet
/// under the stored ones reads the bottom plane of the first one above (block rules: 3819aa37…, 835
/// with that fix alone), and the Nether reads no sky light, so its monsters are no longer refused
/// by the darkness draw about half the time (more of them: 78 more entity files). Both fixes off
/// give 43a2c6a2…, 835 again; both alone: 3cf7ad6b…, 913.
/// Saved scheduled ticks read back and written like the game's (sub-orders -n..-1 in the file's
/// order, save in sub-order; that fix alone on 43a2c6a2…: 0530b016…, 835).
/// Wave 8 integration, all of them together: 3cf7ad6b…, 913, the same as the light fixes alone
/// (measured: with the light read like the game, the saved sub-orders change nothing in this world).
/// No sky light made in a world without sky (Nether chunks saved without sky layers, like the
/// game's): 263034e2…c13a, 913; that fix taken out again gives 3cf7ad6b…, 913 back (measured).
/// The spawn obstruction tests like the game's (L14-PLACE: the default test refuses a box an entity
/// blocking building overlaps, the fluid dwellers look at the entities only, a new chunk's region
/// holds no entity): e3030eae…, 859, 54 entity files fewer; that fix taken out alone gives
/// 263034e2…, 913 back (measured), the rest of L14-PLACE leaves this world's files unchanged.
/// L15-ENTITES alone: the player died on the way, and a dead player now leaves the world 20 ticks
/// after its death (nothing simulated around it any more): 00b520b7…, 913.
/// Both together: 0caa270a…, 859 (measured on the integration), the 54 entity files of L14-PLACE
/// fewer and the player's removal of L15-ENTITES.
/// Falling blocks and primed TNT saved with the game's common state form (L16-SAUVEGARDE: bare id
/// for a default state, `id` / `properties` otherwise): the value below; that form taken back to
/// the old `Name` / `Properties` gives 0caa270a…, 859 back (measured), the structure piece fields
/// of the same fix leave this world's files unchanged (009d86da…, 859). Pieces whose placement
/// changes them (shipwreck height, stronghold, fortress and mineshaft chest or spawner) written
/// again into the starting chunk after placement: 769c3b27…, 859; that rewrite limited to the
/// scattered pieces as before gives 009d86da…, 859 back (measured). Pieces placed after their
/// starting chunk left the generation thread as a full chunk (mineshaft spider corridors, fortress
/// turn chests) written into that chunk as the server holds it (`Out::PlacedPieces`): ed006732…
/// 3ae1b, 859; that report taken out gives 769c3b27…, 859 back (measured).
/// Then L17-DONNEES: rivers in the game's tag that refuses 98 % of the water ambient spawn
/// attempts (the tag name was wrong); alone on the value before it gave 3abd38f1…c06f, 890;
/// both together give the value below, measured right after their merge (the same after the
/// L17-LAN-CREATURES merge; for the regions, measured at the head of the wave).
/// Then L18-P2-08: the player's resistance given with hidden particles also hides its icon
/// (`show_icon` saved false, like the game); with the icon shown again it gives back 20184d30…f1e5:
/// 243859cf…a7a1, 890.
/// Then three rules of the game: a hoglin keeps minding the repellent it remembers while its brain
/// ticks (ec44a0b9…e39a, 888 with it alone), the monster darkness rule read from the dimension's
/// type (the Nether accepts a brightness up to 7 and any block light: with the surface's rule put
/// back 74565695…35d2, 888), the fire spread radius measured to the block's corner from the players
/// of its world (with the block's centre put back 365e1ee2…c325, 880). With the three
/// d44a5ddd…1d28, 880; the three taken out give 243859cf…a7a1, 890 back (measured).
/// Then ECART-ZS-1: what lives around the player is bounded by its view too (these runs open with
/// a view of 2 for a simulation distance of 4), so fewer chunks tick, spawn and are written again:
/// 107d8a97…ef88, 708; with the former radii put back d44a5ddd…1d28, 880 comes back (measured).
/// Then the enderman saves its anger, its end and whom it is at, and the end saved for a mob that
/// was never angry is 0 but for the wolf and the bee: ec04ebcb…f8b7, 708; with those two alone taken
/// out 107d8a97…ef88, 708 comes back (measured). The other fixes of the same work (goals, camel,
/// careful steps, day cycle) leave this world's files unchanged.
/// Then ECART-M11: the player file always carries `SleepTimer`, like the game's, the only cause of the
/// change (without that key ec04ebcb…f8b7, 708 comes back, measured).
/// Then ECART-M08, two causes: the water and lava the generation marked flow once the neighbours of
/// their chunk are there (alone 47cdf42c…915f, 712), and the delay of a saved
/// tick runs from that moment too (alone d03ca652…dc9f, 708);
/// both taken out ec04ebcb…f8b7, 708 comes back (measured). Those figures are without the
/// `SleepTimer` of ECART-M11 (eed28b32…3373, 712 for ECART-M08 whole); with it, the value below.
/// Then ECART-M09: the player file carries `warden_spawn_tracker`, like the game's, the only cause of
/// the change (without that key 8fc67c5c…fb44, 712 comes back, measured).
/// Then ECART-M21: a save surveys the loaded chunks whose points of interest nothing had asked for,
/// so that `poi/` covers the whole world like the game's: one file more, the value below; without
/// that survey c9025978…6aa4, 712 comes back (measured).
/// Then ECART-M12: every mob is saved with its `AbsorptionAmount`, even 0, like the game's, the only
/// cause of the change (without that key d6e33d30…d31b, 713 comes back, measured).
/// Then ECART-M06: ground items and falling blocks save the UUID the clients know them by, no longer
/// one made from their identifier, the only cause of the change (with the former UUIDs
/// 5be7ceef…6dc4, 713 comes back, measured).
/// Then ECART-AM-6: the minecarts, items and arrows a new chunk brings live as soon as it is there, like
/// the mobs already did, instead of at the next opening. The chest minecart of a mineshaft then takes a
/// seed of the thread's sequence: the creatures drawn and the worlds entered after it get other ones,
/// and their moves and random ticks change. The only cause of the change (with the mobs alone living at
/// once 3398a163…7e60, 713 comes back, measured).
/// Then ECART-M16: mobs appear with their head and their body to the south
/// (92f68cb9…1abf, 714), and the zombie of a chicken sits behind its middle; both taken out
/// a05fc693…f5fb, 714 comes back (measured). Then ECART-AM-7: the player file holds the `UUID` of its
/// player, the only cause of the change (without that key 71c2aba7…eb96, 714; measured).
/// Then ECART-CP-09: the body the server simulates for the player says whether it stands on the ground:
/// its own data are the only ones to change; with the body keeping that flag to itself 54582a9f…1dc7,
/// 714 comes back (measured).
/// Then ECART-CP-04, what the comparison of new terrain with the official game showed: the first animals
/// of a chunk draw from the generator of its region (with them back on the world's 5b90f720…2553, 714,
/// so the file more is theirs), the shape updates around trees and templates schedule their ticks (without
/// them 86ca2f74…ebc9), the pieces of the structures are saved with the game's fields (855c4c6d…c897
/// with the former ones), the chest minecarts of a mineshaft with `HasTicked` (2b28868a…725c without), the
/// damage of rabbits, goats, slimes and magma cubes (f3da9ec6…4616 without), and no empty count of tickets
/// (ec03fa13…f77c with it). All undone d49a0149…b8c6, 714 comes back (measured).
/// Then 26.4.1: the data of the game (the version written in every file with it) and its generation,
/// terrain, decoration and structures, each compared with the game by the references of `rc-worldgen`;
/// the chunks no longer hold the same creatures, water and lava. No part was measured alone.
/// Then three sets of rules of 26.4.1, the saved worlds compared field by field after each: no block differs.
/// Lava drops the loot of the block it carries away: roots in the Nether, whose loot draws from the thread's
/// sequence, so other creatures appear after it (47f37f2d…7e91, 727; with the former rule 5ac0ae41…6e70, 724
/// comes back, measured). The creatures (39003bca…6523, 727): the fields of the freezing of zombies and of the
/// boost of pigs and striders, no drowning fields where nothing drowns, the fall distance of bats and bees, and
/// the game's new sine, which turns squids and moves some others; not measured one by one. Leaves schedule
/// their tick in another order, some no longer: only `block_ticks` changes, the value below (with the former
/// rule 39003bca…6523 comes back, measured).
const EXPECTED_NEW: (&str, usize) = ("169afbcac56915f01518abf7f61d37d482bb608f354453a8217c8f0f56bf2cb2", 727);
/// Known bench model worlds: (fingerprint of the input files, expected fingerprint, files).
///
/// The model world is the one `tools/bench/scenes.py prepare` builds with a temporary official
/// server into `target/perf/model` (136 MB), the input of every scene of the bench. Its
/// expected fingerprint was recorded on `main` 34e1be81 (series 3, before any change of the
/// series): four simulations in two processes, all identical. The earlier entry (input 790b2d94…,
/// expected 50fe98df…, 724 files) was dropped: no copy of that world is left, and its expected
/// value dates from v0.0.1 (26/10), before the behavior fixes that moved the other fingerprints
/// since, so an old copy would have failed anyway.
///
/// Out of date since ECART-ZS-1 at the latest: this run opens with a view of 2 for a simulation
/// distance of 4 too, and the living zone is now bounded by the view (`EXPECTED_NEW`). ECART-M08
/// (marked fluids, delay of the saved ticks) very likely changes it as well. To be
/// measured again where the model world exists; it was not at hand then.
const EXPECTED_MODEL: &[(&str, &str, usize)] = &[(
    "d49ce0cb6150573c6c6be36ed4acf7b4e63e5b9b0f30a114dd24aa870148ad24",
    "2a5918d41578df373f8e5bf27070a2923c6be25ecc51ba5daa02e9f7d8bb02cb",
    740,
)];

pub(crate) fn ticks(s: &mut Server, n: usize) {
    for _ in 0..n {
        s.game_tick();
        s.tick += 1;
    }
}

fn around(s: &Server, r: i32) -> Vec<(i32, i32)> {
    let (cx, cz) = ((s.pos[0].floor() as i32) >> 4, (s.pos[2].floor() as i32) >> 4);
    (cx - r..=cx + r).flat_map(|x| (cz - r..=cz + r).map(move |z| (x, z))).collect()
}

/// Fingerprint of everything a save would write (excluding `level.dat`, which carries the real time).
fn digest(s: &mut Server, out: &mut Vec<(String, String)>) {
    for c in s.chunks.values_mut().flatten() {
        c.dirty = true;
    }
    let mut jobs = Vec::new();
    s.life_save_jobs(&mut jobs);
    s.commands_save_jobs(&mut jobs);
    s.drops_save_jobs(&mut jobs);
    s.poi_save_jobs(&mut jobs);
    s.chunk_jobs(&mut jobs);
    // raids.dat and the dragon fight (active dimension), written even without change.
    s.mobs.ill.raids.dirty = true;
    if let Some(f) = s.mobs.end.fight.as_deref_mut() {
        f.dirty = true;
    }
    s.raids_save_jobs(&mut jobs);
    s.end_save_jobs(&mut jobs);
    jobs.push(Job::Dat { path: "player".into(), nbt: crate::nbtio::encode_root(&s.player_nbt()), backup: false });
    let dim = s.dim.name.clone();
    for j in &jobs {
        let name = |p: &Path| {
            let parent = p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned());
            format!("{dim} {}/{}", parent.unwrap_or_default(), p.file_name().unwrap_or_default().to_string_lossy())
        };
        let sha = |b: &[u8]| hex(ring::digest::digest(&ring::digest::SHA256, b).as_ref());
        match j {
            Job::Chunk { path, cx, cz, nbt } => out.push((format!("{} {cx} {cz}", name(path)), sha(nbt))),
            Job::Dat { path, nbt, .. } => out.push((name(path), sha(nbt))),
            Job::Raw { path, bytes } => out.push((name(path), sha(bytes))),
            Job::Sync | Job::Done(_) | Job::Ack(..) => {}
        }
    }
}

fn total(parts: &[(String, String)]) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    for (k, v) in parts {
        ctx.update(k.as_bytes());
        ctx.update(v.as_bytes());
    }
    hex(ctx.finish().as_ref())
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Places the player at `pos` in dimension `dim`, neighboring chunks loaded (generated if
/// needed, generation fully awaited). `y = None`: placed on the surface.
///
/// New world: the chunks are requested ONE BY ONE in a fixed order. The generator returns the
/// chunks in the order its threads finish them, and their reception (generation entities,
/// ids drawn from the level's random source) follows this arrival order: in a batch, two runs
/// gave different entities. The bench world, already generated, keeps the batch loading
/// of wave 1 (the loading order changes the fingerprint: it would no longer be comparable).
pub(crate) fn go(s: &mut Server, dim: &str, x: f64, y: Option<f64>, z: f64, one_by_one: bool) {
    s.enter_world(dim);
    s.player_enters_active_world(); // the player stands there
    s.pos = [x, s.pos[1], z];
    let list = around(s, 6);
    if one_by_one {
        for p in &list {
            s.load_now(std::slice::from_ref(p));
        }
    }
    s.load_now(&list);
    assert!(
        s.generator.as_ref().is_none_or(|g| list.iter().all(|p| !g.pending.contains(p))),
        "generation not finished around ({x}, {z}) in {dim}"
    );
    let y = y.unwrap_or_else(|| f64::from(s.surface_y(x.floor() as i32, z.floor() as i32, 4)));
    s.pos = [x, y, z];
    s.loaded = true;
    s.teleport = None;
}

/// Rules of the reference simulation: spawns, time and weather running.
pub(crate) fn setup(s: &mut Server) {
    for r in ["minecraft:spawn_mobs", "minecraft:advance_time", "minecraft:advance_weather"] {
        crate::nbtio::set(&mut s.rules, r, rc_proto::nbt::Nbt::Byte(1));
    }
    s.sim_dist = 4;
    s.sim_req.store(4, std::sync::atomic::Ordering::Relaxed);
}

/// Folder deleted at the end (even if the test panics).
pub(crate) struct Scratch(pub(crate) PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// New world (fixed seed): two sites of the normal world then the Nether.
fn run_new() -> Option<Vec<(String, String)>> {
    let data = Arc::new(need(rc_testdata::version_data(), "game data cache")?);
    need(crate::registries::client_jar(&data), "client jar")?;
    let dir = std::env::temp_dir().join(format!("rc-sim-optnew-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = Scratch(dir.clone());
    let mut w = crate::newworld::NewWorld::new("opt");
    w.seed = SEED;
    crate::newworld::create_world(&dir, &data, &w).expect("world creation");
    let mut s = crate::portal_tests::open_world(&dir, data);
    setup(&mut s);
    cmd(&mut s, PLAYER_TAKES_NO_DAMAGE);
    let mut out = Vec::new();
    go(&mut s, crate::dims::OVERWORLD, 8.5, None, 8.5, true);
    ticks(&mut s, 400);
    go(&mut s, crate::dims::OVERWORLD, 216.5, None, -87.5, true);
    ticks(&mut s, 200);
    digest(&mut s, &mut out);
    go(&mut s, crate::dims::NETHER, 8.5, Some(64.0), 8.5, true);
    ticks(&mut s, 300);
    digest(&mut s, &mut out);
    s.stop_gen();
    s.stop_parked();
    drop(s);
    Some(out)
}

/// Expected fingerprint of the "mechanisms" site: (total, number of files). Lot 6 integration:
/// G5-F02b (alone cd8c1083…, 378) and G5-F02c (alone b80e1b0b…, 380) together.
/// G5-F04: player file key `spawn_extra_particles_on_fall` (without it: 7f0e2e80… again).
/// G3-F13: raids, natural spawns and special spawners moved to their place in the world tick
/// (before the random ticks, the block events and the entities), the only cause of the change
/// (checked by putting them back after the items: 9d3c0ffd…, 378 again).
/// G3-F08: player file key `post_effects` (alone: 27355455…, 378) and the widened speeds of
/// the zombie and spider families and of the enderman (without both: 9d3c0ffd… again).
/// Lot 8 integration: both together.
/// L9-TICK: generated chunks resume their ticks and register their tickers, the only cause of
/// the change (old marking put back: a551d272…, 380 again).
/// G4-F08 resumption: mobs write their live `PortalCooldown` (the game writes it for every
/// entity), the only cause of the change (without it: a551d272…, 380 again).
/// Lot 9 integration: all together.
/// Structure entities of a generated chunk marked for the save, the only cause of the change: one
/// entity chunk more (-2 6, a mineshaft chest minecart, lost before; without the marking:
/// 304c0b39…, 380 again).
/// G5-F17: three natural spawn rules, the only causes of the change (all off: 3171468b…, 381
/// again; alone, the biome through the zoom a6fc002d…, 373; the 24 blocks around the world spawn
/// 5234fa35…, 383; the group start blocked by conductors only 69da539d…, 377): 2e58f67b…, 377.
/// The server reads its stored light like the game (`stored_light.rs`): a missing sky sheet under
/// the stored ones reads the bottom plane of the first one above for the block rules instead of 0
/// (the Nether fix of the same reading moves nothing here; that fix alone: e11cf5e0…, 377).
/// Saved scheduled ticks read back like the game's (sub-orders -n..-1 in the file's order, so a
/// chunk's resumed ticks run before the newer ones at the same tick and priority) and written in
/// that order (that fix alone: 3e7434f5…, 377).
/// Wave 8 integration, both together: 844ef866…, 377.
/// Pieces whose placement changes them (shipwreck height, stronghold, fortress and mineshaft chest
/// or spawner) written again into the starting chunk after placement: de6c21a2…, 377; that
/// rewrite limited to the scattered pieces gives 844ef866…, 377 back (measured). Pieces placed
/// after their starting chunk left the generation thread as a full chunk written into that chunk
/// as the server holds it (`Out::PlacedPieces`): 55ab860e…a020, 377; that report taken out
/// gives de6c21a2…, 377 back (measured).
/// Then L17-DONNEES: rivers in the game's tag that refuses 98 % of the water ambient spawn
/// attempts (the tag name was wrong); alone on the value before it gave 0536f49d…c7e0, 381;
/// both together give the value below, measured right after their merge (the same after the
/// L17-LAN-CREATURES merge; for the regions, measured at the head of the wave).
/// Then ECART-ZS-1: the living zone bounded by the view (see `EXPECTED_NEW`), the only cause of the
/// change (with the former radii put back: fe3f94df…027e, 381 again, measured).
/// The anger saved by the enderman and its end 0 when never angry (see `EXPECTED_NEW`) changed the
/// former value to 19a2a15f…d5a2, 381; within the bounded zone they leave the value below as it was
/// (measured).
/// Then ECART-M11: the `SleepTimer` key of the player file (see `EXPECTED_NEW`), the only cause of the
/// change (without it dc8003eb…5729, 373 comes back, measured).
/// Then ECART-M08, the marked fluids and the delay of the saved ticks (see `EXPECTED_NEW`): alone
/// 328a48e0…89c0 and bc8fdfcf…a955; both taken out dc8003eb…5729 comes back, 373 files each
/// (measured, without the `SleepTimer` of ECART-M11: e5b4546e…6c02 for ECART-M08 whole; with it, the
/// value below).
/// Then ECART-M09: the `warden_spawn_tracker` key of the player file (see `EXPECTED_NEW`), the only
/// cause of the change (without it bbf937cd…9a53, 373 comes back, measured).
/// Then ECART-M12: the `AbsorptionAmount` of the mobs (see `EXPECTED_NEW`), the only cause of the
/// change (without it ef079458…08ee, 373 comes back, measured).
/// Then ECART-AM-6: the minecarts a new chunk brings live at once (see `EXPECTED_NEW`), the only cause
/// of the change (without it 280ce6d7…30f7, 373 comes back, measured).
/// Then ECART-M16, the mobs that appear to the south (see `EXPECTED_NEW`), the only cause of the change
/// (without it 0ff2d11b…bd25, 376 comes back, measured). Then ECART-AM-7, the `UUID` of the player file
/// (see `EXPECTED_NEW`): with it alone d840d273…2b82, 376, which comes back with the former facing.
/// Then ECART-CP-04 (see `EXPECTED_NEW`): the first animals (with them back on the world's generator
/// 41f22083…87ae, 376), the ticks of the shape updates, the pieces and the chest minecarts; all undone
/// cab928e6…7026, 376 comes back (measured).
/// Then 26.4.1, its data and its generation (see `EXPECTED_NEW`). The changed chunks of `poi/`, two at once here,
/// were written in the order of a set, another one in each process: sorted.
/// Then the creatures (73f312fe…2925: the freezing fields of a zombie, the fall distance of a bee) and the
/// ticks of the leaves, the value below (see `EXPECTED_NEW`); lava carries nothing away here.
const EXPECTED_MECH: (&str, usize) = ("66e5907c457ef3167c6ed1110d25091653bddc8e9a6cae4dc4c2e908503fdfbd", 390);

/// Keeps a scene's player alive: killed (by the crowd, the lava), it would leave the world 20 ticks
/// later and nothing would be simulated around it any more, the rest of the scene frozen. The
/// highest resistance takes every hit to nothing, without particles.
pub(crate) const PLAYER_TAKES_NO_DAMAGE: &str = "effect give @p minecraft:resistance 100000 255 true";

/// Server command (refusal = failure: the rig would be incomplete).
pub(crate) fn cmd(s: &mut Server, c: &str) {
    let src = s.server_source();
    let (ok, _) = s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

/// Fingerprint of `digest` with each name prefixed (several readouts in one dimension).
fn digest_as(s: &mut Server, tag: &str, out: &mut Vec<(String, String)>) {
    let mut v = Vec::new();
    digest(s, &mut v);
    out.extend(v.into_iter().map(|(k, h)| (format!("{tag} {k}"), h)));
}

/// "Mechanisms" site rig, placed at `y` on a 32 × 32 platform (chunks 0..1):
/// observer clocks, sticky pistons and slime blocks, long wire with repeaters of various
/// delays, subtractor comparator reading a full chest, water source falling from a pillar,
/// lava reached by the water, hoppers read by a comparator that controls a dropper.
fn mechanisms(y: i32) -> Vec<String> {
    let w = |dirs: &str| format!("minecraft:redstone_wire[{dirs}]");
    let ew = w("east=side,west=side");
    let ns = w("north=side,south=side");
    let mut c = vec![format!("fill 0 {} 0 31 {} 31 minecraft:stone", y - 1, y - 1)];
    let mut set = |x: i32, dy: i32, z: i32, b: &str| c.push(format!("setblock {x} {} {z} {b}", y + dy));
    // (1) Observer clock: sticky piston (slime and planks stuck) on one side, simple
    // piston on the other.
    set(1, 0, 2, "minecraft:sticky_piston[facing=up]");
    set(1, 1, 2, "minecraft:slime_block");
    set(1, 1, 3, "minecraft:slime_block");
    set(1, 2, 3, "minecraft:oak_planks");
    set(5, 0, 2, "minecraft:oak_planks");
    set(4, 0, 2, "minecraft:piston[facing=east]");
    set(2, 0, 2, "minecraft:observer[facing=east]");
    set(3, 0, 2, "minecraft:observer[facing=west]");
    // (2) Long wire to the west, repeaters of delays 1, 2 and 4 (input to the east), lamp at the end.
    set(3, 0, 10, "minecraft:redstone_lamp");
    for x in 4..=19 {
        let b = match x {
            16 => "minecraft:repeater[facing=east,delay=1]".to_owned(),
            12 => "minecraft:repeater[facing=east,delay=2]".to_owned(),
            8 => "minecraft:repeater[facing=east,delay=4]".to_owned(),
            _ => ew.clone(),
        };
        set(x, 0, 10, &b);
    }
    set(20, 0, 10, "minecraft:observer[facing=east]");
    set(21, 0, 10, "minecraft:observer[facing=west]");
    // (3) Subtractor comparator: full chest to the east, south side fed by a wire (power
    // decreasing) that a clock lights, output to a lamp to the west.
    let items: Vec<String> = (0..27)
        .map(|i| format!("{{Slot:{i}b,id:\"minecraft:{}\",count:64}}", if i % 3 == 0 { "dirt" } else { "stone" }))
        .collect();
    set(10, 0, 14, &format!("minecraft:chest[facing=west]{{Items:[{}]}}", items.join(",")));
    set(9, 0, 14, "minecraft:comparator[facing=east,mode=subtract]");
    set(8, 0, 14, &ew);
    set(7, 0, 14, &ew);
    set(6, 0, 14, "minecraft:redstone_lamp");
    for z in 15..=18 {
        set(9, 0, z, &ns);
    }
    set(9, 0, 19, "minecraft:observer[facing=south]");
    set(9, 0, 20, "minecraft:observer[facing=north]");
    // (4) Fluids: water falling from a pillar, lava placed in the zone the water reaches.
    set(26, 0, 26, "minecraft:stone");
    set(26, 1, 26, "minecraft:stone");
    set(26, 2, 26, "minecraft:water");
    set(21, 0, 25, "minecraft:lava");
    // (5) Hoppers: chest → hopper → hopper → chest; a comparator reads the second and
    // controls a dropper that empties its items into a hopper placed on a chest.
    let few: Vec<String> = (0..5).map(|i| format!("{{Slot:{i}b,id:\"minecraft:bone\",count:{}}}", 3 + i)).collect();
    set(4, 1, 26, &format!("minecraft:chest{{Items:[{}]}}", items[..6].join(",")));
    set(4, 0, 26, "minecraft:hopper[facing=east]");
    set(5, -1, 26, "minecraft:chest");
    set(5, 0, 26, "minecraft:hopper[facing=down]");
    set(6, 0, 26, "minecraft:comparator[facing=west]");
    set(7, 0, 26, &ew);
    set(8, -1, 25, "minecraft:chest");
    set(8, 0, 25, "minecraft:hopper[facing=down]");
    set(8, 0, 26, &format!("minecraft:dropper[facing=north]{{Items:[{}]}}", few.join(",")));
    c
}

/// "Mechanisms" site of the new world: rig placed, 401 ticks, fingerprint taken at ticks 397
/// and 401 (coprime, outside the phase of the 2- and 4-tick clocks).
fn run_mech() -> Option<Vec<(String, String)>> {
    let data = Arc::new(need(rc_testdata::version_data(), "game data cache")?);
    need(crate::registries::client_jar(&data), "client jar")?;
    let dir =
        std::env::temp_dir().join(format!("rc-sim-optmech-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = Scratch(dir.clone());
    let mut w = crate::newworld::NewWorld::new("opt");
    w.seed = SEED;
    crate::newworld::create_world(&dir, &data, &w).expect("world creation");
    let mut s = crate::portal_tests::open_world(&dir, data);
    setup(&mut s);
    go(&mut s, crate::dims::OVERWORLD, 16.5, Some(201.0), 16.5, true);
    for c in mechanisms(200) {
        cmd(&mut s, &c);
    }
    // The rig must be alive (otherwise a sabotage of the mechanisms code would go unnoticed):
    // ticks where each indicator is active, counted during the simulation.
    let probes: [([i32; 3], PropKey); 5] = [
        ([1, 200, 2], PropKey::Extended), // sticky piston of the clock
        ([4, 200, 2], PropKey::Extended), // piston simple
        ([3, 200, 10], PropKey::Lit),     // lamp at the end of the repeater wire
        ([6, 200, 14], PropKey::Lit),     // subtractor comparator lamp
        ([7, 200, 26], PropKey::Power),   // wire controlled by the hopper comparator
    ];
    let mut on = [0u32; 5];
    let mut out = Vec::new();
    for t in 1..=401 {
        s.game_tick();
        s.tick += 1;
        for (n, (p, prop)) in on.iter_mut().zip(probes) {
            let st = s.state_at(p).unwrap_or(0);
            let v = s.view();
            *n += u32::from(if prop == PropKey::Power { v.get_int(st, prop) > 0 } else { v.get_bool(st, prop) });
        }
        if t == 397 {
            digest_as(&mut s, "t397", &mut out);
        }
    }
    digest_as(&mut s, "t401", &mut out);
    let rock = (19..=31)
        .flat_map(|x| (19..=31).map(move |z| [x, 200, z]))
        .filter(|&p| p != [26, 200, 26])
        .filter(|&p| matches!(s.bname(p), "minecraft:obsidian" | "minecraft:cobblestone" | "minecraft:stone"))
        .count();
    eprintln!("mechanisms: active indicators {on:?} ticks out of 401, rock formed by lava and water {rock}");
    assert!(on.iter().all(|&n| n > 0 && n < 401), "rig inert or stuck: {on:?}");
    assert!(rock > 0, "neither obsidian nor stone: the water did not reach the lava");
    s.stop_gen();
    s.stop_parked();
    drop(s);
    Some(out)
}

/// Expected fingerprint of all the regions after closing: (total, number of chunks).
/// G3-F08: zombie, spider and enderman families at their widened single-precision speed, the
/// only cause of the change (without it: 63579824… again).
/// L9-TICK: generated chunks resume their ticks and register their tickers, the only cause of
/// the change (old marking put back: 9c406245…, 1254 again). Same block chunks (514 of them now
/// carry the resumed ticks or block entity states); 11 entity chunks fewer, the mobs ending
/// elsewhere.
/// G4-F08 resumption: mobs write their live `PortalCooldown` (the game writes it for every
/// entity), the only cause of the change (without it: 9c406245… again).
/// Lot 9 integration: all together.
/// Structure entities of a generated chunk marked for the save, the only cause of the change: six
/// entity chunks more, each holding a mineshaft chest minecart that was never written before
/// (without the marking: 054d4766…, 1243 again; every other chunk identical).
/// G5-F17: three natural spawn rules, the only causes of the change (all off: a055ca74…, 1249
/// again; alone, the biome through the zoom 699952a6…, 1255; the 24 blocks around the world spawn
/// 04f5a9a1…, 1252; the group start blocked by conductors only 53517387…, 1256): the mobs spawn
/// and end elsewhere, so other entity chunks are written: 060008f9…, 1266.
/// The server reads its stored light like the game (`stored_light.rs`): the block rules read a
/// missing sky sheet under the stored ones as the bottom plane of the first one above instead of 0
/// (that fix alone: e4129566…, 1266), and the Nether reads no sky light, so its monsters are no
/// longer refused by the darkness draw about half the time: 51 more entity chunks (Nether entities
/// 20 → 71 with the first fix, every other folder the same; both: 3bbe8a94…, 1317).
/// Saved scheduled ticks read back and written like the game's (sub-orders -n..-1, save in
/// sub-order; that fix alone on 060008f9…: a7eaa57b…, 1266).
/// Wave 8 integration, all of them together (the same under the six writer and map variants):
/// 6a25f4bd…, 1317. No sky light made in a world without sky (Nether chunks saved without sky
/// layers, like the game's): 50bda396…, 1317, the same under the six variants (that fix taken out
/// again gave 6a25f4bd…, 1317 back, measured).
/// The spawn obstruction tests like the game's (L14-PLACE, see `EXPECTED_NEW`): the value below,
/// the same under the six variants, 25 entity chunks fewer (overworld 80, Nether 56); that fix taken
/// out alone gives 50bda396…, 1317 back (measured); with a new chunk's spawns seeing the entities
/// again, 1292 as well (overworld 79, Nether 57): the live world's default test moves it.
/// L14-PLACE value: eee51977…, 1292. Structure pieces saved with the fields the game reads back
/// (L16-SAUVEGARDE): the value below, the same under the six variants; those fields taken out
/// again give eee51977…, 1292 back (measured): 027466c1…, 1292. Pieces whose placement changes
/// them written again into the starting chunk after placement: 1f3d0eb2…, 1292, the same under
/// the six variants; that rewrite limited to the scattered pieces gives 027466c1…, 1292 back
/// (measured). Pieces placed after their starting chunk left the generation thread as a full
/// chunk (a mineshaft's spider corridors, Nether fortress turn chests) written into that chunk
/// as the server holds it, before the full chunks of the batch that
/// placed them (`Out::PlacedPieces`): 95a570d2…673c, 1292, the same under the six variants;
/// that report taken out gives 1f3d0eb2…, 1292 back (measured).
/// Then L17-DONNEES: rivers in the game's tag that refuses 98 % of the water ambient spawn
/// attempts (the tag name was wrong); alone on the value before it gave ea02de1f…0966, 1283;
/// both together give the value below, measured right after their merge (the same after the
/// L17-LAN-CREATURES merge; for the regions, measured at the head of the wave).
/// Then L18-P2-10: the creatures' rules of the game (their moves and targets, a wolf's anger saved
/// with `anger_end_time` -1 and its target, the sit order saved apart from the pose); with those
/// fixes sabotaged f0b21763…2fbb, 1283 comes back (checked): 27678a26…845c, 1283.
/// Then the spawner of a spider corridor placed far from its starting chunk recorded in that
/// proto-chunk (`record_far_corridors`): e2cf569e…1e9f, 1283, the same under the six variants, one
/// chunk of the overworld changed; without that recording 27678a26…845c, 1283 comes back (measured).
/// Then the monster darkness rule of the dimension's type and the fire spread radius of
/// `EXPECTED_NEW`: d7f7123b…0792, 1290 has the three. Taken out one at a time: the corridors
/// 6aee8153…3959, 1290; the darkness rule b0c6174a…cb44, 1283; the radius f5e3d9ef…7bc8, 1290. The
/// three taken out give 27678a26…845c, 1283 back (measured).
/// Then ECART-ZS-1: the living zone bounded by the view (see `EXPECTED_NEW`): 20bc1c48…8e51, 1237,
/// the same under the six variants; with the former radii put back d7f7123b…0792, 1290 comes back
/// (measured).
/// Then the anger saved by the enderman and its end 0 when never angry (see `EXPECTED_NEW`): the
/// value below, the same under the six variants; with those two alone taken out 20bc1c48…8e51, 1237
/// comes back (measured).
/// Then ECART-M08, the marked fluids and the delay of the saved ticks (see `EXPECTED_NEW`): alone
/// f9f4e4c8…8b20, 1238 and ed0d075a…1b40, 1237; both taken out 030c72a3…45d4, 1237 comes back
/// (measured).
/// Then ECART-M21, the survey of the points of interest at each save (see `EXPECTED_NEW`): 6 chunks
/// of the Overworld's `poi/`; without it d290c89e…87bf, 1238 comes back under every variant (measured).
/// Then ECART-M12, the `AbsorptionAmount` of the mobs (see `EXPECTED_NEW`): without it
/// ee305b5e…4250, 1244 comes back under every variant (measured).
/// Then ECART-M06, the UUID of the ground items (see `EXPECTED_NEW`): with the former ones 10ba28e5…1ead,
/// 1244 comes back under every variant (measured).
/// Then ECART-AM-6, the minecarts a new chunk brings live at once (see `EXPECTED_NEW`): entity chunks,
/// and 11 chunks of the Nether whose creatures moved otherwise; without it 77e3c7df…438b, 1244 comes
/// back (measured on the first variant).
/// Then ECART-M16, the yaw of the animals of a new chunk no longer brought back between -180 and 180 (see
/// `EXPECTED_NEW`): with the former facing de7fc7ee…42e4, 1245 comes back (measured on two variants).
/// Then ECART-CP-04 (see `EXPECTED_NEW`): each of its causes there, and two more, the ticks which wait
/// named in full (2eebf7e7…6810 otherwise) and no seed for a container without a loot table (4f7388b5…9640
/// with it). The first animals alone change the number of chunks: 020295fb…f605, 1245 with them back on the
/// world's generator. All undone 93c1f23f…b6ae, 1245 comes back (measured).
/// Then 26.4.1 (see `EXPECTED_NEW`), the same under the six variants: its data on the terrain of before
/// gave 9259417a, 1244; the generation gives the value below, where the mushrooms which hold without the
/// light and the icicles are the last to count (faa95a0f, 1244 before them).
/// Then the three sets of rules of `EXPECTED_NEW`: what a fluid carries away breaks first, which changes the
/// order of the fluid ticks of one chunk (9050a717…2bb3; with the former rule 86a2b9ff…7f90 comes back,
/// measured), the creatures (5db1df67…f10a), then the ticks of the leaves, the value below.
const EXPECTED_REGIONS: (&str, usize) = ("aef97eafa0d380d5a8da5095a9a184a2f3d24e793d1c20476fd0e6a25af473ed", 1244);

/// Content of all the regions of a world (chunks, entities, points of interest, all
/// dimensions): SHA-256 of the decompressed NBT per chunk. Sector locations and
/// timestamps ignored (only the content counts).
fn regions_digest(root: &Path) -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "mca") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(root, &mut files);
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let rel = f.strip_prefix(root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        let (rx, rz) = {
            let n: Vec<i32> = rel.rsplit('/').next().unwrap_or("").split('.').filter_map(|x| x.parse().ok()).collect();
            (n.first().copied().unwrap_or(0), n.get(1).copied().unwrap_or(0))
        };
        let mut r = crate::region::RegionFile::open(&f, false).expect("unreadable region");
        assert_eq!(r.dropped, 0, "{rel}: invalid slots");
        let present: Vec<usize> = r.present().collect();
        for i in present {
            let (cx, cz) = (rx * 32 + (i % 32) as i32, rz * 32 + (i / 32) as i32);
            let nbt = r.read(i, cx, cz).unwrap_or_else(|e| panic!("{rel} {cx} {cz} : {e}"));
            if let Some(b) = nbt {
                out.push((format!("{rel} {cx} {cz}"), hex(ring::digest::digest(&ring::digest::SHA256, &b).as_ref())));
            }
        }
    }
    out
}

/// New world: three generation batches in the normal world, a pass to the Nether, scheduled
/// ticks left pending, `/locate` (references placed on in-memory protos), then
/// closing like the game (generation stopped, save awaited) and rereading of ALL the
/// regions. `keep`: cap of the generator map (evictions and rereads); `delay_ms`:
/// latency of the writer; `pause_ms`: pause of the generation thread between the new light of a
/// batch's neighbours and its new chunks (the server takes them in two polls). The result must
/// depend on none of them.
fn run_regions(keep: usize, delay_ms: u64, lazy: Option<bool>, pause_ms: u64) -> Option<Vec<(String, String)>> {
    let data = Arc::new(need(rc_testdata::version_data(), "game data cache")?);
    need(crate::registries::client_jar(&data), "client jar")?;
    crate::generation::TEST_KEEP.with(|k| k.set(keep));
    crate::generation::TEST_PROTO_LAZY.with(|k| k.set(lazy));
    crate::generation::TEST_PAUSE_BETWEEN_LIGHT_AND_CHUNKS.with(|p| p.set(std::time::Duration::from_millis(pause_ms)));
    crate::save::TEST_WRITER_DELAY_MS.with(|d| d.set(delay_ms));
    let tag = match lazy {
        None => String::new(),
        Some(l) => format!("-{}", u8::from(l)),
    };
    let dir =
        std::env::temp_dir().join(format!("rc-sim-optreg-{}-{keep}-{delay_ms}{tag}-{pause_ms}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = Scratch(dir.clone());
    let mut w = crate::newworld::NewWorld::new("opt");
    w.seed = SEED;
    crate::newworld::create_world(&dir, &data, &w).expect("world creation");
    let mut s = crate::portal_tests::open_world(&dir, data);
    setup(&mut s);
    for (x, z) in [(8.5, 8.5), (216.5, -87.5), (-180.5, 260.5)] {
        go(&mut s, crate::dims::OVERWORLD, x, None, z, true);
        ticks(&mut s, 20);
    }
    // Ticks pending at closing: flowing water, powered repeater.
    let (x, y, z) = (s.pos[0].floor() as i32, s.pos[1].floor() as i32, s.pos[2].floor() as i32);
    cmd(&mut s, &format!("setblock {x} {} {z} minecraft:water", y + 3));
    cmd(&mut s, &format!("setblock {} {} {z} minecraft:redstone_block", x + 2, y + 3));
    cmd(&mut s, &format!("setblock {} {} {z} minecraft:repeater[facing=west,delay=4]", x + 3, y + 3));
    let src = s.server_source();
    let _ = s.perform(src, "locate structure #minecraft:village");
    go(&mut s, crate::dims::NETHER, 8.5, Some(64.0), 8.5, true);
    ticks(&mut s, 20);
    go(&mut s, crate::dims::OVERWORLD, x as f64 + 0.5, Some(y as f64), z as f64 + 0.5, true);
    cmd(&mut s, &format!("setblock {} {} {z} minecraft:water", x + 6, y + 3));
    // Batch still in flight at closing (the generation thread finishes its queue before stopping):
    // its chunks and its protos must be picked up and written.
    if let Some(g) = &mut s.generator {
        g.want((40..43).flat_map(|x| (40..43).map(move |z| (x, z))).collect());
    }
    s.stop_gen();
    s.stop_parked();
    s.save(true);
    drop(s);
    Some(regions_digest(&dir))
}

fn check_regions(keep: usize, delay_ms: u64) {
    check_regions_with(keep, delay_ms, None, 0);
}

/// `lazy`: lazy write of proto-chunks imposed (otherwise `RUSTCRAFT_OPT_PROTO_LAZY`); `pause_ms`:
/// see [`run_regions`].
fn check_regions_with(keep: usize, delay_ms: u64, lazy: Option<bool>, pause_ms: u64) {
    let what = format!(
        "all regions (map {keep}, writer +{delay_ms} ms, lazy protos {lazy:?}, light-to-chunks pause {pause_ms} ms)"
    );
    let t = std::time::Instant::now();
    let Some(got) = std::thread::spawn(move || run_regions(keep, delay_ms, lazy, pause_ms)).join().expect("simulation")
    else {
        return;
    };
    let sum = total(&got);
    eprintln!("{what}: {sum} ({} chunks) in {:.1} s", got.len(), t.elapsed().as_secs_f64());
    // Chunks per folder (dimension, regions or entities): tells which part moved when the sum does.
    let mut per_folder = std::collections::BTreeMap::<&str, usize>::new();
    for (name, _) in &got {
        *per_folder.entry(name.rsplit_once('/').map_or("", |(folder, _)| folder)).or_default() += 1;
    }
    eprintln!("{what}: chunks per folder {per_folder:?}");
    // Outside Windows (see the module's header), the first closing of the process is the
    // reference: evictions, write latency and batches still may not change anything.
    static FIRST_CLOSING: std::sync::OnceLock<(String, usize)> = std::sync::OnceLock::new();
    let (want, n) = if cfg!(windows) {
        EXPECTED_REGIONS
    } else {
        let first = FIRST_CLOSING.get_or_init(|| (sum.clone(), got.len()));
        (first.0.as_str(), first.1)
    };
    assert!(!want.is_empty(), "{what}: no expected fingerprint; enter (\"{sum}\", {})", got.len());
    assert!(
        (sum.as_str(), got.len()) == (want, n),
        "{what}: regions {sum} ({} chunks) instead of {want} ({n}): closing did not write everything, \
         or the result depends on evictions, on write latency or on when a batch reaches the server",
        got.len()
    );
}

#[test]
fn all_regions() {
    check_regions(900, 0);
    check_regions(900, 0); // two identical closings (determinism)
}

/// Generator map reduced to 16: the chunks evicted before their write is on
/// disk go through the generator's waiting table (like the game serves reads from
/// the pending writes); the result must be that of the 900 map.
#[test]
fn all_regions_reduced_map() {
    check_regions(16, 0);
}

#[test]
fn all_regions_slow_writer() {
    check_regions(900, 20);
}

#[test]
fn all_regions_reduced_map_slow_writer() {
    check_regions(16, 20);
}

/// The two paths of the proto-chunks (written at every batch, or on eviction and at save)
/// leave the same regions, full map and reduced map with a slow writer.
#[test]
fn all_regions_protos_per_batch_and_lazy() {
    for lazy in [false, true] {
        check_regions_with(900, 0, Some(lazy), 0);
        check_regions_with(16, 20, Some(lazy), 0);
    }
}

/// Each batch reaches the server in two polls (the generation thread pauses 30 ms between the
/// neighbours' new light and the new chunks): the regions are those of a batch taken in one poll.
/// With the new chunks sent first, their neighbours' light came ticks later and overwrote what the
/// server had changed there (fingerprint 7b2ead28…; splitting only the first site's last batch, or
/// only the Nether's, gives fc9dbab0… or a786905b…, what the 4-core CI runners of PR #24 got).
#[test]
fn all_regions_with_each_batch_taken_in_two_polls() {
    check_regions_with(900, 0, None, 30);
}

/// Save with the generator running: the proto-chunks it keeps in memory are on
/// disk as soon as the save ends (flush at the start of `save`), identical to those of a
/// full closing; without a flush, the protos not yet evicted would be missing.
#[test]
fn save_writes_the_generator_protos() {
    save_writes_protos(false, None);
}

/// By default (`RUSTCRAFT_OPT_PROTO_FLUSH_ASYNC` not set), the automatic save does not make
/// the server thread wait: no generator output picked up during `save`, the
/// proto-chunks arrive at the next pickup and end up on disk.
#[test]
fn save_writes_the_generator_protos_without_waiting() {
    // Fixed here: the "everything at 0" suite cuts the default through the environment.
    save_writes_protos(true, Some(true));
}

/// `RUSTCRAFT_OPT_PROTO_FLUSH_ASYNC=0`: the automatic save waits for the flush (outputs
/// picked up during `save`), same result on disk.
#[test]
fn save_writes_the_generator_protos_awaited() {
    save_writes_protos(true, Some(false));
}

fn save_writes_protos(autosave: bool, no_wait: Option<bool>) {
    let Some(got) = std::thread::spawn(move || {
        // Save flush = lazy path (`RUSTCRAFT_OPT_PROTO_LAZY`), exercised here
        // even when the environment cuts it ("everything at 0" suite: write at every batch, nothing
        // to flush).
        crate::generation::TEST_PROTO_LAZY.with(|k| k.set(Some(true)));
        crate::generation::TEST_PROTO_FLUSH_ASYNC.with(|k| k.set(no_wait));
        let data = Arc::new(need(rc_testdata::version_data(), "game data cache")?);
        need(crate::registries::client_jar(&data), "client jar")?;
        let dir = std::env::temp_dir().join(format!("rc-sim-optsave-{}-{autosave}-{no_wait:?}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _guard = Scratch(dir.clone());
        let mut w = crate::newworld::NewWorld::new("opt");
        w.seed = SEED;
        crate::newworld::create_world(&dir, &data, &w).expect("world creation");
        let mut s = crate::portal_tests::open_world(&dir, data);
        setup(&mut s);
        go(&mut s, crate::dims::OVERWORLD, 8.5, None, 8.5, false);
        if autosave {
            // Automatic save: flush awaited (`Some(false)`) or only requested (default).
            let seen = s.generator.as_ref().expect("generator started").seen;
            s.save(false);
            let after_save = s.generator.as_ref().expect("generator started").seen;
            if no_wait == Some(false) {
                assert!(after_save > seen, "flush awaited: flush batch not picked up during the save");
            } else {
                assert_eq!(after_save, seen, "default: the automatic save waited for the generator");
            }
            // The flush the save requested, not the first batch to come back: on a loaded machine
            // (4-core CI runner) a batch of wanted chunks still in progress ends first.
            if no_wait != Some(false) {
                let done = crate::generation::TEST_ASYNC_FLUSH_DONE.with(|d| d.borrow_mut().take());
                let done = done.expect("the automatic save requested a flush");
                assert!(
                    done.recv_timeout(std::time::Duration::from_secs(300)).is_ok(),
                    "anti-hang guard: flush never ended"
                );
            }
            s.poll_gen();
            if let Some(w) = s.writer.take() {
                w.finish();
            }
        } else {
            s.save(true);
        }
        let during = regions_digest(&dir);
        s.stop_gen();
        s.stop_parked();
        s.save(true);
        let after = regions_digest(&dir);
        drop(s);
        Some((during, after))
    })
    .join()
    .expect("simulation") else {
        return;
    };
    let (during, after) = got;
    let protos = after.len() - during.len().min(after.len());
    eprintln!("running save: {} chunks, closing: {} ({protos} more)", during.len(), after.len());
    assert!(during.len() > 100, "too few chunks written: {}", during.len());
    assert!(during == after, "the running save did not write the generator's proto-chunks ({protos} missing)");
}

/// Bench model world folder: `RUSTCRAFT_OPT_WORLD`, otherwise `target/perf/model`.
pub(crate) fn model_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RUSTCRAFT_OPT_WORLD") {
        return Some(PathBuf::from(p));
    }
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/perf/model");
    p.join("level.dat").is_file().then_some(p)
}

/// Fingerprint of the files of a world (sorted relative paths + contents), lock excluded.
fn input_digest(root: &Path) -> String {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
        for e in std::fs::read_dir(dir).expect("unreadable model world").flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if p.file_name().is_some_and(|n| n != "session.lock") {
                let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                out.push((rel, p));
            }
        }
    }
    let mut files = Vec::new();
    walk(root, root, &mut files);
    files.sort();
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    for (rel, p) in &files {
        ctx.update(rel.as_bytes());
        ctx.update(&std::fs::read(p).expect("model file"));
    }
    hex(ctx.finish().as_ref())
}

/// Bench model world (already generated areas): plains and crowd site, then Nether.
fn run_model(model: &Path) -> Option<Vec<(String, String)>> {
    let data = Arc::new(need(rc_testdata::version_data(), "game data cache")?);
    need(crate::registries::client_jar(&data), "client jar")?;
    let dir = crate::tests::plain_copy(model, "opt");
    let mut s = crate::portal_tests::open_world(&dir, data);
    setup(&mut s);
    let mut out = Vec::new();
    go(&mut s, crate::dims::OVERWORLD, 1600.5, Some(76.0), -447.5, false);
    ticks(&mut s, 400);
    go(&mut s, crate::dims::OVERWORLD, 2240.5, Some(77.0), -469.5, false);
    ticks(&mut s, 200);
    digest(&mut s, &mut out);
    go(&mut s, crate::dims::NETHER, -7.5, Some(34.0), -23.5, false);
    ticks(&mut s, 300);
    digest(&mut s, &mut out);
    s.stop_gen();
    s.stop_parked();
    Some(out)
}

/// Two simulations, each in a fresh thread (the "clock" random sources follow the same
/// sequence there, `rng::test_seed` being per-thread): they must be identical to each other,
/// then to the expected fingerprint.
fn check(
    what: &str,
    run: impl Fn() -> Option<Vec<(String, String)>> + Send + Sync + Clone + 'static,
    expected: Option<(&str, usize)>,
) {
    let fresh = || {
        let r = run.clone();
        std::thread::spawn(r).join().expect("simulation")
    };
    let Some(a) = fresh() else { return };
    let Some(b) = fresh() else { return };
    let diff: Vec<String> = a
        .iter()
        .filter(|x| !b.contains(x))
        .map(|x| x.0.clone())
        .chain(b.iter().filter(|x| !a.iter().any(|y| y.0 == x.0)).map(|x| format!("{} (2nd only)", x.0)))
        .collect();
    assert!(diff.is_empty(), "{what}: non-deterministic simulation: {diff:?}");
    let got = total(&a);
    eprintln!("{what}: simulation fingerprint {got} ({} files)", a.len());
    if !cfg!(windows) {
        return; // expected values of Windows' C library, see the module's header
    }
    match expected {
        Some((want, n)) if !want.is_empty() => assert!(
            (got.as_str(), a.len()) == (want, n),
            "{what}: fingerprint {got} ({} files) instead of {want} ({n}). An optimization must \
             never change it; if it is an INTENDED behavior fix, replace the \
             constant in tests_opt.rs with (\"{got}\", {}).",
            a.len(),
            a.len()
        ),
        _ => panic!("{what}: no expected fingerprint recorded; enter (\"{got}\", {}) in tests_opt.rs", a.len()),
    }
}

#[test]
fn fingerprint_new_world() {
    check("new world", run_new, Some(EXPECTED_NEW));
}

#[test]
fn fingerprint_mechanisms() {
    check("mechanisms", run_mech, Some(EXPECTED_MECH));
}

#[test]
fn fingerprint_bench_world() {
    let Some(model) = need(model_dir(), "bench model world (RUSTCRAFT_OPT_WORLD or target/perf/model)") else {
        return;
    };
    let input = input_digest(&model);
    let known = EXPECTED_MODEL.iter().find(|e| e.0 == input).map(|e| (e.1, e.2));
    if known.is_none() {
        assert!(!required(), "unknown model world (files {input}): enter its fingerprint in EXPECTED_MODEL");
        eprintln!("unknown model world (files {input}): determinism only checked");
    }
    let m = model.clone();
    let run = move || run_model(&m);
    match known {
        Some(k) => check("bench world", run, Some(k)),
        None => {
            // Model without reference: only the equality of two simulations is checked.
            let a = std::thread::spawn(run.clone()).join().expect("simulation");
            let b = std::thread::spawn(run).join().expect("simulation");
            if let (Some(a), Some(b)) = (a, b) {
                assert_eq!(total(&a), total(&b), "bench world: non-deterministic simulation");
                eprintln!("bench world: fingerprint {} ({} files, input files {input})", total(&a), a.len());
            }
        }
    }
}

/// Crowd bench (C6-M07, measurement): N persistent animals (cows, sheep, pigs, chickens, a
/// third of them babies) placed at the density of the "crowd" scene (100 in 24 × 24) on the plains of the
/// model world; 50 warm-up ticks then 200 measured. N = 100, 400, 1,600. `RUSTCRAFT_OPT_*` switches
/// read once: one process per variant.
#[test]
#[ignore = "measurement bench"]
fn bench_crowd() {
    use crate::mobs::species::Kind;
    let Some(model) = need(model_dir(), "bench model world") else { return };
    let Some(data) = need(rc_testdata::version_data(), "game data cache") else { return };
    crate::mobs::index::set_verify(false);
    let data = Arc::new(data);
    if need(crate::registries::client_jar(&data), "client jar").is_none() {
        return;
    }
    for n in [100usize, 400, 1600] {
        let dir = crate::tests::plain_copy(&model, &format!("optcrowd{n}"));
        let mut s = crate::portal_tests::open_world(&dir, data.clone());
        setup(&mut s);
        crate::nbtio::set(&mut s.rules, "minecraft:spawn_mobs", rc_proto::nbt::Nbt::Byte(0));
        go(&mut s, crate::dims::OVERWORLD, 1600.5, Some(76.0), -447.5, false);
        let side = 24.0 * (n as f64 / 100.0).sqrt();
        let kinds = [Kind::Cow, Kind::Sheep, Kind::Pig, Kind::Chicken];
        let mut r: u64 = 0x5EED;
        for i in 0..n {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            let (fx, fz) = ((r & 0xFFFF) as f64 / 65536.0, ((r >> 16) & 0xFFFF) as f64 / 65536.0);
            let (x, z) = (1600.5 - side / 2.0 + fx * side, -447.5 - side / 2.0 + fz * side);
            let y = f64::from(s.surface_y(x.floor() as i32, z.floor() as i32, 4));
            let mut m = s.new_mob(kinds[i % 4], [x, y, z], 0.0);
            m.persistent = true;
            if i % 3 == 0 {
                m.age = -24000;
            }
            s.add_mob(m);
        }
        ticks(&mut s, 50);
        let lookups = || {
            use crate::mobs::index::stats;
            use std::sync::atomic::Ordering::Relaxed;
            stats::HIT.load(Relaxed) + stats::FOUND.load(Relaxed) + stats::ABSENT.load(Relaxed)
        };
        let l0 = lookups();
        let mut d: Vec<f64> = (0..200)
            .map(|_| {
                let t = std::time::Instant::now();
                s.game_tick();
                s.tick += 1;
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        let sum: f64 = d.iter().sum();
        d.sort_by(f64::total_cmp);
        eprintln!(
            "bench_crowd N={n} ({} mobs): median {:.3} ms, p99 {:.3} ms, mean {:.3} ms",
            s.mobs.list.len(),
            d[d.len() / 2],
            d[d.len() * 99 / 100],
            sum / d.len() as f64
        );
        // Gain bound of a "one lookup instead of 3-4" view: reads by id
        // per tick × measured cost of a read in this world (the gain cannot exceed that).
        let per_tick = (lookups() - l0) as f64 / d.len() as f64;
        let ids: Vec<i32> = s.mobs.list.iter().map(|m| m.id).collect();
        let reps = 1_000_000 / ids.len().max(1) + 1;
        let t = std::time::Instant::now();
        let mut acc = 0.0;
        for _ in 0..reps {
            for &id in &ids {
                acc += std::hint::black_box(&s).mob_ref(std::hint::black_box(id)).map_or(0.0, |m| m.pos()[0]);
            }
        }
        let ns = t.elapsed().as_secs_f64() * 1e9 / (reps * ids.len()) as f64;
        std::hint::black_box(acc);
        eprintln!(
            "bench_crowd N={n}: {per_tick:.0} reads by id per tick, {ns:.1} ns per read, \
             single-view gain bound {:.2} µs per tick",
            per_tick * ns * 1e-3
        );
        s.stop_gen();
        s.stop_parked();
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Bench of the integrated server's tick on the model world (not a proof: a measurement). Six sites
/// of the scene bench, chunks at 8 around, simulation at 6, spawns, time and weather
/// running; 100 warm-up ticks then 400 measured per site. Run alone, quiet machine:
/// `cargo test --release -p rc-sim bench_ticks -- --ignored --nocapture`; `RAYON_NUM_THREADS`
/// sets the light threads (1 = one core); `RUSTCRAFT_BENCH_SITES=redstone,nether` keeps only
/// those sites (with `RUSTCRAFT_LIGHTTRACE`: the light trace of one site).
#[test]
#[ignore = "measurement bench"]
fn bench_ticks() {
    let Some(model) = need(model_dir(), "bench model world") else { return };
    let Some(data) = need(rc_testdata::version_data(), "game data cache") else { return };
    // Measurement: no comparison with the sweep at every lookup (proof of the other tests).
    crate::mobs::index::set_verify(false);
    let data = Arc::new(data);
    if need(crate::registries::client_jar(&data), "client jar").is_none() {
        return;
    }
    let dir = crate::tests::plain_copy(&model, "optbench");
    let mut s = crate::portal_tests::open_world(&dir, data);
    setup(&mut s);
    s.sim_dist = 6;
    s.sim_req.store(6, std::sync::atomic::Ordering::Relaxed);
    // "redstone" site: platform of the model world (`tools/bench/scenes.py`, 128 observer
    // clocks placed by the `perf:redstone` function of the model's pack).
    /// Name, dimension, position, rig function.
    type Site<'a> = (&'a str, &'a str, f64, f64, f64, Option<&'a str>);
    let all_sites: [Site; 6] = [
        ("plains", crate::dims::OVERWORLD, 1600.5, 76.0, -447.5, None),
        ("forest", crate::dims::OVERWORLD, 64.5, 75.0, 4128.5, None),
        ("village", crate::dims::OVERWORLD, -1407.5, 76.0, 348.5, None),
        ("ocean", crate::dims::OVERWORLD, -479.5, 72.0, -703.5, None),
        ("nether", crate::dims::NETHER, -7.5, 34.0, -23.5, None),
        ("redstone", crate::dims::OVERWORLD, 2240.5, 73.0, 166.5, Some("perf:redstone")),
    ];
    let only = std::env::var("RUSTCRAFT_BENCH_SITES").ok();
    let sites = all_sites.into_iter().filter(|site| only.as_deref().is_none_or(|o| o.split(',').any(|n| n == site.0)));
    let mut all = 0.0;
    // Light of the measured ticks only (warm-up excluded): figure without the scene bench's
    // dispersion, relights after changes and lit chunks.
    let mut light_all = rc_light::stats::Totals::default();
    let light_line = |name: &str, l: &rc_light::stats::Totals| {
        eprintln!(
            "bench_ticks {name} light: relights {} ({} changes) {:.3} ms; sky solves {} {:.3} ms, \
             block {} {:.3} ms; chunks {} {:.3} ms",
            l.relights,
            l.changes,
            l.relight_ns as f64 / 1e6,
            l.sky_solves,
            l.sky_ns as f64 / 1e6,
            l.block_solves,
            l.block_ns as f64 / 1e6,
            l.chunks,
            l.chunk_ns as f64 / 1e6
        );
    };
    for (name, dim, x, y, z, rig) in sites {
        s.enter_world(dim);
        s.player_enters_active_world(); // the player stands there
        s.pos = [x, y, z];
        let list = around(&s, 8);
        s.load_now(&list);
        s.loaded = true;
        s.teleport = None;
        if let Some(f) = rig {
            // A function without `return` reports no success (like the game): `cmd` would refuse
            // it, so only its presence is checked.
            assert!(s.cmd.functions.contains_key(f), "function {f} absent from the model world's pack");
            let src = s.server_source();
            let _ = s.perform(src, &format!("function {f}"));
        }
        ticks(&mut s, 100);
        let blocks0 = crate::server::BLOCKS_NS.with(std::cell::Cell::get);
        let views0 = crate::blocks::level::VIEWS_MADE.with(std::cell::Cell::get);
        let light0 = rc_light::stats::totals();
        let mut d: Vec<f64> = (0..400)
            .map(|_| {
                let t = std::time::Instant::now();
                s.game_tick();
                s.tick += 1;
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        let sum: f64 = d.iter().sum();
        all += sum;
        d.sort_by(f64::total_cmp);
        let blocks = (crate::server::BLOCKS_NS.with(std::cell::Cell::get) - blocks0) as f64 / 1e6;
        eprintln!(
            "bench_ticks {name}: median {:.3} ms, p99 {:.3} ms, max {:.3} ms, mean {:.3} ms (of which blocks and fluids {:.3} ms)",
            d[d.len() / 2],
            d[d.len() * 99 / 100],
            d[d.len() - 1],
            sum / d.len() as f64,
            blocks / d.len() as f64
        );
        let views = crate::blocks::level::VIEWS_MADE.with(std::cell::Cell::get) - views0;
        eprintln!("bench_ticks {name} block views: {:.0} per tick", views as f64 / d.len() as f64);
        let l = rc_light::stats::totals().since(&light0);
        light_line(name, &l);
        light_all = light_all.plus(&l);
    }
    eprintln!("bench_ticks total {all:.1} ms (400 ticks per site), rayon threads {}", rayon::current_num_threads());
    light_line("total", &light_all);
    {
        use crate::mobs::index::stats;
        use std::sync::atomic::Ordering::Relaxed;
        eprintln!(
            "mob index: served {} , found by sweep {}, absent {}",
            stats::HIT.load(Relaxed),
            stats::FOUND.load(Relaxed),
            stats::ABSENT.load(Relaxed)
        );
        let (served, fallback) = stats::kind_queries();
        eprintln!("per-species queries: served {served}, sent to the scan {fallback}");
    }
    s.stop_gen();
    s.stop_parked();
}

/// Sending of the saved chunks (`loader.rs`, I-02): sliced (`CHUNKSTREAM`) and read on
/// a separate thread (`ASYNC_LOAD`), compared to the old path on the bench's model world. Same
/// chunks sent and same content of each packet (SHA-256), same entities announced (UUID),
/// same positions adopted in the same order, same saveable state (`digest`); sites: plains,
/// teleport into the explored zone, then Nether (dimension change).
mod loading {
    use super::*;
    use crate::loader::{ADOPTED, SABOTAGE, TEST_LATE, TEST_NEAR, TEST_OPT, TEST_SPLIT};
    use hashbrown::HashSet;
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    /// What a client and a save would see of a variant.
    #[derive(PartialEq, Debug)]
    struct Seen {
        /// Per site: chunk sent → SHA-256 of the packet.
        chunks: Vec<BTreeMap<(i32, i32), String>>,
        /// Per site: UUID of the announced entities.
        uuids: Vec<Vec<Announced>>,
        adopted: Vec<(i32, i32)>,
        state: String,
        /// UUID of the mobs adopted twice (must stay empty).
        twice: Vec<u128>,
    }

    /// Announced entity: UUID, type, position (x, z) rounded.
    type Announced = (u128, i32, i32, i32);
    type Site = (&'static str, f64, f64, f64);
    const SITES: [Site; 3] = [
        (crate::dims::OVERWORLD, 1600.5, 76.0, -447.5),
        (crate::dims::OVERWORLD, 1920.5, 76.0, -447.5),
        (crate::dims::NETHER, -7.5, 34.0, -23.5),
    ];

    fn open(dir: &Path, data: Arc<rc_data::VersionData>) -> (Server, rc_client::Session) {
        crate::tests::solo_slot();
        let uuid = rc_client::offline_uuid("AgentI02");
        let (session, peer) = rc_client::memory::session(data.clone(), uuid).expect("session");
        let opts = crate::Options {
            world: dir.to_owned(),
            name: "AgentI02".into(),
            uuid,
            info: rc_packets::play::ClientInformation { view_distance: 2, ..Default::default() },
            sim_distance: 12,
            packs: Default::default(),
        };
        match Server::open(opts, uuid, data, peer, Arc::new(std::sync::atomic::AtomicBool::new(false))) {
            Ok(s) => (s, session),
            Err((_, e)) => panic!("opening: {e}"),
        }
    }

    /// "Chunks" part of a server tick (`run`), repeated every `tick` until
    /// the queue is empty, or `limit` calls are made. `between` runs after each call.
    /// Returns the duration of each call (ms).
    fn pump(s: &mut Server, tick: Duration, limit: usize, mut between: impl FnMut(&mut Server)) -> Vec<f64> {
        let mut d = Vec::new();
        let t0 = Instant::now();
        loop {
            let at = Instant::now();
            s.poll_loader();
            s.update_tracking();
            s.poll_gen();
            if crate::loader::late_poll() {
                s.poll_loader();
            }
            s.send_chunks();
            d.push(at.elapsed().as_secs_f64() * 1e3);
            between(s);
            let waiting = s.loader.as_ref().is_some_and(|l| !l.pending.is_empty());
            if (s.queue.is_empty() && !waiting) || d.len() >= limit {
                return d;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(300),
                "anti-hang guard: chunk queue never emptied ({} remaining)",
                s.queue.len()
            );
            let next = at + tick;
            std::thread::sleep(next.saturating_duration_since(Instant::now()).max(Duration::from_micros(200)));
        }
    }

    fn place(s: &mut Server, (dim, x, y, z): Site) {
        if s.dim.name != dim {
            s.enter_world(dim);
            s.player_enters_active_world(); // the player stands there
            s.reset_view();
        }
        s.pos = [x, y, z];
        s.loaded = true;
        s.teleport = None;
    }

    fn collect(session: &rc_client::Session) -> (BTreeMap<(i32, i32), String>, Vec<Announced>) {
        let (mut chunks, mut uuids) = (BTreeMap::new(), Vec::new());
        for e in session.events.try_iter() {
            match e {
                rc_client::Event::Chunk(c) => {
                    let sha = hex(ring::digest::digest(&ring::digest::SHA256, format!("{c:?}").as_bytes()).as_ref());
                    assert!(chunks.insert((c.x, c.z), sha).is_none(), "chunk ({}, {}) sent twice", c.x, c.z);
                }
                rc_client::Event::Entity(rc_client::EntityEvent::Add(a)) => {
                    uuids.push((a.uuid, a.kind, a.pos[0] as i32, a.pos[2] as i32))
                }
                _ => {}
            }
        }
        uuids.sort_unstable();
        (chunks, uuids)
    }

    /// A variant (sliced sending, separate read) with a sabotage (0 none); `race`:
    /// synchronous read of part of the queue while the thread reads it.
    /// Each variant in a fresh thread: the thread's own random sources (`rng::test_seed`, UUID of
    /// the items placed at opening) follow the same sequence there.
    fn run(model: &Path, data: &Arc<rc_data::VersionData>, opt: (bool, bool), sabotage: u8, race: bool) -> Seen {
        run_with(model, data, opt, (true, true, true), sabotage, race)
    }

    /// `knobs`: (read slicing, second thread pickup, spawn square read right away).
    fn run_with(
        model: &Path,
        data: &Arc<rc_data::VersionData>,
        opt: (bool, bool),
        knobs: (bool, bool, bool),
        sabotage: u8,
        race: bool,
    ) -> Seen {
        let (model, data) = (model.to_owned(), data.clone());
        std::thread::spawn(move || {
            TEST_SPLIT.with(|c| c.set(Some(knobs.0)));
            TEST_LATE.with(|c| c.set(Some(knobs.1)));
            TEST_NEAR.with(|c| c.set(Some(knobs.2)));
            run_here(&model, &data, opt, sabotage, race)
        })
        .join()
        .expect("variant")
    }

    fn run_here(model: &Path, data: &Arc<rc_data::VersionData>, opt: (bool, bool), sabotage: u8, race: bool) -> Seen {
        TEST_OPT.with(|c| c.set(Some(opt)));
        SABOTAGE.with(|c| c.set(sabotage));
        ADOPTED.with(|a| a.borrow_mut().clear());
        let tag = TEST_SPLIT.with(std::cell::Cell::get) == Some(false);
        let dir = crate::tests::plain_copy(
            model,
            &format!("i02-{}{}{}-{sabotage}{}", opt.0 as u8, opt.1 as u8, tag as u8, race as u8),
        );
        let (mut s, session) = open(&dir, data.clone());
        setup(&mut s);
        s.view = 10; // beyond the spawn square (17 × 17): following slices exercised
        let mut seen = Seen {
            chunks: Vec::new(),
            uuids: Vec::new(),
            adopted: Vec::new(),
            state: String::new(),
            twice: Vec::new(),
        };
        for site in SITES {
            place(&mut s, site);
            let _ = session.events.try_iter().count();
            // Other caller (move, command): synchronous read of 40 fixed chunks of
            // the view. Separate read: after the request, during the read; old path: before
            // the send (same adoption order in both cases).
            let mut early: Vec<(i32, i32)> = around(&s, 6).into_iter().step_by(4).take(40).collect();
            if race && !opt.1 {
                s.ensure_loaded(&std::mem::take(&mut early));
            }
            let mut raced = !race || early.is_empty();
            pump(&mut s, Duration::from_millis(5), usize::MAX, |s| {
                if !raced {
                    raced = true;
                    let reading =
                        s.loader.as_ref().map_or(0, |l| early.iter().filter(|p| l.pending.contains(*p)).count());
                    assert!(reading > 0, "nothing being read separately");
                    s.ensure_loaded(&early);
                }
            });
            assert!(
                s.generator.as_ref().is_none_or(|g| g.pending.is_empty() && g.seen == 0),
                "the model world must cover the view (no generation): site {site:?}, {:?}",
                s.generator.as_ref().map(|g| g.pending.iter().take(8).copied().collect::<Vec<_>>())
            );
            let (c, u) = collect(&session);
            seen.chunks.push(c);
            seen.uuids.push(u);
        }
        seen.adopted = ADOPTED.with(|a| a.borrow().clone());
        let mut out = Vec::new();
        for dim in [crate::dims::OVERWORLD, crate::dims::NETHER] {
            s.enter_world(dim);
            digest(&mut s, &mut out);
        }
        seen.state = total(&out);
        let mut uu = HashSet::new();
        for w in std::iter::once(s.mobs.list.slots()).chain(s.dims.parked.iter().map(|w| w.mobs.list.slots())) {
            seen.twice.extend(w.iter().flatten().map(|m| m.uuid).filter(|u| !uu.insert(*u)));
        }
        s.stop_gen();
        s.stop_parked();
        drop(s);
        TEST_OPT.with(|c| c.set(None));
        SABOTAGE.with(|c| c.set(0));
        seen
    }

    fn inputs() -> Option<(PathBuf, Arc<rc_data::VersionData>)> {
        let model = need(model_dir(), "bench model world (RUSTCRAFT_OPT_WORLD or target/perf/model)")?;
        let data = Arc::new(need(rc_testdata::version_data(), "game data cache")?);
        need(crate::registries::client_jar(&data), "client jar")?;
        Some((model, data))
    }

    fn differs(a: &Seen, b: &Seen) -> Vec<&'static str> {
        let mut d = Vec::new();
        for (i, (x, y)) in a.chunks.iter().zip(&b.chunks).enumerate() {
            let only_a: Vec<_> = x.keys().filter(|k| !y.contains_key(k)).take(6).collect();
            let only_b: Vec<_> = y.keys().filter(|k| !x.contains_key(k)).take(6).collect();
            let other: Vec<_> =
                x.iter().filter(|(k, v)| y.get(k).is_some_and(|w| w != *v)).map(|e| e.0).take(6).collect();
            if !only_a.is_empty() || !only_b.is_empty() || !other.is_empty() {
                eprintln!(
                    "site {i}: {} / {} chunks; only ref. {only_a:?}; only variant {only_b:?}; content {other:?}",
                    x.len(),
                    y.len()
                );
            }
        }
        if a.chunks != b.chunks {
            d.push("chunks sent");
        }
        for (x, y) in a.uuids.iter().zip(&b.uuids) {
            let only_a: Vec<_> = x.iter().filter(|e| !y.contains(e)).collect();
            let only_b: Vec<_> = y.iter().filter(|e| !x.contains(e)).collect();
            if !only_a.is_empty() || !only_b.is_empty() {
                eprintln!("entities: only ref. {only_a:?}; only variant {only_b:?}");
            }
        }
        if a.uuids != b.uuids {
            d.push("entities announced");
        }
        if a.adopted != b.adopted {
            d.push("adoption order");
        }
        if a.state != b.state {
            d.push("saveable state");
        }
        if !b.twice.is_empty() {
            d.push("mobs twice");
        }
        d
    }

    /// The three new variants = the old path; each sabotage is seen.
    #[test]
    fn sliced_send_and_separate_read() {
        let Some((model, data)) = inputs() else { return };
        let reference = run(&model, &data, (false, false), 0, false);
        assert!(reference.chunks.iter().all(|c| c.len() > 200), "too few chunks sent");
        assert!(reference.twice.is_empty(), "mobs twice in the reference");
        for opt in [(true, false), (false, true), (true, true)] {
            // (read slicing, second pickup): defaults, then both cut.
            for knobs in [(true, true, true), (false, false, false), (true, true, false)] {
                let got = run_with(&model, &data, opt, knobs, 0, false);
                assert!(differs(&reference, &got).is_empty(), "{opt:?} {knobs:?} : {:?}", differs(&reference, &got));
            }
        }
        // Sabotages: chunk sent before its loading, chunk forgotten, batches adopted in
        // reverse order.
        for (opt, sab) in
            [((true, true), 1), ((false, true), 1), ((true, false), 2), ((true, true), 2), ((true, true), 3)]
        {
            // Spawn square read right away cut: at 8, it covers the whole view.
            let got = run_with(&model, &data, opt, (true, true, false), sab, false);
            assert!(!differs(&reference, &got).is_empty(), "sabotage {sab} ({opt:?}) not detected");
            eprintln!("sabotage {sab} ({opt:?}) detected: {:?}", differs(&reference, &got));
        }
    }

    /// Synchronous read by another caller during the separate read: the late arrival is
    /// thrown away (neither doubled entities nor changed state); without this filter (sabotage 4), it shows.
    #[test]
    fn sync_read_during_separate_read() {
        let Some((model, data)) = inputs() else { return };
        // Reference: old path, the same 40 chunks read in advance.
        let reference = run_with(&model, &data, (false, false), (true, true, false), 0, true);
        for opt in [(false, true), (true, true)] {
            let got = run_with(&model, &data, opt, (true, true, false), 0, true);
            assert!(differs(&reference, &got).is_empty(), "{opt:?} : {:?}", differs(&reference, &got));
            let bad = run_with(&model, &data, opt, (true, true, false), 4, true);
            assert!(!differs(&reference, &bad).is_empty(), "sabotage 4 ({opt:?}) not detected");
            eprintln!("sabotage 4 ({opt:?}) detected: {:?}", differs(&reference, &bad));
        }
    }

    /// Chunk that left the view during its separate read: never adopted on arrival.
    #[test]
    fn chunk_leaves_during_its_read() {
        let Some((model, data)) = inputs() else { return };
        quit_case(&model, &data, 0);
        // Sabotage 5 (wait kept outside the view): the left chunk is adopted.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| quit_case(&model, &data, 5)));
        SABOTAGE.with(|c| c.set(0));
        TEST_OPT.with(|c| c.set(None));
        assert!(r.is_err(), "sabotage 5 not detected");
    }

    fn quit_case(model: &Path, data: &Arc<rc_data::VersionData>, sabotage: u8) {
        TEST_OPT.with(|c| c.set(Some((false, true))));
        SABOTAGE.with(|c| c.set(sabotage));
        let dir = crate::tests::plain_copy(model, &format!("i02-quit{sabotage}"));
        let (mut s, _session) = open(&dir, data.clone());
        s.view = 8;
        place(&mut s, SITES[0]);
        s.update_tracking();
        s.send_chunks();
        let asked: Vec<(i32, i32)> = s.loader.as_ref().expect("read thread").pending.iter().copied().collect();
        assert!(!asked.is_empty());
        // Immediate departure at 2,000 blocks: the whole read in progress leaves the view.
        s.pos[0] += 2000.0;
        s.update_tracking();
        // One batch only requested (without slices): expected finished before the pickup.
        let t = Instant::now();
        while s.loader.as_ref().unwrap().ready_len() == 0 {
            assert!(t.elapsed() < Duration::from_secs(300), "anti-hang guard: batch never read");
            std::thread::sleep(Duration::from_millis(2));
        }
        s.poll_loader();
        assert!(asked.iter().all(|p| !s.chunks.contains_key(p)), "chunk left adopted");
        TEST_OPT.with(|c| c.set(None));
        s.stop_gen();
        s.stop_parked();
    }

    /// Bench (measurement, not a proof): plains32 entry then teleport into the explored zone,
    /// ticks of 50 ms; per variant: first chunk sent, empty queue, longest call and
    /// p99 of the "chunks" part of the tick. `RAYON_NUM_THREADS=1`: one core.
    #[test]
    #[ignore = "measurement bench"]
    fn bench_chunk_sending() {
        let Some((model, data)) = inputs() else { return };
        let variants = [
            ((false, false), true, true),
            ((true, false), false, true),
            ((true, false), true, true),
            ((false, true), true, true),
            ((true, true), true, false),
            ((true, true), true, true),
            ((true, true), false, true),
        ];
        for (opt, split, near) in variants {
            TEST_NEAR.with(|c| c.set(Some(near)));
            TEST_SPLIT.with(|c| c.set(Some(split)));
            TEST_OPT.with(|c| c.set(Some(opt)));
            let dir = crate::tests::plain_copy(
                &model,
                &format!("i02-bench-{}{}{}{}", opt.0 as u8, opt.1 as u8, split as u8, near as u8),
            );
            let (mut s, session) = open(&dir, data.clone());
            // Plains entry at 32, then teleports to already generated sites of the model
            // (forest, village: on disk, not yet loaded) at 12.
            let stages: [(&str, i32, Site); 3] = [
                ("entry plains32", 32, SITES[0]),
                ("teleport forest", 12, (crate::dims::OVERWORLD, 64.5, 75.0, 4128.5)),
                ("teleport village", 12, (crate::dims::OVERWORLD, -1407.5, 76.0, 348.5)),
            ];
            for (name, view, site) in stages {
                s.view = view;
                place(&mut s, site);
                let _ = session.events.try_iter().count();
                let t0 = Instant::now();
                let mut first = None;
                let mut n = 0usize;
                let mut d = pump(&mut s, Duration::from_millis(50), usize::MAX, |_| {
                    for e in session.events.try_iter() {
                        if matches!(e, rc_client::Event::Chunk(_)) {
                            first.get_or_insert_with(|| t0.elapsed());
                            n += 1;
                        }
                    }
                });
                let all = t0.elapsed();
                d.sort_by(f64::total_cmp);
                eprintln!(
                    "bench_send {opt:?} slicing {split} near {near} {name}: {n} chunks, first at {:.1} ms, all at {:.1} ms, {} ticks, \
                     max call {:.1} ms, p99 {:.1} ms, median {:.2} ms (rayon threads {})",
                    first.map_or(f64::NAN, |f| f.as_secs_f64() * 1e3),
                    all.as_secs_f64() * 1e3,
                    d.len(),
                    d[d.len() - 1],
                    d[(d.len() * 99 / 100).min(d.len() - 1)],
                    d[d.len() / 2],
                    rayon::current_num_threads()
                );
            }
            s.stop_gen();
            s.stop_parked();
            drop(s);
            let _ = std::fs::remove_dir_all(&dir);
        }
        TEST_OPT.with(|c| c.set(None));
        TEST_SPLIT.with(|c| c.set(None));
        TEST_NEAR.with(|c| c.set(None));
    }
}
