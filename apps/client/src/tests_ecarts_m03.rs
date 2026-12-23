//! Right click foreseen by the client: the arm, the hand, the inventory and the stacks it uses at
//! once. What a block answers and what an item does to it are tested with the server's rules
//! (`rc_sim`, same mission).

use crate::entities::Entities;
use crate::interact::swing_ticks;

/// A swing of six ticks shows its whole course, the arm one tick at the end of it, then rests;
/// it may start again once past its first half, or before its first tick.
#[test]
fn an_arm_swings_over_its_whole_course() {
    let mut ents = Entities::default();
    ents.map.insert(1, crate::debug_render::tests::test_entity("zombie"));
    let start = |ents: &mut Entities, kind: i32| ents.map.get_mut(&1).expect("zombie").start_swing(0, kind, 6);
    let next = |ents: &mut Entities| {
        ents.tick();
        ents.map[&1].swing_anim.1
    };
    start(&mut ents, 1);
    let course: Vec<f32> = (0..9).map(|_| next(&mut ents)).collect();
    let sixth = |n: i32| n as f32 / 6.0;
    assert_eq!(course, [0.0, sixth(1), sixth(2), sixth(3), sixth(4), sixth(5), 1.0, 0.0, 0.0]);

    // Asked again each tick (held button): refused until the fourth tick is past.
    start(&mut ents, 1);
    let mut held = Vec::new();
    for _ in 0..6 {
        held.push(next(&mut ents));
        start(&mut ents, 1);
    }
    assert_eq!(held, [0.0, sixth(1), sixth(2), sixth(3), 0.0, sixth(1)]);
    // Another kind of swing starts from the arm at rest.
    for _ in 0..4 {
        next(&mut ents);
    }
    start(&mut ents, 2);
    assert_eq!(ents.map[&1].swing_anim, (0.0, 0.0));
}

/// Haste and conduit power shorten the swing by a tick per level, mining fatigue makes it two
/// ticks longer per level, unless one of the first two is there.
#[test]
fn effects_change_how_long_the_arm_swings() {
    assert_eq!(swing_ticks(6, None, None), 6);
    assert_eq!(swing_ticks(6, Some(1), None), 4);
    assert_eq!(swing_ticks(6, None, Some(2)), 12);
    assert_eq!(swing_ticks(6, Some(0), Some(3)), 5);
}
