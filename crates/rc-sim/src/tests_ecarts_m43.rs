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
use crate::projectiles::physics::{BlockHit, Hit};
use crate::projectiles::{PKind, Proj};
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

/// Centre of the blasts below, 1.5 to 1.6 blocks from each target.
const BLAST: [f64; 3] = [0.5, G + 0.5, 2.0];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bomb {
    Creeper,
    TntMinecart,
    Fireball,
    WitherSkull,
    RitualCrystal,
    StruckCrystal,
    LitTnt,
}

/// Blows `bomb` up at [`BLAST`], on the red team or on none.
fn blow_up(p: &mut Probe, bomb: Bomb, in_team: bool) {
    let join = |p: &mut Probe, uuid: u128| {
        if in_team {
            put_in_team(p, "red", uuid);
        }
    };
    match bomb {
        Bomb::Creeper => {
            let creeper = p.s.new_mob(Kind::Creeper, BLAST, 0.0);
            join(p, creeper.uuid);
            p.s.mob_explode(&creeper, BLAST, 2.0);
        }
        Bomb::TntMinecart => {
            let id = summon(p, "tnt_minecart 0.5 -59.5 2.0");
            let (i, mut c) = p.s.cart_take(id).expect("TNT minecart");
            join(p, c.uuid);
            p.s.tnt_cart_explode(&mut c, None, 0.0);
            p.s.cart_put(i, c);
        }
        Bomb::Fireball | Bomb::WitherSkull => {
            let kind = if bomb == Bomb::Fireball { PKind::LargeFireball } else { PKind::WitherSkull };
            let mut ball = Proj::new(kind, 900_433, BLAST, spear());
            ball.power = 2;
            join(p, ball.uuid);
            // The bedrock, which no blast opens.
            let ground = BlockHit { loc: BLAST, pos: [0, -64, 2], face: 1, inside: false, border: false };
            p.s.proj_hit(&mut ball, Hit::Block(ground));
        }
        Bomb::RitualCrystal | Bomb::StruckCrystal => {
            let id = p.s.spawn_crystal(BLAST, 0.0, false);
            let uuid = p.s.crystal(id).expect("crystal").uuid;
            join(p, uuid);
            if bomb == Bomb::StruckCrystal {
                assert!(p.s.crystal_hurt(id, "minecraft:arrow", None), "not set off");
            } else {
                p.s.respawn_stage_tick(crate::mobs::end::fight::Stage::SummoningDragon, &[id], 100);
            }
        }
        Bomb::LitTnt => {
            let id = summon(p, "tnt 0.5 -59.5 2.0 {fuse:1,NoGravity:1b}");
            let uuid = p.s.bs.entities.list.iter().find(|e| e.id == id).expect("TNT").uuid;
            join(p, uuid);
            p.tick();
        }
    }
}

/// Whatever explodes on the red team, without friendly fire, hurts no red entity, creature or not,
/// and pushes it all the same; on no team it hurts them all. An End crystal set off and a primed
/// TNT leave the world, and their team with it, before they explode: they hurt everyone. The
/// advancements left to earn change nothing to it. Fails on the code before: only a creeper spared
/// the creatures and the players, nothing spared the rest, and a TNT spared them while a kill
/// criterion was open.
#[test]
fn a_blast_spares_the_team_of_what_explodes() {
    let mut p = world("m43-blast-teams");
    run(&mut p, "team add red");
    run(&mut p, "team modify red friendlyFire false");
    let name = p.s.name.clone();
    run(&mut p, &format!("team join red {name}"));
    let targets = [
        "zombie 0.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}",
        "mannequin 0.5 -60 3.5",
        "armor_stand 1.5 -60 3.0",
        "oak_boat 2.0 -60 2.0",
        "end_crystal -1.0 -60 2.0",
        "shulker_bullet -0.5 -59.5 3.0",
        "item -0.5 -60 3.0 {Item:{id:\"minecraft:stone\",count:1}}",
    ];
    let bombs = [
        Bomb::Creeper,
        Bomb::TntMinecart,
        Bomb::Fireball,
        Bomb::WitherSkull,
        Bomb::RitualCrystal,
        Bomb::StruckCrystal,
        Bomb::LitTnt,
    ];
    for open_criterion in [false, true] {
        let mut raw = std::collections::BTreeMap::new();
        if open_criterion {
            let kill = serde_json::json!({"trigger": "minecraft:player_killed_entity"});
            raw.insert("m43:kill".to_owned(), serde_json::json!({"criteria": {"c": kill}}));
        }
        p.s.prog.reload(std::sync::Arc::new(crate::progress::Tree::build(raw)));
        p.s.deco.switches.explosion_borrow = open_criterion; // both ways of the decorations
        for bomb in bombs {
            for in_team in [false, true] {
                clear(&mut p);
                full_health(&mut p);
                p.s.pos = CARRIER;
                p.s.mobs.player_ticks = 100;
                let ids = targets.map(|t| summon(&mut p, t));
                run(&mut p, "team join red @e[type=!player]");
                blow_up(&mut p, bomb, in_team);

                let [zombie, mannequin, stand, boat, crystal, bullet, item] = ids;
                let low = |id: i32| kept(&p, id).and_then(|e| crate::nbtio::float(e, "Health")).is_some_and(|h| h < 20.0);
                let hurt = [
                    p.s.life.vit.health < 20.0,
                    p.s.mob_ref(zombie).is_none_or(|m| m.health < 20.0),
                    kept(&p, mannequin).is_none() || low(mannequin),
                    kept(&p, stand).is_none(),
                    p.s.cart_ref(boat).is_none_or(|c| c.damage > 0.0),
                    p.s.crystal(crystal).is_none(),
                    !p.s.proj.list.iter().any(|b| b.id == bullet && !b.removed),
                    !p.s.life.drops.iter().any(|d| d.id == item && !d.is_removed() && d.health == 5),
                ];
                let spared = in_team && !matches!(bomb, Bomb::StruckCrystal | Bomb::LitTnt);
                let what = format!("{bomb:?}, in the team {in_team}, open criterion {open_criterion}");
                assert_eq!(hurt, [!spared; 8], "{what}");
                if spared {
                    assert_ne!(p.s.mob_ref(zombie).expect("zombie").vel, [0.0; 3], "zombie not pushed: {what}");
                    assert_ne!(vehicle(&p, boat).vel, [0.0; 3], "boat not pushed: {what}");
                    for id in [mannequin, stand] {
                        assert_ne!(motion(&p, id), [0.0; 3], "decoration not pushed: {what}");
                    }
                }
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

/// `player_action` 9 (stab) as the client sends it, read by the server.
fn send_stab(p: &mut Probe) {
    let mut pkt = Vec::new();
    write_varint(&mut pkt, p.s.peer.ids().player_action);
    write_varint(&mut pkt, 9);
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
    m.head_yaw = 0.0;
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

    let (id, _) = charge(&mut p, "shulker_bullet 0.5 -59 2.5", [1.1, 2.5]);
    assert!(!p.s.proj.list.iter().any(|b| b.id == id && !b.removed), "the bullet flies on");
    clear(&mut p);

    // Sent back by a player alone.
    let (id, _) = charge(&mut p, "fireball 0.5 -59 2.5 {Motion:[0d,0.125d,0d],Owner:[I;1,2,3,4]}", [1.3, 2.5]);
    let ball = p.s.proj.list.iter().find(|b| b.id == id && !b.removed).expect("the fireball");
    let owner = u128::from_be_bytes([0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4]);
    assert_eq!((ball.vel, ball.owner), ([0.0, 0.125, 0.0], Some(owner)), "fireball");
    clear(&mut p);

    let (id, m) = charge(&mut p, "end_crystal 0.5 -60 2.5", [1.0, 2.5]);
    assert!(p.s.crystal(id).is_none(), "the crystal stays");
    assert!(m.health < 20.0, "the blast spared the one that set it off");
}

/// What is invulnerable, for good or for a time, is no target of a spear. Fails on the code before:
/// TNT, falling blocks and bullets were met whatever they were, a crystal while its time ran.
#[test]
fn a_spear_passes_through_what_is_invulnerable() {
    let mut p = world("m43-invulnerable");
    let seg = ReachSegment { from: [0.5, G + 0.3, 0.5], to: [0.5, G + 0.3, 4.5] };
    let sand = "BlockState:{Name:\"minecraft:sand\"},Time:1";
    for (what, nbt) in [("tnt", "fuse:80"), ("falling_block", sand), ("end_crystal", "ShowBottom:0b"), ("shulker_bullet", "Steps:0")] {
        for (protection, met) in [("", true), (",Invulnerable:1b", false), (",invulnerable_time:20", false)] {
            let id = summon(&mut p, &format!("{what} 0.5 -60 2.5 {{{nbt}{protection}}}"));
            let mut out = Vec::new();
            p.s.spear_objects(&seg, 0.0, p.s.player_id, &mut out);
            assert_eq!(out.iter().any(|o| o.id == id), met, "{what}{protection}");
            clear(&mut p);
        }
    }
}

/// The blast of a crystal reaches the creature whose spear set it off before it opens the walls:
/// behind a block of dirt it takes the least damage. Fails on the code before (killed through the
/// wall the blast had just broken).
#[test]
fn a_wall_covers_the_creature_that_sets_a_crystal_off() {
    let mut p = world("m43-wall");
    p.s.pos = [-12.5, G, -12.5];
    let dirt = p.s.default_state("minecraft:dirt");
    p.s.set_block([0, -60, 1], dirt, crate::blocks::flag::ALL);
    let id = summon(&mut p, "end_crystal 0.5 -60 2.5");
    let mut m = charger(&mut p, [0.5, G + 1.6, 2.5]);
    assert_eq!(p.s.seen_percent([0.5, G, 2.5], &m.bbox()), 0.0, "setup: hidden");
    p.s.spear_use_tick(&mut m);
    assert!(p.s.crystal(id).is_none(), "the crystal stays");
    assert!(p.s.is_air([0, -60, 1]), "setup: the wall broken");
    assert!(m.health < 20.0 && m.health >= 18.0, "health {}", m.health);
}

/// A projectile of `kind` 3 blocks ahead of the player, `ticks` old, moving slowly up, owned by 7.
fn projectile_ahead(p: &mut Probe, kind: PKind, ticks: i32) -> i32 {
    let id = p.s.proj_new_id();
    let mut q = Proj::new(kind, id, [0.5, G + 1.0, 3.5], spear());
    (q.vel, q.owner, q.tick_count) = ([0.0, 0.01, 0.0], Some(7), ticks);
    p.s.proj.list.push(q);
    id
}

fn flying(p: &Probe, id: i32) -> &Proj {
    p.s.proj.list.iter().find(|q| q.id == id).expect("still flying")
}

/// A stab on a wind charge of a player younger than 5 ticks lands (it tires the player) but neither
/// sends it back nor pushes it; from 5 ticks on, and at any age for the charge of a breeze, it
/// goes where the player looks, now its owner. Fails on the code before: the young one was pushed.
#[test]
fn a_stab_never_pushes_a_wind_charge() {
    let mut p = world("m43-wind-stab");
    for (kind, ticks, back) in
        [(PKind::WindCharge, 4, false), (PKind::WindCharge, 5, true), (PKind::BreezeWindCharge, 0, true)]
    {
        let id = projectile_ahead(&mut p, kind, ticks);
        ready_to_stab(&mut p, [0.5, G + 1.0, 3.5]);
        send_stab(&mut p);
        let look = crate::mobs::nether::ghast::view_vector(p.s.pitch, p.s.yaw);
        let own = p.s.uuid;
        let q = flying(&p, id);
        let expected = if back { (look, Some(own), true) } else { ([0.0, 0.01, 0.0], Some(7), false) };
        assert_eq!((q.vel, q.owner, q.needs_sync), expected, "{kind:?} at {ticks} ticks");
        // Sending it back ends the stab before the exhaustion.
        assert_eq!(p.s.life.vit.exhaustion > 0.0, !back, "{kind:?} at {ticks} ticks");
        p.s.proj.list.clear();
    }
}

/// A blast gives a wind charge its author as owner without moving it, leaves an arrow stuck in a
/// block where it is, and pushes an arrow in flight. Fails on the code before: all were pushed.
#[test]
fn a_blast_pushes_neither_wind_charges_nor_stuck_arrows() {
    let mut p = world("m43-wind-blast");
    let blast = |p: &mut Probe| p.s.explosion_projectiles([0.5, G + 1.0, 2.5], 3.0, Some(9), 1.0, true);
    for kind in [PKind::WindCharge, PKind::BreezeWindCharge] {
        let id = projectile_ahead(&mut p, kind, 10);
        blast(&mut p);
        let q = flying(&p, id);
        assert_eq!((q.vel, q.owner, q.needs_sync), ([0.0, 0.01, 0.0], Some(9), false), "{kind:?}");
        p.s.proj.list.clear();
    }
    for stuck in [true, false] {
        let id = projectile_ahead(&mut p, PKind::Arrow, 10);
        p.s.proj.list[0].in_ground = stuck;
        blast(&mut p);
        let q = flying(&p, id);
        assert_eq!((q.vel[2] == 0.0, q.needs_sync), (stuck, !stuck), "arrow, stuck {stuck}");
        p.s.proj.list.clear();
    }
}
