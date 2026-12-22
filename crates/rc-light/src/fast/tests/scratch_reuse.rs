//! What a relight keeps from one call to the next instead of allocating it again: the plan of the
//! resolutions (their lists of changes included), the pool of the tasks' buffers and the sky columns of
//! a zone. The results themselves are proved equal to the old path by the other tests of this module.

use super::tests::{Rng, set, tables, world};
use super::*;

/// The shipped switches, the incremental relight included (as the proofs of `fast/tests.rs`).
fn shipped() -> Opts {
    Opts { inc: true, inc_max: inc::CHECKED_GROUP_MAX, ..Opts::from_bits(!DEFAULT_OFF & ((1 << NAMES.len()) - 1)) }
}

/// Pointers of the lists of changes the plan of this thread keeps.
fn kept_lists() -> Vec<usize> {
    let mut lists: Vec<usize> = PLAN.with(|cell| cell.borrow().spare.iter().map(|l| l.as_ptr() as usize).collect());
    lists.sort_unstable();
    lists
}

/// A relight with several groups, again and again: the lists of changes of its resolutions are the
/// same allocations each time (handed out again from the plan the thread keeps).
#[test]
fn plan_lists_are_handed_out_again() {
    let t = tables();
    let o = shipped();
    assert!(o.zone_buf, "the plan is only kept with ZONEBUF");
    let mut w = world(96, false, &mut Rng(5));
    let changes = [[8, 40, 8], [9, 41, 8], [40, 20, 30], [-8, 60, -8]];
    let mut kept = Vec::new();
    for step in 0..6 {
        for p in changes {
            set(&mut w, p, if step % 2 == 0 { 1 } else { 0 });
        }
        let mut out = [Touched::new()];
        relight_zones(&mut w, 96, &t, true, &changes, None, o, &mut out);
        kept.push(kept_lists());
    }
    assert!(kept[0].len() >= 3, "three groups, three lists kept: {:?}", kept[0]);
    for (step, lists) in kept.iter().enumerate().skip(1) {
        assert_eq!(lists, &kept[0], "step {step}: the lists were allocated again");
    }
}

/// The plan forms the same groups as [`groups`] (block, then sky ones), whether its lists are new or
/// recycled, and a plan that grew too much is not kept.
#[test]
fn plan_groups_like_groups_and_is_bounded() {
    let mut rng = Rng(11);
    let changes: Vec<[i32; 3]> =
        (0..80).map(|_| [rng.below(100) - 20, rng.below(90), rng.below(100) - 20]).collect();
    let sky: Vec<[i32; 3]> = changes.iter().copied().step_by(3).collect();
    let mut plan = Plan::default();
    for round in 0..3 {
        let Plan { units, spare, boxes, .. } = &mut plan;
        push_groups(units, spare, boxes, &changes, true, false);
        push_groups(units, spare, boxes, &sky, false, true);
        let want: Vec<Unit> = groups(&changes)
            .into_iter()
            .map(|g| (g, true, false))
            .chain(groups(&sky).into_iter().map(|g| (g, false, true)))
            .collect();
        assert_eq!(plan.units, want, "round {round}");
        plan.recycle();
        assert!(plan.units.is_empty() && !plan.spare.is_empty() && plan.spare.iter().all(Vec::is_empty));
    }
    with_plan(true, |p| p.spare.push(Vec::with_capacity(RETAIN_BYTES / size_of::<[i32; 3]>() + 1)));
    assert!(PLAN.with(|cell| cell.borrow().bytes()) <= RETAIN_BYTES, "a plan beyond the maximum was kept");
}

/// A value of a pool comes back after its lease, buffer and capacity kept.
#[test]
fn pool_gives_a_buffer_back() {
    let pool: par::Pool<Vec<u32>> = par::Pool::default();
    let first = {
        let mut lease = pool.lease();
        lease.resize(1000, 7);
        lease.as_ptr() as usize
    };
    let again = pool.lease();
    assert_eq!((again.as_ptr() as usize, again.capacity() >= 1000), (first, true));
    assert_eq!(pool.parked_bytes(|v| v.capacity()), 0, "leased value still counted as parked");
    drop(again);
    assert!(pool.parked_bytes(|v| v.capacity()) >= 1000);
}

/// The sky columns of a zone are the grid's, in the stack storage of a small zone and in the heap
/// storage of one that spans more than 4 × 4 chunk columns.
#[test]
fn sky_columns_hold_every_chunk_column() {
    let t = tables();
    let w = world(64, false, &mut Rng(3));
    let o = Opts::from_bits(!DEDUP_BIT & ((1 << NAMES.len()) - 1)).with("LIGHTSKYCOLUMNCACHE", true);
    let ctx = Ctx { height: 64, t: &t, o, count_queues: false };
    for (changes, wide) in [(vec![[8, 30, 8]], false), (vec![[-40, 30, -40], [110, 30, 110]], true)] {
        let mut work = Work::default();
        let block = block_zone(&ctx, &changes);
        let (g, _) = sky_zone(&w, &ctx, &mut work.aux, &changes, block);
        let columns = SkyColumns::new(&w, &ctx, &mut work.aux, g);
        let (cx0, cz0) = (g.lo[0] >> 4, g.lo[2] >> 4);
        let (cx1, cz1) = ((g.lo[0] + g.size[0] - 1) >> 4, (g.lo[2] + g.size[2] - 1) >> 4);
        assert_eq!((cx1 - cx0 + 1) * (cz1 - cz0 + 1) > 16, wide, "zone {:?} {:?}", g.lo, g.size);
        let mut present = 0;
        for cz in cz0..=cz1 {
            for cx in cx0..=cx1 {
                let want = w.column(cx, cz).map(|(sections, _, _)| sections.as_ptr());
                let got = columns.get(cx, cz).map(|c| c.sections.as_ptr());
                assert_eq!(got, want, "column ({cx}, {cz}) of {changes:?}");
                present += usize::from(want.is_some());
            }
        }
        assert!(present > 0);
    }
}

/// Bit of `LIGHTDEDUP` in [`Opts::from_bits`] (see `fast/tests.rs`).
const DEDUP_BIT: u32 = 512;
