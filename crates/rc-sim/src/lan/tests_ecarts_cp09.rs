//! A guest of the local network under a falling block and on its death screen: like the host.

use rc_client::Event;
use rc_text::{Arg, Content};

use super::tests_g3f05::{FLOOR, drain, feet, guest_ready, host_ready, join, open, publish, server_tick};
use crate::input::Input;

/// An anvil falls on the guest: hurt, and its death told to everyone with the name of the block. In
/// creative mode it takes nothing, nor does the host standing away. Before: only the installed
/// player was looked at.
#[test]
fn a_block_falls_on_a_guest() {
    let mut t = open("cp09-anvil-guest");
    publish(&mut t, false);
    let _g = join(&mut t, "Guest", 2);
    for (mode, killed) in [(1, false), (0, true)] {
        host_ready(&mut t, feet([-3, FLOOR + 1, 0]));
        guest_ready(&mut t, feet([3, FLOOR + 1, 0]));
        let c = t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap();
        (c.game_mode, c.vit.health) = (mode, 1.0);
        let anvil = "{Time:1,BlockState:{Name:\"minecraft:anvil\"},HurtEntities:1b,FallHurtAmount:2f,FallHurtMax:40}";
        let src = t.s.server_source();
        assert!(t.s.perform(src, &format!("summon falling_block 3.5 {} 0.5 {anvil}", FLOOR + 6)).0);
        drain(&t);
        for _ in 0..30 {
            server_tick(&mut t);
        }
        let c = t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap();
        assert_eq!(c.vit.dead, killed, "game mode {mode}");
        assert_eq!(t.s.life.vit.health, 20.0, "the host, away");
        let named = drain(&t).iter().any(|e| {
            let Event::Chat { component, .. } = e else { return false };
            let Content::Translate { key, with, .. } = &component.content else { return false };
            let falling = |a: &Arg| {
                let Arg::Component(c) = a else { return false };
                matches!(&c.content, Content::Translate { key, .. } if **key == *"entity.minecraft.falling_block_type")
            };
            **key == *"death.attack.anvil" && with.len() == 2 && falling(&with[1])
        });
        assert_eq!(named, killed, "told with the name of the block");
    }
}

/// A guest killed in the air stays there for the server and the other players, whatever its client
/// goes on sending. Before: they saw its body fall.
#[test]
fn a_dead_guest_stays_where_it_died() {
    let mut t = open("cp09-dead-guest");
    publish(&mut t, false);
    let _g = join(&mut t, "Guest", 2);
    guest_ready(&mut t, feet([3, FLOOR + 9, 0]));
    t.s.as_guest(0, |s| {
        assert!(s.hurt("minecraft:generic_kill", 1000.0) && s.life.vit.dead, "setup: killed");
        let dead = (s.pos, s.yaw, s.pitch, s.on_ground);
        let below = Some([s.pos[0], s.pos[1] - 1.0, s.pos[2]]);
        s.handle(Input::Move { pos: below, rot: Some((90.0, 45.0)), on_ground: !s.on_ground, horizontal_collision: false });
        assert_eq!((s.pos, s.yaw, s.pitch, s.on_ground), dead);
    });
}
