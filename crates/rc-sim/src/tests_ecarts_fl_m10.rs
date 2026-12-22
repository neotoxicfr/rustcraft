//! Small waits of the server's tick: F3's generator lines read without waiting for the generator,
//! the data files of a save written from memory alone, with what the game writes in them.

use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use rc_proto::nbt::Nbt;

use super::{BuiltGenerator, ThreadGenerator, force};

/// F3 open on reaching a dimension whose generation thread still builds its generator: the tick
/// goes on, the lines before stay on screen, and the ones asked for come once it is built.
/// Before: the tick waited for the whole construction.
#[test]
fn f3_lines_never_hold_the_tick_for_the_generator() {
    let Some((mut s, _dir)) = super::tests::world("f3-no-wait", 20_261_222, true) else { return };
    force(&["F3_GENERATOR_NO_WAIT"], Some(true));
    let built = BuiltGenerator { dg: s.locate_gen().expect("generator"), structures: true };
    let screen = s.gen_debug.clone();
    screen.request([0, 64, 0]);
    s.gen_debug_tick();
    let before = screen.request([0, 64, 0]);
    assert_eq!(before.len(), 1, "setup: {before:?}");

    let being_built = ThreadGenerator::default();
    s.generator.as_mut().expect("generation thread").thread_generator = being_built.clone();
    // A tick that waits is let go after a minute, the generator then built.
    let (tick_over, watched) = channel::<()>();
    let (late, late_generator) = (being_built.clone(), built.clone());
    let watch = std::thread::spawn(move || {
        if watched.recv_timeout(Duration::from_secs(60)) == Err(RecvTimeoutError::Timeout) {
            let _ = late.set(Some(late_generator));
        }
    });
    let there = [4000, 64, 4000];
    screen.request(there);
    s.gen_debug_tick();
    assert!(being_built.get().is_none(), "the tick waited for the generator");
    drop(tick_over);
    watch.join().expect("watch thread");
    assert_eq!(screen.request(there), before, "the lines before leave the screen");

    assert!(being_built.set(Some(built)).is_ok());
    s.gen_debug_tick();
    let lines = screen.request(there);
    assert_ne!(lines, before, "the lines asked for never came");
    assert_eq!(lines, s.gen_debug_lines(there));
}

/// Names of the fields of a compound, sorted.
fn fields(v: Option<&Nbt>) -> Vec<&str> {
    let Some(Nbt::Compound(f)) = v else { panic!("no compound: {v:?}") };
    let mut names: Vec<&str> = f.iter().map(|(k, _)| k.as_str()).collect();
    names.sort_unstable();
    names
}

/// `weather.dat` and `random_sequences.dat` rewritten hold the game's fields only: what another
/// program had added is gone, as in the game, which writes them from memory. Before: both files
/// were read again on the tick of the save to keep it.
#[test]
fn rewritten_data_files_hold_what_the_game_writes_only() {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-data-files-{}", std::process::id())));
    let folder = dir.join("data").join("minecraft");
    std::fs::create_dir_all(&folder).expect("data folder");
    let write = |file: &str, data: Vec<(&str, Nbt)>| {
        let mut data: Vec<(String, Nbt)> = data.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        data.push(("added".into(), Nbt::Int(1)));
        let root = Nbt::Compound(vec![
            ("added".into(), Nbt::Int(1)),
            ("data".into(), Nbt::Compound(data)),
            ("DataVersion".into(), Nbt::Int(crate::chunk::DATA_VERSION)),
        ]);
        std::fs::write(folder.join(file), crate::nbtio::gzip(&crate::nbtio::encode_root(&root))).expect("data file");
    };
    write("weather.dat", vec![("raining", Nbt::Byte(1)), ("rain_time", Nbt::Int(500))]);
    write("random_sequences.dat", vec![("salt", Nbt::Int(3)), ("sequences", Nbt::Compound(Vec::new()))]);

    let mut weather = crate::weather::Weather::read(&dir);
    assert!(weather.raining, "setup: weather not read");
    weather.rain_time -= 1;
    let (_, root) = weather.to_nbt(&dir).expect("weather changed");
    assert_eq!(fields(Some(&root)), ["DataVersion", "data"]);
    assert_eq!(fields(root.get("data")), ["clear_weather_time", "rain_time", "raining", "thunder_time", "thundering"]);
    assert_eq!(root.get("data").and_then(|d| crate::nbtio::int(d, "rain_time")), Some(499));

    let mut sequences = crate::rng::Sequences::load(&dir, 1);
    let _ = sequences.get("minecraft:drawn").next_int_bound(5);
    let root = sequences.to_nbt().expect("sequence drawn");
    assert_eq!(fields(Some(&root)), ["DataVersion", "data"]);
    assert_eq!(fields(root.get("data")), ["include_sequence_id", "include_world_seed", "salt", "sequences"]);
    assert_eq!(root.get("data").and_then(|d| crate::nbtio::int(d, "salt")), Some(3));
}
