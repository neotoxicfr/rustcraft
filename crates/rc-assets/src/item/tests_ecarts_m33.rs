//! Item definitions of a pack: chest model (any texture of the resources, lid opening, half of a
//! double chest), dates (letters, named zones, languages). Definitions and textures written here
//! (no game data); the expected dates were read from the date library that the game uses.

use super::tests_g2f04::{T as Stack, V};
use super::*;

const PNG: &[u8] = b"not read here";

/// Data of the chest layer of `model`, among packs that hold three chest textures.
fn chest(model: &str) -> Vec<u32> {
    let definition = format!(r#"{{"model":{{"type":"special","base":"item/chest","model":{model}}}}}"#);
    let files: [(&str, &[u8]); 4] = [
        ("assets/minecraft/items/chest.json", definition.as_bytes()),
        ("assets/pack/textures/entity/chest/gold.png", PNG),
        ("assets/pack/textures/entity/chest/old/oak.png", PNG),
        ("assets/minecraft/textures/entity/chest/normal.png", PNG),
    ];
    let dir = crate::source::testkit::dir("m33-chest", &files);
    let assets = Assets::new(vec![crate::source::Source::dir(&dir)]);
    let models = ItemModels::load(&assets, ["minecraft:chest"]);
    let (mut layers, mut key) = (Vec::new(), Vec::new());
    let (stack, env) = (Stack::default(), V::default());
    models.layers("minecraft:chest", "minecraft:chest", &stack, &env, 0, &mut layers, &mut key);
    let _ = std::fs::remove_dir_all(dir);
    layers[0].tints.to_vec()
}

#[test]
fn chest_model_keeps_its_texture_its_lid_and_its_half() {
    let game = CHEST_TEXTURES.len() as u32;
    assert_eq!(chest(r#"{"type":"chest","texture":"normal"}"#), [0]);
    // The textures of the packs follow those of the game, in alphabetical order.
    assert_eq!(chest(r#"{"type":"chest","texture":"pack:gold"}"#), [game]);
    assert_eq!(chest(r#"{"type":"chest","texture":"pack:old/oak"}"#), [game + 1]);
    assert_eq!(chest(r#"{"type":"chest","texture":"pack:absent"}"#), [u32::MAX]);
    let open = 0.5f32.to_bits();
    assert_eq!(chest(r#"{"type":"chest","texture":"normal","openness":0.5}"#), [0, open, 0]);
    assert_eq!(chest(r#"{"type":"chest","texture":"normal","chest_type":"left"}"#), [0, 0, 1]);
    assert_eq!(chest(r#"{"type":"chest","texture":"normal","openness":0.5,"chest_type":"right"}"#), [0, open, 2]);
}

/// 24 December 2026, 23:30:05.123 UTC (a Thursday).
const T: i64 = 1_798_155_005_123;

fn date(pattern: &str, locale: &str, zone: &str, ms: i64) -> String {
    let zone = time_zone(Some(zone)).expect("known zone");
    let off = match &zone {
        TimeZone::Named(id) => zones::offset_secs(id, ms).expect("offset"),
        TimeZone::Fixed(off) => *off,
        TimeZone::System => unreachable!("named"),
    };
    let mut s = String::new();
    local_time::format(pattern, locale, ms, &zone, off, &mut s);
    s
}

/// Each letter repeated one to six times.
fn repeated(letter: &str, locale: &str, zone: &str) -> String {
    (1..=6).map(|n| date(&letter.repeat(n), locale, zone, T)).collect::<Vec<_>>().join("|")
}

#[test]
fn every_letter_of_a_date_pattern() {
    let root = [
        "G CE|CE|CE|CE|CE|CE",
        "y 2026|26|2026|2026|02026|002026",
        "Y 2026|26|2026|2026|02026|002026",
        "u 2026|2026|2026|2026|02026|002026",
        "U 2026|26|2026|2026|02026|002026",
        "Q 4|04|Q4|Q4|4|4",
        "M 12|12|M12|M12|12|000012",
        "w 52|52|052|0052|00052|000052",
        "W 4|04|004|0004|00004|000004",
        "g 2461399|2461399|2461399|2461399|2461399|2461399",
        "E Thu|Thu|Thu|Thu|T|Thu",
        "e 5|05|Thu|Thu|T|Thu",
        "c 5|5|Thu|Thu|T|Thu",
        "a PM|PM|PM|PM|PM|PM",
        "b PM|PM|PM|PM|PM|PM",
        "B PM|PM|PM|PM|PM|PM",
        "l |||||",
        "z UTC|UTC|UTC|GMT+00:00|GMT+00:00|GMT+00:00",
        "Z +0000|+0000|+0000|GMT+00:00|Z|GMT+00:00",
        "O GMT+0|null|null|GMT+00:00|null|null",
        "v GMT+0|null|null|GMT+00:00|null|null",
        "V utc|UTC|Unknown|GMT+00:00|null|null",
        "X Z|Z|Z|Z|Z|null",
        "x +00|+0000|+00:00|+0000|+00:00|null",
    ];
    for line in root {
        let (letter, expected) = line.split_once(' ').expect("letter");
        assert_eq!(repeated(letter, "", "UTC"), expected, "{letter}");
    }
    let english = [
        "G AD|AD|AD|Anno Domini|A|AD",
        "M 12|12|Dec|December|D|000012",
        "e 5|05|Thu|Thursday|T|Th",
        "b PM|PM|PM|PM|p|PM",
        "B at night|at night|at night|at night|at night|at night",
        "V utc|UTC|Unknown Location|GMT+00:00|null|null",
    ];
    for line in english {
        let (letter, expected) = line.split_once(' ').expect("letter");
        assert_eq!(repeated(letter, "en_US", "UTC"), expected, "{letter}");
    }
    let shifted = "GMT-5:30|GMT-5:30|GMT-5:30|GMT-05:30|GMT-05:30|GMT-05:30";
    assert_eq!(repeated("z", "", "GMT-05:30"), shifted);
    assert_eq!(repeated("V", "", "GMT-05:30"), "unk|GMT-05:30|Unknown|GMT-05:30|null|null");
    assert_eq!(date("z zzzz v vvvv V VV", "en", "Etc/GMT", T), "GMT Greenwich Mean Time GMT Greenwich Mean Time gmt Etc/GMT");
    assert_eq!(date("z V VV VVVV", "", "Etc/GMT+3", T), "GMT-3 utcw03 Etc/GMT+3 GMT-03:00");
    // Noon has its name when nothing written says otherwise.
    let noon = 1_767_268_805_000; // 1 January 2026, 12:00:05
    let texts = ["b", "b mm", "b ss", "bbbbb", "B"].map(|p| date(p, "en", "UTC", noon));
    assert_eq!(texts, ["noon", "noon 00", "PM 05", "n", "noon"]);
    let later = ["b", "b mm", "B mm"].map(|p| date(p, "en", "UTC", noon + 1_795_000));
    assert_eq!(later, ["noon", "PM 30", "in the afternoon 30"]);
}

/// Weeks from Sunday to Saturday, the one of 1 January being the first of its year.
#[test]
fn weeks_around_a_new_year() {
    let day = |n: i64| date("yyyy-MM-dd Y w W e", "", "UTC", 1_735_171_200_000 + n * 86_400_000);
    let expected = [
        (0, "2024-12-26 2024 52 4 5"),
        (2, "2024-12-28 2024 52 4 7"),
        (3, "2024-12-29 2025 1 5 1"),
        (5, "2024-12-31 2025 1 5 3"),
        (6, "2025-01-01 2025 1 1 4"),
        (9, "2025-01-04 2025 1 1 7"),
        (10, "2025-01-05 2025 2 2 1"),
        (37, "2025-02-01 2025 5 1 7"),
        (38, "2025-02-02 2025 6 2 1"),
    ];
    for (n, text) in expected {
        assert_eq!(day(n), text);
    }
}

/// Item models of a pack whose only definition chooses by date between `yes` and `no`.
fn dated(test: &str, property: &str, case: &str) -> ItemModels {
    let definition = format!(
        r#"{{"model":{{"type":"select","property":"local_time",{property},
        "cases":[{{"when":"{case}","model":{{"type":"empty"}}}}],"fallback":{{"type":"model","model":"item/no"}}}}}}"#
    );
    let dir = crate::source::testkit::dir(test, &[("assets/minecraft/items/clock.json", definition.as_bytes())]);
    let models = ItemModels::load(&Assets::new(vec![crate::source::Source::dir(&dir)]), ["minecraft:clock"]);
    let _ = std::fs::remove_dir_all(dir);
    models
}

/// The case of the date is taken (it draws nothing), on a system set to UTC.
#[cfg(windows)]
fn taken(models: &ItemModels, now: i64) -> bool {
    let (mut layers, mut key) = (Vec::new(), Vec::new());
    let env = V { now: Some(now), ..V::default() };
    models.layers("minecraft:clock", "minecraft:clock", &Stack::default(), &env, 0, &mut layers, &mut key);
    layers.is_empty()
}

#[test]
fn a_definition_with_a_refused_date_is_dropped() {
    let definition = |property| dated("m33-date", property, "x").defs.contains_key("minecraft:clock");
    assert!(definition(r#""pattern":"HH:mm 'jinn'","time_zone":"GMT+1""#));
    assert!(!definition(r#""pattern":"HH:mm j""#), "letter of no date");
    assert!(!definition(r#""pattern":"HH:mm","time_zone":"GMT+24""#), "zone of no hour");
}

/// Places and languages: read from the system, which has them all under Windows.
#[cfg(windows)]
#[test]
fn dates_of_a_named_zone_and_of_a_language() {
    // 14 November 2023, 22:13:20 UTC: already the 15th in Tokyo.
    let models = dated("m33-zone", r#""pattern":"yyyy-MM-dd HH:mm","time_zone":"Asia/Tokyo""#, "2023-11-15 07:13");
    assert!(taken(&models, 1_700_000_000_000));
    let unknown = dated("m33-zone", r#""pattern":"HH:mm","time_zone":"Nowhere/Nothing""#, "x");
    assert!(!unknown.defs.contains_key("minecraft:clock"));

    // Summer time of the place at that instant.
    assert_eq!(date("HH:mm z", "", "Europe/Paris", T), "00:30 GMT+1");
    assert_eq!(date("HH:mm z", "", "Europe/Paris", 1_783_900_800_000), "02:00 GMT+2");
    assert_eq!(repeated("V", "", "Europe/Paris"), "frpar|Europe/Paris|Paris|FR|null|null");
    assert_eq!(date("z|zzzz|v|vvvv", "en_US", "America/New_York", T), "EST|Eastern Standard Time|ET|Eastern Time");
    let french = date("EEEE d MMMM yyyy HH:mm", "fr_FR", "Europe/Paris", T);
    assert_eq!(french, "vendredi 25 d\u{e9}cembre 2026 00:30");
    assert_eq!(date("d MMM e", "de", "GMT+1", T), "25 Dez. 5");
}

/// Stack that says how many times its components are read; `lore` is the only one it has.
struct Asked {
    times: std::cell::Cell<u32>,
    key: u64,
    lore: Value,
}

impl StackView for Asked {
    fn has(&self, component: &str) -> bool {
        component == "minecraft:lore"
    }
    fn component_test(&self, kind: &str, value: &Value) -> bool {
        self.times.set(self.times.get() + 1);
        kind == "minecraft:custom_data" && value["a"] == 1
    }
    fn component_is(&self, component: &str, value: &Value) -> bool {
        self.times.set(self.times.get() + 1);
        component == "minecraft:lore" && *value == self.lore
    }
    fn content_key(&self) -> Option<u64> {
        Some(self.key)
    }
}

#[test]
fn component_tests_are_asked_once_per_stack_and_survive_the_cache() {
    let load = |model: &str| {
        let definition = format!(r#"{{"model":{model}}}"#);
        let files = [("assets/minecraft/items/clock.json", definition.as_bytes())];
        let dir = crate::source::testkit::dir("m33-component", &files);
        let models = ItemModels::load(&Assets::new(vec![crate::source::Source::dir(&dir)]), ["minecraft:clock"]);
        let _ = std::fs::remove_dir_all(dir);
        models
    };
    let count = |models: &ItemModels, stack: &Asked| {
        let (mut layers, mut key) = (Vec::new(), Vec::new());
        models.layers("minecraft:clock", "minecraft:clock", stack, &V::default(), 0, &mut layers, &mut key);
        layers.len()
    };
    let one = r#"{"type":"model","model":"item/a"}"#;
    let definition = format!(
        r#"{{"type":"composite","models":[
        {{"type":"condition","property":"component","predicate":"custom_data","value":{{"a":1}},
          "on_true":{one},"on_false":{{"type":"empty"}}}},
        {{"type":"select","property":"component","component":"lore","cases":[{{"when":["x","y"],"model":{one}}}],
          "fallback":{{"type":"empty"}}}}]}}"#
    );
    let stack = |key, lore| Asked { times: Default::default(), key, lore };
    // The list of the case is a value of its own: a component may be a list.
    let lore = stack(1, serde_json::json!(["x", "y"]));
    let mut models = load(&definition);
    assert_eq!(count(&models, &lore), 2);
    assert_eq!(lore.times.get(), 4, "a condition, then three values");
    assert_eq!((count(&models, &lore), lore.times.get()), (2, 4), "same stack: answers kept");
    let other = stack(2, serde_json::json!("y"));
    assert_eq!((count(&models, &other), other.times.get()), (2, 3));

    // Written in the cache of the resources, then read back.
    let node = &mut models.defs.get_mut("minecraft:clock").expect("definition").0;
    let mut written = crate::cache::W::default();
    crate::cache::Codec::enc(node, &mut written);
    let read: Node = crate::cache::Codec::dec(&mut crate::cache::R::new(&written.buf)).expect("read back");
    let mut twice = crate::cache::W::default();
    crate::cache::Codec::enc(&read, &mut twice);
    assert_eq!(twice.buf, written.buf);
    *node = read;
    let again = stack(1, serde_json::json!("z"));
    assert_eq!((count(&models, &again), again.times.get()), (1, 4), "the answers are not written");

    let refused = |select: &str| {
        let model = format!(r#"{{"type":"select",{select},"cases":[],"fallback":{one}}}"#);
        !load(&model).defs.contains_key("minecraft:clock")
    };
    assert!(refused(r#""property":"component""#), "no component named");
    assert!(refused(r#""property":"no_such_property""#));
    assert!(!refused(r#""property":"component","component":"rarity""#));
}
