//! Sounds the acting player's own client plays (landing on honey or powder snow, axe, wax,
//! clicks on mobs, eating): the server sends them to the other LAN players only.

use rc_client::Event;

use super::tests_g3f05::{
    G, T, body, drain, feet, guest_packets, guest_ready, hold_one, host_ready, host_sound_ids, id_of, ids, join, open,
    publish, server_tick, sound_id, sounds_in,
};
use crate::mobs::mob::Mob;
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::server::Server;

const FLOOR: i32 = 199;

/// Host 5 blocks from a guest who acts, block `block` set at each cell given, nothing pending.
fn host_beside_acting_guest(tag: &str, blocks: &[([i32; 3], &str)]) -> (T, G) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, feet([0, FLOOR + 1, -2]));
    guest_ready(&mut t, feet([0, FLOOR + 1, 3]));
    for &(p, block) in blocks {
        let s = t.s.default_state(block);
        t.s.set_block(p, s, 2);
    }
    let _ = guest_packets(&g);
    drain(&t);
    (t, g)
}

/// Sounds the guest was sent, at a place or attached to an entity (registry ids).
fn guest_sound_ids(t: &T, g: &G) -> Vec<i32> {
    let ids = ids(t);
    let sounds = guest_packets(g).into_iter().filter(|p| [ids.sound, ids.sound_entity].contains(&id_of(p)));
    sounds.map(|p| rc_proto::varint::read_varint(&mut rc_proto::Reader::new(body(&p))).unwrap() - 1).collect()
}

/// The guest's own client plays sound `name`: the host hears it once, the guest gets nothing.
fn heard_by_the_host_only(t: &T, g: &G, name: &str) {
    assert!(guest_sound_ids(t, g).is_empty(), "{name}: sent back to the guest");
    assert_eq!(host_sound_ids(t), [sound_id(t, name)], "{name}: host near the guest");
}

/// The guest lands on `block` after 5 blocks: its landing sound is the guest's own client's, so
/// the host only hears `heard`. Before, nobody else heard it.
fn landing_sound_reaches_the_host_only(tag: &str, block: &str, heard: &str) {
    let (mut t, g) = host_beside_acting_guest(tag, &[([0, FLOOR, 3], block)]);
    t.s.as_guest(0, |sv| {
        sv.life.vit.fall = 5.0;
        sv.on_ground = true;
        let at = feet([0, FLOOR + 1, 3]);
        sv.pos = at;
        sv.after_move([at[0], at[1] + 0.1, at[2]], false);
    });
    heard_by_the_host_only(&t, &g, heard);
}

#[test]
fn honey_landing_sound_reaches_the_other_players() {
    landing_sound_reaches_the_host_only("land-honey", "minecraft:honey_block", "minecraft:block.honey_block.slide");
}

#[test]
fn powder_snow_fall_sound_reaches_the_other_players() {
    landing_sound_reaches_the_host_only("land-snow", "minecraft:powder_snow", "minecraft:entity.player.small_fall");
}

/// A mob's bucket emptied: its sound is played by the client of the player who empties it, the
/// others get it from the server.
#[test]
fn mob_bucket_sounds_reach_the_other_players() {
    let buckets = [
        ("minecraft:cod_bucket", "minecraft:item.bucket.empty_fish"),
        ("minecraft:axolotl_bucket", "minecraft:item.bucket.empty_axolotl"),
        ("minecraft:sulfur_cube_bucket", "minecraft:item.bucket.empty_sulfur_cube"),
    ];
    let (mut t, g) = host_beside_acting_guest("mobbucket", &[]);
    for (item, name) in buckets {
        t.s.as_guest(0, |sv| {
            sv.slots[36] = Some(Stack { id: item.into(), count: 1, components: None });
            let poured = match item {
                "minecraft:sulfur_cube_bucket" => sv.sulfur_bucket_use(36, [1, FLOOR, 3], 1),
                _ => sv.fish_bucket_use(36, [1, FLOOR, 3], 1),
            };
            assert!(poured, "{item}");
        });
        let sound = sound_id(&t, name);
        assert!(!guest_sound_ids(&t, &g).contains(&sound), "{name}: sent back to the guest");
        assert_eq!(host_sound_ids(&t).iter().filter(|&&s| s == sound).count(), 1, "{name}: host near the guest");
    }
}

/// An axe stripping a log: the acting player's own client plays the sound, the others get it
/// from the server.
#[test]
fn axe_sound_reaches_the_other_players() {
    let log = [1, FLOOR + 1, 3];
    let (mut t, g) = host_beside_acting_guest("axesound", &[(log, "minecraft:oak_log")]);
    t.s.as_guest(0, |sv| {
        let slot = hold_one(sv, "minecraft:iron_axe");
        assert!(sv.item_use_on(slot, log, crate::blocks::Dir::North), "log stripped");
    });
    heard_by_the_host_only(&t, &g, "minecraft:item.axe.strip");
}

/// Honeycomb waxing copper: sound and particles (world event 3003) to the others only.
#[test]
fn wax_sound_and_particles_reach_the_other_players() {
    let copper = [-1, FLOOR + 1, 3];
    let (mut t, g) = host_beside_acting_guest("waxsound", &[(copper, "minecraft:copper_block")]);
    t.s.as_guest(0, |sv| {
        let slot = hold_one(sv, "minecraft:honeycomb");
        assert!(sv.item_use_on(slot, copper, crate::blocks::Dir::North), "copper waxed");
    });
    // One read of the guest's queue serves both checks: neither the sound nor the particles
    // (world event 3003) go back to the guest who waxed.
    let to_guest = guest_packets(&g);
    assert!(sounds_in(&t, &to_guest).is_empty(), "wax sound sent back to the guest");
    let level_event = super::tests_g3f05::ids(&t).level_event;
    let kinds: Vec<i32> = to_guest
        .iter()
        .filter(|p| id_of(p) == level_event)
        .map(|p| i32::from_be_bytes(body(p)[..4].try_into().expect("event type")))
        .collect();
    assert!(!kinds.contains(&3003), "wax particles sent back to the guest: {kinds:?}");
    let (wax, evs) = (sound_id(&t, "minecraft:item.honeycomb.wax_on"), drain(&t));
    let is_wax = |e: &&Event| matches!(e, Event::Sound(s) if matches!(s.sound, rc_packets::play::SoundRef::Id(i) if i == wax));
    let wax_particles = evs.iter().filter(|e| matches!(e, Event::LevelEvent { kind: 3003, .. })).count();
    assert_eq!((evs.iter().filter(is_wax).count(), wax_particles), (1, 1), "host near the waxed copper");
}

/// Flint and steel lighting a fire on the floor, then a TNT: everyone hears it, the player who
/// acts included (up to 26.3 that player's own client played the first and nobody the second).
#[test]
fn flint_and_steel_is_heard_by_everyone() {
    let tnt = [1, FLOOR + 1, 3];
    let (mut t, g) = host_beside_acting_guest("flintsound", &[(tnt, "minecraft:tnt")]);
    t.s.as_guest(0, |sv| {
        let slot = hold_one(sv, "minecraft:flint_and_steel");
        let lit = sv.use_igniter(slot, "minecraft:flint_and_steel", [0, FLOOR, 5], crate::blocks::Dir::Up);
        assert_eq!(lit, Some(true));
    });
    let flint = sound_id(&t, "minecraft:item.flintandsteel.use");
    assert_eq!((host_sound_ids(&t), guest_sound_ids(&t, &g)), (vec![flint], vec![flint]), "fire");
    for (lighter, sound) in [
        ("minecraft:flint_and_steel", "minecraft:item.flintandsteel.use"),
        ("minecraft:fire_charge", "minecraft:item.firecharge.use"),
    ] {
        t.s.as_guest(0, |sv| {
            let block = sv.default_state("minecraft:tnt");
            sv.set_block(tnt, block, 2);
            let slot = hold_one(sv, lighter);
            sv.block_use_item_on(slot, tnt, block, crate::blocks::Dir::North, [0.5; 3]);
        });
        let heard = vec![sound_id(&t, "minecraft:entity.tnt.primed"), sound_id(&t, sound)];
        assert_eq!((host_sound_ids(&t), guest_sound_ids(&t, &g)), (heard.clone(), heard), "TNT, {lighter}");
    }
}

/// Right clicks on mobs whose sound the clicking player's own client plays: a cow, a mooshroom
/// and a goat milked, a creeper lit, a sheep dyed, an allay given an item, its item taken back, an
/// allay duplicated. Whether the guest or the host clicks, the other one hears it once and the
/// server sends nothing back to the one who clicked. Fails on the code before for each of them:
/// it was sent to everyone, so the player who clicked heard it twice.
#[test]
fn click_sounds_on_mobs_reach_the_other_players_only() {
    let (mut t, g) = host_beside_acting_guest("mobclicks", &[]);
    let one = |item: &str| Stack { id: item.into(), count: 1, components: None };
    type Setup = fn(&mut Mob);
    let as_spawned: Setup = |_| ();
    let cases: [(Kind, Setup, &str, &str); 8] = [
        (Kind::Cow, as_spawned, "minecraft:bucket", "minecraft:entity.cow.milk"),
        (Kind::Mooshroom, as_spawned, "minecraft:bucket", "minecraft:entity.cow.milk"),
        (Kind::Goat, |m| m.bm.screaming = false, "minecraft:bucket", "minecraft:entity.goat.milk"),
        (Kind::Creeper, as_spawned, "minecraft:flint_and_steel", "minecraft:item.flintandsteel.use"),
        (Kind::Sheep, |m| m.wool = 0, "minecraft:red_dye", "minecraft:item.dye.use"),
        (Kind::Allay, as_spawned, "minecraft:apple", "minecraft:entity.allay.item_given"),
        (
            Kind::Allay,
            |m| m.equipment[0] = Some(Stack { id: "minecraft:apple".into(), count: 1, components: None }),
            "",
            "minecraft:entity.allay.item_taken",
        ),
        (Kind::Allay, |m| m.bm.dancing = true, "minecraft:amethyst_shard", "minecraft:block.amethyst_block.chime"),
    ];
    let mut wrong = Vec::new();
    for (kind, setup, item, sound) in cases {
        for guest_clicks in [true, false] {
            let mut m = t.s.new_mob(kind, feet([2, FLOOR + 1, 1]), 0.0);
            setup(&mut m);
            let id = m.id;
            t.s.add_mob(m);
            let _ = guest_packets(&g);
            drain(&t);
            let click = |sv: &mut Server| {
                let slot = 36 + sv.held as usize;
                sv.slots[slot] = (!item.is_empty()).then(|| one(item));
                assert!(sv.player_interact(id, 0), "{item} on {kind:?} refused");
            };
            if guest_clicks {
                t.s.as_guest(0, click);
            } else {
                click(&mut t.s);
            }
            let (host, guest) = (host_sound_ids(&t), guest_sound_ids(&t, &g));
            let (sent_back, heard) = if guest_clicks { (guest, host) } else { (host, guest) };
            if !sent_back.is_empty() || heard != [sound_id(&t, sound)] {
                wrong.push(format!("{sound} (guest clicks: {guest_clicks}): sent back {sent_back:?}, heard {heard:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Bread eaten by the guest: 6 chewing sounds (every 4 ticks once 21.875 % of the 32 ticks have
/// passed), one at the end and the food's own, then the burp, reach the host only.
#[test]
fn eating_sounds_reach_the_other_players() {
    let (mut t, g) = host_beside_acting_guest("eatsounds", &[]);
    t.s.as_guest(0, |sv| {
        sv.life.vit.food = 10;
        hold_one(sv, "minecraft:bread");
        sv.on_use_item(0);
    });
    let (mut host, mut guest) = (Vec::new(), Vec::new());
    for _ in 0..40 {
        server_tick(&mut t);
        host.extend(host_sound_ids(&t));
        guest.extend(sounds_in(&t, &guest_packets(&g)));
    }
    let eat = sound_id(&t, "minecraft:entity.generic.eat");
    let count = |v: &[i32]| v.iter().filter(|&&s| s == eat).count();
    assert_eq!(count(&host), 8, "host: 6 while chewing, 1 at the end, the food's own");
    assert_eq!(count(&guest), 0, "guest: its client plays them");
    let burp = sound_id(&t, "minecraft:entity.player.burp");
    assert_eq!((host.last(), guest.contains(&burp)), (Some(&burp), false), "the burp");
}

/// A stick given a drinkable consumable of 0.8 s and a food component by its stack's patch is
/// consumed like the game reads that stack: 16 ticks, the patched sound every 4 ticks once
/// 21.875 % have passed (3 times), once at the end, then the food's own. Before,
/// the server read the item's default components: a stick could not be consumed at all.
#[test]
fn a_stack_patched_consumable_is_the_one_consumed_and_heard() {
    use rc_proto::nbt::Nbt;
    let (mut t, g) = host_beside_acting_guest("patchedsounds", &[]);
    t.s.as_guest(0, |sv| {
        sv.life.vit.food = 10;
        let slot = hold_one(sv, "minecraft:stick");
        let consumable = Nbt::Compound(vec![
            ("consume_seconds".into(), Nbt::Float(0.8)),
            ("animation".into(), Nbt::String("drink".into())),
            ("sound".into(), Nbt::String("minecraft:entity.generic.drink".into())),
        ]);
        let food = Nbt::Compound(vec![("nutrition".into(), Nbt::Int(1)), ("saturation".into(), Nbt::Float(0.1))]);
        let patch = vec![("minecraft:consumable".into(), consumable), ("minecraft:food".into(), food)];
        if let Some(s) = sv.slots[slot].as_mut() {
            s.components = Some(Nbt::Compound(patch));
        }
        sv.on_use_item(0);
    });
    let (mut host, mut guest) = (Vec::new(), Vec::new());
    for _ in 0..24 {
        server_tick(&mut t);
        host.extend(host_sound_ids(&t));
        guest.extend(sounds_in(&t, &guest_packets(&g)));
    }
    let drink = sound_id(&t, "minecraft:entity.generic.drink");
    let count = |v: &[i32]| v.iter().filter(|&&s| s == drink).count();
    assert_eq!(count(&host), 5, "host: 3 while drinking, 1 at the end, the food's own");
    assert_eq!(count(&guest), 0, "guest: its client plays them");
    t.s.as_guest(0, |sv| {
        let slot = 36 + sv.held as usize;
        assert!(sv.slots[slot].is_none(), "the stick was consumed");
        assert_eq!(sv.life.vit.food, 11, "the patched food was eaten");
    });
}
