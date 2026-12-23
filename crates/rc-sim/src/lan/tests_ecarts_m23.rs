//! Sound of the frames that hold an item, read with their chunk, for a guest who arrives; what a dead
//! player still stands in the way of.

use rc_proto::nbt::Nbt;

use super::tests_g3f05::{
    FLOOR, G, T, guest_packets, guest_ready, host_ready, join, open, publish, server_tick, sound_id, sounds_in,
};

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

/// What a player standing on the floor's cell (0, 0) is in the way of, tried by a host two blocks
/// above it: brushing the floor, a boat, a block, and, for the block fires, whether a player is near.
fn in_the_way(t: &mut T) -> [bool; 4] {
    host_ready(t, [0.5, f64::from(FLOOR + 3), 0.5]);
    t.s.pitch = 90.0;
    let brush = t.s.brush_aim() != Some(([0, FLOOR, 0], 1));
    let stone = t.s.default_state("minecraft:stone");
    let block = t.s.placement_obstructed(stone, [0, FLOOR + 1, 0]);
    // The host's eyes inside the guest's box, the host itself far from the fire.
    host_ready(t, [0.5, f64::from(FLOOR + 1), 0.5]);
    let boat = t.s.eyes_inside_aimable_entity();
    host_ready(t, [400.5, f64::from(FLOOR + 3), 0.5]);
    [brush, boat, block, t.s.can_spread_fire_around([0, FLOOR + 1, 0])]
}

/// A dead guest is in the way until the game removes it from the world, 20 ticks after its death:
/// its death screen left open no longer hides a block from the brush, refuses a boat or a block, nor
/// keeps fire spreading. Fails on the code before: it counted until it respawned.
#[test]
fn a_dead_guest_is_in_the_way_until_it_is_removed() {
    let mut t = open("m23-dead-guest");
    publish(&mut t, false);
    let _g = join(&mut t, "Guest", 2);
    guest_ready(&mut t, [0.5, f64::from(FLOOR + 1), 0.5]);
    assert_eq!(in_the_way(&mut t), [true; 4], "alive");
    let died = |t: &mut T, ticks: i32| {
        let c = t.s.lan.as_mut().expect("open world").guests[0].ctx.as_mut().expect("guest");
        (c.vit.dead, c.vit.death_time) = (true, ticks);
    };
    died(&mut t, 19);
    assert_eq!(in_the_way(&mut t), [true; 4], "dead for 19 ticks");
    died(&mut t, 20);
    assert_eq!(in_the_way(&mut t), [false; 4], "removed");
}

/// The same for the host on its death screen, in the way of what a dispenser or a spawn places.
/// Fails on the code before: it counted until it respawned.
#[test]
fn a_dead_host_is_in_the_way_until_it_is_removed() {
    let mut t = open("m23-dead-host");
    host_ready(&mut t, [0.5, f64::from(FLOOR + 1), 0.5]);
    let stone = t.s.default_state("minecraft:stone");
    for (ticks, counted) in [(19, true), (20, false)] {
        (t.s.life.vit.dead, t.s.life.vit.death_time) = (true, ticks);
        let found = (t.s.placement_obstructed(stone, [0, FLOOR + 1, 0]), t.s.can_spread_fire_around([0, FLOOR + 1, 0]));
        assert_eq!(found, (counted, counted), "dead for {ticks} ticks");
    }
}

/// Bees angered by a broken hive leave alone a player the game removed from the world after its
/// death. Fails on the code before: they went for it until it respawned.
#[test]
fn bees_leave_alone_a_dead_player_once_it_is_removed() {
    let mut t = open("m23-dead-bees");
    let above = f64::from(FLOOR + 1);
    host_ready(&mut t, [0.5, above, 0.5]);
    let bee = t.s.new_mob(crate::mobs::species::Kind::Bee, [2.5, above, 0.5], 0.0);
    let id = bee.id;
    t.s.add_mob(bee);
    for (ticks, angered) in [(20, false), (19, true)] {
        (t.s.life.vit.dead, t.s.life.vit.death_time) = (true, ticks);
        crate::mobs::wild::hive::anger_nearby(&mut t.s, [2, FLOOR + 1, 2]);
        let i = t.s.mob_index(id).expect("bee");
        assert_eq!(t.s.mobs.list.get(i).expect("bee").target.is_some(), angered, "dead for {ticks} ticks");
    }
}
