//! Authenticated and encrypted login of LAN guests, like the game's integrated server
//! (which requires authentication): the keys agreed on with the guest (`rc_client::login_keys`), then
//! `hasJoined` check with the session services ("verify" address of the discovery
//! document). A guest the services do not recognise, or unreachable services,
//! do not prevent entry: the game, in singleplayer, lets players in with the offline profile.

use std::sync::atomic::AtomicBool;

use rc_packets::players::Property;

/// Authentication required from guests (and checked with the services). Disabled only for
/// trials with clients without an account (tests, `RUSTCRAFT_LAN_AUTH=0`): the encryption
/// request then says "not required", the link stays encrypted, the profile is offline.
pub static VERIFY: AtomicBool = AtomicBool::new(true);

/// Profile retained for a guest: name, UUID, properties (signed skin).
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    pub uuid: u128,
    pub properties: Vec<Property>,
}

/// Offline profile (UUID derived from the name, no properties).
pub fn offline(name: &str) -> Profile {
    Profile { name: name.to_owned(), uuid: rc_client::offline_uuid(name), properties: Vec::new() }
}

/// Decision of the integrated server after `hasJoined`: the verified profile (under the requested name), or the
/// offline profile if the services do not recognise it or do not answer.
pub fn verified_or_offline(name: &str, found: Option<rc_client::session::ProfileResult>) -> Profile {
    match found {
        Some(p) => Profile { name: name.to_owned(), uuid: p.id, properties: p.properties },
        None => offline(name),
    }
}

/// Verification address: `verify` of the session services, with `username` and `serverId`.
fn verify_url(base: &str, name: &str, digest: &str) -> String {
    let sep = if base.contains('?') { '&' } else { '?' };
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => (b as char).to_string(),
                b' ' => "+".to_owned(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    format!("{base}{sep}username={}&serverId={}", enc(name), enc(digest))
}

/// `hasJoined`: profile of the account that announced this digest, `None` otherwise (or services
/// unreachable, no address in the discovery document, unreadable answer).
pub fn has_joined(name: &str, digest: &str) -> Option<rc_client::session::ProfileResult> {
    let base = rc_client::session::endpoint("session", "verify")?;
    if !rc_client::session::trusted_service(&base) {
        return None;
    }
    let mut r = rc_client::session::agent().get(&verify_url(&base, name, digest)).call().ok()?;
    if r.status().as_u16() != 200 {
        return None;
    }
    let body = r.body_mut().with_config().limit(1 << 20).read_to_string().ok()?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    rc_client::session::parse_profile(&v)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Singleplayer: unrecognised guest → offline profile; recognised → UUID and skin of the account.
    #[test]
    fn verified_profile_else_offline() {
        assert_eq!(verified_or_offline("Guest", None), offline("Guest"));
        let p = rc_client::session::ProfileResult {
            id: 0x1234,
            name: "guest".into(),
            properties: vec![Property { name: "textures".into(), value: "v".into(), signature: Some("s".into()) }],
            forced_name_change: false,
            banned_skin: false,
        };
        let got = verified_or_offline("Guest", Some(p.clone()));
        assert_eq!((got.name.as_str(), got.uuid, got.properties), ("Guest", 0x1234, p.properties));
    }

    #[test]
    fn verification_address() {
        assert_eq!(
            verify_url("https://sessionserver.mojang.com/session/minecraft/hasJoined", "Guest_1", "-1f2e"),
            "https://sessionserver.mojang.com/session/minecraft/hasJoined?username=Guest_1&serverId=-1f2e"
        );
        assert_eq!(verify_url("https://h/v?a=1", "x", "0"), "https://h/v?a=1&username=x&serverId=0");
    }
}
