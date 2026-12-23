//! Combat: who a sweep or a smash spares, the critical hit, the attack knockback, hits on armor
//! stands, mannequins and minecarts, totems and absorption of the creatures, the credit of a death,
//! a wolf's armor, what an allay keeps, and the pushes of mannequins and armor stands. Fresh flat
//! world; the 26.3 data cache and the client jar are required (absent: FAILURE).

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;

use crate::blocks::probe::Probe;
use crate::commands::ents::E;
use crate::effects::Inst;
use crate::minecart::{CKind, Cart};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::nbtio;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;

/// Height of the feet on the ground of the flat world.
const G: f64 = -60.0;

/// The player in the middle of the world, looking south, in full health.
fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    assert_ne!(p.s.level.difficulty_id(), 0, "setup: monsters need a difficulty");
    p.s.pos = [0.5, G, 0.5];
    p.s.yaw = 0.0;
    p.s.on_ground = true;
    p.s.life.vit.health = 20.0;
    p
}

fn stack(id: &str) -> Stack {
    Stack { id: id.into(), count: 1, components: None }
}

fn enchanted(id: &str, enchantment: &str, level: i32) -> Stack {
    let mut s = stack(id);
    let fields = vec![(enchantment.to_owned(), Nbt::Int(level))];
    crate::items::set_component(&mut s, "minecraft:enchantments", Nbt::Compound(fields.into_iter().collect()));
    s
}

/// The player holds `item`, its attack fully charged.
fn arm(p: &mut Probe, item: Option<Stack>) {
    let slot = 36 + p.s.held as usize;
    p.s.slots[slot] = item;
    p.s.equipment_tick();
    p.s.mobs.attack_ticker = 100;
    p.s.life.vit.sprinting = false;
}

/// A creature with a lot of health and none of its random strengths, without any thought.
fn sturdy(p: &mut Probe, kind: Kind, pos: [f64; 3]) -> Mob {
    let mut m = p.s.new_mob(kind, pos, 180.0);
    m.attrs.max_health.base = 500.0;
    m.attrs.knockback_resistance.base = 0.0;
    m.health = 500.0;
    m.no_ai = true;
    m
}

fn add(p: &mut Probe, m: Mob) -> i32 {
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn mob(p: &Probe, id: i32) -> &Mob {
    p.s.mob_ref(id).expect("mob")
}

/// Runs `f` on a mob taken out of the list, as during its tick.
fn with_mob<T>(p: &mut Probe, id: i32, f: impl FnOnce(&mut crate::server::Server, &mut Mob) -> T) -> T {
    let i = p.s.mob_index(id).expect("mob");
    let mut m = p.s.mobs.list.take(i).expect("mob");
    let r = f(&mut p.s, &mut m);
    p.s.mobs.list.put(i, m);
    r
}

fn summon(p: &mut Probe, ty: &str, pos: [f64; 3], nbt: &str) -> i32 {
    let src = p.s.player_source();
    let n = crate::commands::snbt::parse(nbt).expect("snbt");
    match p.s.summon_entity(&src, ty, pos, Some(n)) {
        Ok(E::Other(id) | E::Mob(id)) => id,
        r => panic!("summon {ty}: {r:?}"),
    }
}

fn deco(p: &Probe, id: i32) -> &Nbt {
    p.s.deco_nbt(id).expect("decoration")
}

fn motion(p: &Probe, id: i32) -> [f64; 3] {
    nbtio::motion(deco(p, id).get("Motion")).unwrap_or_default()
}

fn position(p: &Probe, id: i32) -> [f64; 3] {
    nbtio::f64s::<3>(deco(p, id).get("Pos")).unwrap_or_default()
}

fn health_of(e: &Nbt) -> f32 {
    nbtio::float(e, "Health").unwrap_or(20.0)
}

fn custom_stat(p: &Probe, name: &str) -> i32 {
    p.s.stat_value("minecraft:custom", &format!("minecraft:{name}"))
}

fn cart(p: &Probe, id: i32) -> &Cart {
    p.s.carts.list.iter().flatten().find(|c| c.id == id).expect("minecart")
}

fn add_cart(p: &mut Probe, kind: CKind, pos: [f64; 3]) -> i32 {
    let id = p.s.proj_new_id();
    p.s.cart_add(Cart::new(kind, id, pos));
    id
}

/// Entity events of `id` among `ev`.
fn entity_events(ev: &[Event], who: i32) -> Vec<i8> {
    let of = |e: &Event| match e {
        Event::Entity(EntityEvent::Event { id, event }) if *id == who => Some(*event),
        _ => None,
    };
    ev.iter().filter_map(of).collect()
}

/// The player's own wolf standing in a sweep is spared, without any team, while a stranger beside
/// it is hurt; a mace's smash next to it does not throw it either, and throws a wild wolf. Fails on
/// the code before: only the teams were asked.
#[test]
fn a_sweep_and_a_smash_spare_the_players_own_wolf() {
    let mut p = world("m12-allies");
    let owner = p.s.uuid;
    let target = sturdy(&mut p, Kind::Zombie, [0.5, G, 2.0]);
    let target = add(&mut p, target);
    let mut wolf = sturdy(&mut p, Kind::Wolf, [1.4, G, 2.2]);
    (wolf.tame, wolf.owner) = (true, Some(owner));
    let wolf = add(&mut p, wolf);
    let stranger = sturdy(&mut p, Kind::Wolf, [-0.4, G, 2.2]);
    let stranger = add(&mut p, stranger);
    arm(&mut p, Some(stack("minecraft:iron_sword")));
    p.s.player_attack(target);
    assert!(mob(&p, stranger).health < 500.0, "setup: the sword did not sweep");
    assert_eq!(mob(&p, wolf).health, 500.0, "own wolf swept");
    for id in [wolf, stranger] {
        with_mob(&mut p, id, |_, m| m.vel = [0.0; 3]);
    }
    arm(&mut p, Some(stack("minecraft:mace")));
    p.s.on_ground = false;
    p.s.life.vit.fall = 4.0;
    with_mob(&mut p, target, |_, m| m.damage_cooldown = 0);
    p.s.player_attack(target);
    assert!(mob(&p, stranger).vel[1] > 0.5, "setup: the smash threw nobody");
    assert_eq!(mob(&p, wolf).vel, [0.0; 3], "own wolf thrown by the smash");
}

/// Damage of a bare hand on a new creature, the player falling.
fn falling_punch(p: &mut Probe) -> f32 {
    let mut m = sturdy(p, Kind::Pig, [0.5, G, 2.0]);
    arm(p, None);
    p.s.on_ground = false;
    p.s.life.vit.fall = 1.0;
    p.s.player_attack_mob(&mut m);
    500.0 - m.health
}

/// A falling player deals a critical hit, but not in water, not riding, and never on a part of the
/// dragon. Fails on the code before: those three were not asked.
#[test]
fn no_critical_hit_in_water_riding_or_on_a_dragon_part() {
    let mut p = world("m12-crit");
    assert_eq!(falling_punch(&mut p), 1.5, "falling in the air");
    p.s.mobs.end.part_attack = true;
    assert_eq!(falling_punch(&mut p), 1.0, "on a dragon part");
    p.s.mobs.end.part_attack = false;
    let cart = add_cart(&mut p, CKind::Rideable, [0.5, G, 0.5]);
    p.s.pcart.vehicle = Some(cart);
    assert_eq!(falling_punch(&mut p), 1.0, "riding");
    p.s.pcart.vehicle = None;
    run(&mut p, "setblock 0 -60 0 minecraft:water");
    assert_eq!(falling_punch(&mut p), 1.0, "in water");
}

/// The attack knockback attribute adds half of itself to the knockback of a hit, on a creature as on
/// a minecart. Fails on the code before: only the weapon's enchantment counted.
#[test]
fn the_attack_knockback_attribute_pushes_the_target() {
    let mut p = world("m12-knockback");
    let mut speeds = Vec::new();
    for base in [0, 2] {
        run(&mut p, &format!("attribute @p minecraft:attack_knockback base set {base}"));
        let mut m = sturdy(&mut p, Kind::Pig, [0.5, G, 2.0]);
        m.on_ground = false;
        arm(&mut p, None);
        p.s.player_attack_mob(&mut m);
        let c = add_cart(&mut p, CKind::Rideable, [0.5, G, 2.0]);
        arm(&mut p, None);
        assert!(p.s.cart_attacked(c));
        speeds.push((m.vel[2], cart(&p, c).vel));
    }
    let [(plain, still), (pushed, rolled)] = speeds[..] else { unreachable!() };
    assert!(plain > 0.0, "setup: default knockback {plain}");
    assert!((pushed - (plain / 2.0 + 1.0)).abs() < 1e-6, "creature: {plain} then {pushed}");
    assert_eq!(still, [0.0; 3], "setup: a plain punch does not push a minecart");
    assert!((rolled[2] - 1.0).abs() < 1e-6 && rolled[1] == 0.1, "minecart: {rolled:?}");
}

/// The player's hit on an armor stand is a whole hit: the sprint pushes it and stops the sprint, the
/// sword sweeps around it when the player does not sprint, its fire aspect sets the stand and a
/// minecart alight, and it tires the player. The sweep leaves the struck stand alone: the hit only
/// makes it wobble, it takes a second one within 5 ticks to break it. Fails on the code before: a
/// stand only broke, a minecart only shook; then the sweep struck the stand again and broke it.
#[test]
fn a_hit_on_a_stand_is_a_whole_hit() {
    let mut p = world("m12-stand");
    p.s.time = 1_000;
    let stand = summon(&mut p, "minecraft:armor_stand", [0.5, G, 2.0], "{}");
    let near = sturdy(&mut p, Kind::Pig, [1.4, G, 2.2]);
    let near = add(&mut p, near);
    let mut sword = enchanted("minecraft:iron_sword", "minecraft:fire_aspect", 1);
    crate::items::set_component(&mut sword, "minecraft:damage", Nbt::Int(0));
    arm(&mut p, Some(sword.clone()));
    p.s.life.vit.sprinting = true;
    let tired = p.s.life.vit.exhaustion;
    assert!(p.s.deco_attacked(stand));
    assert!(motion(&p, stand)[2] > 0.3, "sprint knockback: {:?}", motion(&p, stand));
    assert!(!p.s.life.vit.sprinting, "still sprinting");
    assert!(p.s.life.vit.exhaustion > tired, "not tired");
    assert!(nbtio::int(deco(&p, stand), "Fire").unwrap_or(0) > 0, "stand not set alight");
    assert_eq!(mob(&p, near).health, 500.0, "setup: a sprinting hit does not sweep");
    p.s.time += 10;
    arm(&mut p, Some(sword.clone()));
    p.take_events();
    assert!(p.s.deco_attacked(stand));
    assert!(mob(&p, near).health < 500.0, "no sweep around the stand");
    assert!(p.s.deco_nbt(stand).is_some(), "broken by one hit");
    assert_eq!(entity_events(&p.take_events(), stand), [32], "one wobble");
    assert!(p.s.life.drops.is_empty(), "something fell");
    p.s.time += 5;
    arm(&mut p, Some(sword.clone()));
    assert!(p.s.deco_attacked(stand));
    assert!(p.s.deco_nbt(stand).is_none(), "still there after two hits in a row");
    let dropped: Vec<&str> = p.s.life.drops.iter().map(|d| d.stack.id.as_str()).collect();
    assert_eq!(dropped, ["minecraft:armor_stand"]);
    let c = add_cart(&mut p, CKind::Rideable, [0.5, G, -1.0]);
    arm(&mut p, Some(sword));
    assert!(p.s.cart_attacked(c));
    assert!(cart(&p, c).fire > 0, "minecart not set alight");
}

/// A sweeping hit weaker than its own sweep (0.5 against 1) hurts the mannequin it strikes once and
/// pushes it once. Fails on the code before: the sweep struck it again, for the difference, with a
/// second push.
#[test]
fn a_sweep_leaves_the_struck_mannequin_alone() {
    let mut p = world("m12-mannequin-sweep");
    let man = summon(&mut p, "minecraft:mannequin", [0.5, G, 2.0], "{}");
    let near = sturdy(&mut p, Kind::Pig, [1.4, G, 2.2]);
    let near = add(&mut p, near);
    arm(&mut p, Some(stack("minecraft:iron_sword")));
    let weaker = p.s.player_attribute("minecraft:attack_damage") - 0.5;
    let name = p.s.name.clone();
    run(&mut p, &format!("attribute {name} minecraft:attack_damage modifier add m12:weak -{weaker} add_value"));
    assert_eq!(p.s.player_attribute("minecraft:attack_damage"), 0.5, "setup: damage");
    p.s.mobs.attack_ticker = 100;
    assert!(p.s.deco_attacked(man));
    assert_eq!(mob(&p, near).health, 499.0, "setup: no sweep around the mannequin");
    assert_eq!(health_of(deco(&p, man)), 19.5, "hurt again by the sweep");
    let pushed = motion(&p, man)[2];
    assert!((pushed - 0.4).abs() < 1.0e-6, "one push: {pushed}");
}

/// A creature and a mannequin holding a totem survive a deadly hit: one point of health, the totem
/// gone from the off hand, its effects, event 35, neither the event of a hurt nor of a death;
/// damage that bypasses invulnerability kills them all the same. Fails on the code before: only the
/// player had it.
#[test]
fn a_totem_saves_a_creature_and_a_mannequin() {
    let mut p = world("m12-totem");
    let with_totem = "{NoAI:1b,Health:10f,equipment:{offhand:{id:\"minecraft:totem_of_undying\",count:1}}}";
    let ids = ["minecraft:pig", "minecraft:mannequin"].map(|ty| summon(&mut p, ty, [0.5, G, 4.0], with_totem));
    let uuids = [nbtio::uuid_text(mob(&p, ids[0]).uuid), nbtio::uuid_text(nbtio::uuid(deco(&p, ids[1]).get("UUID")).unwrap())];
    let mut events = Vec::new();
    for u in &uuids {
        events.extend(run(&mut p, &format!("damage {u} 100 minecraft:magic")));
    }
    let (pig, man) = (mob(&p, ids[0]), deco(&p, ids[1]));
    assert_eq!((pig.health, pig.dead), (1.0, false), "creature");
    assert!(pig.equipment[1].is_none(), "the creature kept its totem");
    let effects: Vec<&str> = pig.x.effects.iter().map(|e| e.id.as_str()).collect();
    for e in ["minecraft:regeneration", "minecraft:absorption", "minecraft:fire_resistance"] {
        assert!(effects.contains(&e), "{e} missing: {effects:?}");
    }
    assert_eq!(pig.x.absorption, 8.0, "absorption II");
    assert_eq!(health_of(man), 1.0, "mannequin");
    assert!(man.get("equipment").and_then(|q| q.get("offhand")).is_none(), "the mannequin kept its totem");
    assert!(man.get("active_effects").is_some(), "the mannequin got no effect");
    for id in ids {
        assert_eq!(entity_events(&events, id), [35], "events of {id}");
    }
    // Off its reserve again, with a new totem: the void takes it.
    let id = summon(&mut p, "minecraft:pig", [0.5, G, 4.0], with_totem);
    with_mob(&mut p, id, |s, m| s.mob_hurt(m, "minecraft:out_of_world", 100.0, None, None));
    assert!(mob(&p, id).dead, "saved from the void");
}

/// Absorption takes the hits of a creature before its health, counts in the player's statistic,
/// ends with its reserve, is saved, and fills again when the creature turns into another one. Fails
/// on the code before: the effect did nothing for a creature.
#[test]
fn absorption_protects_a_creature() {
    let mut p = world("m12-absorption");
    let mut m = sturdy(&mut p, Kind::Pig, [0.5, G, 2.0]);
    assert!(p.s.add_mob_effect(&mut m, Inst::new("minecraft:absorption", 1000, 0)));
    assert_eq!(m.x.absorption, 4.0, "absorption I");
    let hit = |p: &mut Probe, m: &mut Mob| {
        m.damage_cooldown = 0;
        assert!(p.s.mob_hurt(m, "minecraft:magic", 3.0, Some(Ent::Player), None));
    };
    hit(&mut p, &mut m);
    assert_eq!((m.x.absorption, m.health), (1.0, 500.0), "the reserve first");
    assert_eq!(custom_stat(&p, "damage_dealt_absorbed"), 30, "statistic");
    let saved = p.s.mob_nbt(&m);
    assert_eq!(nbtio::float(&saved, "AbsorptionAmount"), Some(1.0), "saved");
    let mut again = p.s.new_mob(Kind::Pig, m.pos(), 0.0);
    p.s.load_mob(&mut again, &saved);
    assert_eq!(again.x.absorption, 1.0, "read back");
    let turned = p.s.converted(&mut again, Kind::ZombifiedPiglin, false, false);
    assert_eq!(turned.x.absorption, 4.0, "filled again by the effect given anew");
    hit(&mut p, &mut m);
    assert_eq!((m.x.absorption, m.health), (0.0, 498.0), "the rest on the health");
    let id = add(&mut p, m);
    p.s.mobs_tick();
    assert!(mob(&p, id).x.effects.is_empty(), "the effect outlived its reserve");
}

/// A head piece softens a falling anvil on a mannequin (× 0.75, the piece not worn), and its
/// thorns answer the player who hits it, at the cost of 2 points of the piece. Fails on the code
/// before: neither was looked at.
#[test]
fn a_mannequins_helmet_and_thorns() {
    let mut p = world("m12-mannequin");
    let id = summon(&mut p, "minecraft:mannequin", [0.5, G, 2.0], "{equipment:{head:{id:\"minecraft:carved_pumpkin\",count:1}}}");
    let uuid = nbtio::uuid_text(nbtio::uuid(deco(&p, id).get("UUID")).unwrap());
    run(&mut p, &format!("damage {uuid} 10 minecraft:falling_anvil"));
    assert_eq!(health_of(deco(&p, id)), 12.5, "10 points softened by the head piece");
    let spiky = "{equipment:{chest:{id:\"minecraft:iron_chestplate\",count:1,components:{\"minecraft:enchantments\":{\"minecraft:thorns\":7}}}}}";
    let id = summon(&mut p, "minecraft:mannequin", [0.5, G, 2.0], spiky);
    arm(&mut p, None);
    p.s.life.vit.cooldown = 0;
    assert!(p.s.deco_attacked(id));
    assert!(p.s.life.vit.health < 20.0, "the thorns did not answer");
    let gear = p.s.living_decoration_gear(id).expect("gear");
    assert_eq!(p.s.life.items.damage(&gear[0].1), 2, "wear of the piece");
}

/// Hurt by the player then killed by fire: the death is credited to it (`mob_kills`), but it is not
/// the killer (`killed`); hurt by the wolf of a player: that player's; hurt by a player who is no
/// longer here: nobody's, and what only drops for a player stays. Fails on the code before: the
/// installed player took them all.
#[test]
fn a_death_is_credited_to_the_player_who_hurt_the_creature() {
    let mut p = world("m12-credit");
    let owner = p.s.uuid;
    let killed = |p: &Probe| (p.s.stat_value("minecraft:killed", "minecraft:blaze"), custom_stat(p, "mob_kills"));
    let mut m = sturdy(&mut p, Kind::Blaze, [0.5, G, 2.0]);
    assert!(p.s.mob_hurt(&mut m, "minecraft:player_attack", 1.0, Some(Ent::Player), None));
    // Unloaded then loaded again in between: the player is still remembered.
    let saved = p.s.mob_nbt(&m);
    let mut m = p.s.new_mob(Kind::Blaze, m.pos(), 0.0);
    p.s.load_mob(&mut m, &saved);
    m.damage_cooldown = 0;
    assert!(p.s.mob_hurt(&mut m, "minecraft:magic", 1000.0, None, None));
    assert!(m.dead);
    assert_eq!(killed(&p), (0, 1), "killed by something else");
    let mut wolf = p.s.new_mob(Kind::Wolf, [0.5, G, 3.0], 0.0);
    (wolf.tame, wolf.owner) = (true, Some(owner));
    let mut m = sturdy(&mut p, Kind::Blaze, [0.5, G, 2.0]);
    m.health = 1.0;
    let victim = add(&mut p, m);
    assert!(p.s.mob_attack(&mut wolf, Ent::Mob(victim)));
    assert!(mob(&p, victim).dead, "setup: the wolf did not kill");
    assert_eq!(killed(&p), (0, 2), "killed by its wolf");
    // The rods want a player: none of twenty deaths gives one when that player is gone.
    p.s.life.drops.clear();
    let twenty_deaths = |p: &mut Probe, credited: u128| {
        for _ in 0..20 {
            let mut m = sturdy(p, Kind::Blaze, [0.5, G, 2.0]);
            (m.last_hurt_by_player, m.credited_player) = (100, credited);
            p.s.mob_hurt(&mut m, "minecraft:magic", 1000.0, None, None);
        }
        std::mem::take(&mut p.s.life.drops).iter().filter(|d| d.stack.id == "minecraft:blaze_rod").count()
    };
    assert_eq!(twenty_deaths(&mut p, 0x1234), 0, "rods for an absent player");
    assert_eq!(killed(&p), (0, 2), "deaths credited to the wrong player");
    assert!(twenty_deaths(&mut p, owner) > 0, "no rod for the player");
}

/// A wolf's armor wears down with the hits it does not take itself (thorns bypass it): 8 points hurt
/// the wolf and wear the armor by 2. Fails on the code before: only the horse's armor wore.
#[test]
fn a_wolfs_armor_wears_with_the_hits_it_lets_through() {
    let mut p = world("m12-wolf-armor");
    let mut wolf = sturdy(&mut p, Kind::Wolf, [0.5, G, 2.0]);
    wolf.tame = true;
    let body = crate::mobs::mob::SLOT_NAMES.iter().position(|n| *n == "body").expect("body slot");
    wolf.equipment[body] = Some(stack("minecraft:wolf_armor"));
    assert!(p.s.mob_hurt(&mut wolf, "minecraft:thorns", 8.0, None, None));
    assert!(wolf.health < 500.0, "the armor took the thorns");
    let worn = wolf.equipment[body].as_ref().map(|s| p.s.life.items.damage(s));
    assert_eq!(worn, Some(2), "wear");
}

/// An allay drops what it holds when it dies, but not an item cursed with vanishing. Fails on the
/// code before: it dropped it too.
#[test]
fn an_allay_keeps_a_vanishing_item() {
    let mut p = world("m12-allay");
    for (item, dropped) in
        [(stack("minecraft:iron_sword"), 1), (enchanted("minecraft:iron_sword", "minecraft:vanishing_curse", 1), 0)]
    {
        p.s.life.drops.clear();
        let mut allay = p.s.new_mob(Kind::Allay, [0.5, G, 2.0], 0.0);
        allay.equipment[0] = Some(item);
        p.s.mob_hurt(&mut allay, "minecraft:magic", 1000.0, None, None);
        assert!(allay.dead);
        let swords = p.s.life.drops.iter().filter(|d| d.stack.id == "minecraft:iron_sword").count();
        assert_eq!(swords, dropped);
    }
}

/// The slot an empty hand takes from an armor stand follows its scale: 0.6 above the feet of a stand
/// three times smaller is its head, 0.8 above those of one twice as large its feet. Fails on the
/// code before: read as the legs of an ordinary stand.
#[test]
fn a_scaled_stand_is_undressed_where_it_is_touched() {
    let mut p = world("m12-stand-scale");
    for (scale, slot, piece, height) in [(0.3333, "head", "minecraft:iron_helmet", 0.6), (2.0, "feet", "minecraft:iron_boots", 0.8)] {
        let worn = format!(
            "{{attributes:[{{id:\"minecraft:scale\",base:{scale}}}],equipment:{{{slot}:{{id:\"{piece}\",count:1}},legs:{{id:\"minecraft:iron_leggings\",count:1}}}}}}"
        );
        let id = summon(&mut p, "minecraft:armor_stand", [0.5, G, 2.0], &worn);
        arm(&mut p, None);
        p.s.deco_interact(id, 0, [0.0, height, 0.0], false);
        let taken = p.s.slots[36 + p.s.held as usize].as_ref().map(|s| s.id.clone());
        assert_eq!(taken.as_deref(), Some(piece), "scale {scale}");
    }
}

/// A player walking into a mannequin pushes it away; an immovable one takes the speed without
/// moving; a creature and it push each other. Fails on the code before: nothing pushed a mannequin.
#[test]
fn mannequins_are_pushed_and_push() {
    let mut p = world("m12-push");
    let free = summon(&mut p, "minecraft:mannequin", [0.8, G, 0.5], "{}");
    for _ in 0..5 {
        p.s.mobs_tick();
        p.s.deco_tick();
    }
    assert!(position(&p, free)[0] > 0.85, "not pushed by the player: {:?}", position(&p, free));
    p.s.pos = [-8.5, G, -8.5];
    let still = summon(&mut p, "minecraft:mannequin", [4.5, G, 4.5], "{immovable:1b}");
    let mut pig = sturdy(&mut p, Kind::Pig, [4.8, G, 4.5]);
    pig.on_ground = true;
    let pig = add(&mut p, pig);
    for _ in 0..5 {
        p.s.mobs_tick();
        p.s.deco_tick();
    }
    assert_eq!(position(&p, still)[0], 4.5, "an immovable mannequin moved");
    assert!(motion(&p, still)[0] < 0.0, "no speed taken: {:?}", motion(&p, still));
    assert!(mob(&p, pig).vel[0] > 0.0, "the pig was not pushed: {:?}", mob(&p, pig).vel);
}

/// An armor stand on a plain minecart pushes it aside and slides back by a quarter of the push;
/// nothing with a chest minecart. Fails on the code before: it never pushed.
#[test]
fn an_armor_stand_pushes_the_minecart_it_stands_on() {
    let mut p = world("m12-stand-cart");
    p.s.pos = [-8.5, G, -8.5];
    for (kind, pushes) in [(CKind::Chest, false), (CKind::Rideable, true)] {
        let stand = summon(&mut p, "minecraft:armor_stand", [4.8, G, 4.5], "{}");
        let c = add_cart(&mut p, kind, [4.5, G, 4.5]);
        p.s.deco_tick();
        let (cart_speed, own) = (cart(&p, c).vel, motion(&p, stand));
        assert_eq!(cart_speed[0] < 0.0, pushes, "minecart: {cart_speed:?}");
        assert_eq!(own[0] > 0.0, pushes, "stand: {own:?}");
        assert!((own[0] + cart_speed[0] / 4.0).abs() < 1e-9, "a quarter: {cart_speed:?} and {own:?}");
        p.s.carts.list.clear();
        p.s.deco_remove(stand);
        p.s.deco_post();
    }
}

/// The same in singleplayer: the player hurts a creature and leaves for the Nether, the creature dies
/// in the overworld. Before: nobody's death.
#[test]
fn a_death_in_the_world_left_is_still_the_players() {
    let mut p = world("m12-credit-left");
    let mut m = sturdy(&mut p, Kind::Pig, [0.5, G, 2.0]);
    assert!(p.s.mob_hurt(&mut m, "minecraft:player_attack", 1.0, Some(Ent::Player), None));
    m.damage_cooldown = 0;
    let mut src = p.s.player_source();
    src.level = 4;
    assert!(p.s.perform(src, "execute in minecraft:the_nether run tp @s 0.5 80 0.5").0);
    assert_eq!(p.s.dim.name, crate::dims::NETHER, "setup");
    p.s.in_world(crate::dims::OVERWORLD, |s| assert!(s.mob_hurt(&mut m, "minecraft:magic", 1000.0, None, None)));
    assert!(m.dead);
    assert_eq!(custom_stat(&p, "mob_kills"), 1);
    assert_eq!(p.s.dim.name, crate::dims::NETHER, "the server changed world");
}

/// A creaking bound to its heart, bitten by the player's wolf: the heart answers and the bite is the
/// player's; within 100 ticks, magic without an author reaches it too, no longer after. Bitten by
/// a wild wolf it plays its animation and the heart stays silent. Before: only the player's own
/// hit counted.
#[test]
fn a_bound_creaking_answers_the_players_wolf() {
    let mut p = world("m12-creaking");
    let owner = p.s.uuid;
    let heart = [6, -60, 6];
    run(&mut p, "setblock 6 -60 6 minecraft:creaking_heart");
    let mut m = p.s.new_mob(Kind::Creaking, [0.5, G, 2.0], 0.0);
    m.no_ai = true;
    m.rec.home = Some(heart);
    let link = crate::mobs::recent::heart::Link { uuid: m.uuid, id: Some(m.id) };
    p.s.mobs.rec.hearts.map.entry(heart).or_default().link = Some(link);
    let id = add(&mut p, m);
    let mut wolf = p.s.new_mob(Kind::Wolf, [0.5, G, 3.0], 0.0);
    // Whether the creaking took the hit, and whether its heart answered.
    let answer = |p: &mut Probe, hit: &mut dyn FnMut(&mut Probe) -> bool| {
        p.s.mobs.rec.hearts.map.get_mut(&heart).expect("heart").emitter = 0;
        with_mob(p, id, |_, m| m.rec.invul_anim = 0);
        let taken = hit(p);
        (taken, p.s.mobs.rec.hearts.map[&heart].emitter > 0)
    };
    let magic = |p: &mut Probe| with_mob(p, id, |s, m| s.mob_hurt(m, "minecraft:magic", 1.0, None, None));
    let mut bite = |p: &mut Probe| p.s.mob_attack(&mut wolf, Ent::Mob(id));
    assert_eq!(answer(&mut p, &mut bite), (true, false), "wild wolf");
    assert!(matches!(mob(&p, id).last_hurt_by_mob, Some((Ent::Mob(_), _))), "last attacker");
    assert_eq!(answer(&mut p, &mut { magic }), (false, false), "magic, nobody responsible");
    (wolf.tame, wolf.owner) = (true, Some(owner));
    let mut bite = |p: &mut Probe| p.s.mob_attack(&mut wolf, Ent::Mob(id));
    assert_eq!(answer(&mut p, &mut bite), (true, true), "the player's wolf");
    assert_eq!((mob(&p, id).last_hurt_by_player, mob(&p, id).credited_player), (100, owner));
    assert_eq!(answer(&mut p, &mut { magic }), (true, true), "magic, the player remembered");
    with_mob(&mut p, id, |_, m| m.last_hurt_by_player = 0);
    assert_eq!(answer(&mut p, &mut { magic }), (false, false), "magic, the player forgotten");
}

/// The server slows the player down like its client when its hit or its stab knocks the target back,
/// and gives it its share of a mannequin's push. Before: it kept its whole velocity in both cases.
#[test]
fn the_players_own_velocity_follows_its_knockback_and_a_mannequin() {
    let mut p = world("m12-own-velocity");
    let mut hit = |sprinting: bool| {
        let mut m = sturdy(&mut p, Kind::Pig, [0.5, G, 2.0]);
        arm(&mut p, None);
        p.s.life.vit.sprinting = sprinting;
        p.s.mobs.player_vel = [0.5, 0.25, -1.0];
        p.s.player_attack_mob(&mut m);
        assert!(m.health < 500.0, "setup: missed");
        (p.s.mobs.player_vel, p.s.life.vit.sprinting)
    };
    assert_eq!(hit(false), ([0.5, 0.25, -1.0], false), "no knockback of its own");
    assert_eq!(hit(true), ([0.5 * 0.6, 0.25, -0.6], false), "sprinting");
    let _ = summon(&mut p, "minecraft:mannequin", [0.8, G, 0.5], "{immovable:1b}");
    p.s.mobs.player_vel = [0.0; 3];
    p.s.deco_tick();
    let pushed = p.s.mobs.player_vel;
    assert!(pushed[0] < 0.0 && pushed[2] == 0.0, "pushed by the mannequin: {pushed:?}");
}

/// A death nobody is credited with starts no advancement: neither a fall nor the ram of a goat, whose
/// damage names no attacker; a zombie's hit does. Before: any death gave the first adventure
/// advancement, and the goat was counted as the killer.
#[test]
fn a_death_without_a_killer_starts_no_advancement() {
    for (tag, blow, credited) in [
        ("m12-death-fall", None, false),
        ("m12-death-goat", Some((Kind::Goat, "minecraft:mob_attack_no_aggro")), false),
        ("m12-death-zombie", Some((Kind::Zombie, "minecraft:mob_attack")), true),
    ] {
        let mut p = world(tag);
        p.s.life.vit.cooldown = 0;
        if let Some((kind, ty)) = blow {
            let m = p.s.new_mob(kind, [0.5, G, 2.0], 0.0);
            p.s.player_hurt_by_mob(&m, ty, 1000.0, None);
            let killed = p.s.stat_value("minecraft:killed_by", kind.info().name);
            assert_eq!(killed, i32::from(credited), "{tag}: statistic");
        } else {
            p.s.hurt("minecraft:fall", 1000.0);
        }
        assert!(p.s.life.vit.dead, "{tag}: survived");
        let root = p.s.prog.tree.get("minecraft:adventure/root").expect("advancement");
        assert_eq!(p.s.prog.done(root), credited, "{tag}: advancement");
    }
}
