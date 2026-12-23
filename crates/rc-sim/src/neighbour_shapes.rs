//! Blocks around a change, given their new shape by the client itself.
//!
//! When the game's client changes a block of its own world (placement, break, door opened…), the
//! neighbours follow at once: fences join, stairs turn their corner, the other half of a door
//! opens. The shapes are the server's own (`blocks::shape`); a neighbour that no longer holds
//! stays, only the server breaks it.

use std::cell::RefCell;

use rc_data::{PropKey, VersionData};

use crate::blocks::rules::*;
use crate::blocks::{Dir, Kind, P, above, below, rel};
use crate::placement_prediction::{ClientReader, ClientWorld, PlacementPredictor};

/// Longest chain of shapes one change starts, like the game.
const CHAIN: i32 = 512;

impl PlacementPredictor {
    /// The blocks around `at` that take another state once `old` becomes `new` there (`at` itself
    /// too if they change it back), in the order the game's client changes them.
    pub fn neighbour_shapes(
        &self,
        data: &VersionData,
        world: &(impl ClientWorld + ?Sized),
        at: [i32; 3],
        old: u32,
        new: u32,
    ) -> Vec<([i32; 3], u32)> {
        if old == new {
            return Vec::new();
        }
        let reader = ClientReader { world, table: self.table(), data, changed: RefCell::new(vec![(at, new)]) };
        reader.change_around(at, old, new, CHAIN);
        let mut changed = reader.changed.into_inner();
        changed.retain(|&cell| cell != (at, new));
        changed
    }
}

impl<W: ClientWorld + ?Sized> ClientReader<'_, W> {
    /// Shapes of what surrounds `at`, whose state went from `old` to `new`.
    fn change_around(&self, at: P, old: u32, new: u32, chain: i32) {
        if chain <= 0 {
            return;
        }
        self.wire_diagonals(at, old, chain - 1);
        for d in Dir::SHAPE_ORDER {
            self.reshape(rel(at, d), d.opposite(), at, new, chain - 1);
        }
        self.wire_diagonals(at, new, chain - 1);
    }

    /// The block at `p` hears that its neighbour `np`, towards `dir`, is now `ns`.
    fn reshape(&self, p: P, dir: Dir, np: P, ns: u32, chain: i32) {
        let old = self.get(p);
        let new = self.client_shape(old, p, dir, np, ns);
        // A block that no longer holds is the server's to break.
        if new == old || self.view().is_air(new) {
            return;
        }
        let mut changed = self.changed.borrow_mut();
        match changed.iter_mut().find(|(q, _)| *q == p) {
            Some(cell) => cell.1 = new,
            None => changed.push((p, new)),
        }
        drop(changed);
        self.change_around(p, old, new, chain);
    }

    /// Dust one step up or down behind the sides the dust `s` at `p` reaches out to.
    fn wire_diagonals(&self, p: P, s: u32, chain: i32) {
        let v = self.view();
        if v.kind(s) != Kind::Wire {
            return;
        }
        let wire = v.block(s);
        for d in Dir::HORIZONTAL {
            let beside = rel(p, d);
            if !self.wire_get(s, d).connected() || v.block(self.get(beside)) == wire {
                continue;
            }
            for q in [below(beside), above(beside)] {
                if v.block(self.get(q)) == wire {
                    let back = rel(q, d.opposite());
                    self.reshape(q, d.opposite(), back, self.get(back), chain);
                }
            }
        }
    }

    /// New state of `s` at `p` after a change of its neighbour `np` towards `dir`, now `ns`: the
    /// server's rule without what it schedules (falls, leaf decay, flows), which the client leaves
    /// alone.
    pub(crate) fn client_shape(&self, s: u32, p: P, dir: Dir, np: P, ns: u32) -> u32 {
        let v = self.view();
        if let Some(snowy) = self.snowy_shape(s, dir, ns) {
            return snowy;
        }
        match v.kind(s) {
            Kind::ConcretePowder if self.touches_liquid(p) => {
                v.default_state(self.table().pair[usize::from(v.block(s))])
            }
            Kind::GrowingHead { up } | Kind::GrowingBody { up } => self.growing_joined(s, p, dir, ns, up),
            Kind::Bamboo { sapling: true } if dir == Dir::Up && v.block(ns) == self.bamboo_id() => {
                v.default_state(self.bamboo_id())
            }
            Kind::Bamboo { sapling: false }
                if dir == Dir::Up
                    && v.block(ns) == self.bamboo_id()
                    && v.get_int(ns, PropKey::Age) > v.get_int(s, PropKey::Age) =>
            {
                v.cycle(s, PropKey::Age)
            }
            Kind::BigDripleaf if dir == Dir::Up && v.block(ns) == v.block(s) => self.dripleaf_stem_of(s),
            Kind::ChorusPlant if self.plant_rule_survives(s, p) => self.chorus_joined(s, dir, ns),
            Kind::HangingMoss => self.hanging_moss_tip(s, p),
            Kind::Speleothem { .. } if dir.axis() == 1 => self.speleothem_joined(s, p, dir),
            Kind::PotentSulfur => self.potent_sulfur_state(s, p).0,
            kind => self.still_shape(s, kind, p, dir, np, ns),
        }
    }

    /// Climbing plant whose neighbour towards `dir` changed: a tip covered by its own plant is a
    /// stem, a stem left bare a tip.
    fn growing_joined(&self, s: u32, p: P, dir: Dir, ns: u32, up: bool) -> u32 {
        let v = self.view();
        let onward = if up { Dir::Up } else { Dir::Down };
        let (tip, stem) = self.growing_parts(s);
        let own = |state: u32| v.block(state) == tip || v.block(state) == stem;
        let cave = self.name_of(s).starts_with("minecraft:cave_vines");
        if v.block(s) == stem {
            if dir != onward || own(ns) {
                return s;
            }
            // Its age is drawn by the server and does not show.
            let bare = v.default_state(tip);
            return if cave { v.set_bool(bare, PropKey::Berries, v.get_bool(s, PropKey::Berries)) } else { bare };
        }
        let covered = if dir == onward {
            own(ns)
        } else {
            dir == onward.opposite() && self.growing_survives(s, p, up) && own(self.get(rel(p, onward)))
        };
        if covered { self.growing_to_body(s, stem, cave) } else { s }
    }

    /// Dripstone whose neighbour above or below changed: its thickness follows the column.
    fn speleothem_joined(&self, s: u32, p: P, dir: Dir) -> u32 {
        let v = self.view();
        let block = v.block(s);
        let tip = v.get_dir(s, PropKey::VerticalDirection).unwrap_or(Dir::Up);
        if dir == tip.opposite() && !self.spel_valid_at(p, block, tip) {
            return s;
        }
        let merge = v.get(s, PropKey::Thickness) == Some("tip_merge");
        v.set(s, PropKey::Thickness, self.spel_thickness(p, block, tip, merge))
    }
}
