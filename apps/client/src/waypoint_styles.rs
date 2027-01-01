//! Waypoint styles of the locator bar (`waypoint_style/*.json` of every namespace): the sprite of
//! a waypoint according to its distance.

use std::sync::Arc;

use hashbrown::HashMap;
use rc_assets::gui::{GuiAtlas, MISSING_SPRITE};
use rc_assets::source::{read_id, read_int};
use serde_json::Value;

/// Near and far distances (blocks) and names of the sprites in the interface atlas.
struct Style {
    near: i32,
    far: i32,
    sprites: Vec<Arc<str>>,
}

/// Styles by full identifier.
pub struct WaypointStyles {
    styles: HashMap<String, Style>,
    missing: Arc<str>,
}

/// `None`: the game refuses the file, its style is then unknown.
fn read(bytes: &[u8]) -> Option<Style> {
    let json: Value = serde_json::from_slice(bytes).ok()?;
    let distance = |key: &str, default: i32| match json.get(key).filter(|v| !v.is_null()) {
        Some(v) => read_int(v).filter(|d| (0..=60_000_000).contains(d)),
        None => Some(default),
    };
    let (near, far) = (distance("near_distance", 128)?, distance("far_distance", 332)?);
    let name = |v: &Value| {
        let id = read_id(Some(v))?;
        Some(match id.split_once(':')? {
            ("minecraft", path) => format!("hud/locator_bar_dot/{path}").into(),
            (namespace, path) => format!("{namespace}:hud/locator_bar_dot/{path}").into(),
        })
    };
    let sprites: Vec<Arc<str>> = json.get("sprites")?.as_array()?.iter().map(name).collect::<Option<_>>()?;
    (!sprites.is_empty() && near > 0 && near < far).then_some(Style { near, far, sprites })
}

impl WaypointStyles {
    /// The style files of the stack, each taken from the highest pack that has it.
    pub fn load(assets: &rc_assets::Assets, atlas: &GuiAtlas) -> Self {
        let files = assets.list("assets/*/waypoint_style/", ".json");
        let read = files.into_iter().filter_map(|file| {
            let bytes = assets.read(&file)?;
            Some((file, bytes))
        });
        Self::new(read, &|sprite| atlas.sprites.contains_key(sprite))
    }

    /// Styles of the files (path, contents); `known`: the sprites of the interface, the others
    /// being drawn as the missing texture.
    fn new(files: impl Iterator<Item = (String, Vec<u8>)>, known: &dyn Fn(&str) -> bool) -> Self {
        let missing: Arc<str> = MISSING_SPRITE.into();
        let mut styles = HashMap::new();
        for (file, bytes) in files {
            let id = file.strip_prefix("assets/").and_then(|f| f.split_once("/waypoint_style/"));
            let Some((namespace, path)) = id.and_then(|(ns, p)| Some((ns, p.strip_suffix(".json")?))) else { continue };
            let Some(mut style) = read(&bytes) else {
                eprintln!("waypoint style {namespace}:{path}: non-conforming definition, ignored");
                continue;
            };
            for sprite in style.sprites.iter_mut().filter(|s| !known(s)) {
                *sprite = missing.clone();
            }
            styles.insert(format!("{namespace}:{path}"), style);
        }
        WaypointStyles { styles, missing }
    }

    /// Sprite of `style` (full identifier) at the distance `d`: the first one below "near", the
    /// last one from "far", otherwise interpolated over the ones between them. Unknown style:
    /// missing texture.
    pub fn sprite(&self, style: &str, d: f32) -> &Arc<str> {
        let Some(Style { near, far, sprites: s }) = self.styles.get(style) else { return &self.missing };
        let last = s.len() - 1;
        let rank = if d < *near as f32 {
            0
        } else if d >= *far as f32 {
            last
        } else {
            match s.len() {
                1 => 0,
                3 => 1,
                n => 1 + ((d - *near as f32) / (far - near) as f32 * (n - 2) as f32).floor() as usize,
            }
        };
        &s[rank.min(last)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styles(files: &[(&str, &str)]) -> WaypointStyles {
        let files = files.iter().map(|(path, json)| ((*path).to_owned(), json.as_bytes().to_vec()));
        WaypointStyles::new(files, &|sprite| !sprite.ends_with("absent"))
    }

    /// The two styles of the game, as its files declare them.
    #[test]
    fn sprites_of_the_game_styles_by_distance() {
        let table = styles(&[
            (
                "assets/minecraft/waypoint_style/default.json",
                r#"{"sprites":["minecraft:default_0","minecraft:default_1","minecraft:default_2","minecraft:default_3"]}"#,
            ),
            (
                "assets/minecraft/waypoint_style/bowtie.json",
                r#"{"near_distance":64,"sprites":["bowtie","default_0","default_1","default_2","default_3"]}"#,
            ),
        ]);
        let cases = [
            ("minecraft:default", 127.9, "default_0"),
            ("minecraft:default", 128.0, "default_1"),
            ("minecraft:default", 230.0, "default_2"),
            ("minecraft:default", 332.0, "default_3"),
            ("minecraft:default", f32::INFINITY, "default_3"),
            ("minecraft:bowtie", 63.0, "bowtie"),
            ("minecraft:bowtie", 64.0, "default_0"),
            ("minecraft:bowtie", 300.0, "default_2"),
        ];
        for (style, d, sprite) in cases {
            assert_eq!(&**table.sprite(style, d), format!("hud/locator_bar_dot/{sprite}"), "{style} at {d}");
        }
    }

    /// A server may write the style without its namespace: the packet read by the client gives the
    /// sprite of the full identifier, not the missing texture.
    #[test]
    fn style_received_without_its_namespace_is_drawn() {
        use rc_packets::waypoint::{Waypoint, WaypointId, WaypointOp, WaypointPos, read_waypoint, write_waypoint};
        let table = styles(&[(
            "assets/minecraft/waypoint_style/bowtie.json",
            r#"{"near_distance":64,"sprites":["bowtie","default_0"]}"#,
        )]);
        for style in ["bowtie", ":bowtie", "minecraft:bowtie"] {
            let (id, pos) = (WaypointId::Uuid(1), WaypointPos::Block([0, 64, 0]));
            let mut sent = Vec::new();
            write_waypoint(&mut sent, &Waypoint { op: WaypointOp::Track, id, style: style.into(), color: None, pos });
            let got = read_waypoint(&mut rc_proto::Reader::new(&sent)).expect("packet");
            assert_eq!(&**table.sprite(&got.style, 63.0), "hud/locator_bar_dot/bowtie", "{style}");
        }
    }

    /// The files of the installed game, with its interface atlas: both styles read, every sprite
    /// found. Skipped without the game.
    #[test]
    fn styles_of_the_installed_game_are_all_drawn() {
        let install = rc_testdata::need(rc_data::locate(rc_data::game::VERSION).ok(), "installed game");
        let assets = install.and_then(|i| rc_assets::Assets::for_install(&i.client_jar, &[], None).ok());
        let Some(assets) = rc_testdata::need(assets, "game resources") else { return };
        let table = WaypointStyles::load(&assets, &GuiAtlas::load(&assets));
        let mut names: Vec<&str> = table.styles.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["minecraft:bowtie", "minecraft:default"]);
        for style in names {
            assert!(table.styles[style].sprites.iter().all(|s| **s != *MISSING_SPRITE), "{style}");
        }
        assert_eq!(&**table.sprite("minecraft:bowtie", 63.9), "hud/locator_bar_dot/bowtie");
    }

    /// A pack adds its styles, in its own namespace; one the game would refuse, or that no pack
    /// has, gives the missing texture, never the default style.
    #[test]
    fn styles_come_from_the_packs() {
        let sprites = r#""sprites":["mon:a","mon:b","c"]"#;
        let bad = [
            format!(r#"{{"near_distance":20,"far_distance":20,{sprites}}}"#),
            format!(r#"{{"near_distance":0,{sprites}}}"#),
            format!(r#"{{"near_distance":1,"far_distance":60000001,{sprites}}}"#),
            format!(r#"{{"near_distance":true,{sprites}}}"#),
            r#"{"sprites":[]}"#.to_owned(),
            r#"{"sprites":["Upper"]}"#.to_owned(),
            r#"{}"#.to_owned(),
        ];
        let good = format!(r#"{{"near_distance":10,"far_distance":20,{sprites}}}"#);
        let mut files = vec![
            ("assets/mon/waypoint_style/style.json".to_owned(), good),
            ("assets/mon/waypoint_style/deep/one.json".to_owned(), r#"{"sprites":["mon:absent"]}"#.to_owned()),
        ];
        files.extend(bad.into_iter().enumerate().map(|(i, f)| (format!("assets/mon/waypoint_style/bad{i}.json"), f)));
        let files: Vec<(&str, &str)> = files.iter().map(|(p, f)| (p.as_str(), f.as_str())).collect();
        let table = styles(&files);
        let at = |d: f32| &**table.sprite("mon:style", d);
        assert_eq!([at(5.0), at(15.0)], ["mon:hud/locator_bar_dot/a", "mon:hud/locator_bar_dot/b"]);
        assert_eq!([at(19.9), at(25.0)], ["mon:hud/locator_bar_dot/b", "hud/locator_bar_dot/c"]);
        assert_eq!(&**table.sprite("mon:deep/one", 5.0), MISSING_SPRITE, "sprite in no pack");
        assert_eq!(&**table.sprite("mon:unknown", 5.0), MISSING_SPRITE);
        for i in 0..7 {
            assert_eq!(&**table.sprite(&format!("mon:bad{i}"), 5.0), MISSING_SPRITE, "file {i}");
        }
    }
}
