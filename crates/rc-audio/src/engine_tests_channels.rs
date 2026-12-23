//! The channel of a sound and its entry end apart: the channel goes back to the reserve at the first
//! tick after the end, even during the pause; the entry stays 20 ticks from the start.

use super::tests_opt::{check_counts, headless, loop_at, mono_at};
use super::*;

/// The mixer, until it has said that every voice is over.
fn play_out(e: &AudioEngine, m: &mut Mixer, id: u64) {
    let mut out = vec![0.0f32; 2 * 480];
    for _ in 0..10_000 {
        if !e.events.is_empty() {
            return;
        }
        m.process(&mut out);
    }
    panic!("sound {id} never ends");
}

/// Both launch paths, in a game that runs and in a paused one.
fn each_case(mut case: impl FnMut(Opt, &str, fn(&mut AudioEngine), bool)) {
    for (opt, name) in [(Opt::NEW, "channels-new"), (Opt { ids: false, ..Opt::NEW }, "channels-old")] {
        case(opt, name, AudioEngine::tick, false);
        case(opt, name, AudioEngine::tick_paused, true);
    }
}

#[test]
fn ended_sound_frees_its_channel_at_the_next_tick() {
    each_case(|opt, name, tick, paused| {
        let (mut e, mut m) = headless(opt, name);
        let h = e.play_request(mono_at([0.0; 3], 1)).expect("sound");
        assert_eq!(e.counts, [1, 0]);
        play_out(&e, &mut m, h.0);
        tick(&mut e);
        assert_eq!((e.counts, e.active()), ([0, 0], 1), "{name}, paused {paused}");
        check_counts(&e);
        for _ in 0..MIN_LIFETIME {
            e.tick();
        }
        assert_eq!((e.counts, e.active()), ([0, 0], 0), "{name}, paused {paused}");
    });
}

/// A reserve full of sounds that have just ended (steps, explosions, farms) takes a new one at the
/// next tick, not 20 ticks later.
#[test]
fn full_reserve_of_ended_sounds_takes_a_new_one_after_a_tick() {
    each_case(|opt, name, tick, paused| {
        let (mut e, _m) = headless(opt, name);
        for i in 0..e.max_normal {
            e.play_request(loop_at([i as f64, 64.0, 0.0], i as i64)).expect("a channel each");
        }
        e.instances.values_mut().for_each(|i| i.state = State::Finished);
        assert!(e.play_request(mono_at([0.0; 3], 1)).is_none(), "channels given back at a tick only");
        tick(&mut e);
        assert_eq!((e.counts, e.active()), ([0, 0], e.max_normal), "{name}, paused {paused}");
        assert!(e.play_request(mono_at([0.0; 3], 1)).is_some(), "{name}, paused {paused}");
        check_counts(&e);
    });
}

/// A deferred sound due at the tick that gives the channels back comes before them: refused, like
/// in the game.
#[test]
fn deferred_sound_does_not_take_a_channel_freed_by_its_own_tick() {
    let (mut e, _m) = headless(Opt::NEW, "channels-deferred");
    for i in 0..e.max_normal {
        e.play_request(loop_at([i as f64, 64.0, 0.0], i as i64)).expect("a channel each");
    }
    let late = e.play_request(mono_at([0.0; 3], 1).delay(1)).expect("deferred");
    e.instances.values_mut().for_each(|i| i.state = State::Finished);
    e.tick();
    assert!(!e.instances.contains_key(&late.0), "started by a full reserve");
    assert_eq!(e.counts, [0, 0]);
}
