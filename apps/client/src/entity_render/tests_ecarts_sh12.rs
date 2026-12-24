//! Lightning and rays of the dying dragons drawn with the shaders of a pack, those of the game, compared with ours.

use super::objects::BOLT_VERTS;
use super::tests_frame_rules::world_pass_over;
use super::tests_g2f03::{Kit, kit};
use super::*;
use crate::pack_shaders::draws::Layer;
use crate::pack_shaders::fx::View;
use crate::pack_shaders::pipelines::{Family, PackShaders};
use crate::pack_shaders::tests::{installed, witness_pack};
use crate::pack_shaders::tests_ecarts_sh09::accepted_pack;
use crate::pack_shaders::uniforms::{Block, FrameValues};

#[test]
fn the_lightning_of_a_pack_that_changes_nothing_is_ours() {
    let (Some(install), Some(mut k)) = (installed(), kit()) else { return };
    k.r.shadows = false;
    let (device, queue) = k.gpu.clone();
    let folder = witness_pack(&install, "lightning");
    let shaders = accepted_pack(&install, &folder);
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let (packs, _) = PackShaders::new(&device, &shaders, format, &[Family::Lightning]);
    let mut packs = packs.expect("lightning");

    let shown = |image: &[u8]| image.as_chunks::<4>().0.iter().filter(|p| p[..3] != [0; 3]).count();
    // What shines does not show over white.
    let night =
        |k: &mut Kit, then: &dyn Fn(&mut wgpu::RenderPass<'_>)| world_pass_over(k, &[], wgpu::Color::BLACK, then);
    let bolt = Kit::entity("lightning_bolt", 7, |_| {});
    let none = Kit::entity("marker", 8, |_| {});
    for (name, entity, tau) in [("bolt", &bolt, 0.0), ("rays", &none, 0.7), ("both", &bolt, 0.7)] {
        k.draw(entity);
        dragon::rays(Mat4::from_translation(Vec3::new(1.5, 65.5, 0.5)), tau, &mut k.r.free_verts[FREE_RAYS]);
        k.r.lightning_by_packs = false;
        let expected = night(&mut k, &|_| {});

        k.r.lightning_by_packs = true;
        assert_eq!(shown(&night(&mut k, &|_| {})), 0, "{name}: still ours");
        let bolts = if name == "rays" { 0 } else { BOLT_VERTS as usize / 6 };
        assert_eq!(k.r.bolts().count(), bolts);
        assert!(k.r.bolts().all(|(_, color)| color.to_le_bytes() == [115, 115, 128, 77]));

        let mut up = crate::render::upload::Uploader::new(&device, true);
        let fog = rc_env::Fog {
            color: [0.0; 4],
            env_start: 1e9,
            env_end: 2e9,
            render_start: 1e9,
            render_end: 2e9,
            sky_end: 1e9,
            cloud_end: 1e9,
        };
        packs.begin(&FrameValues { size: (64, 64), ..Default::default() }, None);
        // Those of `world_pass`.
        let mut projection = Mat4::IDENTITY.to_cols_array_2d();
        (projection[2], projection[3]) = ([0.0, 0.0, 0.0, -1.0], [0.0, 0.0, 0.05, 0.0]);
        packs.draws.set(Block::Projection(Mat4::from_cols_array_2d(&projection)));
        packs.record_lightning(&View { rotation: Mat4::IDENTITY, eye: Vec3::new(0.5, 65.0, 5.5), fog: &fog }, &k.r);
        packs.draws.upload(&queue, &mut up);
        up.submit(&queue, device.create_command_encoder(&Default::default()).finish());
        let found = night(&mut k, &|pass| packs.draws.replay(Family::Lightning, Layer::Blended, pass));

        let unlike = expected.iter().zip(&found).filter(|(a, b)| a.abs_diff(**b) > 1).count();
        eprintln!("{name}: {} pixels show it, {unlike} channels not alike", shown(&expected));
        assert!(shown(&expected) > 40, "{name}: nothing to see");
        assert!(unlike <= 8, "{name}: {unlike} channels unlike");
    }
}

/// The cube of a portal carried by an entity gives its corners in the order of the game, as the block does: a program can
/// count them.
#[test]
fn a_carried_portal_has_the_corners_of_the_game() {
    let Some(mut k) = kit() else { return };
    let gateway = k.r.source.blocks.iter().find(|b| b.name == "minecraft:end_gateway").expect("gateway").default_state;
    k.draw(&Kit::entity("tnt", 7, |e| {
        e.meta.insert(9, rc_proto_v777::entity::Meta::BlockState(Some(gateway as i32)));
    }));
    let corners: Vec<Vec3> = k.r.objects.portals.iter().map(|v| v.pos.into()).collect();
    assert_eq!(corners.len(), 36);
    // Down, up, north, south, west, east: x, y and z of each corner.
    let faces = [
        "001 000 100 101",
        "010 011 111 110",
        "110 100 000 010",
        "011 001 101 111",
        "010 000 001 011",
        "111 101 100 110",
    ];
    // The cube is turned: its axes, from corners of its first two faces.
    let (origin, x, y, z) = (corners[1], corners[2] - corners[1], corners[6] - corners[1], corners[0] - corners[1]);
    for (face, (expected, found)) in faces.iter().zip(corners.chunks(6)).enumerate() {
        let expected: Vec<Vec3> = expected
            .split(' ')
            .map(|corner| {
                let along = |axis: usize| f32::from(corner.as_bytes()[axis] - b'0');
                origin + x * along(0) + y * along(1) + z * along(2)
            })
            .collect();
        for (at, i) in [0, 1, 2, 0, 2, 3].into_iter().enumerate() {
            assert!(
                found[at].abs_diff_eq(expected[i], 1e-4),
                "face {face}, vertex {at}: {} {}",
                found[at],
                expected[i]
            );
        }
    }
}
