//! The oldest worlds (1.2.1 to 1.12.2), beyond the comparisons with the official game's conversion of
//! `tests_ecarts_am5`: what the running game does with what the conversion leaves to it.

/// A guardian that does nothing new has nothing to send. The old code wrote the values of an animal
/// over its own, then its own again, and sent them at every tick: the beam started over each time.
#[test]
fn a_guardian_sends_its_values_once() {
    use crate::mobs::species::Kind;
    let (mut p, dir) = crate::tests_g3f13::open("am7-guardian");
    for kind in [Kind::Guardian, Kind::ElderGuardian] {
        let mut mob = p.s.new_mob(kind, [8.5, 64.0, 8.5], 0.0);
        mob.sync_data();
        let _ = mob.take_dirty();
        mob.sync_data();
        assert!(mob.take_dirty().is_empty(), "{kind:?}");
    }
    crate::tests_g3f13::finish(p, dir);
}
