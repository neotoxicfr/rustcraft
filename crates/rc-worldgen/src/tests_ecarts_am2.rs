//! Structure templates of a data pack written by an older version.

use std::io::Write;
use std::sync::Arc;

use hashbrown::HashMap;
use rc_proto::nbt::Nbt;

use crate::template::Templates;

fn object(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn triple(v: [i32; 3]) -> Nbt {
    Nbt::List(v.map(Nbt::Int).to_vec())
}

/// A sign in a template of the data version `version`.
fn sign_template(version: i32) -> Arc<[u8]> {
    let text = |s: &str| Nbt::String(s.to_owned());
    let root = object(vec![
        ("DataVersion", Nbt::Int(version)),
        ("size", triple([1, 1, 1])),
        ("entities", Nbt::List(Vec::new())),
        ("palette", Nbt::List(vec![object(vec![("Name", text("minecraft:oak_sign")), ("id", text("minecraft:oak_sign"))])])),
        (
            "blocks",
            Nbt::List(vec![object(vec![
                ("pos", triple([0, 0, 0])),
                ("state", Nbt::Int(0)),
                ("nbt", object(vec![("id", text("minecraft:sign"))])),
            ])]),
        ),
    ]);
    let mut raw = Vec::new();
    rc_proto::nbt::write_named(&mut raw, "", &root);
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(&raw).expect("memory");
    gzip.finish().expect("memory").into()
}

/// The structures a pack generates are converted like those a player places: a sign of before 26.3
/// keeps the right to run operator commands, one of this version says itself whether it has it. The
/// old code generated the block entities as they were written.
#[test]
fn pack_templates_are_converted() {
    let Some(w) = crate::structure::tests::world_data() else { return };
    let files = [("t:old", 4950), ("t:unchanged", 4790), ("t:current", rc_datafix::CURRENT_VERSION)];
    let files: HashMap<String, Arc<[u8]>> =
        files.into_iter().map(|(id, version)| (id.to_owned(), sign_template(version))).collect();
    let templates = Templates::new(files, &w.blocks);
    let allowed = |id: &str| {
        let template = templates.get(id, &w.blocks).expect("template");
        let sign = template.palettes[0][0].nbt.as_ref().expect("block entity");
        sign.get("allow_op_features").and_then(Nbt::as_i64)
    };
    assert_eq!(["t:old", "t:unchanged", "t:current"].map(allowed), [Some(1), Some(1), None]);
}
