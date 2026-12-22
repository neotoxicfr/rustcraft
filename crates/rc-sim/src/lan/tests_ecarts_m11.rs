//! A LAN guest in bed when the world closes, then coming back.

use rc_data::PropKey;

use super::tests_g3f05::{FLOOR, join, open, publish};

/// The world closing leaves a guest asleep in its file and its bed occupied; the guest coming back
/// frees it and stays where its file puts it, up. Before: the file said nothing of the bed, which
/// stayed occupied for good.
#[test]
fn a_guest_saved_asleep_frees_its_bed_on_return() {
    let mut t = open("m11-guest");
    let (foot, head) = ([2, FLOOR + 1, 2], [3, FLOOR + 1, 2]);
    for (at, part) in [(foot, "foot"), (head, "head")] {
        let props = [("facing", "east"), ("part", part)].map(|(k, v)| (k.to_owned(), v.to_owned()));
        let state = t.s.state_with("minecraft:red_bed", &props).expect("bed state");
        t.s.set_block(at, state, 2);
    }
    for c in &mut t.s.clocks {
        c.1 = 18000;
    }
    publish(&mut t, false);
    let _first = join(&mut t, "Sleeper", 2);
    let pillow = t.s.as_guest(0, |sv| {
        sv.pos = [1.5, f64::from(FLOOR + 1), 2.5];
        assert!(sv.use_bed(foot));
        assert_eq!(sv.life.vit.sleeping, Some(head), "setup: guest in bed");
        sv.pos
    });
    let asleep = |t: &super::tests_g3f05::T, seat: usize| {
        let ctx = t.s.lan.as_ref().expect("open").guests[seat].ctx.as_ref().expect("guest in game");
        (ctx.vit.sleeping, ctx.pos)
    };
    t.s.save(true);
    assert_eq!(asleep(&t, 0), (Some(head), pillow), "the save leaves it asleep");
    // Cut there, then back: only the player file remembers the guest.
    t.s.lan.as_mut().expect("open").guests.clear();
    assert_eq!(t.s.prop(head, PropKey::Occupied), Some("true"));
    let _again = join(&mut t, "Sleeper", 2);
    assert_eq!(asleep(&t, 0), (None, pillow));
    assert_eq!(t.s.prop(head, PropKey::Occupied), Some("false"), "bed freed");
}
