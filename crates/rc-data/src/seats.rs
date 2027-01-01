//! Attachment points of the entity types that carry one another: where a vehicle seats its riders,
//! how high above its feet a rider is held. One table for the client, which draws the riders, and
//! the integrated server, which hits them.

/// Seat of vehicle type `kind` (without namespace) before its rotation and its scale attribute;
/// `None` for the types that seat their riders on top of their box. Left to the callers: camels,
/// boats, happy ghasts and cubes, whose seats have rules of their own.
pub fn passenger_point(kind: &str, baby: bool) -> Option<[f64; 3]> {
    if baby { baby_point(kind) } else { adult_point(kind) }
}

fn up(y: f32) -> Option<[f64; 3]> {
    Some([0.0, f64::from(y), 0.0])
}

fn adult_point(kind: &str) -> Option<[f64; 3]> {
    match kind {
        "cat" => up(0.5125),
        "chicken" => Some([0.0, 0.7, -0.1]),
        "cow" | "mooshroom" => up(1.36875),
        "donkey" | "goat" => up(1.1125),
        "drowned" | "frostbite" | "zombie" | "piglin" | "piglin_brute" => up(2.0125),
        "elder_guardian" => up(2.350_625),
        "enderman" => up(2.80625),
        "endermite" | "silverfish" => up(0.2375),
        "ender_dragon" => up(3.0),
        "evoker" | "illusioner" | "pillager" | "vindicator" | "zombified_piglin" => up(2.0),
        "fox" => Some([0.0, 0.6375, -0.25]),
        "frog" => Some([0.0, 0.375, -0.25]),
        "ghast" => up(4.0625),
        "guardian" => up(0.975),
        "hoglin" | "zoglin" => up(1.49375),
        "horse" => up(1.44375),
        "husk" => up(2.075),
        "llama" | "trader_llama" => Some([0.0, 1.37, -0.3]),
        "mule" => up(1.2125),
        "nautilus" | "zombie_nautilus" => up(1.1375),
        "ocelot" => up(0.6375),
        "parrot" => up(0.4625),
        "phantom" => up(0.3375),
        "pig" => up(0.86875),
        "ravager" => Some([0.0, 2.2625, -0.0625]),
        "sheep" => up(1.2375),
        "skeleton_horse" | "zombie_horse" => up(1.31875),
        "sniffer" => up(2.09375),
        "spider" => up(0.765),
        "turtle" => Some([0.0, 0.55625, -0.25]),
        "vex" => up(0.7375),
        "warden" => up(3.15),
        "witch" => up(2.2625),
        "wolf" => Some([0.0, 0.81875, -0.0625]),
        "zombie_villager" => up(2.125),
        k if k.ends_with("minecart") => up(0.1875),
        _ => None,
    }
}

/// Babies: most have a point of their own, those that share the box of the zombie family none; the
/// others halve the adult's.
fn baby_point(kind: &str) -> Option<[f64; 3]> {
    let scaled = |y: f32, z: f32, by: f32| Some([0.0, f64::from(y), f64::from(z)].map(|c| c * f64::from(by)));
    match kind {
        "axolotl" => up(0.1875),
        "cat" | "dolphin" | "ocelot" => up(0.3125),
        "chicken" | "fox" => up(0.375),
        "cow" | "mooshroom" => up(0.75),
        "donkey" => scaled(1.5 + 0.03125, -0.3125, 0.5),
        "goat" => up(0.53125),
        "hoglin" | "zoglin" => up(0.875),
        "horse" => scaled(1.6 - 0.125, 0.0, 0.7),
        "llama" | "trader_llama" => scaled(1.87 - 0.25, -0.3, 0.5),
        "mule" => scaled(1.6 + 0.03125, -0.3125, 0.5),
        "nautilus" | "pig" => up(0.5),
        "panda" | "sheep" => up(0.5625),
        "polar_bear" => up(0.625),
        "skeleton_horse" | "zombie_horse" => scaled(1.6 - 0.25, 0.0, 0.7),
        "strider" => up(0.65625),
        "turtle" => scaled(0.4, -0.25, 0.3),
        "wolf" => up(0.4375),
        "zombie" | "husk" | "drowned" | "frostbite" | "zombie_villager" | "piglin" | "zombified_piglin" => None,
        k => adult_point(k).map(|p| p.map(|c| c * 0.5)),
    }
}

/// How far above its feet a rider of type `kind` (without namespace) is held by its seat, before its
/// scale attribute. A spider on a narrow vehicle has its own rule ([`spider_attach`]).
pub fn vehicle_attach(kind: &str, baby: bool) -> f64 {
    let adult: f32 = match kind {
        "player" | "mannequin" => return 0.6,
        "zombie" | "husk" | "drowned" | "frostbite" | "piglin" | "zombified_piglin" if baby => return 0.1875,
        "zombie_villager" if baby => return 0.125,
        "happy_ghast" if baby => return -0.5 * f64::from(0.2375f32),
        "allay" | "vex" => -0.04,
        "bogged" | "drowned" | "frostbite" | "husk" | "parched" | "piglin" | "piglin_brute" | "skeleton" | "stray" | "zombie"
        | "zombie_villager" | "zombified_piglin" => 0.7,
        "evoker" | "illusioner" | "pillager" | "vindicator" => 0.6,
        "ghast" | "happy_ghast" => -0.5,
        "giant" => 3.75,
        "phantom" => 0.125,
        "wither_skeleton" => 0.875,
        _ => 0.0,
    };
    f64::from(adult) * if baby { 0.5 } else { 1.0 }
}

/// [`vehicle_attach`] of a spider on a vehicle no wider than itself: it sits lower.
pub fn spider_attach(kind: &str) -> Option<f64> {
    match kind {
        "spider" => Some(0.3125),
        "cave_spider" => Some(0.21875),
        _ => None,
    }
}
