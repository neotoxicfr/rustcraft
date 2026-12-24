//! Pipelines of the items that the table of the game does not have: two of its names each stand for several of them.

use rc_data::shader_table::{Pipeline, ShaderTable};
use rc_testdata::{VERSION, need};

use super::pipelines::{Family, complete, family};

fn table() -> Option<ShaderTable> {
    crate::pack_shaders::tests::installed()?;
    need(rc_data::shader_table(VERSION).ok(), "render pipelines of the game")
}

/// Written by hand after what an item is drawn with, by what it shines with and whether it blends: what its programs are
/// told, the bytes of a vertex, and whether they read the image of the glint.
#[test]
fn every_way_to_draw_an_item_has_its_pipeline() {
    let Some(table) = table() else { return };
    let before = table.pipelines.len();
    let table = complete(table);
    assert_eq!(table.pipelines.len(), before + 3);
    let glint: &[&str] = &["ALPHA_CUTOUT", "GLINT"];
    let special: &[&str] = &["ALPHA_CUTOUT", "GLINT", "GLINT_SPECIAL"];
    for (name, defines, stride, blends) in [
        ("item_cutout", &glint[..1], 36, false),
        ("item_cutout_glint", glint, 36, false),
        ("item_cutout_glint_special", special, 44, false),
        ("item_translucent", &glint[..1], 36, true),
        ("item_translucent_glint", glint, 36, true),
        ("item_translucent_glint_special", special, 44, true),
    ] {
        let named: Vec<&Pipeline> = table.pipelines.iter().filter(|p| p.name.ends_with(&format!("/{name}"))).collect();
        let [pipeline] = named[..] else { panic!("{} times {name}", named.len()) };
        assert_eq!(
            (pipeline.vertex.as_str(), family(pipeline)),
            ("minecraft:core/item", Some(Family::Items)),
            "{name}"
        );
        assert_eq!(pipeline.defines.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), defines, "{name}");
        assert_eq!(pipeline.vertex_buffers[0].stride, stride, "{name}");
        assert_eq!(pipeline.targets[0].expect("an image").blend.is_some(), blends, "{name}");
        let reads_the_glint = pipeline.resources.iter().any(|r| r.name == "GlintSampler");
        assert_eq!(reads_the_glint, defines.len() > 1, "{name}");
        assert!(pipeline.required && pipeline.cull, "{name}");
    }
    // Once: a table that already has them all stays as it is.
    assert_eq!(complete(table.clone()), table);
}
