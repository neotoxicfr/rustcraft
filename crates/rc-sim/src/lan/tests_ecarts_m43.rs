//! A player hurt by another one is the victim named to the criterion `player_hurt_entity`, whatever
//! hurt it: a blow, a stab or an explosion.

use super::tests_g3f05::{FLOOR, G, T, feet, guest_ready, host_ready, host_stab, join, open, publish};
use crate::mobs::mob::Ent;
use crate::player::Stack;

fn host_and_guest(tag: &str) -> (T, G, i32) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, feet([0, FLOOR + 1, 0]));
    guest_ready(&mut t, feet([0, FLOOR + 1, 3]));
    let id = guest(&mut t).player_id;
    (t, g, id)
}

fn guest(t: &mut T) -> &mut super::ctx::PlayerCtx {
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap()
}

/// A host who has not yet hurt a player, then `blow`: true if the criterion, whose `entity` must be
/// a player, saw it.
fn seen(t: &mut T, how: &str, blow: impl FnOnce(&mut T)) -> bool {
    let id = format!("t:{how}");
    let mut raw = std::collections::BTreeMap::new();
    raw.insert(
        id.clone(),
        serde_json::json!({"criteria": {"hit": {"trigger": "minecraft:player_hurt_entity",
            "conditions": {"entity": {"minecraft:entity_type": "minecraft:player"}}}}}),
    );
    t.s.prog.reload(std::sync::Arc::new(crate::progress::Tree::build(raw)));
    let c = guest(t);
    (c.vit.health, c.vit.cooldown) = (20.0, 0);
    blow(t);
    assert!(guest(t).vit.health < 20.0, "setup: the guest is unhurt");
    t.s.prog.tree.index.get(&id).is_some_and(|&i| t.s.prog.done(i))
}

/// Fails on the code before (no victim given: a condition on the entity hurt never passed).
#[test]
fn player_hurt_entity_names_the_player_hurt() {
    let (mut t, _g, id) = host_and_guest("m43-player-hurt-entity");
    (t.s.yaw, t.s.pitch) = (0.0, 0.0);
    let blow = seen(&mut t, "blow", |t| {
        t.s.mobs.attack_ticker = 100;
        t.s.player_attack(id);
    });
    assert!(blow, "blow");
    let stab = seen(&mut t, "stab", |t| {
        let slot = 36 + t.s.held as usize;
        t.s.slots[slot] = Some(Stack { id: "minecraft:iron_spear".into(), count: 1, components: None });
        t.s.equipment_tick();
        host_stab(t);
    });
    assert!(stab, "stab");
    let explosion = seen(&mut t, "explosion", |t| {
        let center = [0.5, f64::from(FLOOR) + 1.5, 5.5];
        t.s.explode_core(None, Some(Ent::Player), None, center, 2.0, false, "minecraft:player_explosion");
    });
    assert!(explosion, "explosion");
}
