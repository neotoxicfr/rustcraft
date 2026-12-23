//! What a world's data packs change of the game's generation data.

use std::collections::BTreeMap;
use std::sync::Arc;

use rc_data::pack_filter::Filter;

/// The chosen data packs over the game's own generation files. Empty for a world without packs,
/// whose generation data are then the game's, untouched.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackOverlay {
    /// Filters of the packs above the game's own: they hide its files.
    pub filters: Vec<Filter>,
    /// Files the packs leave on the stack, by entry (`data/<ns>/worldgen/…`, `data/<ns>/tags/…`,
    /// `data/<ns>/structure/….nbt`); the tags are already merged with those below.
    pub files: BTreeMap<String, Arc<[u8]>>,
}

impl PackOverlay {
    pub fn is_empty(&self) -> bool {
        self.filters.is_empty() && self.files.is_empty()
    }

    /// Whether entry `entry` (`data/<ns>/<folder>/…`) is one generation reads.
    pub fn concerns(entry: &str) -> bool {
        let path = entry.strip_prefix("data/").and_then(|r| r.split_once('/')).map_or("", |(_, path)| path);
        const FOLDERS: [&str; 4] = ["worldgen/", "tags/worldgen/", "tags/block/", "tags/fluid/"];
        FOLDERS.iter().any(|f| path.starts_with(f)) || is_template(path)
    }

    /// Whether a filter hides the game's own file `entry`.
    pub(crate) fn hides(&self, entry: &str) -> bool {
        self.filters.iter().any(|f| f.hides_file(entry))
    }

    /// This overlay with the structure templates and the block tags of `reread`: what `/reload`
    /// changes of a world's generation, the rest staying as read at the opening.
    pub fn reloaded_with(&self, reread: &PackOverlay) -> PackOverlay {
        let follows = |entry: &str| {
            let path = entry.strip_prefix("data/").and_then(|r| r.split_once('/')).map_or("", |(_, path)| path);
            path.starts_with("tags/block/") || is_template(path)
        };
        let kept = self.files.iter().filter(|(k, _)| !follows(k));
        let new = reread.files.iter().filter(|(k, _)| follows(k));
        PackOverlay {
            filters: self.filters.clone(),
            files: kept.chain(new).map(|(k, v)| (k.clone(), v.clone())).collect(),
        }
    }

    /// Short name of what the overlay holds, for the tables kept per set of data.
    pub(crate) fn digest(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let mut c = ring::digest::Context::new(&ring::digest::SHA256);
        c.update(format!("{:?}", self.filters).as_bytes());
        for (k, v) in &self.files {
            c.update(k.as_bytes());
            c.update(&(v.len() as u64).to_le_bytes());
            c.update(v);
        }
        c.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// `structure/<path>.nbt`, the path below a namespace.
fn is_template(path: &str) -> bool {
    path.starts_with("structure/") && path.ends_with(".nbt")
}
