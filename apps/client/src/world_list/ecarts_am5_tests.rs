//! Which worlds of older versions "Upgrade and Play" opens.

use super::tests::summary;
use super::*;

/// The worlds the conversion covers can be upgraded from the list. The old code left their button
/// off: too old.
#[test]
fn worlds_the_conversion_covers_can_be_upgraded() {
    let mut world = summary(Path::new("unused"));
    for (version, name) in [
        (1519, "1.13"),
        (1631, "1.13.2"),
        (1976, "1.14.4"),
        (2230, "1.15.2"),
        (2586, "1.16.5"),
        (2730, "1.17.1"),
        (2860, "1.18"),
        (3337, "1.19.4"),
        (3465, "1.20.1"),
        (3700, "1.20.4"),
        (3839, "1.20.6"),
        (3955, "1.21.1"),
        (4082, "1.21.3"),
        (4189, "1.21.4"),
        (4325, "1.21.5"),
        (4671, "1.21.11"),
        (4786, "26.1"),
    ] {
        world.data_version = version;
        assert!(world.requires_file_fixing() && world.can_play(), "{name}");
    }
}
