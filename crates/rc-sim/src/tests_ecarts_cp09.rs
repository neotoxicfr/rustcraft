//! Survival of the player against the official game (`tools/compare/scenes/survival`): the order of
//! its tick, its body on the server's side, what its death and its respawn leave.

use crate::other_dimension_send_tests::new_world;

/// The ground of a flat world.
const G: f64 = -60.0;

/// A teleport takes away the velocity the server holds for the player, but for what the client last
/// moved by on the axes it keeps.
#[test]
fn a_teleport_restarts_the_velocity() {
    let (mut p, _dir) = new_world("cp09-teleport-velocity");
    p.s.mobs.player_vel = [0.5, -1.5, 0.5];
    p.s.proj_player.known_move = [0.1, -0.2, 0.3];
    p.s.send_relative_teleport([4.5, G, 0.5], 0.0, 0.0, crate::dims::rel::DELTA);
    assert_eq!(p.s.mobs.player_vel, [0.1, -0.2, 0.3], "momentum kept: the client's");
    p.s.teleport_to([4.5, G, 0.5]);
    assert_eq!(p.s.mobs.player_vel, [0.0; 3]);
}
