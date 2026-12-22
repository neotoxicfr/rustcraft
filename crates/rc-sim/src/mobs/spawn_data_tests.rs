//! Data the spawning reads from the pack, on the platform of the test world
//! (`RUSTCRAFT_SOLO_WORLD`): the frog variant chosen by the biome, the rivers' tag that rarefies
//! the water ambient spawns; in a new world (game data only): the enchantment provider of the
//! spawn equipment, the navigation budget, the moon phase before day 0, the chance of animals
//! with a new chunk, despawns in a world without its player, the dimension's darkness rule.

use rc_proto::nbt::Nbt;

use super::jrand::JRand;
use super::spawn::{Group, REDUCED_WATER_AMBIENT_SPAWNS, Reason, mob_spawn_enchant};
use super::species::Kind;
use super::tests_spawn_paths::open;
use crate::blocks::probe::Probe;
use crate::player::Stack;
use crate::server::Server;

/// The middle of the platform, far from the borders of the biome set around it.
const MIDDLE: [i32; 3] = [216, -59, 216];

fn cmd(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    let (ok, _) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

/// The platform (200..231) and the air above it set to `biome`.
fn platform_biome(p: &mut Probe, biome: &str) {
    cmd(p, &format!("fillbiome 200 -64 200 231 -49 231 {biome}"));
}

/// A frog finalised in a biome of the warm frogs' tag is warm, in one of the cold frogs' tag
/// cold, elsewhere temperate: the variants' spawn conditions come from the pack.
#[test]
fn frog_variant_follows_the_biome() {
    let Some((mut p, _dir)) = open("frog-variant-biome") else { return };
    let at = MIDDLE.map(|c| f64::from(c) + 0.5);
    for (biome, variant) in [
        ("minecraft:mangrove_swamp", "minecraft:warm"),
        ("minecraft:snowy_plains", "minecraft:cold"),
        ("minecraft:plains", "minecraft:temperate"),
    ] {
        platform_biome(&mut p, biome);
        let mut frog = p.s.new_mob(Kind::Frog, [at[0], f64::from(MIDDLE[1]), at[2]], 0.0);
        p.s.finalize_spawn(&mut frog, Reason::Natural, &mut Group::default());
        assert_eq!(frog.bm.frog_variant.as_deref(), Some(variant), "frog finalised in {biome}");
        let index = p.s.regs.entries("minecraft:frog_variant").iter().position(|v| v == variant);
        assert_eq!(Some(frog.variant as usize), index, "network variant of the frog in {biome}");
    }
}

/// The tag that refuses 98 % of the water ambient spawn attempts is the game's file: a river is
/// in it, an ocean is not.
#[test]
fn rivers_are_in_the_reduced_water_ambient_tag() {
    let Some((mut p, _dir)) = open("river-ambient-tag") else { return };
    platform_biome(&mut p, "minecraft:river");
    assert!(p.s.biome_tag(MIDDLE, REDUCED_WATER_AMBIENT_SPAWNS), "a river is in the tag");
    platform_biome(&mut p, "minecraft:frozen_river");
    assert!(p.s.biome_tag(MIDDLE, REDUCED_WATER_AMBIENT_SPAWNS), "a frozen river is in the tag");
    platform_biome(&mut p, "minecraft:ocean");
    assert!(!p.s.biome_tag(MIDDLE, REDUCED_WATER_AMBIENT_SPAWNS), "an ocean is not");
}

/// Seeds of the spawn equipment draw below: every one gives the sword at least one enchantment
/// (the cost is 5 or more and the tag holds every non-treasure enchantment).
const SEEDS: i64 = 64;

/// Fingerprint of the 64 swords' enchantments and of the world random source after each one,
/// frozen from the provider's draws (the cost first, then the table's draw).
const SPAWN_ENCHANT_FINGERPRINT: u64 = 0x4de9_53f7_aa30_f713;

/// The spawn equipment's enchantment provider draws among the tag `on_mob_spawn_equipment`, read
/// from the pack: a diamond sword enchanted at the highest special multiplier always gets at
/// least one enchantment (the tag was read empty: never), and the draws stay those of the game's
/// provider (the cost first, then the table's draw): the random source's next value after each
/// sword enters a frozen fingerprint, so one draw more or less after the choice is seen even when
/// the swords stay the same.
#[test]
fn spawn_equipment_gets_enchanted() {
    let Some((s, _dir)) = crate::portal_tests::open_new_world("spawn-equipment-enchanted", 1) else { return };
    let mut enchanted = 0;
    let mut seen: Vec<String> = Vec::new();
    let mut fingerprint: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |text: &str| {
        for b in text.bytes() {
            fingerprint = (fingerprint ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for seed in 0..SEEDS {
        let mut rng = JRand::new(seed);
        let sword = Stack { id: "minecraft:diamond_sword".into(), count: 1, components: None };
        let out = mob_spawn_enchant(&s.life.pack, &s.life.items, sword, 1.0, &mut rng);
        mix(&format!("{seed}:{};", rng.next_long()));
        let Some(Nbt::Compound(levels)) = crate::items::component(&out, "minecraft:enchantments") else { continue };
        enchanted += usize::from(!levels.is_empty());
        for (id, level) in levels {
            mix(&format!("{id}={level:?};"));
            if !seen.contains(id) {
                seen.push(id.clone());
            }
        }
    }
    seen.sort();
    eprintln!("spawn equipment: {enchanted} of {SEEDS} swords enchanted, with {seen:?}; fingerprint {fingerprint:#x}");
    assert_eq!(enchanted, SEEDS as usize, "every sword enchanted");
    assert!(seen.contains(&"minecraft:sharpness".to_owned()), "sharpness drawn: {seen:?}");
    assert!(!seen.iter().any(|e| e == "minecraft:mending"), "a treasure enchantment drawn: {seen:?}");
    if cfg!(windows) {
        assert_eq!(fingerprint, SPAWN_ENCHANT_FINGERPRINT, "the provider's draws changed");
    }
}

/// The overworld clock set to `t`.
fn set_overworld_clock(s: &mut Server, t: i64) {
    match s.clocks.iter_mut().find(|(n, _)| n == "minecraft:overworld") {
        Some(c) => c.1 = t,
        None => s.clocks.push(("minecraft:overworld".into(), t)),
    }
}

/// A new villager searches paths over 48 × 16 nodes (its required path length, above its follow
/// range of 16); a zombie, which sets none, over its follow range × 16.
#[test]
fn navigation_budget_follows_the_required_path_length() {
    let Some((mut s, _dir)) = crate::portal_tests::open_new_world("navigation-budget", 1) else { return };
    let villager = s.new_mob(Kind::Villager, [0.5, 100.0, 0.5], 0.0);
    assert_eq!(villager.nav.max_visited, 768, "villager");
    let zombie = s.new_mob(Kind::Zombie, [0.5, 100.0, 0.5], 0.0);
    assert_eq!(zombie.nav.max_visited, 560, "zombie");
}

/// A clock before day 0 (a saved negative clock) still picks a phase of the eight-day cycle when
/// an animal's variant is chosen: no out-of-range moon phase.
#[test]
fn variant_choice_with_a_clock_before_day_zero() {
    let Some((mut s, _dir)) = crate::portal_tests::open_new_world("moon-before-day-zero", 1) else { return };
    set_overworld_clock(&mut s, -24_000);
    let p = s.pos.map(|c| c.floor() as i32);
    assert!(s.select_variant("cow", p).is_some(), "a cow variant chosen at clock -24000");
}

/// A biome's chance of animals with a new chunk outside 0 to 0.9999999 (a data pack's 1, or a
/// value a float rounds to 1) counts as not given: the default, 0.1. The groups of new chunks
/// then end after a few animals, where a chance brought down to 0.9999999 adds millions of them
/// in each chunk.
#[test]
fn creature_generation_chance_out_of_range_falls_back_on_the_default() {
    let mut p = crate::solid_entities_tests::open("creature-chance-out-of-range");
    // A flat world places no animals with its chunks; the rule is the same for every generator.
    p.s.generator.as_mut().expect("the flat world's generator").mob_gen = true;
    cmd(&mut p, "gamerule minecraft:spawn_mobs true");
    let corner = [0, 64, 0];
    let biome = p.s.stored_biome_str(corner).to_owned();
    let path = biome.strip_prefix("minecraft:").unwrap_or(&biome);
    let game_biome = (*p.s.life.pack.get("worldgen/biome", &biome).expect("the biome's file")).clone();
    let set_chance = |p: &mut Probe, chance: f64| {
        let mut def = game_biome.clone();
        def["attributes"]["minecraft:gameplay/creature_world_gen_spawn_probability"] = chance.into();
        p.s.life.pack.insert_test_file(&format!("worldgen/biome/{path}"), &def.to_string());
    };
    for (given, read) in
        [(0.0, 0.0), (0.5, 0.5), (0.999_999_9, 0.999_999_9), (1.0, 0.1), (0.999_999_99, 0.1), (7.0, 0.1), (-0.5, 0.1)]
    {
        set_chance(&mut p, given);
        assert_eq!(p.s.creature_generation_spawn_probability(corner), read, "{biome}: {given} given");
    }
    // The generation itself ends: nothing else than this chance bounds the animals of a chunk.
    set_chance(&mut p, 1.0);
    let before = p.s.mobs.list.len();
    let chunks = 25;
    for c in (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))) {
        p.s.spawn_original_mobs(c);
    }
    let added = p.s.mobs.list.len() - before;
    assert!((1..=chunks * 4).contains(&added), "{added} animals in {chunks} chunks");
}

/// In a world ticked without the player (here visited by `in_world`), the player measures no
/// distance: a skeleton 1,000 blocks away there does not despawn because of it.
#[test]
fn no_despawn_from_a_player_standing_in_another_world() {
    let Some((mut s, _dir)) = crate::portal_tests::open_new_world("despawn-without-player", 1) else { return };
    let far = [s.pos[0] + 1000.0, 64.0, s.pos[2]];
    assert!(s.nearest_player_distance_sqr(far).is_some(), "the player in its own world");
    let (distance, despawned) = s.in_world("minecraft:the_nether", |s| {
        let mut skeleton = s.new_mob(Kind::Skeleton, far, 0.0);
        (s.nearest_player_distance_sqr(far), s.check_despawn(&mut skeleton))
    });
    assert_eq!(distance, None, "the player measured from the Nether");
    assert!(!despawned, "skeleton despawned with no player in its world");
}

/// The monster darkness test reads its dimension type: the surface draws the brightness bound
/// (0 to 7) after the sky test, the Nether (bound 7) and the End (bound 15) draw nothing more.
#[test]
fn monster_darkness_follows_the_dimension_type() {
    let Some((mut s, _dir)) = crate::portal_tests::open_new_world("monster-darkness-by-dimension", 1) else { return };
    // Unloaded chunk: full sky light on the surface, none elsewhere; a seed whose first draw
    // passes the sky test on the surface.
    let seed = (0..).find(|&seed| JRand::new(seed).next_int_bound(32) >= 15).expect("seed");
    let p = [100_000, 64, 100_000];
    for (dim, draws_the_bound) in
        [("minecraft:overworld", true), ("minecraft:the_nether", false), ("minecraft:the_end", false)]
    {
        s.in_world(dim, |s| {
            s.mobs.rng = JRand::new(seed);
            let _ = s.monster_dark_enough(Kind::Zombie, p);
            let mut expected = JRand::new(seed);
            expected.next_int_bound(32);
            if draws_the_bound {
                expected.next_int_bound(8);
            }
            assert_eq!(s.mobs.rng.next_long(), expected.next_long(), "{dim}: draws of the darkness test");
        });
    }
}
