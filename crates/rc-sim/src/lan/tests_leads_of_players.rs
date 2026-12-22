//! Leads and the players of an open world: a lead a guest ties stays the guest's whoever is
//! installed (pull, link, `execute on leasher`, a lead read back), a guest away in another world
//! keeps it unpulled, and a mount steered by a guest pulls with the guest's movement.

use super::tests_g3f05::{FLOOR, T, feet, guest_ready, host_ready, join, open, publish};
use crate::commands::ents::E;
use crate::mobs::leash::{self, Anchor, Holder, Leash};
use crate::mobs::mob::{Mob, Passenger};
use crate::mobs::species::Kind;
use crate::player::Stack;

fn guest(t: &T) -> &super::ctx::PlayerCtx {
    t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap()
}

fn guest_mut(t: &mut T) -> &mut super::ctx::PlayerCtx {
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap()
}

fn spawn(t: &mut T, kind: Kind, pos: [f64; 3]) -> i32 {
    let m = t.s.new_mob(kind, pos, 0.0);
    let id = m.id;
    t.s.add_mob(m);
    id
}

fn mob(t: &T, id: i32) -> &Mob {
    t.s.mob_ref(id).expect("mob")
}

/// Lead tick of mob `id`, with whoever is installed now.
fn lead_tick(t: &mut T, id: i32) {
    let i = t.s.mob_index(id).expect("mob");
    let mut m = t.s.mobs.list.take(i).expect("mob");
    t.s.leash_tick(&mut m);
    t.s.mobs.list.put(i, m);
}

/// A guest ties a cow; the host, installed, stands 20 blocks away. The lead stays the guest's:
/// `execute on leasher` names the guest, the pull goes toward the guest (the host's distance
/// would snap it), a lead read back finds the guest, and with the guest gone to another world the
/// lead stays without pulling. Fails on the code before (the installed host was taken for the
/// holder: the lead snapped at the first tick, and a guest's lead read back was never found).
#[test]
fn a_guests_lead_stays_the_guests_whoever_is_installed() {
    let mut t = open("lead-of-a-guest");
    publish(&mut t, false);
    let _g = join(&mut t, "Guest", 2);
    host_ready(&mut t, [-19.5, f64::from(FLOOR + 1), 0.5]);
    guest_ready(&mut t, feet([5, FLOOR + 1, 0]));
    let cow = spawn(&mut t, Kind::Cow, feet([-2, FLOOR + 1, 0]));
    let guest_id = guest(&t).player_id;
    let tied = t.s.as_guest(0, |sv| {
        let hand = 36 + sv.held as usize;
        sv.slots[hand] = Some(Stack { id: leash::LEAD.into(), count: 1, components: None });
        let i = sv.mob_index(cow).expect("cow");
        let mut m = sv.mobs.list.take(i).expect("cow");
        let tied = sv.leash_interact(&mut m, hand);
        sv.mobs.list.put(i, m);
        tied
    });
    assert_eq!(tied, Some(true), "the guest could not tie the cow");
    assert_eq!(t.s.relation_leasher(E::Mob(cow)), Some(E::OtherPlayer(guest_id)), "leasher of the guest's cow");

    // The host clicks it, a lead in hand: the cow stays the guest's and the lead in hand.
    let hand = 36 + t.s.held as usize;
    t.s.slots[hand] = Some(Stack { id: leash::LEAD.into(), count: 1, components: None });
    t.s.pos = feet([0, FLOOR + 1, 0]);
    let i = t.s.mob_index(cow).expect("cow");
    let mut m = t.s.mobs.list.take(i).expect("cow");
    let clicked = t.s.leash_interact(&mut m, hand);
    t.s.mobs.list.put(i, m);
    assert_eq!(clicked, None, "the host's click on the guest's cow is consumed");
    assert_eq!(t.s.relation_leasher(E::Mob(cow)), Some(E::OtherPlayer(guest_id)), "the host took the guest's cow");
    t.s.pos = [-19.5, f64::from(FLOOR + 1), 0.5];

    lead_tick(&mut t, cow);
    assert_eq!(leash::holder(mob(&t, cow)), Some(Holder::Player), "the guest's lead snapped at the host's distance");
    assert!(mob(&t, cow).vel[0] > 0.0, "pulled away from the guest: {:?}", mob(&t, cow).vel);

    // Read back from a save: the holder is looked for by the lead's UUID.
    let i = t.s.mob_index(cow).expect("cow");
    let m = t.s.mobs.list.get_mut(i).expect("cow");
    m.leash.as_mut().expect("lead").holder = None;
    lead_tick(&mut t, cow);
    assert_eq!(leash::holder(mob(&t, cow)), Some(Holder::Player), "the guest's lead read back is not found");

    // The guest in another world: the lead stays, nothing pulls.
    guest_mut(&mut t).client_world = "minecraft:the_nether".into();
    let i = t.s.mob_index(cow).expect("cow");
    t.s.mobs.list.get_mut(i).expect("cow").vel = [0.0; 3];
    lead_tick(&mut t, cow);
    assert_eq!(leash::holder(mob(&t, cow)), Some(Holder::Player), "lead dropped while its guest is away");
    assert_eq!(mob(&t, cow).vel, [0.0; 3], "pulled by a guest standing in another world");
}

/// A saddled horse steered by the guest holds a sheep's lead; the host is installed. The pull on
/// the sheep follows the guest's movement: 0.11 of it more along x when the guest moves by 0.5.
/// Fails on the code before (the installed host's movement was read: no difference).
#[test]
fn a_mount_steered_by_a_guest_pulls_with_the_guests_movement() {
    let mut t = open("lead-of-a-guest-mount");
    publish(&mut t, false);
    let _g = join(&mut t, "Guest", 2);
    host_ready(&mut t, feet([-5, FLOOR + 1, -5]));
    guest_ready(&mut t, feet([0, FLOOR + 1, 0]));
    let guest_id = guest(&t).player_id;
    let horse = spawn(&mut t, Kind::Horse, feet([0, FLOOR + 1, 0]));
    let i = t.s.mob_index(horse).expect("horse");
    let h = t.s.mobs.list.get_mut(i).expect("horse");
    h.equipment[crate::mobs::mounts::SADDLE] = Some(Stack { id: "minecraft:saddle".into(), count: 1, components: None });
    h.mount.passengers = vec![Passenger::Player(guest_id)];
    let horse_uuid = h.uuid;
    let mut sheep = t.s.new_mob(Kind::Sheep, feet([7, FLOOR + 1, 0]), 0.0);
    sheep.leash = Some(Box::new(Leash {
        holder: Some(Holder::Mob(horse)),
        anchor: Anchor::Uuid(horse_uuid),
        angular: 0.0,
        home: None,
    }));
    t.s.proj_player.known_move = [0.0; 3];
    let pull_x = |t: &mut T, guest_moves: f64| {
        guest_mut(t).proj_player.known_move = [guest_moves, 0.0, 0.0];
        let mut s = sheep.clone();
        t.s.leash_tick(&mut s);
        assert!(leash::is_leashed(&s), "lead lost");
        s.vel[0]
    };
    let (still, moving) = (pull_x(&mut t, 0.0), pull_x(&mut t, 0.5));
    assert!((moving - still - 0.055).abs() < 1e-9, "pull of the guest's movement: {still} then {moving}");
}
