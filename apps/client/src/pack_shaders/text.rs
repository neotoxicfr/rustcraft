//! Texts for the shaders of the packs: the faces of the game, glyph after glyph, with its corners in their order, its
//! depths and its pages of glyphs. They are laid out by `gui/game_text.rs`. Those of the screens go there with the shapes
//! around them; those of the world gather here over a frame, by kind and by image like in the game.

use std::hash::Hash;

use glam::{Mat4, Vec3};
use hashbrown::HashMap;

use super::draws::{Layer, Phase, Sampling, Texture, Vertices};
use super::entities::{View, far_to_near};
use super::pipelines::{Family, PackShaders};
use super::uniforms::{Block, Transforms};
use super::vertices::Vertex;

/// Image that a face reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sheet {
    /// Page of glyphs, by rank. `grey`: it only says how much each pixel is covered.
    Page { rank: u32, grey: bool },
    /// Sprite or head in a text, by rank among the images of the interface.
    Image(u32),
}

/// A glyph, a line under or through some, a background or an object, in units of the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Face {
    pub sheet: Sheet,
    pub corners: [[f32; 2]; 4],
    /// Towards the reader.
    pub depth: f32,
    pub uv: [[f32; 2]; 4],
    /// Red, green, blue, opacity.
    pub color: [u8; 4],
}

/// How a text of the world is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Normal,
    SeeThrough,
    /// A little nearer than it is: what is written on something.
    Nearer,
}

impl Mode {
    fn pipeline(self, grey: bool) -> &'static str {
        match (self, grey) {
            (Mode::Normal, false) => "text_world",
            (Mode::Normal, true) => "text_world_grayscale",
            (Mode::SeeThrough, false) => "text_world_see_through",
            (Mode::SeeThrough, true) => "text_world_grayscale_see_through",
            (Mode::Nearer, false) => "text_world_polygon_offset",
            (Mode::Nearer, true) => "text_world_grayscale_polygon_offset",
        }
    }

    /// Its faces are drawn from the farthest to the nearest.
    fn sorted(self, grey: bool) -> bool {
        self == Mode::Nearer || self == Mode::SeeThrough && grey
    }
}

/// When the frame draws a text of the world, in that order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part {
    /// All those without a background nor transparency.
    Opaque,
    Names,
    Others,
    SeeThrough,
    /// Texts of the debug displays, among their traces, then those that nothing hides.
    Traces,
    OnTop,
    /// On the map in the hand.
    Hand,
}

impl Part {
    const ALL: [Part; 7] =
        [Part::Opaque, Part::Names, Part::Others, Part::SeeThrough, Part::Traces, Part::OnTop, Part::Hand];

    /// Part of a text of `color` over `background` (opacity in the high byte), `otherwise` if one of them blends.
    pub fn of(color: u32, background: u32, otherwise: Part) -> Part {
        if color >> 24 == 255 && background >> 24 == 0 { Part::Opaque } else { otherwise }
    }

    pub fn layer(self) -> Layer {
        match self {
            Part::Opaque => Layer::Solid,
            Part::Names | Part::Others => Layer::Blended,
            Part::SeeThrough => Layer::Front,
            // None of them blends.
            Part::Traces => Layer::Last,
            Part::OnTop => Layer::OnTop,
            Part::Hand => Layer::Hand(Phase::Translucent),
        }
    }
}

/// Faces of the same part that a single draw takes; of the same text too if nothing hides them.
struct Group {
    part: Part,
    mode: Mode,
    sheet: Sheet,
    /// Origin of the first text.
    place: Vec3,
    vertices: Vec<Vertex>,
}

/// Texts of the world of a frame.
#[derive(Default)]
pub(crate) struct Texts {
    /// In the order in which they were first needed.
    groups: Vec<Group>,
}

/// Light of what shines: 15 levels of each.
pub(crate) const FULL_LIGHT: u32 = 0xf0f0;

impl Texts {
    pub fn clear(&mut self) {
        self.groups.clear();
    }

    /// Adds a text. `pose`: from its units to the world; `light`: 16 per level, of the blocks then of the sky in the
    /// next byte.
    pub fn add(&mut self, part: Part, mode: Mode, (pose, light): (&Mat4, u32), faces: &[Face]) {
        let light = [(light & 0xff) as i16, (light >> 8 & 0xff) as i16];
        let place = pose.w_axis.truncate();
        // Nothing but their order tells which of the texts seen through the walls is over the other, and what is over what
        // in each.
        let ordered = part == Part::SeeThrough;
        let mut last = usize::MAX;
        for face in faces {
            let same = |group: &Group| (group.part, group.mode, group.sheet) == (part, mode, face.sheet);
            if !self.groups.get(last).is_some_and(same) {
                let known = if ordered { None } else { self.groups.iter().position(same) };
                last = known.unwrap_or_else(|| {
                    self.groups.push(Group { part, mode, sheet: face.sheet, place, vertices: Vec::new() });
                    self.groups.len() - 1
                });
            }
            let corner = |i: usize| {
                let [x, y] = face.corners[i];
                let position = pose.transform_point3(Vec3::new(x, y, face.depth)).to_array();
                Vertex { position, color: face.color, uv: face.uv[i], light, ..Default::default() }
            };
            self.groups[last].vertices.extend((0..4).map(corner));
        }
    }

    /// Records the texts of the hand or all the others, in the batch of what they are seen with. `lightmap`: colours of
    /// the light levels; `image`: what a sheet is on the card.
    pub fn record<'a>(
        &self,
        packs: &mut PackShaders,
        hand: bool,
        (view, lightmap): (&View<'_>, &wgpu::TextureView),
        image: impl Fn(Sheet) -> Option<&'a wgpu::TextureView>,
    ) {
        if self.groups.is_empty() || packs.family(Family::WorldText).is_none() {
            return;
        }
        packs.draws.set(Block::Projection(view.projection));
        packs.draws.set(Block::Fog(view.fog));
        packs.draws.set(Block::Lights(view.lights));
        packs.draws.set(Block::Transforms(Transforms { model_view: view.rotation, ..Default::default() }));
        let smooth = Sampling { smooth_when_small: true, smooth_when_large: true, ..Default::default() };
        let repeated = Sampling { repeat: true, ..Default::default() };
        for part in Part::ALL.into_iter().filter(|part| (*part == Part::Hand) == hand) {
            let mut groups: Vec<&Group> = self.groups.iter().filter(|group| group.part == part).collect();
            if part == Part::SeeThrough {
                let far = |group: &Group| group.place.distance_squared(view.eye);
                groups.sort_by(|a, b| far(b).total_cmp(&far(a)));
            }
            for run in groups.chunk_by(|a, b| (a.mode, a.sheet) == (b.mode, b.sheet)) {
                let Group { mode, sheet, .. } = run[0];
                let grey = matches!(sheet, Sheet::Page { grey: true, .. });
                let pipelines = packs.family(Family::WorldText);
                let pipeline = pipelines.and_then(|family| family.get(mode.pipeline(grey))).cloned();
                let (Some(pipeline), Some(texels)) = (pipeline, image(*sheet)) else { continue };
                let seen = |v: &Vertex| Vertex { position: (Vec3::from(v.position) - view.eye).to_array(), ..*v };
                let vertices: Vec<Vertex> = run.iter().flat_map(|group| &group.vertices).map(seen).collect();
                let textures = [
                    Texture { name: "Sampler0", view: texels, sampling: repeated },
                    Texture { name: "Sampler2", view: lightmap, sampling: smooth },
                ];
                // Nothing hides the traces on top, not even one another: the nearest comes last.
                let sorted = mode.sorted(grey) || part == Part::OnTop;
                let order = if sorted { far_to_near(&vertices, false) } else { Vec::new() };
                let vertices = if sorted { Vertices::Sorted(&vertices, &order) } else { Vertices::World(&vertices) };
                packs.draws.push((Family::WorldText, part.layer()), &pipeline, &textures, None, vertices);
            }
        }
    }

    /// Part, mode, sheet and vertices of what the frame holds so far.
    #[cfg(test)]
    pub fn groups(&self) -> Vec<(Part, Mode, Sheet, Vec<Vertex>)> {
        self.groups.iter().map(|group| (group.part, group.mode, group.sheet, group.vertices.clone())).collect()
    }
}

/// A character that is not the same from one frame to the next, whatever the text says: drawn at random, or an object
/// whose image may be another one's as soon as nothing shows it.
pub(crate) fn is_live(chars: &[rc_text::StyledChar]) -> bool {
    chars.iter().any(|c| c.style.obfuscated || rc_text::object_font(&c.style.font).is_some())
}

/// Texts laid out, kept from one frame to the next as long as they are shown and that what they are made of (`M`) does
/// not change.
pub(crate) struct Kept<K, M, T> {
    list: HashMap<K, One<M, T>>,
    frame: u64,
    /// Of the fonts and the images that they were laid out with ([`crate::gui::Gui::sheets_stamp`]).
    stamp: u32,
}

struct One<M, T> {
    of: M,
    laid: T,
    frame: u64,
    /// Laid out again in every frame ([`is_live`]).
    live: bool,
}

impl<K, M, T> Default for Kept<K, M, T> {
    fn default() -> Self {
        Kept { list: HashMap::new(), frame: 0, stamp: 0 }
    }
}

impl<K: Eq + Hash, M, T> Kept<K, M, T> {
    /// Starts a frame: forgets what the last one did not show.
    pub fn begin(&mut self) {
        let shown = self.frame;
        self.list.retain(|_, one| one.frame == shown);
        self.frame += 1;
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// The text `key`, laid out by `make` if none is kept that is made of the same things. `make` also says whether it is
    /// to be laid out again in every frame.
    pub fn laid(&mut self, stamp: u32, key: K, same: impl Fn(&M) -> bool, make: impl FnOnce() -> (M, T, bool)) -> &T {
        if self.stamp != stamp {
            self.stamp = stamp;
            self.list.clear();
        }
        let frame = self.frame;
        let fresh = || {
            let (of, laid, live) = make();
            One { of, laid, frame, live }
        };
        let one = match self.list.entry(key) {
            hashbrown::hash_map::Entry::Occupied(entry) => {
                let one = entry.into_mut();
                if one.live || !same(&one.of) {
                    *one = fresh();
                }
                one
            }
            hashbrown::hash_map::Entry::Vacant(entry) => entry.insert(fresh()),
        };
        one.frame = frame;
        &one.laid
    }
}
