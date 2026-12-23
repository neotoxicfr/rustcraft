//! A chunk that the disk failed to give, then gave: it leaves for every player that looks at it.

use super::tests_commands_reach_guests::{guest, guest_mut, host_and_guest};

/// The hole is filled for the host and for the guest of the same world, not for a guest elsewhere, nor
/// for a player that does not have the place in view.
#[test]
fn a_chunk_read_late_leaves_for_every_player_of_its_world() {
    let (mut p, dir, _packets, _keep) = host_and_guest("m24-late-chunk");
    let (late, unseen) = ((40, 0), (50, 0));
    for nether in [false, true] {
        p.s.sent.insert(late);
        p.s.queue.clear();
        let world = if nether { crate::dims::NETHER } else { crate::dims::OVERWORLD };
        let g = guest_mut(&mut p, 0);
        g.client_world = world.to_owned();
        g.sent.insert(late);
        g.queue.clear();
        p.s.send_again(&[late, unseen]);
        assert_eq!(p.s.queue, [late]);
        assert!(!p.s.sent.contains(&late));
        let g = guest(&p, 0);
        assert_eq!((g.queue.contains(&late), g.sent.contains(&late)), (!nether, nether));
        assert!(!g.queue.contains(&unseen));
    }
    crate::tests_g3f13::finish(p, dir);
}
