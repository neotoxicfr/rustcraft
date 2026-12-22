//! Crumbs of the item a living entity eats: the server sends the use and nothing else, each client
//! counts it and draws the crumbs in front of the mouth (without the sound, which comes from the
//! server). The local player has its own count (`interact.rs`), with the same rules.

use rc_proto_v777::item::ItemStack;

use crate::entities::{Entity, Kind as Class};
use crate::entity_events::rot_xy;
use crate::item_use::ItemView;
use crate::particles::{ItemLook, Kind as PKind, Options as POptions};

/// Item another living entity is using, as this client counts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CountedUse {
    /// `None`: use lost (other item in the hand, or hand empty when the use was learnt) until the
    /// entity stops and starts again.
    item: Option<i32>,
    /// Ticks left; goes below zero while the server does not end the use.
    remaining: i32,
}

/// Whether a use tick sends crumbs out: past the first 21.875 % of the use, every 4 ticks.
pub(crate) fn emits_crumbs(duration: i32, remaining: i32) -> bool {
    duration - remaining > (duration as f32 * 0.21875) as i32 && remaining % 4 == 0
}

/// Birth (from the eyes) and velocity of one crumb, in front of a mouth looking at `pitch`, `yaw`;
/// `r` draws in [0, 1).
pub(crate) fn crumb(mut r: impl FnMut() -> f64, pitch: f32, yaw: f32) -> ([f64; 3], [f64; 3]) {
    let d = rot_xy([(r() - 0.5) * 0.1, r() * 0.1 + 0.1, 0.0], pitch, yaw);
    let y = -r() * 0.6 - 0.3;
    let p = rot_xy([(r() - 0.5) * 0.3, y, 0.6], pitch, yaw);
    (p, [d[0], d[1] + 0.05, d[2]])
}

fn using(e: &Entity) -> bool {
    e.class != Class::Other && e.meta_byte(8) & 1 != 0
}

/// One use tick of `e`: the stack to crumble when this tick sends crumbs out. `eaten` gives the
/// duration of a consumable and whether it has crumbs.
fn use_tick(e: &mut Entity, eaten: impl Fn(&ItemStack) -> Option<(i32, bool)>) -> Option<&ItemStack> {
    if !using(e) {
        e.counted_use = None;
        return None;
    }
    // An entity seen for the first time already eating: its use arrives before what it holds.
    let seen_before = e.age > 1;
    let held = e.equipment[usize::from(e.meta_byte(8) & 2 != 0)].as_ref();
    let used = e.counted_use.get_or_insert_with(|| {
        let start = held.filter(|_| seen_before);
        CountedUse {
            item: start.map(|s| s.item),
            remaining: start.and_then(&eaten).map_or(0, |(duration, _)| duration),
        }
    });
    let Some(stack) = held.filter(|s| Some(s.item) == used.item) else {
        used.item = None;
        return None;
    };
    let remaining = used.remaining;
    used.remaining -= 1;
    let (duration, crumbs) = eaten(stack)?;
    (crumbs && emits_crumbs(duration, remaining)).then_some(stack)
}

impl crate::App {
    /// Crumbs of the other entities eating, for one client tick (`runs`: the world is not frozen;
    /// players and what carries them tick all the same).
    pub(crate) fn tick_crumbs(&mut self, runs: bool) {
        let ents = &self.entities;
        let eaters: Vec<i32> = ents
            .map
            .iter()
            .filter(|(_, e)| using(e) || e.counted_use.is_some())
            .filter(|(_, e)| runs || crate::ticking::carries_player(ents, e, 0))
            .map(|(&id, _)| id)
            .collect();
        let look = ItemLook::new(&self.renderer, &self.data, &self.component_ids);
        let eaten = |s: &ItemStack| {
            let c = ItemView::new(s, &self.data, &self.act.ids).consumable()?;
            Some(((c.seconds * 20.0) as i32, c.particles))
        };
        for id in eaters {
            let Some(e) = self.entities.map.get_mut(&id) else { continue };
            // The use ticks before the movement: place and look of the previous tick.
            let eye = [e.pos_o[0], e.pos_o[1] + f64::from(e.size(&self.entities.dims).eye), e.pos_o[2]];
            let (pitch, yaw) = (e.pitch_o, e.yaw_o);
            let Some(stack) = use_tick(e, eaten) else { continue };
            let o = POptions { item: self.particles.item_sprites(stack, &look), ..POptions::default() };
            for _ in 0..5 {
                let (p, v) = crumb(|| f64::from(self.world_random.f()), pitch, yaw);
                self.particles.spawn(PKind::Item, &o, [eye[0] + p[0], eye[1] + p[1], eye[2] + p[2]], v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::Entities;
    use rc_client::EntityEvent;
    use rc_proto_v777::entity::{AddEntity, Meta};

    fn stack(item: i32) -> ItemStack {
        ItemStack { item, count: 1, added: Vec::new(), removed: Vec::new() }
    }

    /// Bread takes 32 ticks: crumbs at 24, 20, 16, 12, 8, 4 ticks left, then as long as the server
    /// lets the use go on. Nothing before, nor for a consumable without crumbs.
    #[test]
    fn crumbs_come_every_four_ticks_past_the_first_ones() {
        let left: Vec<i32> = (-5..=32).rev().filter(|&r| emits_crumbs(32, r)).collect();
        assert_eq!(left, [24, 20, 16, 12, 8, 4, 0, -4]);
    }

    /// Mouth 0.6 in front of the eyes, below them: looking west (yaw 90), the crumbs are at −x.
    #[test]
    fn crumbs_are_born_in_front_of_the_mouth() {
        let (p, v) = crumb(|| 0.5, 0.0, 90.0);
        assert!((p[0] + 0.6).abs() < 1e-6 && (p[1] + 0.6).abs() < 1e-6 && p[2].abs() < 1e-6, "{p:?}");
        assert!((v[1] - 0.2).abs() < 1e-6 && v[0].abs() < 1e-6 && v[2].abs() < 1e-6, "{v:?}");
    }

    /// Another entity eats: its use, learnt with the living flags, is counted tick by tick; another
    /// item in the hand loses it until the entity starts again, and an entity met already eating
    /// has none.
    #[test]
    fn uses_of_other_entities_are_counted() {
        let mut ents = Entities {
            type_names: vec!["minecraft:zombie".into()],
            dims: vec![[0.6, 1.95, 1.74, 0.6]],
            ..Default::default()
        };
        let add = AddEntity {
            id: 7,
            uuid: 7,
            kind: 0,
            pos: [0.0, 64.0, 0.0],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        };
        ents.apply(EntityEvent::Add(Box::new(add)));
        let e = ents.map.get_mut(&7).expect("the zombie");
        e.equipment[0] = Some(stack(5));
        let bread = |s: &ItemStack| (s.item == 5).then_some((32, true));
        // Ticks that send crumbs, among the `ticks` next ones.
        let run = |e: &mut Entity, ticks: usize| -> Vec<usize> {
            (0..ticks).filter(|_| use_tick(e, bread).is_some()).collect()
        };
        let none: [usize; 0] = [];
        e.age = 1;
        e.meta.insert(8, Meta::Byte(1));
        assert_eq!(run(e, 40), none, "met already eating");
        e.meta.insert(8, Meta::Byte(0));
        assert_eq!(run(e, 1), none);
        e.age = 50;
        e.meta.insert(8, Meta::Byte(1));
        assert_eq!(run(e, 31), [8, 12, 16, 20, 24, 28]);
        // Another item, then the bread again without a new start: nothing more.
        e.equipment[0] = Some(stack(6));
        assert_eq!(run(e, 1), none);
        e.equipment[0] = Some(stack(5));
        assert_eq!(run(e, 40), none);
        // From the off hand.
        e.meta.insert(8, Meta::Byte(0));
        assert_eq!(run(e, 1), none);
        e.equipment[1] = Some(stack(5));
        e.equipment[0] = None;
        e.meta.insert(8, Meta::Byte(3));
        assert_eq!(run(e, 13), [8, 12]);
    }
}
