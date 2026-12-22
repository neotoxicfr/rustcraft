//! Sound of the frames that hold an item, read with their chunk, for a guest who arrives.

use rc_proto::nbt::Nbt;

use super::tests_g3f05::{G, T, guest_packets, host_ready, join, open, publish, server_tick, sound_id, sounds_in};

const Y: i32 = 200;

/// A frame of the save holding a stick, at block `p`.
fn saved_frame(p: [i32; 3]) -> Nbt {
    let stick = vec![("id".into(), Nbt::String("minecraft:stick".into())), ("count".into(), Nbt::Int(1))];
    let pos = [f64::from(p[0]) + 0.5, f64::from(p[1]) + 0.5, f64::from(p[2]) + 0.031_25];
    Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:item_frame".into())),
        ("Pos".into(), Nbt::List(pos.map(Nbt::Double).to_vec())),
        ("block_pos".into(), Nbt::IntArray(p.to_vec())),
        ("Facing".into(), Nbt::Byte(3)),
        ("Fixed".into(), Nbt::Byte(1)),
        ("Item".into(), Nbt::Compound(stick)),
    ])
}

/// Ticks until chunk `p` is read, the guest acknowledging its chunks: the frame sounds it was sent.
fn heard_until_read(t: &mut T, g: &G, p: (i32, i32)) -> usize {
    let added = sound_id(t, "minecraft:entity.item_frame.add_item");
    let mut heard = 0;
    for _ in 0..40 {
        t.s.lan.as_mut().expect("open world").guests[0].chunks.unacked = 0;
        server_tick(t);
        heard += sounds_in(t, &guest_packets(g)).into_iter().filter(|s| *s == added).count();
        if t.s.deco.adopted.contains(&p) {
            return heard;
        }
    }
    panic!("chunk {p:?} never read");
}

/// The game reads the chunks around a guest before it is in the world: it arrives eight blocks from
/// a frame without a sound. Teleported near another frame not read yet, it hears it. Fails on the
/// code before: the arrival made the sound.
#[test]
fn a_guest_arrives_without_the_sound_of_the_frames() {
    let mut t = open("m23-arrival");
    let (near_arrival, elsewhere) = ([648, Y, 640], [968, Y, 640]);
    let chunk = |p: [i32; 3]| (p[0] >> 4, p[2] >> 4);
    let saved = [near_arrival, elsewhere].map(|p| (chunk(p), vec![saved_frame(p)]));
    crate::newworld::write_entities(&t.dir, "minecraft:overworld", &saved).expect("frames saved");
    publish(&mut t, false);
    host_ready(&mut t, [0.5, f64::from(Y), 0.5]);
    t.s.level.spawn_pos = [648, Y, 648];
    let g = join(&mut t, "Guest", 2);
    assert!(!t.s.deco.adopted.contains(&chunk(near_arrival)), "read before the guest is there: nothing tested");
    let arrival = sounds_in(&t, &guest_packets(&g));
    assert_eq!((arrival, heard_until_read(&mut t, &g, chunk(near_arrival))), (vec![], 0), "arrival");
    assert!(t.s.entities[&chunk(near_arrival)].len() == 1, "frame read");
    t.s.as_guest(0, |sv| sv.teleport_to([968.5, f64::from(Y), 648.5]));
    assert_eq!(heard_until_read(&mut t, &g, chunk(elsewhere)), 1, "teleported near another frame");
}
