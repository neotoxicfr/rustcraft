//! Server-side entity selectors (`commands.md` § 2.5): complete reading of the options
//! (the text has already been validated by parsing), then search in the world like the game:
//! reference position, box, distances, filters, sort and limit.

use rc_proto::nbt::Nbt;

use super::ents::E;
use super::snbt;
use super::src::Src;
use crate::progress::pred::{Ctx, Who};
use crate::server::Server;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sort {
    Arbitrary,
    Nearest,
    Furthest,
    Random,
}

#[derive(Debug, Clone, Default)]
pub struct Range {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl Range {
    pub fn test(&self, v: f64) -> bool {
        self.min.is_none_or(|m| v >= m) && self.max.is_none_or(|m| v <= m)
    }
}

/// Selector read.
#[derive(Debug, Clone)]
pub struct Sel {
    /// `@x` (letter), player name or UUID.
    pub letter: Option<char>,
    pub name: Option<String>,
    pub uuid: Option<u128>,
    pub limit: usize,
    pub sort: Sort,
    pub players_only: bool,
    pub current: bool,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub z: Option<f64>,
    pub d: [Option<f64>; 3],
    pub distance: Option<Range>,
    pub level: Option<Range>,
    pub x_rot: Option<Range>,
    pub y_rot: Option<Range>,
    pub names: Vec<(bool, String)>,
    pub types: Vec<(bool, String, bool)>,
    pub tags: Vec<(bool, String)>,
    pub teams: Vec<(bool, String)>,
    pub modes: Vec<(bool, String)>,
    pub nbts: Vec<(bool, Nbt)>,
    pub scores: Vec<(String, Range)>,
    /// S9: `advancements={id=bool|{criterion=bool}}`.
    pub advancements: Vec<(String, serde_json::Value)>,
    /// `predicate=[!]id`: (inverted, data pack predicate identifier with its namespace).
    pub predicates: Vec<(bool, String)>,
    pub type_limited: bool,
    /// Limited to the source's world (`distance`, `x`, `y`, `z`, `dx`, `dy` or `dz`), like the
    /// game: the others search every world, and every player.
    pub world_limited: bool,
}

pub fn read_range(s: &str) -> Option<Range> {
    read_bounds::<f64>(s)
}

/// Bounds of a range read with the precision of `T`: `f32` for a rotation.
fn read_bounds<T: std::str::FromStr + Into<f64>>(s: &str) -> Option<Range> {
    let read = |t: &str| t.parse::<T>().ok().map(Into::into);
    if let Some((a, b)) = s.split_once("..") {
        let p = |t: &str| if t.is_empty() { Some(None) } else { read(t).map(Some) };
        Some(Range { min: p(a)?, max: p(b)? })
    } else {
        let v = read(s)?;
        Some(Range { min: Some(v), max: Some(v) })
    }
}

/// Reference position of a search: the selector's `x`, `y`, `z`, otherwise the source's position.
pub(super) fn selector_base(s: &Sel, src: &Src) -> [f64; 3] {
    [s.x.unwrap_or(src.pos[0]), s.y.unwrap_or(src.pos[1]), s.z.unwrap_or(src.pos[2])]
}

/// Reading a selector from an already validated text.
pub fn parse(text: &str) -> Option<Sel> {
    let chars: Vec<char> = text.chars().collect();
    let mut s = Sel {
        letter: None,
        name: None,
        uuid: None,
        limit: usize::MAX,
        sort: Sort::Arbitrary,
        players_only: false,
        current: false,
        x: None,
        y: None,
        z: None,
        d: [None; 3],
        distance: None,
        level: None,
        x_rot: None,
        y_rot: None,
        names: Vec::new(),
        types: Vec::new(),
        tags: Vec::new(),
        teams: Vec::new(),
        modes: Vec::new(),
        nbts: Vec::new(),
        scores: Vec::new(),
        advancements: Vec::new(),
        predicates: Vec::new(),
        type_limited: false,
        world_limited: false,
    };
    if chars.first() != Some(&'@') {
        // A quoted name or UUID (either quote, with its escapes) is read like the validator does.
        let decoded = match chars.first() {
            Some('"' | '\'') => Some(rc_commands::reader::Reader::new(&chars, 0).read_quoted().ok()?),
            _ => None,
        };
        let t = decoded.as_deref().unwrap_or(text);
        if let Some(u) = snbt::parse_uuid(t).filter(|_| t.contains('-')) {
            s.uuid = Some(u);
            s.limit = 1;
        } else {
            s.name = Some(t.to_owned());
            s.limit = 1;
            s.players_only = true;
        }
        return Some(s);
    }
    let l = *chars.get(1)?;
    s.letter = Some(l);
    match l {
        'p' => {
            s.limit = 1;
            s.sort = Sort::Nearest;
            s.players_only = true;
        }
        'a' => s.players_only = true,
        'r' => {
            s.limit = 1;
            s.sort = Sort::Random;
            s.players_only = true;
        }
        's' => {
            s.limit = 1;
            s.current = true;
        }
        'n' => {
            s.limit = 1;
            s.sort = Sort::Nearest;
        }
        _ => {}
    }
    let mut i = 2;
    if chars.get(i) != Some(&'[') {
        return Some(s);
    }
    i += 1;
    let skip_ws = |i: &mut usize| {
        while *i < chars.len() && chars[*i].is_whitespace() {
            *i += 1;
        }
    };
    let read_word = |i: &mut usize| -> String {
        skip_ws(i);
        if matches!(chars.get(*i), Some('"' | '\'')) {
            let mut r = rc_commands::reader::Reader::new(&chars, *i);
            let v = r.read_quoted().unwrap_or_default();
            *i = r.cursor;
            return v;
        }
        let st = *i;
        while *i < chars.len() && !matches!(chars[*i], ',' | ']' | '=' | '}' | '{') && !chars[*i].is_whitespace() {
            *i += 1;
        }
        chars[st..*i].iter().collect()
    };
    loop {
        skip_ws(&mut i);
        if i >= chars.len() || chars[i] == ']' {
            break;
        }
        let key = read_word(&mut i);
        skip_ws(&mut i);
        // A text component's selector comes here unvalidated: a malformed option is refused
        // instead of read past the end of the text.
        if chars.get(i) != Some(&'=') {
            return None;
        }
        i += 1;
        skip_ws(&mut i);
        let neg = if chars.get(i) == Some(&'!') {
            i += 1;
            skip_ws(&mut i);
            true
        } else {
            false
        };
        match key.as_str() {
            "nbt" => {
                let v = snbt::parse_at(&chars, &mut i).ok()?;
                s.nbts.push((neg, v));
            }
            "scores" => {
                skip_ws(&mut i);
                if chars.get(i) != Some(&'{') {
                    return None;
                }
                i += 1;
                loop {
                    skip_ws(&mut i);
                    match chars.get(i) {
                        Some('}') => {
                            i += 1;
                            break;
                        }
                        None => return None,
                        _ => {}
                    }
                    let obj = read_word(&mut i);
                    skip_ws(&mut i);
                    if chars.get(i) != Some(&'=') {
                        return None;
                    }
                    i += 1;
                    let r = read_word(&mut i);
                    s.scores.push((obj, read_range(&r)?));
                    skip_ws(&mut i);
                    if chars.get(i) == Some(&',') {
                        i += 1;
                    }
                }
            }
            "advancements" => {
                // S9: progress read (`id=bool` or `id={criterion=bool}`).
                let mut r = rc_commands::reader::Reader::new(&chars, i);
                s.advancements = read_advancements(&mut r)?;
                i = r.cursor;
            }
            _ => {
                let is_tag = chars.get(i) == Some(&'#');
                if is_tag {
                    i += 1;
                }
                let v = read_word(&mut i);
                if matches!(key.as_str(), "distance" | "x" | "y" | "z" | "dx" | "dy" | "dz") {
                    s.world_limited = true;
                }
                match key.as_str() {
                    "name" => s.names.push((neg, v)),
                    "distance" => s.distance = read_range(&v),
                    "level" => s.level = read_range(&v),
                    "x" => s.x = v.parse().ok(),
                    "y" => s.y = v.parse().ok(),
                    "z" => s.z = v.parse().ok(),
                    "dx" => s.d[0] = v.parse().ok(),
                    "dy" => s.d[1] = v.parse().ok(),
                    "dz" => s.d[2] = v.parse().ok(),
                    "x_rotation" => s.x_rot = read_bounds::<f32>(&v),
                    "y_rotation" => s.y_rot = read_bounds::<f32>(&v),
                    "limit" => s.limit = v.parse().unwrap_or(1),
                    "sort" => {
                        s.sort = match v.as_str() {
                            "nearest" => Sort::Nearest,
                            "furthest" => Sort::Furthest,
                            "random" => Sort::Random,
                            _ => Sort::Arbitrary,
                        }
                    }
                    "gamemode" => s.modes.push((neg, v)),
                    "team" => s.teams.push((neg, v)),
                    "tag" => s.tags.push((neg, v)),
                    "predicate" => s.predicates.push((neg, super::args::id(&v))),
                    "type" => {
                        let id = super::args::id(&v);
                        if !neg && !is_tag {
                            s.type_limited = true;
                            if id == "minecraft:player" {
                                s.players_only = true;
                            }
                        }
                        s.types.push((neg, id, is_tag));
                    }
                    _ => {}
                }
            }
        }
        skip_ws(&mut i);
        if chars.get(i) == Some(&',') {
            i += 1;
        }
    }
    Some(s)
}

/// `{id=true, id2={crit=false}}` → (identifier, expected in JSON), read like the validator: a
/// boolean quoted or not, and `None` for a malformed map instead of a read past the end (a text
/// component's selector is not validated beforehand).
fn read_advancements(r: &mut rc_commands::reader::Reader<'_>) -> Option<Vec<(String, serde_json::Value)>> {
    use serde_json::Value;
    let mut out = Vec::new();
    r.expect('{').ok()?;
    r.skip_whitespace();
    while r.can_read() && r.peek() != '}' {
        r.skip_whitespace();
        let id = rc_commands::reader::read_id(r).ok()?;
        r.skip_whitespace();
        r.expect('=').ok()?;
        r.skip_whitespace();
        if r.can_read() && r.peek() == '{' {
            r.skip();
            r.skip_whitespace();
            let mut m = serde_json::Map::new();
            while r.can_read() && r.peek() != '}' {
                r.skip_whitespace();
                let criterion = r.read_unquoted();
                r.skip_whitespace();
                r.expect('=').ok()?;
                r.skip_whitespace();
                m.insert(criterion, Value::Bool(r.read_bool().ok()?));
                r.skip_whitespace();
                if r.can_read() && r.peek() == ',' {
                    r.skip();
                }
            }
            r.skip_whitespace();
            r.expect('}').ok()?;
            r.skip_whitespace();
            out.push((id, Value::Object(m)));
        } else {
            let done = r.read_bool().ok()?;
            if id != "minecraft:" {
                out.push((id, Value::Bool(done)));
            }
        }
        r.skip_whitespace();
        if r.can_read() && r.peek() == ',' {
            r.skip();
        }
    }
    r.expect('}').ok()?;
    Some(out)
}

/// Partial comparison of the game (partial lists).
pub fn nbt_matches(expected: &Nbt, actual: &Nbt) -> bool {
    match (expected, actual) {
        (Nbt::Compound(e), Nbt::Compound(_)) => e.iter().all(|(k, v)| actual.get(k).is_some_and(|a| nbt_matches(v, a))),
        (Nbt::List(e), Nbt::List(a)) => {
            if e.is_empty() {
                return a.is_empty();
            }
            // Expected list longer than the actual one: failure, even if each element finds
            // a match (the game tests the length first).
            a.len() >= e.len() && e.iter().all(|x| a.iter().any(|y| nbt_matches(x, y)))
        }
        _ => crate::items::nbt_eq(expected, actual),
    }
}

/// Equality of names ignoring case, character by character (upper then
/// lower case), like the game's player lookup by name.
pub fn java_eq_ignore_case(a: &str, b: &str) -> bool {
    let fold = |c: char| simple_lower(simple_upper(c));
    a.chars().count() == b.chars().count() && a.chars().zip(b.chars()).all(|(x, y)| x == y || fold(x) == fold(y))
}

/// One-to-one upper case of a code point, the mapping the game's name comparison uses: Rust's
/// mapping is the full one, which may expand (`ß` → `SS`); where it does, the one-to-one mapping
/// keeps the code point, except the Greek small letters with a iota subscript, which take their
/// title case form.
fn simple_upper(c: char) -> char {
    let mut full = c.to_uppercase();
    match (full.next(), full.next()) {
        (Some(u), None) => u,
        _ => match c {
            '\u{1F80}'..='\u{1F87}' | '\u{1F90}'..='\u{1F97}' | '\u{1FA0}'..='\u{1FA7}' => {
                char::from_u32(c as u32 + 8).unwrap_or(c)
            }
            '\u{1FB3}' | '\u{1FC3}' | '\u{1FF3}' => char::from_u32(c as u32 + 9).unwrap_or(c),
            _ => c,
        },
    }
}

/// One-to-one lower case of a code point: the only full lower case that expands is the capital
/// I with dot above's (`i` and a combining dot), whose one-to-one mapping is `i`.
fn simple_lower(c: char) -> char {
    let mut full = c.to_lowercase();
    match (full.next(), full.next()) {
        (Some(l), None) => l,
        _ if c == '\u{130}' => 'i',
        _ => c,
    }
}

fn wrap_degrees(v: f32) -> f32 {
    let mut w = v % 360.0;
    if w >= 180.0 {
        w -= 360.0;
    }
    if w < -180.0 {
        w += 360.0;
    }
    w
}

/// `x_rotation` and `y_rotation`: bounds and rotation are folded and compared in single
/// precision, so `x_rotation=0.1` finds an entity turned by 0.1.
pub(super) fn rot_test(r: &Range, v: f32) -> bool {
    let min = wrap_degrees(r.min.unwrap_or(0.0) as f32);
    let max = wrap_degrees(r.max.unwrap_or(359.0) as f32);
    let v = wrap_degrees(v);
    if min > max { v >= min || v <= max } else { v >= min && v <= max }
}

/// The options a search tests on another player only with that player installed: they read the
/// server's own fields (advancements, the written NBT, data pack predicates).
pub(super) fn has_installed_player_options(s: &Sel) -> bool {
    !s.advancements.is_empty() || !s.nbts.is_empty() || !s.predicates.is_empty()
}

impl Server {
    /// Options `gamemode` and `level` on a player of the list (any other entity fails them).
    pub(super) fn player_options_pass(&self, s: &Sel, e: E) -> bool {
        if !s.modes.is_empty() {
            let Some(mode) = self.player_game_mode(e) else { return false };
            let name = super::cmds_basic::mode_name(mode);
            if s.modes.iter().any(|(neg, m)| (name == m) == *neg) {
                return false;
            }
        }
        if let Some(l) = &s.level {
            return self.player_xp_level(e).is_some_and(|level| l.test(f64::from(level)));
        }
        true
    }

    fn sel_test(&self, s: &Sel, e: E, src: &Src) -> bool {
        if s.players_only && !e.is_player() {
            return false;
        }
        if !s.names.is_empty() {
            // Name flattened in the server's language (translated default name included).
            let name = super::cmds_ents::plain(&self.ent_name(e));
            for (neg, n) in &s.names {
                if (name == *n) == *neg {
                    return false;
                }
            }
        }
        for (neg, t, is_tag) in &s.types {
            let ty = self.ent_type(e);
            let hit = if *is_tag {
                self.cmd.data.tag_members("minecraft:entity_type", t.trim_start_matches("minecraft:")).contains(&ty)
                    || self.cmd.data.tag_members("minecraft:entity_type", t).contains(&ty)
            } else {
                ty == *t
            };
            if hit == *neg {
                return false;
            }
        }
        if !s.tags.is_empty() {
            let tags = self.ent_tags(e);
            for (neg, t) in &s.tags {
                let hit = if t.is_empty() { tags.is_empty() } else { tags.contains(t) };
                if hit == *neg {
                    return false;
                }
            }
        }
        for (neg, t) in &s.teams {
            let team = self.ent_team(e).map(|t| t.name.as_str());
            let hit = if t.is_empty() { team.is_none() } else { team == Some(t.as_str()) };
            if hit == *neg {
                return false;
            }
        }
        if !self.player_options_pass(s, e) {
            return false;
        }
        let [yaw, pitch] = self.ent_rot(e);
        if let Some(r) = &s.x_rot
            && !rot_test(r, pitch)
        {
            return false;
        }
        if let Some(r) = &s.y_rot
            && !rot_test(r, yaw)
        {
            return false;
        }
        for (obj, r) in &s.scores {
            match self.cmd.scores.get(&self.ent_score_name(e), obj) {
                Some(v) if r.test(f64::from(v)) => {}
                _ => return false,
            }
        }
        let _ = src;
        // Another player's advancements, NBT and predicates are tested once it is installed
        // (`Server::keep_other_players_passing`).
        if let E::OtherPlayer(_) = e {
            return true;
        }
        self.installed_options_pass(s, e)
    }

    /// Advancements, NBT and data pack predicates, read in the server's own fields for the
    /// installed player.
    fn installed_options_pass(&self, s: &Sel, e: E) -> bool {
        if !self.selector_advancements(&s.advancements, e) {
            return false; // S9
        }
        if !s.nbts.is_empty() {
            // Same NBT as the `nbt` predicate (without `id`, the player's held item).
            let n = self.w_nbt(e.into());
            for (neg, x) in &s.nbts {
                if nbt_matches(x, &n) == *neg {
                    return false;
                }
            }
        }
        // Data pack predicates come last although the game tests them in the written order:
        // they are the costliest test, and the order is unobservable (their only side effect
        // is a draw on the local random source of `random_chance`, never the world's).
        s.predicates.iter().all(|(inverted, id)| self.selector_predicate(id, *inverted, e))
    }

    /// Whether a search sets aside the options read with another player installed: the search
    /// then collects every match before testing them (a limit would stop it too early).
    pub(super) fn defers_player_options(&self, s: &Sel) -> bool {
        has_installed_player_options(s) && self.has_other_players()
    }

    /// The other players among `found` pass the options read in the server's own fields only
    /// when tested with each installed in turn, after the search; the order of the tests is
    /// unobservable (only the predicates draw, on their own random source).
    pub(super) fn keep_other_players_passing<T>(&mut self, s: &Sel, mut found: Vec<T>, entity: impl Fn(&T) -> E) -> Vec<T> {
        if !has_installed_player_options(s) || !found.iter().any(|x| matches!(entity(x), E::OtherPlayer(_))) {
            return found;
        }
        found.retain(|x| match entity(x) {
            e @ E::OtherPlayer(_) => self.on_player(e, |sv| sv.installed_options_pass(s, E::Player)).unwrap_or(false),
            _ => true,
        });
        found
    }

    /// Whether player candidate `e` counts in this world's search: a player counts only where
    /// it stands when `only_players_standing_here` (a world-limited selector, a search of every
    /// world); another entity always does.
    pub(super) fn player_counts_here(&self, e: E, only_players_standing_here: bool) -> bool {
        match e {
            _ if !only_players_standing_here => true,
            E::Player => self.player_stands_here(),
            E::OtherPlayer(id) => self.other_player(id).is_some_and(|c| self.stands_here(&c.client_world)),
            _ => true,
        }
    }

    /// The players a players-only selector walks, in list order: a dead player only for
    /// `@a`, `@p` and `@r` (a name or `type=player` skips it).
    pub(super) fn searched_players(&self, s: &Sel) -> impl Iterator<Item = super::other_players::ListedPlayer<'_>> {
        use super::other_players::ListedPlayer;
        let dead_hidden = !matches!(s.letter, Some('a' | 'p' | 'r'));
        self.listed_players().filter(move |p| {
            let dead = match p {
                ListedPlayer::Current => self.life.vit.dead,
                ListedPlayer::Other(c) => c.vit.dead,
            };
            !(dead_hidden && dead)
        })
    }

    /// Every living entity for an `@e`-like search, in the game's order: the host first, then
    /// the others by identifier, the other players among them (they entered the world after the
    /// host). Without other players: [`Server::all_ents`].
    pub(crate) fn entities_with_players(&self) -> Vec<E> {
        let mut list = self.all_ents();
        if !self.has_other_players() {
            return list;
        }
        let host_installed = self.lan.as_ref().is_some_and(|l| l.active.is_none());
        let mut head = Vec::with_capacity(list.len() + 8);
        if list.first() == Some(&E::Player) {
            list.remove(0);
            if host_installed { head.push(E::Player) } else { list.push(E::Player) }
        }
        for c in self.other_players().filter(|c| !c.vit.dead) {
            let e = E::OtherPlayer(c.player_id);
            if self.is_host(c) { head.push(e) } else { list.push(e) }
        }
        list.sort_by_key(|e| self.ent_id(*e));
        head.extend(list);
        head
    }

    /// `predicate=` option: the named predicate tested with the entity as `this` and its own
    /// position as origin. An unknown identifier fails even when inverted, like the game.
    pub(super) fn selector_predicate(&self, id: &str, inverted: bool, e: E) -> bool {
        let Some(condition) = self.life.pack.get("predicate", id) else { return false };
        let ctx = Ctx { this: Some(Who::E(e)), origin: Some(self.e_pos(e)), ..Ctx::default() };
        self.p_condition(&condition, &ctx) != inverted
    }

    /// The world a selector of a final command searches when it is not the one the server works
    /// in: the source's for a selector limited to one world, the source's too for `@s` when its
    /// entity is not in the world the server works in (found there by a world-limited `execute
    /// as`). `None`: the world the server works in, which stands for every world (the players
    /// stand there). The final commands act on the entities of the world they run in; the
    /// `execute` steps search like the game (`Server::select_across_worlds`).
    pub(crate) fn selection_world<'a>(&self, s: &Sel, src: &'a Src) -> Option<&'a str> {
        let elsewhere = (src.dim != self.dim.name).then_some(src.dim.as_str())?;
        // `@s` never looks at a world, whatever its options (`distance` included): only the
        // world holding the source's entity can find it, like the game's current entity test.
        if s.current {
            return self.own_entity_elsewhere(src).then_some(elsewhere);
        }
        s.world_limited.then_some(elsewhere)
    }

    /// The source's entity is not in the world the server works in (found in the source's world
    /// by a world-limited `execute as`).
    fn own_entity_elsewhere(&self, src: &Src) -> bool {
        src.entity.is_some_and(|e| !self.ent_exists(e))
    }

    /// Selected entities, in the game's order, searched in [`Server::selection_world`].
    pub fn select(&mut self, s: &Sel, src: &Src) -> Vec<E> {
        self.select_up_to(s, src, false)
    }

    /// [`Server::select`]; `first_only`: the caller only asks whether one matches.
    pub(super) fn select_up_to(&mut self, s: &Sel, src: &Src, first_only: bool) -> Vec<E> {
        match self.selection_world(s, src).map(str::to_owned) {
            Some(world) => self.in_world(&world, |sv| sv.search_here(s, src, first_only)),
            None => self.search_here(s, src, first_only),
        }
    }

    /// The search of the world the server works in. `first_only`: the caller only asks whether
    /// one matches, and with the candidate view the search stops at the first match
    /// (`RUSTCRAFT_OPT_EXECUTE_IF_ENTITY_FIRST_MATCH`), except for a random order whose shuffle
    /// draws on the world's random once per match.
    pub(super) fn search_here(&mut self, s: &Sel, src: &Src, first_only: bool) -> Vec<E> {
        let stop_at_first = first_only && self.cmd.paths.execute_if_entity_first_match;
        if self.cmd.paths.selector_candidate_view && stop_at_first {
            self.select_resolved(s, src, true)
        } else {
            self.select_here(s, src)
        }
    }

    /// Selected entities of the world the server works in (`RUSTCRAFT_OPT_SELECTOR_CANDIDATE_VIEW=0`:
    /// the former search, [`Server::select_reference`]).
    fn select_here(&mut self, s: &Sel, src: &Src) -> Vec<E> {
        if self.cmd.paths.selector_candidate_view {
            self.select_resolved(s, src, false)
        } else {
            self.select_reference(s, src)
        }
    }

    /// Does the selector find an entity (searched in [`Server::selection_world`])?
    pub fn select_finds_any(&mut self, s: &Sel, src: &Src) -> bool {
        !self.select_up_to(s, src, true).is_empty()
    }

    /// Old path (and test reference): every entity listed by identifier, each option looking it
    /// up again.
    pub(crate) fn select_reference(&mut self, s: &Sel, src: &Src) -> Vec<E> {
        if let Some(n) = &s.name {
            return self.player_named(n).into_iter().collect();
        }
        if let Some(u) = s.uuid {
            return self.ent_by_uuid(u).into_iter().collect();
        }
        let base = selector_base(s, src);
        if s.current {
            let found = match src.entity {
                Some(e) if self.ent_exists(e) && self.sel_test(s, e, src) && self.sel_pos_ok(s, e, base) => vec![e],
                _ => Vec::new(),
            };
            return self.keep_other_players_passing(s, found, |e| *e);
        }
        let found = self.reference_matches(s, src, base, s.world_limited);
        let mut found = self.keep_other_players_passing(s, found, |e| *e);
        let dist = |me: &Server, e: E| {
            let p = me.e_pos(e);
            (p[0] - base[0]).powi(2) + (p[1] - base[1]).powi(2) + (p[2] - base[2]).powi(2)
        };
        match s.sort {
            Sort::Arbitrary => {}
            Sort::Nearest => found.sort_by(|a, b| dist(self, *a).total_cmp(&dist(self, *b))),
            Sort::Furthest => found.sort_by(|a, b| dist(self, *b).total_cmp(&dist(self, *a))),
            Sort::Random => {
                // Fisher-Yates shuffle on the world's random.
                for i in (1..found.len()).rev() {
                    let j = self.life.rng.next_int_bound((i + 1) as i32) as usize;
                    found.swap(i, j);
                }
            }
        }
        found.truncate(s.limit);
        found
    }

    /// Old path: the entities that pass every option, before the sort (another player's options
    /// read in its installed state excepted); a player counts only where it stands when
    /// `only_players_standing_here`.
    pub(super) fn reference_matches(
        &self,
        s: &Sel,
        src: &Src,
        base: [f64; 3],
        only_players_standing_here: bool,
    ) -> Vec<E> {
        let candidates = if s.players_only {
            self.searched_players(s).map(|p| p.entity()).collect()
        } else {
            self.entities_with_players()
        };
        candidates
            .into_iter()
            .filter(|&e| {
                self.player_counts_here(e, only_players_standing_here)
                    && self.sel_test(s, e, src)
                    && self.sel_pos_ok(s, e, base)
            })
            .collect()
    }

    fn sel_pos_ok(&self, s: &Sel, e: E, base: [f64; 3]) -> bool {
        if let Some(r) = &s.distance {
            let p = self.e_pos(e);
            let d2 = (p[0] - base[0]).powi(2) + (p[1] - base[1]).powi(2) + (p[2] - base[2]).powi(2);
            if !(r.min.is_none_or(|m| d2 >= m * m) && r.max.is_none_or(|m| d2 <= m * m)) {
                return false;
            }
        }
        if s.d.iter().any(Option::is_some) {
            let mut min = [0.0; 3];
            let mut max = [0.0; 3];
            for k in 0..3 {
                let d = s.d[k].unwrap_or(0.0);
                min[k] = base[k] + d.min(0.0);
                max[k] = base[k] + d.max(0.0) + 1.0;
            }
            let b = self.e_bbox(e);
            let hit = (0..3).all(|k| b.min[k] < max[k] && b.max[k] > min[k]);
            if !hit {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_options() {
        let s = parse("@e[type=!cow,tag=a,distance=..5,limit=2,sort=nearest,scores={x=1..}]").unwrap();
        assert_eq!(s.letter, Some('e'));
        assert_eq!(s.types, vec![(true, "minecraft:cow".to_owned(), false)]);
        assert_eq!(s.tags, vec![(false, "a".to_owned())]);
        assert_eq!(s.limit, 2);
        assert_eq!(s.sort, Sort::Nearest);
        assert_eq!(s.distance.as_ref().unwrap().max, Some(5.0));
        assert_eq!(s.scores[0].0, "x");
        let n = parse("Steve").unwrap();
        assert_eq!(n.name.as_deref(), Some("Steve"));
        let s = parse("@s[nbt={OnGround:1b}]").unwrap();
        assert_eq!(s.nbts.len(), 1);
        let s = parse("@e[predicate=test:a, predicate = ! b]").unwrap();
        assert_eq!(s.predicates, vec![(false, "test:a".to_owned()), (true, "minecraft:b".to_owned())]);
    }

    /// Flat world with a pig 3 blocks east of the player and test predicates in the pack.
    fn world_with_predicates() -> crate::blocks::probe::Probe {
        let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data 26.3 missing"));
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-select-pred-{}", std::process::id())));
        let mut w = crate::newworld::NewWorld::new("select-pred");
        w.preset = crate::newworld::Preset::Flat;
        // Fixed seed, no structures: a random seed let a village land under the test now and then.
        w.seed = 0;
        w.generate_structures = false;
        w.allow_commands = true;
        crate::newworld::create_world(&dir, &data, &w).expect("world creation");
        let mut p = crate::blocks::probe::Probe::open(&dir, data);
        let is_player = r#"{"condition":"minecraft:entity_properties","entity":"this","predicate":{"type":"minecraft:player"}}"#;
        // True only when the origin is the tested entity's own position.
        let at_origin = r#"{"condition":"minecraft:entity_properties","entity":"this",
            "predicate":{"distance":{"absolute":{"max":0.001}}}}"#;
        p.s.life.pack.insert_test_file("test:predicate/is_player", is_player);
        p.s.life.pack.insert_test_file("predicate/at_origin", at_origin);
        p.s.player_command("summon minecraft:pig ~3 ~ ~");
        p
    }

    /// `predicate=` filters with the named predicate: tested entity as `this`, its own position
    /// as origin, an unknown identifier false even inverted, several options all required.
    #[test]
    fn predicate_option_filters_like_the_game() {
        let mut p = world_with_predicates();
        let pig = p.s.all_ents().into_iter().find(|e| *e != E::Player).expect("summoned pig missing");
        let mut src = p.s.player_source();
        // Far from every entity: the origin must not be the command source's position.
        src.pos = [src.pos[0] + 500.0, src.pos[1], src.pos[2]];
        let mut select = |text: &str| p.s.select(&parse(text).unwrap(), &src);
        assert_eq!(select("@e"), vec![E::Player, pig], "test setup");
        assert_eq!(select("@e[predicate=test:is_player]"), vec![E::Player]);
        assert_eq!(select("@e[predicate=!test:is_player]"), vec![pig]);
        assert_eq!(select("@e[predicate=at_origin]"), vec![E::Player, pig]);
        assert_eq!(select("@e[predicate=minecraft:at_origin,predicate=!test:is_player]"), vec![pig]);
        assert_eq!(select("@e[predicate=test:is_player,predicate=!test:is_player]"), Vec::<E>::new());
        assert_eq!(select("@e[predicate=test:missing]"), Vec::<E>::new());
        assert_eq!(select("@e[predicate=!test:missing]"), Vec::<E>::new(), "unknown predicate inverted");
        // Whole chain, through the command parser.
        let (ok, _) = p.s.perform(p.s.player_source(), "execute if entity @e[type=minecraft:pig,predicate=test:is_player]");
        assert!(!ok, "a pig is not a player");
        let (ok, _) = p.s.perform(p.s.player_source(), "execute if entity @e[type=minecraft:pig,predicate=!test:is_player]");
        assert!(ok, "the pig is not a player");
    }

    #[test]
    fn nbt_comparison() {
        let a = snbt::parse("{a:1,b:[1,2,3],c:{d:2}}").unwrap();
        assert!(nbt_matches(&snbt::parse("{b:[2]}").unwrap(), &a));
        assert!(nbt_matches(&snbt::parse("{c:{}}").unwrap(), &a));
        assert!(!nbt_matches(&snbt::parse("{a:2}").unwrap(), &a));
        assert!(!nbt_matches(&snbt::parse("{a:1b}").unwrap(), &a));
        // Expected list longer than the actual one: failure even if each element is found.
        let one = snbt::parse("{b:[1]}").unwrap();
        assert!(!nbt_matches(&snbt::parse("{b:[1,1]}").unwrap(), &one));
        assert!(nbt_matches(&snbt::parse("{b:[1]}").unwrap(), &one));
    }

    #[test]
    fn names_ignore_case() {
        assert!(java_eq_ignore_case("Steve", "sTEVE"));
        // One-to-one case mappings (before: `ß` upper-cased to `SS`, cut to `S`, matched `S`).
        assert!(!java_eq_ignore_case("ßteve", "Steve"));
        assert!(!java_eq_ignore_case("Steve", "Steve2"));
        assert!(java_eq_ignore_case("Élodie", "éLODIE"));
        // The exceptions, checked against the game's runtime: iota subscript, dotted capital I.
        assert!(java_eq_ignore_case("\u{1F80}", "\u{1F88}"));
        assert!(java_eq_ignore_case("\u{1FB3}", "\u{1FBC}"));
        assert!(java_eq_ignore_case("\u{130}", "i"));
        assert!(java_eq_ignore_case("\u{130}", "I"));
    }

    /// A name or UUID in either quote is decoded like the validator reads it (before: only double
    /// quotes were stripped, escapes kept).
    #[test]
    fn quoted_names_are_decoded() {
        assert_eq!(parse("'Steve'").unwrap().name.as_deref(), Some("Steve"));
        assert_eq!(parse("\"Steve\"").unwrap().name.as_deref(), Some("Steve"));
        assert_eq!(parse(r#""St\"e\\ve""#).unwrap().name.as_deref(), Some(r#"St"e\ve"#));
        let quoted = parse("'0001e240-0000-4000-8000-000000000001'").unwrap();
        assert_eq!(quoted.uuid, Some(0x0001_e240_0000_4000_8000_0000_0000_0001));
        assert!(parse("\"Steve").is_none(), "unterminated quote");
    }

    /// An empty namespace is the default one, for types and type tags (before: `:pig` kept as
    /// written, matching no pig).
    #[test]
    fn type_with_an_empty_namespace_is_a_default_one() {
        let s = parse("@e[type=:pig,type=!#:skeletons]").unwrap();
        assert_eq!(
            s.types,
            vec![(false, "minecraft:pig".to_owned(), false), (true, "minecraft:skeletons".to_owned(), true)]
        );
    }

    /// Advancement progress booleans read like the validator: quoted ones keep their value
    /// (before: `"true"` read as false).
    #[test]
    fn quoted_advancement_booleans_keep_their_value() {
        let s = parse(r#"@a[advancements={story/root="true",a/b={c='true',d=false}}]"#).unwrap();
        let crits = serde_json::json!({"c": true, "d": false});
        assert_eq!(
            s.advancements,
            vec![
                ("minecraft:story/root".to_owned(), serde_json::Value::Bool(true)),
                ("minecraft:a/b".to_owned(), crits)
            ]
        );
    }

    /// A text component's selector reaches the reader unvalidated: every cut of a selector using
    /// every option is read without a panic (before: a missing `=` or value read past the end).
    #[test]
    fn truncated_selectors_are_refused_without_a_panic() {
        let full = r#"@e[type=!minecraft:cow,name="A b",tag=a,distance=..5,x=1,dx=2,limit=2,sort=nearest,scores={x=1..,y=..3},advancements={story/root=true,a/b={c=false}},nbt={OnGround:1b},predicate=test:a,team=!t,gamemode=survival,level=1..,x_rotation=-10..10]"#;
        assert!(parse(full).is_some());
        for (cut, _) in full.char_indices() {
            let _ = parse(&full[..cut]);
        }
        for text in ["@e[name", "@e[scores={o", "@e[scores={o=1", "@e[advancements", "@e[advancements={foo}]", "\"St"] {
            let _ = parse(text);
        }
        assert!(parse("@e[scores={o}]").is_none());
        assert!(parse("@e[advancements={story/root}]").is_none());
    }
}
