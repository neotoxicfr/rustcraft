//! A LAN guest hit in bed, a guest in bed or riding when the world closes, then coming back; the eye
//! of ender thrown lying down.

use crossbeam_channel::{Receiver, Sender};
use rc_client::Event;
use rc_data::PropKey;

use super::tests_commands_reach_guests::{guest, host_and_guest, host_runs};
use super::tests_g3f05::{FLOOR, T, drain, host_ready, join, open, publish};
use crate::blocks::probe::Probe;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::open_world;
use crate::player::Stack;

const FOOT: [i32; 3] = [2, FLOOR + 1, 2];
const HEAD: [i32; 3] = [3, FLOOR + 1, 2];
const BESIDE: [f64; 3] = [1.5, (FLOOR + 1) as f64, 2.5];

fn stack(id: &str) -> Option<Stack> {
    Some(Stack { id: id.into(), count: 1, components: None })
}

/// The first guest lies down in the bed, by night; returns its pillow.
fn guest_lies(t: &mut T) -> [f64; 3] {
    t.s.as_guest(0, |sv| {
        sv.pos = BESIDE;
        (sv.loaded, sv.teleport) = (true, None);
        sv.life.vit.cooldown = 0;
        sv.life.vit.health = 20.0;
        assert!(sv.use_bed(FOOT));
        assert_eq!(sv.life.vit.sleeping, Some(HEAD), "setup: guest in bed");
        sv.teleport = None;
        sv.pos
    })
}

/// A world open to one guest "Sleeper", by night, a bed at `FOOT`.
fn with_guest_and_bed(tag: &str) -> (T, super::tests_g3f05::G) {
    let mut t = open(tag);
    for (at, part) in [(FOOT, "foot"), (HEAD, "head")] {
        let props = [("facing", "east"), ("part", part)].map(|(k, v)| (k.to_owned(), v.to_owned()));
        let state = t.s.state_with("minecraft:red_bed", &props).expect("bed state");
        t.s.set_block(at, state, 2);
    }
    for c in &mut t.s.clocks {
        c.1 = 18000;
    }
    publish(&mut t, false);
    let g = join(&mut t, "Sleeper", 2);
    (t, g)
}

/// Where the damage hearts sent to the host rise from.
fn hearts(t: &T) -> Vec<[f64; 3]> {
    let kinds = &t.s.data.registry("minecraft:particle_type").expect("particles").entries;
    let kind = kinds.iter().position(|e| e == "minecraft:damage_indicator").expect("hearts") as i32;
    let of = |e: Event| match e {
        Event::Particles(p) if p.particle.kind == kind => Some(p.pos),
        _ => None,
    };
    drain(t).into_iter().filter_map(of).collect()
}

/// The host strikes a guest in bed: the hit gets it up, the hearts rise from the middle of the
/// player standing beside the bed, and the sweep takes the creature next to it, not the one next to
/// the pillow. The same hearts for a stab. Before: all of it around the pillow.
#[test]
fn a_blow_on_a_sleeping_guest_carries_on_beside_the_bed() {
    let (mut t, _g) = with_guest_and_bed("m11-struck");
    let id = t.s.lan.as_ref().expect("open").guests[0].ctx.as_ref().expect("guest").player_id;
    let pillow = guest_lies(&mut t);
    let stand = t.s.as_guest(0, |sv| {
        sv.stop_sleep_in_bed(true, true);
        sv.pos
    });
    let y = BESIDE[1];
    assert_eq!((stand, [pillow[0], pillow[2]]), ([3.5, y, 1.5], [3.5, 2.5]), "setup: up on the north side");
    let middle = [stand[0], stand[1] + f64::from(1.8f32) * 0.5, stand[2]];
    let pigs = [[3.5, y, 0.9], [3.5, y, 3.9]].map(|at| {
        let m = t.s.new_mob(Kind::Pig, at, 0.0);
        let id = m.id;
        t.s.add_mob(m);
        id
    });
    let health = |t: &T, id: i32| t.s.mob_ref(id).expect("pig").health;
    let full = health(&t, pigs[0]);

    host_ready(&mut t, [1.5, y, 2.4]);
    t.s.on_ground = true;
    t.s.slots[36] = stack("minecraft:wooden_sword");
    t.s.held = 0;
    let src = t.s.server_source();
    assert!(t.s.perform(src, "effect give @p minecraft:strength 60 2").0);
    guest_lies(&mut t);
    let _ = drain(&t);
    t.s.mobs.attack_ticker = 100;
    t.s.player_attack(id);
    assert_eq!(hearts(&t), [middle], "hearts of a blow");
    assert!(health(&t, pigs[0]) < full, "the pig beside the bed was in the sweep");
    assert_eq!(health(&t, pigs[1]), full, "the pig beside the pillow was not");

    guest_lies(&mut t);
    let _ = drain(&t);
    t.s.mobs.attack_ticker = 100;
    let fx = crate::player_spear::StabEffects { damage: 6.0, deals_damage: true, deals_knockback: false, dismounts: false };
    assert!(t.s.player_stab_other_player(id, 0, fx));
    assert_eq!(hearts(&t), [middle], "hearts of a stab");
}

/// "Guest" enters the world `p`, read from its own files.
fn guest_enters(p: &mut Probe) -> (Receiver<Vec<u8>>, Sender<Vec<u8>>) {
    if p.s.lan.is_none() {
        let req = super::Publish { open: true, port: 0, guest_commands: false, force_mode: None };
        p.s.lan_publish(&req).expect("opening");
    }
    let (out, from) = crossbeam_channel::unbounded();
    let (to, inp) = crossbeam_channel::unbounded();
    let info = rc_proto_v777::play::ClientInformation { view_distance: 2, ..Default::default() };
    let uuid = rc_client::offline_uuid("Guest");
    p.s.lan_join(super::conn::Joined { name: "Guest".into(), uuid, properties: Vec::new(), latency: 0, info, out, inp });
    (from, to)
}

/// Times "Guest" left the game, by its statistics file.
fn times_left(dir: &std::path::Path) -> Option<i64> {
    let file = format!("players/stats/{}.json", crate::nbtio::uuid_text(rc_client::offline_uuid("Guest")));
    let stats: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(file)).ok()?).ok()?;
    stats["stats"]["minecraft:custom"]["minecraft:leave_game"].as_i64()
}

/// The host closes the world on a guest asleep: unlike the host's, its file keeps the bed, still
/// occupied; the guest coming back frees it and stays where its file puts it, up. It is counted as
/// having left. Before: the file said nothing of the bed, which stayed occupied for good, and the
/// departure was not counted.
#[test]
fn a_guest_asleep_at_closing_frees_its_bed_on_return() {
    let (mut p, dir, _packets, _keep) = host_and_guest("m11-guest-asleep");
    let (foot, head) = ([2, -60, 0], [3, -60, 0]);
    assert!(host_runs(&mut p, "setblock 2 -60 0 minecraft:red_bed[facing=east,part=foot]").0);
    assert!(host_runs(&mut p, "setblock 3 -60 0 minecraft:red_bed[facing=east,part=head]").0);
    for c in &mut p.s.clocks {
        c.1 = 18000;
    }
    let pillow = p.s.as_guest(0, |sv| {
        sv.pos = [1.5, -60.0, 1.5];
        assert!(sv.use_bed(foot));
        assert_eq!(sv.life.vit.sleeping, Some(head), "setup: guest in bed");
        sv.pos
    });
    p.s.close();
    drop(p);
    assert_eq!(times_left(&dir), Some(1));

    let mut p = open_world(&dir);
    assert_eq!(p.s.prop(head, PropKey::Occupied), Some("true"), "closed with the guest in it");
    let _link = guest_enters(&mut p);
    assert_eq!((guest(&p, 0).vit.sleeping, guest(&p, 0).pos), (None, pillow));
    assert_eq!(p.s.prop(head, PropKey::Occupied), Some("false"), "bed freed");
    p.s.lan_close();
}

/// The horse a guest rides when the host closes the world leaves with it: not in the world opened
/// again, then back under its rider. Before: written both in the world and in the guest's file, a
/// second one appeared when the guest came back far from the first.
#[test]
fn a_guests_horse_leaves_with_it_at_closing() {
    let (mut p, dir, _packets, _keep) = host_and_guest("m11-guest-horse");
    assert!(host_runs(&mut p, "summon minecraft:horse 6.5 -60 0.5 {NoAI:1b,Tags:[\"mount\"]}").0);
    assert!(host_runs(&mut p, "ride Guest mount @e[tag=mount,limit=1]").0);
    p.s.close();
    drop(p);
    let horses = |p: &Probe| p.s.mobs.list.iter().filter(|m| m.kind == Kind::Horse).count();
    let mut p = open_world(&dir);
    p.tick();
    assert_eq!(horses(&p), 0, "gone with its rider");
    let _link = guest_enters(&mut p);
    assert_eq!(horses(&p), 1);
    assert!(guest(&p, 0).ride.vehicle.is_some(), "back on its horse");
    p.s.lan_close();
}

/// An eye of ender leaves from the middle of the player's box in its pose: 0.3 above the feet of a
/// swimmer. Before: 0.9, as from a standing player.
#[test]
fn an_eye_of_ender_leaves_from_the_middle_of_a_swimmer() {
    let mut t = open("m11-eye");
    t.s.slots[36] = stack("minecraft:ender_eye");
    t.s.held = 0;
    t.s.mobs.sea.player_swimming = true;
    t.s.update_player_pose();
    let _ = t.s.ender_eye_use(0);
    let eye = t.s.proj.list.iter().find(|p| p.kind == crate::projectiles::PKind::EyeOfEnder).expect("a stronghold found");
    assert_eq!(eye.pos, [t.s.pos[0], t.s.pos[1] + f64::from(0.6f32) * 0.5, t.s.pos[2]]);
}
