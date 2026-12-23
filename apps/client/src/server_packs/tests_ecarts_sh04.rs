//! What the server is told when the game refuses a shader of the packs: 0 loaded, 6 failed to load.

use super::recovery_tests::{Server, names};
use super::*;
use crate::pack_shaders::tests::{GOOD_SHADER, REFUSED_SHADER, SmallGame, write};
use crate::resources::{Dropped, recover};

/// Packs of the server `(id, files)`, with the player's own pack `player`: each pack is pushed, then loaded with the
/// others. Returns the replies in the order sent and the packs left in use.
fn play(test: &str, server: &[(u128, &[(&str, &str)])], player: &[(&str, &str)]) -> (Vec<(u128, i32)>, Vec<String>) {
    let game = SmallGame::new(test);
    let mut s = Server::new(test);
    let mut player = vec![game.pack("player", player)];
    let mut replies = Vec::new();
    for (generation, (id, files)) in (1..).zip(server) {
        s.good(*id);
        let folder = s.packs.packs.last().and_then(|p| p.path.clone()).expect("downloaded");
        write(&folder, files);
        // Top first, like the stack of the resources.
        let reversed = |mut paths: Vec<PathBuf>| {
            paths.reverse();
            paths
        };
        let load = reversed(s.packs.plan_reload(generation).expect("reload"));
        let in_use = reversed(s.packs.in_use());
        let (_, dropped) = recover(&load, &player, &in_use, |packs| game.load(packs));
        if dropped != Dropped::Nothing {
            assert_eq!(dropped, Dropped::ToInUse);
            player.clear();
            s.packs.fail_loading().expect("awaited");
        }
        replies.extend(s.packs.forget_removed());
        replies.extend(s.end());
    }
    (replies, names(s.packs.in_use()))
}

/// The server is told what the game tells it: 6 for the pack whose load a refused shader fails, be the shader its own
/// or one of the player's packs, and 0 again for the one still in use. It was always told 0.
#[test]
fn a_refused_shader_is_told_to_the_server() {
    let (loaded, failed) = (status::LOADED, status::FAILED_RELOAD);
    let kept = |ids: &[&str]| ids.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(play("sh04-good", &[(1, GOOD_SHADER)], &[]), (vec![(1, loaded)], kept(&["1"])));
    assert_eq!(play("sh04-bad", &[(1, REFUSED_SHADER)], &[]), (vec![(1, failed)], kept(&[])));
    assert_eq!(
        play("sh04-second", &[(1, GOOD_SHADER), (2, REFUSED_SHADER)], &[]),
        (vec![(1, loaded), (2, failed), (1, loaded)], kept(&["1"]))
    );
    assert_eq!(play("sh04-player", &[(1, &[])], REFUSED_SHADER), (vec![(1, failed)], kept(&[])));
}
