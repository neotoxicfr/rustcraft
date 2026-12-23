//! Resource packs (`docs/specs/resource-packs.md`): `pack.mcmeta` meta, compatibility with
//! the version's format, discovery of the `resourcepacks` folder, files at the root of a pack.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;

pub use rc_data::pack_filter::{Filter, filter};
pub use rc_data::pack_format::{Compat, meta_json};
use rc_data::pack_format::{Format, LAST_RESOURCES, compat, pack_range};

/// Resource format of 26.3 (major, minor).
pub const RESOURCE_FORMAT: Format = (97, 1);

/// Useful content of `pack.mcmeta`.
#[derive(Debug, Clone, PartialEq)]
pub struct PackMeta {
    /// Description: JSON text (string or component).
    pub description: Value,
    pub compat: Compat,
}

/// Overlay folders of `pack.mcmeta` applicable to the version's format, decreasing
/// priority (the last of the list first). `None`: invalid section, and then the whole
/// pack meta is unreadable (pack ignored), like the game.
pub fn overlays(meta: &Value) -> Option<Vec<String>> {
    let mut out = rc_data::pack_format::overlays(meta, LAST_RESOURCES, RESOURCE_FORMAT)?;
    out.reverse();
    Some(out)
}

/// Reads `pack.mcmeta`; `None`: invalid pack (ignored). Description only: unknown compatibility.
pub fn parse_meta(bytes: &[u8]) -> Option<PackMeta> {
    let v = meta_json(bytes)?;
    overlays(&v)?;
    let pack = v.get("pack")?.as_object()?;
    let description = pack.get("description")?.clone();
    Some(PackMeta { description, compat: compat(pack_range(pack, LAST_RESOURCES), RESOURCE_FORMAT) })
}

/// File `name` at the root of a pack (folder or zip).
pub fn read_root(pack: &Path, name: &str) -> Option<Vec<u8>> {
    if pack.is_dir() {
        return std::fs::read(pack.join(name)).ok();
    }
    let file = std::fs::File::open(pack).ok()?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
    let mut e = zip.by_name(name).ok()?;
    let mut out = Vec::with_capacity(e.size().min(1 << 20) as usize);
    e.read_to_end(&mut out).ok()?;
    Some(out)
}

/// Pack found in a folder.
#[derive(Debug, Clone)]
pub struct FoundPack {
    /// `file/<name>`.
    pub id: String,
    /// Name of the file or folder.
    pub name: String,
    pub path: PathBuf,
    pub meta: PackMeta,
}

/// Packs of the `resourcepacks` folder (§ 2): folders with `pack.mcmeta` and `.zip` files, sorted
/// by identifier; unreadable meta → pack ignored. Symbolic links checked against `allow`
/// (linked entry, or link inside a pack folder, refused → pack ignored); an allowed link is
/// followed (identifier and name: those of the link).
pub fn discover(dir: &Path, allow: &rc_data::symlinks::SymlinkRules) -> Vec<FoundPack> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<FoundPack> = rd
        .flatten()
        .filter_map(|e| {
            let content = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let mut refused = Vec::new();
            let path = match allow.pack_entry(&content, &mut refused) {
                Ok(p) => p,
                Err(err) => {
                    eprintln!("resource pack ignored ({err}): {}", content.display());
                    return None;
                }
            };
            if let Some(f) = refused.first() {
                eprintln!(
                    "resource pack ignored (symbolic link refused {} -> {}): {}",
                    f.link.display(),
                    f.target.display(),
                    content.display()
                );
                return None;
            }
            let path = path?;
            let meta = read_root(&path, "pack.mcmeta").and_then(|b| parse_meta(&b));
            let Some(meta) = meta else {
                eprintln!("resource pack ignored (unreadable meta): {}", path.display());
                return None;
            };
            Some(FoundPack { id: format!("file/{name}"), name, path, meta })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(s: &str) -> Option<PackMeta> {
        parse_meta(s.as_bytes())
    }

    #[test]
    fn formats() {
        let m = |s: &str| meta(s).map(|m| m.compat);
        assert_eq!(m(r#"{"pack":{"description":"x","min_format":97,"max_format":97}}"#), Some(Compat::Compatible));
        assert_eq!(m(r#"{"pack":{"description":"x","min_format":[97,2],"max_format":99}}"#), Some(Compat::TooNew));
        assert_eq!(m(r#"{"pack":{"description":"x","min_format":90,"max_format":[97,0]}}"#), Some(Compat::TooOld));
        // Old field reaching past 64 without min/max: unreadable (rules in `rc_data::pack_format`).
        assert_eq!(m(r#"{"pack":{"description":"x","supported_formats":[90,100]}}"#), Some(Compat::Unknown));
        assert_eq!(
            m(r#"{"pack":{"description":"x","supported_formats":{"min_inclusive":98,"max_inclusive":99}}}"#),
            Some(Compat::Unknown)
        );
        assert_eq!(m(r#"{"pack":{"description":"x","pack_format":34}}"#), Some(Compat::TooOld));
        // Beyond 64 without min/max: unreadable → unknown.
        assert_eq!(m(r#"{"pack":{"description":"x","pack_format":97}}"#), Some(Compat::Unknown));
        assert_eq!(m(r#"{"pack":{"description":"x"}}"#), Some(Compat::Unknown));
        assert_eq!(m(r#"{"pack":{"min_format":97}}"#), None);
        assert_eq!(m("not json"), None);
    }

    /// Pack folder: a pack containing a forbidden symbolic link is ignored (the old code
    /// took it), the ordinary pack stays; an allowed linked zip takes the identifier of the link.
    #[test]
    fn discover_refuses_forbidden_links() {
        let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-packs-links-{}", std::process::id())));
        let packs = root.join("resourcepacks");
        let meta = br#"{"pack":{"description":"x","min_format":97,"max_format":97}}"#;
        for p in ["plain", "linked"] {
            std::fs::create_dir_all(packs.join(p)).expect("directory");
            std::fs::write(packs.join(p).join("pack.mcmeta"), meta).expect("meta");
        }
        let outside = root.join("elsewhere");
        std::fs::create_dir_all(&outside).expect("directory");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(outside.join("target.zip")).expect("zip"));
            z.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default()).expect("entry");
            std::io::Write::write_all(&mut z, meta).expect("meta");
            z.finish().expect("zip");
        }
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(&outside, packs.join("linked").join("inside")).is_ok()
            && std::os::windows::fs::symlink_file(outside.join("target.zip"), packs.join("symlink.zip")).is_ok();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, packs.join("linked").join("inside")).is_ok()
            && std::os::unix::fs::symlink(outside.join("target.zip"), packs.join("symlink.zip")).is_ok();
        if !made {
            eprintln!("symbolic links not allowed on this system: test skipped");
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let ids = |allow: &rc_data::symlinks::SymlinkRules| -> Vec<String> {
            discover(&packs, allow).into_iter().map(|p| p.id).collect()
        };
        assert_eq!(ids(&rc_data::symlinks::SymlinkRules::default()), ["file/plain"]);
        let prefix = outside.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
        let allow = rc_data::symlinks::SymlinkRules::parse(&prefix).expect("list");
        assert_eq!(ids(&allow), ["file/linked", "file/plain", "file/symlink.zip"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn overlay_sections() {
        let ov = |s: &str| overlays(&serde_json::from_str(s).expect("json"));
        assert_eq!(ov(r#"{}"#), Some(vec![]));
        // Old versions targeted: `formats` everywhere, consistent with min/max.
        assert_eq!(
            ov(r#"{"overlays":{"entries":[
                {"directory":"a","formats":[50,64],"min_format":50,"max_format":97},
                {"directory":"b","formats":[30,40]},
                {"directory":"c"}]}}"#),
            Some(vec!["a".to_owned()])
        );
        // `formats` that does not start at min_format: invalid section.
        assert_eq!(
            ov(r#"{"overlays":{"entries":[{"directory":"a","formats":[51,64],"min_format":50,"max_format":97}]}}"#),
            None
        );
        // New versions only: `formats` forbidden.
        assert_eq!(
            ov(r#"{"overlays":{"entries":[{"directory":"a","formats":[97,97],"min_format":97,"max_format":97}]}}"#),
            None
        );
        // min without max, invalid folder, absent entries.
        assert_eq!(ov(r#"{"overlays":{"entries":[{"directory":"a","min_format":97}]}}"#), None);
        assert_eq!(ov(r#"{"overlays":{"entries":[{"directory":"a/b","min_format":97,"max_format":97}]}}"#), None);
        assert_eq!(ov(r#"{"overlays":{}}"#), None);
        // Invalid section: pack unreadable, hence ignored.
        assert_eq!(meta(r#"{"pack":{"description":"x"},"overlays":{}}"#), None);
    }
}
