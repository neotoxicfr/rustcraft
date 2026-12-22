//! Polar bear (§ 4.3): neutral (anger 20 to 39 s), rears up before striking, defends its
//! cubs, different panic for the cub.

use super::super::goals::surface_goals::SGoal;
use super::super::goals::{Goal, Melee, TBase, Who};
use super::super::mob::Mob;
use super::super::persistent_anger;
use crate::server::Server;

pub fn register(m: &mut Mob) {
    let g = &mut m.goals;
    g.add(0, Goal::Float);
    g.add(1, super::melee(1.25, true, Melee::PolarBear));
    g.add(1, super::panic(2.0, "minecraft:panic_causes"));
    g.add(4, super::follow_parent(1.25));
    g.add(5, Goal::Stroll { speed: 1.0, interval: 120, prob: None, wanted: [0.0; 3] });
    g.add(6, super::look_player(6.0));
    g.add(7, super::look_around());
    let t = &mut m.targets;
    t.add(1, Goal::Surf(SGoal::PolarHurtBy { base: TBase::new(true, false), stamp: 0 }));
    t.add(2, Goal::Surf(SGoal::PolarAttackPlayers { base: TBase::new(true, true), target: None }));
    t.add(
        3,
        Goal::Nearest {
            base: TBase::new(true, false),
            who: Who::Player,
            interval: super::super::mth::reduced(10),
            target: None,
            angry_only: true,
            non_tame: false,
        },
    );
    // Adults only (`super::may_hunt`): a cub never picks a fox.
    t.add(4, super::nearest(Who::Fox, true, 10));
    t.add(5, Goal::ResetAnger { stamp: 0, alert: false });
}

/// Warning sound (at least 40 ticks between two).
pub fn warning(s: &mut Server, m: &mut Mob) {
    if m.surf.warning <= 0 {
        s.make_sound(m, "minecraft:entity.polar_bear.warning");
        m.surf.warning = 40;
    }
}

/// End of `tick`: warning sound delay, persistent anger (at a player or a mob).
pub fn post_tick(s: &mut Server, m: &mut Mob) {
    if m.removed {
        return;
    }
    if m.surf.warning > 0 {
        m.surf.warning -= 1;
    }
    persistent_anger::update(s, m);
}
