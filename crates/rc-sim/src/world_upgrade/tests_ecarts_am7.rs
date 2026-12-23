//! The oldest worlds (1.2.1 to 1.12.2), beyond the comparisons with the official game's conversion of
//! `tests_ecarts_am5`: what the running game does with what the conversion leaves to it.

use crate::commands::cmds_s9e::Services;
use crate::nbtio;
use crate::old_world_tests::snbt;

/// An animal tamed before 1.8 knows its owner by name: it belongs to that player again, and is saved
/// with the player's identifier. The old code read an animal without an owner, wild.
#[test]
fn animals_tamed_before_1_8_keep_their_owner() {
    let (mut p, dir) = crate::tests_g3f13::open("am7-owners");
    p.s.cmd.s9.profiles.services = Services {
        id_by_name: |name| (name == "known").then(|| (0x1234, "Known".to_owned())),
        profile: |_| None,
    };
    let host = p.s.uuid;
    let name = p.s.name.to_uppercase();
    let cases = [
        ("wolf", &name[..], Some(host)),
        ("wolf", "Known", Some(0x1234)),
        ("cat", "Somebody", Some(rc_client::offline_uuid("somebody"))),
        ("horse", "00000000-0000-0000-0000-000000000007", Some(7)),
        ("wolf", "", None),
        ("wolf", "longer than any name", None),
    ];
    for (n, (kind, owner, expected)) in cases.into_iter().enumerate() {
        let animal = snbt(&format!(
            r#"{{id: "minecraft:{kind}", UUID: [I; 9, 0, 0, {n}], Pos: [8.5d, 64.0d, 8.5d], Owner: "{owner}", Sitting: 1b, Tame: 1b,
                Health: 8.0f}}"#
        ));
        let id = p.s.adopt_with_passengers(9_000 + n as i32, &animal, None).expect("an animal");
        let mob = p.s.mob_ref(id).expect("the animal");
        assert_eq!(nbtio::uuid(p.s.mob_nbt(mob).get("Owner")), expected, "{kind} of {owner:?}");
        assert!(kind == "horse" || mob.tame == expected.is_some(), "{kind} of {owner:?}");
    }
    crate::tests_g3f13::finish(p, dir);
}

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
