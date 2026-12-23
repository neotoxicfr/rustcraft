//! Portals and leads: a vehicle passes with everything it carries, a rider never passes alone;
//! boats on a lead; the lead of an animal that boards a vehicle or changes world; the portal delay
//! of a mob that changes form or is born in a portal; what the end credits count for. Fresh flat worlds: the 26.3 data
//! cache and the client jar are required (absent: FAILURE).

use std::collections::BTreeMap;

use rc_client::misc::Misc;
use rc_client::{EntityEvent, Event};
use rc_proto_v777::play::SoundRef;
use serde_json::json;

use crate::blocks::probe::Probe;
use crate::dims::{END, EntPortal, NETHER, OVERWORLD, Transition, rel};
use crate::minecart::{CKind, Cart};
use crate::mobs::leash::{self, Anchor, Holder, LEAD, Leash};
use crate::mobs::mob::{Ent, Mob, Passenger};
use crate::mobs::recent::vibration::Src;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::portal_shape::Cell;
use crate::server::Server;

/// Height of the feet on the ground of the flat world.
const G: f64 = -60.0;
/// In the End portal block of `on_portal`, at rest.
const IN_PORTAL: [f64; 3] = [3.5, -59.8, 3.5];
const DISMOUNT: &str = "minecraft:entity_dismount";
const MOUNT: &str = "minecraft:entity_mount";

fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    p.s.life.vit.health = 20.0;
    p
}

/// `summon` of what stands in an End portal next to the player.
fn on_portal(p: &mut Probe, what: &str, nbt: &str) {
    run(p, "setblock 3 -60 3 minecraft:end_portal");
    summon_in_portal(p, what, nbt);
}

fn summon_in_portal(p: &mut Probe, what: &str, nbt: &str) {
    let [x, y, z] = IN_PORTAL;
    run(p, &format!("summon {what} {x} {y} {z} {{NoGravity:1b{nbt}}}"));
}

fn last_mob(p: &Probe, kind: Kind) -> i32 {
    p.s.mobs.list.iter().rev().find(|m| m.kind == kind).map(|m| m.id).expect("summoned mob")
}

fn last_vehicle(p: &Probe) -> i32 {
    p.s.carts.list.iter().flatten().last().map(|c| c.id).expect("summoned vehicle")
}

fn spawn(p: &mut Probe, kind: Kind, pos: [f64; 3]) -> i32 {
    let mut m = p.s.new_mob(kind, pos, 0.0);
    m.tick_count = 1;
    m.track.set_seen(true);
    let id = m.id;
    p.s.add_mob(m);
    id
}

/// The only boat of a test.
fn boat(p: &mut Probe, pos: [f64; 3]) -> i32 {
    let oak = crate::boat::BoatType::from_name("minecraft:oak_boat").expect("a boat type");
    let id = 900_940;
    p.s.cart_add(Cart::new(CKind::Boat(oak), id, pos));
    p.s.cart_mut(id).expect("boat").track.observers.set(None, true);
    id
}

/// Runs `f` on a mob taken out of the list, as during its tick.
fn with_mob<T>(s: &mut Server, id: i32, f: impl FnOnce(&mut Server, &mut Mob) -> T) -> T {
    let i = s.mob_index(id).expect("mob");
    let mut m = s.mobs.list.take(i).expect("mob");
    let r = f(s, &mut m);
    s.mobs.list.put(i, m);
    r
}

fn with_boat<T>(s: &mut Server, id: i32, f: impl FnOnce(&mut Server, &mut Cart) -> T) -> T {
    let (i, mut c) = s.cart_take(id).expect("boat");
    let r = f(s, &mut c);
    s.cart_put(i, c);
    r
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

#[track_caller]
fn assert_close(a: [f64; 3], b: [f64; 3], what: &str) {
    assert!(minus(a, b).iter().all(|d| d.abs() < 1e-9), "{what}: {a:?} / {b:?}");
}

/// Position of a mob of the world the server works in.
fn at(s: &Server, id: i32) -> [f64; 3] {
    s.mob_ref(id).expect("mob").pos()
}

fn leads_dropped(s: &Server) -> i32 {
    s.life.drops.iter().filter(|d| d.stack.id == LEAD && !d.is_removed()).map(|d| d.stack.count).sum()
}

fn hold(p: &mut Probe, id: &str, count: i32) {
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(Stack { id: id.into(), count, components: None });
}

fn held_count(p: &Probe) -> i32 {
    p.s.slots[36 + p.s.held as usize].as_ref().map_or(0, |s| s.count)
}

/// Links (held, holder) the client was told since the last read.
fn links(p: &Probe) -> Vec<(i32, i32)> {
    links_in(&p.take_events())
}

fn links_in(events: &[Event]) -> Vec<(i32, i32)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Misc(Misc::Link { held, holder }) => Some((*held, *holder)),
            _ => None,
        })
        .collect()
}

/// Who got on or off something since the last read (`true`: on), and where.
fn ride_events(p: &mut Probe) -> Vec<(bool, i32, [f64; 3])> {
    let host = p.s.player_id;
    let log = std::mem::take(&mut p.s.mobs.rec.vib.log);
    log.into_iter()
        .filter(|e| e.0 == MOUNT || e.0 == DISMOUNT)
        .map(|e| match e.2 {
            Some(Src::Living(Ent::Mob(id))) => (e.0 == MOUNT, id, e.1),
            Some(Src::Living(Ent::Player)) => (e.0 == MOUNT, host, e.1),
            _ => panic!("{} without a living author", e.0),
        })
        .collect()
}

/// Places, among `events`, of the sound `name`.
fn heard(p: &Probe, events: &[Event], name: &str) -> Vec<usize> {
    let id = SoundRef::Id(p.s.sound_id(name).expect("known sound"));
    let is = |e: &Event| matches!(e, Event::Sound(s) if s.sound == id);
    events.iter().enumerate().filter(|(_, e)| is(e)).map(|(i, _)| i).collect()
}

fn arrival(dim: &str, pos: [f64; 3]) -> Transition {
    Transition {
        dim: dim.to_owned(),
        pos,
        yaw: 0.0,
        pitch: 0.0,
        relative: 0,
        sound: false,
        ticket: None,
        missing_respawn: false,
    }
}

// ---------- A vehicle passes with what it carries ----------

/// A villager in a minecart goes through a portal with it, still in its seat; it is told off the
/// minecart in the world it leaves, and nothing is told where it arrives. Before: a vehicle that
/// carried a mob was skipped, so no portal ever took it.
#[test]
fn a_villager_in_a_minecart_goes_through_with_it() {
    let mut p = world("m05-villager-cart");
    on_portal(&mut p, "minecraft:minecart", ",Passengers:[{id:\"minecraft:villager\"}]");
    let (cart, villager) = (last_vehicle(&p), last_mob(&p, Kind::Villager));
    let seat = minus(at(&p.s, villager), p.s.cart_ref(cart).expect("minecart").pos);
    p.s.mobs.rec.vib.log.clear();
    p.s.carts_portal_tick();
    assert_eq!(p.s.dim.name, OVERWORLD, "the player stays");
    assert_eq!(ride_events(&mut p), [(false, villager, IN_PORTAL)], "off in the world left only");
    assert!(p.s.cart_ref(cart).is_none() && p.s.mob_ref(villager).is_none(), "neither is left behind");
    p.s.in_world(END, |s| {
        let c = s.cart_ref(cart).expect("minecart in the End");
        assert_eq!(c.passengers, [Passenger::Mob(villager)]);
        assert_eq!(s.portal_cooldown(cart), 10, "delay of a vehicle");
        assert_eq!(s.mob_ref(villager).expect("villager in the End").mount.vehicle, Some(cart));
        assert_close(minus(at(s, villager), c.pos), seat, "place in the minecart");
    });
}

/// A spider jockey passes as a whole and waits 300 ticks. Before: a mob that carried another was
/// skipped.
#[test]
fn a_spider_jockey_goes_through_as_a_whole() {
    let mut p = world("m05-jockey");
    on_portal(&mut p, "minecraft:spider", ",Passengers:[{id:\"minecraft:skeleton\"}]");
    let (spider, skeleton) = (last_mob(&p, Kind::Spider), last_mob(&p, Kind::Skeleton));
    assert_eq!(p.s.mob_ref(skeleton).expect("skeleton").mount.vehicle, Some(spider), "setup: mounted");
    // Another mob of the list before and after them: its slot must follow.
    let cow = spawn(&mut p, Kind::Cow, [8.5, G, 8.5]);
    let seat = minus(at(&p.s, skeleton), at(&p.s, spider));
    p.s.mobs_portal_tick();
    assert!(p.s.mob_ref(spider).is_none() && p.s.mob_ref(skeleton).is_none(), "neither is left behind");
    assert_eq!(p.s.mob_ref(cow).map(|m| m.kind), Some(Kind::Cow), "the others stay");
    p.s.in_world(END, |s| {
        assert_eq!(s.mob_ref(spider).expect("spider in the End").mount.passengers, [Passenger::Mob(skeleton)]);
        assert_eq!(s.mob_ref(skeleton).expect("skeleton in the End").mount.vehicle, Some(spider));
        assert_close(minus(at(s, skeleton), at(s, spider)), seat, "place on the spider");
        assert_eq!(s.portal_cooldown(spider), 300, "delay of a mob");
    });
}

/// A player on a horse goes through a Nether portal with it, in the saddle, and the horse can come
/// back as soon as its rider could. Before: a ridden horse was skipped.
#[test]
fn a_ridden_horse_goes_through_a_nether_portal_with_its_player() {
    let mut p = world("m05-horse");
    run(&mut p, "fill 3 -61 3 6 -57 3 minecraft:obsidian");
    run(&mut p, "fill 4 -60 3 5 -58 3 minecraft:nether_portal[axis=x]");
    run(&mut p, "summon minecraft:horse 5.0 -60 3.5 {Tame:1b}");
    let horse = last_mob(&p, Kind::Horse);
    with_mob(&mut p.s, horse, |s, m| assert!(s.player_start_riding(m), "setup: in the saddle"));
    let host = p.s.player_id;
    let _ = p.take_events();
    p.s.mobs_portal_tick();
    assert_eq!(p.s.dim.name, NETHER, "the player follows its horse");
    assert_eq!(p.s.mobs.mounts.riding.vehicle, Some(horse), "in the saddle");
    let m = p.s.mob_ref(horse).expect("horse in the Nether");
    assert_eq!(m.mount.passengers, [Passenger::Player(host)]);
    assert_close(p.s.pos, p.s.seat_of(m, 0, None), "in its saddle");
    assert_eq!(p.s.portal_cooldown(horse), 10, "delay of its rider");
    let changes = p.take_events().iter().filter(|e| matches!(e, Event::Respawn { .. })).count();
    assert_eq!(changes, 1, "one change of world");
}

/// Whatever its distance to the plane of the Nether portal it takes, a mount or a minecart arrives in
/// the middle of the thickness of the other portal; an item keeps its distance. Before: all three
/// kept it, a horse arriving on the edge of the frame with its rider.
#[test]
fn a_vehicle_arrives_in_the_middle_of_a_nether_portal() {
    let mut p = world("m05-centered");
    run(&mut p, "fill 3 -61 3 6 -57 3 minecraft:obsidian");
    run(&mut p, "fill 4 -60 3 5 -58 3 minecraft:nether_portal[axis=x]");
    let off = 0.4;
    run(&mut p, "summon minecraft:minecart 5.0 -60 3.9 {NoGravity:1b}");
    run(&mut p, "summon minecraft:item 5.0 -60 3.9 {NoGravity:1b,Item:{id:\"minecraft:stone\",count:1}}");
    run(&mut p, "summon minecraft:horse 5.0 -60 3.9 {Tame:1b}");
    let (cart, horse) = (last_vehicle(&p), last_mob(&p, Kind::Horse));
    p.s.carts_portal_tick();
    p.s.life.drops.iter_mut().for_each(|d| d.ticked = true);
    p.s.drops_portal_tick();
    let (cart_z, item_z, portal) = p.s.in_world(NETHER, |s| {
        let cart = s.cart_ref(cart).expect("minecart in the Nether").pos;
        let item = s.life.drops.iter().find(|d| d.stack.id == "minecraft:stone").expect("item in the Nether").pos;
        let cell = cart.map(|v| v.floor() as i32);
        (cart[2], item[2], s.portal_cell(cell) == Cell::Portal)
    });
    assert!(portal, "setup: the minecart stands in the portal");
    let middle = cart_z.floor() + 0.5;
    assert!((cart_z - middle).abs() < 1e-9, "minecart in the middle: {cart_z}");
    assert!((item_z - middle - off).abs() < 1e-9, "item at its distance: {item_z}");

    with_mob(&mut p.s, horse, |s, m| assert!(s.player_start_riding(m), "setup: in the saddle"));
    p.s.mobs_portal_tick();
    assert_eq!(p.s.dim.name, NETHER, "the player follows its horse");
    let horse_z = at(&p.s, horse)[2];
    assert!((horse_z - middle).abs() < 1e-9, "horse in the middle: {horse_z}");
}

/// A happy ghast that takes its player to another world feels it get off, then get on again: goggles
/// up in the world left, down where it arrives, both heard by its rider; its home is forgotten and
/// it can be steered at once. Before: neither sound, and the home of the other world was kept.
#[test]
fn a_happy_ghast_feels_its_riders_change_world() {
    let mut p = world("m05-ghast");
    on_portal(&mut p, "minecraft:happy_ghast", ",equipment:{body:{id:\"minecraft:white_harness\",count:1}}");
    let ghast = last_mob(&p, Kind::HappyGhast);
    with_mob(&mut p.s, ghast, |s, m| {
        assert!(s.player_start_riding(m), "setup: on the ghast");
        m.rec.restriction = Some(([3, -60, 3], 32));
        (m.rec.still_timeout, m.rec.stays_still) = (7, true);
    });
    let _ = p.take_events();
    p.s.mobs_portal_tick();
    assert_eq!((p.s.dim.name.as_str(), p.s.mobs.mounts.riding.vehicle), (END, Some(ghast)), "setup: passed together");
    let events = p.take_events();
    let change = events.iter().position(|e| matches!(e, Event::Respawn { .. })).expect("change of world");
    let up = heard(&p, &events, "minecraft:entity.happy_ghast.harness_goggles_up");
    let down = heard(&p, &events, "minecraft:entity.happy_ghast.harness_goggles_down");
    assert!(matches!(up[..], [i] if i < change), "goggles up in the world left: {up:?} / {change}");
    assert!(matches!(down[..], [i] if i > change), "goggles down on arrival: {down:?} / {change}");
    let m = p.s.mob_ref(ghast).expect("ghast in the End");
    assert_eq!(m.rec.restriction, None, "home forgotten");
    assert_eq!((m.rec.still_timeout, m.rec.stays_still), (0, false), "nobody stands on it");
}

/// From the End to the surface, a mount waits until the player on it has seen the credits, and then
/// takes that player along. The player of a mount never starts the credits.
#[test]
fn a_mount_leaves_the_end_only_with_a_player_who_saw_the_credits() {
    let mut p = world("m05-credits");
    p.s.change_dimension(arrival(END, [100.5, 49.0, 0.5]));
    p.s.teleport = None;
    p.s.load_now(&[(6, 0)]);
    // The upper one for the player alone.
    run(&mut p, "execute in minecraft:the_end run fill 100 60 0 100 61 0 minecraft:end_portal");
    run(&mut p, "execute in minecraft:the_end run summon minecraft:pig 100.5 60.2 0.5 {NoGravity:1b}");
    let pig = last_mob(&p, Kind::Pig);
    with_mob(&mut p.s, pig, |s, m| assert!(s.player_start_riding(m), "setup: on the pig"));
    p.s.dims.seen_credits = false;
    p.s.mobs_portal_tick();
    p.s.player_portal_tick();
    assert_eq!(p.s.dim.name, END, "refused");
    assert!(p.s.mob_ref(pig).is_some(), "the pig stays too");
    assert!(!p.s.dims.won_game, "no credits for a rider");
    p.s.dims.seen_credits = true;
    p.s.dims.ents.clear();
    p.s.mobs_portal_tick();
    assert_eq!(p.s.dim.name, OVERWORLD, "the player follows");
    assert_eq!(p.s.mobs.mounts.riding.vehicle, Some(pig), "still on it");
    assert!(p.s.mob_ref(pig).is_some(), "the pig arrived");
}

/// Riders whose own box alone touches the portal go nowhere and leave it as it was, mob or player.
/// Before: the player on a mount shut the gateway its own box touched.
#[test]
fn a_rider_never_takes_a_portal_alone() {
    let mut p = world("m05-rider-alone");
    run(&mut p, "summon minecraft:spider 3.5 -60 3.5 {NoGravity:1b,Passengers:[{id:\"minecraft:skeleton\"}]}");
    let (spider, skeleton) = (last_mob(&p, Kind::Spider), last_mob(&p, Kind::Skeleton));
    let [_, y, _] = at(&p.s, skeleton);
    assert!(y + 1.9 > -58.2 && at(&p.s, spider)[1] + 0.9 < -59.0, "setup: only the skeleton reaches the portal");
    run(&mut p, "setblock 3 -59 3 minecraft:end_portal");
    p.s.mobs_portal_tick();
    assert!(!p.s.dims.ents.contains_key(&skeleton) && !p.s.dims.ents.contains_key(&spider), "nobody marked");
    assert!(p.s.mob_ref(skeleton).is_some(), "the skeleton stays on its spider");

    let pig = spawn(&mut p, Kind::Pig, [-2.5, G, -2.5]);
    with_mob(&mut p.s, pig, |s, m| assert!(s.player_start_riding(m), "setup: on the pig"));
    let [x, y, z] = p.s.pos.map(|v| v.floor() as i32);
    run(&mut p, &format!("setblock {x} {} {z} minecraft:end_gateway{{exit_portal:[I;12,-60,12]}}", y + 1));
    let gateway = [x, y + 1, z];
    let before = p.s.pos;
    p.s.player_portal_tick();
    assert!(!p.s.gateway_cooling_with(gateway, true), "the gateway stays open");
    assert_eq!((p.s.pos, p.s.mobs.mounts.riding.vehicle), (before, Some(pig)), "the player stays on its pig");
    // On foot at the same place it does take it.
    p.s.mobs.mounts.riding.vehicle = None;
    p.s.player_portal_tick();
    assert!(p.s.gateway_cooling_with(gateway, true), "setup: the player does touch the gateway");
}

/// Through a gateway, within one world, a boat moves with the player and the mob it carries: nobody
/// gets off, the clients keep the same entities, and the player who steers is told where the boat
/// is, which its client would not move by itself.
#[test]
fn a_gateway_moves_a_boat_and_its_riders_in_place() {
    let mut p = world("m05-gateway-boat");
    run(&mut p, "setblock 3 -60 3 minecraft:end_gateway{exit_portal:[I;12,-60,12],ExactTeleport:1b}");
    let boat = boat(&mut p, IN_PORTAL);
    let sheep = spawn(&mut p, Kind::Sheep, IN_PORTAL);
    let host = p.s.player_id;
    with_boat(&mut p.s, boat, |s, c| assert!(s.player_start_riding_cart(c), "setup: the player aboard"));
    with_boat(&mut p.s, boat, |s, c| {
        with_mob(s, sheep, |s, m| assert!(s.cart_mob_start_riding(c, m), "setup: the sheep aboard"));
    });
    let seat = minus(at(&p.s, sheep), IN_PORTAL);
    p.s.mobs.rec.vib.log.clear();
    let _ = p.take_events();
    p.s.carts_portal_tick();
    let arrived = [12.5, -60.0, 12.5];
    let c = p.s.cart_ref(boat).expect("boat");
    assert_eq!(c.pos, arrived);
    assert_eq!(c.passengers, [Passenger::Player(host), Passenger::Mob(sheep)]);
    assert_close(minus(at(&p.s, sheep), arrived), seat, "the sheep keeps its place");
    assert_eq!(p.s.pcart.vehicle, Some(boat), "the player still sits in it");
    assert_eq!(ride_events(&mut p), [], "nobody got off");
    let events = p.take_events();
    assert!(!events.iter().any(|e| matches!(e, Event::Entity(EntityEvent::Remove(_)))), "no entity goes away");
    let told: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Entity(EntityEvent::Teleport(t)) if t.id == boat => Some((t.pos, t.relative)),
            _ => None,
        })
        .collect();
    assert_eq!(told, [(arrived, rel::DELTA | rel::ROTATION)], "the pilot is told the passage itself");
}

/// A farmer in a minecart, its trade screen open to the player, who gets a discount.
fn farmer_trading_in_a_minecart(p: &mut Probe, pos: [f64; 3]) -> (i32, i32) {
    let [x, y, z] = pos;
    let offers = "Offers:{Recipes:[{buy:{id:\"minecraft:wheat\",count:20},sell:{id:\"minecraft:emerald\",count:1},maxUses:16}]}";
    let farmer = format!("{{id:\"minecraft:villager\",VillagerData:{{profession:\"minecraft:farmer\",level:1,type:\"minecraft:plains\"}},{offers}}}");
    run(p, &format!("summon minecraft:minecart {x} {y} {z} {{NoGravity:1b,Passengers:[{farmer}]}}"));
    let (cart, villager) = (last_vehicle(p), last_mob(p, Kind::Villager));
    trade_with(&mut p.s, villager);
    p.s.mobs.get_mut(villager).and_then(|m| m.npc.as_mut()).expect("trader").offers.as_mut().expect("offers")[0]
        .special = -3;
    (cart, villager)
}

/// A click on a trader opens its screen.
#[track_caller]
fn trade_with(s: &mut Server, id: i32) {
    with_mob(s, id, |s, m| assert_eq!(s.npc_interact(m, ""), Some(true)));
    assert!(trades(s, id), "the trader trades");
    assert!(s.life.menu.as_ref().is_some_and(|m| m.merchant.is_some()), "its screen is open");
}

fn trades(s: &Server, id: i32) -> bool {
    s.npc_trading(s.mob_ref(id).expect("trader"))
}

/// A villager carried through a portal while the player trades with it stops trading: the screen
/// closes, its discounts go, and it trades again where it arrives. Before: it went on "trading" with
/// nobody in the other world, and refused every trade there.
#[test]
fn a_trader_that_changes_world_stops_trading() {
    let mut p = world("m05-trade-portal");
    run(&mut p, "setblock 3 -60 3 minecraft:end_portal");
    let (_, villager) = farmer_trading_in_a_minecart(&mut p, IN_PORTAL);
    p.s.carts_portal_tick();
    assert!(p.s.mob_ref(villager).is_none(), "setup: the villager passed");
    assert!(p.s.life.menu.is_none(), "the screen is closed");
    p.s.in_world(END, |s| {
        assert!(!trades(s, villager), "trades no more");
        let n = s.mob_ref(villager).and_then(|m| m.npc.as_ref()).expect("trader");
        assert_eq!(n.offers.as_ref().expect("offers")[0].special, 0, "discount gone");
    });
    p.s.change_dimension(arrival(END, [100.5, 50.0, 0.5]));
    trade_with(&mut p.s, villager);
}

/// The same within one world, by a gateway or a command, however near the player still is. Before:
/// the screen stayed open.
#[test]
fn a_trader_that_teleports_stops_trading() {
    let mut p = world("m05-trade-gateway");
    run(&mut p, "setblock 3 -60 3 minecraft:end_gateway{exit_portal:[I;2,-60,2],ExactTeleport:1b}");
    let (cart, villager) = farmer_trading_in_a_minecart(&mut p, IN_PORTAL);
    p.s.carts_portal_tick();
    assert_eq!(p.s.cart_ref(cart).expect("minecart").pos, [2.5, -60.0, 2.5], "setup: passed");
    assert!(!trades(&p.s, villager) && p.s.life.menu.is_none(), "by a gateway");

    run(&mut p, "kill @e[type=minecraft:minecart]");
    trade_with(&mut p.s, villager);
    run(&mut p, "tp @e[type=minecraft:villager] 1 -60 1");
    assert_eq!(at(&p.s, villager), [1.5, -60.0, 1.5], "setup: moved");
    assert!(!trades(&p.s, villager) && p.s.life.menu.is_none(), "by a command");
}

/// A command that moves the minecart of a trader ends the trade too; one that only turns it does
/// not. Before: only a trader named by the command stopped trading.
#[test]
fn a_trader_whose_minecart_is_teleported_stops_trading() {
    let mut p = world("m05-trade-cart");
    let (cart, villager) = farmer_trading_in_a_minecart(&mut p, [3.5, G, 3.5]);
    run(&mut p, "rotate @e[type=minecraft:minecart,limit=1] 90 0");
    assert!(trades(&p.s, villager) && p.s.life.menu.is_some(), "turned: it trades on");
    run(&mut p, "tp @e[type=minecraft:minecart] 1 -60 1");
    assert_eq!(p.s.cart_ref(cart).expect("minecart").pos, [1.5, -60.0, 1.5], "setup: moved");
    assert!(!trades(&p.s, villager) && p.s.life.menu.is_none(), "moved: it trades no more");
}

/// Under `tick freeze`, what carries a player still ticks, portals included; everything else stays.
/// Before: no portal took a ridden horse or a minecart until the game ran again.
#[test]
fn a_frozen_game_still_takes_the_vehicle_of_a_player_through() {
    let mut p = world("m05-frozen");
    on_portal(&mut p, "minecraft:cow", "");
    summon_in_portal(&mut p, "minecraft:minecart", "");
    summon_in_portal(&mut p, "minecraft:horse", ",Tame:1b");
    let (cow, empty) = (last_mob(&p, Kind::Cow), last_vehicle(&p));
    let horse = last_mob(&p, Kind::Horse);
    p.s.cmd.ticking.set_frozen(true);
    p.s.cmd.ticking.tick();
    p.s.mobs_portal_tick();
    p.s.carts_portal_tick();
    assert!(p.s.mob_ref(horse).is_some(), "nobody on it yet: frozen");
    assert!(p.s.mob_ref(cow).is_some() && p.s.cart_ref(empty).is_some(), "frozen");
    with_mob(&mut p.s, horse, |s, m| assert!(s.player_start_riding(m), "setup: in the saddle"));
    p.s.dims_tick();
    assert_eq!(p.s.dim.name, END, "the horse passes with its player");
    assert_eq!(p.s.mobs.mounts.riding.vehicle, Some(horse), "in the saddle");
    p.s.in_world(OVERWORLD, |s| {
        assert!(s.mob_ref(cow).is_some() && s.cart_ref(empty).is_some(), "the others stay");
    });

    let mut p = world("m05-frozen-cart");
    on_portal(&mut p, "minecraft:minecart", "");
    let cart = last_vehicle(&p);
    with_boat(&mut p.s, cart, |s, c| assert!(s.player_start_riding_cart(c), "setup: aboard"));
    p.s.cmd.ticking.set_frozen(true);
    p.s.cmd.ticking.tick();
    p.s.dims_tick();
    assert_eq!((p.s.dim.name.as_str(), p.s.pcart.vehicle), (END, Some(cart)), "the minecart too");
}

// ---------- Boats on a lead ----------

/// A lead in hand ties the boat clicked instead of boarding it; the next click unties it, the lead
/// falling. Before: the click boarded the boat.
#[test]
fn a_lead_ties_a_boat() {
    let mut p = world("m05-boat-tie");
    let boat = boat(&mut p, [3.5, G, 0.5]);
    hold(&mut p, LEAD, 2);
    let host = p.s.player_id;
    let _ = links(&p);
    p.s.cart_interact(boat, 0);
    assert_eq!(p.s.pcart.vehicle, None, "not aboard");
    let tied = p.s.cart_ref(boat).and_then(|c| c.leash.clone()).expect("a lead on the boat");
    assert_eq!((tied.holder, tied.anchor), (Some(Holder::Player), Anchor::Uuid(p.s.uuid)));
    assert_eq!(held_count(&p), 1, "one lead used");
    assert_eq!(links(&p), [(boat, host)]);
    p.s.cart_interact(boat, 0);
    assert_eq!(p.s.cart_ref(boat).map(|c| c.leash.is_some()), Some(false), "untied");
    assert_eq!((leads_dropped(&p.s), held_count(&p)), (1, 1), "the lead falls");
    assert_eq!(links(&p), [(boat, 0)]);
}

/// The lead of a boat pulls it once it is far enough from its holder and snaps beyond 12 blocks.
#[test]
fn the_lead_of_a_boat_pulls_then_snaps() {
    let mut p = world("m05-boat-pull");
    let boat = boat(&mut p, [3.5, G, 0.5]);
    let me = Anchor::Uuid(p.s.uuid);
    with_boat(&mut p.s, boat, |_, c| c.leash = Some(Leash::new(Some(Holder::Player), me)));
    let speed_at = |p: &mut Probe, x: f64| {
        with_boat(&mut p.s, boat, |s, c| {
            (c.pos, c.vel) = ([x, G, 0.5], [0.0; 3]);
            s.boat_leash_tick(c);
            c.vel
        })
    };
    assert_eq!(speed_at(&mut p, 3.5), [0.0; 3], "slack");
    // Spring of the game worked out by hand: 9 blocks away, boat 1.375 × 0.5625, player 0.6 × 1.8.
    let pull = [-0.727_544_829_716, 0.012_504_676_278, -0.055_576_341_158];
    assert_close(speed_at(&mut p, 9.5), pull, "pulled towards the player");
    assert_eq!(leads_dropped(&p.s), 0);
    let _ = links(&p);
    let _ = speed_at(&mut p, 13.0);
    assert_eq!(p.s.cart_ref(boat).map(|c| c.leash.is_some()), Some(false), "snapped");
    assert_eq!(leads_dropped(&p.s), 1);
    assert_eq!(links(&p), [(boat, 0)]);
}

/// A sneaking click on a boat hands it the animals the player holds, and shears free them; a boat
/// that breaks drops its own lead.
#[test]
fn a_boat_holds_animals_and_gives_its_leads_back() {
    let mut p = world("m05-boat-holds");
    let boat = boat(&mut p, [3.5, G, 0.5]);
    let cow = spawn(&mut p, Kind::Cow, [3.5, G, 3.5]);
    let me = Anchor::Uuid(p.s.uuid);
    p.s.mobs.get_mut(cow).expect("cow").leash = Some(Leash::new(Some(Holder::Player), me));
    p.s.sneaking = true;
    p.s.cart_interact(boat, 0);
    p.s.sneaking = false;
    assert_eq!(p.s.pcart.vehicle, None, "not aboard");
    assert_eq!(p.s.mob_ref(cow).and_then(leash::holder), Some(Holder::Boat(boat)));
    assert_eq!(links(&p), [(cow, boat)]);
    hold(&mut p, "minecraft:shears", 1);
    p.s.cart_interact(boat, 0);
    assert_eq!(p.s.mob_ref(cow).and_then(leash::holder), None, "cut");
    assert_eq!(leads_dropped(&p.s), 1);
    with_boat(&mut p.s, boat, |s, c| {
        c.leash = Some(Leash::new(Some(Holder::Player), me));
        s.cart_discard(c);
    });
    assert_eq!(leads_dropped(&p.s), 2, "the lead of a broken boat");
}

/// A happy ghast holds a boat at four points: pulled without turning. Before: boats took no lead.
#[test]
fn a_happy_ghast_pulls_a_boat_at_four_points() {
    let mut p = world("m05-boat-quad");
    let boat = boat(&mut p, [3.5, G, 0.5]);
    let ghast = spawn(&mut p, Kind::HappyGhast, [8.5, G + 6.0, 0.5]);
    let uuid = p.s.mob_ref(ghast).expect("ghast").uuid;
    let (vel, yaw) = with_boat(&mut p.s, boat, |s, c| {
        c.leash = Some(Leash::new(Some(Holder::Mob(ghast)), Anchor::Uuid(uuid)));
        s.boat_leash_tick(c);
        (c.vel, c.yaw)
    });
    // The game's spring worked out by hand for each of the four points.
    assert_close(vel, [0.441_310_977_630, 0.164_440_276_774, 0.0], "pull");
    assert_eq!(yaw, 0.0, "no turn");
    assert_eq!(p.s.mob_ref(ghast).expect("ghast").rec.leash_time, 5, "the ghast shows its attachments");
}

/// A fence knot stays as long as a boat hangs from it, and goes with the last one. A dispenser with
/// shears cuts the lead of a boat in front of it.
#[test]
fn a_dispenser_cuts_a_boat_off_its_knot() {
    let mut p = world("m05-boat-knot");
    let boat = boat(&mut p, [3.5, G, 0.5]);
    let cow = spawn(&mut p, Kind::Cow, [5.5, G, 3.5]);
    let fence = [5, -60, 0];
    run(&mut p, "setblock 5 -60 0 minecraft:oak_fence");
    let shears = "{Items:[{Slot:0b,id:\"minecraft:shears\",count:1}]}";
    run(&mut p, &format!("setblock 2 -60 0 minecraft:dispenser[facing=east]{shears}"));
    let knot = p.s.knot_create(fence);
    let lead = || Some(Leash::new(Some(Holder::Knot(knot)), Anchor::Pos(fence)));
    p.s.mobs.get_mut(cow).expect("cow").leash = lead();
    with_boat(&mut p.s, boat, |_, c| c.leash = lead());
    with_mob(&mut p.s, cow, |s, m| s.leash_drop(m, true, true));
    assert_eq!(p.s.knot_at(fence), Some(knot), "the boat still hangs from it");
    p.s.mobs.rec.vib.log.clear();
    let _ = p.take_events();
    let dispenser = [2, -60, 0];
    let state = p.s.get(dispenser);
    p.s.dispense_from(state, dispenser);
    assert_eq!(p.s.cart_ref(boat).map(|c| c.leash.is_some()), Some(false), "cut");
    assert_eq!(leads_dropped(&p.s), 2);
    assert_eq!(p.s.knot_at(fence), None, "nothing hangs from the knot any more");
    let events = p.take_events();
    assert_eq!(heard(&p, &events, "minecraft:item.shears.snip").len(), 1);
    let cuts = p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:shear" && e.2.is_none()).count();
    assert_eq!(cuts, 1, "event without an author");
}

/// A rocket used while gliding breaks every lead the player holds, animals and boats, with the sound
/// of a lead that snaps, not the one of shears. Before: they stayed held.
#[test]
fn a_rocket_used_while_gliding_breaks_the_leads() {
    let mut p = world("m05-rocket");
    let boat = boat(&mut p, [3.5, G, 0.5]);
    let cow = spawn(&mut p, Kind::Cow, [3.5, G, 3.5]);
    let me = Anchor::Uuid(p.s.uuid);
    let lead = || Some(Leash::new(Some(Holder::Player), me));
    p.s.mobs.get_mut(cow).expect("cow").leash = lead();
    with_boat(&mut p.s, boat, |_, c| c.leash = lead());
    hold(&mut p, "minecraft:firework_rocket", 3);
    p.s.proj_use_item(0);
    assert_eq!((leads_dropped(&p.s), held_count(&p)), (0, 3), "on foot, a rocket is not used in the air");
    p.s.proj_player.fall_flying = true;
    for (broken, left) in [(1, 2), (0, 1)] {
        p.s.mobs.rec.vib.log.clear();
        let _ = p.take_events();
        assert!(p.s.proj_use_item(0), "rocket used");
        assert_eq!((leads_dropped(&p.s), held_count(&p)), (2, left));
        let events = p.take_events();
        assert_eq!(heard(&p, &events, "minecraft:item.lead.break").len(), broken);
        assert!(heard(&p, &events, "minecraft:item.shears.snip").is_empty());
        let cuts = p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:shear").map(|e| e.2.is_none());
        assert_eq!(cuts.collect::<Vec<_>>(), vec![true; broken], "event without an author");
    }
    assert!(p.s.mob_ref(cow).is_some_and(|m| m.leash.is_none()));
    assert!(p.s.cart_ref(boat).is_some_and(|c| c.leash.is_none()));
}

/// The lead of a boat is saved and found again, and the holder with it.
#[test]
fn the_lead_of_a_boat_is_saved() {
    let mut p = world("m05-boat-saved");
    let boat = boat(&mut p, [3.5, G, 0.5]);
    for anchor in [Anchor::Uuid(p.s.uuid), Anchor::Pos([5, -60, 0])] {
        let saved = with_boat(&mut p.s, boat, |s, c| {
            c.leash = Some(Leash::new(Some(Holder::Player), anchor));
            s.cart_to_nbt(c)
        });
        let mut read = p.s.cart_from_nbt(&saved).expect("boat read back");
        let waiting = read.leash.as_deref().expect("lead read back");
        assert_eq!((waiting.holder, waiting.anchor), (None, anchor));
        p.s.boat_leash_tick(&mut read);
        let found = read.leash.as_deref().and_then(|l| l.holder);
        let knot = p.s.knot_at([5, -60, 0]).map(Holder::Knot);
        assert_eq!(found, if matches!(anchor, Anchor::Uuid(_)) { Some(Holder::Player) } else { knot });
        assert!(found.is_some(), "holder found");
    }
}

// ---------- The lead of an animal that boards or changes world ----------

/// A cow on a lead that boards a boat loses its lead where it stood; a lead put on a cow in a boat
/// takes it out. Before: the cow kept its lead aboard, and the lead left it aboard.
#[test]
fn a_lead_and_a_seat_exclude_each_other() {
    let mut p = world("m05-lead-or-seat");
    let boat = boat(&mut p, [4.5, G, 0.5]);
    let stood = [4.5, G, 3.5];
    let cow = spawn(&mut p, Kind::Cow, stood);
    let me = Anchor::Uuid(p.s.uuid);
    with_boat(&mut p.s, boat, |s, c| {
        with_mob(s, cow, |s, m| {
            m.leash = Some(Leash::new(Some(Holder::Player), me));
            assert!(s.cart_mob_start_riding(c, m), "setup: the cow aboard");
        });
    });
    assert_eq!(p.s.mob_ref(cow).map(|m| m.leash.is_some()), Some(false), "no lead aboard");
    assert_eq!(leads_dropped(&p.s), 1);
    let lead = p.s.life.drops.iter().find(|d| d.stack.id == LEAD).expect("lead");
    assert!((lead.pos[2] - stood[2]).abs() < 0.5, "it falls where the cow stood: {:?}", lead.pos);

    hold(&mut p, LEAD, 1);
    assert!(p.s.player_interact(cow, 0));
    let m = p.s.mob_ref(cow).expect("cow");
    assert_eq!((m.mount.vehicle, leash::holder(m)), (None, Some(Holder::Player)), "out of the boat, on the lead");
    assert_eq!(p.s.cart_ref(boat).map(|c| c.passengers.len()), Some(0), "the boat is empty");
}

/// A cow held by the player that goes to another world waits there for its player: 100 ticks, then
/// its lead falls; the player who comes meanwhile holds it again. The home the lead gave it travels
/// too and outlives the lead (quirk of the game). Before: it kept its holder across worlds.
#[test]
fn a_leashed_animal_waits_for_its_player_in_the_other_world() {
    for player_comes in [false, true] {
        let mut p = world(if player_comes { "m05-lead-follows" } else { "m05-lead-waits" });
        on_portal(&mut p, "minecraft:cow", "");
        let cow = last_mob(&p, Kind::Cow);
        let me = Anchor::Uuid(p.s.uuid);
        let age = 4321;
        let home = Some(([5, -60, 5], 5));
        let m = p.s.mobs.get_mut(cow).expect("cow");
        (m.leash, m.tick_count) = (Some(Leash::new(Some(Holder::Player), me)), age);
        m.leash.as_deref_mut().expect("lead").home = home;
        p.s.mobs_portal_tick();
        assert_eq!(leads_dropped(&p.s), 0, "the lead goes with it");
        let tick = |s: &mut Server, waited: i32| {
            with_mob(s, cow, |s, m| {
                m.tick_count = age + waited;
                s.leash_tick(m);
                m.leash.clone()
            })
        };
        let waiting = p.s.in_world(END, |s| tick(s, 1)).expect("lead kept");
        assert_eq!((waiting.holder, waiting.anchor), (None, me), "waiting for its player");
        let waiting = p.s.in_world(END, |s| tick(s, 100));
        assert!(waiting.is_some_and(|l| l.holder.is_none()), "still waiting after 100 ticks");
        if player_comes {
            p.s.change_dimension(arrival(END, [100.5, 49.0, 0.5]));
            let found = tick(&mut p.s, 101).expect("lead kept");
            assert_eq!(found.holder, Some(Holder::Player), "the player holds it again");
        } else {
            let dropped = p.s.in_world(END, |s| (tick(s, 101), leads_dropped(s)));
            assert_eq!(dropped, (None, 1), "given up");
            let kept = p.s.in_world(END, |s| s.mob_ref(cow).expect("cow").rec.restriction);
            assert_eq!(kept, home, "home kept without the lead");
        }
    }
}

/// The knot left by the only animal it held goes away, in the world left; the animal makes it again
/// where it arrives (quirk of the game).
#[test]
fn a_fence_knot_does_not_outlive_the_passage_of_its_animal() {
    let mut p = world("m05-knot");
    on_portal(&mut p, "minecraft:cow", "");
    run(&mut p, "setblock 5 -60 3 minecraft:oak_fence");
    let cow = last_mob(&p, Kind::Cow);
    let fence = [5, -60, 3];
    let knot = p.s.knot_create(fence);
    p.s.mobs.get_mut(cow).expect("cow").leash = Some(Leash::new(Some(Holder::Knot(knot)), Anchor::Pos(fence)));
    p.s.mobs_portal_tick();
    assert!(p.s.mob_ref(cow).is_none(), "setup: the cow passed");
    assert_eq!(p.s.knot_at(fence), None, "the knot is gone");
    let anchor = p.s.in_world(END, |s| s.mob_ref(cow).and_then(|m| m.leash.as_ref()).map(|l| (l.holder, l.anchor)));
    assert_eq!(anchor, Some((None, Anchor::Pos(fence))));
    p.s.in_world(END, |s| {
        with_mob(s, cow, |s, m| {
            m.set_pos([100.5, 49.0, 0.5]);
            s.leash_tick(m);
            assert_eq!(m.leash, None, "tied again to the place of the fence, too far: it snaps");
        });
        assert_eq!(leads_dropped(s), 1, "the lead falls there");
        assert_eq!(s.knot_at(fence), None, "and the new knot goes");
    });
}

/// A player who watches the end credits is out of its world: the animals it holds are let go, their
/// leads fall. Before: they stayed held until it reappeared.
#[test]
fn the_credits_let_go_of_the_animals_held() {
    let mut p = world("m05-credits-lead");
    let cow = spawn(&mut p, Kind::Cow, [2.5, G, 2.5]);
    let me = Anchor::Uuid(p.s.uuid);
    p.s.mobs.get_mut(cow).expect("cow").leash = Some(Leash::new(Some(Holder::Player), me));
    with_mob(&mut p.s, cow, |s, m| s.leash_tick(m));
    assert_eq!(leads_dropped(&p.s), 0, "setup: held");
    p.s.dims.won_game = true;
    with_mob(&mut p.s, cow, |s, m| {
        s.leash_tick(m);
        assert_eq!(m.leash, None, "let go");
    });
    assert_eq!(leads_dropped(&p.s), 1);
}

/// A lead taken off by a command: the client is told, a knot left without anything goes away, no lead
/// falls. Before: the client kept drawing the rope and the knot stayed on its fence.
#[test]
fn a_lead_removed_by_a_command_is_untied() {
    let mut p = world("m05-lead-command");
    let fence = [5, -60, 3];
    let (cow, boat) = (spawn(&mut p, Kind::Cow, [3.5, G, 1.5]), boat(&mut p, [3.5, G, 5.5]));
    run(&mut p, "setblock 5 -60 3 minecraft:oak_fence");
    for (id, name) in [(cow, "cow"), (boat, "oak_boat")] {
        let lead = Some(Leash::new(Some(Holder::Knot(p.s.knot_create(fence))), Anchor::Pos(fence)));
        if id == cow {
            p.s.mobs.get_mut(id).expect("cow").leash = lead;
        } else {
            p.s.cart_mut(id).expect("boat").leash = lead;
        }
        let _ = p.take_events();
        let told = run(&mut p, &format!("data remove entity @e[type=minecraft:{name},limit=1] leash"));
        assert_eq!(links_in(&told), [(id, 0)], "{name}: the client lets go");
        assert_eq!(p.s.knot_at(fence), None, "{name}: the knot goes");
        assert_eq!(leads_dropped(&p.s), 0, "{name}: nothing falls");
    }
    assert!(p.s.mob_ref(cow).is_some_and(|m| m.leash.is_none()));
    assert!(p.s.cart_ref(boat).is_some_and(|c| c.leash.is_none()));
}

// ---------- Portal delay of a mob born in a portal, or set by a command ----------

/// A zombified piglin born in a Nether portal stays on this side: it waits 300 ticks out of the
/// portal before it can take one, like something that has just come through. So does the chicken a
/// baby rides. Before: the portal it was born in took it to the Nether at once, mount included.
#[test]
fn a_piglin_born_in_a_portal_stays_there() {
    let mut p = world("m05-portal-born");
    run(&mut p, "fill 3 -61 3 6 -57 3 minecraft:obsidian");
    run(&mut p, "fill 4 -60 3 5 -58 3 minecraft:nether_portal[axis=x]");
    p.s.mobs.rng = crate::mobs::jrand::JRand::new(5);
    // Until a baby comes on a chicken (one birth in some 400).
    let mounted = |s: &Server| s.mobs.list.iter().find_map(|m| Some((m.id, m.mount.vehicle?)));
    let mut births = 0;
    while mounted(&p.s).is_none() {
        births += 1;
        assert!(births < 10_000, "setup: no rider");
        p.s.pig_spawn_structure(Kind::ZombifiedPiglin, [4, -60, 3]);
    }
    let (rider, chicken) = mounted(&p.s).expect("rider");
    assert_eq!(p.s.mob_ref(chicken).map(|m| m.kind), Some(Kind::Chicken), "setup: on a chicken");
    let born: Vec<i32> = p.s.mobs.list.iter().map(|m| m.id).collect();
    assert_eq!(born.len(), births + 1);
    assert!(born.iter().all(|&id| p.s.portal_cooldown(id) == 300), "delay at birth");
    p.s.mobs_portal_tick();
    assert!(born.iter().all(|&id| p.s.mob_ref(id).is_some()), "all still here");
    assert_eq!(p.s.portal_cooldown(chicken), 299, "delay started again by the portal, then counted");
    assert_eq!(p.s.mob_ref(rider).and_then(|m| m.mount.vehicle), Some(chicken), "still on it");
}

/// `data merge` of `PortalCooldown` sets the delay a portal looks at, and zero ends it. Before: the
/// command changed nothing on mobs, minecarts and boats.
#[test]
fn a_command_sets_the_portal_delay() {
    let mut p = world("m05-delay-command");
    run(&mut p, "setblock 3 -60 3 minecraft:end_portal");
    for (kind, minecart) in [("pig", false), ("minecart", true)] {
        summon_in_portal(&mut p, &format!("minecraft:{kind}"), "");
        let id = if minecart { last_vehicle(&p) } else { last_mob(&p, Kind::Pig) };
        let here = |s: &Server| s.mob_ref(id).is_some() || s.cart_ref(id).is_some();
        let merge = |p: &mut Probe, delay: i32| {
            run(p, &format!("data merge entity @e[type=minecraft:{kind},limit=1] {{PortalCooldown:{delay}}}"));
            assert_eq!(p.s.portal_cooldown(id), delay, "{kind}");
            p.s.mobs_portal_tick();
            p.s.carts_portal_tick();
        };
        merge(&mut p, 50);
        assert!(here(&p.s), "{kind}: waits");
        merge(&mut p, 0);
        assert!(!here(&p.s), "{kind}: passes");
    }
}

// ---------- Portal delay of a mob that changes form ----------

/// The new form of a mob waits as long as the old one before a portal takes it, and so do the parts
/// of a cube. Before: a hoglin turned near its portal went back at once.
#[test]
fn a_new_form_keeps_the_portal_delay() {
    let mut p = world("m05-conversion");
    let hoglin = spawn(&mut p, Kind::Hoglin, [4.5, G, 4.5]);
    p.s.dims.ents.insert(hoglin, EntPortal { cooldown: 200, proc: None });
    let zoglin = with_mob(&mut p.s, hoglin, |s, m| s.converted(m, Kind::Zoglin, true, false));
    assert_eq!(p.s.portal_cooldown(zoglin.id), 200);

    let slime = spawn(&mut p, Kind::Slime, [8.5, G, 8.5]);
    p.s.dims.ents.insert(slime, EntPortal { cooldown: 150, proc: None });
    with_mob(&mut p.s, slime, |s, m| {
        m.cube.size = 2;
        s.cube_split(m);
    });
    let small: Vec<i32> =
        p.s.mobs.list.iter().filter(|m| m.kind == Kind::Slime && m.id != slime).map(|m| m.id).collect();
    assert!(small.len() >= 2, "setup: split into {}", small.len());
    assert!(small.iter().all(|&id| p.s.portal_cooldown(id) == 150), "delay of the parts");
}

// ---------- End credits ----------

/// The player who has seen the credits is counted as gone from the End to the surface, wherever it
/// reappears, and the way into the Nether it came by is not forgotten. Before: the world it
/// reappeared in was counted.
#[test]
fn the_credits_count_as_a_return_to_the_surface() {
    let mut p = world("m05-credits-criterion");
    let to = |dim: &str| {
        let conditions = json!({ "from": "minecraft:the_end", "to": dim });
        json!({ "criteria": { "c": { "trigger": "minecraft:changed_dimension", "conditions": conditions } } })
    };
    let (surface, nether) = ("test:surface", "test:nether");
    let raw = BTreeMap::from([(surface.to_owned(), to(OVERWORLD)), (nether.to_owned(), to(NETHER))]);
    p.s.prog.reload(std::sync::Arc::new(crate::progress::Tree::build(raw)));
    p.s.in_world(NETHER, |s| s.load_now(&[(0, 0)]));
    // Something to replace, whatever the terrain there.
    for block in ["stone", "air"] {
        run(&mut p, &format!("execute in minecraft:the_nether run fill 3 99 3 5 103 5 minecraft:{block}"));
    }
    p.s.life.vit.respawn = Some((NETHER.to_owned(), [4, 100, 4], 0.0, 0.0, true));
    p.s.change_dimension(arrival(END, [100.5, 49.0, 0.5]));
    p.s.dims.entered_nether = Some([1.0, 2.0, 3.0]);
    p.s.respawn_after_credits();
    assert_eq!(p.s.dim.name, NETHER, "setup: reappears in the Nether");
    let done = |id: &str| p.s.prog.done(p.s.prog.tree.get(id).expect("advancement"));
    assert!(done(surface), "End to surface");
    assert!(!done(nether), "not End to Nether");
    assert_eq!(p.s.dims.entered_nether, Some([1.0, 2.0, 3.0]), "way in kept");
}
