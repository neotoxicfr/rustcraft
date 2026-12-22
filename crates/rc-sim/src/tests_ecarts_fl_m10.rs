//! Small waits of the server's tick: F3's generator lines read without waiting for the generator,
//! the data files of a save written from memory alone, with what the game writes in them.

use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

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
