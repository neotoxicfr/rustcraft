//! Vertices of the rain and of the snow for the shaders of packs, written by hand. The images, with those of the particles,
//! are compared with ours in `render/tests_ecarts_sh12_frame.rs`.

use glam::Vec3;

use crate::weather_render::{Frame, Inst};

#[track_caller]
fn assert_column(column: &Inst, expected: [([f32; 3], [f32; 2]); 4], opacity: u8) {
    // Tick 1000 and a half, eight tenths of the full rain, up to 10 blocks away.
    let frame = Frame { ticks: [1000, 1000 & 511, 0, 0], f: [0.5, 0.8, 100.0, 0.0] };
    let (found, found_opacity) = column.corners(&frame, Vec3::new(0.5, 70.0, 0.25));
    for ((at, uv), (expected_at, expected_uv)) in found.into_iter().zip(expected) {
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(near(&at, &expected_at) && near(&uv, &expected_uv), "{found:?}, not {expected:?}");
    }
    assert_eq!(found_opacity, opacity);
}

/// Four corners from the left of the top; the image, one block wide and four high, goes on from its top to its bottom,
/// and comes down. Five blocks from the eyes: a quarter of the way to the opacity of the farthest.
#[test]
fn the_vertices_of_the_rain_are_the_game_s() {
    let pos = [3.5, -3.75, 64.0, 72.0];
    let corners = |left: f32, top: f32| {
        [
            ([3.2, 72.0, -3.35], [left, top]),
            ([3.8, 72.0, -4.15], [left + 1.0, top]),
            ([3.8, 64.0, -4.15], [left + 1.0, top + 2.0]),
            ([3.2, 64.0, -3.35], [left, top + 2.0]),
        ]
    };
    // 1024.5 ticks at 3.2 images for 32 of them: 102.45, of which 32 images do not count.
    let rain = Inst { pos, half: [0.3, -0.4], p: [3.2, 24.0, 0.0, 0.0], light: 0, kind: 0 };
    assert_column(&rain, corners(0.0, 16.0 - 6.45), 178);
    // Aside by 1000.5 hundredths of 0.5; down by 488.5 parts of 512, and by 1000.5 thousandths of -0.2.
    let snow = Inst { p: [0.25, 0.5, 0.75, -0.2], kind: 1, ..rain };
    assert_column(&snow, corners(5.2525, 16.0 - 0.404_202), 147);
}
