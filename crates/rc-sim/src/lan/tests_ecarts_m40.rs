//! Style of a locator bar icon written without its namespace in the data of an entity.

use rc_proto::nbt::Nbt;
use rc_proto_v777::waypoint::{WaypointId, WaypointOp};

use super::tests_g3f05::open;
use super::tests_waypoints::{host_waypoints, run};
use crate::waypoints::Icon;

fn entity(icon: Vec<(&str, Nbt)>) -> Nbt {
    let icon = icon.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    Nbt::Compound(vec![("locator_bar_icon".into(), Nbt::Compound(icon))])
}

fn text(s: &str) -> Nbt {
    Nbt::String(s.into())
}

/// The style is completed with `minecraft`, `default` written short included (nothing is saved of
/// it); an icon without a valid style is the default one, colour included.
#[test]
fn icon_style_is_a_full_identifier() {
    let icon = |fields: Vec<(&str, Nbt)>| Icon::of_entity(Some(&entity(fields)));
    for style in ["bowtie", ":bowtie", "minecraft:bowtie"] {
        assert_eq!(icon(vec![("style", text(style))]).style, "minecraft:bowtie", "{style}");
    }
    assert_eq!(icon(vec![("style", text("mon:own"))]).style, "mon:own");
    assert_eq!(icon(vec![("style", text("default"))]), Icon::default());
    let mut short = entity(vec![("style", text("default"))]);
    Icon::rewrite(&mut short);
    assert!(short.get("locator_bar_icon").is_none(), "the default icon is not saved");
    for refused in [vec![], vec![("style", text("Bowtie"))], vec![("style", Nbt::Int(1))]] {
        let mut fields = refused;
        fields.push(("color", Nbt::Int(0xFF)));
        assert_eq!(icon(fields.clone()), Icon::default(), "{fields:?}");
    }
}

/// `/summon` of a mob and of an armor stand with a short style: the bar is sent the full
/// identifier, and the data read back or saved holds it.
#[test]
fn summoned_icon_is_sent_and_saved_with_its_full_style() {
    let mut t = open("waypoint-short-style");
    let around: Vec<(i32, i32)> = (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))).collect();
    t.s.load_now(&around);
    let at = t.s.pos;
    for kind in ["cow", "armor_stand"] {
        let (x, y, z) = (at[0] + 4.0, at[1], at[2]);
        let fields = r#"{NoAI:1b,NoGravity:1b,locator_bar_icon:{style:"bowtie"}}"#;
        assert!(run(&mut t, &format!("summon minecraft:{kind} {x} {y} {z} {fields}")).0, "summon {kind}");
        let one = format!("@e[type={kind},limit=1]");
        let ranged = format!("attribute {one} minecraft:waypoint_transmit_range base set 100");
        assert!(run(&mut t, &ranged).0, "range of {kind}");
        t.s.game_tick();
        t.s.tick += 1;
        t.s.waypoints.note_movement_packet(t.s.player_id);
        t.s.waypoints_sync();
        let styles: Vec<String> = host_waypoints(&t)
            .into_iter()
            .filter(|w| w.op == WaypointOp::Track && w.id != WaypointId::Uuid(t.s.uuid))
            .map(|w| w.style)
            .collect();
        assert_eq!(styles, ["minecraft:bowtie"], "{kind}");
        let same = format!(r#"execute if data entity {one} {{locator_bar_icon:{{style:"minecraft:bowtie"}}}}"#);
        assert!(run(&mut t, &same).0, "data of {kind}");
    }
    let root = entity(vec![("style", text(":bowtie"))]);
    crate::nbtio::set(&mut t.s.pdata.root, "locator_bar_icon", root.get("locator_bar_icon").cloned().unwrap());
    let file = t.s.player_nbt();
    let style = file.get("locator_bar_icon").and_then(|i| i.get("style")).and_then(Nbt::as_str);
    assert_eq!(style, Some("minecraft:bowtie"), "player file");
}
