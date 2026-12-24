//! Patrol spawner: every 12,000 to 13,199 ticks, by day,
//! one chance in 5, far from a village, at 24-47 blocks from the player on each axis: a leader
//! (ominous banner, distant target) and ⌈effective difficulty⌉ more pillagers, offset by
//! ±4 blocks. Forbidden before 120,000 clock ticks (`early_game` timeline) and in
//! biomes that refuse it (mushroom).

use super::super::spawn::{Group, Reason};
use super::super::species::Kind;
use crate::server::Server;

impl Server {
    /// Spawner tick (world random), after that of the phantoms.
    pub(crate) fn patrol_spawner_tick(&mut self) {
        let spawn_enemies = self.level.difficulty_id() != 0 && self.rule("minecraft:spawn_monsters", true);
        if !spawn_enemies || !self.rule("minecraft:spawn_patrols", true) {
            return;
        }
        if self.dim.name != "minecraft:overworld" {
            return;
        }
        self.mobs.ill.patrol_next -= 1;
        if self.mobs.ill.patrol_next > 0 {
            return;
        }
        self.mobs.ill.patrol_next += 12000 + self.mobs.rng.next_int_bound(1200);
        if !self.bright_outside() {
            return;
        }
        if self.mobs.rng.next_int_bound(5) != 0 {
            return;
        }
        // Player drawn among those of the world (host, then guests entered): their position and mode.
        let players = self.world_players();
        let (mode, pos) = players[self.mobs.rng.next_int_bound(players.len() as i32) as usize];
        if mode == 3 {
            return;
        }
        let pp = super::super::mth::block_of(pos);
        if self.close_to_village(pp, 2) {
            return;
        }
        // Left operand first: the distance, then the sign.
        let ax = 24 + self.mobs.rng.next_int_bound(24);
        let x = ax * if self.mobs.rng.next_bool() { -1 } else { 1 };
        let az = 24 + self.mobs.rng.next_int_bound(24);
        let z = az * if self.mobs.rng.next_bool() { -1 } else { 1 };
        let mut p = [pp[0] + x, pp[1], pp[2] + z];
        if !self.chunks_loaded_box(p[0] - 10, p[2] - 10, p[0] + 10, p[2] + 10) {
            return;
        }
        if !self.can_patrol_spawn(p) {
            return;
        }
        let (eff, _) = self.local_difficulty(p);
        let size = eff.ceil() as i32 + 1;
        for i in 0..size {
            p[1] = self.surface_y(p[0], p[2], 5);
            if i == 0 {
                if !self.spawn_patrol_member(p, true) {
                    break;
                }
            } else {
                self.spawn_patrol_member(p, false);
            }
            p[0] += self.mobs.rng.next_int_bound(5) - self.mobs.rng.next_int_bound(5);
            p[2] += self.mobs.rng.next_int_bound(5) - self.mobs.rng.next_int_bound(5);
        }
    }

    /// Attribute `gameplay/can_pillager_patrol_spawn`: biome (false in mushroom) and
    /// `early_game` timeline of the Overworld (true from 120,000 clock ticks).
    pub(crate) fn can_patrol_spawn(&self, p: [i32; 3]) -> bool {
        let clock = self.clocks.iter().find(|(n, _)| n == "minecraft:overworld").map_or(self.time, |c| c.1);
        if clock < 120_000 {
            return false;
        }
        // An environment attribute: its default, then the dimension's layer, then the biome's
        // (read on the stored biome cell, without the block zoom).
        let key = "minecraft:gameplay/can_pillager_patrol_spawn";
        let dimension = self.dim_attribute(&self.dim.name, key).is_none_or(|v| bool_attribute_layer(&v, true));
        let biome = self.stored_biome_str(p);
        self.life
            .pack
            .get("worldgen/biome", biome.trim_start_matches("minecraft:"))
            .map_or(dimension, |b| bool_attribute_layer(&b["attributes"][key], dimension))
    }

    /// All chunks of the rectangle loaded.
    pub(crate) fn chunks_loaded_box(&self, x0: i32, z0: i32, x1: i32, z1: i32) -> bool {
        for cx in (x0 >> 4)..=(x1 >> 4) {
            for cz in (z0 >> 4)..=(z1 >> 4) {
                if !self.chunks.get(&(cx, cz)).is_some_and(Option::is_some) {
                    return false;
                }
            }
        }
        true
    }

    /// Free block, patroller rules (block light ≤ 8, monster rules
    /// without light), pillager created, leader designated, finalized.
    fn spawn_patrol_member(&mut self, p: [i32; 3], leader: bool) -> bool {
        if !self.valid_empty_spawn(p, Kind::Pillager) {
            return false;
        }
        if self.light(p).1 > 8 || !self.any_light_monster_rules(p) {
            return false;
        }
        let pos = [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])];
        let mut m = self.new_mob(Kind::Pillager, pos, 0.0);
        // Placed without a yaw: it keeps the small one it was built with.
        m.yaw = m.head_yaw;
        if leader {
            m.ill.patrol_leader = true;
            // The game picks the target BEFORE placing the mob, still at the origin (0, 0, 0):
            // the leader's distant target is within ±500 blocks of the world center, y = 0.
            let at = m.pos();
            m.set_pos([0.0; 3]);
            self.find_patrol_target(&mut m);
            m.set_pos(at);
        }
        let mut g = Group::default();
        self.finalize_spawn(&mut m, Reason::Patrol, &mut g);
        self.add_mob(m);
        true
    }

    /// Non-peaceful difficulty and valid block below.
    fn any_light_monster_rules(&self, p: [i32; 3]) -> bool {
        self.level.difficulty_id() != 0 && self.valid_spawn_on([p[0], p[1] - 1, p[2]], Kind::Pillager)
    }
}

/// One layer of a boolean environment attribute applied to the value of the layers below it:
/// absent, that value; a plain value replaces it; `{"modifier", "argument"}` combines the argument
/// with it (`override`, `and`, `nand`, `or`, `nor`, `xor`, `xnor`, the game's set for booleans).
pub(crate) fn bool_attribute_layer(entry: &serde_json::Value, below: bool) -> bool {
    if let Some(b) = entry.as_bool() {
        return b;
    }
    let (Some(modifier), Some(arg)) = (entry["modifier"].as_str(), entry["argument"].as_bool()) else { return below };
    match modifier {
        "override" => arg,
        "and" => arg && below,
        "nand" => !arg || !below,
        "or" => arg || below,
        "nor" => !arg && !below,
        "xor" => arg ^ below,
        "xnor" => arg == below,
        _ => below,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::bool_attribute_layer;

    const KEY: &str = "minecraft:gameplay/can_pillager_patrol_spawn";

    /// Each boolean modifier against both values below (truth tables written by hand).
    #[test]
    fn boolean_attribute_layers_follow_their_modifier() {
        let table = [
            ("override", [[false, false], [true, true]]),
            ("and", [[false, false], [false, true]]),
            ("nand", [[true, true], [true, false]]),
            ("or", [[false, true], [true, true]]),
            ("nor", [[true, false], [false, false]]),
            ("xor", [[false, true], [true, false]]),
            ("xnor", [[true, false], [false, true]]),
        ];
        // `want[argument][below]`.
        for (modifier, want) in table {
            for (arg, row) in [false, true].into_iter().zip(want) {
                for (below, expected) in [false, true].into_iter().zip(row) {
                    let entry = json!({"modifier": modifier, "argument": arg});
                    assert_eq!(bool_attribute_layer(&entry, below), expected, "{modifier} {arg} over {below}");
                }
            }
        }
        for below in [false, true] {
            assert!(!bool_attribute_layer(&json!(false), below) && bool_attribute_layer(&json!(true), below));
            assert_eq!(bool_attribute_layer(&serde_json::Value::Null, below), below, "absent: the value below");
        }
    }

    /// A biome of a fresh world past the early game: patrols allowed, then refused by the biome
    /// written as a plain `false` and as modifiers. Fails on the code before (only a plain value was
    /// read: `{"modifier":"override","argument":false}` let the patrol through).
    #[test]
    fn a_biome_refusing_patrols_through_a_modifier_refuses_them() {
        let Some((mut s, _dir)) = crate::portal_tests::open_new_world("patrol-modifier", 7) else { return };
        s.loaded = true;
        s.teleport = None;
        s.load_now(&[s.chunk_pos()]);
        match s.clocks.iter_mut().find(|(n, _)| n == "minecraft:overworld") {
            Some(c) => c.1 = 200_000,
            None => s.clocks.push(("minecraft:overworld".into(), 200_000)),
        }
        let p = super::super::super::mth::block_of(s.pos);
        let biome = s.stored_biome_str(p).trim_start_matches("minecraft:").to_owned();
        assert!(s.can_patrol_spawn(p), "{biome}: patrols allowed past the early game");
        let mut def = (*s.life.pack.get("worldgen/biome", &biome).expect("biome file")).clone();
        let cases = [
            (json!(false), false),
            (json!({"modifier": "override", "argument": false}), false),
            (json!({"modifier": "and", "argument": false}), false),
            (json!({"modifier": "xor", "argument": true}), false),
            (json!({"modifier": "or", "argument": false}), true),
        ];
        for (entry, allowed) in cases {
            def["attributes"][KEY] = entry.clone();
            s.life.pack.insert_test_file(&format!("worldgen/biome/{biome}"), &def.to_string());
            assert_eq!(s.can_patrol_spawn(p), allowed, "{biome} with {entry}");
        }
    }
}
