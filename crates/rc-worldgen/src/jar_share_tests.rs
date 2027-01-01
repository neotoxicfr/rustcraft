//! Equivalence of the shared jar index (`rc_data::jar`) and of the shared generation data
//! (`WorldData::shared`) with the old read of the jar by each reader.

use std::path::PathBuf;
use std::sync::Arc;

use crate::chunkgen::WorldData;
use crate::data::DataPack;
use crate::decor_data::DecorData;

/// The client jar alone: the readers read nothing else.
fn jar() -> Option<PathBuf> {
    rc_testdata::need(rc_data::locate(rc_data::game::VERSION).ok().map(|i| i.client_jar).filter(|p| p.is_file()), "client jar")
}

/// Jar, reports folder and version data of the world data (all three needed to load it).
fn inputs() -> Option<(PathBuf, PathBuf, rc_data::VersionData)> {
    let jar = jar()?;
    let v = rc_testdata::version_data()?;
    let reports = rc_data::cache_root().join(rc_data::game::VERSION).join("generated").join("reports");
    Some((jar, reports, v))
}

#[test]
fn generation_readers_identical_to_re_read() {
    let Some(jar) = jar() else { return };
    let old = DataPack::from_jar_direct(&jar).unwrap();
    let new = DataPack::from_index(&jar).unwrap();
    assert!(old.len() > 1000, "too few generation files: {}", old.len());
    assert!(old.entries() == new.entries(), "DataPack: index differs from the jar re-read");
    let old = DecorData::from_jar_direct(&jar).unwrap();
    let new = DecorData::from_index(&jar).unwrap();
    assert!(old.entries().len() > 1000);
    assert!(old.entries().keys().any(|k| k.starts_with("template/")), "no template");
    assert!(old.entries() == new.entries(), "DecorData: index differs from the jar re-read");
    assert_eq!(old.files_of("template"), new.files_of("template"));
}

#[test]
fn shared_world_data_identical_to_loading() {
    let Some((jar, reports, v)) = inputs() else { return };
    // `add_reports` reads this sub-folder: a reports folder without it is not usable.
    let reports = reports.join("biome_parameters").is_dir().then_some(reports.as_path());
    let a = WorldData::shared(&jar, reports, &v, &Arc::default()).unwrap();
    let b = WorldData::shared(&jar, reports, &v, &Arc::default()).unwrap();
    // `RUSTCRAFT_OPT_WORLDDATA_SHARE=0`: old path, each call reloads.
    if rc_data::env_str!("RUSTCRAFT_OPT_WORLDDATA_SHARE") != Some("0") {
        assert!(Arc::ptr_eq(&a, &b), "data reloaded while a user holds it");
    } else {
        assert!(!Arc::ptr_eq(&a, &b), "data shared despite the switch being off");
        assert!(a.pack.entries() == b.pack.entries());
    }
    let fresh = WorldData::load(&jar, reports, &v).unwrap();
    assert!(a.pack.entries() == fresh.pack.entries());
    assert!(a.decor.entries() == fresh.decor.entries());
    assert_same_blocks(&a.blocks, &fresh.blocks);
    // No user left: the cache keeps nothing, the next call reloads.
    let w = Arc::downgrade(&a);
    drop((a, b));
    assert!(w.upgrade().is_none(), "data kept after the last user");
    let c = WorldData::shared(&jar, reports, &v, &Arc::default()).unwrap();
    assert!(c.pack.entries() == fresh.pack.entries());
}

/// Same states (facts), same block names and same members, in the same order, for every tag: the
/// `Debug` of the table only counts them.
fn assert_same_blocks(a: &crate::decor_blocks::Blocks, b: &crate::decor_blocks::Blocks) {
    assert_eq!((a.state_count(), a.block_count()), (b.state_count(), b.block_count()), "blocks: counts");
    for id in 0..a.block_count() as crate::decor_blocks::BlockId {
        assert_eq!(a.block_name(id), b.block_name(id), "block {id}: name");
        assert_eq!(a.default_state(id), b.default_state(id), "block {id}: default state");
    }
    for s in 0..a.state_count() as crate::decor_blocks::State {
        assert_eq!(format!("{:?}", a.facts(s)), format!("{:?}", b.facts(s)), "state {s}: facts");
    }
    let (mut names, mut other) = (a.tag_names(), b.tag_names());
    names.sort_unstable();
    other.sort_unstable();
    assert_eq!(names, other, "blocks: tag names");
    for name in names {
        assert_eq!(a.tag_list(name), b.tag_list(name), "tag {name}: members");
        assert_eq!(a.fluid_tag(name), b.fluid_tag(name), "tag {name}: fluid bits");
    }
}
