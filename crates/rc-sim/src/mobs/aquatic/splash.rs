//! Swim sounds and splashes of all mobs (common engine, brought in with F08).
//!
//! Swimming: when the distance traveled crosses the next step without a "ground" step having
//! taken place (in the air above a non-empty block, or while swimming), in water. Splash: on
//! entering the water, except on the entity's very first tick. The splash particles
//! are not sent by the server, but their draws on the entity's random source are reproduced.

use super::super::jrand::JRand;
use super::super::mob::Mob;
use super::super::recent::vibration::Src;
use super::super::species::Kind;
use crate::server::Server;

/// Hostile swim and splash sounds: the monster category, minus the species that only share its
/// spawning rules (cubes, fliers, undead mounts, shulker, dragon).
fn hostile(k: Kind) -> bool {
    k.is_monster()
        && !k.is_cube()
        && !matches!(
            k,
            Kind::Phantom
                | Kind::Ghast
                | Kind::Shulker
                | Kind::EnderDragon
                | Kind::ZombieHorse
                | Kind::CamelHusk
                | Kind::ZombieNautilus
        )
}

/// Does the species' movement emission produce sounds (swim, step, chime)? Guardians, bats,
/// silverfish, endermites, squids and breezes only emit events.
pub fn emits_sounds(k: Kind) -> bool {
    !matches!(
        k,
        Kind::Guardian
            | Kind::ElderGuardian
            | Kind::Bat
            | Kind::Silverfish
            | Kind::Endermite
            | Kind::Squid
            | Kind::GlowSquid
            | Kind::Breeze
    )
}

/// Swim sound of the species.
pub fn swim_sound(m: &Mob) -> &'static str {
    match m.kind {
        Kind::Drowned => "minecraft:entity.drowned.swim",
        Kind::Turtle => "minecraft:entity.turtle.swim",
        // F10: axolotl; tadpole (fish).
        Kind::Axolotl => "minecraft:entity.axolotl.swim",
        Kind::Tadpole => "minecraft:entity.fish.swim",
        // Skeleton horse on the ground: no step in water (mounted gallop not simulated).
        Kind::SkeletonHorse if m.on_ground => "minecraft:entity.skeleton_horse.step_water",
        Kind::SkeletonHorse => "minecraft:entity.skeleton_horse.swim",
        k if hostile(k) => "minecraft:entity.hostile.swim",
        _ => "minecraft:entity.generic.swim",
    }
}

/// Species-specific swim volume (turtle × 1.5, skeleton horse capped).
fn swim_volume(m: &Mob, v: f32) -> f32 {
    match m.kind {
        Kind::Turtle => v * 1.5,
        Kind::SkeletonHorse if m.on_ground => 0.3,
        Kind::SkeletonHorse => 0.1f32.min(v * 25.0),
        _ => v,
    }
}

/// Slow splash sound (fast: always the generic one).
pub fn splash_sound(k: Kind) -> &'static str {
    match k {
        Kind::Axolotl => "minecraft:entity.axolotl.splash",
        Kind::Dolphin => "minecraft:entity.dolphin.splash",
        k if hostile(k) => "minecraft:entity.hostile.splash",
        _ => "minecraft:entity.generic.splash",
    }
}

/// Sound speed of a movement: √(x² × 0.2 + y² + z² × 0.2) × modulator, capped at 1.
pub fn sound_speed(v: [f64; 3], scale: f32) -> f32 {
    let k = f64::from(0.2f32);
    1.0f32.min((v[0] * v[0] * k + v[1] * v[1] + v[2] * v[2] * k).sqrt() as f32 * scale)
}

/// Number of particles of a splash: `i < 1 + width × 20` in floats.
pub fn splash_particles(width: f32) -> u32 {
    let lim = 1.0f32 + width * 20.0;
    let mut n = 0u32;
    while (n as f32) < lim {
        n += 1;
    }
    n
}

/// Does the step count as a ground step (block sound): on the ground or on a ladder, without swimming.
pub fn grounded_step(m: &Mob, climbing: bool) -> bool {
    (m.on_ground || climbing) && !m.aqua.swimming
}

/// A thing on its way into the water.
pub(crate) struct Splash {
    /// Of its sounds: 5 hostile, 6 neutral, 8 ambient.
    pub category: i32,
    pub pos: [f64; 3],
    pub speed: f32,
    pub width: f32,
    pub silent: bool,
}

impl Server {
    /// Swim sound: modulator 0.35 (mob alone, without a steering rider).
    pub(crate) fn mob_swim_sound(&mut self, m: &mut Mob) {
        let v = swim_volume(m, sound_speed(m.vel, 0.35));
        let pitch = 1.0 + (m.rng.next_float() - m.rng.next_float()) * 0.4;
        self.mob_sound(m, swim_sound(m), v, pitch);
    }

    /// Splash on entering the water, movement from before the current.
    pub(crate) fn mob_splash(&mut self, m: &mut Mob, vel: [f64; 3]) {
        let speed = sound_speed(vel, 0.2);
        let name = if speed < 0.25 { splash_sound(m.kind) } else { "minecraft:entity.generic.splash" };
        let pitch = 1.0 + (m.rng.next_float() - m.rng.next_float()) * 0.4;
        self.mob_sound(m, name, speed, pitch);
        // Bubbles (3 draws each) then droplets (2 draws): nothing is sent.
        let n = splash_particles(m.width());
        for _ in 0..n {
            m.rng.next_double();
            m.rng.next_double();
            m.rng.next_double();
        }
        for _ in 0..n {
            m.rng.next_double();
            m.rng.next_double();
        }
        self.mob_game_event(m, "minecraft:splash");
    }

    /// Splash of a thing which enters the water (cart, item, projectile), `speed` as `sound_speed`
    /// gives it: the sound, the draws of the particles (nothing is sent), then the event.
    pub(crate) fn thing_splash(&mut self, thing: Splash, rng: &mut JRand, source: Option<Src>) {
        let pitch = 1.0 + (rng.next_float() - rng.next_float()) * 0.4;
        if !thing.silent {
            self.world_sound("minecraft:entity.generic.splash", thing.category, thing.pos, thing.speed, pitch);
        }
        for _ in 0..splash_particles(thing.width) * 5 {
            rng.next_double();
        }
        self.game_event_src("minecraft:splash", thing.pos, source, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particles_and_speed() {
        // Adult drowned 0.6: 1 + 12 = 13 → 13 particles; guardian 0.85: 18; small 0.49: 10.8 → 11.
        assert_eq!(splash_particles(0.6), 13);
        assert_eq!(splash_particles(0.85), 18);
        assert_eq!(splash_particles(0.49), 11);
        assert_eq!(sound_speed([0.0, -1.0, 0.0], 0.2), 0.2);
        assert_eq!(sound_speed([0.0, -10.0, 0.0], 0.2), 1.0);
    }

    /// Slow splash and swim sound of every species. Fails on the code before: the hostile sounds
    /// stopped at the species of the first families (no wither skeleton, illager, piglin, warden…)
    /// and the dolphin had the generic splash.
    #[test]
    fn splash_and_swim_sounds_of_every_species() {
        const HOSTILE: [Kind; 36] = [
            Kind::Zombie,
            Kind::Husk,
            Kind::Frostbite,
            Kind::Drowned,
            Kind::ZombieVillager,
            Kind::ZombifiedPiglin,
            Kind::Skeleton,
            Kind::Stray,
            Kind::Bogged,
            Kind::Parched,
            Kind::WitherSkeleton,
            Kind::Spider,
            Kind::CaveSpider,
            Kind::Creeper,
            Kind::Enderman,
            Kind::Endermite,
            Kind::Silverfish,
            Kind::Giant,
            Kind::Guardian,
            Kind::ElderGuardian,
            Kind::Blaze,
            Kind::Breeze,
            Kind::Creaking,
            Kind::Vex,
            Kind::Warden,
            Kind::Wither,
            Kind::Zoglin,
            Kind::Hoglin,
            Kind::Piglin,
            Kind::PiglinBrute,
            Kind::Pillager,
            Kind::Vindicator,
            Kind::Evoker,
            Kind::Illusioner,
            Kind::Ravager,
            Kind::Witch,
        ];
        let mut wrong = Vec::new();
        for k in Kind::ALL {
            let hostile = HOSTILE.contains(&k);
            let splash = match k {
                Kind::Axolotl => "minecraft:entity.axolotl.splash",
                Kind::Dolphin => "minecraft:entity.dolphin.splash",
                _ if hostile => "minecraft:entity.hostile.splash",
                _ => "minecraft:entity.generic.splash",
            };
            let m = Mob::new(k, 1, 1, [0.0; 3], 0.0, super::super::super::jrand::JRand::new(1));
            // The drowned swims with its own sound.
            let swims_hostile = swim_sound(&m) == "minecraft:entity.hostile.swim";
            if splash_sound(k) != splash || swims_hostile != (hostile && k != Kind::Drowned) {
                wrong.push((k, splash_sound(k), swim_sound(&m)));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}
