//! Sentence on the shaders of a pack, over its name.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::pack_shaders::warning::Case;
use crate::pack_stack::PackStack;

struct SixWide;

impl rc_text::Metrics for SixWide {
    fn advance(&self, _font: &str, _c: char) -> (f32, f32) {
        (6.0, 1.0)
    }
}

/// Packs looked at.
static LOOKED: AtomicUsize = AtomicUsize::new(0);

fn look(path: &Path) -> Option<Case> {
    LOOKED.fetch_add(1, Ordering::SeqCst);
    (path != Path::new("plain.zip")).then_some(Case::Terrain)
}

fn entry(file: &str, source: Option<&'static str>) -> PackEntry {
    PackEntry {
        id: file.into(),
        title: Component::text(file),
        description: Component::text(""),
        compat: Compat::Compatible,
        path: file.into(),
        required: false,
        source,
        bottom: false,
    }
}

fn note(s: &mut PackScreen, id: &str, x: f32, y: f32) -> Option<String> {
    s.shader_note(&(Side::Available, id.to_owned(), x, y), &SixWide, &rc_text::Lang::default(), "en_us")
}

/// [`note`] over the name, once the other thread has answered.
fn answered(s: &mut PackScreen, id: &str) -> Option<String> {
    let first = note(s, id, 40.0, 4.0);
    let answer = s.shader_cases.get(id).expect("asked").clone();
    let case = *answer.wait();
    first.or_else(|| note(s, id, 40.0, 4.0)).inspect(|_| assert!(case.is_some()))
}

/// The files of a pack are looked at the first time the mouse is over its name, and not again until the folder is read
/// again; never those of the packs of the game, nor of data packs.
#[test]
fn the_name_of_a_pack_with_shaders_says_so() {
    let mut stack = PackStack {
        known: vec![entry("mine.zip", None), entry("plain.zip", None), entry("own", Some("pack.source.builtin"))],
        server: vec!["server.zip".into()],
        ..Default::default()
    };
    let watch = || FolderWatch::new(PathBuf::from("no-such-folder"), Instant::now());
    let mut s = PackScreen::new(&stack, watch(), "resourcePack.title", false);
    assert_eq!(note(&mut s, "mine.zip", 40.0, 4.0), None, "data packs");
    s.shader_case = Some(look);
    for (x, y) in [(10.0, 4.0), (40.0, 20.0), (40.0, -1.0)] {
        assert_eq!(note(&mut s, "mine.zip", x, y), None);
    }
    assert_eq!(note(&mut s, "own", 40.0, 4.0), None);
    assert!(s.shader_cases.is_empty(), "nothing to look at yet");

    let sentence = |pack: &str| {
        Some(format!("{pack} takes over terrain rendering: lower frame rate and more memory while it is on."))
    };
    for _ in 0..3 {
        assert_eq!(answered(&mut s, "mine.zip"), sentence("mine.zip"));
        assert_eq!(answered(&mut s, "plain.zip"), None);
    }
    assert_eq!(LOOKED.load(Ordering::SeqCst), 2);

    // The fixed pack at the head of the selected ones: the server's, or the one of the world.
    let fixed = s.selected[0].clone();
    assert_eq!(answered(&mut s, &fixed), sentence("The server's pack"));
    stack.world = true;
    s.reread(&stack);
    assert_eq!(answered(&mut s, &fixed), sentence("This world's pack"));
    assert_eq!(LOOKED.load(Ordering::SeqCst), 4, "read again");
}
