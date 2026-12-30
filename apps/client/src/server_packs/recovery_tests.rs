//! Resources that fail to load with the packs of a server: what each pack is told, and what the
//! resources are loaded with again. Replies: 0 loaded, 6 failed to load, 7 discarded.

use super::*;

const LOADED: i32 = status::LOADED;
const FAILED: i32 = status::FAILED_RELOAD;
const DISCARDED: i32 = status::DISCARDED;

/// Packs whose files are `<id>` in a folder of the test, with a readable description, downloaded and
/// accepted.
pub(super) struct Server {
    pub(super) packs: ServerPacks,
    dir: PathBuf,
}

impl Server {
    pub(super) fn new(tag: &str) -> Server {
        let name = format!("rc-pack-recovery-{tag}-{}", std::process::id());
        Server { packs: ServerPacks::default(), dir: rc_testdata::scratch(std::env::temp_dir().join(name)) }
    }

    fn push(&mut self, id: u128, meta: &str) -> &mut Pack {
        let sp = &mut self.packs;
        sp.last_key += 1;
        let path = self.dir.join(id.to_string());
        std::fs::create_dir_all(&path).expect("pack folder");
        std::fs::write(path.join("pack.mcmeta"), meta).expect("pack description");
        sp.packs.push(Pack {
            key: sp.last_key,
            id,
            url: String::new(),
            hash: None,
            path: Some(path),
            removal: None,
            download: Download::Done,
            batch: 0,
            activation: Activation::Inactive,
            accepted: true,
        });
        sp.packs.last_mut().expect("pack")
    }

    pub(super) fn good(&mut self, id: u128) {
        self.push(id, r#"{"pack":{"description":"x","min_format":104,"max_format":104}}"#);
    }

    fn plan(&mut self) -> Option<Vec<String>> {
        self.packs.plan_reload(1).map(names)
    }

    /// End of the awaited reload: `(id, reply)` in the order sent.
    pub(super) fn end(&mut self) -> Vec<(u128, i32)> {
        let mut replies: Vec<(u128, i32)> = self.packs.loaded().into_iter().map(|id| (id, LOADED)).collect();
        replies.extend(self.packs.forget_removed());
        replies
    }

    fn ids(&self) -> Vec<u128> {
        self.packs.packs.iter().map(|p| p.id).collect()
    }
}

pub(super) fn names(paths: Vec<PathBuf>) -> Vec<String> {
    paths.iter().map(|p| p.file_name().expect("name").to_string_lossy().into_owned()).collect()
}

/// A second pack fails to load over the first: it alone is told so and leaves, the first stays in
/// use and is told again that it is loaded, like the game. The old code dropped both.
#[test]
fn a_pack_that_fails_to_load_leaves_the_one_in_use() {
    let mut s = Server::new("second");
    s.good(1);
    assert_eq!(s.plan().expect("reload"), ["1"]);
    assert!(s.packs.in_use().is_empty(), "nothing to go back to yet");
    assert_eq!(s.end(), [(1, LOADED)]);
    s.good(2);
    assert_eq!(s.plan().expect("reload"), ["1", "2"]);
    assert_eq!(names(s.packs.in_use()), ["1"], "what the second attempt loads");
    // Pushed while the resources load: discarded with the failure.
    s.good(3);
    assert_eq!(s.packs.fail_loading().map(names).expect("awaited"), ["1"]);
    assert_eq!(s.packs.forget_removed(), [(2, FAILED), (3, DISCARDED)]);
    assert_eq!(s.end(), [(1, LOADED)]);
    assert_eq!(s.ids(), [1]);
    assert_eq!(s.plan(), None, "nothing left to do");
}

/// A pack the server withdraws at the moment of the failure: it leaves without a reply, it was not
/// refused.
#[test]
fn a_pack_on_its_way_out_is_not_told_of_the_failure() {
    let mut s = Server::new("withdrawn");
    s.good(1);
    s.good(2);
    assert_eq!(s.plan().expect("reload"), ["1", "2"]);
    s.end();
    s.packs.packs[0].remove(Removal::Server);
    assert_eq!(s.plan().expect("reload"), ["2"]);
    assert_eq!(s.packs.fail_loading().map(names).expect("awaited"), ["2"]);
    assert!(s.packs.forget_removed().is_empty());
    assert_eq!(s.end(), [(2, LOADED)]);
    assert_eq!(s.ids(), [2]);
}

/// A pack whose description cannot be read: same failure, without waiting for a load, and the
/// resources are loaded with the packs in use.
#[test]
fn an_unreadable_pack_leaves_the_one_in_use() {
    let mut s = Server::new("unreadable");
    s.good(1);
    s.plan().expect("reload");
    s.end();
    s.push(2, "not a description");
    assert_eq!(s.plan().expect("reload"), ["1"]);
    assert_eq!(s.packs.forget_removed(), [(2, FAILED)]);
    assert_eq!(s.end(), [(1, LOADED)]);
}

/// Resources loaded again by the player (F3+T, a pack of the list) that fail: none of the server's
/// packs is concerned.
#[test]
fn a_failure_of_the_players_packs_is_not_the_servers() {
    let mut s = Server::new("player");
    s.good(1);
    s.plan().expect("reload");
    s.end();
    assert!(s.packs.fail_loading().is_none());
    assert!(s.packs.forget_removed().is_empty());
    assert_eq!(names(s.packs.in_use()), ["1"]);
}

/// A pack sent again under the same id while the old one is unloaded: the end of the reload is
/// told to the new one, not to the old one on its way out.
#[test]
fn a_pack_replaced_under_its_id_is_told_apart() {
    let mut s = Server::new("replaced");
    s.good(1);
    s.plan().expect("reload");
    s.end();
    s.packs.packs[0].remove(Removal::Server);
    s.good(1);
    assert_eq!(s.plan().expect("reload"), ["1"]);
    assert_eq!(s.end(), [(1, LOADED)]);
    assert_eq!(s.packs.packs.len(), 1);
    assert_eq!((s.packs.packs[0].key, s.packs.packs[0].activation), (2, Activation::Active));
}
