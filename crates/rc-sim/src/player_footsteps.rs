//! Footsteps, strokes and amethyst chimes of a player as the others near it hear them. Its own
//! client plays them by itself: the game leaves out the player who makes them.

use crate::server::Server;

/// Sound category of the players.
const PLAYERS: i32 = 7;

/// Amethyst under the feet of a player: the chime grows from step to step.
#[derive(Debug, Clone, Copy, Default)]
pub struct Chime {
    strength: f32,
    /// Tick of the last one.
    tick: i32,
}

impl Server {
    /// The installed player steps on block `on`, whose state is `state`.
    pub(crate) fn player_footstep_for_others(&mut self, on: [i32; 3], state: u32) {
        if self.lan.is_none() {
            return;
        }
        if self.mobs.rec.player_in_water {
            self.player_stroke_for_others();
            self.block_step_for_others(state, 0.05, 0.8);
        } else {
            let above = [on[0], on[1] + 1, on[2]];
            let over = self.btag(above, "minecraft:combination_step_sound_blocks");
            if over || self.btag(above, "minecraft:inside_step_sound_blocks") {
                self.block_step_for_others(self.st(above), 0.15, 1.0);
                if over {
                    self.block_step_for_others(state, 0.05, 0.8);
                }
            } else {
                self.block_step_for_others(state, 0.15, 1.0);
            }
        }
        let now = self.mobs.player_ticks;
        let Chime { strength, tick } = self.mobs.rec.player_chime;
        if now >= tick + 20 && self.block_has_tag(state, crate::tag_bits::TagId::CrystalSoundBlocks) {
            let strength = (strength * 0.997f64.powf(f64::from(now - tick)) as f32 + 0.07).min(1.0);
            let pitch = 0.5 + strength * self.life.rng.next_float() * 1.2;
            self.mobs.rec.player_chime = Chime { strength, tick: now };
            let volume = 0.1 + strength * 1.2;
            self.play_sound_for_others("minecraft:block.amethyst_block.chime", PLAYERS, self.pos, volume, pitch);
        }
    }

    /// The installed player swims: a stroke, louder with its speed.
    pub(crate) fn player_stroke_for_others(&mut self) {
        if self.lan.is_none() {
            return;
        }
        let v = self.mobs.player_vel;
        let side = f64::from(0.2f32);
        let speed = (v[0] * v[0] * side + v[1] * v[1] + v[2] * v[2] * side).sqrt() as f32 * 0.35;
        let pitch = 1.0 + (self.life.rng.next_float() - self.life.rng.next_float()) * 0.4;
        self.play_sound_for_others("minecraft:entity.player.swim", PLAYERS, self.pos, speed.min(1.0), pitch);
    }

    /// The step sound of the block of state `state`, its volume and pitch multiplied.
    fn block_step_for_others(&self, state: u32, volume: f32, pitch: f32) {
        let set = self.data.states.get(state as usize).and_then(|s| self.data.sound_types.get(usize::from(s.sound)));
        if let Some(t) = set.filter(|t| !t.step.is_empty()) {
            self.play_sound_for_others(&t.step, PLAYERS, self.pos, t.volume * volume, t.pitch * pitch);
        }
    }
}
