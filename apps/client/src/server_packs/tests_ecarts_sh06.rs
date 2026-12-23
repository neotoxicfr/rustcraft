//! The player is told of the shaders of a server's pack once the server has its reply.

use super::recovery_tests::Server;
use crate::pack_shaders::tests::{GOOD_SHADER, SmallGame};
use crate::reload::{Packs, Reload};

/// Nothing before the reply, nor under the loading screen; then once per load.
#[test]
fn the_server_has_its_reply_before_the_player_is_told() {
    let game = SmallGame::new("sh06-order");
    let (shaders, _) = game.load(&[game.pack("pack", GOOD_SHADER)]).expect("accepted");
    let mut s = Server::new("sh06-order");
    s.good(1);
    let mut packs = Packs::default();
    packs.server = s.packs;
    packs.server.plan_reload(1).expect("reload");
    packs.set_shaders(shaders.clone());
    assert!(packs.shaders_to_tell().is_none(), "before the reply");
    assert_eq!(packs.server.loaded(), [1], "the reply");
    packs.reload = Some(Reload::startup());
    assert!(packs.shaders_to_tell().is_none(), "under the loading screen");
    packs.reload = None;
    assert!(packs.shaders_to_tell().is_some());
    assert!(packs.shaders_to_tell().is_none(), "on the next frame");
    // Loaded again, then without its pack.
    packs.set_shaders(shaders);
    assert!(packs.shaders_to_tell().is_some());
    packs.set_shaders(None);
    assert!(packs.shaders_to_tell().is_none());
}
