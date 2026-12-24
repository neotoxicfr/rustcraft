//! What a login or a respawn changes of the client's world and of the local player, apart from the
//! window and the GPU (`App::apply`): another world starts empty, the same one is kept.

use rc_audio::AudioEngine;
use rc_proto_v777::config::{DimensionHeight, SpawnInfo};

/// The parts of the client that belong to its world or to its player, for one spawn packet.
pub(crate) struct WorldEntry<'a> {
    pub data: &'a rc_data::VersionData,
    /// Dimension types of the server.
    pub types: &'a rc_data::WorldTypes,
    /// Biomes of the server, in network order.
    pub biomes: &'a [String],
    /// Name of the current world: the one left until the end of the entry.
    pub dimension: &'a mut String,
    pub last_death: &'a mut Option<(String, [i32; 3])>,
    pub entities: &'a mut crate::entities::Entities,
    pub misc: &'a mut crate::misc::Misc,
    pub particles: &'a mut crate::particles::Particles,
    pub ev: &'a mut crate::entity_events::EventFx,
    pub act: &'a mut crate::interact::Interact,
    pub env: &'a mut crate::environ::EnvState,
    pub world: &'a mut crate::World,
    pub debug: &'a mut crate::debug_screen::DebugScreen,
    pub fx: &'a mut crate::world_fx::WorldFx,
    pub sounds: &'a mut crate::world_sounds::WorldSounds,
    pub audio: Option<&'a mut AudioEngine>,
}

impl WorldEntry<'_> {
    /// Login: a new world whatever the one before.
    pub(crate) fn join(mut self, spawn: &SpawnInfo, height: DimensionHeight) {
        self.start_empty(spawn, height);
        self.player_as(spawn);
        self.sounds.join(self.audio);
        self.fx.leave_world();
        self.dimension.clone_from(&spawn.dimension);
    }

    /// Respawn: a new client world only if the world's name changes (true). In the same one (death
    /// near the spawn point, skin refreshed by a server plugin) columns, entities, particles and
    /// weather stay: the server itself removes and sends again what it must.
    pub(crate) fn respawn(mut self, spawn: &SpawnInfo, height: DimensionHeight) -> bool {
        let changed = *self.dimension != spawn.dimension;
        if changed {
            self.start_empty(spawn, height);
        } else {
            self.act.reset_player();
            self.world.hold_over();
        }
        self.player_as(spawn);
        self.fx.respawn(self.dimension, spawn.dimension.clone(), self.sounds, self.audio);
        changed
    }

    /// Nothing of the world left stays in the one entered.
    fn start_empty(&mut self, spawn: &SpawnInfo, height: DimensionHeight) {
        self.entities.clear();
        self.misc.reset_world();
        self.particles.clear();
        self.ev.reset_world();
        self.act.reset_world();
        self.env.join(self.data, self.types, spawn.dimension_type, &spawn.dimension, self.biomes, spawn.flat);
        // Before the first column of the world, coloured with it.
        crate::environ::set_biome_zoom_seed(spawn.hashed_seed);
        self.world.replace(self.env.server_view, height.min_y, height.height);
    }

    /// What the packet says of the local player: game mode, the one before it, last death.
    fn player_as(&mut self, spawn: &SpawnInfo) {
        self.env.game_mode = spawn.game_mode;
        (self.debug.current_mode, self.debug.previous_mode) = (spawn.game_mode, spawn.previous_game_mode);
        *self.last_death = spawn.last_death.as_ref().map(|(d, p)| (d.clone(), [p.x, p.y, p.z]));
    }
}

#[cfg(test)]
mod tests;
