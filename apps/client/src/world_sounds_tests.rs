//! Sustained sounds of the client: elytra loop and End flash sound, on an engine
//! with no output and a synthetic table.

use std::path::PathBuf;
use std::sync::Arc;

use rc_assets::Assets;
use rc_audio::{AudioEngine, SoundTable};

use super::*;

const JSON: &str = r#"{
  "item.elytra.flying": {"sounds": ["test/elytra"]},
  "weather.end_flash": {"sounds": ["test/flash"]}
}"#;

/// Engine with no output on minimal resources in `target/test-audio-client/<name>`.
fn engine(name: &str) -> AudioEngine {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-audio-client").join(name);
    let snd = dir.join("assets/minecraft/sounds/test");
    std::fs::create_dir_all(&snd).unwrap();
    for f in ["elytra", "flash"] {
        std::fs::write(snd.join(format!("{f}.ogg")), b"x").unwrap();
    }
    std::fs::write(dir.join("assets/minecraft/sounds.json"), JSON).unwrap();
    let a = Arc::new(Assets::new(vec![rc_assets::Source::dir(&dir)]));
    let t = SoundTable::load(&[&*a]);
    assert_eq!(t.len(), 2, "incomplete synthetic table");
    AudioEngine::headless(a, t, 48_000).0
}

/// Volume and pitch of the elytra loop (game values): silent 20 ticks, fade-in until
/// 40, speed² / 4 capped at 1, pitch raised beyond 0.8.
#[test]
fn elytra_volume_and_pitch() {
    assert_eq!(elytra_params(1, 4.0), (0.0, 1.0));
    assert_eq!(elytra_params(19, 4.0), (0.0, 1.0));
    assert_eq!(elytra_params(20, 4.0), (0.0, 1.0));
    assert_eq!(elytra_params(30, 2.0), (0.25, 1.0));
    assert_eq!(elytra_params(40, 2.0), (0.5, 1.0));
    let (v, p) = elytra_params(50, 3.6);
    assert!((v - 0.9).abs() < 1e-6 && (p - 1.1).abs() < 1e-6, "{v} {p}");
    assert_eq!(elytra_params(50, 100.0), (1.0, 1.2));
    assert_eq!(elytra_params(50, 0.5e-7), (0.0, 1.0));
}

/// The loop starts when gliding begins, follows the player, becomes audible after 20 ticks and
/// stops as soon as the flight has ceased past those 20 ticks; resuming starts a new loop.
#[test]
fn elytra_loop_follows_fall_flying() {
    let mut a = engine("elytra");
    let mut ws = WorldSounds::default();
    let mut p = rc_physics::Player::new([10.0, 80.0, -5.0], 0.0, 0.0);
    p.vel = [1.0, -1.0, 0.0];
    ws.tick_elytra(&mut a, &p);
    assert!(ws.elytra.is_empty(), "no sound without gliding");
    p.fall_flying = true;
    ws.tick_elytra(&mut a, &p);
    assert_eq!(ws.elytra.len(), 1, "loop started on gliding");
    let h = ws.elytra[0].0;
    let (pos, gain, _) = a.sound_params(h).unwrap();
    assert_eq!((pos, gain), ([10.0, 80.0, -5.0], 0.0), "placed on the player, silent at the start");
    for _ in 0..29 {
        ws.tick_elytra(&mut a, &p);
    }
    // Tick 30: speed² 2 → 0.5 × (10 / 20).
    assert_eq!(a.sound_params(h).unwrap().1, 0.25);
    assert_eq!(ws.elytra.len(), 1, "a single loop while the flight continues");
    p.fall_flying = false;
    ws.tick_elytra(&mut a, &p);
    assert!(ws.elytra.is_empty() && !a.is_playing(h), "stopped at the end of the flight");
    // Flight resumed then stopped before 20 ticks: the loop holds until the 21st tick.
    p.fall_flying = true;
    ws.tick_elytra(&mut a, &p);
    p.fall_flying = false;
    for _ in 0..19 {
        ws.tick_elytra(&mut a, &p);
    }
    assert_eq!(ws.elytra.len(), 1);
    ws.tick_elytra(&mut a, &p);
    assert!(ws.elytra.is_empty());
}

/// End flash sound: 30 ticks after the start, 10 blocks from the camera in the direction
/// of the flash, unattenuated, then repositioned with the camera.
#[test]
fn end_flash_sound_is_delayed_and_follows_camera() {
    let mut a = engine("end-flash");
    let mut ws = WorldSounds::default();
    // Pitch 0, yaw 0: direction (0, 0, 1) (yaw shifted by a half turn, cosine of the
    // pitch sign-flipped: the two compensate).
    ws.queue_end_flash((0.0, 0.0));
    let cam = [100.0, 64.0, 100.0];
    for _ in 0..29 {
        ws.tick_end_flash(&mut a, cam);
    }
    assert!(ws.end_flash.is_none(), "too early");
    ws.tick_end_flash(&mut a, cam);
    let (h, _) = ws.end_flash.expect("started at the 30th tick");
    let (pos, gain, pitch) = a.sound_params(h).unwrap();
    assert_eq!((gain, pitch), (1.0, 1.0));
    assert!((pos[0] - 100.0).abs() < 1e-5 && pos[1] == 64.0 && (pos[2] - 110.0).abs() < 1e-5, "{pos:?}");
    ws.tick_end_flash(&mut a, [0.0, 0.0, 0.0]);
    let pos = a.sound_params(h).unwrap().0;
    assert!(pos[0].abs() < 1e-5 && (pos[2] - 10.0).abs() < 1e-5, "follows the camera: {pos:?}");
}

/// Respawn in another dimension (leaving the End): the queued flash does not ring at the
/// 30th tick and the one playing stops; the elytra loops too.
#[test]
fn respawn_to_other_dimension_drops_end_flash_and_elytra() {
    let mut a = engine("respawn-dimension");
    let mut ws = WorldSounds::default();
    let cam = [0.0, 64.0, 0.0];
    ws.queue_end_flash((0.0, 0.0));
    for _ in 0..30 {
        ws.tick_end_flash(&mut a, cam);
    }
    let (playing, _) = ws.end_flash.expect("started at the 30th tick");
    ws.queue_end_flash((0.0, 0.0));
    let mut p = rc_physics::Player::new([0.0, 80.0, 0.0], 0.0, 0.0);
    p.fall_flying = true;
    ws.tick_elytra(&mut a, &p);
    let loop_h = ws.elytra[0].0;
    ws.respawn(Some(&mut a), true);
    assert!(!a.is_playing(playing) && !a.is_playing(loop_h), "sounds of the old world stopped");
    for _ in 0..30 {
        ws.tick_end_flash(&mut a, cam);
    }
    assert!(ws.end_flash.is_none(), "queued flash dropped");
    // Still gliding: the new player restarts a loop (silent for 20 ticks).
    ws.tick_elytra(&mut a, &p);
    assert_eq!(ws.elytra.len(), 1);
    assert_eq!(a.sound_params(ws.elytra[0].0).unwrap().1, 0.0);
}

/// Entering a world stops every sound of the engine, not only the client's own loops: a sound
/// this module does not track (the menu music, a record) kept playing before.
#[test]
fn entering_a_world_stops_every_sound() {
    let mut a = engine("join-stops-all");
    let mut ws = WorldSounds::default();
    let untracked = a
        .play_request(rc_audio::SoundRequest::new("minecraft:weather.end_flash", Category::Record))
        .expect("sound started");
    let queued = a.play_request(rc_audio::SoundRequest::new("minecraft:weather.end_flash", Category::Record).delay(40));
    ws.join(Some(&mut a));
    assert!(!a.is_active(untracked), "untracked sound still active");
    assert!(queued.is_none_or(|h| !a.is_active(h)), "deferred sound kept");
    assert_eq!(a.events().count(), 0, "channels left after the total stop");
    assert!(!ws.music_stop_pending, "entering a world does not stop the music on purpose");
    // Changing dimension also stops the music on purpose, at the next music tick.
    ws.respawn(Some(&mut a), true);
    assert!(ws.music_stop_pending);
    let mut same = WorldSounds::default();
    same.respawn(Some(&mut a), false);
    assert!(!same.music_stop_pending, "same dimension: music untouched");
}

/// Respawn in the same dimension: the queued flash still rings, only the elytra loop
/// of the old player stops and a new one starts.
#[test]
fn respawn_same_dimension_keeps_end_flash_restarts_elytra() {
    let mut a = engine("respawn-same");
    let mut ws = WorldSounds::default();
    ws.queue_end_flash((0.0, 0.0));
    let mut p = rc_physics::Player::new([0.0, 80.0, 0.0], 0.0, 0.0);
    p.fall_flying = true;
    ws.tick_elytra(&mut a, &p);
    let old = ws.elytra[0].0;
    ws.respawn(Some(&mut a), false);
    assert!(ws.elytra.is_empty() && !a.is_playing(old), "old player's loop stopped");
    ws.tick_elytra(&mut a, &p);
    assert_eq!(ws.elytra.len(), 1, "new loop for the new player");
    for _ in 0..30 {
        ws.tick_end_flash(&mut a, [0.0, 64.0, 0.0]);
    }
    assert!(ws.end_flash.is_some(), "same world: the flash rings");
}

/// The local player's landing sounds, from the block landed on and the damage expected: the
/// player's fall sound (the big one beyond 4) then the block's; honey plays its slide sound first,
/// whatever the fall, and its fall sound again after the damage; powder snow the player's small
/// fall sound from 4 blocks, the big one from 7; slime nothing. Never the server's: it leaves the
/// player out. Slides along honey: one sound per draw of 0 out of 5.
#[test]
fn landing_and_slide_sounds_of_the_local_player() {
    let Some(d) = rc_testdata::version_data() else { return };
    let phys = Tables::new(&d);
    let state = |name: &str| d.block_named(name).map(|b| b.default_state).expect(name);
    let (honey, snow, stone) = (state("minecraft:honey_block"), state("minecraft:powder_snow"), state("minecraft:stone"));
    let mut p = Player::new([0.5, 64.0, 0.5], 0.0, 0.0);
    let small: Sound = ("minecraft:entity.player.small_fall", 1.0, 1.0);
    let big: Sound = ("minecraft:entity.player.big_fall", 1.0, 1.0);
    let slide: Sound = (HONEY_SLIDE, 1.0, 1.0);
    let rock: Sound = ("minecraft:block.stone.fall", 0.5, 0.75);
    let sticky: Sound = ("minecraft:block.honey_block.fall", 0.5, 0.75);
    let land = |p: &Player, s: u32, fall: f64, shift: bool| landing_sounds(&d, &phys, p, (s, fall), s, shift);
    assert_eq!(land(&p, honey, 0.1, false), [slide]);
    assert_eq!(land(&p, honey, 9.0, false), [slide, small, sticky, sticky]);
    assert_eq!(land(&p, snow, 3.9, false), []);
    assert_eq!(land(&p, snow, 4.0, false), [small]);
    assert_eq!(land(&p, snow, 7.0, false), [big]);
    assert_eq!(land(&p, stone, 3.5, false), []);
    assert_eq!(land(&p, stone, 7.0, false), [small, rock], "4 of damage");
    assert_eq!(land(&p, stone, 8.0, false), [big, rock], "5 of damage");
    let slime = state("minecraft:slime_block");
    assert_eq!((land(&p, slime, 20.0, false), land(&p, slime, 20.0, true)), (vec![], vec![]));
    // The attributes received from the server, and a player who may fly.
    p.set_attribute("minecraft:safe_fall_distance", 10.0, Vec::new());
    assert_eq!(land(&p, stone, 8.0, false), []);
    p.set_attribute("minecraft:safe_fall_distance", 3.0, Vec::new());
    p.may_fly = true;
    assert_eq!(land(&p, stone, 30.0, false), []);
    p.may_fly = false;
    // On a mount it steers: the fall passed on, and no block in the air under its feet.
    let mut heard = Vec::new();
    assert!(hurting_fall(&d, &p, 0, (9.0, 1.0), &mut heard));
    assert_eq!(heard, [big]);
    let mut draws = [0, 3, 0, 4, 1].into_iter();
    assert_eq!(honey_slide_sounds(5, || draws.next().unwrap()), 2);
    assert_eq!(honey_slide_sounds(0, || panic!("drawn without a slide")), 0);
}

fn nbt(v: &serde_json::Value) -> rc_proto::nbt::Nbt {
    use rc_proto::nbt::Nbt;
    match v {
        serde_json::Value::String(s) => Nbt::String(s.clone()),
        serde_json::Value::Object(o) => Nbt::Compound(o.iter().map(|(k, v)| (k.clone(), nbt(v))).collect()),
        v => Nbt::Float(v.as_f64().expect("number") as f32),
    }
}

/// One pack in the resource packs and in the data packs of the world: the set it replaces is still
/// looked for in the game's jar, not in the pack. Sets sent as the game has them change nothing.
#[test]
fn a_pack_of_both_kinds_replaces_a_block_sound_set() {
    let Some(data) = rc_testdata::version_data() else { return };
    let jar = rc_data::locate(&data.version).expect("installation").client_jar;
    const FILE: &str = "data/minecraft/block_sound_set/stone.json";
    let placed = r#"{"volume":0.5,"step_sound":"minecraft:block.wool.step"}"#;
    let pack = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-audio-client/pack-of-both");
    std::fs::create_dir_all(pack.join(FILE).parent().unwrap()).unwrap();
    std::fs::write(pack.join(FILE), placed).unwrap();
    std::fs::write(pack.join("pack.mcmeta"), r#"{"pack":{"description":"","min_format":1,"max_format":999}}"#).unwrap();
    let stacked = Assets::for_install(&jar, &[pack], None).expect("resources");
    assert_eq!(stacked.read(FILE).as_deref(), Some(placed.as_bytes()), "the pack hides the game's file");
    let sent = |file: &[u8]| vec![("minecraft:stone".to_owned(), Some(nbt(&serde_json::from_slice(file).expect("JSON"))))];
    let sounds = with_block_sounds(&data, &sent(placed.as_bytes())).expect("replaced");
    let stone = data.default_state_of("minecraft:stone").expect("stone");
    let set = sound_type(&sounds, stone).expect("set");
    assert_eq!((set.volume, set.step.as_str(), set.hit.as_str()), (0.5, "minecraft:block.wool.step", ""));
    let own = Assets::for_install(&jar, &[], None).expect("resources").read(FILE).expect("the game's file");
    assert!(with_block_sounds(&data, &sent(&own)).is_none(), "the game's own set");
}
