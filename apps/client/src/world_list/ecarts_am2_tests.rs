//! Opening of a world whose generation settings the game cannot read.

use super::tests::{list, settle, solo, summary, tmp, write_settings};
use super::*;

/// Generation settings missing or damaged, and no pack to give the world its overworld: the game's
/// loading failure screen, then its alert in safe mode; nothing is written. The old code opened the
/// world, with the seed 0 and nothing to generate.
#[test]
fn unreadable_generation_settings_stop_the_opening() {
    let lang = rc_text::Lang::default();
    let dir = tmp("am2-settings");
    let file = dir.join("data").join("minecraft").join("world_gen_settings.dat");
    let opened = |stage: fn(&Path) -> Vec<Msg>| {
        let mut s = solo();
        s.stack.push(list(vec![summary(&dir)]));
        let _ = s.apply(&lang, stage(&dir));
        (settle(&mut s), s.stack.pop())
    };
    let normal = |dir: &Path| vec![Msg::Open(dir.to_owned(), Stage::Experimental)];
    let safe = |dir: &Path| LoadFailure::new(dir.to_owned()).answer(&[Event::Press(1)]);
    for damaged in [false, true] {
        if damaged {
            write_settings(&dir, &[]);
            std::fs::write(&file, b"damaged").expect("settings");
        }
        let (out, screen) = opened(normal);
        assert!(out.is_empty() && matches!(screen, Some(Scr::LoadFailure(_))), "damaged {damaged}");
        let (out, screen) = opened(safe);
        assert!(out.is_empty() && matches!(screen, Some(Scr::Alert(_, ConfirmAction::CancelOpen))), "damaged {damaged}");
        assert_eq!(std::fs::read(&file).ok(), damaged.then(|| b"damaged".to_vec()));
    }
    write_settings(&dir, &[]);
    let (out, _) = opened(normal);
    assert!(matches!(out.as_slice(), [Out::Open(d, Opening::Normal)] if *d == dir));
    let _ = std::fs::remove_dir_all(&dir);
}
