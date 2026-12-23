//! Commands added by G3-F08: `compute` (value of a numeric provider), `posteffect` (screen
//! effects imposed on a player), `fetchprofile` (player profile resolved by the session
//! services, or carried by a player or a mannequin).

use hashbrown::HashMap;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rc_client::Event;
use rc_client::session::ProfileResult;
use rc_proto::nbt::Nbt;
use rc_text::{ClickEvent, Component, Content, ObjectInfo};

use super::cmds_basic::Track;
use super::ents::E;
use super::src::{Fail, Src};
use super::text::{self, GREEN, jf, lit};
use super::{Parsed, R, Seg, args, snbt};
use crate::server::Server;
use crate::tr;

/// Profile services used by `/fetchprofile`: identifier and name of a name (profile service),
/// signed profile of an identifier (session service). Replaced in the tests (no network).
#[derive(Clone, Copy)]
pub struct Services {
    pub id_by_name: fn(&str) -> Option<(u128, String)>,
    pub profile: fn(u128) -> Option<ProfileResult>,
}

impl Default for Services {
    fn default() -> Services {
        Services { id_by_name: network_id_by_name, profile: |id| rc_client::session::fetch_profile(id, true) }
    }
}

impl std::fmt::Debug for Services {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Services")
    }
}

/// Resolved profiles kept 10 minutes after their last use, 256 at most per kind (failures
/// included), like the game's resolver: by identifier, and by name as typed. Like the game's
/// cache, a key is looked up once at a time: the other lookups of that key wait for its answer, so
/// a late failure never replaces what another lookup found.
#[derive(Debug, Default)]
struct Cache {
    by_id: Entries<u128>,
    by_name: Entries<String>,
    /// Lookups waiting for the answer of another one (tests).
    #[cfg(test)]
    waiting: usize,
}

/// A cached key: its answer with the time of its last use, or a lookup in progress.
#[derive(Debug)]
enum Entry {
    Known(Instant, Option<ProfileResult>),
    Loading,
}

/// The cache the workers share, and the signal of a finished lookup.
#[derive(Debug, Default)]
struct Shared {
    cache: Mutex<Cache>,
    answered: Condvar,
}

const CACHE_TTL: Duration = Duration::from_secs(600);
const CACHE_MAX: usize = 256;

type Entries<K> = HashMap<K, Entry>;

/// Cached entry of `key` in the map `pick` selects, loaded on a miss. The lock is released
/// during the load (network access), so the workers do not wait on each other, except for the
/// answer of the key one of them is looking up.
fn cached<K: std::hash::Hash + Eq + Clone>(
    shared: &Shared,
    pick: fn(&mut Cache) -> &mut Entries<K>,
    key: &K,
    load: impl FnOnce() -> Option<ProfileResult>,
) -> Option<ProfileResult> {
    let lock = || shared.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut c = lock();
    loop {
        let now = Instant::now();
        match pick(&mut c).get_mut(key) {
            Some(Entry::Known(at, v)) if now.duration_since(*at) < CACHE_TTL => {
                *at = now;
                return v.clone();
            }
            Some(Entry::Loading) => {
                #[cfg(test)]
                {
                    c.waiting += 1;
                }
                c = shared.answered.wait(c).unwrap_or_else(std::sync::PoisonError::into_inner);
                #[cfg(test)]
                {
                    c.waiting -= 1;
                }
            }
            _ => break,
        }
    }
    pick(&mut c).insert(key.clone(), Entry::Loading);
    drop(c);
    // The mark is withdrawn even if the load panics: the waiting lookups then ask again.
    let v = std::panic::catch_unwind(std::panic::AssertUnwindSafe(load));
    let mut c = lock();
    let map = pick(&mut c);
    match &v {
        Ok(v) => {
            map.insert(key.clone(), Entry::Known(Instant::now(), v.clone()));
            if map.len() > CACHE_MAX
                && let Some(old) = map
                    .iter()
                    .filter_map(|(k, e)| if let Entry::Known(at, _) = e { Some((k, *at)) } else { None })
                    .min_by_key(|(_, at)| *at)
                    .map(|(k, _)| k.clone())
            {
                map.remove(&old);
            }
        }
        Err(_) => {
            map.remove(key);
        }
    }
    drop(c);
    shared.answered.notify_all();
    v.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// Lookup asked by `/fetchprofile name|id`.
#[derive(Debug, Clone)]
enum Ask {
    Name(String),
    Id(u128),
}

/// Lookup in progress (answered on the server thread at a following tick, like the game).
#[derive(Debug)]
struct Pending {
    /// Source of the command, closed: the answer comes after its end.
    src: super::src::KeptSource,
    ask: Ask,
    rx: Receiver<Option<ProfileResult>>,
}

/// State of `/fetchprofile`.
#[derive(Debug, Default)]
pub struct Profiles {
    pub services: Services,
    cache: Arc<Shared>,
    /// The game folder's name cache (`usercache.json`), read on first use.
    users: Option<Arc<Mutex<crate::usercache::UserCache>>>,
    pending: Vec<Pending>,
    /// Queue of the workers, started with the first lookup.
    jobs: Option<Sender<Job>>,
}

/// Name accepted by the profile lookup: 16 characters at most, none of them a space or a
/// control character, nor beyond `~`.
fn valid_player_name(name: &str) -> bool {
    name.encode_utf16().count() <= 16 && !name.encode_utf16().any(|c| c <= 32 || c >= 127)
}

/// Identifier and name of a name through the profile service (name lowercased, inserted as it is
/// in the address, like the game). `None`: unknown or service unreachable.
fn network_id_by_name(name: &str) -> Option<(u128, String)> {
    let url = rc_client::session::endpoint("profiles", "getByName")?.replace("{name}", name);
    let mut r = rc_client::session::agent().get(&url).call().ok()?;
    if r.status().as_u16() >= 400 {
        return None;
    }
    let body = r.body_mut().with_config().limit(1 << 20).read_to_string().ok()?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    Some((rc_client::auth::parse_uuid(v["id"].as_str()?)?, v["name"].as_str()?.to_owned()))
}

type Users = Arc<Mutex<crate::usercache::UserCache>>;

/// Lookup on a worker thread: by identifier; by name, the name's identifier from the game
/// folder's name cache, otherwise from the profile service (lowercased; an unknown name gets its
/// offline identifier), recorded in the name cache, then by identifier.
fn resolve(services: Services, cache: &Shared, users: &Users, ask: &Ask) -> Option<ProfileResult> {
    let by_id = |id: u128| cached(cache, |c| &mut c.by_id, &id, || (services.profile)(id));
    match ask {
        Ask::Id(id) => by_id(*id),
        Ask::Name(name) if !valid_player_name(name) => None,
        Ask::Name(name) => cached(cache, |c| &mut c.by_name, name, || by_id(id_of_name(services, users, name))),
    }
}

/// The identifier of a name: from the name cache, otherwise from the profile service, that of a
/// player without an account for a name it does not know or that no account can have.
fn id_of_name(services: Services, users: &Users, name: &str) -> u128 {
    let lock = || users.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let lower = name.to_lowercase();
    let known = lock().id_of(&lower);
    known.unwrap_or_else(|| {
        // Network access with the name cache released.
        let found = valid_player_name(&lower).then(|| (services.id_by_name)(&lower)).flatten();
        let (id, found) = found.unwrap_or_else(|| (rc_client::offline_uuid(&lower), lower.clone()));
        lock().add(id, &found);
        id
    })
}

/// Lookup handed to the workers: services to use, name cache, request, where to answer.
type Job = (Services, Users, Ask, Sender<Option<ProfileResult>>);

/// Workers serving the lookups (the game reuses idle threads of an I/O pool), one per
/// logical core: started with the first lookup, they share one queue and stop when the queue
/// is dropped.
fn start_workers(cache: &Arc<Shared>) -> Option<Sender<Job>> {
    let (tx, rx) = channel::<Job>();
    let rx = Arc::new(Mutex::new(rx));
    let mut started = false;
    for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
        let (rx, cache) = (rx.clone(), cache.clone());
        started |= std::thread::Builder::new()
            .name("rc-fetchprofile".into())
            .spawn(move || {
                loop {
                    // The queue lock is released once a job is taken.
                    let job = rx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).recv();
                    let Ok((services, users, ask, reply)) = job else { break };
                    let _ = reply.send(resolve(services, &cache, &users, &ask));
                }
            })
            .is_ok();
    }
    started.then_some(tx)
}

impl Profiles {
    /// Hands `job` to the workers, started when there are none, and started again once when the
    /// queue lost them all; `false` if no worker can start.
    fn enqueue(&mut self, mut job: Job) -> bool {
        for _ in 0..2 {
            if self.jobs.is_none() {
                self.jobs = start_workers(&self.cache);
            }
            let Some(queue) = &self.jobs else { return false };
            match queue.send(job) {
                Ok(()) => return true,
                Err(std::sync::mpsc::SendError(back)) => {
                    job = back;
                    self.jobs = None;
                }
            }
        }
        false
    }
}

/// Stored form of a resolved profile: identifier (4 integers), name, properties if any.
pub(crate) fn profile_nbt(p: &ProfileResult) -> Nbt {
    let mut f = vec![("id".to_owned(), crate::nbtio::uuid_nbt(p.id)), ("name".to_owned(), Nbt::String(p.name.clone()))];
    if !p.properties.is_empty() {
        let props = p
            .properties
            .iter()
            .map(|q| {
                let mut e =
                    vec![("name".to_owned(), Nbt::String(q.name.clone())), ("value".to_owned(), Nbt::String(q.value.clone()))];
                if let Some(s) = &q.signature {
                    e.push(("signature".to_owned(), Nbt::String(s.clone())));
                }
                Nbt::Compound(e)
            })
            .collect();
        f.push(("properties".to_owned(), Nbt::List(props)));
    }
    Nbt::Compound(f)
}

fn button(key: &str, args: Vec<text::A>, action: &str, value: String) -> Component {
    let mut c = text::tr(key, args);
    c.style.color = Some(GREEN);
    c.style.click = Some(Arc::new(ClickEvent { action: action.to_owned(), value, nbt: None }));
    text::brackets(c)
}

impl Server {
    /// Dispatch of the G3-F08 commands; `None` if the command is not one of them.
    pub(crate) fn dispatch_s9e(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> Option<R> {
        Some(match seg.path.first().map(String::as_str).unwrap_or("") {
            "compute" => self.cmd_compute(s, p, seg),
            "posteffect" => self.cmd_posteffect(s, p, seg),
            "fetchprofile" => self.cmd_fetchprofile(s, p, seg),
            "test" => self.cmd_test(s, p, seg), // G3-F06
            _ => return None,
        })
    }

    // ---- compute ----------------------------------------------------------------------------

    /// `compute <default|block <pos>|entity <target>> integer <provider>` or `… float <provider>
    /// [scale]`: unchecked value; an arithmetic error (or a float that is not finite) fails with
    /// its text. A float is scaled then floored; "exact" only if the floored value equals the
    /// unscaled one (the game compares with the original, so a scale often reads "rounded").
    fn cmd_compute(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let ctx_kind = seg.path.get(1).map_or("default", String::as_str).to_owned();
        let float = seg.path.iter().any(|x| x == "float");
        let (name, value) = self.compute_eval(s, p, seg, &ctx_kind, float)?;
        let invalid = |v: String| {
            Fail(match &name {
                Some(id) => tr!("command.compute.result.named.invalid", id.clone(), v),
                None => tr!("command.compute.result.unnamed.invalid", v),
            })
        };
        let exact = |result: i32| match &name {
            Some(id) => tr!("command.compute.result.named.exact", id.clone(), result),
            None => tr!("command.compute.result.unnamed.exact", result),
        };
        if !float {
            let result = value.map_err(invalid)? as i32;
            self.ok(s, exact(result));
            return Ok(result);
        }
        let original = value.map_err(invalid)? as f32;
        if !original.is_finite() {
            return Err(invalid(jf(original)));
        }
        let scale: f32 = p.arg(seg, "scale").and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let result = f64::from(original * scale).floor() as i32;
        let msg = if result as f32 == original {
            exact(result)
        } else {
            match &name {
                Some(id) => tr!("command.compute.result.named.rounded", id.clone(), jf(original), result),
                None => tr!("command.compute.result.unnamed.rounded", jf(original), result),
            }
        };
        self.ok(s, msg);
        Ok(result)
    }

    /// Profile of a player or a mannequin told to `s`; false for another entity.
    pub(crate) fn report_entity_profile(&mut self, s: &Src, e: E) -> bool {
        let profile = match e {
            E::Player | E::OtherPlayer(_) => {
                let id = self.ent_uuid(e);
                let props = self.profile_properties(id);
                let r = ProfileResult {
                    id,
                    name: self.ent_score_name(e),
                    properties: props,
                    forced_name_change: false,
                    banned_skin: false,
                };
                profile_nbt(&r)
            }
            E::Other(_) if self.ent_type(e) == "minecraft:mannequin" => {
                // Stored profile as the game re-encodes it: a bare name becomes `{name}`,
                // an unreadable or absent one the empty profile.
                match self.ent_nbt(e).get("profile") {
                    Some(Nbt::String(n)) if valid_player_name(n) => {
                        Nbt::Compound(vec![("name".to_owned(), Nbt::String(n.clone()))])
                    }
                    Some(c @ Nbt::Compound(_)) => rc_text::canonical_profile(c).unwrap_or(Nbt::Compound(Vec::new())),
                    _ => Nbt::Compound(Vec::new()),
                }
            }
            _ => return false,
        };
        let who = self.ent_display(e);
        self.report_profile(s, "commands.fetchprofile.entity.success", who, profile);
        true
    }

    // ---- posteffect -------------------------------------------------------------------------

    /// Screen effects imposed on the player (player file `post_effects`, in order).
    pub(crate) fn post_effects(&self) -> Vec<String> {
        crate::nbtio::list(self.pdata.root.get("post_effects")).iter().filter_map(Nbt::as_str).map(str::to_owned).collect()
    }

    fn set_post_effects(&mut self, list: Vec<String>) {
        crate::nbtio::set(&mut self.pdata.root, "post_effects", Nbt::List(list.into_iter().map(Nbt::String).collect()));
        self.pdata.post_effects_dirty = true;
    }

    /// Player tick: the list goes out if it changed (and once after joining, even empty).
    pub(crate) fn post_effects_tick(&mut self) {
        if std::mem::take(&mut self.pdata.post_effects_dirty) {
            let list = self.post_effects();
            let _ = self.send(Event::Misc(rc_client::misc::Misc::PostEffects(list)));
        }
    }

    fn cmd_posteffect(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let sub = seg.path.get(1).map_or("", String::as_str);
        if sub == "list" {
            let e = self.arg_entity(s, &p.arg(seg, "target").unwrap_or_default(), true)?;
            let list = self.on_player(e, |sv| sv.post_effects()).unwrap_or_default();
            let msg = if list.is_empty() {
                tr!("commands.posteffect.list.empty", self.ent_display(e))
            } else {
                tr!("commands.posteffect.list.success", self.ent_display(e), list.len(), list.join(", "))
            };
            self.ok(s, msg);
            return Ok(list.len() as i32);
        }
        let targets = self.arg_players(s, &p.arg(seg, "targets").unwrap_or_default())?;
        let id = p.arg(seg, "posteffect").map(|x| args::id(&x)).unwrap_or_default();
        let mut t: Track<E> = Track::default();
        for e in targets {
            let changed = self.on_player(e, |sv| {
                let mut list = sv.post_effects();
                let changed = match sub {
                    "add" if !list.contains(&id) => {
                        list.push(id.clone());
                        true
                    }
                    "remove" if list.contains(&id) => {
                        list.retain(|x| *x != id);
                        true
                    }
                    "clear" if !list.is_empty() => {
                        list.clear();
                        true
                    }
                    _ => false,
                };
                if changed {
                    sv.set_post_effects(list);
                }
                changed
            });
            t.track(e, i32::from(changed == Some(true)));
        }
        let key = |k: &str| format!("commands.posteffect.{sub}.{k}");
        let (fail, single, multiple) = (key("failed"), key("success.single"), key("success.multiple"));
        if sub == "clear" {
            return self.track_feedback(
                s,
                &t,
                false,
                Some(Fail(tr!(&fail))),
                |sv, e| tr!(&single, sv.ent_display(*e)),
                |n| tr!(&multiple, n),
            );
        }
        self.track_feedback(
            s,
            &t,
            false,
            Some(Fail(tr!(&fail))),
            |sv, e| tr!(&single, lit(id.clone()), sv.ent_display(*e)),
            |n| tr!(&multiple, lit(id.clone()), n),
        )
    }

    // ---- fetchprofile -----------------------------------------------------------------------

    /// `fetchprofile name <name>` / `id <uuid>`: lookup on a worker thread, answer at a
    /// following tick (success 1 at once); `entity <entity>`: profile of a player or a
    /// mannequin, otherwise "no profile".
    fn cmd_fetchprofile(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let ask = match seg.path.get(1).map_or("", String::as_str) {
            "name" => Ask::Name(p.arg(seg, "name").unwrap_or_default()),
            "id" => {
                let t = p.arg(seg, "id").unwrap_or_default();
                Ask::Id(snbt::parse_uuid(&t).ok_or_else(|| Fail(tr!("argument.uuid.invalid")))?)
            }
            _ => {
                let e = self.arg_entity(s, &p.arg(seg, "entity").unwrap_or_default(), false)?;
                if !self.report_entity_profile(s, e) {
                    return Err(Fail(tr!("commands.fetchprofile.no_profile", self.ent_display(e))));
                }
                return Ok(1);
            }
        };
        let mut kept = self.keep_source(s);
        kept.command_ended();
        let users = self.user_cache();
        let pr = &mut self.cmd.s9.profiles;
        let (tx, rx) = channel();
        if !pr.enqueue((pr.services, users, ask.clone(), tx)) {
            return Err(Fail(tr!("command.failed")));
        }
        pr.pending.push(Pending { src: kept, ask, rx });
        Ok(1)
    }

    /// The game folder's name cache (`usercache.json` next to `saves`), read on first use; a
    /// world outside a `saves` folder keeps it in memory only.
    pub(crate) fn user_cache(&mut self) -> Users {
        if let Some(u) = &self.cmd.s9.profiles.users {
            return u.clone();
        }
        let path = self
            .world
            .parent()
            .filter(|s| s.file_name().is_some_and(|n| n == "saves"))
            .and_then(std::path::Path::parent)
            .map(|g| g.join("usercache.json"));
        let u = Arc::new(Mutex::new(crate::usercache::UserCache::load(path)));
        self.cmd.s9.profiles.users = Some(u.clone());
        u
    }

    /// The owner of an animal tamed before 1.8, which knew it by name. Like the game, the first animal
    /// of an owner that is not in the name cache waits for the profile service. A text longer than a
    /// name is an identifier.
    pub(crate) fn owner_of_name(&mut self, name: &str) -> Option<u128> {
        if name.is_empty() || name.encode_utf16().count() > 16 {
            return name.contains('-').then(|| rc_client::auth::parse_uuid(name)).flatten();
        }
        // The host plays under the identifier the world gives its owner.
        if name.eq_ignore_ascii_case(&self.name) {
            return Some(self.uuid);
        }
        let users = self.user_cache();
        Some(id_of_name(self.cmd.s9.profiles.services, &users, name))
    }

    /// Joining player recorded in the name cache; the name it carried there if it differs (any
    /// case aside), for the "formerly known as" join message.
    pub(crate) fn user_cache_join(&mut self) -> Option<String> {
        let users = self.user_cache();
        let mut c = users.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let old = c.name_of(self.uuid);
        c.add(self.uuid, &self.name);
        old.filter(|o| !o.eq_ignore_ascii_case(&self.name))
    }

    /// Tests: lookups still waiting for their answer.
    #[cfg(test)]
    pub(crate) fn fetchprofile_waiting(&self) -> usize {
        self.cmd.s9.profiles.pending.len()
    }

    /// Answers of the finished lookups (server thread, start of the commands phase).
    pub(crate) fn fetchprofile_poll(&mut self) {
        if self.cmd.s9.profiles.pending.is_empty() {
            return;
        }
        let mut done = Vec::new();
        self.cmd.s9.profiles.pending.retain(|q| match q.rx.try_recv() {
            Ok(r) => {
                done.push((q.src.clone(), q.ask.clone(), r));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                done.push((q.src.clone(), q.ask.clone(), None));
                false
            }
        });
        for (src, ask, r) in done {
            let (arg, kind) = match &ask {
                Ask::Name(n) => (lit(n.clone()), "name"),
                Ask::Id(id) => (lit(crate::nbtio::uuid_text(*id)), "id"),
            };
            // To the player who asked (found again by their profile), whoever is installed now.
            self.as_kept_source(&src, |sv, s| match r {
                Some(profile) => {
                    sv.report_profile(s, &format!("commands.fetchprofile.{kind}.success"), arg, profile_nbt(&profile))
                }
                None => sv.fail(s, tr!(&format!("commands.fetchprofile.{kind}.failure"), arg)),
            });
        }
    }

    /// Message of a resolved profile: its stored form, then four green buttons (copy the
    /// profile, give a head, summon a mannequin, copy the head component).
    fn report_profile(&mut self, s: &Src, key: &str, arg: Component, profile: Nbt) {
        let encoded = snbt::to_snbt(&profile);
        let head_nbt = Nbt::Compound(vec![("player".to_owned(), profile.clone())]);
        let encoded_head = snbt::to_snbt(&head_nbt);
        let mut head = lit("");
        head.content = Content::Object { info: ObjectInfo::Player { profile: Box::new(profile), hat: true }, fallback: None };
        head.style.color = Some(0xFF_FFFF);
        let buttons = vec![
            button("commands.fetchprofile.copy_component", Vec::new(), "copy_to_clipboard", encoded.clone()),
            button(
                "commands.fetchprofile.give_item",
                Vec::new(),
                "run_command",
                format!("give @s minecraft:player_head[profile={encoded}]"),
            ),
            button(
                "commands.fetchprofile.summon_mannequin",
                Vec::new(),
                "run_command",
                format!("summon minecraft:mannequin ~ ~ ~ {{profile:{encoded}}}"),
            ),
            button("commands.fetchprofile.copy_text", vec![text::A::C(head)], "copy_to_clipboard", encoded_head),
        ];
        self.ok(s, tr!(key, arg, text::list_sep(buttons, lit(" "))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUARD: Duration = Duration::from_secs(120);

    fn known(id: u128) -> Option<ProfileResult> {
        (id == 0x1234).then(|| ProfileResult {
            id,
            name: "Known".into(),
            properties: Vec::new(),
            forced_name_change: false,
            banned_skin: false,
        })
    }

    /// Two lookups of one key at the same time share one answer, like the game's cache: the second
    /// waits for the first instead of asking the service again, so a late failure of the first
    /// cannot replace what the second found. Before: both asked, the last one to finish was kept.
    #[test]
    fn lookups_of_one_key_share_one_answer() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        fn by_id(c: &mut Cache) -> &mut Entries<u128> {
            &mut c.by_id
        }
        let shared = Arc::new(Shared::default());
        let (started, first_started) = channel();
        let (go, first_go) = channel::<()>();
        let first = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                cached(&shared, by_id, &0x1234, move || {
                    let _ = started.send(());
                    let _ = first_go.recv_timeout(GUARD);
                    None
                })
            })
        };
        first_started.recv_timeout(GUARD).expect("first lookup started");
        let asked_again = Arc::new(AtomicBool::new(false));
        let second = {
            let (shared, asked_again) = (shared.clone(), asked_again.clone());
            std::thread::spawn(move || {
                cached(&shared, by_id, &0x1234, move || {
                    asked_again.store(true, SeqCst);
                    known(0x1234)
                })
            })
        };
        // The second lookup waits for the first one (before: it asked the service itself).
        let t = Instant::now();
        while !asked_again.load(SeqCst) && shared.cache.lock().unwrap().waiting == 0 {
            assert!(t.elapsed() < GUARD, "anti-hang guard: second lookup stuck for 120 s");
            std::thread::yield_now();
        }
        let _ = go.send(());
        let first = first.join().expect("first lookup").map(|p| p.id);
        let second = second.join().expect("second lookup").map(|p| p.id);
        assert!(!asked_again.load(SeqCst), "the service was asked twice for one key");
        assert_eq!((first, second), (None, None), "one answer for both");
        assert_eq!(cached(&shared, by_id, &0x1234, || known(0x1234)).map(|p| p.id), None, "that answer kept");
    }

    /// A lookup whose queue lost its workers starts them again and is answered. Before: the command
    /// succeeded with nothing queued (no answer ever came) and kept the dead queue for good.
    #[test]
    fn a_lookup_restarts_workers_that_are_gone() {
        let (mut p, _dir) = crate::other_dimension_send_tests::new_world("fetchprofile-dead-queue");
        p.s.cmd.s9.profiles.services = Services { id_by_name: |_| None, profile: known };
        let (dead, gone) = channel();
        drop(gone);
        p.s.cmd.s9.profiles.jobs = Some(dead);
        let src = p.s.server_source();
        assert_eq!(p.s.perform(src, "fetchprofile id 00000000-0000-0000-0000-000000001234"), (true, 1));
        assert_eq!(p.s.fetchprofile_waiting(), 1, "lookup queued");
        let t = Instant::now();
        while p.s.fetchprofile_waiting() > 0 {
            assert!(t.elapsed() < GUARD, "anti-hang guard: no answer in 120 s");
            p.s.fetchprofile_poll();
            std::thread::yield_now();
        }
    }
}
