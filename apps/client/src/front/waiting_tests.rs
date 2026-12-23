//! What the out-of-world screens no longer wait for: the account services on the title screen, the
//! next menu tick after a finished background job, the panorama under a portal's opaque
//! background. Without an installed game or without a GPU, the tests that lay screens out skip
//! themselves.

use super::*;
use crate::gui::tests_opt;

fn title(front: &mut Front) -> &mut Title {
    match front.stack.first_mut() {
        Some(Screen::Title(t)) => t,
        _ => panic!("title screen"),
    }
}

/// Multiplayer and Realms buttons: active, with a tooltip.
fn online_buttons(t: &Title) -> [(bool, bool); 2] {
    [MULTIPLAYER, REALMS].map(|id| {
        let button = t.panel.get(id).expect("button");
        (button.active, !button.tooltip.is_empty())
    })
}

/// Account services that do not answer: the title screen is laid out without asking the account
/// (the question held the window until they answered or timed out); once the account is read, its
/// refusal greys the buttons out with the reason, with nothing else asking for a new layout.
#[test]
fn title_is_laid_out_before_the_account_is_read() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(tests_opt::W, tests_opt::H);
    let size = (gui.width as i32, gui.height as i32);
    let mut front = Front::new(Vec::new(), "x".into());
    front.open_title(&Options::default(), true);
    let t = title(&mut front);
    t.layout(&gui, size, false, || panic!("the account asked while it is being read"));
    assert_eq!(online_buttons(t), [(true, false), (false, false)], "offered while the account is unknown");
    t.panel.keyboard = true;
    t.layout(&gui, size, true, || Some("title.multiplayer.disabled"));
    assert_eq!(online_buttons(t), [(false, true), (false, true)], "refused once the account is read");
    assert!(t.panel.keyboard, "keyboard navigation kept");
    // Kept as it is afterwards: the account is not asked again on every frame.
    t.layout(&gui, size, true, || panic!("asked again"));
}

/// Loading through a portal: the panorama, hidden by the opaque background, is not asked for; every
/// other out-of-world screen keeps it, and so does the same loading screen once its reason changes.
#[test]
fn portal_loading_asks_for_no_panorama() {
    let mut front = Front::new(Vec::new(), "x".into());
    assert!(!front.shows_panorama(), "in game");
    for (reason, shown) in [
        (LoadReason::NetherPortal, false),
        (LoadReason::Other, true),
        (LoadReason::EndPortal, false),
        (LoadReason::for_respawn(true, "minecraft:the_nether", "minecraft:overworld"), true),
        (LoadReason::for_respawn(false, "minecraft:overworld", "minecraft:the_nether"), false),
    ] {
        front.respawn_loading(reason);
        assert!(front.is_open());
        assert_eq!(front.shows_panorama(), shown, "{reason:?}");
    }
    front.open_reconfig();
    assert!(front.shows_panorama(), "reconfiguration");
    front.open_title(&Options::default(), false);
    assert!(front.shows_panorama(), "title screen");
}

/// The portal backgrounds hide every pixel under them, whatever the image of the animation: the
/// same frame over red and over green, also with a pack whose portal has five images or a single
/// one (the images the pack lacks drew nothing and let what is under show). The ordinary loading
/// screen, translucent, tells the two apart.
#[test]
fn portal_backgrounds_hide_all_that_is_under() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.scale_option = 3;
    let mut uploader = crate::render::upload::Uploader::new(&e.device, true);
    let o = Options::default();
    let mut front = Front::new(Vec::new(), "x".into());
    let mut same_over_both = |gui: &mut Gui, reason: LoadReason, tick: u32| {
        front.respawn_loading(reason);
        let [red, green] = [0xffff_0000, 0xff00_ff00].map(|under| {
            gui.begin(tests_opt::W, tests_opt::H);
            gui.fill(0.0, 0.0, gui.width, gui.height, under);
            front.draw(gui, &e.queue, &o, None, (f64::from(tick) + 0.5) / 20.0);
            gui.overlays_here();
            gui.models_here();
            tests_opt::render(&e, gui, &mut uploader)
        });
        red == green
    };
    assert!(!same_over_both(&mut gui, LoadReason::Other, 0), "the ordinary background is translucent");
    assert!(same_over_both(&mut gui, LoadReason::EndPortal, 0), "End portal");
    for tick in [0, 7, 31] {
        assert!(same_over_both(&mut gui, LoadReason::NetherPortal, tick), "Nether portal, tick {tick}");
    }
    for images in [5, 1] {
        for name in &portal_frames()[images..] {
            tests_opt::forget_sprite(&mut gui, name);
        }
        for tick in [0, 7, 31] {
            let same = same_over_both(&mut gui, LoadReason::NetherPortal, tick);
            assert!(same, "Nether portal of {images} image(s), tick {tick}");
        }
    }
}

/// Frame outside a world: finished jobs looked for once, after the drawing, whether a tick is due
/// or not (most frames have none, and a finished job waited for the next one).
#[test]
fn every_frame_outside_a_world_looks_for_finished_jobs() {
    let frame = |due: u32, each_frame: bool| {
        let mut steps = Vec::new();
        let tick = |s: &mut Vec<&str>| s.push("tick");
        crate::flow::menu_frame_order(&mut steps, due, each_frame, tick, |s| s.push("draw"), |s| s.push("poll"));
        steps
    };
    assert_eq!(frame(0, true), ["draw", "poll"]);
    assert_eq!(frame(2, true), ["tick", "tick", "draw", "poll"]);
    assert_eq!(frame(0, false), ["draw"], "old path");
    assert_eq!(frame(2, false), ["tick", "poll", "tick", "poll", "draw"], "old path");
}

/// Opening of a world: its background step over, looking for finished jobs is enough to go on to
/// the world, without any menu tick (each step waited for the next one, up to 50 ms).
#[test]
fn opening_steps_go_on_without_a_menu_tick() {
    let Some(e) = tests_opt::env() else { return };
    let gui = tests_opt::gui(&e, tests_opt::ALL);
    let name = format!("rc-front-opening-{}", std::process::id());
    let dir = rc_testdata::scratch(std::env::temp_dir().join(name));
    std::fs::create_dir_all(&dir).expect("world folder");
    crate::world_list::write_world(&dir, rc_sim::chunk::DATA_VERSION);
    assert!(!rc_sim::storage::low_disk_space(&dir), "disk full: the game would ask before opening");
    let mut front = Front::new(Vec::new(), "x".into());
    let data = std::sync::Arc::new(rc_data::VersionData::default());
    let mut actions = front.open_solo_world(&gui, data, dir.clone());
    assert!(actions.is_empty() && matches!(front.stack.last(), Some(Screen::Solo(_))), "waiting screen first");
    while actions.is_empty() {
        std::thread::yield_now();
        actions = front.poll(&gui);
    }
    assert_eq!(actions, [Action::OpenWorld(dir, crate::world_list::Opening::Normal)]);
    assert!(front.poll(&gui).is_empty(), "handed over once");
}

/// Looking for finished jobs on every frame leaves alone what goes at the rate of the ticks: the
/// smoothed bar of the loading screen.
#[test]
fn looking_for_finished_jobs_does_not_advance_the_loading_bar() {
    let Some(e) = tests_opt::env() else { return };
    let gui = tests_opt::gui(&e, tests_opt::ALL);
    let mut front = Front::new(Vec::new(), "x".into());
    front.open_solo_loading(std::sync::Arc::default());
    let bar = |front: &mut Front, set: Option<f32>| match front.stack.last_mut() {
        Some(Screen::Loading(l)) => {
            l.smoothed = set.unwrap_or(l.smoothed);
            l.smoothed
        }
        _ => panic!("loading screen"),
    };
    bar(&mut front, Some(0.5));
    for _ in 0..100 {
        assert!(front.poll(&gui).is_empty());
    }
    assert_eq!(bar(&mut front, None), 0.5);
    front.loading_tick();
    assert_eq!(bar(&mut front, None), 0.4, "one tick: a fifth of the way to the server's 0");
}
