//! The player is told of the shaders of a server's pack once the server has its reply.

use super::recovery_tests::Server;
use super::{Column, PromptScreen};
use crate::pack_screen::PackScreen;
use crate::pack_shaders::tests::{GOOD_SHADER, SmallGame};
use crate::pack_stack::FolderWatch;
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
    assert!(packs.shaders_to_tell(true, false).is_none(), "before the reply");
    assert_eq!(packs.server.loaded(), [1], "the reply");
    packs.reload = Some(Reload::startup());
    assert!(packs.shaders_to_tell(true, false).is_none(), "under the loading screen");
    packs.reload = None;
    assert!(packs.shaders_to_tell(true, false).is_some());
    assert!(packs.shaders_to_tell(true, false).is_none(), "on the next frame");
    // Loaded again, then without its pack.
    packs.set_shaders(shaders);
    assert!(packs.shaders_to_tell(true, false).is_some());
    packs.set_shaders(None);
    assert!(packs.shaders_to_tell(true, false).is_none());
}

/// Said once, so never behind what is drawn over the notifications: it waits there, and comes out afterwards.
#[test]
fn the_player_is_told_when_nothing_covers_the_notification() {
    let game = SmallGame::new("sh06-covered");
    let (shaders, _) = game.load(&[game.pack("pack", GOOD_SHADER)]).expect("accepted");
    let mut packs = Packs::default();
    packs.set_shaders(shaders);
    let waits = |why: &str, packs: &mut Packs, (in_world, covered): (bool, bool)| {
        assert!(packs.shaders_to_tell(in_world, covered).is_none(), "{why}");
        assert!(packs.shaders_untold, "{why}: lost");
    };

    let watch = FolderWatch::new("no-such-folder".into(), std::time::Instant::now());
    packs.screen = Some(Box::new(PackScreen::new(&packs.stack, watch, "resourcePack.title", true)));
    waits("packs screen", &mut packs, (true, false));
    packs.screen = None;

    let column = Column::new(rc_text::Component::text(""), rc_text::Component::text(""), Vec::new(), 20, 0);
    let opened = std::time::Instant::now();
    packs.server.prompt = Some(PromptScreen { requests: Vec::new(), required: false, column, opened });
    waits("prompt of the server", &mut packs, (true, false));
    packs.server.prompt = None;

    waits("other screen", &mut packs, (true, true));
    // Loaded while connecting: the terrain screen comes next.
    packs.stack.server = vec!["server.zip".into()];
    waits("on the way into the world", &mut packs, (false, false));
    assert!(packs.shaders_to_tell(true, false).is_some());

    // The packs of the player do not wait for a world.
    packs.stack.server.clear();
    packs.shaders_untold = true;
    assert!(packs.shaders_to_tell(false, false).is_some());
}

/// The screens that lead to the terrain screen, and this one, would cut a notification short.
#[test]
fn a_connection_or_a_loading_world_covers_the_notifications() {
    let options = crate::options::Options::default();
    let mut f = crate::front::Front::new(Vec::new(), "x".into());
    f.open_title(&options, false);
    assert!(!f.covers_notifications(), "title screen");
    f.open_solo_loading(std::sync::Arc::default());
    assert!(f.covers_notifications(), "world being prepared");
    f.enter_world();
    assert!(f.covers_notifications(), "terrain");
    f.leave_loading(false);
    assert!(!f.covers_notifications(), "in the world");
}
