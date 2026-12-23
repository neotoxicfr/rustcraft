//! F3 view of the sections the occlusion walk reached, sorted in a tree of boxes cut in eight
//! (`chunk_section_octree`, `debug-f3.md` § 8): one outline per box of the tree, coloured by its
//! size, and the rank of each section in the nearest-first visit.

use super::{DebugLines, Layer, Rel, Scene, argb, section_has_blocks};
use crate::render::{FrameVisibility, OccNode};

/// Reach of the "close" test around a box, in blocks.
const CLOSE: i32 = 32;

/// Where a box stands with the view frustum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Outside,
    Partial,
    Inside,
}

/// Box to draw, in the order of the visit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct OctreeBox {
    pub min: [i32; 3],
    /// Side in blocks; 16: a section.
    pub size: i32,
    pub depth: u32,
    /// A box around it (or itself, when it is not a section) is wholly in the view.
    pub fully_visible: bool,
    pub close: bool,
    /// Rank of a section in the visit, from 1.
    pub number: Option<u32>,
}

enum Node {
    Branch(Branch),
    /// Corner of the section, in blocks.
    Section([i32; 3]),
}

struct Branch {
    min: [i32; 3],
    size: i32,
    /// Bit `i` of the index: below the middle on axis `i`.
    children: [Option<Box<Node>>; 8],
}

impl Branch {
    fn new(min: [i32; 3], size: i32) -> Branch {
        Branch { min, size, children: Default::default() }
    }

    fn middle(&self) -> [i32; 3] {
        self.min.map(|v| v + self.size / 2)
    }

    fn add(&mut self, corner: [i32; 3]) {
        let middle = self.middle();
        let half = self.size / 2;
        let below: [bool; 3] = std::array::from_fn(|i| corner[i] < middle[i]);
        let child = &mut self.children[side(below)];
        if half == 16 {
            *child = Some(Box::new(Node::Section(corner)));
            return;
        }
        let min = std::array::from_fn(|i| if below[i] { self.min[i] } else { middle[i] });
        let node = child.get_or_insert_with(|| Box::new(Node::Branch(Branch::new(min, half))));
        if let Node::Branch(branch) = &mut **node {
            branch.add(corner);
        }
    }
}

fn side(below: [bool; 3]) -> usize {
    (0..3).filter(|&i| below[i]).map(|i| 1 << i).sum()
}

/// Weight of each axis in the rank of a child, from the distances between the camera and the middle
/// of the branch: the axis with the largest one weighs the most, equal distances counting as z.
fn weights([x, y, z]: [i32; 3]) -> [usize; 3] {
    if x > y && x > z {
        if y > z { [4, 2, 1] } else { [4, 1, 2] }
    } else if y > x && y > z {
        if x > z { [2, 4, 1] } else { [1, 4, 2] }
    } else if x > y {
        [2, 1, 4]
    } else {
        [1, 2, 4]
    }
}

struct Visit<'a, F> {
    /// Middle of the camera's section.
    camera: [i32; 3],
    field: F,
    out: &'a mut Vec<OctreeBox>,
    sections: u32,
}

impl<F: Fn([i32; 3], i32) -> Field> Visit<'_, F> {
    /// The camera's section lies within reach of the box from `min` to `max`.
    fn close(&self, min: [i32; 3], max: [i32; 3]) -> bool {
        (0..3).all(|i| self.camera[i] > min[i] - CLOSE && self.camera[i] < max[i] + CLOSE)
    }

    fn branch(&mut self, b: &Branch, depth: u32, inside: bool, close: bool) {
        let field = if inside { Field::Inside } else { (self.field)(b.min, b.size) };
        if field == Field::Outside {
            return;
        }
        let inside = field == Field::Inside;
        // The far corner of a branch is its last block, that of a section its true end.
        let close = close && self.close(b.min, b.min.map(|v| v + b.size - 1));
        self.out.push(OctreeBox { min: b.min, size: b.size, depth, fully_visible: inside, close, number: None });
        let middle = b.middle();
        let away: [i32; 3] = std::array::from_fn(|i| self.camera[i] - middle[i]);
        let weights = weights(away.map(i32::abs));
        for rank in 0..8 {
            // A weight present in the rank: the side of its axis opposite the camera.
            let below = std::array::from_fn(|i| (away[i] < 0) != (rank & weights[i] != 0));
            match b.children[side(below)].as_deref() {
                Some(Node::Branch(child)) => self.branch(child, depth + 1, inside, close),
                Some(&Node::Section(min)) => self.section(min, depth + 1, inside, close),
                None => {}
            }
        }
    }

    fn section(&mut self, min: [i32; 3], depth: u32, inside: bool, close: bool) {
        if !inside && (self.field)(min, 16) == Field::Outside {
            return;
        }
        self.sections += 1;
        let close = close && self.close(min, min.map(|v| v + 16));
        let number = Some(self.sections);
        self.out.push(OctreeBox { min, size: 16, depth, fully_visible: inside, close, number });
    }
}

/// Boxes of the tree holding the sections `filled` (section coordinates), seen from the section
/// `camera` with a view of `view` chunks in a world `sections` high from `min_y`; `field` places a
/// box (corner, side) in the view.
pub(super) fn boxes(
    camera: [i32; 3],
    view: i32,
    min_y: i32,
    sections: i32,
    filled: &[[i32; 3]],
    field: impl Fn([i32; 3], i32) -> Field,
) -> Vec<OctreeBox> {
    let across = (2 * view + 1).max(2).cast_unsigned().next_power_of_two().cast_signed();
    let mut min = camera.map(|c| (c - view) * 16);
    if across >= sections {
        min[1] = min_y;
    }
    let mut root = Branch::new(min, across * 16);
    for section in filled {
        root.add(section.map(|c| c * 16));
    }
    let mut out = Vec::new();
    Visit { camera: camera.map(|c| c * 16 + 8), field, out: &mut out, sections: 0 }.branch(&root, 0, false, true);
    out
}

/// Colour of a box `sections` wide: paler when it is wholly in the view.
pub(super) fn color(sections: i32, fully_visible: bool) -> u32 {
    let rank = (sections + 5) as f32;
    let channel = |step: f32| (step * rank).fract() * 0.9 + 0.1;
    argb(if fully_visible { 0.4 } else { 1.0 }, channel(0.3), channel(0.8), channel(0.5))
}

/// Boxes and ranks of the frame, from the sections `nodes` the walk reached.
pub(super) fn draw(
    lines: &mut DebugLines,
    gui: &mut crate::gui::Gui,
    queue: &wgpu::Queue,
    s: &Scene<'_>,
    rel: &Rel,
    in_view: &FrameVisibility,
    nodes: &[OccNode],
) {
    let bottom = s.min_y >> 4;
    let reached = nodes.iter().map(|n| [n.0.0, bottom + n.0.1, n.0.2]);
    let filled: Vec<[i32; 3]> = reached.filter(|&section| section_has_blocks(s, section)).collect();
    let camera = s.eye.map(|v| (v.floor() as i32) >> 4);
    let corners = |min: [i32; 3], size: i32, inset: f64| {
        let end = min.map(|v| f64::from(v + size) - inset);
        (rel.p(min.map(|v| f64::from(v) + inset)), rel.p(end))
    };
    let field = |min: [i32; 3], size: i32| {
        let (lo, hi) = corners(min, size, 0.0);
        match (in_view.frustum_box(lo, hi), in_view.frustum_holds_box(lo, hi)) {
            (false, _) => Field::Outside,
            (true, false) => Field::Partial,
            (true, true) => Field::Inside,
        }
    };
    for b in boxes(camera, s.view_distance, s.min_y, s.height >> 4, &filled, field) {
        if let Some(number) = b.number {
            let middle = rel.p(b.min.map(|v| f64::from(v) + 8.0));
            let tint = if b.close { 0xFF00_FF00 } else { 0xFFFF_FFFF };
            lines.text(gui, queue, middle, &number.to_string(), tint, 4.8);
        }
        let (lo, hi) = corners(b.min, b.size, 0.1 * f64::from(b.depth));
        lines.cuboid(Layer::Depth, lo, hi, color(b.size / 16, b.fully_visible), 2.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILLED: [[i32; 3]; 4] = [[0, 4, 0], [1, 4, 0], [3, 4, 0], [-2, 4, 0]];

    fn seen(field: impl Fn([i32; 3], i32) -> Field) -> Vec<OctreeBox> {
        boxes([0, 4, 0], 4, -64, 24, &FILLED, field)
    }

    /// View of 4 chunks (tree 16 sections wide, less than the 24 of the world): root around the
    /// camera, one level per halving, the sections numbered from the nearest, close to the camera or
    /// not.
    #[test]
    fn octree_boxes_follow_the_camera() {
        let boxes = seen(|_, _| Field::Partial);
        let root = boxes[0];
        assert_eq!((root.min, root.size, root.depth), ([-64, 0, -64], 256, 0));
        for b in &boxes {
            assert_eq!(b.size, 256 >> b.depth, "{b:?}");
            assert_eq!(b.number.is_some(), b.size == 16, "{b:?}");
            assert!(!b.fully_visible, "{b:?}");
        }
        let sections: Vec<_> = boxes.iter().filter_map(|b| Some((b.number?, b.min.map(|v| v / 16), b.close))).collect();
        let expected = [(1, FILLED[0], true), (2, FILLED[1], true), (3, FILLED[2], false), (4, FILLED[3], true)];
        assert_eq!(sections, expected);
        // A tree as high as the world starts at its bottom.
        let tall = super::boxes([0, 4, 0], 8, -64, 24, &FILLED, |_, _| Field::Partial);
        assert_eq!((tall[0].min, tall[0].size), ([-128, -64, -128], 512));
    }

    /// A box wholly in view makes all it holds fully visible, without a test of theirs; a section
    /// alone in view is only visible; a box out of view hides all it holds.
    #[test]
    fn octree_visibility_goes_down_the_tree() {
        let sections_only = seen(|_, size| if size == 16 { Field::Inside } else { Field::Partial });
        assert!(sections_only.iter().all(|b| !b.fully_visible));
        let from_the_root = seen(|_, size| if size == 256 { Field::Inside } else { Field::Outside });
        assert_eq!(from_the_root.len(), sections_only.len());
        assert!(from_the_root.iter().all(|b| b.fully_visible));
        assert_eq!(seen(|_, size| if size == 256 { Field::Outside } else { Field::Inside }), []);
    }

    /// Colours by size: opaque, or 0.4 when fully visible.
    #[test]
    fn octree_colours() {
        assert_eq!(color(1, false), argb(1.0, 0.82, 0.82, 0.1));
        assert_eq!(color(1, true) >> 24, 102);
    }
}
