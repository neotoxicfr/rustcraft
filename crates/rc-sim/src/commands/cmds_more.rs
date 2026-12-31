//! `recipe give|take` (the player's recipe book) and `bossbar` (custom boss bars).

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_packets::play::{BossEvent, BossOp};
use rc_text::Component;

use super::cmds_basic::Track;
use super::ents::E;
use super::hash_order::string_hash;
use super::src::{Fail, Src};
use super::text::{self, lit};
use super::{Parsed, R, Seg, args};
use crate::server::Server;
use crate::tr;

/// Custom boss bar (`custom_boss_events.dat`).
#[derive(Debug, Clone)]
pub struct Bar {
    pub id: String,
    pub uuid: u128,
    pub name: Nbt,
    pub color: String,
    pub style: String,
    pub value: i32,
    pub max: i32,
    pub visible: bool,
    /// Registered players (UUID, connected or not), in the order they were added.
    pub players: Vec<u128>,
    pub darken: bool,
    pub music: bool,
    pub fog: bool,
}

const BAR_COLORS: [&str; 7] = ["pink", "blue", "red", "green", "yellow", "purple", "white"];
const BAR_STYLES: [&str; 5] = ["progress", "notched_6", "notched_10", "notched_12", "notched_20"];

impl Bar {
    /// Name in brackets; color (formatting of the bar color), hover and insertion
    /// set on the brackets: the name keeps its own color.
    fn display(&self) -> Component {
        let c = rc_text::from_nbt(&self.name).unwrap_or_else(|| lit(self.id.clone()));
        let mut b = text::brackets(c);
        let format = match self.color.as_str() {
            "pink" => "red",
            "blue" => "blue",
            "red" => "dark_red",
            "green" => "green",
            "yellow" => "yellow",
            "purple" => "dark_blue",
            _ => "white",
        };
        b.style.color = rc_text::parse_color(format);
        text::hover_text(&mut b, lit(self.id.clone()));
        b.style.insertion = Some(std::sync::Arc::from(self.id.as_str()));
        b
    }

    /// Shown to this player: visible and player registered.
    pub fn shown_to(&self, player: u128) -> bool {
        self.visible && self.players.contains(&player)
    }

    /// Packet flags: darken 1, music 2, fog 4.
    fn flags(&self) -> u8 {
        u8::from(self.darken) | u8::from(self.music) << 1 | u8::from(self.fog) << 2
    }

    /// The game's progress: value over max in 32-bit floats brought into [0, 1], a NaN kept (0 /
    /// 0, as `f32::clamp` keeps it); a max of 0 fills the bar for a positive value, like the
    /// game's.
    pub(crate) fn progress(&self) -> f32 {
        (self.value as f32 / self.max as f32).clamp(0.0, 1.0)
    }

    /// Sets the value (`max`: false) or the maximum, and whether the progress changed: the game
    /// sends the progress to the bar's players only then (an exact float comparison, so a NaN
    /// progress counts as changed every time, like the game's).
    pub(crate) fn set_value_or_max(&mut self, max: bool, v: i32) -> bool {
        let before = self.progress();
        if max {
            self.max = v;
        } else {
            self.value = v;
        }
        self.progress() != before
    }
}

/// Slots the game's table of boss bars starts with.
const FIRST_BAR_SLOTS: usize = 16;

/// Adds `b` to `bars`, kept in the order the game walks them (`bossbar list`, and what a player
/// entering is sent): by slot of its hash table, whose `slots` double past three quarters full and
/// never go down; bars of the same slot in the order they came.
fn file_bar(bars: &mut Vec<Bar>, slots: &mut usize, b: Bar) {
    bars.push(b);
    *slots = (*slots).max(FIRST_BAR_SLOTS);
    while bars.len() * 4 > *slots * 3 {
        *slots *= 2;
    }
    let mask = *slots - 1;
    bars.sort_by_key(|b| {
        let (ns, path) = b.id.split_once(':').unwrap_or(("minecraft", &b.id));
        let h = string_hash(ns).wrapping_mul(31).wrapping_add(string_hash(path)) as u32;
        (h ^ (h >> 16)) as usize & mask
    });
}

/// The saved bars, in the order the game walks them, and the slots of its table.
pub(crate) fn load_bars(world: &std::path::Path) -> (Vec<Bar>, usize) {
    let (mut bars, mut slots) = (Vec::new(), FIRST_BAR_SLOTS);
    for b in read_bars(world) {
        file_bar(&mut bars, &mut slots, b);
    }
    (bars, slots)
}

/// Bars read from `data/minecraft/custom_boss_events.dat`.
fn read_bars(world: &std::path::Path) -> Vec<Bar> {
    let p = world.join("data").join("minecraft").join("custom_boss_events.dat");
    let root = crate::saved_data::read(&p, rc_datafix::SavedData::CustomBossEvents);
    let Some(Nbt::Compound(f)) = root.as_ref().and_then(|r| r.get("data")) else {
        return Vec::new();
    };
    let mut rng = crate::rng::Rng::from_time();
    f.iter()
        .map(|(id, v)| {
            let b = |k: &str, d: bool| crate::nbtio::int(v, k).map_or(d, |x| x != 0);
            let s = |k: &str, d: &str| v.get(k).and_then(Nbt::as_str).unwrap_or(d).to_owned();
            let mut players: Vec<u128> = Vec::new();
            for u in crate::nbtio::list(v.get("Players")).iter().filter_map(|u| crate::nbtio::uuid(Some(u))) {
                if !players.contains(&u) {
                    players.push(u); // set of UUIDs
                }
            }
            Bar {
                id: id.clone(),
                uuid: (rng.next_long() as u128) << 64 | rng.next_long() as u64 as u128,
                name: v.get("Name").cloned().unwrap_or_else(|| Nbt::String(id.clone())),
                color: s("Color", "white"),
                style: s("Overlay", "progress"),
                value: crate::nbtio::int(v, "Value").unwrap_or(0) as i32,
                max: crate::nbtio::int(v, "Max").unwrap_or(100) as i32,
                visible: b("Visible", false),
                players,
                darken: b("DarkenScreen", false),
                music: b("PlayBossMusic", false),
                fog: b("CreateWorldFog", false),
            }
        })
        .collect()
}

/// Compound of a bar: like the game's codec, a field equal to its default value is omitted.
fn bar_nbt(b: &Bar) -> Nbt {
    let mut f = vec![("Name".into(), b.name.clone())];
    let mut opt = |k: &str, v: Nbt, default: bool| {
        if !default {
            f.push((k.into(), v));
        }
    };
    opt("Visible", Nbt::Byte(1), !b.visible);
    opt("Value", Nbt::Int(b.value), b.value == 0);
    opt("Max", Nbt::Int(b.max), b.max == 100);
    opt("Color", Nbt::String(b.color.clone()), b.color == "white");
    opt("Overlay", Nbt::String(b.style.clone()), b.style == "progress");
    opt("DarkenScreen", Nbt::Byte(1), !b.darken);
    opt("PlayBossMusic", Nbt::Byte(1), !b.music);
    opt("CreateWorldFog", Nbt::Byte(1), !b.fog);
    opt(
        "Players",
        Nbt::List(b.players.iter().map(|u| crate::nbtio::uuid_nbt(*u)).collect()),
        b.players.is_empty(),
    );
    Nbt::Compound(f)
}

/// `custom_boss_events.dat` to write.
pub(crate) fn bars_job(world: &std::path::Path, bars: &[Bar]) -> crate::save::Job {
    let data = bars.iter().map(|b| (b.id.clone(), bar_nbt(b))).collect();
    let root = Nbt::Compound(vec![
        ("data".into(), Nbt::Compound(data)),
        ("DataVersion".into(), Nbt::Int(crate::chunk::DATA_VERSION)),
    ]);
    crate::save::Job::Dat {
        path: world.join("data").join("minecraft").join("custom_boss_events.dat"),
        nbt: crate::nbtio::encode_root(&root),
        backup: false,
    }
}

/// Special recipe type (never added to the book).
pub(super) fn special(v: &serde_json::Value) -> bool {
    let t = v.get("type").and_then(serde_json::Value::as_str).unwrap_or("");
    t.starts_with("minecraft:crafting_special_") || matches!(t, "minecraft:crafting_decorated_pot" | "minecraft:brewing")
}

impl Server {
    /// `recipe give|take` of the recipes `all` for the installed player: how many book displays
    /// it gained or lost (the game counts displays, not recipes: a map copy shows 8).
    fn change_known_recipes(&mut self, all: &[String], give: bool) -> i32 {
        if give {
            let new: Vec<String> = all
                .iter()
                .filter(|id| !self.life.known.contains(*id))
                .filter(|id| self.life.pack.get("recipe", id).is_some_and(|v| !special(&v)))
                .cloned()
                .collect();
            return self.award_recipes(&new) as i32;
        }
        let gone: Vec<String> = all.iter().filter(|id| self.life.known.contains(*id)).cloned().collect();
        let mut idx = Vec::new();
        for id in &gone {
            self.life.known.remove(id);
            self.life.highlight.remove(id);
            if let Some(i) = self.life.recipes.index(id) {
                idx.extend(self.life.recipes.displays(i));
            }
        }
        let removed = idx.len() as i32;
        if !idx.is_empty() {
            let _ = self.send(Event::Recipes(rc_client::recipes::RecipeEvent::Remove(idx)));
        }
        removed
    }

    pub(crate) fn cmd_recipe(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let give = seg.path.get(1).map(String::as_str) == Some("give");
        let targets = self.arg_players(s, &p.arg(seg, "targets").unwrap_or_default())?;
        let which = p.arg(seg, "recipe");
        let all: Vec<String> = match &which {
            Some(r) => {
                let id = args::id(r);
                // A special recipe is refused like an unknown one: the book never holds it.
                if self.life.pack.get("recipe", &id).is_none_or(|v| special(&v)) {
                    return Err(Fail(tr!("argument.resource.not_found", id, "minecraft:recipe")));
                }
                vec![id]
            }
            None => self.cmd.server_regs.get("minecraft:recipe").cloned().unwrap_or_default(),
        };
        let mut t: Track<super::cmds_basic::Touched> = Track::default();
        for e in targets {
            let Some(n) = self.on_player(e, |sv| sv.change_known_recipes(&all, give)) else { continue };
            t.track(self.touched(e), n);
        }
        let k = if give { "give" } else { "take" };
        let total = t.total;
        self.track_feedback(
            s,
            &t,
            false,
            Some(Fail(tr!(&format!("commands.recipe.{k}.failed")))),
            |sv, n| tr!(&format!("commands.recipe.{k}.success.single"), total, sv.touched_name(n)),
            |c| tr!(&format!("commands.recipe.{k}.success.multiple"), total, c),
        )
    }

    pub(crate) fn bar(&self, id: &str) -> Result<Bar, Fail> {
        self.bar_ref(id).cloned()
    }

    /// The boss bar `id`, read in place.
    fn bar_index(&self, id: &str) -> Result<usize, Fail> {
        self.cmd.bars.iter().position(|b| b.id == id).ok_or_else(|| Fail(tr!("commands.bossbar.unknown", id)))
    }

    fn bar_ref(&self, id: &str) -> Result<&Bar, Fail> {
        Ok(&self.cmd.bars[self.bar_index(id)?])
    }

    /// Reply of `bossbar get <id> <what>` (`players`: the players in game it names).
    fn bossbar_get_message(&self, b: &Bar, what: Option<&str>) -> Component {
        match what {
            Some("max") => tr!("commands.bossbar.get.max", b.display(), b.max),
            Some("visible") if b.visible => tr!("commands.bossbar.get.visible.visible", b.display()),
            Some("visible") => tr!("commands.bossbar.get.visible.hidden", b.display()),
            Some("players") => {
                let online = self.bar_players_in_game(b);
                if online.is_empty() {
                    return tr!("commands.bossbar.get.players.none", b.display());
                }
                let names = online.iter().map(|&e| self.ent_display(e)).collect();
                tr!("commands.bossbar.get.players.some", b.display(), online.len() as i32, text::list(names))
            }
            _ => tr!("commands.bossbar.get.value", b.display(), b.value),
        }
    }

    fn bar_shown(&self, b: &Bar) -> bool {
        b.shown_to(self.uuid)
    }

    /// The players in game a bar names, in list order (visible or not).
    fn bar_players_in_game(&self, b: &Bar) -> Vec<E> {
        self.listed_players().map(|p| p.entity()).filter(|&e| b.players.contains(&self.ent_uuid(e))).collect()
    }

    /// The players a bar shows to now: those in game it names, when it is visible.
    fn bar_viewers(&self, b: &Bar) -> Vec<E> {
        if b.visible { self.bar_players_in_game(b) } else { Vec::new() }
    }

    /// A custom bar is shown to the players it names, whatever dimension the command runs in
    /// (`execute in`): unlike an entity's or a raid's bar, it belongs to no world. Each of them
    /// is sent the change, nobody else.
    pub(crate) fn bar_send(&self, b: &Bar, op: BossOp) {
        if !b.visible {
            return;
        }
        // Each viewer gets its own packet: their order across clients is unobservable, so the
        // players are walked in place (a store into a bar may run every tick).
        let current = b.players.contains(&self.uuid).then_some(E::Player);
        let others = self.other_players().filter(|c| b.players.contains(&c.uuid)).map(|c| E::OtherPlayer(c.player_id));
        for e in current.into_iter().chain(others) {
            if let Some(seat) = self.seat_of_player(e) {
                self.send_to(seat, Event::Boss(BossEvent { id: b.uuid, op: op.clone() }));
            }
        }
    }

    fn bar_add_packet(&self, b: &Bar) -> BossOp {
        BossOp::Add {
            name: Some(b.name.clone()),
            progress: b.progress(),
            color: BAR_COLORS.iter().position(|c| *c == b.color).unwrap_or(6) as i32,
            style: BAR_STYLES.iter().position(|c| *c == b.style).unwrap_or(0) as i32,
            flags: b.flags(),
        }
    }

    fn bar_update(&mut self, b: Bar) {
        if let Some(x) = self.cmd.bars.iter_mut().find(|x| x.id == b.id) {
            *x = b;
        }
    }

    /// Entering the game: the custom bars that name the arriving player, to that player alone.
    pub(crate) fn send_bossbars(&self) {
        for b in &self.cmd.bars {
            if self.bar_shown(b) {
                self.send_personal(Event::Boss(BossEvent { id: b.uuid, op: self.bar_add_packet(b) }));
            }
        }
    }

    pub(crate) fn cmd_bossbar(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let w: Vec<&str> = seg.path.iter().map(String::as_str).collect();
        let id = args::id(&p.arg(seg, "id").unwrap_or_default());
        let writes = !matches!(w.get(1).copied(), Some("list" | "get"));
        if writes && !self.cmd.paths.bossbar_dirty {
            // Former path: any write attempt marked the bars to save, an unchanged `set` too.
            self.cmd.bars_dirty = true;
        }
        let result = self.bossbar_run(s, p, seg, &w, id);
        // Every success of `add`, `remove` and `set` changed a bar (an unchanged `set` fails).
        if writes && result.is_ok() {
            self.cmd.bars_dirty = true;
        }
        result
    }

    fn bossbar_run(&mut self, s: &Src, p: &Parsed, seg: &Seg, w: &[&str], id: String) -> R {
        match w.get(1).copied() {
            Some("list") => {
                self.ok_with(s, |sv| match sv.cmd.bars.len() {
                    0 => tr!("commands.bossbar.list.bars.none"),
                    n => {
                        let names = sv.cmd.bars.iter().map(Bar::display).collect();
                        tr!("commands.bossbar.list.bars.some", n, text::list(names))
                    }
                });
                Ok(self.cmd.bars.len() as i32)
            }
            Some("add") => {
                if self.cmd.bars.iter().any(|b| b.id == id) {
                    return Err(Fail(tr!("commands.bossbar.create.failed", id)));
                }
                let c = self.arg_component(s, &p.arg(seg, "name").unwrap_or_default(), None)?;
                let uuid = (self.life.rng.next_long() as u128) << 64 | self.life.rng.next_long() as u64 as u128;
                let b = Bar {
                    id,
                    uuid,
                    name: text::to_nbt(&c),
                    color: "white".into(),
                    style: "progress".into(),
                    value: 0,
                    max: 100,
                    visible: true,
                    players: Vec::new(),
                    darken: false,
                    music: false,
                    fog: false,
                };
                let d = b.display();
                file_bar(&mut self.cmd.bars, &mut self.cmd.bar_slots, b);
                self.ok_with(s, |_| tr!("commands.bossbar.create.success", d));
                Ok(self.cmd.bars.len() as i32)
            }
            Some("remove") => {
                let i = self.bar_index(&id)?;
                self.bar_send(&self.cmd.bars[i], BossOp::Remove);
                let b = self.cmd.bars.remove(i);
                self.ok_with(s, |_| tr!("commands.bossbar.remove.success", b.display()));
                Ok(self.cmd.bars.len() as i32)
            }
            Some("get") => {
                // Read in place; the reply is written only when someone receives it.
                let what = w.get(3).copied();
                let b = self.bar_ref(&id)?;
                let result = match what {
                    Some("max") => b.max,
                    Some("visible") => i32::from(b.visible),
                    // Players in game it names.
                    Some("players") => self.bar_players_in_game(b).len() as i32,
                    _ => b.value,
                };
                let msg = self.feedback_wanted(s).then(|| self.bossbar_get_message(b, what));
                self.ok_built(s, msg);
                Ok(result)
            }
            Some("set") => {
                let mut b = self.bar(&id)?;
                let what = w.get(3).copied().unwrap_or("");
                let r = match what {
                    "name" => {
                        let c = self.arg_component(s, &p.arg(seg, "name").unwrap_or_default(), None)?;
                        let n = text::to_nbt(&c);
                        if crate::items::nbt_eq(&n, &b.name) {
                            return Err(Fail(tr!("commands.bossbar.set.name.unchanged")));
                        }
                        b.name = n.clone();
                        self.bar_send(&b, BossOp::Name(Some(n)));
                        self.ok_with(s, |_| tr!("commands.bossbar.set.name.success", b.display()));
                        0
                    }
                    "color" | "style" => {
                        let v = w.get(4).copied().unwrap_or("").to_owned();
                        let cur = if what == "color" { &mut b.color } else { &mut b.style };
                        if *cur == v {
                            return Err(Fail(tr!(&format!("commands.bossbar.set.{what}.unchanged"))));
                        }
                        *cur = v;
                        let color = BAR_COLORS.iter().position(|c| *c == b.color).unwrap_or(6) as i32;
                        let style = BAR_STYLES.iter().position(|c| *c == b.style).unwrap_or(0) as i32;
                        self.bar_send(&b, BossOp::Style { color, style });
                        self.ok_with(s, |_| tr!(&format!("commands.bossbar.set.{what}.success"), b.display()));
                        0
                    }
                    "value" | "max" => {
                        let v: i32 = p.arg(seg, what).and_then(|x| x.parse().ok()).unwrap_or(0);
                        let cur = if what == "value" { b.value } else { b.max };
                        if cur == v {
                            return Err(Fail(tr!(&format!("commands.bossbar.set.{what}.unchanged"))));
                        }
                        if b.set_value_or_max(what == "max", v) {
                            self.bar_send(&b, BossOp::Progress(b.progress()));
                        }
                        self.ok_with(s, |_| tr!(&format!("commands.bossbar.set.{what}.success"), b.display(), v));
                        v
                    }
                    "visible" => {
                        let v = p.arg(seg, "visible").as_deref() == Some("true");
                        if b.visible == v {
                            let k = if v { "visible" } else { "hidden" };
                            return Err(Fail(tr!(&format!("commands.bossbar.set.visibility.unchanged.{k}"))));
                        }
                        let before = self.bar_viewers(&b);
                        b.visible = v;
                        self.bar_toggle(&before, &b);
                        let k = if v { "visible" } else { "hidden" };
                        self.ok_with(s, |_| tr!(&format!("commands.bossbar.set.visible.success.{k}"), b.display()));
                        0
                    }
                    _ => {
                        // players [targets]: the list becomes exactly these players (those registered
                        // who are absent from the list, even offline, are removed).
                        let target_players: Vec<E> = match p.arg(seg, "targets") {
                            Some(t) => self.arg_entities_opt(s, &t).into_iter().filter(|e| e.is_player()).collect(),
                            None => Vec::new(),
                        };
                        let targets: Vec<u128> = target_players.iter().map(|&e| self.ent_uuid(e)).collect();
                        let mut list: Vec<u128> = b.players.iter().copied().filter(|u| targets.contains(u)).collect();
                        for u in &targets {
                            if !list.contains(u) {
                                list.push(*u);
                            }
                        }
                        let same = list.len() == b.players.len() && list.iter().all(|u| b.players.contains(u));
                        if same {
                            return Err(Fail(tr!("commands.bossbar.set.players.unchanged")));
                        }
                        let before = self.bar_viewers(&b);
                        b.players = list;
                        self.bar_toggle(&before, &b);
                        let online = self.bar_players_in_game(&b).len() as i32;
                        if online == 0 {
                            self.ok_with(s, |_| tr!("commands.bossbar.set.players.success.none", b.display()));
                        } else {
                            let n = target_players.len() as i32;
                            self.ok_with(s, |sv| {
                                let names = text::list(target_players.iter().map(|&e| sv.ent_display(e)).collect());
                                tr!("commands.bossbar.set.players.success.some", b.display(), n, names)
                            });
                        }
                        online
                    }
                };
                self.bar_update(b);
                Ok(r)
            }
            _ => Err(Fail(tr!("command.unknown.command"))),
        }
    }

    /// After a change of whom bar `b` shows to (`before`: its viewers before): taken off the
    /// screens of the players who no longer see it, then added for those who see it now.
    fn bar_toggle(&self, before: &[E], b: &Bar) {
        let now = self.bar_viewers(b);
        let send = |e: E, op: BossOp| {
            if let Some(seat) = self.seat_of_player(e) {
                self.send_to(seat, Event::Boss(BossEvent { id: b.uuid, op }));
            }
        };
        for &e in before.iter().filter(|e| !now.contains(e)) {
            send(e, BossOp::Remove);
        }
        for &e in now.iter().filter(|e| !before.contains(e)) {
            send(e, self.bar_add_packet(b));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Bar, bar_nbt};
    use rc_proto::nbt::Nbt;
    use rc_text::{Arg, Content};

    fn bar() -> Bar {
        Bar {
            id: "minecraft:b".into(),
            uuid: 7,
            name: Nbt::Compound(vec![
                ("text".into(), Nbt::String("Boss".into())),
                ("color".into(), Nbt::String("aqua".into())),
            ]),
            color: "red".into(),
            style: "progress".into(),
            value: 0,
            max: 100,
            visible: true,
            players: vec![1, 2],
            darken: true,
            music: false,
            fog: true,
        }
    }

    #[test]
    fn display_styles_the_brackets() {
        let d = bar().display();
        // Formatting color of the bar (red → dark red), hover and insertion on the
        // brackets; the name keeps its color.
        assert_eq!(d.style.color, rc_text::parse_color("dark_red"));
        assert!(d.style.hover.is_some());
        assert_eq!(d.style.insertion.as_deref(), Some("minecraft:b"));
        let Content::Translate { key, with, .. } = &d.content else { panic!("{d:?}") };
        assert_eq!(key, "chat.square_brackets");
        let Some(Arg::Component(inner)) = with.first() else { panic!("{with:?}") };
        assert_eq!(inner.style.color, rc_text::parse_color("aqua"));
        assert!(inner.style.hover.is_none());
    }

    /// The game's progress and its change test: a value past the max leaves the full bar
    /// unchanged (nothing to send), a max of 0 fills it, 0 / 0 is a NaN that counts as a change
    /// every time. Before: a max of 0 emptied the bar.
    #[test]
    fn progress_changes_like_the_game() {
        let mut b = bar();
        assert!(b.set_value_or_max(false, 150), "0 to 1: changed");
        assert!(!b.set_value_or_max(false, 200), "1 to 1: unchanged");
        assert!(!b.set_value_or_max(false, 200), "same value: unchanged");
        assert!(b.set_value_or_max(false, 50), "1 to 0.5: changed");
        assert!(b.set_value_or_max(true, 0), "a max of 0: changed");
        assert_eq!(b.progress(), 1.0, "a positive value over a max of 0 fills the bar");
        assert!(b.set_value_or_max(false, 0) && b.progress().is_nan(), "0 / 0");
        assert!(b.set_value_or_max(false, 0), "a NaN progress counts as changed again");
    }

    #[test]
    fn players_and_flags_saved() {
        let b = bar();
        assert_eq!(b.flags(), 1 | 4);
        assert!(b.shown_to(2) && !b.shown_to(3));
        let n = bar_nbt(&b);
        assert!(matches!(n.get("Players"), Some(Nbt::List(l)) if l.len() == 2));
        assert_eq!(crate::nbtio::int(&n, "DarkenScreen"), Some(1));
        assert_eq!(crate::nbtio::int(&n, "CreateWorldFog"), Some(1));
        // Default values omitted (the game's codec).
        for k in ["PlayBossMusic", "Value", "Max", "Overlay"] {
            assert!(n.get(k).is_none(), "{k}");
        }
    }

    #[test]
    fn bars_round_trip_through_the_file() {
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-bars-{}", std::process::id())));
        let crate::save::Job::Dat { path, nbt, .. } = super::bars_job(&dir, &[bar()]) else { panic!() };
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, crate::nbtio::gzip(&nbt)).unwrap();
        let back = super::read_bars(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let b = &back[0];
        assert_eq!(b.players, vec![1, 2]);
        assert_eq!((b.darken, b.music, b.fog, b.visible), (true, false, true, true));
        assert_eq!(b.color, "red");
    }
}
