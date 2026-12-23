//! Component conditions of the item definitions (resource packs): judged with the server's
//! predicates (`rc_sim::component_test`), on the registries and the tags received.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rc_data::VersionData;
use rc_proto_v777::item::ItemStack;
use rc_proto_v777::play::Tags;
use rc_sim::component_test::ComponentTests;

/// What the server sent, and the tests built from it at the first definition that asks for one. A
/// clone shares its content: the interface and the world judge an item alike.
#[derive(Clone, Default)]
pub struct Received(Arc<Mutex<Inner>>);

#[derive(Default)]
struct Inner {
    data: Option<Arc<VersionData>>,
    synced: Vec<(String, Vec<String>)>,
    tags: Tags,
    tests: Option<Arc<ComponentTests>>,
    /// Number of this content, never used before in the process.
    version: u64,
}

impl Received {
    fn change(&self, change: impl FnOnce(&mut Inner)) {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut inner);
        inner.tests = None;
        inner.version = LAST.fetch_add(1, Ordering::Relaxed) + 1;
    }

    pub fn registry<T>(&self, name: &str, entries: &[(String, T)]) {
        let entries: Vec<String> = entries.iter().map(|e| e.0.clone()).collect();
        self.change(|inner| match inner.synced.iter_mut().find(|(n, _)| n == name) {
            Some(known) => known.1 = entries,
            None => inner.synced.push((name.to_owned(), entries)),
        });
    }

    /// Tags of the registries in `tags`, which end what the server sends: the tests are ready.
    pub fn tags(&self, data: &Arc<VersionData>, tags: &Tags) {
        self.change(|inner| {
            inner.data = Some(data.clone());
            for (registry, list) in tags {
                match inner.tags.iter_mut().find(|(n, _)| n == registry) {
                    Some(known) => known.1.clone_from(list),
                    None => inner.tags.push((registry.clone(), list.clone())),
                }
            }
        });
    }

    /// Answer of a test; false before the server's tags.
    pub(super) fn test(&self, test: impl FnOnce(&ComponentTests) -> bool) -> bool {
        let tests = {
            let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let Inner { data: Some(data), synced, tags, tests, .. } = &mut *inner else { return false };
            tests.get_or_insert_with(|| Arc::new(ComponentTests::new(data, synced.clone(), tags.clone()))).clone()
        };
        test(&tests)
    }

    /// Number of the components of `stack` with what was received.
    pub(super) fn key(&self, stack: &ItemStack) -> u64 {
        let version = self.0.lock().unwrap_or_else(PoisonError::into_inner).version;
        crate::cache_key::cache_key(&(version, stack.item, &stack.added, &stack.removed))
    }
}
