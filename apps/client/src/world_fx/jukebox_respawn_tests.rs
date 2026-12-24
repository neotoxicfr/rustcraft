//! Songs of the jukeboxes when the player respawns, on a sound engine with no output: another
//! dimension cuts everything, the same one stops them as their columns come back.

use std::sync::Arc;

use rc_assets::Assets;
use rc_audio::{AudioEngine, Category, SoundHandle, SoundRequest, SoundTable};

use super::WorldFx;
use crate::audio_slot::Audio;
use crate::world_sounds::WorldSounds;

const JUKEBOX: [i32; 3] = [3, 64, -5];

/// Engine with no output, on one synthetic sound (`minecraft:song`) in
/// `target/test-audio-client/<name>`.
pub(super) fn engine(name: &str) -> AudioEngine {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-audio-client").join(name);
    let sounds = dir.join("assets/minecraft/sounds/test");
    std::fs::create_dir_all(&sounds).unwrap();
    std::fs::write(sounds.join("song.ogg"), b"x").unwrap();
    std::fs::write(dir.join("assets/minecraft/sounds.json"), r#"{"song": {"sounds": ["test/song"]}}"#).unwrap();
    let assets = Arc::new(Assets::new(vec![rc_assets::Source::dir(&dir)]));
    let table = SoundTable::load(&[&*assets]);
    AudioEngine::headless(assets, table, 48_000).0
}

/// Engine where the song of a jukebox at [`JUKEBOX`] plays.
fn playing(name: &str) -> (Audio, WorldFx, SoundHandle) {
    let mut engine = engine(name);
    let at = JUKEBOX.map(|v| f64::from(v) + 0.5);
    let song = engine.play_request(SoundRequest::new("minecraft:song", Category::Record).at(at).volume(4.0)).unwrap();
    let mut fx = WorldFx::default();
    fx.jukebox.insert(JUKEBOX, Some(song));
    (Audio::ready(engine), fx, song)
}

fn column(x: i32, z: i32) -> rc_world::Column {
    rc_world::Column {
        x,
        z,
        sections: Box::default(),
        sky_light: Box::default(),
        block_light: Box::default(),
        heightmaps: Default::default(),
    }
}

/// Through a portal: the song and every other sound of the world left stop at the respawn packet.
#[test]
fn another_dimension_stops_the_song() {
    let (mut audio, mut fx, song) = playing("jukebox-portal");
    let mut dimension = "minecraft:overworld".to_owned();
    let mut sounds = WorldSounds::default();
    fx.respawn(&mut dimension, "minecraft:the_nether".into(), &mut sounds, audio.get());
    assert_eq!(dimension, "minecraft:the_nether");
    assert!(fx.jukebox.is_empty());
    assert!(!audio.get().unwrap().is_playing(song), "the song goes on in the other dimension");
}

/// The session's part of the respawn packet runs before the game's, which compares the dimension
/// left with the one joined: written there already, no change of dimension was ever seen.
#[test]
fn the_session_leaves_the_dimension_to_the_game() {
    let source = include_str!("../flow.rs");
    let (_, body) = source.split_once("fn session_event(").expect("session_event");
    let (body, _) = body.split_once("fn session_end(").expect("session_end");
    assert!(body.contains("Event::Respawn"), "the respawn packet is no longer read here");
    assert!(!body.contains("self.dimension ="), "dimension written before the game compares it");
}

/// Death next to the jukebox: the world is kept and the song with it, until its column comes back,
/// over the old one if the client still has it, or alone if the view centre left it out.
#[test]
fn a_column_sent_again_after_a_respawn_stops_its_song() {
    let (mut audio, mut fx, song) = playing("jukebox-death");
    let mut dimension = "minecraft:overworld".to_owned();
    fx.respawn(&mut dimension, "minecraft:overworld".into(), &mut WorldSounds::default(), audio.get());
    assert!(audio.get().unwrap().is_playing(song), "same world: the song goes on");
    let mut ents = crate::entities::Entities::default();
    fx.column_received(&mut column(1, -1), None, &mut audio, &mut ents, &[]);
    assert!(audio.get().unwrap().is_playing(song), "another column");
    fx.column_received(&mut column(0, -1), None, &mut audio, &mut ents, &[]);
    assert!(fx.jukebox.is_empty());
    assert!(!audio.get().unwrap().is_playing(song), "the column of the jukebox came back");
}
