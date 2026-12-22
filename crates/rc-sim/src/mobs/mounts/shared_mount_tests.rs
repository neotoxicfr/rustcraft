//! Mounts on a fresh flat world, with other players around: a mount inventory open for two
//! players, a llama's spit on a guest of the local network, the trader's llama's targets, the
//! llama a caravan joins, the drop chances saved, the step sounds. The 26.3 data cache and the
//! client jar are required (absent: FAILURE).

use rc_client::Event;
use rc_proto_v777::play::SoundRef;

use super::super::jrand::JRand;
use super::super::leash::{Anchor, Holder, Leash};
use super::super::mob::{Ent, Mob, Passenger};
use super::super::species::Kind;
use super::llama::Spit;
use super::{BODY, FLAG_TAME, SADDLE};
use crate::blocks::probe::Probe;
use crate::dims::{NETHER, OVERWORLD};
use crate::lan::ctx::PlayerCtx;
use crate::other_dimension_send_tests::new_world;
use crate::player::Stack;
use crate::server::Server;

/// Feet height of a mob standing on the flat ground.
const GROUND: f64 = -60.0;
/// Main hand slot of a mount's window for its saddle.
const SADDLE_SLOT: i16 = 0;
const QUICK_MOVE: i32 = 1;

/// Flat world, the chunks within two of the origin complete (its entities tick).
fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    let around: Vec<(i32, i32)> = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))).collect();
    p.s.load_now(&around);
    let _ = p.take_events();
    p
}

fn guest(s: &Server) -> &PlayerCtx {
    s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_deref()).expect("guest state")
}

fn guest_mut(s: &mut Server) -> &mut PlayerCtx {
    s.lan.as_mut().and_then(|l| l.guests[0].ctx.as_deref_mut()).expect("guest state")
}

/// Puts a mob without AI in the world, `setup` applied first.
fn put(p: &mut Probe, kind: Kind, pos: [f64; 3], setup: impl FnOnce(&mut Mob)) -> i32 {
    let mut m = p.s.new_mob(kind, pos, 0.0);
    m.no_ai = true;
    setup(&mut m);
    let id = m.id;
    p.s.add_mob(m);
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

fn stack(id: &str) -> Option<Stack> {
    Some(Stack { id: id.into(), count: 1, components: None })
}

// ---------- Inventory open for two players ----------

fn saddled_horse(p: &mut Probe, pos: [f64; 3]) -> i32 {
    put(p, Kind::Horse, pos, |m| {
        m.mount.set_flag(FLAG_TAME, true);
        m.equipment[SADDLE] = stack("minecraft:saddle");
    })
}

fn open_menu(s: &mut Server, mount: i32) {
    with_mob(s, mount, |s, m| s.open_mount_menu(m));
    assert!(s.life.menu.is_some(), "mount inventory not opened");
}

/// The installed player takes the saddle of the open mount inventory by quick move.
fn quick_move_the_saddle(s: &mut Server) {
    let window = s.current_window();
    s.on_click(window, 0, SADDLE_SLOT, 0, QUICK_MOVE, Vec::new(), None);
}

fn saddles_held(slots: &[Option<Stack>]) -> usize {
    slots.iter().flatten().filter(|s| s.id == "minecraft:saddle").count()
}

fn saddle_of(p: &Probe, mount: i32) -> Option<&Stack> {
    p.s.mob_ref(mount).expect("mount").equipment[SADDLE].as_ref()
}

/// The host and a guest have the same saddled horse open, and the guest takes the saddle.
fn guest_takes_the_saddle_of_an_open_horse(tag: &str) -> (Probe, i32) {
    let mut p = world(tag);
    let _link = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [2.5, GROUND, 0.5]);
    let horse = saddled_horse(&mut p, [0.5, GROUND, 2.5]);
    open_menu(&mut p.s, horse);
    p.s.as_player(Some(0), |s| {
        open_menu(s, horse);
        quick_move_the_saddle(s);
    });
    assert_eq!(saddles_held(&guest(&p.s).slots), 1, "setup: the guest took the saddle");
    assert!(saddle_of(&p, horse).is_none(), "setup: the horse lost its saddle");
    (p, horse)
}

/// The host closes its own window in the same tick, before anything told it: the horse stays
/// without the saddle the guest took. Before: the window's old copy was written back at closing,
/// and the saddle existed twice.
#[test]
fn closing_a_stale_mount_inventory_does_not_bring_the_saddle_back() {
    let (mut p, horse) = guest_takes_the_saddle_of_an_open_horse("mount-menu-stale-close");
    p.s.close_menu(false);
    assert!(saddle_of(&p, horse).is_none(), "the closed window put the saddle back on the horse");
    p.s.lan_close();
}

/// The host's window shows the saddle gone at the next send. Before: it kept its first copy.
#[test]
fn an_open_mount_inventory_follows_what_another_player_takes() {
    let (mut p, _horse) = guest_takes_the_saddle_of_an_open_horse("mount-menu-follow");
    p.s.broadcast_menus();
    let shown = p.s.life.menu.as_ref().expect("host's window").own[0].clone();
    assert!(shown.is_none(), "the host's window still shows {shown:?}");
    p.s.lan_close();
}

/// The host quick-moves the slot its window still shows full: nothing is there any more. Before:
/// it took a second saddle out of its old copy.
#[test]
fn a_click_in_a_stale_mount_inventory_takes_what_the_mount_carries() {
    let (mut p, horse) = guest_takes_the_saddle_of_an_open_horse("mount-menu-stale-click");
    quick_move_the_saddle(&mut p.s);
    assert_eq!(saddles_held(&p.s.slots), 0, "the host took a saddle that is no longer there");
    assert!(saddle_of(&p, horse).is_none(), "the click put the saddle back on the horse");
    p.s.lan_close();
}

/// Alone in the inventory, a click still reaches the mount and closing keeps it.
#[test]
fn a_saddle_taken_by_its_only_viewer_stays_taken_after_closing() {
    let mut p = world("mount-menu-alone");
    let horse = saddled_horse(&mut p, [0.5, GROUND, 2.5]);
    open_menu(&mut p.s, horse);
    quick_move_the_saddle(&mut p.s);
    p.s.close_menu(false);
    assert_eq!(saddles_held(&p.s.slots), 1, "saddle taken");
    assert!(saddle_of(&p, horse).is_none(), "saddle still on the horse");
}

/// The inventory of a mount 8 blocks away: too far for a survival player's reach (3 + 4), within
/// that of a player whose entity reach was raised to 10. Before: the attribute was not read.
#[test]
fn mount_inventory_stays_open_within_the_players_reach() {
    let mut p = world("mount-menu-reach");
    let horse = saddled_horse(&mut p, [0.5, GROUND, 9.2]);
    open_menu(&mut p.s, horse);
    p.s.mount_menu_tick();
    assert!(p.s.life.menu.is_none(), "open beyond the default reach");

    let mut me = p.s.player_source();
    me.level = 4;
    let raised = p.s.perform(me, "attribute @s minecraft:entity_interaction_range base set 10").0;
    assert!(raised, "setup: reach raised");
    open_menu(&mut p.s, horse);
    p.s.mount_menu_tick();
    assert!(p.s.life.menu.is_some(), "closed within the raised reach");
}

// ---------- Llama spit and the other players ----------

/// A spit of llama `owner` flying east, through a player standing at x = 2.5, z = 0.5.
fn spit_at_the_guest(owner: i32, left_owner: bool) -> Spit {
    Spit {
        id: 990_000,
        owner,
        pos: [1.0, GROUND + 1.0, 0.5],
        vel: [3.0, 0.0, 0.0],
        yaw: 0.0,
        pitch: 0.0,
        rng: JRand::new(7),
        removed: false,
        left_owner,
        tick: 5,
        rank: 0,
        kept: Default::default(),
    }
}

/// World with a guest at x = 2.5 and a llama; the host 10 blocks aside.
fn guest_and_llama(tag: &str) -> (Probe, i32) {
    let mut p = world(tag);
    let _link = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [2.5, GROUND, 0.5]);
    guest_mut(&mut p.s).game_mode = 0;
    p.s.pos = [0.5, GROUND, 10.5];
    let llama = put(&mut p, Kind::Llama, [-6.5, GROUND, 0.5], |_| {});
    (p, llama)
}

/// A spit crossing a guest hurts it by 1, the host untouched. Before: only the player installed
/// for the walk of the entities could be hit, the spit flew through the others.
#[test]
fn a_spit_hits_another_player() {
    let (mut p, llama) = guest_and_llama("spit-guest");
    let before = guest(&p.s).vit.health;
    p.s.mobs.mounts.spits.push(spit_at_the_guest(llama, true));
    p.s.spits_tick();
    assert_eq!(guest(&p.s).vit.health, before - 1.0, "guest crossed by the spit");
    assert_eq!(p.s.life.vit.health, 20.0, "host aside");
    p.s.lan_close();
}

/// Neither a guest in another world, nor a spectator, nor a dead one stops a spit at the same place.
#[test]
fn a_spit_flies_through_guests_it_cannot_meet() {
    let (mut p, llama) = guest_and_llama("spit-guest-elsewhere");
    for (what, world, game_mode, dead) in
        [("in the Nether", NETHER, 0, false), ("spectator", OVERWORLD, 3, false), ("dead", OVERWORLD, 0, true)]
    {
        let c = guest_mut(&mut p.s);
        c.client_world = world.into();
        c.game_mode = game_mode;
        c.vit.dead = dead;
        let before = guest(&p.s).vit.health;
        p.s.mobs.mounts.spits.clear();
        p.s.mobs.mounts.spits.push(spit_at_the_guest(llama, true));
        p.s.spits_tick();
        assert_eq!(guest(&p.s).vit.health, before, "guest hit: {what}");
        assert!(!p.s.mobs.mounts.spits.first().expect("spit").removed, "spit stopped: {what}");
    }
    p.s.lan_close();
}

/// Until its spit has left it, the llama does not hit the guest riding it.
#[test]
fn a_spit_spares_the_guest_riding_the_llama() {
    let (mut p, llama) = guest_and_llama("spit-guest-rider");
    let rider = Passenger::Player(guest(&p.s).player_id);
    with_mob(&mut p.s, llama, |_, m| m.mount.passengers.push(rider));
    let before = guest(&p.s).vit.health;
    p.s.mobs.mounts.spits.push(spit_at_the_guest(llama, false));
    p.s.spits_tick();
    assert_eq!(guest(&p.s).vit.health, before, "rider hit by its own llama");
    assert!(!p.s.mobs.mounts.spits.first().expect("spit").left_owner, "left the llama while on its rider");
    p.s.lan_close();
}

// ---------- Targets of the trader's llama ----------

/// Target of the trader's llama after `ticks` ticks of it, stopping at the first one found.
fn target_within(p: &mut Probe, llama: i32, ticks: usize) -> Option<Ent> {
    (0..ticks).find_map(|_| {
        with_mob(&mut p.s, llama, |s, m| {
            s.tick_mob(m);
            m.target
        })
    })
}

/// The trader's llama leaves a zombified piglin alone, like the game, and aims at a zombie.
/// Before: every species of the zombie tag was a target.
#[test]
fn a_trader_llama_ignores_zombified_piglins() {
    let mut p = world("trader-llama-targets");
    let llama = put(&mut p, Kind::TraderLlama, [0.5, GROUND, 0.5], |m| {
        m.no_ai = false;
        m.rng = JRand::new(11);
    });
    p.s.pos = [20.5, GROUND, 20.5];
    let piglin = put(&mut p, Kind::ZombifiedPiglin, [4.5, GROUND, 0.5], |_| {});
    // One search in ten ticks at most: a target it may have is found long before.
    assert_eq!(target_within(&mut p, llama, 400), None, "target taken with only zombified piglin {piglin} around");
    let zombie = put(&mut p, Kind::Zombie, [0.5, GROUND, 4.5], |_| {});
    assert_eq!(target_within(&mut p, llama, 400), Some(Ent::Mob(zombie)), "zombie not aimed at");
}

// ---------- Caravan ----------

fn hold_on_a_lead(m: &mut Mob) {
    let leash = Leash { holder: Some(Holder::Player), anchor: Anchor::Uuid(1), angular: 0.0, home: None };
    m.leash = Some(Box::new(leash));
}

/// Head of the caravan that llama `id` joins, if it joins one.
fn joins(p: &mut Probe, id: i32) -> Option<i32> {
    with_mob(&mut p.s, id, |s, m| s.caravan_can_use(m).then(|| m.mount.caravan_head.expect("head")))
}

/// Among leashed llamas, the nearest is followed (the last met at equal distance), without
/// allocating; the last llama of a caravan is preferred even farther; one already followed never.
#[test]
fn a_llama_joins_the_end_of_a_caravan_before_a_leashed_one() {
    let mut p = world("caravan-choice");
    let at = |x: f64, z: f64| [x, GROUND, z];
    let lone = put(&mut p, Kind::Llama, at(0.5, 0.5), |_| {});
    let far = put(&mut p, Kind::Llama, at(-5.5, 0.5), hold_on_a_lead);
    let _first_met = put(&mut p, Kind::Llama, at(4.5, 0.5), hold_on_a_lead);
    let last_met = put(&mut p, Kind::Llama, at(0.5, 4.5), hold_on_a_lead);
    let _cow = put(&mut p, Kind::Cow, at(3.5, 0.5), hold_on_a_lead);

    let leave = |p: &mut Probe, head: i32| {
        with_mob(&mut p.s, lone, |_, m| m.mount.caravan_head = None);
        with_mob(&mut p.s, head, |_, m| m.mount.caravan_tail = None);
    };
    assert_eq!(joins(&mut p, lone), Some(last_met), "nearest leashed llama");
    leave(&mut p, last_met);

    // A second llama follows the far one: it ends a caravan, and wins although farther.
    let end = put(&mut p, Kind::Llama, at(-7.5, 0.5), |m| m.mount.caravan_head = Some(far));
    with_mob(&mut p.s, far, |_, m| m.mount.caravan_tail = Some(end));
    assert_eq!(joins(&mut p, lone), Some(end), "end of the caravan");
    leave(&mut p, end);

    // Too near to start walking: the search alone.
    let _close = put(&mut p, Kind::Llama, at(0.5, 2.0), |m| m.mount.caravan_head = Some(far));
    let (joined, allocations) = with_mob(&mut p.s, lone, |s, m| {
        let before = crate::test_alloc::allocations();
        (s.caravan_can_use(m), crate::test_alloc::allocations() - before)
    });
    assert!(!joined, "a llama within 2 blocks is not followed");
    assert_eq!(allocations, 0, "allocations of a caravan search");
}

// ---------- Save ----------

/// Every drop chance of a mount comes back from its save. Before: as soon as the saddle or the
/// armor was sure to drop, the other chances were lost (`body:0f` dropped at 8.5 % again).
#[test]
fn drop_chances_of_a_mount_survive_the_save() {
    let horse = || Mob::new(Kind::Horse, 1, 0, [0.0; 3], 0.0, JRand::new(1));
    let mut m = horse();
    m.drop_chance[SADDLE] = 2.0;
    m.drop_chance[BODY] = 0.0;
    m.drop_chance[0] = 0.5;
    let mut back = horse();
    back.load(&m.save());
    assert_eq!(back.drop_chance, m.drop_chance);
}

// ---------- Step sounds ----------

/// Sounds sent by one step of horse `id` on block `on`: name, volume, pitch.
fn step(p: &mut Probe, id: i32, on: [i32; 3]) -> Vec<(String, f32, f32)> {
    let _ = p.take_events();
    assert!(with_mob(&mut p.s, id, |s, m| s.mount_step_sound(m, on)), "step not handled by the mount");
    let events = p.take_events();
    let registry = p.s.data.registry("minecraft:sound_event").expect("sound registry");
    let sounds = events.iter().filter_map(|e| match e {
        Event::Sound(s) => Some(match &s.sound {
            SoundRef::Id(i) => (registry.entries[*i as usize].clone(), s.volume, s.pitch),
            SoundRef::Named(n) => (n.clone(), s.volume, s.pitch),
        }),
        _ => None,
    });
    sounds.collect()
}

/// Steps of a riderless horse: wood rings, stone does not, snow on top hides what it covers (its
/// own volume and pitch), no sound on a liquid.
#[test]
fn horse_steps_sound_like_the_ground() {
    let mut p = world("horse-steps");
    let horse = put(&mut p, Kind::Horse, [2.5, GROUND, 2.5], |_| {});
    let on = [2, -61, 2];
    let mut on_ground = |ground: &str, above: &str| {
        p.run(&format!("setblock 2 -61 2 {ground}\nsetblock 2 -60 2 {above}"));
        step(&mut p, horse, on)
    };
    let heard = |name: &str, volume: f32, pitch: f32| vec![(name.to_owned(), volume * 0.15, pitch)];
    assert_eq!(on_ground("minecraft:oak_planks", "minecraft:air"), heard("minecraft:entity.horse.step_wood", 1.0, 1.0));
    assert_eq!(
        on_ground("minecraft:diamond_block", "minecraft:air"),
        heard("minecraft:entity.horse.step", 1.0, 1.5),
        "metal keeps its higher pitch"
    );
    assert_eq!(
        on_ground("minecraft:oak_planks", "minecraft:snow"),
        heard("minecraft:entity.horse.step", 1.0, 1.0),
        "snow over wood"
    );
    assert_eq!(on_ground("minecraft:water", "minecraft:air"), Vec::new(), "liquid");
}
