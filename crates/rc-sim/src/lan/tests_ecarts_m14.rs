//! A player's arm swing as the others see it: left clicks, uses on a block or in the air, items
//! thrown; and when the player's own client is told of it.

use rc_client::{EntityEvent, Event};
use rc_proto::varint::{read_varint, write_varint};
use rc_proto::{BlockPos, Encode};

use super::tests_g3f05::{FLOOR, G, T, body, drain, guest_packets, id_of, ids, join, open, publish};
use crate::effects::Inst;
use crate::mobs::species::Kind;
use crate::player::Stack;

fn stack(id: &str, count: i32) -> Stack {
    Stack { id: id.into(), count, components: None }
}

/// A host in survival and a guest two blocks away who sees them.
fn watched(tag: &str) -> (T, G) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    let c = t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap();
    (c.loaded, c.teleport, c.game_mode) = (true, None, 0);
    for _ in 0..3 {
        t.s.lan_tick();
    }
    seen(&t, &g);
    (t, g)
}

/// The host's swings since the last read: (hand, animation, ticks) shown to the guest, and those
/// sent to the host's own client.
fn seen(t: &T, g: &G) -> (Vec<[i32; 3]>, usize) {
    let host = t.s.player_id;
    let to_guest = guest_packets(g)
        .iter()
        .filter(|p| id_of(p) == ids(t).swing_animation)
        .filter_map(|p| {
            let mut r = rc_proto::Reader::new(body(p));
            let [id, hand, kind, ticks] = [(); 4].map(|()| read_varint(&mut r).unwrap_or(-1));
            (id == host).then_some([hand, kind, ticks])
        })
        .collect();
    let to_self = drain(t)
        .iter()
        .filter(|e| matches!(e, Event::Entity(EntityEvent::Swing { id, .. }) if *id == host))
        .count();
    (to_guest, to_self)
}

fn punch(t: &mut T) {
    let mut pkt = Vec::new();
    write_varint(&mut pkt, ids(t).punch);
    t.s.dispatch_packet(&pkt);
}

/// The host clicks the top of block `at` with the main hand holding `item`, its arm at rest.
fn click_block(t: &mut T, at: [i32; 3], item: Option<Stack>) {
    let slot = t.s.hand_slot(0);
    t.s.slots[slot] = item;
    t.s.mobs.arm = None;
    let mut pkt = Vec::new();
    write_varint(&mut pkt, ids(t).use_item_on);
    write_varint(&mut pkt, 0);
    BlockPos { x: at[0], y: at[1], z: at[2] }.encode(&mut pkt);
    write_varint(&mut pkt, 1);
    [0.5f32, 1.0, 0.5].iter().for_each(|v| v.encode(&mut pkt));
    pkt.extend([0, 0]);
    write_varint(&mut pkt, 1);
    t.s.dispatch_packet(&pkt);
}

/// The host uses `item` of hand `hand` in the air, its arm at rest.
fn use_in_the_air(t: &mut T, hand: i32, item: Stack) {
    let slot = t.s.hand_slot(hand);
    t.s.slots[slot] = Some(item);
    t.s.mobs.arm = None;
    let mut pkt = Vec::new();
    write_varint(&mut pkt, ids(t).use_item);
    write_varint(&mut pkt, hand);
    write_varint(&mut pkt, 1);
    [0.0f32, 0.0].iter().for_each(|v| v.encode(&mut pkt));
    t.s.dispatch_packet(&pkt);
}

/// Mining sends one left click per tick: the others see a swing only when the arm is free again,
/// past half of its 6 ticks; Haste shortens the wait, Mining Fatigue lengthens it. The player's own
/// client is never told, and each click restarts the attack charge. Fails on the code before (no
/// swing at all).
#[test]
fn others_see_the_arm_of_a_left_click() {
    let (mut t, g) = watched("arm-punch");
    let slot = t.s.hand_slot(0);
    t.s.slots[slot] = None;
    // Ticks on which a click per tick shows a swing, over ten ticks.
    let shown = |t: &mut T| -> Vec<usize> {
        t.s.mobs.arm = None;
        let mut on = Vec::new();
        for tick in 0..10 {
            t.s.mobs.attack_ticker = 50;
            punch(t);
            assert_eq!(t.s.mobs.attack_ticker, 0, "charge kept by the click of tick {tick}");
            let (to_guest, to_self) = seen(t, &g);
            assert_eq!(to_self, 0, "own swing sent back at tick {tick}");
            assert!(to_guest.iter().all(|s| *s == [0, 1, 6]), "{to_guest:?}");
            on.extend(std::iter::repeat_n(tick, to_guest.len()));
            t.s.arm_swing_tick();
        }
        on
    };
    assert_eq!(shown(&mut t), [0, 4, 8], "bare arm");
    t.s.add_effect(Inst::new("minecraft:mining_fatigue", 600, 0));
    assert_eq!(shown(&mut t), [0, 5], "mining fatigue");
    t.s.add_effect(Inst::new("minecraft:haste", 600, 1));
    assert_eq!(shown(&mut t), [0, 3, 6, 9], "haste");
}

/// A right click that worked on a block shows its swing twice (the game tries it twice over), only
/// to the others when the player's client foresaw it, to the player too when it could not; a click
/// that failed or changed nothing shows none. Fails on the code before (no swing at all).
#[test]
fn others_see_the_arm_of_a_use_on_a_block() {
    let (mut t, g) = watched("arm-block");
    let at = [2, FLOOR + 1, 0];
    let below = [2, FLOOR, 0];
    let twice = vec![[0, 1, 6]; 2];
    let nothing: Vec<[i32; 3]> = Vec::new();
    /// Block clicked, item in hand, swings shown to the guest, swings sent to the host.
    type Case<'a> = (Option<&'a str>, Option<&'a str>, &'a Vec<[i32; 3]>, usize);
    let cases: [Case; 14] = [
        (None, Some("minecraft:stone"), &twice, 0),
        (None, None, &nothing, 0),
        (None, Some("minecraft:stick"), &nothing, 0),
        (Some("minecraft:lever[face=floor]"), None, &twice, 0),
        (Some("minecraft:stone_button[face=floor]"), None, &twice, 0),
        (Some("minecraft:stone_button[face=floor,powered=true]"), None, &nothing, 0),
        (Some("minecraft:crafting_table"), Some("minecraft:stick"), &twice, 0),
        (Some("minecraft:campfire"), Some("minecraft:beef"), &twice, 2),
        (Some("minecraft:sweet_berry_bush[age=0]"), Some("minecraft:bone_meal"), &twice, 2),
        (Some("minecraft:flower_pot"), None, &nothing, 0),
        (Some("minecraft:flower_pot"), Some("minecraft:poppy"), &twice, 0),
        (Some("minecraft:respawn_anchor[charges=1]"), None, &twice, 2),
        (None, Some("minecraft:pig_spawn_egg"), &twice, 0),
        // Emptied by the use in the air that follows the click.
        (None, Some("minecraft:sulfur_cube_bucket"), &nothing, 0),
    ];
    for (block, item, to_guest, to_self) in cases {
        let (x, y, z) = (at[0], at[1], at[2]);
        let src = t.s.server_source();
        let _ = t.s.perform(src.clone(), &format!("setblock {x} {y} {z} minecraft:air"));
        if let Some(block) = block {
            assert!(t.s.perform(src, &format!("setblock {x} {y} {z} {block}")).0, "{block}");
        }
        // The anchor of a case before killed the host, whose clicks no longer counted.
        (t.s.life.vit.dead, t.s.life.vit.health) = (false, 20.0);
        seen(&t, &g);
        click_block(&mut t, if block.is_some() { at } else { below }, item.map(|i| stack(i, 4)));
        assert_eq!(seen(&t, &g), (to_guest.clone(), to_self), "{item:?} on {block:?}");
        t.s.close_menu(true);
    }
}

/// Uses in the air: one that works at once shows one swing of the hand used; one that lasts (food,
/// a bow drawn) or does nothing shows none. Fails on the code before (no swing at all).
#[test]
fn others_see_the_arm_of_a_use_in_the_air() {
    let (mut t, g) = watched("arm-air");
    t.s.life.vit.food = 5;
    let slot = t.s.hand_slot(1);
    t.s.slots[slot] = Some(stack("minecraft:arrow", 4));
    for (item, hand, shown) in [
        ("minecraft:snowball", 0, 1),
        ("minecraft:bow", 0, 0),
        ("minecraft:bread", 0, 0),
        ("minecraft:stick", 0, 0),
        ("minecraft:iron_helmet", 0, 1),
        ("minecraft:written_book", 0, 1),
        ("minecraft:egg", 1, 1),
    ] {
        t.s.life.vit.using = None;
        use_in_the_air(&mut t, hand, stack(item, 1));
        assert_eq!(seen(&t, &g), (vec![[hand, 1, 6]; shown], 0), "{item}");
    }
}

/// An item thrown (drop key) swings the main arm for the others and restarts the attack charge;
/// what a closing menu throws back at the player's feet swings it for the player too. `/give` with
/// a full inventory swings nothing. Fails on the code before (no swing at all).
#[test]
fn others_see_the_arm_that_throws_an_item() {
    let (mut t, g) = watched("arm-throw");
    let slot = t.s.hand_slot(0);
    t.s.slots[slot] = Some(stack("minecraft:iron_sword", 1));
    t.s.mobs.attack_ticker = 50;
    t.s.on_hand_action(4);
    assert_eq!(t.s.mobs.attack_ticker, 0, "charge kept");
    assert_eq!(seen(&t, &g), (vec![[0, 1, 6]], 0), "drop key");
    for s in 5..46 {
        t.s.slots[s] = Some(stack("minecraft:iron_sword", 1));
    }
    t.s.mobs.arm = None;
    t.s.life.inv_menu.carried = Some(stack("minecraft:dirt", 3));
    t.s.close_menu(false);
    assert_eq!(seen(&t, &g), (vec![[0, 1, 6]], 1), "menu closed with an item on the cursor");
    t.s.mobs.arm = None;
    let mut src = t.s.player_source();
    src.level = 4;
    assert!(t.s.perform(src, "give @s minecraft:dirt").0);
    assert_eq!(seen(&t, &g), (vec![], 0), "give");
}

/// A stab restarts the attack charge even when a swing keeps the arm busy: the blow lands, the
/// others are shown no second swing, and the next stab has to wait. Fails on the code before (charge
/// kept: stabs in a row at full strength).
#[test]
fn a_stab_restarts_the_charge_with_a_busy_arm() {
    let (mut t, g) = watched("arm-stab");
    let slot = t.s.hand_slot(0);
    t.s.slots[slot] = Some(stack("minecraft:iron_spear", 1));
    t.s.equipment_tick();
    for busy in [false, true] {
        t.s.mobs.arm = None;
        if busy {
            assert!(t.s.swing_arm(0, [1, 6], false), "setup: a swing starts");
            t.s.arm_swing_tick();
            seen(&t, &g);
        }
        t.s.mobs.attack_ticker = 100;
        t.s.player_stab();
        assert_eq!(t.s.mobs.attack_ticker, 0, "charge kept, arm busy: {busy}");
        assert_eq!(seen(&t, &g).0.len(), usize::from(!busy), "swings shown, arm busy: {busy}");
    }
}

/// `/swing` moves a player's arm by the arm's own rule: shown to the player and to the others, then
/// refused until the arm is free again. Fails on the code before (always sent, the arm left free).
#[test]
fn the_swing_command_waits_for_a_busy_arm() {
    let (mut t, g) = watched("arm-command");
    let src = t.s.server_source();
    let mut shown = Vec::new();
    for _ in 0..7 {
        assert!(t.s.perform(src.clone(), "swing @a[limit=1,sort=arbitrary] offhand stab 10").0, "command refused");
        shown.push(seen(&t, &g));
        t.s.arm_swing_tick();
    }
    let (one, none) = ((vec![[1, 2, 10]], 1), (vec![], 0));
    assert_eq!(shown, [one.clone(), none.clone(), none.clone(), none.clone(), none.clone(), none, one]);
}

/// A hit on another player reaches as far as the player's own reach allows, plus three blocks. Fails
/// on the code before (six blocks whatever the reach).
#[test]
fn a_hit_on_a_player_follows_the_reach() {
    let (mut t, _guest) = watched("m14-player-reach");
    let mut host = t.s.player_source();
    host.level = 4;
    for (reach, away, lands) in [(3, 5.0, true), (3, 9.0, false), (10, 9.0, true), (1, 5.0, false)] {
        let command = format!("attribute @s minecraft:entity_interaction_range base set {reach}");
        assert!(t.s.perform(host.clone(), &command).0, "{command}");
        let [x, y, z] = t.s.pos;
        let guest = t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap();
        (guest.pos, guest.vit.health, guest.vit.cooldown) = ([x, y, z + away], 20.0, 0);
        let guest_id = guest.player_id;
        t.s.mobs.attack_ticker = 100;
        let mut pkt = Vec::new();
        write_varint(&mut pkt, ids(&t).attack);
        write_varint(&mut pkt, guest_id);
        t.s.dispatch_packet(&pkt);
        let health = t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap().vit.health;
        assert_eq!(health < 20.0, lands, "reach {reach}, guest {away} blocks away");
    }
}

/// A guest feeds two cows: the birth counts for the guest, not for the host whose world it is.
/// Fails on the code before (counted for the host).
#[test]
fn a_birth_counts_for_the_guest_who_fed_the_animals() {
    let (mut t, _g) = watched("love-cause");
    let cow = |t: &mut T, x: f64| {
        let m = t.s.new_mob(Kind::Cow, [x, f64::from(FLOOR + 1), 2.5], 0.0);
        let id = m.id;
        t.s.add_mob(m);
        id
    };
    let (first, second) = (cow(&mut t, 1.5), cow(&mut t, 2.5));
    t.s.as_player(Some(0), |s| {
        for id in [first, second] {
            let slot = s.hand_slot(0);
            s.slots[slot] = Some(stack("minecraft:wheat", 1));
            assert!(s.player_interact(id, 0), "setup: cow fed");
        }
    });
    let i = t.s.mob_index(first).expect("cow");
    let mut parent = t.s.mobs.list.take(i).expect("cow");
    t.s.breed(&mut parent, second);
    t.s.mobs.list.put(i, parent);
    let bred = |s: &mut crate::server::Server| s.prog.stats.get("minecraft:custom", "minecraft:animals_bred");
    assert_eq!((bred(&mut t.s), t.s.as_player(Some(0), bred)), (0, 1), "births of the host and of the guest");
}
