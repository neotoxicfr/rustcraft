//! Rules of the name tags of mission M34: height and light at the entity's scale, entities the game
//! draws this frame only, entity followed by the camera, spectators and teams, light of the
//! entities that light themselves, marker armor stands, team of the owner of a tamed pet. Every
//! rule is asked of both paths (kept candidates, old walk).

use super::*;
use crate::entities::Entities;
use crate::render::FrameVisibility;
use rc_client::EntityEvent;
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::{AddEntity, Meta};
use rc_proto_v777::scores::{ScoreEvent, TeamParams};

const LOCAL: i32 = 9_000;
const LOCAL_UUID: u128 = 0xffff;
/// Width, height, eyes and name height of every entity of these tests.
const DIMS: [f32; 4] = [0.9, 1.4, 1.3, 1.5];

type Light = (u8, u8);
type LightAt = fn(i32, i32, i32) -> Light;

/// Tags as the renderer receives them: id, anchor, light, text.
#[derive(Default)]
struct Recorder {
    lang: rc_text::Lang,
    tags: Vec<(i32, [f32; 3], Light, String)>,
}

impl TagSink for Recorder {
    fn lang(&self) -> &rc_text::Lang {
        &self.lang
    }

    fn push(
        &mut self,
        id: i32,
        _source: NameRef<'_>,
        chars: impl FnOnce(&rc_text::Lang) -> Vec<rc_text::StyledChar>,
        anchor: glam::Vec3,
        _discrete: bool,
        light: Light,
    ) {
        let text = chars(&self.lang).iter().map(|c| c.c).collect();
        self.tags.push((id, anchor.to_array(), light, text));
    }
}

/// A local player ("Local") and the entities of a test, around the origin of the world.
struct World {
    ents: Entities,
    players: players::PlayerList,
    scores: scoreboard::Scoreboard,
    ids: stack::ComponentIds,
    light: LightAt,
}

impl World {
    fn new() -> World {
        let mut w = World {
            ents: Entities {
                local: LOCAL,
                type_names: vec!["minecraft:player".into()],
                dims: vec![DIMS],
                ..Default::default()
            },
            players: Default::default(),
            scores: Default::default(),
            ids: Default::default(),
            light: |_, _, _| (3, 9),
        };
        w.ents.spawn_me(LOCAL_UUID, 0, [0.0, 64.0, 0.0], 0.0);
        w.profile(LOCAL_UUID, "Local");
        w
    }

    fn profile(&mut self, uuid: u128, name: &str) {
        let profile = Some((name.to_owned(), Vec::new()));
        let entry = rc_proto_v777::players::InfoEntry { uuid, profile, game_mode: Some(0), ..Default::default() };
        self.players.apply(rc_proto_v777::players::InfoUpdate { actions: 0xff, entries: vec![entry] });
    }

    /// Entity `kind` with a name always visible, plus `values`; its UUID is its id.
    fn add(&mut self, id: i32, kind: &str, pos: [f64; 3], values: Vec<(u8, Meta)>) {
        self.ents.type_names.push(format!("minecraft:{kind}"));
        self.ents.dims.push(DIMS);
        let add = AddEntity {
            id,
            uuid: id as u128,
            kind: self.ents.type_names.len() as i32 - 1,
            pos,
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        };
        self.ents.apply(EntityEvent::Add(Box::new(add)));
        let named = [(2, Meta::Text(Some(Nbt::String(format!("N{id}"))))), (3, Meta::Bool(true))];
        self.ents.apply(EntityEvent::Data { id, values: named.into_iter().chain(values).collect() });
    }

    fn team(&mut self, name: &str, (nametag, options, color): (i32, u8, i32), members: &[&str]) {
        let params = TeamParams {
            display: None,
            prefix: Some(Nbt::String(format!("[{name}]"))),
            suffix: None,
            nametag,
            collision: 0,
            color: Some(color),
            options: options as _,
        };
        let members = members.iter().map(|m| (*m).to_owned()).collect();
        self.scores.apply(ScoreEvent::Team { name: name.into(), mode: 0, params: Some(params), members });
    }

    /// Tags of the frame `f`, the same through both paths.
    fn tags(&self, f: &TagFrame<'_>) -> Vec<(i32, [f32; 3], Light, String)> {
        let rules = TagRules::new(&self.ents, &self.players, &self.scores, &self.ids, "Local");
        let (mut new, mut old) = (Recorder::default(), Recorder::default());
        push_tags(&mut new, &pick_tags(&self.ents, &rules, f, true), &rules, &self.ents.dims, &self.light, f, None);
        let picked = every_entity::pick_tags(&self.ents, &self.players, (&self.scores, "Local"), &self.ids, f);
        let world = (&self.ents, &self.players);
        every_entity::push_tags(&mut old, &picked, world, &self.ents.dims, &self.light, f, &self.scores, &self.ids);
        assert_eq!(new.tags, old.tags, "both paths");
        new.tags
    }

    fn tagged(&self, f: &TagFrame<'_>) -> Vec<i32> {
        let mut ids: Vec<i32> = self.tags(f).iter().map(|t| t.0).collect();
        ids.sort_unstable();
        ids
    }
}

/// Eye at the origin of the world, everything drawn.
const FRAME: TagFrame<'static> = TagFrame {
    eye: [0.5, 64.0, 0.5],
    pt: 1.0,
    target: None,
    hud_hidden: false,
    spectator: false,
    camera: None,
    detached: false,
    drawn: &|_| true,
};

/// UUID of entity `id`, as a score holder.
fn holder(id: i32) -> String {
    UuidText::new(id as u128).as_str().to_owned()
}

/// A cow four times as big carries its name over its real head, lit at its real eyes; the half
/// block over the head is not scaled.
#[test]
fn name_tag_follows_the_scale() {
    let mut w = World::new();
    w.add(1, "cow", [4.5, 64.0, 0.5], vec![]);
    w.light = |_, y, _| ((y - 60) as u8, 0);
    for scale in [1.0, 4.0] {
        w.ents.map.get_mut(&1).expect("cow").scale = scale;
        let [(_, anchor, light, _)] = &w.tags(&FRAME)[..] else { panic!("one tag") };
        assert_eq!(anchor[1], 64.0 + scale * DIMS[3] + 0.5, "scale {scale}");
        assert_eq!(*light, ((4.0 + scale * DIMS[2]) as u8, 0), "scale {scale}");
    }
}

/// What the scale also moves: the box that pushes or stops the player, reached from further.
#[test]
fn neighbours_have_their_scaled_box() {
    let mut w = World::new();
    w.add(1, "cow", [6.0, 64.0, 0.0], vec![]);
    let near = |w: &World| {
        let mut out = Vec::new();
        let teams = (&w.scores, &w.players, "Local");
        crate::player_env::nearby(&w.ents, [0.0, 64.0, 0.0], teams, &|_| false, (&|_| None, &|_| false), &mut out);
        out
    };
    assert!(near(&w).is_empty(), "too far at its normal size");
    w.ents.map.get_mut(&1).expect("cow").scale = 4.0;
    let [cow] = &near(&w)[..] else { panic!("one neighbour") };
    assert!((cow.bb.max[1] - 64.0 - 4.0 * f64::from(DIMS[1])).abs() < 1e-5, "{:?}", cow.bb);
    assert!((cow.bb.max[0] - 6.0 - 2.0 * f64::from(DIMS[0])).abs() < 1e-5, "{:?}", cow.bb);
}

/// Tagged entities among those drawn from `eye`; `held`: leashed entities and their holder. The
/// world is made of block state 5 at y = 64, empty elsewhere.
fn shown_held(w: &World, eye: [f64; 3], view_scale: f64, in_view: &FrameVisibility, held: &[(i32, i32)]) -> Vec<i32> {
    let leashes = held.iter().copied().collect();
    let rule = DrawnRule {
        ents: &w.ents,
        leashes: &leashes,
        state: &|_, y, _| if y == 64 { 5 } else { 0 },
        eye,
        pt: 1.0,
        view_scale,
        dims: &w.ents.dims,
        painting: &|_| None,
        in_view,
        ids: &w.ids,
    };
    w.tagged(&TagFrame { eye, drawn: &|e| rule.drawn(e), ..FRAME })
}

fn shown_from(w: &World, eye: [f64; 3], view_scale: f64, in_view: &FrameVisibility) -> Vec<i32> {
    shown_held(w, eye, view_scale, in_view, &[])
}

/// A leashed entity out of the field is still drawn, with its name, while its holder or the box
/// around both shows; the section of its own block must be compiled all the same.
#[test]
fn leashed_entity_keeps_its_name_while_its_holder_shows() {
    let eye = [8.5, 64.0, 8.5];
    let (in_view, _) = FrameVisibility::scripted_for_tests(eye, &[], &[((0, 0), 8)], 8);
    let mut w = World::new();
    // Behind the camera; in front of it; behind it too; in front, in a section never compiled.
    w.add(1, "cow", [8.5, 64.0, 2.5], vec![]);
    w.add(2, "cow", [8.5, 64.0, 12.5], vec![]);
    w.add(3, "cow", [10.5, 64.0, 2.5], vec![]);
    w.add(4, "cow", [8.5, 64.0, 20.5], vec![]);
    let shown = |held: &[(i32, i32)]| shown_held(&w, eye, 1.0, &in_view, held);
    assert_eq!(shown(&[]), [2]);
    assert_eq!(shown(&[(1, 2)]), [1, 2], "the holder shows");
    assert_eq!(shown(&[(1, 3)]), [2], "neither shows");
    assert_eq!(shown(&[(1, 99)]), [2], "holder not in the world");
    assert_eq!(shown(&[(4, 2)]), [2], "section not compiled");
    // To the right and to the left of the field: only the box around both crosses it.
    w.add(5, "cow", [15.5, 64.0, 9.5], vec![]);
    w.add(6, "cow", [1.5, 64.0, 9.5], vec![]);
    assert_eq!(shown_held(&w, eye, 1.0, &in_view, &[]), [2]);
    assert_eq!(shown_held(&w, eye, 1.0, &in_view, &[(5, 6)]), [2, 5], "between them");
}

/// The models that reach out of their box are looked for in a wider one; a plain minecart is not,
/// one that shows a block is, upwards.
#[test]
fn wide_models_are_looked_for_in_a_wider_box() {
    let widened = |kind: &str, values: Vec<(u8, Meta)>| {
        let mut w = World::new();
        w.add(1, kind, [0.0; 3], values);
        let bb = rc_physics::Aabb { min: [-1.0, 0.0, -1.0], max: [1.0, 4.0, 1.0] };
        let b = entity_render::widened_cull_box(&w.ents.map[&1], bb);
        [b.min[0], b.min[1], b.min[2], b.max[0], b.max[1], b.max[2]].map(|v| (v * 1000.0).round() / 1000.0)
    };
    let plain = [-1.0, 0.0, -1.0, 1.0, 4.0, 1.0];
    assert_eq!(widened("cow", vec![]), plain);
    assert_eq!(widened("illusioner", vec![]), [-4.0, 0.0, -4.0, 4.0, 4.0, 4.0]);
    assert_eq!(widened("sniffer", vec![]), [-1.6, -0.6, -1.6, 1.6, 4.6, 1.6]);
    assert_eq!(widened("trident", vec![]), [-2.5, -1.5, -2.5, 2.5, 5.5, 2.5]);
    assert_eq!(widened("happy_ghast", vec![]), [-1.0, -2.0, -1.0, 1.0, 4.0, 1.0]);
    assert_eq!(widened("minecart", vec![]), plain);
    assert_eq!(widened("chest_minecart", vec![]), [-1.0, 0.0, -1.0, 1.0, 4.375, 1.0]);
    let shows = |offset| vec![(11, Meta::State(1)), (12, Meta::Int(offset))];
    assert_eq!(widened("minecart", shows(16)), [-1.0, 0.0, -1.0, 1.0, 4.75, 1.0]);
    assert_eq!(widened("minecart", shows(-16)), [-1.0, -0.75, -1.0, 1.0, 4.0, 1.0]);

    // Just past the left side of the field: a sniffer still shows there, a cow no longer.
    let eye = [8.5, 64.0, 8.5];
    let (in_view, _) = FrameVisibility::scripted_for_tests(eye, &[], &[((0, 0), 8)], 8);
    let mut w = World::new();
    w.add(1, "cow", [15.5, 64.0, 12.1], vec![]);
    w.add(2, "sniffer", [15.5, 64.0, 12.1], vec![]);
    assert_eq!(shown_from(&w, eye, 1.0, &in_view), [2]);
}

/// A falling block that reached the cell where the same block is already placed is not drawn.
#[test]
fn landed_falling_block_has_no_name() {
    let mut w = World::new();
    w.add(1, "falling_block", [4.5, 64.2, 0.5], vec![]);
    w.add(2, "falling_block", [4.5, 65.2, 0.5], vec![]);
    w.add(3, "falling_block", [4.5, 64.2, 2.5], vec![]);
    for (id, state) in [(1, 5), (2, 5), (3, 6)] {
        w.ents.map.get_mut(&id).expect("block").data = state;
    }
    assert_eq!(shown_from(&w, FRAME.eye, 1.0, &FrameVisibility::everything()), [2, 3]);
}

/// Only what the game draws has a name: within its display distance (24 blocks for a ground item
/// at view scale 1.5), in the field of view, in a section compiled and appeared. What carries the
/// player keeps its name out of the field.
#[test]
fn name_tag_needs_a_drawn_entity() {
    let mut w = World::new();
    w.add(1, "item", [30.5, 64.0, 0.5], vec![]);
    w.add(2, "item", [20.5, 64.0, 0.5], vec![]);
    // A hologram is seen from much further.
    w.add(3, "armor_stand", [60.5, 64.0, 0.5], vec![(15, Meta::Byte(0x10))]);
    for d in &mut w.ents.dims[1..3] {
        *d = [0.25, 0.25, 0.2125, 0.25];
    }
    let everything = FrameVisibility::everything();
    assert_eq!(shown_from(&w, FRAME.eye, 1.5, &everything), [2, 3]);
    assert_eq!(shown_from(&w, FRAME.eye, 2.0, &everything), [1, 2, 3]);

    // Eye turned south (+z), section 8 compiled in columns (0, 0) and (0, 1) only.
    let eye = [8.5, 64.0, 8.5];
    let (in_view, _) = FrameVisibility::scripted_for_tests(eye, &[], &[((0, 0), 8), ((0, 1), 8)], 8);
    let mut w = World::new();
    w.add(1, "cow", [8.5, 64.0, 20.5], vec![]);
    w.add(2, "cow", [8.5, 64.0, 40.5], vec![]);
    w.add(3, "minecart", [8.5, 64.0, 2.5], vec![]);
    w.add(4, "minecart", [8.5, 64.0, 12.5], vec![]);
    w.add(5, "minecart", [15.5, 64.0, 8.6], vec![]);
    assert_eq!(shown_from(&w, eye, 1.0, &in_view), [1, 4], "not compiled: 2; out of the field: 3 and 5");
    w.ents.apply(EntityEvent::Passengers { vehicle: 5, passengers: vec![LOCAL] });
    assert_eq!(shown_from(&w, eye, 1.0, &in_view), [1, 4, 5], "what the player rides");
}

/// The entity the camera follows is not drawn in first person, unless it sleeps; from outside, a
/// living one shows its name only through its team.
#[test]
fn followed_entity_has_no_tag_in_first_person() {
    let mut w = World::new();
    w.add(5, "player", [4.5, 64.0, 0.5], vec![]);
    w.profile(5, "Five");
    w.add(6, "minecart", [4.5, 64.0, 2.5], vec![]);
    let followed = |id, detached| TagFrame { camera: Some(id), detached, ..FRAME };
    assert_eq!(w.tagged(&FRAME), [5, 6]);
    assert_eq!(w.tagged(&followed(5, false)), [6]);
    assert_eq!(w.tagged(&followed(5, true)), [6]);
    assert_eq!(w.tagged(&followed(6, false)), [5]);
    assert_eq!(w.tagged(&followed(6, true)), [5, 6], "not a living entity");
    w.team("red", (0, 0, 12), &["Five"]);
    assert_eq!(w.tagged(&followed(5, false)), [6]);
    assert_eq!(w.tagged(&followed(5, true)), [5, 6], "its team decides alone");
    w.ents.apply(EntityEvent::Data { id: 5, values: vec![(14, Meta::BlockPos(Some([4, 64, 0])))] });
    assert_eq!(w.tagged(&followed(5, false)), [5, 6], "asleep: drawn");
}

/// Nobody is invisible to a spectator, whatever the visibility rule of the team.
#[test]
fn spectator_sees_invisible_team_names() {
    let mut w = World::new();
    w.add(1, "zombie", [4.5, 64.0, 0.5], vec![(0, Meta::Byte(0x20))]);
    w.add(2, "zombie", [4.5, 64.0, 2.5], vec![(0, Meta::Byte(0x20))]);
    // Seen by the team only; by the others only.
    w.team("mine", (2, 0, 12), &["Local", &holder(1)]);
    w.team("other", (3, 0, 9), &[&holder(2)]);
    assert_eq!(w.tagged(&FRAME), [0; 0]);
    assert_eq!(w.tagged(&TagFrame { spectator: true, ..FRAME }), [1, 2]);
    for id in [1, 2] {
        w.ents.apply(EntityEvent::Data { id, values: vec![(0, Meta::Byte(0))] });
    }
    assert_eq!(w.tagged(&FRAME), [1, 2], "visible: the rule alone");
}

/// The name takes the light of its entity: full for the ones that light themselves or burn, at
/// least 5 for a glow item frame, seven more for an experience orb, forced for a display.
#[test]
fn name_tag_takes_the_entity_light() {
    let light_of = |kind: &str, values: Vec<(u8, Meta)>| {
        let mut w = World::new();
        w.light = |_, _, _| (0, 0);
        w.add(1, kind, [4.5, 64.0, 0.5], values);
        w.ents.tick();
        let [(_, _, light, _)] = w.tags(&FRAME)[..] else { panic!("one tag: {kind}") };
        light
    };
    for kind in ["blaze", "vex", "allay", "magma_cube", "wither", "wither_skull", "shulker_bullet", "fireball"] {
        assert_eq!(light_of(kind, vec![]), (15, 0), "{kind}");
    }
    assert_eq!(light_of("cow", vec![]), (0, 0));
    assert_eq!(light_of("cow", vec![(0, Meta::Byte(1))]), (15, 0), "burning");
    assert_eq!(light_of("experience_orb", vec![]), (7, 0));
    let block = |b: u8, e: &str| entity_render::block_light(&crate::debug_render::tests::test_entity(e), b);
    assert_eq!([block(0, "glow_item_frame"), block(9, "glow_item_frame"), block(0, "item_frame")], [5, 9, 0]);
}

/// The dragon follows the rule of the non-living: 64 blocks whatever its attribute, neither its
/// team, nor its invisibility, nor the hidden interface.
#[test]
fn dragon_name_follows_the_simple_rule() {
    let mut w = World::new();
    w.add(1, "ender_dragon", [40.5, 64.0, 0.5], vec![(0, Meta::Byte(0x20))]);
    w.team("red", (1, 0, 12), &[&holder(1)]);
    w.ents.map.get_mut(&1).expect("dragon").tag_dist = 8.0;
    assert_eq!(w.tagged(&TagFrame { hud_hidden: true, ..FRAME }), [1]);
    let far = TagFrame { eye: [-30.0, 64.0, 0.5], ..FRAME };
    assert_eq!(w.tagged(&far), [0; 0], "past 64 blocks");
}

/// A marker armor stand, often sunk in the ground, takes the brightest block of the box it would
/// have; the others the block of their eyes.
#[test]
fn marker_armor_stand_takes_the_brightest_block() {
    let light_of = |flags: i8, pos: [f64; 3], light: LightAt| {
        let mut w = World::new();
        w.light = light;
        w.add(1, "armor_stand", pos, vec![(15, Meta::Byte(flags))]);
        w.ents.dims[1] = [0.5, 1.975, 1.7775, 1.975];
        w.ents.map.get_mut(&1).expect("stand").scale = 3.0;
        w.tags(&FRAME)[0].2
    };
    let (marker, small_marker) = (0x10, 0x11);
    let open_above: LightAt = |_, y, _| if y >= 65 { (0, 14) } else { (2, 0) };
    assert_eq!(light_of(marker, [4.5, 64.0, 0.5], open_above), (0, 14), "in the ground");
    // 1.975 high at 64.0 (up to block 65), 0.9875 when small (block 64 alone).
    assert_eq!(light_of(small_marker, [4.5, 64.0, 0.5], open_above), (2, 0));
    assert_eq!(light_of(small_marker, [4.5, 64.1, 0.5], open_above), (0, 14));
    // The first of the brightest, x before y before z; the first full level ends the search.
    let by_place: LightAt = |x, y, _| if y == 65 { (0, 13) } else { ((x - 4) as u8 + 12, 0) };
    assert_eq!(light_of(marker, [5.0, 64.0, 0.5], by_place), (13, 0), "x = 5 before y = 65");
    let full: LightAt = |x, _, _| if x == 5 { (1, 15) } else { (15, 2) };
    assert_eq!(light_of(marker, [5.0, 64.0, 0.5], full), (15, 2), "first full level");
}

/// A tamed pet without a team takes the one of its owner: outline, name, invisible ally seen as a
/// ghost. Its own team comes first; a wild one, a horse, a chain that breaks or loops have none.
#[test]
fn tamed_pet_takes_the_team_of_its_owner() {
    let tamed_by = |owner: u128| vec![(18, Meta::Byte(4)), (19, Meta::Entity(Some(owner))), (0, Meta::Byte(0x60))];
    let mut w = World::new();
    w.team("red", (0, 2, 12), &["Local"]);
    w.add(1, "wolf", [4.5, 64.0, 0.5], tamed_by(LOCAL_UUID));
    // Wild, with an owner left over.
    let mut wild = tamed_by(LOCAL_UUID);
    wild[0].1 = Meta::Byte(0);
    w.add(2, "wolf", [4.5, 64.0, 2.5], wild);
    // Owned by a cat of the player, by a horse, by nobody loaded, by itself, by each other.
    w.add(3, "cat", [4.5, 64.0, 4.5], tamed_by(1));
    w.add(4, "horse", [4.5, 64.0, 6.5], tamed_by(LOCAL_UUID));
    w.add(5, "parrot", [4.5, 64.0, 8.5], tamed_by(4));
    w.add(6, "nautilus", [4.5, 64.0, 10.5], tamed_by(77));
    w.add(7, "wolf", [4.5, 64.0, 12.5], tamed_by(7));
    w.add(8, "wolf", [4.5, 64.0, 14.5], tamed_by(9));
    w.add(9, "wolf", [4.5, 64.0, 16.5], tamed_by(8));
    // In a team of its own.
    w.add(10, "zombie_nautilus", [4.5, 64.0, 18.5], tamed_by(LOCAL_UUID));
    w.team("blue", (0, 0, 9), &[&holder(10)]);

    let (red, blue) = (w.scores.team_rgb("Local").expect("red"), w.scores.team_rgb(&holder(10)).expect("blue"));
    let mut glow = hashbrown::HashMap::new();
    fill_glow_colors(&mut glow, &w.ents, &w.players, &w.scores);
    let mut colors: Vec<(u128, u32)> = glow.into_iter().collect();
    colors.sort_unstable();
    let white = 0xff_ffff;
    let wanted = [red, white, red, white, white, white, white, white, white, blue];
    assert_eq!(colors, (1..=10).zip(wanted).collect::<Vec<_>>());
    assert_eq!(every_entity::glow_colors(&w.ents, &w.players, &w.scores), colors.into_iter().collect());

    let mut ghosts = hashbrown::HashSet::new();
    fill_ghost_set(&mut ghosts, &w.ents, &w.players, (&w.scores, false));
    assert_eq!(ghosts, hashbrown::HashSet::from_iter([1, 3]));
    assert_eq!(every_entity::ghost_set(&w.ents, &w.players, &w.scores, false), ghosts);

    let texts: Vec<(i32, String)> = w.tags(&FRAME).into_iter().map(|t| (t.0, t.3)).collect();
    for wanted in [(1, "[red]N1"), (3, "[red]N3")] {
        assert!(texts.iter().any(|(id, s)| (*id, s.as_str()) == wanted), "{wanted:?} not in {texts:?}");
    }
    assert!(!texts.iter().any(|(id, _)| *id == 2), "invisible, without a team: {texts:?}");
}
