//! Leftovers of the audit: the room test of a player aboard a boat, the teams and the damage that
//! does not go through a plain blow (dragon, pufferfish, cube, explosion), the yaw of a summoned
//! creature, the sizes and the drag of falling blocks, and what a spear does to the entities that
//! are no creature. Fresh flat world; the 26.3 data cache and the client jar are required (absent:
//! FAILURE).

use rc_proto::nbt::Nbt;
use rc_proto::varint::write_varint;

use crate::blocks::probe::Probe;
use crate::commands::ents::E;
use crate::minecart::{CKind, Cart};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::piglins::spear::ReachSegment;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::spear_objects::{ObjectKind, SpearObject};

/// Height of the feet on the ground of the flat world.
const G: f64 = -60.0;
/// Where the carrier of the spear stands, looking south.
const CARRIER: [f64; 3] = [0.5, G, 0.5];

/// The player at [`CARRIER`], in full health.
fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    assert_ne!(p.s.level.difficulty_id(), 0, "setup: monsters need a difficulty");
    run(&mut p, "gamerule minecraft:spawn_mobs false");
    p.s.pos = CARRIER;
    (p.s.yaw, p.s.pitch) = (0.0, 0.0);
    full_health(&mut p);
    p
}

fn full_health(p: &mut Probe) {
    let vit = &mut p.s.life.vit;
    (vit.health, vit.food, vit.exhaustion, vit.cooldown, vit.dead) = (20.0, 20, 0.0, 0, false);
    p.s.mobs.player_hurt_by = None;
}

fn spawn(p: &mut Probe, kind: Kind, pos: [f64; 3]) -> i32 {
    let mut m = p.s.new_mob(kind, pos, 0.0);
    m.tick_count = 100;
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn boat_at(id: i32, pos: [f64; 3]) -> Cart {
    let oak = crate::boat::BoatType::from_name("minecraft:oak_boat").expect("a boat type");
    Cart::new(CKind::Boat(oak), id, pos)
}

/// `summon minecraft:<what>`, the id of the entity.
fn summon(p: &mut Probe, what: &str) -> i32 {
    let before = p.s.next_entity;
    run(p, &format!("summon minecraft:{what}"));
    let new = |e: &E| p.s.ent_id(*e) > before;
    let born = p.s.all_ents().into_iter().find(new).map(|e| p.s.ent_id(e));
    let blocks = p.s.bs.entities.list.iter().map(|e| e.id);
    let crystals = p.s.mobs.end.crystals.iter().map(|c| c.id);
    born.or_else(|| blocks.chain(crystals).find(|&id| id > before)).expect("summoned")
}

/// Nothing left but the player.
fn clear(p: &mut Probe) {
    let src = p.s.server_source();
    let _ = p.s.perform(src, "kill @e[type=!player]"); // refused when nothing is left
    p.s.bs.entities.list.clear();
}

fn put_in_team(p: &mut Probe, team: &str, uuid: u128) {
    assert!(p.s.cmd.scores.join_team(&crate::nbtio::uuid_text(uuid), team));
}

// ---------- A player aboard a boat ----------

/// The room test made for a player leaves out the boat it sits in, not another one. Fails on the
/// code before (its own boat blocked it: the player took the lower pose, and its moves aboard were
/// judged against the boat).
#[test]
fn the_boat_of_a_player_does_not_take_its_room() {
    let mut p = world("m43-room");
    let mut own = boat_at(900_431, CARRIER);
    assert!(p.s.player_start_riding_cart(&mut own), "setup: the player boards");
    let inside = own.bbox();
    p.s.cart_add(own);
    let room = p.s.room_for_player();
    assert!(p.s.room_free(room, &inside), "its own boat");
    let other = boat_at(900_432, [4.5, G, 0.5]);
    let beside = other.bbox();
    p.s.cart_add(other);
    assert!(!p.s.room_free(p.s.room_for_player(), &beside), "another boat");
}

// ---------- Teams ----------

/// A dragon, a puffed pufferfish, a slime and a creeper of the team of the player and of a zombie:
/// without friendly fire their wings, bite, sting, contact and explosion hurt neither, and still
/// push; with it (or for the dragon in no team) they hurt. Fails on the code before (always hurt).
#[test]
fn members_of_a_team_without_friendly_fire_do_not_hurt_each_other() {
    let mut p = world("m43-teams");
    run(&mut p, "team add red");
    let name = p.s.name.clone();
    run(&mut p, &format!("team join red {name}"));
    let zombie = spawn(&mut p, Kind::Zombie, CARRIER);
    let uuid = p.s.mob_ref(zombie).expect("zombie").uuid;
    put_in_team(&mut p, "red", uuid);
    let area = p.s.player_aabb();

    // What each contact did to the player and to the zombie: hurt, hurt, zombie pushed.
    let contact = |p: &mut Probe, f: &mut dyn FnMut(&mut Probe)| {
        full_health(p);
        let z = p.s.mobs.get_mut(zombie).expect("zombie");
        z.set_pos(CARRIER);
        (z.health, z.vel, z.damage_cooldown, z.last_hurt_by_mob) = (20.0, [0.0; 3], 0, None);
        p.s.mobs.player_ticks = 100;
        f(p);
        let z = p.s.mob_ref(zombie).expect("zombie");
        (p.s.life.vit.health < 20.0, z.health < 20.0, z.vel != [0.0; 3])
    };

    let mut dragon = p.s.new_mob(Kind::EnderDragon, [0.5, -50.0, 0.5], 0.0);
    let mut fish = p.s.new_mob(Kind::Pufferfish, CARRIER, 0.0);
    fish.sea.puff = 2;
    let creeper = p.s.new_mob(Kind::Creeper, [0.5, G, 3.5], 0.0);
    let mut slime = p.s.new_mob(Kind::Slime, CARRIER, 0.0);
    slime.set_size(2, true);
    for friendly_fire in [false, true] {
        run(&mut p, &format!("team modify red friendlyFire {friendly_fire}"));
        for in_team in [false, true] {
            for m in [&dragon, &fish, &creeper, &slime] {
                let who = crate::nbtio::uuid_text(m.uuid);
                if in_team {
                    p.s.cmd.scores.join_team(&who, "red");
                } else {
                    p.s.cmd.scores.leave_team(&who);
                }
            }
            let hurts = friendly_fire || !in_team;
            let what = format!("friendly fire {friendly_fire}, in the team {in_team}");
            let mut state = dragon.end.dragon.take().expect("dragon");
            state.set_phase(crate::mobs::end::phases::Phase::HoldingPattern);
            state.parts = [[-3.5, G, 0.5]; 8];
            let wings = contact(&mut p, &mut |p| {
                p.s.dragon_knockback_targets(&mut dragon, &mut state, area, vec![zombie]);
            });
            assert_eq!(wings, (hurts, hurts, true), "wings, {what}");
            let bite = contact(&mut p, &mut |p| p.s.dragon_bite(&mut dragon, &mut state, area));
            assert_eq!((bite.0, bite.1), (hurts, hurts), "bite, {what}");
            dragon.end.dragon = Some(state);

            let blast = contact(&mut p, &mut |p| {
                let center = [0.5, G + 0.5, 3.5];
                p.s.explode_core(Some(&creeper), Some(Ent::Mob(creeper.id)), None, center, 2.5, false, "minecraft:explosion");
            });
            assert_eq!(blast, (hurts, hurts, true), "explosion, {what}");

            let sting = contact(&mut p, &mut |p| crate::mobs::sealife::fish::puff_touch(&mut p.s, &mut fish));
            assert_eq!(sting.1, hurts, "sting of a creature, {what}");
            for m in [&mut fish, &mut slime] {
                let id = m.id;
                let lent = std::mem::replace(m, p.s.new_mob(Kind::Cow, CARRIER, 0.0));
                p.s.add_mob(lent);
                let touch = contact(&mut p, &mut |p| {
                    p.s.pufferfish_player_touch();
                    p.s.cubes_player_touch();
                });
                assert_eq!(touch.0, hurts, "contact of {:?}, {what}", p.s.mob_ref(id).expect("mob").kind);
                let i = p.s.mob_index(id).expect("mob");
                *m = *p.s.mobs.list.take(i).expect("mob");
            }
        }
    }
}

// ---------- Commands and falling blocks ----------

/// A creature summoned without a `Rotation` faces south, head and body with it, with or without a
/// compound. Fails on the code before (a random yaw, in radians).
#[test]
fn a_summoned_creature_faces_south() {
    let mut p = world("m43-summon");
    for what in ["cow 6.5 -60 6.5", "cow 6.5 -60 6.5 {NoAI:1b}", "zombie 6.5 -60 6.5 {Tags:[\"a\"]}"] {
        for _ in 0..3 {
            let id = summon(&mut p, what);
            let m = p.s.mob_ref(id).expect("creature");
            assert_eq!((m.yaw, m.head_yaw, m.body_yaw, m.pitch), (0.0, 0.0, 0.0, 0.0), "{what}");
        }
    }
    let id = summon(&mut p, "cow 6.5 -60 6.5 {Rotation:[90f,10f]}");
    let m = p.s.mob_ref(id).expect("cow");
    assert_eq!((m.yaw, m.pitch), (90.0, 10.0), "its own rotation");
}

/// A falling block and primed TNT slow down by 0.98 in single precision, and are that wide and
/// high. Fails on the code before (in double precision: the server and its clients then disagree by
/// a hair on every fall).
#[test]
fn falling_blocks_count_in_single_precision() {
    let mut p = world("m43-falling");
    let sand = summon(&mut p, "falling_block 8.5 -40 8.5 {BlockState:{Name:\"minecraft:sand\"},Time:1}");
    let tnt = summon(&mut p, "tnt 10.5 -40 8.5 {fuse:80}");
    p.tick();
    for id in [sand, tnt] {
        let e = p.s.bs.entities.list.iter().find(|e| e.id == id).expect("in the air");
        assert_eq!(e.vel[1], -0.04 * f64::from(0.98f32));
    }
    assert_eq!(crate::blocks::entities::FALLING_SIZE, f64::from(0.98f32));
}

// ---------- The spear and what is no creature ----------

fn spear() -> Stack {
    Stack { id: "minecraft:iron_spear".into(), count: 1, components: None }
}

/// The player at [`CARRIER`], in full health, its spear charged, looking at the point `at`.
fn ready_to_stab(p: &mut Probe, at: [f64; 3]) {
    full_health(p);
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = Some(spear());
    p.s.equipment_tick();
    p.s.mobs.attack_ticker = 100;
    p.s.mobs.player_vel = [0.0; 3];
    p.s.pitch = pitch_to(p.s.player_eye_y(), at);
}

/// Pitch, looking south from the height `eye` above the carrier, of the point `at`.
fn pitch_to(eye: f64, at: [f64; 3]) -> f32 {
    (eye - at[1]).atan2(at[2] - CARRIER[2]).to_degrees() as f32
}

/// `player_action` 8 (stab) as the client sends it, read by the server.
fn send_stab(p: &mut Probe) {
    let mut pkt = Vec::new();
    write_varint(&mut pkt, p.s.peer.ids().player_action);
    write_varint(&mut pkt, 8);
    pkt.extend(0i64.to_be_bytes());
    pkt.push(0);
    write_varint(&mut pkt, 0);
    assert!(p.s.life_packet(&pkt), "stab packet not handled");
}

fn kept(p: &Probe, id: i32) -> Option<&Nbt> {
    p.s.other(id)
}

fn motion(p: &Probe, id: i32) -> [f64; 3] {
    kept(p, id).and_then(|e| crate::nbtio::motion(e.get("Motion"))).unwrap_or_default()
}

fn vehicle(p: &Probe, id: i32) -> &Cart {
    p.s.cart_ref(id).expect("vehicle")
}

fn velocity(p: &Probe, id: i32) -> [f64; 3] {
    p.s.bs.entities.list.iter().find(|e| e.id == id).expect("still there").vel
}

/// The base push of a stab toward the south.
fn pushed_south() -> [f64; 3] {
    [0.0, 0.1, f64::from(0.4f32)]
}

/// Stab of the player on the entity `what`, 3 blocks ahead: true if it touched it (it then tires the
/// player). `aim`: height looked at above the ground.
fn stab_touches(p: &mut Probe, what: &str, nbt: &str, aim: f64) -> (i32, bool) {
    let id = summon(p, &format!("{what} 0.5 -60 3.5 {nbt}"));
    ready_to_stab(p, [0.5, G + aim, 3.5]);
    send_stab(p);
    (id, p.s.life.vit.exhaustion > 0.0)
}

/// The player's stab reaches vehicles, stands, mannequins, frames, interaction entities that answer
/// and TNT; not a falling block, an interaction entity without a response, nor what is invulnerable.
/// It hurts what can be hurt and pushes the rest. Fails on the code before (projectiles were the
/// only objects a spear met).
#[test]
fn a_stab_touches_what_is_no_creature() {
    let mut p = world("m43-stab");
    p.s.time = 100; // a stand compares the time with its last blow
    for what in ["oak_boat", "minecart"] {
        let (id, touched) = stab_touches(&mut p, what, "{}", 0.3);
        assert!(touched, "{what}");
        let c = vehicle(&p, id);
        assert!(c.damage > 0.0 && c.hurt_time > 0, "{what} unhurt");
        assert_eq!(c.vel, pushed_south(), "{what}");
        clear(&mut p);
        let (id, touched) = stab_touches(&mut p, what, "{Invulnerable:1b}", 0.3);
        assert!(!touched && vehicle(&p, id).damage == 0.0, "invulnerable {what}");
        clear(&mut p);
    }

    let (id, touched) = stab_touches(&mut p, "mannequin", "{}", 1.0);
    let health = kept(&p, id).and_then(|e| crate::nbtio::float(e, "Health"));
    assert!(touched && health.is_some_and(|h| h < 20.0), "mannequin: {health:?}");
    assert!(motion(&p, id)[2] > 0.0, "mannequin not pushed");
    clear(&mut p);

    let (id, touched) = stab_touches(&mut p, "armor_stand", "{}", 1.0);
    assert!(touched && kept(&p, id).is_some(), "a first blow leaves the stand");
    ready_to_stab(&mut p, [0.5, G + 1.0, 3.5]);
    send_stab(&mut p);
    assert!(kept(&p, id).is_none(), "a second one right after breaks it");
    clear(&mut p);

    let frame = summon(&mut p, "item_frame 0 -60 3 {Facing:1b,block_pos:[I;0,-60,3]}");
    ready_to_stab(&mut p, [0.5, G + 0.03, 3.5]);
    send_stab(&mut p);
    assert!(kept(&p, frame).is_none(), "the frame stays");
    clear(&mut p);

    for response in [false, true] {
        let nbt = format!("{{width:1f,height:1f,response:{}b}}", u8::from(response));
        let (id, touched) = stab_touches(&mut p, "interaction", &nbt, 0.5);
        assert_eq!(touched, response, "interaction entity, response {response}");
        assert!(kept(&p, id).expect("interaction").get("attack").is_some(), "the blow recorded");
        clear(&mut p);
    }

    let (id, touched) = stab_touches(&mut p, "tnt", "{fuse:80}", 0.5);
    assert!(touched, "TNT");
    assert_eq!(velocity(&p, id), pushed_south(), "TNT");
    clear(&mut p);
    let (id, touched) =
        stab_touches(&mut p, "falling_block", "{BlockState:{Name:\"minecraft:sand\"},NoGravity:1b,Time:1}", 0.5);
    assert!(!touched, "falling block");
    assert_eq!(velocity(&p, id), [0.0; 3], "falling block");
}

/// A stab blows an End crystal up, at the player's name.
#[test]
fn a_stab_blows_a_crystal_up() {
    let mut p = world("m43-crystal");
    let (id, touched) = stab_touches(&mut p, "end_crystal", "{}", 1.0);
    assert!(touched && p.s.crystal(id).is_none(), "the crystal stays");
    assert!(p.s.life.vit.health < 20.0, "no blast");
}

/// The player's charge meets the objects too, each once within the cooldown of the weapon, at their
/// own speed: a boat going away as fast is not hurt, and touched already; one held still breaks.
#[test]
fn a_charge_breaks_a_vehicle_it_catches_up_with() {
    let mut p = world("m43-charge");
    let kin = p.s.kinetic_weapon(&spear()).expect("kinetic weapon");
    let now = crate::player_spear::KINETIC_USE_TICKS - kin.delay;
    let boat = summon(&mut p, "oak_boat 0.5 -60 3.5");
    ready_to_stab(&mut p, [0.5, G + 0.3, 3.5]);
    p.s.proj_player.known_move = [0.0, 0.0, 0.8];
    let boat_speed = |p: &mut Probe, v: f64| p.s.carts.list.iter_mut().flatten().for_each(|c| c.known_speed = [0.0, 0.0, v]);
    boat_speed(&mut p, 0.8);
    p.s.player_kinetic_tick(0, now, &kin);
    assert_eq!(vehicle(&p, boat).damage, 0.0, "a boat as fast as the player");
    let target = crate::player_spear::SpearTarget::Object(SpearObject { id: boat, kind: ObjectKind::Vehicle });
    assert!(p.s.life.vit.kinetic_hits.iter().any(|(t, _)| *t == target), "contact not remembered");
    boat_speed(&mut p, 0.0);
    p.s.player_kinetic_tick(0, now, &kin);
    assert_eq!(vehicle(&p, boat).damage, 0.0, "touched twice");
    p.s.life.vit.kinetic_hits.clear();
    p.s.player_kinetic_tick(0, now, &kin);
    assert!(p.s.cart_ref(boat).is_none(), "the boat holds");
}

/// What carries the bearer of the spear is no target of it.
#[test]
fn a_spear_leaves_its_own_vehicle_out() {
    let mut p = world("m43-own-vehicle");
    let boat = summon(&mut p, "oak_boat 0.5 -60 2.5");
    let seg = ReachSegment { from: [0.5, G + 0.3, 0.5], to: [0.5, G + 0.3, 4.5] };
    let met = |p: &Probe, root: i32| {
        let mut out = Vec::new();
        p.s.spear_objects(&seg, 0.0, root, &mut out);
        out.iter().map(|o| o.id).collect::<Vec<_>>()
    };
    assert_eq!(met(&p, p.s.player_id), [boat]);
    assert_eq!(met(&p, boat), [0i32; 0]);
}

/// A zombie at [`CARRIER`], its spear lowered at the point `at`, its delay just over, running south.
fn charger(p: &mut Probe, at: [f64; 3]) -> Mob {
    let mut m = p.s.new_mob(Kind::Zombie, CARRIER, 0.0);
    m.tick_count = 1;
    m.age = 0;
    m.equipment[0] = Some(spear());
    p.s.mob_start_using(&mut m, 0);
    m.use_ticks = p.s.mob_kinetic(&m, 0).expect("spear").delay;
    m.pitch = pitch_to(CARRIER[1] + m.eye_height(), at);
    m.pig.known_speed = [0.0, 0.0, 0.5];
    m
}

/// The charge of a creature breaks a boat and a frame, hurts and pushes a mannequin, does nothing to
/// TNT (it only pushes the living), and an End crystal it breaks blows up in its face. Fails on the code before
/// (creatures and players were the only targets of a creature's spear).
#[test]
fn a_mob_charge_touches_what_is_no_creature() {
    let mut p = world("m43-mob-charge");
    p.s.pos = [-12.5, G, -12.5];
    let charge = |p: &mut Probe, what: &str, aim: [f64; 2]| {
        let id = summon(p, what);
        let mut m = charger(p, [0.5, G + aim[0], aim[1]]);
        p.s.spear_use_tick(&mut m);
        // A dead mob no longer uses its spear, and forgets what it touched.
        assert!(!m.alive() || m.pig.stabbed.iter().any(|&(t, _)| t == id), "out of reach: {what}");
        (id, m)
    };
    let (boat, _) = charge(&mut p, "oak_boat 0.5 -60 2.5", [0.3, 2.5]);
    assert!(p.s.cart_ref(boat).is_none(), "the boat holds");
    clear(&mut p);

    let (id, m) = charge(&mut p, "mannequin 0.5 -60 2.5", [1.0, 2.5]);
    let health = kept(&p, id).and_then(|e| crate::nbtio::float(e, "Health"));
    assert!(health.is_some_and(|h| h < 20.0), "mannequin: {health:?}");
    assert!(motion(&p, id)[2] > 0.0, "mannequin not pushed");
    assert!(m.alive());
    clear(&mut p);

    let (id, _) = charge(&mut p, "item_frame 0 -60 1 {Facing:1b,block_pos:[I;0,-60,1]}", [0.03, 1.5]);
    assert!(kept(&p, id).is_none(), "the frame stays");
    clear(&mut p);

    let (id, _) = charge(&mut p, "tnt 0.5 -60 2.5 {fuse:80}", [0.5, 2.5]);
    assert_eq!(velocity(&p, id), [0.0; 3], "TNT");
    clear(&mut p);

    let (id, m) = charge(&mut p, "end_crystal 0.5 -60 2.5", [1.0, 2.5]);
    assert!(p.s.crystal(id).is_none(), "the crystal stays");
    assert!(m.health < 20.0, "the blast spared the one that set it off");
}
