//! Optimisation screen: the world's `level.dat` is brought up to date before any chunk is worked
//! on, or nothing is done at all.

use super::*;

/// A damaged `level.dat` is refused (the caller goes back to the title screen) and left as it is;
/// the screen used to open and to rewrite the chunks all the same.
#[test]
fn a_world_with_a_damaged_level_is_not_optimised() {
    let dir = std::env::temp_dir().join(format!("rc-m24-optimize-{}", std::process::id()));
    let dir = rc_testdata::scratch(dir);
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(dir.join("level.dat"), b"damaged").expect("level.dat");
    assert!(Optimizing::new(&dir, true).is_err());
    assert_eq!(std::fs::read(dir.join("level.dat")).expect("level.dat"), b"damaged");
}

/// Each dimension has its colour in the bar, those of data packs a common one.
#[test]
fn every_dimension_has_a_colour() {
    let all = ["minecraft:overworld", "minecraft:the_nether", "minecraft:the_end", "t:void", "minecraft:void"];
    let want: [u32; 5] = [0xff33_6622, 0xff66_4433, 0xff77_8855, 0xffdd_dddd, 0xffdd_dddd];
    assert_eq!(all.map(dimension_color), want);
}
