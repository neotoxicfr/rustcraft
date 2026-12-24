//! Ender dragon parts named by the client's packets: the crosshair aims at them and never at the
//! dragon (fails on the code before it, where the server only knew the dragon's own id). Flat
//! world of `tests_g3f13`: player standing at (0.5, -60, 0.5).

use crate::mobs::species::Kind;

/// Creative middle click on a wing: the spawn egg of the dragon, reached by the box of the part and
/// not by the dragon's.
#[test]
fn picking_a_dragon_part_gives_the_dragon_egg() {
    let (mut p, _dir) = crate::tests_g3f13::open("dragon-part-pick");
    p.s.game_mode = 1;
    let mut dragon = p.s.new_mob(Kind::EnderDragon, [0.5, -50.0, 30.5], 0.0);
    dragon.persistent = true;
    let parts = &mut dragon.end.dragon.as_mut().expect("dragon").parts;
    // The first wing within reach, the other parts far away.
    (*parts, parts[6]) = ([[0.5, -50.0, 40.5]; 8], [0.5, -60.0, 4.5]);
    let id = dragon.id;
    p.s.add_mob(dragon);
    let mut held_after_picking = |entity: i32| {
        p.s.slots[36 + p.s.held as usize] = None;
        let mut packet = Vec::new();
        rc_proto::varint::write_varint(&mut packet, entity);
        packet.push(0);
        let pick = p.s.peer.ids().pick_item_from_entity;
        assert!(p.s.solo_packet(pick, &mut rc_proto::Reader::new(&packet)));
        p.s.slots[36 + p.s.held as usize].as_ref().map(|s| s.id.clone())
    };
    assert_eq!(held_after_picking(id + 1), None, "head out of reach");
    assert_eq!(held_after_picking(id + 9), None, "not a part");
    assert_eq!(held_after_picking(id + 7).as_deref(), Some("minecraft:ender_dragon_spawn_egg"));
}
