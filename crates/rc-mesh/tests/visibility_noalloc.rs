//! Allocations of a visibility walk: none once the graph's buffers have grown, camera inside the
//! world or above it (start from the whole top layer). Per-thread counter: the other tests of the
//! binary do not skew it.

// Counting allocator: delegates to the system (same precedent as `rc-physics/tests/resolve_noalloc.rs`).
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use rc_mesh::visibility::{Graph, VIS_ALL, WalkPaths};

struct Counting;

thread_local! {
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        COUNT.with(|c| c.set(c.get() + 1));
        // SAFETY: same contract as the caller's, passed on unchanged.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` comes from this allocator with the same layout.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        COUNT.with(|c| c.set(c.get() + 1));
        // SAFETY: `p` comes from this allocator with layout `l`.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

fn allocs() -> u64 {
    COUNT.with(Cell::get)
}

#[test]
fn walk_allocates_nothing_once_warm() {
    const SECTIONS: i32 = 8;
    const VIEW: i32 = 24;
    let open = [VIS_ALL; SECTIONS as usize];
    for paths in WalkPaths::every_combination() {
        let mut graph = Graph::with_paths(paths);
        // Inside the world, then above it. Columns borrowed for a new lifetime at every walk.
        let mut walk = |step: f64| {
            let inside = [8.0 + step, 60.0, 8.0];
            let above = [8.0 + step, 400.0, 8.0];
            [inside, above].map(|eye| {
                let columns = open;
                graph.run(|_, _| Some(&columns[..]), eye, 0, SECTIONS, VIEW, true).len()
            })
        };
        let warm = walk(0.0);
        assert!(warm.iter().all(|&reached| reached > 1000), "sections reached: {warm:?}");
        let before = allocs();
        for step in 1..20 {
            std::hint::black_box(walk(f64::from(step) * 0.25));
        }
        assert_eq!(allocs() - before, 0, "allocations of 38 walks once warm, {paths:?}");
    }
    // The counter sees allocations: a new graph allocates its buffers.
    let before = allocs();
    Graph::default().run(|_, _| Some(&open[..]), [8.0, 60.0, 8.0], 0, SECTIONS, VIEW, true);
    assert!(allocs() > before);
}
