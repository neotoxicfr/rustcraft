//! The item a mob uses (drawn bow, loading crossbow, raised trident, lowered spear, drink): start,
//! tick and end of the use, with the use vibrations, and what a mob finishes eating or drinking.

use rc_proto::nbt::Nbt;

use super::mob::Mob;
use super::species::Kind;
use crate::items::component;
use crate::server::Server;

/// Source of the neutral creatures' sounds.
const NEUTRAL: i32 = 6;

impl Server {
    /// The mob starts using the item of `hand` (0 main, 1 off): nothing with an empty hand or
    /// while another use runs.
    pub(crate) fn mob_start_using(&mut self, m: &mut Mob, hand: usize) {
        if m.use_ticks >= 0 {
            return;
        }
        let Some(item) = m.equipment[hand].as_ref() else { return };
        m.use_item = self.life.items.id(&item.id).unwrap_or(-1);
        m.use_vibrations = self.use_vibrates(Some(item));
        m.use_off_hand = hand == 1;
        m.use_ticks = 0;
        m.pig.stabbed.clear();
        if m.use_vibrations {
            self.mob_game_event(m, "minecraft:item_interact_start");
        }
    }

    /// The use stops, finished or not. What vibrates is the item that was used: the hand may
    /// already hold another one.
    pub(crate) fn mob_stop_using(&mut self, m: &mut Mob) {
        m.pig.stabbed.clear();
        if m.use_ticks < 0 {
            return;
        }
        m.use_ticks = -1;
        if std::mem::take(&mut m.use_vibrations) {
            self.mob_game_event(m, "minecraft:item_interact_finish");
        }
    }

    /// One tick of the use in progress, before the AI step.
    pub(crate) fn mob_use_tick(&mut self, m: &mut Mob) {
        if m.use_ticks < 0 {
            return;
        }
        let hand = usize::from(m.use_off_hand);
        let held = m.equipment[hand].as_ref();
        if held.is_none_or(|s| self.life.items.id(&s.id).unwrap_or(-1) != m.use_item) {
            // The hand no longer holds what is being used.
            self.mob_stop_using(m);
            return;
        }
        // A drawn weapon keeps its own duration, whatever component a command gave it.
        let drawn = |id: &str| matches!(id, "minecraft:bow" | "minecraft:crossbow" | "minecraft:trident");
        let food = held.filter(|s| !drawn(&s.id));
        let consumable = food.and_then(|s| self.stack_consumable(s)).map(|c| (c.seconds, (c.seconds * 20.0) as i32));
        if let Some((seconds, duration)) = consumable
            && crate::vitals::consume_sound_due(seconds, duration - m.use_ticks)
        {
            self.mob_consume_sound(m, hand, 5);
        }
        if self.mob_kinetic(m, hand).is_some() {
            self.spear_use_tick(m);
        } else if m.equipment[hand].as_ref().is_some_and(|s| s.id == "minecraft:crossbow") {
            // Crossbow sounds and loading.
            self.crossbow_use_tick(m);
        }
        // A contact may have ended the use (thorns that kill the attacker).
        if m.use_ticks < 0 {
            return;
        }
        m.use_ticks += 1;
        if consumable.is_some_and(|(_, duration)| m.use_ticks == duration) {
            // An emptied stack gives off no vibration.
            m.use_vibrations &= m.equipment[hand].as_ref().is_some_and(|s| s.count > 1);
            self.mob_consume(m, hand);
            self.send_mob_equipment(m, &[hand]);
            self.mob_stop_using(m);
        }
    }

    /// Sound of the food or drink in `hand`, with the draws of its `particles` crumbs (none for a
    /// drink), from the mob's random. The wandering trader has its own drinking sounds.
    fn mob_consume_sound(&mut self, m: &mut Mob, hand: usize, particles: usize) {
        let Some(item) = m.equipment[hand].as_ref() else { return };
        let Some(rules) = self.stack_consumable(item) else { return };
        let (drink, crumbs) = (rules.is_drink(), if rules.particles { particles } else { 0 });
        let sound = match m.kind {
            Kind::WanderingTrader if item.id == "minecraft:milk_bucket" => {
                "minecraft:entity.wandering_trader.drink_milk".to_owned()
            }
            Kind::WanderingTrader => "minecraft:entity.wandering_trader.drink_potion".to_owned(),
            _ => rules.sound.clone(),
        };
        let eat_volume = if m.rng.next_bool() { 0.5 } else { 1.0 };
        let eat_pitch = 1.0 + 0.2 * (m.rng.next_float() - m.rng.next_float());
        let drink_pitch = m.rng.next_float() * 0.1 + 0.9;
        for _ in 0..crumbs * 4 {
            let _ = m.rng.next_float();
        }
        let (volume, pitch) = if drink { (0.5, drink_pitch) } else { (eat_volume, eat_pitch) };
        self.mob_sound(m, &sound, volume, pitch);
    }

    /// The mob finishes the food or drink it holds in `hand`: last sound, food sound, effects of
    /// the stack (potion, suspicious stew, ominous bottle, then the item's own), `eat` or `drink`
    /// event, one piece less; what the last piece leaves (a bowl, a bottle) takes its place through
    /// the equipment reaction. The caller sends the equipment.
    pub(crate) fn mob_consume(&mut self, m: &mut Mob, hand: usize) {
        let Some(stack) = m.equipment[hand].clone() else { return };
        let Some(rules) = self.stack_consumable(&stack) else { return };
        let (drink, sound) = (rules.is_drink(), rules.sound.clone());
        self.mob_consume_sound(m, hand, 16);
        if self.life.items.food(&stack).is_some() {
            let pitch = 1.0 + 0.4 * (m.rng.next_float() - m.rng.next_float());
            self.world_sound(&sound, NEUTRAL, m.pos(), 1.0, pitch);
        }
        for e in self.drunk_potion_effects(&stack) {
            match e.id.as_str() {
                "minecraft:instant_health" => self.mob_instant(m, false, e.amp, 1.0),
                "minecraft:instant_damage" => self.mob_instant(m, true, e.amp, 1.0),
                // Saturation does nothing to a creature.
                id if crate::lootfn::instantaneous(id) => {}
                _ => {
                    self.add_mob_effect(m, e);
                }
            }
        }
        for e in self.stew_and_omen_effects(&stack) {
            self.add_mob_effect(m, e);
        }
        if let Some(rules) = self.comp_json(&stack, "minecraft:consumable")
            && let Some(list) = rules["on_consume_effects"].as_array()
        {
            self.run_mob_consume_effects(m, list);
        }
        self.mob_game_event(m, if drink { "minecraft:drink" } else { "minecraft:eat" });
        if stack.count > 1 {
            // The game shrinks the stack in place and writes the same stack back: no reaction.
            m.equipment[hand] = Some(crate::player::Stack { count: stack.count - 1, ..stack });
            return;
        }
        m.equipment[hand] = None;
        if let Some(rest) = self.stack_use_remainder(&stack) {
            self.mob_set_item_slot(m, hand, Some(rest));
        }
    }

    /// Effects of the potion a stack holds, their durations scaled by the stack.
    pub(crate) fn drunk_potion_effects(&self, s: &crate::player::Stack) -> Vec<crate::effects::Inst> {
        if component(s, "minecraft:potion_contents").is_none() {
            return Vec::new();
        }
        crate::potions::stack_effects(s, self.duration_scale(s))
    }

    /// Effects of a suspicious stew, then of an ominous bottle.
    pub(crate) fn stew_and_omen_effects(&self, s: &crate::player::Stack) -> Vec<crate::effects::Inst> {
        use crate::effects::Inst;
        let mut out = Vec::new();
        if let Some(Nbt::List(stew)) = component(s, "minecraft:suspicious_stew_effects") {
            out.extend(stew.iter().filter_map(|e| {
                let duration = e.get("duration").and_then(Nbt::as_i64).unwrap_or(160);
                Some(Inst::new(e.get("id").and_then(Nbt::as_str)?, duration as i32, 0))
            }));
        }
        let omen = component(s, "minecraft:ominous_bottle_amplifier").and_then(Nbt::as_i64).or_else(|| {
            self.life.items.default_component(s, "minecraft:ominous_bottle_amplifier").and_then(|v| v.as_i64())
        });
        if let Some(amp) = omen {
            let mut e = Inst::new("minecraft:bad_omen", 120_000, amp as i32);
            e.visible = false;
            e.icon = true;
            out.push(e);
        }
        out
    }
}
