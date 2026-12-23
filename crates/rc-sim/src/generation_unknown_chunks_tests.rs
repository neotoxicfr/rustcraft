//! Chunks saved in a compression this program does not know, met by the generation: a server with
//! its own compression wrote sound terrain there.

use super::Out;
use super::inflight_tests::{template, worker_in};
use crate::region::{local_index, region_name};

/// Such a chunk next to the one asked for is never generated over: the chunk asked for is refused,
/// a distant one is still made, and nothing around is written. It was taken as absent: a new
/// proto-chunk was made there and written over the player's.
#[test]
fn chunks_in_an_unknown_compression_are_never_generated_over() {
    let (data, template, biomes) = template(43).expect("26.3 data missing (rc-data cache and client jar)");
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-gen-unknown-chunks-{}", std::process::id())));
    let (mut w, rx) = worker_in(&data, &template, &biomes, &dir);
    let region = crate::world::dimension_dir(&dir, "minecraft:overworld").join("region").join(region_name(1, 0));
    crate::tests_ecarts_m24::raw_region(&region, &[(local_index(1, 0), 9, b"unknown", None)]);
    w.process(&[(0, 0), (30, 0)]);
    w.flush();
    let (mut made, mut refused, mut written) = (Vec::new(), Vec::new(), Vec::new());
    for out in rx.try_iter() {
        match out {
            Out::Full(c, _) => made.push((c.x, c.z)),
            Out::Refused(p) => refused.push(p),
            Out::Proto(p, _) => written.push(p),
            _ => {}
        }
    }
    assert_eq!(refused, [(0, 0)], "the chunk whose generation reaches the unknown one is refused");
    assert_eq!(made, [(30, 0)], "only the distant chunk is made");
    assert!(!written.contains(&(1, 0)), "the unknown chunk was made again and written");
    drop(w);
    let _ = std::fs::remove_dir_all(&template);
}
