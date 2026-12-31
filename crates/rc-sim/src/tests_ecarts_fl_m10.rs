//! Small waits of the server's tick: F3's generator lines read without waiting for the generator,
//! the data files of a save written from memory alone, with what the game writes in them.

use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use rc_proto::nbt::Nbt;

use super::{BuiltGenerator, ThreadGenerator, force};
use crate::dims::{NETHER, PortalTickets};
use crate::other_dimension_send_tests::{new_world, open_world, run};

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
    assert_eq!(before.len(), 14, "setup: {before:?}");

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

/// A portal ticket is saved with its world, like the game's: reopened, the world it holds is open
/// with its chunks around, the ticket goes on with the time it had left, and once over it leaves
/// the file, the forced chunk beside it staying. Before: never saved, and one found in the file
/// (left by the game) stayed there for good.
#[test]
fn portal_tickets_go_on_after_reopening() {
    const AT: (i32, i32) = (50, -1);
    let (mut p, dir) = new_world("saved-portal-ticket");
    p.s.place_portal_ticket(NETHER, [808.5, 64.0, -7.5]);
    for _ in 0..5 {
        p.s.game_tick();
        p.s.tick += 1;
    }
    let held =
        |p: &mut crate::blocks::probe::Probe| p.s.in_world(NETHER, |s| s.portal_tickets.to_save().collect::<Vec<_>>());
    let left = held(&mut p);
    assert!(matches!(left[..], [(AT, 1..=300)]), "setup: {left:?}");
    p.s.save(true);
    let nether = crate::world::dimension_dir(&p.s.world, NETHER);
    let file = nether.join("data").join("minecraft").join("chunk_tickets.dat");
    let saved = |kind: &str| -> Vec<Nbt> {
        let root = crate::nbtio::read_dat(&file).expect("chunk_tickets.dat");
        let tickets = crate::nbtio::list(root.get("data").and_then(|d| d.get("tickets"))).to_vec();
        tickets.into_iter().filter(|t| t.get("type").and_then(Nbt::as_str) == Some(kind)).collect()
    };
    let portal = saved("minecraft:portal");
    assert_eq!(portal.len(), 1, "saved tickets");
    assert_eq!(fields(Some(&portal[0])), ["chunk_pos", "level", "ticks_left", "type"]);
    assert_eq!(portal[0].get("level"), Some(&Nbt::Int(30)));
    assert_eq!(portal[0].get("ticks_left"), Some(&Nbt::Long(i64::from(left[0].1))));
    drop(p);

    let mut p = open_world(&dir);
    assert!(p.s.dims.parked.iter().any(|w| w.dim.name == NETHER), "the world of the ticket stays closed");
    assert_eq!(held(&mut p), left, "tickets read back");
    let around: Vec<(i32, i32)> = (-3..=3).flat_map(|x| (-3..=3).map(move |z| (AT.0 + x, AT.1 + z))).collect();
    p.s.in_world(NETHER, |s| {
        let absent: Vec<_> = around.iter().filter(|c| !s.chunks.contains_key(*c)).collect();
        assert!(absent.is_empty(), "chunks of the ticket not asked for at opening: {absent:?}");
        s.load_now(&around);
        assert!(s.chunk_entity_ticking(AT, &[]), "the ticket read back keeps nothing alive");
        // The end of the ticket: nothing left to generate around it, one tick to go.
        s.portal_tickets = PortalTickets::from_saved(vec![(AT, 1)]);
    });
    run(&mut p, "execute in minecraft:the_nether run forceload add 0 0");
    for _ in 0..10 {
        p.s.game_tick();
        p.s.tick += 1;
    }
    assert_eq!(held(&mut p), [], "the ticket never ends");
    p.s.save(true);
    assert_eq!(saved("minecraft:portal"), [], "an ended ticket stays in the file");
    assert_eq!(saved("minecraft:forced").len(), 1, "the forced chunk left the file");
}
