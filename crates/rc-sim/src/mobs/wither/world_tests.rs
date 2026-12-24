//! Wither end to end on a copy of the test world (`RUSTCRAFT_SOLO_WORLD`, generated area
//! 200..231) driven by the probe: construction at the block, summoning (healing, explosion), skull
//! shots and wither effect on the player, damage rules, Nether star, wither rose.

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_proto_v777::play::BossOp;

use super::super::mob::Ent;
use super::super::species::Kind;
use crate::blocks::probe::{Probe, state_string};
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::projectiles::PKind;

/// Stone floor at −60, air above, player at the center (survival, normal difficulty).
fn probe(tag: &str) -> Option<(Probe, std::path::PathBuf)> {
    let (world, data) = (crate::tests::test_world()?, rc_testdata::version_data()?);
    let dir = super::super::tests::prep(&world, tag, 0, "normal", &[]);
    let mut p = Probe::open(&dir, std::sync::Arc::new(data));
    p.run(
        "fill 200 -60 200 231 -60 231 minecraft:stone\nfill 200 -59 200 231 -50 231 minecraft:air\nplayer 216.5 -59 202.5 0 0\n",
    );
    assert_eq!(name_at(&p, [216, -60, 216]), "minecraft:stone", "area 200..231 missing from the copy");
    p.s.game_mode = 0;
    p.s.view = 8;
    // Player ready (damage taken).
    p.s.loaded = true;
    Some((p, dir))
}

fn step(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.tick();
        p.s.mobs_world_tick();
        p.s.projectiles_tick();
    }
}

fn name_at(p: &Probe, at: [i32; 3]) -> String {
    state_string(&p.s, p.s.get(at))
}

fn withers(p: &Probe) -> Vec<i32> {
    p.s.mobs.list.iter().filter(|m| m.kind == Kind::Wither && !m.removed).map(|m| m.id).collect()
}

/// Soul sand T (x axis) at 209..211, skulls placed one by one: the last one summons the wither
/// (pattern erased, foot of the T + 0.55, yaw 90), a third of its HP; 220 ticks later it has
/// regained its HP, exploded (crater) and targets the player.
#[test]
fn wither_built_and_summoned() {
    let Some((mut p, dir)) = probe("f16build") else { return };
    p.run(
        "setblock 210 -59 216 minecraft:soul_sand\nsetblock 209 -58 216 minecraft:soul_soil\nsetblock 210 -58 216 minecraft:soul_sand\nsetblock 211 -58 216 minecraft:soul_sand\nsetblock 209 -57 216 minecraft:wither_skeleton_skull\nsetblock 210 -57 216 minecraft:wither_skeleton_skull\n",
    );
    // Two skulls: nothing.
    p.s.wither_check_spawn([210, -57, 216]);
    assert!(withers(&p).is_empty());
    assert!(p.s.wither_can_spawn_mob([211, -57, 216]), "base pattern (dispenser)");
    p.run("setblock 211 -57 216 minecraft:wither_skeleton_wall_skull[facing=south]\n");
    p.s.wither_check_spawn([211, -57, 216]);
    let w = withers(&p);
    assert_eq!(w.len(), 1, "wither not summoned");
    let m = p.s.mob_ref(w[0]).unwrap();
    assert_eq!(m.pos(), [210.5, -59.0 + 0.55, 216.5]);
    assert_eq!((m.yaw, m.body_yaw), (90.0, 90.0));
    assert_eq!((m.wither.inv, m.health), (220, 100.0));
    for q in [[210, -59, 216], [209, -58, 216], [211, -58, 216], [209, -57, 216], [211, -57, 216]] {
        assert_eq!(name_at(&p, q), "minecraft:air", "{q:?}");
    }
    let id = w[0];
    // Chunks sent to the player (probe's network tracking).
    for cx in 12..=14 {
        for cz in 12..=14 {
            p.s.sent.insert((cx, cz));
        }
    }
    step(&mut p, 1);
    {
        let m = p.s.mob_ref(id).unwrap();
        assert_eq!(m.wither.inv, 219);
        assert!(m.track.seen(), "wither, and so its boss bar, shown to the player");
        assert!((m.wither.bar_progress - (1.0 - 219.0 / 220.0)).abs() < 1e-6);
    }
    step(&mut p, 219);
    let m = p.s.mob_ref(id).unwrap();
    eprintln!("after the summoning: HP {}, inv {}, target {:?}", m.health, m.wither.inv, m.target);
    assert_eq!(m.wither.inv, 0);
    assert_eq!(m.health, 300.0);
    assert_eq!(name_at(&p, [210, -60, 216]), "minecraft:air", "explosion crater");
    step(&mut p, 120);
    let m = p.s.mob_ref(id).unwrap();
    let skulls = p.s.proj.list.iter().filter(|s| s.kind == PKind::WitherSkull).count();
    eprintln!("target {:?}, heads {:?}, skulls {skulls}, HP {}", m.target, m.wither.targets, p.s.life.vit.health);
    assert_eq!(m.target, Some(Ent::Player), "the wither does not target the player");
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Active wither (egg): skulls shot at the player, hit with the level-2 wither effect (10 s on
/// normal difficulty).
#[test]
fn wither_skulls_wither_the_player() {
    let Some((mut p, dir)) = probe("f16skulls") else { return };
    let m = p.s.new_mob(Kind::Wither, [216.5, -55.0, 212.5], 0.0);
    p.s.add_mob(m);
    let (mut seen, mut hit) = (0, false);
    let mut ids = hashbrown::HashSet::new();
    let mut trace: std::collections::BTreeMap<i32, ([f64; 3], [f64; 3], i32)> = Default::default();
    for _ in 0..400 {
        step(&mut p, 1);
        for s in p.s.proj.list.iter().filter(|s| s.kind == PKind::WitherSkull) {
            ids.insert(s.id);
            let e = trace.entry(s.id).or_insert((s.pos, s.pos, 0));
            e.1 = s.pos;
            e.2 += 1;
        }
        seen = ids.len();
        hit |= p.s.life.fx.list.iter().any(|e| e.id == "minecraft:wither" && e.amp == 1);
        if hit && seen >= 2 {
            break;
        }
    }
    eprintln!("skulls {seen}, player withered {hit}, HP {}", p.s.life.vit.health);
    for (id, t) in trace.iter().take(6) {
        eprintln!("skull {id}: {t:?}");
    }
    if let Some(w) = p.s.mobs.list.iter().find(|m| m.kind == Kind::Wither) {
        eprintln!("wither {:?} target {:?} heads {:?}", w.pos(), w.target, w.wither.targets);
    }
    assert!(seen >= 1, "no skull");
    assert!(hit, "wither effect missing");
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Damage rules: summoning (refused except "killed"), armor against arrows, fire and
/// drowning refused; an accepted hit arms block destruction (20 ticks).
#[test]
fn wither_damage_rules() {
    let Some((mut p, dir)) = probe("f16hurt") else { return };
    let mut m = p.s.new_mob(Kind::Wither, [216.5, -59.0, 212.5], 0.0);
    m.wither.inv = 100;
    assert!(!p.s.mob_hurt(&mut m, "minecraft:player_attack", 5.0, Some(Ent::Player), None));
    assert!(!p.s.mob_hurt(&mut m, "minecraft:in_fire", 5.0, None, None));
    assert_eq!(m.wither.destroy_blocks_tick, 0);
    m.wither.inv = 0;
    assert!(!p.s.mob_hurt(&mut m, "minecraft:drown", 5.0, None, None));
    assert!(p.s.mob_hurt(&mut m, "minecraft:player_attack", 5.0, Some(Ent::Player), None));
    assert_eq!(m.wither.destroy_blocks_tick, 20);
    assert_eq!(m.wither.idle_head_updates, [3, 3]);
    m.health = 120.0;
    m.damage_cooldown = 0;
    assert!(!p.s.mob_hurt(&mut m, "minecraft:arrow", 5.0, Some(Ent::Player), None), "armor against the arrow");
    assert!(p.s.mob_hurt(&mut m, "minecraft:player_attack", 5.0, Some(Ent::Player), None));
    // Effects refused.
    assert!(!p.s.give_mob_effect(&mut m, "minecraft:regeneration", 100, 0));
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Fall without effect (fall-immune tag); melee hit from an undead refused even
/// when the attacker is out of the list (only `killer` describes it).
#[test]
fn wither_fall_and_undead_melee() {
    let Some((mut p, dir)) = probe("f16hurt2") else { return };
    let mut m = p.s.new_mob(Kind::Wither, [216.5, -59.0, 212.5], 0.0);
    m.wither.inv = 0;
    let health = m.health;
    assert!(!p.s.mob_hurt(&mut m, "minecraft:fall", 5.0, None, None));
    assert_eq!((m.health, m.wither.destroy_blocks_tick, m.wither.idle_head_updates), (health, 0, [0, 0]));
    let killer = |kind| {
        let rng = super::super::jrand::JRand::new(1);
        Some(crate::mobs::Killer { rng, kind, id: 9999, at: [216, -59, 213], silent: false })
    };
    p.s.mobs.killer = killer(Kind::Zombie);
    assert!(!p.s.mob_hurt(&mut m, "minecraft:mob_attack", 5.0, Some(Ent::Mob(9999)), None));
    assert_eq!((m.health, m.wither.destroy_blocks_tick), (health, 0));
    p.s.mobs.killer = killer(Kind::Creeper);
    assert!(p.s.mob_hurt(&mut m, "minecraft:mob_attack", 5.0, Some(Ent::Mob(9999)), None));
    p.s.mobs.killer = None;
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Death: Nether star with a long lifetime; a pig killed by the wither leaves a wither rose
/// on the grass.
#[test]
fn wither_star_and_rose() {
    let Some((mut p, dir)) = probe("f16loot") else { return };
    let w = p.s.new_mob(Kind::Wither, [216.5, -59.0, 220.5], 0.0);
    let wid = w.id;
    p.s.add_mob(w);
    p.run("setblock 212 -60 212 minecraft:grass_block\n");
    let mut pig = p.s.new_mob(Kind::Pig, [212.5, -59.0, 212.5], 0.0);
    assert!(p.s.mob_hurt(&mut pig, "minecraft:wither_skull", 100.0, Some(Ent::Mob(wid)), None));
    assert!(pig.dead);
    assert_eq!(name_at(&p, [212, -59, 212]), "minecraft:wither_rose");
    let i = p.s.mob_index(wid).unwrap();
    let mut w = p.s.mobs.list.take(i).unwrap();
    w.last_hurt_by_player = 100;
    p.s.mob_hurt(&mut w, "minecraft:player_attack", 1000.0, Some(Ent::Player), None);
    assert!(w.dead);
    let star = p.s.life.drops.iter().find(|d| d.stack.id == "minecraft:nether_star").expect("Nether star");
    assert_eq!(star.age, -6000);
    p.s.mobs.list.put(i, w);
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Name of the wither's bar as sent with it at its first tracking, after `commands`.
fn sent_bar_name(p: &mut Probe, commands: &[&str]) -> Nbt {
    p.s.sent.insert((0, 0));
    for command in commands {
        let _ = run(p, command);
    }
    tracked_bar_name(p)
}

fn tracked_bar_name(p: &mut Probe) -> Nbt {
    p.s.mobs_world_tick();
    let added = p.take_events().into_iter().find_map(|e| match e {
        Event::Boss(bar) => match bar.op {
            BossOp::Add { name, .. } => name,
            _ => None,
        },
        _ => None,
    });
    added.expect("bar added with a name")
}

/// Names sent to the players already holding a bar.
fn bar_renames(events: Vec<Event>) -> Vec<String> {
    let renamed = |e| match e {
        Event::Boss(bar) => match bar.op {
            BossOp::Name(name) => name.as_ref().map(shown_text),
            _ => None,
        },
        _ => None,
    };
    events.into_iter().filter_map(renamed).collect()
}

fn shown_text(name: &Nbt) -> String {
    let name = rc_text::from_nbt(name).expect("a text the client reads");
    rc_text::plain_text(&rc_text::flatten(&name, &Default::default()))
}

const TEAM: [&str; 2] = ["team add ashes", "team modify ashes prefix \"[A] \""];
const JOIN: &str = "team join ashes @e[type=minecraft:wither]";
const SUMMON_NAMED: &str =
    r#"summon minecraft:wither 5.5 -60 5.5 {NoAI:1b,CustomName:["King",{text:" of ashes",color:"gold"}]}"#;

/// The bar carries the wither's displayed name: the type, or the custom name whatever its form (a
/// list of parts included, each with its style), with the entity hover and the UUID insertion.
/// Before: a list of parts shown as the text of its debug form.
#[test]
fn the_bar_shows_the_displayed_name() {
    let (mut p, _dir) = new_world("wither-bar-type");
    let plain = sent_bar_name(&mut p, &["summon minecraft:wither 5.5 -60 5.5 {NoAI:1b}"]);
    assert_eq!(plain.get("translate").and_then(Nbt::as_str), Some("entity.minecraft.wither"));
    assert!(plain.get("hover_event").is_some() && plain.get("insertion").is_some(), "{plain:?}");

    let (mut p, _dir) = new_world("wither-bar-parts");
    let sent = sent_bar_name(&mut p, &[SUMMON_NAMED]);
    assert_eq!(shown_text(&sent), "King of ashes");
    let segments = rc_text::flatten(&rc_text::from_nbt(&sent).expect("read above"), &Default::default());
    assert!(segments.iter().any(|s| s.text == " of ashes" && s.style.color.is_some()), "style lost: {segments:?}");
}

/// The bar's name is taken with the wither's team at the moment the wither is built, read or given
/// a name. A team it joins right after its summoning, in the same tick and before any player is
/// shown the bar, stays out of it. Before: that team's prefix was shown.
#[test]
fn the_bar_name_keeps_the_team_of_the_moment_it_was_given() {
    let enlist_uuid = "team join ashes 00000001-0000-0002-0000-000300000004";
    let summon_enlisted = r#"summon minecraft:wither 5.5 -60 5.5 {NoAI:1b,UUID:[I;1,2,3,4],CustomName:"King"}"#;
    let rename = r#"data merge entity @e[type=minecraft:wither,limit=1] {CustomName:"Queen"}"#;
    let leave = "team leave @e[type=minecraft:wither]";
    for (tag, commands, expected) in [
        ("wither-bar-late-team", vec![SUMMON_NAMED, JOIN], "King of ashes"),
        ("wither-bar-enlisted", vec![enlist_uuid, summon_enlisted], "[A] King"),
        ("wither-bar-left-team", vec![enlist_uuid, summon_enlisted, leave], "[A] King"),
        ("wither-bar-renamed", vec![SUMMON_NAMED, JOIN, rename], "[A] Queen"),
    ] {
        let (mut p, _dir) = new_world(tag);
        let sent = sent_bar_name(&mut p, &[&TEAM[..], &commands[..]].concat());
        assert_eq!(shown_text(&sent), expected, "{tag}");
    }
}

/// The other ways to get a name: a wither built without data then enlisted keeps the bare type
/// name; read back from its chunk, it takes its team; a spawn egg gives its name on placement.
#[test]
fn the_bar_name_is_taken_when_built_read_or_placed() {
    let at = [5.5, -60.0, 5.5];
    let (mut p, _dir) = new_world("wither-bar-built");
    let wither = p.s.new_mob(Kind::Wither, at, 0.0);
    p.s.add_mob(wither);
    let built = sent_bar_name(&mut p, &[&TEAM[..], &[JOIN]].concat());
    assert_eq!(built.get("translate").and_then(Nbt::as_str), Some("entity.minecraft.wither"), "{built:?}");
    assert!(built.get("extra").is_none(), "team joined later shown: {built:?}");

    let (mut p, _dir) = new_world("wither-bar-read");
    p.s.sent.insert((0, 0));
    for command in TEAM.iter().chain(&[SUMMON_NAMED, JOIN]) {
        let _ = run(&mut p, command);
    }
    let i = p.s.mobs.list.iter().position(|m| m.kind == Kind::Wither).expect("wither summoned");
    let wither = p.s.mobs.remove_slot(i).expect("wither summoned");
    let saved = p.s.mob_nbt(&wither);
    p.s.next_entity += 1;
    let id = p.s.next_entity;
    p.s.adopt_with_passengers(id, &saved, None).expect("wither read back");
    let _ = run(&mut p, "team leave @e[type=minecraft:wither]");
    assert_eq!(shown_text(&tracked_bar_name(&mut p)), "[A] King of ashes");

    let (mut p, _dir) = new_world("wither-bar-egg");
    let named = Nbt::Compound(vec![("minecraft:custom_name".into(), Nbt::String("Hatched".into()))]);
    let egg = Stack { id: "minecraft:wither_spawn_egg".into(), count: 1, components: Some(named) };
    p.s.spawn_mob_from_stack(Kind::Wither, at, &egg);
    let placed = sent_bar_name(&mut p, &[&TEAM[..], &[JOIN]].concat());
    assert_eq!(shown_text(&placed), "Hatched");
}

/// Players already holding the bar get the new name at once when the wither is renamed (command,
/// name tag), with its team of that moment, and nothing when it only changes team.
#[test]
fn a_renamed_wither_renames_the_bar_at_once() {
    let (mut p, _dir) = new_world("wither-bar-rename");
    let _ = sent_bar_name(&mut p, &[&TEAM[..], &[SUMMON_NAMED]].concat());
    let mut after_join = run(&mut p, JOIN);
    p.s.mobs_world_tick();
    after_join.extend(p.take_events());
    assert_eq!(bar_renames(after_join), Vec::<String>::new());
    let renamed = run(&mut p, r#"data merge entity @e[type=minecraft:wither,limit=1] {CustomName:"Queen"}"#);
    assert_eq!(bar_renames(renamed), ["[A] Queen"]);

    let name = Nbt::Compound(vec![("minecraft:custom_name".into(), Nbt::String("Tagged".into()))]);
    let slot = 36;
    p.s.slots[slot] = Some(Stack { id: "minecraft:name_tag".into(), count: 1, components: Some(name) });
    let i = p.s.mobs.list.iter().position(|m| m.kind == Kind::Wither).expect("wither summoned");
    let mut wither = p.s.mobs.list.take(i).expect("wither summoned");
    assert!(p.s.important_interact(&mut wither, slot), "tag refused");
    p.s.mobs.list.put(i, wither);
    assert_eq!(bar_renames(p.take_events()), ["[A] Tagged"]);
}

/// Wither roses where the player died: (placed at its feet, dropped).
fn roses(p: &Probe) -> (bool, usize) {
    let dropped = p.s.life.drops.iter().filter(|d| d.stack.id == "minecraft:wither_rose").count();
    (name_at(p, [0, -60, 0]) == "minecraft:wither_rose", dropped)
}

/// A player killed by the first hit of a wither leaves a wither rose; one hurt by a wither then
/// killed by a zombie, or by a wither right after another player hurt it, leaves none. Before: the
/// killing hit's mob was not looked at, only the mob of an earlier hit, and never the players.
#[test]
fn the_killing_hit_decides_the_rose_of_a_player() {
    for (tag, wounded_by_wither, wounded_by_player, killer, rose) in [
        ("rose-one-hit", false, false, Kind::Wither, true),
        ("rose-zombie", true, false, Kind::Zombie, false),
        ("rose-player", false, true, Kind::Wither, false),
    ] {
        let (mut p, _dir) = new_world(tag);
        let wither = p.s.new_mob(Kind::Wither, [5.5, -60.0, 5.5], 0.0);
        p.s.add_mob(wither.clone());
        if wounded_by_wither {
            assert!(p.s.player_hurt_by_mob(&wither, "minecraft:wither_skull", 1.0, None), "{tag}: first hit refused");
        }
        if wounded_by_player {
            p.s.mobs.player_hurt_by_player = Some((p.s.player_id + 1, p.s.mobs.player_ticks));
        }
        let by = p.s.new_mob(killer, [3.5, -60.0, 3.5], 0.0);
        p.s.player_hurt_by_mob(&by, "minecraft:mob_attack", 1000.0, None);
        assert!(p.s.life.vit.dead, "{tag}: the player survived");
        assert_eq!(roses(&p), (rose, 0), "{tag}: rose (placed, dropped)");
    }
}
