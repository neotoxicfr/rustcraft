//! Local network: a real network client (`rc_client::connect`, compression, offline) joins
//! the open singleplayer world, sees the host, exchanges a message, then leaves.

use std::time::{Duration, Instant};

use rc_client::Event;

/// Key of a translated message.
fn key(c: &rc_text::Component) -> Option<&str> {
    match &c.content {
        rc_text::Content::Translate { key, .. } => Some(key),
        _ => None,
    }
}

/// Waits for an event (`secs` seconds of game time, whatever the load; before the session has
/// any game time, only the anti-hang guard); also returns those seen before.
pub(super) fn wait(s: &rc_client::Session, secs: u64, mut f: impl FnMut(&Event) -> bool) -> (Option<Event>, Vec<Event>) {
    let mut clock = crate::tests::GameClock::new();
    let mut seen = Vec::new();
    while clock.ticks() < secs as i64 * 20 {
        let Some(e) = clock.next(s) else { break };
        if f(&e) {
            return (Some(e), seen);
        }
        seen.push(e);
    }
    (None, seen)
}

/// Value of the first click found (copyable argument, between brackets).
pub(super) fn click_value(c: &rc_text::Component) -> Option<String> {
    if let Some(k) = &c.style.click {
        return Some(k.value.clone());
    }
    if let rc_text::Content::Translate { with, .. } = &c.content {
        for a in with {
            if let rc_text::Arg::Component(x) = a
                && let Some(v) = click_value(x)
            {
                return Some(v);
            }
        }
    }
    c.extra.iter().find_map(click_value)
}

pub(super) fn chat_key(e: &Event, k: &str) -> bool {
    matches!(e, Event::Chat { component, .. } if key(component) == Some(k))
}

/// The login's last packet carries the profile then the session identifier of the opening, the
/// same for every login, and nothing more (an official client reads both). Before: the packet
/// stopped after the profile and an official client dropped the connection.
#[test]
fn login_finished_ends_with_the_session_identifier() {
    use rc_proto::Decode;
    let profile = super::auth::Profile {
        name: "Guest".into(),
        uuid: 0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10,
        properties: vec![rc_packets::players::Property {
            name: "textures".into(),
            value: "e30=".into(),
            signature: Some("sig".into()),
        }],
    };
    let session = super::conn::random_session_id();
    assert_eq!((session >> 76) & 0xf, 4, "version 4 layout");
    let mut w = Vec::new();
    super::conn::write_login_finished(&mut w, &profile, session);
    let mut r = rc_proto::Reader::new(&w);
    assert_eq!(u128::decode(&mut r).unwrap(), profile.uuid);
    assert_eq!(rc_proto::read_str(&mut r, 16).unwrap(), "Guest");
    assert_eq!(rc_proto::read_len(&mut r, 16).unwrap(), 1);
    assert_eq!(rc_proto::read_str(&mut r, 64).unwrap(), "textures");
    assert_eq!(rc_proto::read_str(&mut r, 32767).unwrap(), "e30=");
    assert!(bool::decode(&mut r).unwrap());
    assert_eq!(rc_proto::read_str(&mut r, 1024).unwrap(), "sig");
    assert_eq!(u128::decode(&mut r).unwrap(), session, "session identifier after the profile");
    assert_eq!(r.u8().unwrap(), 2, "compression from here on");
    assert_eq!(r.remaining(), 0, "nothing after the options");
}

#[test]
fn game_ping_string() {
    assert_eq!(super::announce::ping_string("Agent - World", 51234), "[MOTD]Agent - World[/MOTD][AD]51234[/AD]");
}

#[test]
fn guest_joins_and_leaves() {
    let (Some(world), Some(data)) = (crate::tests::test_world(), rc_testdata::version_data()) else { return };
    super::announce::LOCAL_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    // Test client without an account: authentication not required, link encrypted all the same.
    super::auth::VERIFY.store(false, std::sync::atomic::Ordering::Relaxed);
    let dir = crate::tests::fresh_copy(&world, "lan");
    // The copy may already hold the guest's profile: clear it, so that finding the files at the end
    // proves the session wrote them.
    let u = crate::nbtio::uuid_text(rc_client::offline_uuid("Guest"));
    let guest_files =
        [format!("players/data/{u}.dat"), format!("players/advancements/{u}.json"), format!("players/stats/{u}.json")];
    for f in &guest_files {
        let _ = std::fs::remove_file(dir.join(f));
        assert!(!dir.join(f).exists(), "{f} still present before the connection");
    }
    let data = std::sync::Arc::new(data);
    let (host, handle, _) = crate::tests::start_test(&dir, data.clone());
    let open = super::rights::WorldOptions { lan: Some(super::rights::Lan::Open(0)), ..Default::default() };
    handle.change_world_options(open);
    let (e, _) = wait(&host, 10, |e| chat_key(e, "menu.multiplayerOptions.publish.started.lan"));
    let Some(Event::Chat { component, .. }) = e else { panic!("no opening") };
    let port: u16 = click_value(&component).expect("copyable port").parse().unwrap();
    // Real guest over TCP.
    let cfg = rc_client::Config {
        host: "127.0.0.1".into(),
        port,
        properties: Vec::new(),
        name: "Guest".into(),
        info: rc_packets::play::ClientInformation { view_distance: 2, ..Default::default() },
        transfer: false,
        lan: true,
        cookies: Default::default(),
        uuid: None,
        token: None,
    };
    rc_client::status::skip_blocked_servers();
    let guest = rc_client::connect(cfg, data).expect("connection");
    let (tp, seen) = wait(&guest, 20, |e| matches!(e, Event::Teleport(_)));
    if let Some(Event::Disconnected(r)) = seen.iter().find(|e| matches!(e, Event::Disconnected(_))) {
        panic!("guest disconnected: {r}");
    }
    assert!(seen.iter().any(|e| matches!(e, Event::Joined { .. })), "login");
    // Encryption request received and link encrypted, like the game's integrated server.
    assert!(seen.iter().any(|e| matches!(e, Event::LoginStatus("connect.encrypting"))), "encryption");
    let Some(Event::Teleport(p)) = tp else { panic!("no teleport") };
    guest.link.send_accept_teleport(p.id, p.pos, p.yaw, p.pitch).unwrap();
    guest.link.send_player_loaded().unwrap();
    // The guest receives chunks and sees the host (list and entity), once it says where it is again
    // with the host's chunk there, as every client does each second.
    // The host's own identifier, whoever the world was last played by.
    let host_uuid = rc_client::offline_uuid("AgentSolo");
    let (mut chunks, mut listed, mut entity) = (0, false, false);
    let mut clock = crate::tests::GameClock::new();
    while clock.ticks() < 15 * 20 && !(chunks > 8 && listed && entity) {
        let Some(e) = clock.next(&guest) else { break };
        match e {
            Event::Chunk(_) => {
                chunks += 1;
                guest.link.send_move(rc_client::link::Move::Status, true, false).unwrap();
            }
            Event::PlayerInfo(u) => listed |= u.entries.iter().any(|x| x.uuid == host_uuid),
            // The packets of a player who comes in sight are applied together.
            Event::Bundle(all) => {
                let host = |e: &Event| matches!(e, Event::Entity(rc_client::EntityEvent::Add(a)) if a.uuid == host_uuid);
                entity |= all.iter().any(host);
            }
            Event::Disconnected(r) => panic!("guest disconnected: {r}"),
            _ => {}
        }
    }
    eprintln!("guest: {chunks} chunks, host listed {listed}, entity {entity}");
    assert!(chunks > 8 && listed && entity);
    // The host sees the arrival, then the guest's message.
    let (j, _) = wait(&host, 10, |e| chat_key(e, "multiplayer.player.joined"));
    assert!(j.is_some(), "arrival announced to the host");
    guest.link.send_chat("hello").unwrap();
    let (m, _) =
        wait(&host, 10, |e| matches!(e, Event::Chat { component, .. } if format!("{component:?}").contains("hello")));
    assert!(m.is_some(), "guest's message at the host");
    // Departure.
    guest.link.disconnect();
    let (l, _) = wait(&host, 10, |e| chat_key(e, "multiplayer.player.left"));
    assert!(l.is_some(), "departure announced");
    host.link.disconnect();
    handle.wait();
    // Guest's files written (written in a background task, done at closing).
    for f in &guest_files {
        assert!(dir.join(f).is_file(), "{f}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Keep-alive: challenge after 15 s, latency smoothed at the answer, kick with
/// `disconnect.timeout` if the next challenge arrives with no answer to the previous one.
#[test]
fn keep_alive_challenge() {
    let (Some(world), Some(data)) = (crate::tests::test_world(), rc_testdata::version_data()) else { return };
    super::announce::LOCAL_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    let dir = crate::tests::fresh_copy(&world, "lan-keepalive");
    let mut s = crate::portal_tests::open_world(&dir, std::sync::Arc::new(data));
    s.lan_publish(0).expect("opening");
    let uuid = rc_client::offline_uuid("Guest");
    let ctx = s.new_player_ctx("Guest", uuid, 2, 0, Some(0)).expect("player entered");
    let (out, from_server) = crossbeam_channel::unbounded();
    let (to_server, inp) = crossbeam_channel::unbounded();
    let past = Instant::now() - Duration::from_secs(16);
    s.lan.as_mut().unwrap().guests.push(super::Guest {
        name: "Guest".into(),
        uuid,
        out,
        inp,
        ctx: Some(Box::new(ctx)),
        enc: Default::default(),
        gone: false,
        joined: true,
        net: super::GuestNet { keep_time: Some(past), latency: 100, ..Default::default() },
        req_view: 2,
        chunks: Default::default(),
        moves: Default::default(),
    });
    let ids = *s.peer.ids();
    let id_of = |p: &[u8]| rc_proto::varint::read_varint(&mut rc_proto::Reader::new(p)).ok();
    // Challenge sent.
    s.lan_keep_alive();
    let ka = from_server.try_iter().find(|p| id_of(p) == Some(ids.keep_alive)).expect("challenge sent");
    let challenge = &ka[ka.len() - 8..];
    // Answer read 20 ms after the challenge (instant given, not the machine's clock: a loaded
    // machine stretched the real gap): latency (100 × 3 + 20) / 4.
    let mut answer = Vec::new();
    rc_proto::varint::write_varint(&mut answer, ids.keep_alive_out);
    answer.extend_from_slice(challenge);
    to_server.send(answer).unwrap();
    let sent_at = s.lan.as_ref().unwrap().guests[0].net.keep_time.expect("challenge time");
    s.lan_poll_with(|| sent_at + Duration::from_millis(20));
    let g = &s.lan.as_ref().unwrap().guests[0];
    assert!(g.net.pending.is_none());
    assert_eq!(g.net.latency, 80, "latency");
    assert_eq!(s.lan_latency(uuid), g.net.latency);
    // Next challenge with no answer: at the third pass, kick.
    s.lan.as_mut().unwrap().guests[0].net.keep_time = Some(past);
    s.lan_keep_alive();
    assert!(s.lan.as_ref().unwrap().guests[0].net.pending.is_some());
    s.lan.as_mut().unwrap().guests[0].net.keep_time = Some(past);
    s.lan_keep_alive();
    assert!(s.lan.as_ref().unwrap().guests[0].gone, "kicked");
    let kicked = from_server.try_iter().any(|p| id_of(&p) == Some(ids.disconnect));
    assert!(kicked, "kick message");
    s.lan_close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Status: description as plain text, sample of at most 12 players shuffled, hidden
/// players anonymous, world icon; no empty sample.
#[test]
fn status_like_the_game() {
    let Some(data) = rc_testdata::version_data() else { return };
    let ids = rc_client::ids::Ids::resolve(&data).unwrap();
    let sh = super::conn::Shared {
        data: std::sync::Arc::new(data),
        ids,
        motd: "Agent - World".into(),
        max_players: 8,
        online: std::sync::atomic::AtomicUsize::new(14),
        names: Default::default(),
        synced: Vec::new(),
        contents: Default::default(),
        known_packs: Default::default(),
        tags: Default::default(),
        stop: Default::default(),
        icon: Some("data:image/png;base64,AA==".into()),
        authenticated: false,
        host: ("Agent".into(), 1),
        status: Default::default(),
        features: Vec::new(),
        session_id: 0,
    };
    let names: Vec<(String, u128, bool)> = (0..14).map(|i| (format!("J{i}"), i as u128 + 1, i != 3)).collect();
    let mut rng = super::conn::Rng(0x1234_5678_9abc_def1);
    let json = super::conn::status_json(&sh, rc_data::game::VERSION, &names, &mut rng);
    assert!(json.starts_with("{\"description\":\"Agent - World\",\"players\":{\"max\":8,\"online\":14,\"sample\":["));
    assert!(
        json.ends_with(&format!(
            r#","version":{{"name":"{}","protocol":{}}},"favicon":"data:image/png;base64,AA=="}}"#,
            rc_data::game::VERSION,
            rc_data::game::PROTOCOL
        ))
    );
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let sample = v["players"]["sample"].as_array().unwrap();
    assert_eq!(sample.len(), 12);
    let order: Vec<&str> = sample.iter().map(|p| p["name"].as_str().unwrap()).collect();
    let sorted = {
        let mut o = order.clone();
        o.sort();
        o
    };
    assert_ne!(order, sorted, "sample shuffled");
    // `J3` (the one who refuses to be listed, UUID 4) is inside all the possible windows of 12: it
    // must appear under the anonymous identity only.
    assert!(
        sample.iter().any(|p| p["name"] == "Anonymous Player" && p["id"] == "00000000-0000-0000-0000-000000000000"),
        "anonymous entry"
    );
    assert!(!order.contains(&"J3"), "real name of a hidden player");
    assert!(!sample.iter().any(|p| p["id"] == crate::nbtio::uuid_text(4).as_str()), "real UUID of a hidden player");
    let json = super::conn::status_json(&sh, rc_data::game::VERSION, &[], &mut rng);
    assert!(!json.contains("sample"));
}

/// Maps and trading of guests: the written packets are re-read identically by the
/// client's decoder.
#[test]
fn maps_and_trading_reread() {
    use rc_packets::item::ItemStack;
    use rc_packets::map::{MapDecoration, MapItemData, MapPatch};
    let m = MapItemData {
        id: 7,
        scale: 2,
        locked: false,
        decorations: Some(vec![MapDecoration { kind: 1, x: -4, y: 10, rot: 3, name: None }]),
        patch: Some(MapPatch { x0: 5, y0: 6, width: 2, height: 1, colors: vec![0x1d, 0x22] }),
    };
    let mut w = Vec::new();
    super::encode::map_item_data(&mut w, &m);
    let mut r = rc_proto::Reader::new(&w);
    assert_eq!(rc_packets::map::read_map_item_data(&mut r).unwrap(), m);
    assert!(r.is_empty());
    let empty = MapItemData { id: 3, scale: 0, locked: true, decorations: None, patch: None };
    let mut w = Vec::new();
    super::encode::map_item_data(&mut w, &empty);
    assert_eq!(w, [3, 0, 1, 0, 0]);
    let st = |item, count| ItemStack { item, count, added: Vec::new(), removed: Vec::new() };
    let offer = rc_packets::special::Offer {
        cost_a: st(1, 12),
        result: Some(st(2, 1)),
        cost_b: Some(st(3, 1)),
        out_of_stock: false,
        uses: 2,
        max_uses: 12,
        xp: 5,
        special_diff: -1,
        price_multiplier: 0.05,
        demand: 3,
    };
    let mo = rc_packets::special::MerchantOffers {
        window: 4,
        offers: vec![offer.clone(), rc_packets::special::Offer { cost_b: None, ..offer }],
        level: 2,
        xp: 30,
        show_progress: true,
        can_restock: true,
    };
    let mut w = Vec::new();
    super::encode::merchant_offers(&mut w, &mo);
    let items = rc_packets::item::ItemCodec::new(&[], &[]);
    let mut r = rc_proto::Reader::new(&w);
    assert_eq!(rc_packets::special::read_merchant_offers(&items, &mut r).unwrap(), mo);
    assert!(r.is_empty());
}

/// Demo guest (screenshots): `RUSTCRAFT_LAN_JOIN=<port>` joins 127.0.0.1, turns
/// around its arrival point for 40 s, writes a message, then leaves. Client without an
/// account: the host must be started with `RUSTCRAFT_LAN_AUTH=0`.
#[test]
#[ignore = "manual: world opened by a Rustcraft client"]
fn demo_guest() {
    let (Some(port), Some(data)) =
        (std::env::var("RUSTCRAFT_LAN_JOIN").ok().and_then(|p| p.parse().ok()), rc_testdata::version_data())
    else {
        return;
    };
    let cfg = rc_client::Config {
        host: "127.0.0.1".into(),
        port,
        properties: Vec::new(),
        name: "Guest".into(),
        info: rc_packets::play::ClientInformation { view_distance: 2, ..Default::default() },
        transfer: false,
        lan: true,
        cookies: Default::default(),
        uuid: None,
        token: None,
    };
    rc_client::status::skip_blocked_servers();
    // The world opens after the host client starts: retries for 2 min.
    let data = std::sync::Arc::new(data);
    let t0 = Instant::now();
    let guest = loop {
        match rc_client::connect(cfg.clone(), data.clone()) {
            Ok(g) => break g,
            Err(e) if t0.elapsed() > Duration::from_secs(120) => panic!("connection: {e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    };
    let (tp, _) = wait(&guest, 30, |e| matches!(e, Event::Teleport(_)));
    let Some(Event::Teleport(p)) = tp else { panic!("no teleport") };
    guest.link.send_accept_teleport(p.id, p.pos, p.yaw, p.pitch).unwrap();
    guest.link.send_player_loaded().unwrap();
    eprintln!("guest: arrival at {:?}", p.pos);
    let t = Instant::now();
    let mut said = false;
    while t.elapsed() < Duration::from_secs(40) {
        // The demonstration is over if the host closes the world: stop with the reason received.
        while let Ok(e) = guest.events.try_recv() {
            match e {
                Event::Disconnected(r) => panic!("demonstration cut short, disconnected: {r}"),
                Event::Kicked(c) => panic!("demonstration cut short, kicked: {c:?}"),
                _ => {}
            }
        }
        let a = t.elapsed().as_secs_f64() * 0.5;
        let pos = [p.pos[0] + 2.0 * a.cos(), p.pos[1], p.pos[2] + 2.0 * a.sin()];
        let m = rc_client::link::Move::PosRot { pos, yaw: (a.to_degrees() as f32) % 360.0, pitch: 0.0 };
        guest.link.send_move(m, true, false).expect("move not sent");
        if !said && t.elapsed() > Duration::from_secs(5) {
            guest.link.send_chat("Hello from the local network").expect("message not sent");
            said = true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    guest.link.disconnect();
}
