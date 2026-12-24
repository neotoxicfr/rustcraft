//! Notifications on leaving a world, after a reload of the resources, and that of a full disk.

use super::*;
use crate::gui::tests_opt;

/// World left: nothing shown nor waiting comes back over the menus or the next server.
#[test]
fn a_world_left_takes_its_notifications_away() {
    let mut t = Toasts::default();
    for _ in 0..8 {
        t.recipe(None, None, 0.0);
        t.advancement(
            Component::text("x"),
            Frame::Task,
            ItemStack { item: 1, count: 1, added: vec![], removed: vec![] },
        );
    }
    t.update(0.0, 1.0);
    assert!(!t.active.is_empty() && !t.queue.is_empty());
    t.clear();
    assert!(t.active.is_empty() && t.queue.is_empty());
}

/// Playtime reminders (Korea) and resources loaded again after two and a half hours: the hours
/// played are kept, the timer alone starts over. The old code started again from zero.
#[test]
fn a_resource_reload_keeps_the_playtime() {
    let json = br#"{"KOR":[{"period":60,"title":"hours","message":"m"}]}"#;
    let hour = 3_600_000.0;
    let mut p = Periodic::default();
    p.reload(json, Some("KOR"), 0.0);
    for h in 0..3 {
        assert_eq!(p.poll(hour * f64::from(h)).map(|x| x.2), Some(i64::from(h)));
    }
    let reloaded = 2.5 * hour;
    p.reload(json, Some("KOR"), reloaded);
    assert_eq!(p.poll(reloaded).map(|x| x.2), Some(3));
    assert_eq!(p.poll(reloaded + hour - 1.0), None);
    assert_eq!(p.poll(reloaded + hour).map(|x| x.2), Some(4));
    // Another country: other reminders, from zero.
    p.reload(json, Some("FRA"), reloaded + hour);
    p.reload(json, Some("KOR"), reloaded + hour);
    assert_eq!(p.poll(reloaded + hour).map(|x| x.2), Some(0));
}

/// The "low disk space" warning is one of the stack, 10 s, renewed by the next one; it was drawn
/// apart, over the others.
#[test]
fn the_low_disk_space_warning_joins_the_stack() {
    let Some(e) = tests_opt::env() else { return };
    let gui = tests_opt::gui(&e, tests_opt::ALL);
    let mut t = Toasts::default();
    t.recipe(None, None, 0.0);
    crate::misc::low_disk_toast(&mut t, &gui);
    crate::misc::low_disk_toast(&mut t, &gui);
    t.update(0.0, 1.0);
    let [_, Instance { toast: Toast::System(s), .. }] = t.active.as_slice() else {
        panic!("{} shown, {} waiting", t.active.len(), t.queue.len())
    };
    let line = |l: &[rc_text::StyledChar]| l.iter().map(|c| c.c).collect::<String>();
    assert_eq!((line(&s.title[0]), s.display_ms), ("Low disk space!".to_owned(), 10_000.0));
    assert!(!s.message.is_empty());
}
