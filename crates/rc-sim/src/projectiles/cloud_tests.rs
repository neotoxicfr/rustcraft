//! Effect cloud ticks. Fresh flat world: the 26.3 data cache and the client jar are required
//! (absent: FAILURE).

use rc_proto::nbt::Nbt;

use super::Cloud;
use crate::player::Stack;
use crate::tests_g3f13::{finish, open};

/// A cloud of swiftness at `pos`, its wait over, about to apply its effects (tick 5).
fn swift_cloud(pos: [f64; 3]) -> Cloud {
    let mut potion = Stack { id: "minecraft:lingering_potion".into(), count: 1, components: None };
    let contents = Nbt::Compound(vec![("potion".into(), Nbt::String("minecraft:swiftness".into()))]);
    crate::items::set_component(&mut potion, "minecraft:potion_contents", contents);
    let mut c = Cloud::new(9_000_002, pos);
    c.potion = Some(potion);
    c.duration_scale = 0.25;
    c.wait_time = 0;
    c.age = 5;
    c
}

/// The reach test of a growing cloud uses the radius before it is bounded to 32, like the game:
/// from 31 growing by 2, a victim 32.6 blocks away (inside the box) is still reached.
#[test]
fn a_growing_cloud_reaches_past_its_bounded_radius() {
    let (mut p, dir) = open("cloud-reach");
    let at = p.s.pos;
    let mut c = swift_cloud([at[0] - 31.0, at[1], at[2] - 10.0]);
    c.radius = 31.0;
    c.radius_per_tick = 2.0;
    p.s.cloud_tick(&mut c);
    assert_eq!(c.radius, 32.0);
    assert!(p.s.life.fx.list.iter().any(|e| e.id == "minecraft:speed"), "the player is within 33 blocks");
    // One block farther on x: outside the box, whose half width is the bounded radius.
    p.s.life.fx.list.clear();
    let mut far = swift_cloud([at[0] - 32.5, at[1], at[2]]);
    far.radius = 31.0;
    far.radius_per_tick = 2.0;
    p.s.cloud_tick(&mut far);
    assert!(p.s.life.fx.list.is_empty(), "outside the box");
    finish(p, dir);
}

/// A cloud decodes its effects once: the later passes, without a victim, allocate nothing, and
/// the effects given are still those of its potion at its duration scale.
#[test]
fn a_cloud_without_victims_does_not_allocate() {
    if cfg!(feature = "memstats") {
        return; // the bench allocator replaces the per-thread counter
    }
    let (mut p, dir) = open("cloud-alloc");
    let at = p.s.pos;
    let mut c = swift_cloud([at[0] + 20.0, at[1], at[2]]);
    p.s.cloud_tick(&mut c);
    let before = crate::test_alloc::allocations();
    for t in 6..=30 {
        c.age = t;
        p.s.cloud_tick(&mut c);
    }
    assert_eq!(crate::test_alloc::allocations() - before, 0, "allocations of 25 ticks, 5 passes");
    // The player steps in: a quarter of the potion's 3 minutes.
    c.pos = at;
    c.age = 35;
    p.s.cloud_tick(&mut c);
    let speed = p.s.life.fx.list.iter().find(|e| e.id == "minecraft:speed").expect("speed");
    assert_eq!((speed.dur, speed.amp), (900, 0));
    finish(p, dir);
}
