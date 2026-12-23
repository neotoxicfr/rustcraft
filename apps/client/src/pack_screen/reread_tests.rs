//! Lists of the resource pack screen when the packs are read again: what a selected pack keeps, and
//! the reading that follows a drop. The clock is given to the screen, no test waits.

use super::*;
use crate::pack_stack::PackStack;

fn entry(id: &str, description: &str, compat: Compat) -> PackEntry {
    PackEntry {
        id: id.into(),
        title: Component::text(id),
        description: Component::text(description),
        compat,
        path: PathBuf::from(id),
        required: false,
        source: None,
        bottom: false,
    }
}

fn stack(description: &str, compat: Compat) -> PackStack {
    PackStack {
        known: ["file/a", "file/b"].map(|id| entry(id, description, compat)).into(),
        selected: vec!["file/a".into()],
        ..Default::default()
    }
}

fn root(name: &str) -> PathBuf {
    rc_testdata::scratch(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(name))
}

fn screen(stack: &PackStack, folder: PathBuf, now: Instant) -> PackScreen {
    PackScreen::new(stack, FolderWatch::new(folder, now), "resourcePack.title", false)
}

/// What the screen shows of `a` then `b`: gray description and whether the pack is compatible.
fn shown(s: &PackScreen) -> [(String, bool); 2] {
    let lang = rc_text::Lang::default();
    ["file/a", "file/b"].map(|id| {
        let p = s.shown(id).unwrap();
        (plain(&p.desc, &lang), p.entry.compat.ok())
    })
}

/// Two packs whose `pack.mcmeta` changes, one of them selected: only the available one takes its new
/// description and becomes incompatible under the player's eyes; the search finds the selected one by the
/// text it shows. Once removed from the selected ones, it follows at the next reading.
#[test]
fn selected_pack_stays_as_first_shown() {
    let mut s = screen(&stack("old", Compat::Compatible), PathBuf::from("no-such-folder"), Instant::now());
    let new = stack("new", Compat::TooOld);
    let (before, after) = (("old".to_owned(), true), ("new".to_owned(), false));
    s.fill(&new, s.selected.clone());
    assert_eq!(shown(&s), [before.clone(), after.clone()]);
    let lang = rc_text::Lang::default();
    s.search_text = "old".into();
    assert_eq!(s.visible(Side::Selected, &lang), ["file/a"]);
    assert!(s.visible(Side::Available, &lang).is_empty());
    s.toggle("file/a");
    assert_eq!(shown(&s), [before, after.clone()], "not before the next reading");
    s.fill(&new, s.selected.clone());
    assert_eq!(shown(&s), [after.clone(), after]);
}

/// Server pack replaced by another one at the same rank: it is not the pack shown until then.
#[test]
fn another_server_pack_is_not_taken_for_the_shown_one() {
    let mut st = stack("old", Compat::Compatible);
    st.server = vec![PathBuf::from("server-1.zip")];
    let mut s = screen(&st, PathBuf::from("no-such-folder"), Instant::now());
    st.server = vec![PathBuf::from("server-2.zip")];
    s.fill(&st, s.selected.clone());
    assert_eq!(s.selected.len(), 2);
    assert_eq!(s.shown(&s.selected[0]).unwrap().entry.path, PathBuf::from("server-2.zip"));
}

/// Packs read again: no entry is highlighted any more, the pack still there or not.
#[test]
fn reading_again_drops_the_highlight() {
    let st = stack("old", Compat::Compatible);
    let mut s = screen(&st, PathBuf::from("no-such-folder"), Instant::now());
    s.rows = [Some(Row::Pack("file/b".into())), Some(Row::Title)];
    s.fill(&st, s.selected.clone());
    assert_eq!(s.rows, [None, None]);
}

/// Pack dropped on this screen and accepted: read at the next image, not a second later. A drop that
/// holds no pack copies nothing, reads nothing and says so.
#[test]
fn accepted_drop_is_read_at_once() {
    let root = root("test-pack-screen-drop");
    let folder = root.join("resourcepacks");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(root.join("alpha")).unwrap();
    std::fs::write(root.join("alpha").join("pack.mcmeta"), b"{}").unwrap();
    std::fs::write(root.join("notes.txt"), b"not a pack").unwrap();
    let t = Instant::now();
    let mut s = screen(&stack("old", Compat::Compatible), folder.clone(), t);
    let lang = rc_text::Lang::default();
    s.accept_drop(&lang, &[root.join("notes.txt")], t);
    assert!(!s.watch.due(t), "nothing copied");
    assert!(matches!(s.confirm, Some(Confirm::Notice(_))));
    s.accept_drop(&lang, &[root.join("alpha")], t);
    assert!(folder.join("alpha").join("pack.mcmeta").is_file());
    assert!(s.confirm.is_none());
    assert!(s.watch.due(t), "waits for the watch");
}

/// The scroll bar of a long list is taken by the mouse: the list gets the focus, no pack is chosen, and
/// it scrolls until the release.
#[test]
fn scroll_bar_is_dragged() {
    let st = PackStack {
        known: (0..20).map(|i| entry(&format!("file/p{i:02}"), "", Compat::Compatible)).collect(),
        ..Default::default()
    };
    let lang = rc_text::Lang::default();
    let mut s = screen(&st, PathBuf::from("no-such-folder"), Instant::now());
    s.size = (854, 480);
    s.panel = Panel::new(components(s.size, TextField::new(Vec::new()), "", ""));
    let x = (s.list_x(Side::Available) + LIST_W - 3) as f32;
    let y = (HEADER + 20) as f32;
    assert!(!s.hold_bar((x - 10.0, y), &lang), "beside the bar");
    assert!(!s.hold_bar(((s.list_x(Side::Selected) + LIST_W - 3) as f32, y), &lang), "nothing to scroll");
    assert!(s.hit((x, y), &lang).is_none(), "no pack under the bar");
    assert!(s.hold_bar((x, y), &lang));
    assert_eq!((list_focus(&s.panel), &s.rows), (Some(Side::Available), &[None, None]));
    s.drag_bar(y + 10.0, &lang);
    assert!(s.scroll[0] > 10.0, "{}", s.scroll[0]);
    s.drag_bar(480.0, &lang);
    assert_eq!(s.scroll, [s.max_scroll(20), 0.0]);
}
