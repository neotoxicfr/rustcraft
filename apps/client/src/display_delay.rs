//! Display delays of the terrain, read by the perf log (`RUSTCRAFT_PERFLOG`): how long a changed block
//! waits for the mesh that shows it ([`ChangeDelays`]), and how old the visible set of the frame is
//! ([`VisibleSetAge`]). Both leave their work at the end of the shared pool's queue, behind the terrain
//! generation: these readings tell whether that shows. While the perf log is off,
//! only the key of the last walk is kept.

use std::time::{Duration, Instant};

use hashbrown::HashMap;
use rc_mesh::wire::Sections;

use crate::perf_log;

/// Column of the world.
type Column = (i32, i32);

/// Block changes not drawn yet.
#[derive(Default)]
pub struct ChangeDelays {
    /// Frames ended so far.
    frame: u64,
    waiting: HashMap<Column, Vec<Change>>,
}

/// The oldest change of a section its next mesh has to show.
struct Change {
    section: usize,
    by_player: bool,
    at: Instant,
    frame: u64,
    /// Version of the mesh that read it, once its task is in the pool's queue, and that instant.
    queued: Option<(u64, Instant)>,
}

/// A change drawn from this frame on.
#[derive(Debug, PartialEq)]
pub struct Shown {
    pub by_player: bool,
    /// From the change to its mesh task put in the pool's queue, then to the upload of the mesh.
    pub before_queued: Duration,
    pub queued: Duration,
    /// Frames ended between the change and the frame that draws it.
    pub frames: u64,
}

impl ChangeDelays {
    /// Blocks changed in `section` of `column`, by an action of the player or by the server.
    pub fn changed(&mut self, column: Column, section: usize, by_player: bool, now: Instant) {
        let changes = self.waiting.entry(column).or_default();
        // One already waits for the same mesh: the oldest counts.
        if !changes.iter().any(|c| c.section == section && c.by_player == by_player && c.queued.is_none()) {
            changes.push(Change { section, by_player, at: now, frame: self.frame, queued: None });
        }
    }

    /// The mesh `version` of `column` is put in the pool's queue: it reads the world as it is now for
    /// `sections`.
    pub fn queued(&mut self, column: Column, sections: Sections, version: u64, now: Instant) {
        for c in self.waiting.get_mut(&column).into_iter().flatten().filter(|c| sections.contains(c.section)) {
            c.queued = Some((version, now));
        }
    }

    /// The mesh `version` of `column` is uploaded, drawn by this frame: the changes it shows.
    pub fn uploaded(&mut self, column: Column, version: u64, now: Instant) -> Vec<Shown> {
        let Some(changes) = self.waiting.get_mut(&column) else { return Vec::new() };
        let mut shown = Vec::new();
        changes.retain(|c| {
            let Some((_, queued)) = c.queued.filter(|&(v, _)| v == version) else { return true };
            shown.push(Shown {
                by_player: c.by_player,
                before_queued: queued.saturating_duration_since(c.at),
                queued: now.saturating_duration_since(queued),
                frames: self.frame - c.frame,
            });
            false
        });
        shown
    }

    /// End of the frame's uploads. A section out of view keeps its old mesh on purpose
    /// (`app_meshing::sections_to_launch`): its changes no longer count.
    pub fn end_frame(&mut self, in_view: impl Fn(Column, usize) -> bool) {
        self.frame += 1;
        self.waiting.retain(|&column, changes| {
            changes.retain(|c| in_view(column, c.section));
            !changes.is_empty()
        });
    }
}

/// Counters of the changes of one origin: how many are shown, the sums of their two waits (divide by
/// the first for the mean), and how many are shown after 0, 1, 2, 3, 4 frames or more.
struct Names {
    shown: &'static str,
    before_queued: &'static str,
    queued: &'static str,
    after_frames: [&'static str; 5],
}

const PLAYER: Names = Names {
    shown: "player_changes_shown_per_s",
    before_queued: "player_changes_us_before_queued_per_s",
    queued: "player_changes_us_queued_to_shown_per_s",
    after_frames: [
        "player_changes_shown_after_0_frames_per_s",
        "player_changes_shown_after_1_frame_per_s",
        "player_changes_shown_after_2_frames_per_s",
        "player_changes_shown_after_3_frames_per_s",
        "player_changes_shown_after_4_frames_or_more_per_s",
    ],
};

const SERVER: Names = Names {
    shown: "server_changes_shown_per_s",
    before_queued: "server_changes_us_before_queued_per_s",
    queued: "server_changes_us_queued_to_shown_per_s",
    after_frames: [
        "server_changes_shown_after_0_frames_per_s",
        "server_changes_shown_after_1_frame_per_s",
        "server_changes_shown_after_2_frames_per_s",
        "server_changes_shown_after_3_frames_per_s",
        "server_changes_shown_after_4_frames_or_more_per_s",
    ],
};

/// Adds the changes shown to the counters of the perf log.
pub fn report_shown(shown: &[Shown]) {
    for s in shown {
        let names = if s.by_player { &PLAYER } else { &SERVER };
        perf_log::counter_per_second(names.shown, 1);
        perf_log::counter_per_second(names.before_queued, s.before_queued.as_micros() as u64);
        perf_log::counter_per_second(names.queued, s.queued.as_micros() as u64);
        for (after, name) in names.after_frames.iter().enumerate() {
            perf_log::counter_per_second(
                name,
                u64::from(after == (s.frames as usize).min(names.after_frames.len() - 1)),
            );
        }
    }
}

/// Age of the visible set the terrain is drawn with: the time since the frames ask for another one,
/// `K` being what a visibility walk depends on. At most one walk runs behind the one in use.
pub struct VisibleSetAge<K> {
    frame: u64,
    in_use: Option<Walk<K>>,
    running: Option<Walk<K>>,
}

struct Walk<K> {
    key: K,
    /// First frame that asked for another key, and its instant.
    outdated: Option<(u64, Instant)>,
}

impl<K> Default for VisibleSetAge<K> {
    fn default() -> Self {
        VisibleSetAge { frame: 0, in_use: None, running: None }
    }
}

impl<K: PartialEq> VisibleSetAge<K> {
    /// A walk for `key` is launched.
    pub fn launched(&mut self, key: K) {
        self.running = Some(Walk { key, outdated: None });
    }

    /// The result of the last walk launched is taken into use.
    pub fn applied(&mut self) {
        if let Some(walk) = self.running.take() {
            self.in_use = Some(walk);
        }
    }

    /// A frame that needs the set of `key` is drawn: age of the set it uses and number of frames drawn
    /// late with it, this one included; zero when it is the right one.
    pub fn drawn(&mut self, key: &K, now: Instant) -> (Duration, u64) {
        self.frame += 1;
        for walk in [&mut self.in_use, &mut self.running].into_iter().flatten() {
            if walk.key == *key {
                walk.outdated = None;
            } else {
                walk.outdated.get_or_insert((self.frame, now));
            }
        }
        match self.in_use.as_ref().and_then(|w| w.outdated) {
            Some((frame, since)) => (now.saturating_duration_since(since), self.frame - frame + 1),
            None => (Duration::ZERO, 0),
        }
    }
}

/// Adds a frame's reading to the counters of the perf log: mean age over all the frames, and share of
/// the frames drawn with a set late by 1, 2, 3 frames or more.
pub fn report_visible_set((age, late): (Duration, u64)) {
    perf_log::stage_time("us_visible_set_age_per_frame", age);
    perf_log::counter("visible_set_late_1_frame", u64::from(late == 1));
    perf_log::counter("visible_set_late_2_frames", u64::from(late == 2));
    perf_log::counter("visible_set_late_3_frames_or_more", u64::from(late >= 3));
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: Column = (3, -2);

    fn sections(list: &[i32]) -> Sections {
        let mut s = Sections::default();
        for &i in list {
            s.insert(i);
        }
        s
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A block placed while the previous mesh of its column is still in the pool: the mesh in
    /// progress does not show it, the next one does, and its wait is split at the queue.
    #[test]
    fn a_change_is_shown_by_the_first_mesh_that_read_it() {
        let t0 = Instant::now();
        let mut d = ChangeDelays::default();
        d.changed(C, 4, true, t0);
        d.queued(C, sections(&[4]), 7, t0 + ms(1));
        d.end_frame(|_, _| true);
        // Second change of the same section, not read by mesh 7; a third joins it.
        d.changed(C, 4, true, t0 + ms(5));
        d.changed(C, 4, true, t0 + ms(6));
        let first = Shown { by_player: true, before_queued: ms(1), queued: ms(9), frames: 1 };
        assert_eq!(d.uploaded(C, 7, t0 + ms(10)), [first]);
        d.end_frame(|_, _| true);
        d.queued(C, sections(&[4]), 9, t0 + ms(12));
        d.end_frame(|_, _| true);
        d.end_frame(|_, _| true);
        // Mesh of another column, or of another version: nothing shown.
        assert_eq!(d.uploaded((0, 0), 9, t0 + ms(20)), []);
        assert_eq!(d.uploaded(C, 8, t0 + ms(20)), []);
        let second = Shown { by_player: true, before_queued: ms(7), queued: ms(8), frames: 3 };
        assert_eq!(d.uploaded(C, 9, t0 + ms(20)), [second]);
        assert_eq!(d.uploaded(C, 9, t0 + ms(21)), []);
    }

    /// A mesh limited to the sections in view leaves the others waiting, and those out of view stop
    /// counting: seen again minutes later, they would weigh more than every real delay.
    #[test]
    fn sections_out_of_view_do_not_count() {
        let t0 = Instant::now();
        let mut d = ChangeDelays::default();
        d.changed(C, 1, false, t0);
        d.changed(C, 5, false, t0);
        d.queued(C, sections(&[5]), 2, t0);
        assert_eq!(d.uploaded(C, 2, t0).len(), 1);
        d.end_frame(|column, section| column == C && section != 1);
        assert!(d.waiting.is_empty());
        d.queued(C, Sections::ALL, 3, t0 + ms(60_000));
        assert_eq!(d.uploaded(C, 3, t0 + ms(60_000)), []);
    }

    /// The set is as old as the first frame that asked for another one, even when newer walks come
    /// into use that are themselves out of date.
    #[test]
    fn the_age_of_the_visible_set_starts_when_another_is_needed() {
        let t0 = Instant::now();
        let mut age = VisibleSetAge::default();
        // The very first walk is made in place.
        age.launched(1);
        age.applied();
        assert_eq!(age.drawn(&1, t0), (ms(0), 0));
        // The camera moves: walk 2 leaves for the pool, two frames are drawn with the old set.
        age.launched(2);
        assert_eq!(age.drawn(&2, t0 + ms(10)), (ms(0), 1));
        assert_eq!(age.drawn(&2, t0 + ms(12)), (ms(2), 2));
        // The need changes again before walk 2 is back: it comes into use already late.
        assert_eq!(age.drawn(&3, t0 + ms(14)), (ms(4), 3));
        age.applied();
        age.launched(3);
        assert_eq!(age.drawn(&3, t0 + ms(17)), (ms(3), 2));
        age.applied();
        assert_eq!(age.drawn(&3, t0 + ms(18)), (ms(0), 0));
        // Back to the key of the walk in use: its set is the right one again.
        assert_eq!(age.drawn(&4, t0 + ms(19)), (ms(0), 1));
        assert_eq!(age.drawn(&3, t0 + ms(20)), (ms(0), 0));
    }
}
