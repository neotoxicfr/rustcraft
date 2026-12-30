//! Projectiles fired by a dispenser: arrows (pickable),
//! snowballs, eggs, thrown potions, experience bottles, rockets (just outside the block, without
//! angle); fire and wind charges (one block from the centre, then ordinary shot). Power 1.1
//! and inaccuracy 6 by default, potions and bottles ×1.25 / ×0.5. The trident is not part of it:
//! it is thrown like an ordinary item.

use rc_packets::entity::Meta;

use super::{PKind, Pickup, Proj};
use crate::player::Stack;
use crate::server::Server;

/// Is the item fired as a projectile by a dispenser?
pub fn dispensable(id: &str) -> bool {
    matches!(
        id.trim_start_matches("minecraft:"),
        "arrow"
            | "tipped_arrow"
            | "spectral_arrow"
            | "snowball"
            | "ice_ball"
            | "egg"
            | "blue_egg"
            | "brown_egg"
            | "splash_potion"
            | "lingering_potion"
            | "experience_bottle"
            | "firework_rocket"
            | "fire_charge"
            | "wind_charge"
    )
}

/// Sound of the shot of projectile `short` (sound, volume, pitch), drawn from `next`; `None`: its
/// behaviour names none (a dispenser then plays its own, an ominous item spawner nothing).
pub(crate) fn shot_sound(short: &str, mut next: impl FnMut() -> f32) -> Option<(&'static str, f32, f32)> {
    Some(match short {
        "firework_rocket" => ("minecraft:entity.firework_rocket.shoot", 1.0, 1.2),
        "fire_charge" => {
            let half = (1.2f32 - 0.8) / 2.0;
            ("minecraft:entity.blaze.shoot", 2.0, 0.8 + next() * half + next() * half)
        }
        "wind_charge" => ("minecraft:entity.wind_charge.throw", 0.5, 0.333_333_34 + next() * (0.5 - 0.333_333_34)),
        _ => return None,
    })
}

impl Server {
    /// Shot from the dispenser at `p` facing `dir` (non-unit step).
    pub(crate) fn dispense_projectile(&mut self, p: [i32; 3], dir: [i32; 3], item: &Stack) {
        let c = [f64::from(p[0]) + 0.5, f64::from(p[1]) + 0.5, f64::from(p[2]) + 0.5];
        let d = dir.map(f64::from);
        let at = [c[0] + 0.7 * d[0], c[1] + 0.7 * d[1], c[2] + 0.7 * d[2]];
        let mut one = item.clone();
        one.count = 1;
        let short = item.id.trim_start_matches("minecraft:").to_owned();
        if short == "fire_charge" || short == "wind_charge" {
            // One block from the centre; the noisy creation direction (world random) is
            // immediately replaced by the dispenser's ordinary shot (power 1, inaccuracy
            // 6.666…, projectile's random).
            let fire = short == "fire_charge";
            let at = [c[0] + d[0], c[1] + d[1], c[2] + d[2]];
            let r = &mut self.bs.rng;
            for _ in 0..3 {
                let _ = (r.next_double(), r.next_double());
            }
            let id = self.proj_new_id();
            let kind = if fire { PKind::SmallFireball } else { PKind::WindCharge };
            let mut f = Proj::new(kind, id, at, one.clone());
            f.shoot(d, 1.0, 6.666_666_5);
            if fire {
                let net = self.net(Some(&one));
                f.set_meta(8, Meta::Item(net));
            }
            self.proj_add(f);
            return;
        }
        if short == "firework_rocket" {
            let k = 0.500_009_999_999_747_4;
            let pos = [c[0] + d[0] * k, c[1] + d[1] * k, c[2] + d[2] * k];
            let mut f = self.new_firework(pos, one, None, true);
            f.shoot(d, 0.5, 1.0);
            self.proj_add(f);
            return;
        }
        let (kind, pow, unc) = match short.as_str() {
            "arrow" | "tipped_arrow" => (PKind::Arrow, 1.1f32, 6.0f32),
            "spectral_arrow" => (PKind::SpectralArrow, 1.1, 6.0),
            "snowball" => (PKind::Snowball, 1.1, 6.0),
            "ice_ball" => (PKind::IceBall, 1.1, 6.0),
            "egg" | "blue_egg" | "brown_egg" => (PKind::Egg, 1.1, 6.0),
            "splash_potion" => (PKind::SplashPotion, 1.1 * 1.25, 6.0 * 0.5),
            "lingering_potion" => (PKind::LingeringPotion, 1.1 * 1.25, 6.0 * 0.5),
            "experience_bottle" => (PKind::XpBottle, 1.1 * 1.25, 6.0 * 0.5),
            _ => return,
        };
        let id = self.proj_new_id();
        let mut pr = Proj::new(kind, id, at, one.clone());
        if kind.arrow_like() {
            pr.pickup = Pickup::Allowed;
            if kind == PKind::Arrow {
                let color = if crate::items::component(&one, "minecraft:potion_contents").is_some() {
                    super::hits::potion_color(&one)
                } else {
                    -1
                };
                pr.set_meta(11, Meta::Int(color));
            }
        } else {
            let net = self.net(Some(&one));
            pr.set_meta(8, Meta::Item(net));
        }
        // Default position: 0.7 in front of the centre, 0.1 higher; shot along the axis.
        pr.pos[1] += 0.1;
        pr.old_pos = pr.pos;
        pr.shoot(d, pow, unc);
        self.proj_add(pr);
    }
}
