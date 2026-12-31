//! Projectiles fired by a dispenser: arrows and tridents (pickable), snowballs, eggs, thrown
//! potions, experience bottles, rockets, fire and wind charges. Where the shot starts, how hard,
//! how straight and with what sound: written in the item's dispenser behaviour (`shoot_projectile`).

use rc_packets::entity::Meta;
use serde_json::Value;

use super::{PKind, Pickup, Proj};
use crate::player::Stack;
use crate::server::Server;

/// Projectile the item becomes when shot.
pub(crate) fn projectile_of(id: &str) -> Option<PKind> {
    Some(match id.trim_start_matches("minecraft:") {
        "arrow" | "tipped_arrow" => PKind::Arrow,
        "spectral_arrow" => PKind::SpectralArrow,
        "snowball" => PKind::Snowball,
        "ice_ball" => PKind::IceBall,
        "egg" | "blue_egg" | "brown_egg" => PKind::Egg,
        "splash_potion" => PKind::SplashPotion,
        "lingering_potion" => PKind::LingeringPotion,
        "experience_bottle" => PKind::XpBottle,
        "trident" => PKind::Trident,
        "firework_rocket" => PKind::Firework,
        "fire_charge" => PKind::SmallFireball,
        "wind_charge" => PKind::WindCharge,
        _ => return None,
    })
}

/// How an item is shot: from `scale` steps in front of the dispenser's centre, moved by `offset`.
pub(crate) struct Shot {
    offset: [f64; 3],
    scale: f64,
    pub(crate) power: f32,
    pub(crate) uncertainty: f32,
}

impl Shot {
    /// The shot of an item whose behaviours hold none.
    pub(crate) const DEFAULT: Shot = Shot { offset: [0.0, 0.1, 0.0], scale: 0.7f32 as f64, power: 1.1, uncertainty: 6.0 };

    /// The shot a `shoot_projectile` behaviour describes.
    pub(crate) fn read(behavior: &Value) -> Shot {
        let real = |v: &Value| v.as_f64().unwrap_or(0.0);
        Shot {
            offset: [0, 1, 2].map(|k| behavior["offset"].get(k).map_or(0.0, real)),
            scale: real(&behavior["scale"]),
            power: real(&behavior["power"]) as f32,
            uncertainty: real(&behavior["uncertainty"]) as f32,
        }
    }
}

impl Server {
    /// Shot of one `item` by the dispenser at `p` facing `dir` (non-unit step); false if the item is
    /// not a projectile.
    pub(crate) fn dispense_projectile(&mut self, p: [i32; 3], dir: [i32; 3], item: &Stack, shot: &Shot) -> bool {
        let Some(kind) = projectile_of(&item.id) else { return false };
        let d = dir.map(f64::from);
        let at: [f64; 3] = std::array::from_fn(|k| f64::from(p[k]) + 0.5 + (shot.scale * d[k] + shot.offset[k]));
        let one = Stack { count: 1, ..item.clone() };
        let mut pr = match kind {
            PKind::Firework => self.new_firework(at, one.clone(), None, true),
            PKind::Trident => self.new_trident(at, &one),
            _ => {
                if matches!(kind, PKind::SmallFireball | PKind::WindCharge) {
                    // The noisy direction it is created with (world random) is replaced at once by
                    // the shot (projectile's random).
                    let r = &mut self.bs.rng;
                    for _ in 0..3 {
                        let _ = (r.next_double(), r.next_double());
                    }
                }
                let id = self.proj_new_id();
                Proj::new(kind, id, at, one.clone())
            }
        };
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
        } else if !matches!(kind, PKind::Firework | PKind::WindCharge) {
            let net = self.net(Some(&one));
            pr.set_meta(8, Meta::Item(net));
        }
        pr.shoot(d, shot.power, shot.uncertainty);
        self.proj_spawn(pr, &one);
        true
    }
}
