//! Song notification following the sound engine and the player's settings, frame after frame.

use rc_audio::ambience::{Music, Track};

use super::MusicToast;
use super::jukebox_respawn_tests::engine;
use crate::options::{Options, Val};

/// The song started with the music at zero is not announced; it is when the volume comes back, for
/// either of the two volumes, and the setting without notification hides it.
#[test]
fn the_notification_follows_the_volumes_and_the_setting() {
    let mut engine = engine("music-follow");
    let mut music = Music::default();
    let mut options = Options::default();
    options.set("musicToast", Val::S("pause_and_toast".into()));
    options.set("soundCategory_music", Val::F(0.0));
    let mut toast = MusicToast::default();
    toast.follow(Some(&engine), &music, &options, 0.0);
    assert!(!toast.wanted, "no song");

    let track = Track { event: "minecraft:song", min_delay: 0, max_delay: 0, replace: true };
    music.tick(&mut engine, Some(&track), 1.0, false);
    assert!(music.current_handle().is_some(), "song started");
    toast.follow(Some(&engine), &music, &options, 100.0);
    assert_eq!((toast.key.as_deref(), toast.wanted), (Some("test.song"), false), "music at zero");
    options.set("soundCategory_music", Val::F(1.0));
    options.set("soundCategory_master", Val::F(0.0));
    toast.follow(Some(&engine), &music, &options, 200.0);
    assert!(!toast.wanted, "everything at zero");
    options.set("soundCategory_master", Val::F(0.5));
    toast.follow(Some(&engine), &music, &options, 300.0);
    assert!(toast.wanted, "volume back");
    options.set("musicToast", Val::S("pause".into()));
    toast.follow(Some(&engine), &music, &options, 400.0);
    assert!(!toast.wanted, "setting without notification");
    options.set("musicToast", Val::S("pause_and_toast".into()));
    toast.follow(Some(&engine), &music, &options, 500.0);
    assert!(toast.wanted, "notification chosen again");
}
