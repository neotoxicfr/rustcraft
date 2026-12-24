//! Riders and vehicles of every kind of entity with a guest of an open world: who is shown them,
//! portals, pushes. Fresh flat world: the 26.3 data cache and the client jar are required (absent:
//! FAILURE).

use super::tests_commands_reach_guests::{guest, guest_mut, host_and_guest, host_runs};
use super::tests_ecarts_m09::{Told, add_guest, guest_told, host_told, open, step};
use crate::blocks::probe::Probe;
use crate::dims::{END, OVERWORLD};
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::tests_ecarts_m16::the;

const NEAR: [f64; 3] = [1.5, -60.0, 1.5];
const FAR: [f64; 3] = [408.5, -60.0, 408.5];

fn stack(id: &str) -> Stack {
    Stack { id: id.into(), count: 1, components: None }
}

fn ok(p: &mut Probe, text: &str) {
    assert!(host_runs(p, text).0, "command refused: {text}");
}

fn shown(told: &[Told], id: i32) -> bool {
    told.iter().any(|t| matches!(t, Told::Added(of, _) if *of == id))
}

/// In a frozen game the players go on coming and going: what stands there is shown to a guest who
/// arrives, who respawns or who comes near, and taken from one who leaves. Before: for primed TNT,
/// falling blocks and crystals, the clients were told once the game ran again.
#[test]
fn entities_are_tracked_in_a_frozen_game() {
    let (mut p, _dir) = open("m16-frozen-tracking");
    ok(&mut p, "summon minecraft:tnt 3.5 -60 3.5 {fuse:1000s}");
    ok(&mut p, "summon minecraft:falling_block 5.5 -50 3.5 {BlockState:{Name:\"minecraft:sand\"},NoGravity:1b,Time:1}");
    ok(&mut p, "summon minecraft:end_crystal 3.5 -60 7.5");
    ok(&mut p, "summon minecraft:area_effect_cloud 7.5 -60 3.5 {Radius:1f,Duration:20000}");
    ok(&mut p, "summon minecraft:arrow 7.5 -60 7.5 {NoGravity:1b}");
    let kinds = ["tnt", "falling_block", "end_crystal", "area_effect_cloud", "arrow"];
    let ids = kinds.map(|kind| the(&p, kind));
    p.s.cmd.ticking.set_frozen(true);
    p.s.cmd.ticking.tick();
    let g = add_guest(&mut p, "Guest", NEAR);
    step(&mut p, 1);
    let told = guest_told(&p, &g);
    assert!(ids.iter().all(|&id| shown(&told, id)), "arrival: {told:?}");
    p.s.as_guest(0, |s| s.untrack_installed_player());
    let _ = guest_told(&p, &g);
    step(&mut p, 1);
    let told = guest_told(&p, &g);
    assert!(ids.iter().all(|&id| shown(&told, id)), "respawn: {told:?}");
    guest_mut(&mut p, 0).pos = FAR;
    step(&mut p, 1);
    let told = guest_told(&p, &g);
    assert!(ids.iter().all(|&id| told.contains(&Told::Removed(id))), "gone away: {told:?}");
    // Killed meanwhile: the clients that hold it are told at once.
    let _ = host_told(&p);
    ok(&mut p, "kill @e[type=!minecraft:player]");
    step(&mut p, 1);
    let told = host_told(&p);
    assert!(ids.iter().all(|&id| told.contains(&Told::Removed(id))), "killed in the frozen game: {told:?}");
    p.s.lan_close();
}

/// An entity that carries a player is shown as far as that player: a client far away sees the rider
/// with its vehicle. Before: the vehicle kept its own range, 16 chunks at most.
#[test]
fn a_vehicle_of_any_kind_is_shown_as_far_as_its_player() {
    let (mut p, _dir) = open("m16-range");
    p.s.view = 32;
    let chunk = (17, 0);
    p.s.load_now(&[chunk]);
    p.s.sent.insert(chunk);
    let _g = add_guest(&mut p, "Guest", [270.5, -60.0, 0.5]);
    let kinds = [
        ("tnt", "fuse:1000s"),
        ("area_effect_cloud", "Radius:1f,Duration:20000"),
        ("evoker_fangs", "Warmup:400"),
        ("end_crystal", ""),
        ("arrow", "NoGravity:1b"),
    ];
    for (kind, data) in kinds {
        ok(&mut p, &format!("summon minecraft:{kind} 275.5 -60 0.5 {{{data}}}"));
        let id = the(&p, kind);
        step(&mut p, 2);
        assert!(!shown(&host_told(&p), id), "{kind}: alone, 275 blocks away");
        ok(&mut p, &format!("ride Guest mount @e[type=minecraft:{kind},limit=1]"));
        step(&mut p, 2);
        assert!(shown(&host_told(&p), id), "{kind}: with a player on it");
        ok(&mut p, "ride Guest dismount");
        ok(&mut p, &format!("kill @e[type=minecraft:{kind}]"));
        step(&mut p, 1);
    }
    p.s.lan_close();
}

/// What a vehicle carries lends it its own range: a mannequin shows its pig as far as the view, a
/// marker lends nothing to what carries it. Before: ten chunks for both.
#[test]
fn a_mannequin_and_a_marker_lend_their_own_range() {
    let (mut p, _dir) = open("m16-range-kept");
    p.s.view = 32;
    // Pig and evoker fangs: 10 and 6 chunks on their own.
    for (kind, data, x, rider, seen) in [
        ("pig", "NoAI:1b,", 275, "item_display", false),
        ("pig", "NoAI:1b,", 275, "mannequin", true),
        ("evoker_fangs", "Warmup:400,", 115, "item_display", true),
        ("evoker_fangs", "Warmup:400,", 115, "marker", false),
    ] {
        let chunk = (x >> 4, 0);
        p.s.load_now(&[chunk]);
        p.s.sent.insert(chunk);
        let _g = add_guest(&mut p, "Guest", [f64::from(x) - 4.5, -60.0, 0.5]);
        let passengers = format!("Passengers:[{{id:\"minecraft:{rider}\"}}]");
        ok(&mut p, &format!("summon minecraft:{kind} {x}.5 -60 0.5 {{{data}{passengers}}}"));
        let id = the(&p, kind);
        assert_eq!(p.s.riders_of(id).len(), 1, "setup: {rider} on {kind}");
        step(&mut p, 2);
        assert_eq!(shown(&host_told(&p), id), seen, "{kind} {x} blocks away with a {rider}");
        ok(&mut p, "kill @e[type=!minecraft:player]");
        step(&mut p, 1);
        p.s.lan_close();
    }
}

/// A guest on an armor stand that rides a pig, then on primed TNT, goes through an End portal of the
/// host's world with everything, still seated; the host stays. Before: left behind on the pig, the
/// TNT waited for it to get off.
#[test]
fn a_guest_goes_through_a_portal_on_any_vehicle() {
    for (n, (root, data, ridden)) in [
        ("pig", "NoAI:1b,Passengers:[{id:\"minecraft:armor_stand\"}]", "armor_stand"),
        ("tnt", "fuse:1000s", "tnt"),
    ]
    .into_iter()
    .enumerate()
    {
        let (mut p, _dir, _packets, _keep) = host_and_guest(&format!("m16-guest-portal-{n}"));
        ok(&mut p, &format!("summon minecraft:{root} 3.5 -59.8 3.5 {{NoGravity:1b,{data}}}"));
        ok(&mut p, &format!("ride Guest mount @e[type=minecraft:{ridden},limit=1]"));
        ok(&mut p, "setblock 3 -60 3 minecraft:end_portal");
        step(&mut p, 2);
        assert_eq!(p.s.dim.name, OVERWORLD, "{root}: the host stays");
        assert_eq!(guest(&p, 0).client_world, END, "{root}: the guest follows");
        let (me, seat) = (guest(&p, 0).player_id, guest(&p, 0).seat);
        let (vehicle, under, riders) = p.s.in_world(END, |s| {
            let seat = seat.expect("seated");
            let of = |ty: &str| s.all_ents().into_iter().find(|&e| s.ent_type(e) == ty).map(|e| s.ent_id(e));
            let root = of(&format!("minecraft:{root}")).expect("arrived");
            (of(&format!("minecraft:{ridden}")), s.root_of(-1, Some(seat)) == root, s.riders_of(seat).to_vec())
        });
        assert_eq!((vehicle, under), (seat, true), "{root}: on what it rode, on the whole stack");
        assert!(riders.iter().any(|r| r.id() == me), "{root}: listed");
        p.s.lan_close();
    }
}

/// A guest on an armor stand carried by a pig or a minecart is no obstacle to them. Before: its seat
/// was not followed down to them.
#[test]
fn a_guest_never_pushes_what_carries_its_seat() {
    for kind in ["pig", "minecart"] {
        let (mut p, _dir, _packets, _keep) = host_and_guest(&format!("m16-guest-push-{kind}"));
        let stand = "Passengers:[{id:\"minecraft:armor_stand\"}]";
        ok(&mut p, &format!("summon minecraft:{kind} 3.5 -60 3.5 {{NoAI:1b,{stand}}}"));
        ok(&mut p, "ride Guest mount @e[type=minecraft:armor_stand,limit=1]");
        let root = the(&p, kind);
        let me = guest(&p, 0).name.clone();
        assert_eq!(p.s.pushable_players().find(|q| q.name == me).map(|q| q.root), Some(root), "{kind}");
        if kind == "minecart" {
            guest_mut(&mut p, 0).pos = [3.6, -59.5, 3.5];
            p.s.as_guest(0, |s| s.player_pushes_carts());
            assert_eq!(p.s.cart_ref(root).map(|c| [c.vel[0], c.vel[2]]), Some([0.0; 2]), "the minecart stays");
        } else {
            assert_eq!(p.s.mobs.list.iter().filter(|m| m.kind == Kind::Pig).count(), 1);
        }
        p.s.lan_close();
    }
}

/// Something that mounts the pig under a guest's armor stand counts as a ride for the guest too.
#[test]
fn a_guest_seated_above_is_told_of_a_new_rider_below() {
    let (mut p, _dir, _packets, _keep) = host_and_guest("m16-guest-ride-started");
    ok(&mut p, "summon minecraft:pig 3.5 -60 3.5 {NoAI:1b,Passengers:[{id:\"minecraft:armor_stand\"}]}");
    ok(&mut p, "ride Guest mount @e[type=minecraft:armor_stand,limit=1]");
    guest_mut(&mut p, 0).prog.ride_started = false;
    ok(&mut p, "summon minecraft:chicken 5.5 -60 3.5 {NoAI:1b}");
    ok(&mut p, "ride @e[type=minecraft:chicken,limit=1] mount @e[type=minecraft:pig,limit=1]");
    assert!(guest(&p, 0).prog.ride_started);
    p.s.lan_close();
}

/// Evoker fangs, an ominous item spawner and a guest's bobber follow each player's view: shown to
/// the guest beside them, never to the host far away, taken from the guest who leaves and
/// shown again when it comes back, in a frozen game too.
#[test]
fn fangs_bobbers_and_ominous_spawners_follow_each_players_view() {
    for frozen in [false, true] {
        let (mut p, _dir) = open(&format!("m16-loose-views-{frozen}"));
        let g = add_guest(&mut p, "Guest", FAR);
        step(&mut p, 1);
        let _ = (host_told(&p), guest_told(&p, &g));
        ok(&mut p, "summon minecraft:evoker_fangs 410.5 -60 408.5 {Warmup:10000}");
        p.s.ominous_item_add([406.5, -58.0, 408.5], stack("minecraft:stone"));
        let hook = p.s.as_guest(0, |s| {
            s.slots[36] = Some(stack("minecraft:fishing_rod"));
            s.held = 0;
            assert!(s.fishing_rod_use(0), "cast");
            s.own_hook().expect("bobber").p.id
        });
        let ids = [the(&p, "evoker_fangs"), the(&p, "ominous_item_spawner"), hook];
        step(&mut p, 1);
        let told = guest_told(&p, &g);
        assert!(ids.iter().all(|&id| shown(&told, id)), "beside them (frozen {frozen}): {told:?}");
        if frozen {
            p.s.cmd.ticking.set_frozen(true);
            p.s.cmd.ticking.tick();
        }
        guest_mut(&mut p, 0).pos = NEAR;
        step(&mut p, 1);
        let told = guest_told(&p, &g);
        let left = |id| told.contains(&Told::Removed(id));
        assert!(ids.into_iter().all(left), "gone away (frozen {frozen}): {told:?}");
        // Its chunks there given again.
        let ctx = guest_mut(&mut p, 0);
        (ctx.pos, ctx.center) = (FAR, Some((25, 25)));
        ctx.sent.extend((24..=26).flat_map(|x| (24..=26).map(move |z| (x, z))));
        step(&mut p, 1);
        let told = guest_told(&p, &g);
        assert!(shown(&told, ids[0]) && shown(&told, ids[1]), "back (frozen {frozen}): {told:?}");
        // The bobber ended its cast once its thrower was too far, unless the game was frozen.
        assert_eq!(shown(&told, hook), frozen, "bobber (frozen {frozen}): {told:?}");
        let host = host_told(&p);
        assert!(!ids.iter().any(|&id| shown(&host, id)), "the host never sees them: {host:?}");
        p.s.lan_close();
    }
}

/// A frozen game does not keep a player from picking up what lies around it: the pickup is part of
/// its own tick. Before: only a guest did, in its own tick; the host waited for the game to run.
#[test]
fn the_host_picks_items_up_in_a_frozen_game() {
    let (mut p, _dir) = open("m16-frozen-pickup");
    p.s.cmd.ticking.set_frozen(true);
    p.s.cmd.ticking.tick();
    let at = p.s.pos;
    ok(&mut p, &format!("summon minecraft:item {} {} {} {{Item:{{id:\"minecraft:diamond\"}}}}", at[0], at[1], at[2]));
    step(&mut p, 1);
    assert!(p.s.slots.iter().flatten().any(|s| s.id == "minecraft:diamond"));
}
