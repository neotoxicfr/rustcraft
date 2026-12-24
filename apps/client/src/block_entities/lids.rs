//! Shulker boxes that are not closed: the shape of their raised lid, which the local player and the
//! bodies simulated here collide with and which the crosshair aims at, and what an opening one
//! pushes. Closed boxes cost nothing: only those told to open are followed.

use rc_physics::Aabb;
use rc_physics::lid::{self, Lid};

use super::{BlockEntities, Kind};

#[derive(Default)]
pub(super) struct Lids {
    /// Boxes told to open and not closed again since.
    open: Vec<[i32; 3]>,
    /// Shapes of those whose lid has left its seat, as of the last step.
    raised: Vec<Lid>,
}

impl BlockEntities {
    /// The box at `pos` was told to open: followed until it is closed again or gone.
    pub(super) fn follow_lid(&mut self, pos: [i32; 3]) {
        if !self.lids.open.contains(&pos) {
            self.lids.open.push(pos);
        }
    }

    /// The shapes follow the opening of this tick; for each opening box, the zone its lid swept
    /// (without thickness for a box told to open again while open) and the movement of what is found
    /// there. Called after the local player's own
    /// movement: standing on the box, they are on the lid of the last tick, then lifted.
    pub(crate) fn tick_lids(&mut self) -> Vec<(Aabb, [f64; 3])> {
        let mut pushes = Vec::new();
        if self.lids.open.is_empty() {
            return pushes;
        }
        let mut lids = std::mem::take(&mut self.lids);
        lids.raised.clear();
        lids.open.retain(|&pos| {
            let Some(e) = self.get_mut(pos).filter(|e| e.kind == Kind::ShulkerBox) else { return false };
            let (facing, a) = (e.props.facing, &mut e.anim);
            if a.open > 0.0 {
                lids.raised.push(Lid::new(pos, e.state, facing, a.open));
            }
            if a.opening {
                pushes.push(lid::opening(pos, facing, a.open_o, a.open));
                a.opening = a.open < 1.0;
            }
            a.target || a.open > 0.0
        });
        self.lids = lids;
        pushes
    }

    /// Raised lids of the shulker boxes.
    pub(crate) fn raised_lids(&self) -> &[Lid] {
        &self.lids.raised
    }

    /// Opening of the shulker box at `pos` when it is not closed (0 before its first step).
    pub(crate) fn lid_progress(&self, pos: [i32; 3]) -> Option<f32> {
        if !self.lids.open.contains(&pos) {
            return None;
        }
        let e = self.get(pos).filter(|e| e.kind == Kind::ShulkerBox)?;
        (e.anim.target || e.anim.open > 0.0).then_some(e.anim.open)
    }

    /// The state `state` at `pos` as what may hide the view from the eyes: a shulker box that is
    /// not closed hides nothing (air).
    pub(crate) fn sight_state(&self, pos: [i32; 3], state: u32) -> u32 {
        if self.lid_progress(pos).is_some() { 0 } else { state }
    }

    /// Every entity goes: their lids too.
    pub(super) fn clear_lids(&mut self) {
        self.lids = Lids::default();
    }
}

#[cfg(test)]
mod tests {
    use super::super::TickWorld;
    use super::*;
    use rc_physics::World as _;

    /// A tick of the box alone at `BOX`, then the step of its lid.
    fn step(bes: &mut BlockEntities, state: u32) -> Vec<(Aabb, [f64; 3])> {
        let w = TickWorld {
            state: &|x, y, z| if [x, y, z] == BOX { state } else { 0 },
            surface: &|_, _| 0,
            players: &[],
            named: &[],
            living: &|_| None,
            game_time: 0,
            min_y: -64,
        };
        bes.tick(&w, &mut Vec::new());
        bes.tick_lids()
    }

    const BOX: [i32; 3] = [5, 0, 5];

    /// The closed box at `BOX`, facing up, and its state.
    fn closed_box(d: &std::sync::Arc<rc_data::VersionData>) -> (BlockEntities, u32) {
        let block = d.blocks.iter().find(|b| b.name == "minecraft:white_shulker_box").expect("shulker box");
        let up = (block.first_state..block.first_state + block.state_count)
            .find(|&s| d.state_properties(s).any(|p| p == ("facing", "up")))
            .expect("box facing up");
        let mut bes = BlockEntities::new(d.clone());
        bes.on_block_change(BOX, 0, up);
        (bes, up)
    }

    /// A second opener changes nothing: a box this client knows closed (its chunk came while it was
    /// already open) stays closed. Before: it opened and pushed the player.
    #[test]
    fn a_second_opener_does_not_open_a_box_known_closed() {
        let Some(d) = rc_testdata::version_data() else { return };
        let (mut bes, up) = closed_box(&std::sync::Arc::new(d));
        bes.on_event(BOX, 1, 2, 0);
        assert!(step(&mut bes, up).is_empty(), "nothing pushed");
        assert!(bes.lid_progress(BOX).is_none() && bes.raised_lids().is_empty(), "still closed");
        assert_eq!(bes.get(BOX).expect("box").anim.open, 0.0);
    }

    /// Two openers, one leaves: the open lid makes one more opening step, whose zone has no
    /// thickness; the player standing on it goes up by 0.01, once. Before: nothing on this side.
    #[test]
    fn an_opener_leaving_an_open_box_pushes_once_more() {
        let Some(d) = rc_testdata::version_data() else { return };
        let (mut bes, up) = closed_box(&std::sync::Arc::new(d));
        bes.on_event(BOX, 1, 1, 0);
        let pushes: usize = (0..10).map(|_| step(&mut bes, up).len()).sum();
        assert_eq!((pushes, bes.lid_progress(BOX)), (10, Some(1.0)), "one push per step");
        bes.on_event(BOX, 1, 2, 0);
        assert!(step(&mut bes, up).is_empty(), "a second opener pushes nothing");
        bes.on_event(BOX, 1, 1, 0);
        let pushes = step(&mut bes, up);
        let [(area, moved)] = pushes[..] else { panic!("one push: {pushes:?}") };
        assert_eq!((area.min[1], area.max[1]), (2.0, 2.0), "no thickness");
        assert!((moved[1] - 0.01).abs() < 1e-9, "{moved:?}");
        assert!(step(&mut bes, up).is_empty(), "only once");
        assert_eq!(bes.lid_progress(BOX), Some(1.0), "still open");
    }

    /// Told to open, a box facing up hides the view no longer and pushes a tenth of a block more
    /// each tick; half open, it is 1.25 high for the collisions as for the crosshair. Told to
    /// close, it pushes nothing, and once closed nothing is left of it. Before: its collision
    /// stayed a cube and nothing was pushed on this side.
    #[test]
    fn a_lid_follows_its_opening_and_its_closing() {
        let Some(d) = rc_testdata::version_data() else { return };
        let d = std::sync::Arc::new(d);
        let (mut bes, up) = closed_box(&d);
        assert_eq!((bes.lid_progress(BOX), bes.sight_state(BOX, up)), (None, up), "closed");
        bes.on_event(BOX, 1, 1, 0);
        assert_eq!((bes.lid_progress(BOX), bes.sight_state(BOX, up)), (Some(0.0), 0), "told to open");
        let pushes = step(&mut bes, up);
        let [(area, moved)] = pushes[..] else { panic!("one push: {pushes:?}") };
        assert!(area.min[1] == 1.0 && (area.max[1] - 1.1).abs() < 1e-6, "{area:?}");
        assert!((moved[1] - 0.11).abs() < 1e-6, "{moved:?}");
        for _ in 0..4 {
            assert_eq!(step(&mut bes, up).len(), 1);
        }
        let grid = rc_world::ChunkGrid::new(2);
        let (t, border) = (rc_physics::Tables::new(&d), rc_physics::WorldBorder::default());
        let world = crate::GridWorld {
            grid: &grid,
            min_y: -64,
            height: 384,
            t: &t,
            border: &border,
            colliders: &[],
            movers: Some(&bes),
            noclip: None,
            palette_prefilter: true,
        };
        let mut boxes = Vec::new();
        assert!(world.collision_of_state(Some(up), BOX[0], BOX[1], BOX[2], &mut boxes), "out of its cell");
        assert_eq!((boxes.len(), boxes[0].max), (1, [1.0, 1.25, 1.0]));
        assert_eq!(world.shape_reach([4, -1, 4], [6, 1, 6]).max, Aabb::EVERYWHERE.max);
        assert!(world.open_lid(BOX[0], BOX[1], BOX[2]));
        let (aimed, _) = crate::grid_world::aimed_boxes(&d, bes.raised_lids(), None, "", up, BOX);
        assert_eq!(aimed[0].max, [1.0, 1.25, 1.0], "aimed at");
        // Another block took its place: a plain shape again, before the next tick.
        let stone = d.blocks.iter().find(|b| b.name == "minecraft:stone").expect("stone").default_state;
        boxes.clear();
        assert!(!world.collision_of_state(Some(stone), BOX[0], BOX[1], BOX[2], &mut boxes));
        bes.on_event(BOX, 1, 0, 0);
        for _ in 0..6 {
            assert!(step(&mut bes, up).is_empty(), "a closing box pushes nothing");
        }
        assert!(bes.raised_lids().is_empty() && bes.lid_progress(BOX).is_none() && bes.lids.open.is_empty());
    }

    /// The first step of a lid lifts the player standing on the box
    /// by 0.11, a tenth and the margin.
    #[test]
    fn the_first_step_lifts_the_player_standing_on_the_box() {
        struct Air;
        impl rc_physics::World for Air {
            fn state(&self, _: i32, _: i32, _: i32) -> Option<u32> {
                Some(0)
            }
            fn collision(&self, _: i32, _: i32, _: i32, _: &mut Vec<Aabb>) -> bool {
                false
            }
        }
        let Some(d) = rc_testdata::version_data() else { return };
        let t = rc_physics::Tables::new(&d);
        let mut player = rc_physics::Player::new([5.5, 1.0, 5.5], 0.0, 0.0);
        let (area, by) = lid::opening(BOX, 1, 0.0, 0.1);
        let zone = crate::entity_motion::LidPush { area, by, vehicle: None };
        let mut none = crate::entities::Entities::default();
        crate::entity_motion::shulker_push(&mut none, &[zone], Some((&mut player, &Air)), &Air, &t);
        assert!((player.pos[1] - 1.11).abs() < 1e-6, "{}", player.pos[1]);
    }
}
