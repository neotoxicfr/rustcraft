//! Login and respawns on the real parts of the client, without a window: what stays, what goes, and
//! what the packet says of the world and of the player.

use rc_proto::BlockPos;
use rc_world::Column;

use super::*;

const COW: i32 = 40;

struct Client {
    data: rc_data::VersionData,
    types: rc_data::WorldTypes,
    biomes: Vec<String>,
    dimension: String,
    last_death: Option<(String, [i32; 3])>,
    entities: crate::entities::Entities,
    misc: crate::misc::Misc,
    particles: crate::particles::Particles,
    ev: crate::entity_events::EventFx,
    act: crate::interact::Interact,
    env: crate::environ::EnvState,
    world: crate::World,
    debug: crate::debug_screen::DebugScreen,
    fx: crate::world_fx::WorldFx,
    sounds: crate::world_sounds::WorldSounds,
}

impl Client {
    fn new() -> Client {
        let data = rc_data::VersionData::default();
        Client {
            types: Default::default(),
            biomes: vec!["minecraft:plains".into()],
            dimension: String::new(),
            last_death: None,
            entities: Default::default(),
            misc: Default::default(),
            particles: crate::particles::Particles::new(crate::particles::tests::assets(), &data),
            ev: Default::default(),
            act: Default::default(),
            env: Default::default(),
            world: crate::World {
                grid: crate::grid_world::level_grid(2),
                min_y: 0,
                height: 16,
                state_bits: 15,
                versions: Default::default(),
                dirty: Default::default(),
                meshes: Default::default(),
                counter: 0,
                hm_rules: Vec::new(),
                held_over: Vec::new(),
            },
            debug: crate::debug_screen::DebugScreen::new(None),
            fx: Default::default(),
            sounds: Default::default(),
            data,
        }
    }

    fn entry(&mut self) -> WorldEntry<'_> {
        WorldEntry {
            data: &self.data,
            types: &self.types,
            biomes: &self.biomes,
            dimension: &mut self.dimension,
            last_death: &mut self.last_death,
            entities: &mut self.entities,
            misc: &mut self.misc,
            particles: &mut self.particles,
            ev: &mut self.ev,
            act: &mut self.act,
            env: &mut self.env,
            world: &mut self.world,
            debug: &mut self.debug,
            fx: &mut self.fx,
            sounds: &mut self.sounds,
            audio: None,
        }
    }

    /// A cow with a lead, and a column.
    fn fill(&mut self) {
        let add = rc_proto_v777::entity::AddEntity {
            id: COW,
            uuid: 1,
            kind: 0,
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        };
        self.entities.apply(rc_client::EntityEvent::Add(Box::new(add)));
        self.misc.leashes.insert(COW, 1);
        let empty = || Vec::new().into_boxed_slice();
        let sections = Vec::new().into_boxed_slice();
        let column =
            Column { x: 0, z: 0, sections, sky_light: empty(), block_light: empty(), heightmaps: Vec::new() };
        self.world.grid.insert(column);
    }

    /// Whether the cow, its lead and the column are there (all of them, or none).
    fn holds_its_world(&self) -> bool {
        let held = [
            self.entities.map.contains_key(&COW),
            self.misc.leashes.contains_key(&COW),
            self.world.grid.get(0, 0).is_some(),
        ];
        assert!(held.iter().all(|h| *h == held[0]), "world half kept: {held:?}");
        held[0]
    }
}

fn spawn(dimension: &str, hashed_seed: i64, game_mode: i32) -> SpawnInfo {
    SpawnInfo {
        dimension_type: 0,
        dimension: dimension.into(),
        hashed_seed,
        game_mode,
        previous_game_mode: Some(game_mode + 1),
        debug: false,
        flat: false,
        last_death: Some(("pack:a".into(), BlockPos { x: 1, y: 2, z: game_mode })),
        portal_cooldown: 0,
        sea_level: 63,
    }
}

const HEIGHT: DimensionHeight = DimensionHeight { min_y: -64, height: 384, nether_light: false };

/// Two worlds of one type, as a multi-world server has them. In the same world everything stays;
/// in the other one nothing does, and its own seed and height come with it. In both, and at the
/// login, the player takes the packet's game modes and last death. The old code emptied the world at
/// every respawn, told the worlds apart by their type, and kept the seed and the modes of the login.
#[test]
fn a_respawn_keeps_the_world_of_the_same_name_only() {
    let seed = crate::environ::biome_zoom_seed;
    let player = |c: &Client, mode: i32| {
        assert_eq!((c.env.game_mode, c.debug.current_mode, c.debug.previous_mode), (mode, mode, Some(mode + 1)));
        assert_eq!(c.last_death, Some(("pack:a".into(), [1, 2, mode])));
    };
    let mut c = Client::new();
    c.fill();
    c.entry().join(&spawn("pack:a", 11, 0), HEIGHT);
    assert!(!c.holds_its_world());
    assert_eq!((c.dimension.as_str(), seed(), c.world.min_y), ("pack:a", 11, -64));
    player(&c, 0);

    c.fill();
    assert!(!c.entry().respawn(&spawn("pack:a", 11, 2), HEIGHT));
    assert!(c.holds_its_world(), "same world");
    assert_eq!(c.world.held_over, [(0, 0)]);
    player(&c, 2);

    let other = DimensionHeight { min_y: 0, height: 256, nether_light: false };
    assert!(c.entry().respawn(&spawn("pack:b", 22, 1), other));
    assert!(!c.holds_its_world(), "another world of the same type");
    assert_eq!((c.dimension.as_str(), seed(), c.world.min_y, c.world.height), ("pack:b", 22, 0, 256));
    player(&c, 1);
}

/// Another test entering its world at the same time leaves this one's biome seed alone. Fails with
/// one seed for the whole test program.
#[test]
fn a_world_entered_by_another_test_keeps_its_seed_to_itself() {
    let enter = |seed: i64| {
        let mut c = Client::new();
        c.entry().join(&spawn("pack:a", seed, 0), HEIGHT);
        crate::environ::biome_zoom_seed()
    };
    assert_eq!(enter(11), 11);
    assert_eq!(std::thread::spawn(move || enter(22)).join().expect("the other test"), 22);
    assert_eq!(crate::environ::biome_zoom_seed(), 11);
}

/// Compass and recovery compass read the world's name from the same place as the respawn: a target in
/// the current world shows the way, one in another world of the same type makes the needle spin. The
/// old code only knew the type of the current world, which no target names.
#[test]
fn a_compass_knows_the_world_by_its_name() {
    use rc_assets::item::EvalEnv;
    let mut c = Client::new();
    c.entry().join(&spawn("pack:a", 0, 0), HEIGHT);
    let points = |c: &Client| {
        let env = crate::stack::HudEnv {
            dimension: c.dimension.clone(),
            last_death: c.last_death.clone(),
            ..crate::stack::HudEnv::empty()
        };
        env.last_death().map(|(world, _)| world) == env.dimension()
    };
    assert!(points(&c), "death in this world");
    c.entry().respawn(&spawn("pack:b", 0, 0), HEIGHT);
    assert!(!points(&c), "death in the other one");
}
