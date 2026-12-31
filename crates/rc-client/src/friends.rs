//! Friends list of the account, read only: the friends and the requests in progress, asked of the
//! player service while a screen shows them or while the account only chats with its friends.
//! Nothing is ever written there (no request sent, answered or withdrawn, no presence).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::auth::authlog;
use crate::session::{agent, endpoint, flag, user_properties};

/// Player of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Friend {
    pub uuid: u128,
    pub name: String,
}

/// What the service answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FriendList {
    pub friends: Vec<Friend>,
    /// Requests received, then sent.
    pub incoming: Vec<Friend>,
    pub outgoing: Vec<Friend>,
}

/// Result of the last reading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Loading,
    Read,
    /// Too many requests, access refused or service down: to be tried again later.
    Unavailable,
    /// The account may have no profile.
    NoProfile,
    Unauthorized,
    Failed,
}

/// Between two readings while a screen shows the list, unless the service asks for another delay;
/// five times more otherwise.
const INTERVAL: Duration = Duration::from_secs(60);
/// Whatever the service asks for.
const COOLDOWN: Duration = Duration::from_secs(10);

struct Shared {
    state: State,
    list: FriendList,
    reading: bool,
    last: Option<Instant>,
    interval: Duration,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    state: State::Loading,
    list: FriendList { friends: Vec::new(), incoming: Vec::new(), outgoing: Vec::new() },
    reading: false,
    last: None,
    interval: INTERVAL,
});
/// Grows each time the state or the list changes.
static VERSION: AtomicU32 = AtomicU32::new(0);

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answer read from this file instead of the service (demonstration of the screens without account).
fn demonstration() -> Option<&'static str> {
    rc_data::env_str!("RUSTCRAFT_FRIENDSTEST")
}

/// The account has a friends list to show. Never waits: `false` until the account is read.
pub fn available() -> bool {
    if demonstration().is_some() {
        return true;
    }
    !crate::session::offline_developer_mode()
        && crate::auth::account().is_some_and(|a| a.token.is_some())
        && crate::session::account_read()
        && user_properties().flag(flag::FRIENDS_ENABLED)
}

/// The account may receive requests. Never waits: `false` until the account is read.
pub fn requests_allowed() -> bool {
    demonstration().is_some()
        || (crate::session::account_read() && user_properties().flag(flag::ACCEPT_FRIEND_INVITES))
}

pub fn version() -> u32 {
    VERSION.load(Ordering::Acquire)
}

/// Last state and list read.
pub fn last() -> (State, FriendList) {
    let s = shared();
    (s.state, s.list.clone())
}

/// Friend in the last list read.
pub fn is_friend(uuid: u128) -> bool {
    shared().list.friends.iter().any(|f| f.uuid == uuid)
}

/// To call at each tick: reads the list again, in a background task, when it is due. `shown`: a
/// screen shows it; otherwise it is only read for an account whose chat is limited to its friends.
pub fn poll(shown: bool) {
    if !available() || !(shown || user_properties().flag(flag::CHAT_FRIENDS_ONLY)) {
        return;
    }
    let mut s = shared();
    if s.reading || !due(s.last.map(|t| t.elapsed()), s.interval, shown) {
        return;
    }
    s.reading = true;
    drop(s);
    let started = std::thread::Builder::new().name("friends list".into()).spawn(|| {
        let (answer, interval) = read();
        let mut s = shared();
        s.reading = false;
        s.last = Some(Instant::now());
        if let Some(i) = interval {
            s.interval = i;
        }
        let state = answer.as_ref().map_or_else(|e| *e, |_| State::Read);
        let list = answer.unwrap_or_else(|_| s.list.clone());
        if (s.state, &s.list) != (state, &list) {
            (s.state, s.list) = (state, list);
            VERSION.fetch_add(1, Ordering::Release);
        }
    });
    if started.is_err() {
        shared().reading = false;
    }
}

/// Whether the list is to be read again, `since` the last reading (`None`: never read).
fn due(since: Option<Duration>, interval: Duration, shown: bool) -> bool {
    since.is_none_or(|t| t >= COOLDOWN.max(if shown { interval } else { interval * 5 }))
}

/// Asks the service: the list or what went wrong, and the delay it wants before the next reading.
fn read() -> (Result<FriendList, State>, Option<Duration>) {
    if let Some(path) = demonstration() {
        let list = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok());
        return (list.map(|v| parse(&v)).ok_or(State::Failed), None);
    }
    let call = || {
        let token = crate::auth::account()?.token.clone()?;
        let url = endpoint("player", "getFriends")?;
        agent().get(&url).header("Authorization", &format!("Bearer {}", token.expose())).call().ok()
    };
    let Some(mut r) = call() else { return (Err(State::Failed), None) };
    let status = r.status().as_u16();
    if status >= 400 {
        authlog(format!("friends list: HTTP {status}"));
        return (Err(failure(status)), None);
    }
    let retry = r.headers().get("Retry-After").and_then(|v| delay(v.to_str().ok()?));
    let body = r.body_mut().with_config().limit(1 << 22).read_to_string().ok();
    let list = match body.as_deref() {
        Some("") => Some(last().1),
        Some(b) => serde_json::from_str(b).ok().map(|v| parse(&v)),
        None => None,
    };
    (list.ok_or(State::Failed), retry)
}

/// Delay the service asks for, in seconds: zero is no delay asked for, a day is the longest obeyed.
fn delay(seconds: &str) -> Option<Duration> {
    let seconds: u64 = seconds.trim().parse().ok()?;
    (seconds > 0).then(|| Duration::from_secs(seconds.min(86_400)))
}

/// State after a refusal of the service.
fn failure(status: u16) -> State {
    match status {
        400 => State::NoProfile,
        401 => State::Unauthorized,
        403 | 429 | 500.. => State::Unavailable,
        _ => State::Failed,
    }
}

/// Answer of the service; an entry without a readable identifier is left out.
pub fn parse(v: &serde_json::Value) -> FriendList {
    let list = |key: &str| {
        let entries = v[key].as_array().into_iter().flatten();
        entries
            .filter_map(|f| {
                let uuid = crate::auth::parse_uuid(f["profileId"].as_str()?)?;
                Some(Friend { uuid, name: f["name"].as_str().unwrap_or_default().to_owned() })
            })
            .collect()
    };
    FriendList { friends: list("friends"), incoming: list("incomingRequests"), outgoing: list("outgoingRequests") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_of_the_service() {
        let v = serde_json::json!({
            "friends": [
                { "profileId": "00000000-0000-4000-8000-000000000001", "name": "Alpha" },
                { "profileId": "not an identifier", "name": "Broken" },
            ],
            "incomingRequests": [{ "profileId": "00000000000040008000000000000002", "name": "Beta" }],
        });
        let friend = |n: u128, name: &str| Friend { uuid: 0x4000_8000_0000_0000_0000 | n, name: name.to_owned() };
        let expected = FriendList { friends: vec![friend(1, "Alpha")], incoming: vec![friend(2, "Beta")], outgoing: vec![] };
        assert_eq!(parse(&v), expected);
        assert_eq!(parse(&serde_json::json!({})), FriendList::default());
    }

    #[test]
    fn refusals_of_the_service() {
        let states = [400, 401, 403, 404, 429, 500, 503].map(failure);
        use State::*;
        assert_eq!(states, [NoProfile, Unauthorized, Unavailable, Failed, Unavailable, Unavailable, Unavailable]);
    }

    #[test]
    fn delay_asked_for_by_the_service() {
        let read = ["120", " 30 ", "0", "-5", "soon", "18446744073709551615"].map(delay);
        let s = |n| Some(Duration::from_secs(n));
        assert_eq!(read, [s(120), s(30), None, None, None, s(86_400)]);
    }

    #[test]
    fn readings_are_spaced() {
        let s = Duration::from_secs;
        assert!(due(None, INTERVAL, false), "never read");
        assert!(!due(Some(s(59)), INTERVAL, true));
        assert!(due(Some(s(60)), INTERVAL, true));
        assert!(!due(Some(s(299)), INTERVAL, false), "nothing shows it");
        assert!(due(Some(s(300)), INTERVAL, false));
        assert!(!due(Some(s(9)), s(1), true), "never closer than ten seconds");
    }
}
