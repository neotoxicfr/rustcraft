//! Joining a world: what the game is told by the respawn packet and by a return to the
//! configuration, and the host of a local network world that cannot check the account.

use rc_proto::BlockPos;

use super::*;
use crate::link::Sink;
use crate::login_keys::{KeyPair, Opening, SERVER_NAME, as_server};
use crate::session::answer;

/// Events that the play phase of a connection gives for one packet, `packet` (identifier then body).
fn events_of(data: &VersionData, id: impl FnOnce(&Ids) -> i32, body: impl FnOnce(&mut Vec<u8>)) -> Vec<Event> {
    let ids = Ids::resolve(data).expect("packet identifiers");
    let mut packet = Vec::new();
    write_varint(&mut packet, id(&ids));
    body(&mut packet);
    let (sink, _sent) = crossbeam_channel::unbounded();
    let names = crate::protolog::Names::new(data);
    let link = Arc::new(Link::with_sink(Some(Sink::Memory(sink)), ids, names, Default::default()));
    let (tx, events) = crossbeam_channel::unbounded();
    let seq = Arc::new(Sequencer::new(tx, |e| matches!(e, Event::Disconnected(_))));
    let cfg = Config::default();
    let mut conn = Connection::new(&cfg, &link, data, true, || Arc::new(Vec::new()));
    conn.phase = Phase::Play;
    let height = |min_y, height| Some(DimensionHeight { min_y, height, nether_light: false });
    conn.dims = vec![height(-64, 384), height(0, 256)];
    conn.received.dimension_types = ["minecraft:overworld", "minecraft:the_nether"].map(|n| (n.into(), None)).into();
    let mut out = Emit::new(&seq);
    let flow = conn.handle(&packet, &mut out, &mut FrameDecoder::new(), &mut None).expect("packet read");
    assert_eq!(flow, Flow::Next);
    drop(out);
    events.try_iter().collect()
}

/// A world of a multi-world server: its own name on a type several worlds share, and everything the
/// packet says of it and of the player (game mode, mode before, sea level).
#[test]
fn a_respawn_carries_the_name_of_the_world_and_its_spawn_information() {
    let Some(data) = rc_testdata::version_data() else { return };
    let death = BlockPos { x: 8, y: -12, z: 900 };
    let events = events_of(
        &data,
        |ids| ids.respawn,
        |w| {
            write_varint(w, 1); // dimension type
            rc_proto::write_str(w, "pack:mine");
            write_varint(w, 2); // adventure
            write_varint(w, 2); // creative before (value + 1)
            true.encode(w); // flat
            true.encode(w);
            rc_proto::write_str(w, "minecraft:overworld");
            death.encode(w);
            write_varint(w, 0);
            write_varint(w, 32);
            w.push(3);
        },
    );
    let [Event::Respawn { spawn, height, dimension, keep }] = events.as_slice() else { panic!("{events:?}") };
    assert_eq!((dimension.as_str(), spawn.dimension.as_str()), ("minecraft:the_nether", "pack:mine"));
    assert_eq!((height.min_y, height.height, *keep), (0, 256, 3));
    assert_eq!((spawn.sea_level, spawn.flat), (32, true));
    assert_eq!((spawn.game_mode, spawn.previous_game_mode), (2, Some(1)));
    assert_eq!(spawn.last_death, Some(("minecraft:overworld".to_owned(), death)));
}

/// The return to the configuration is an event like the others, in its place: a configuration that
/// lasts less than a client tick is not missed.
#[test]
fn a_return_to_the_configuration_is_told_to_the_game() {
    let Some(data) = rc_testdata::version_data() else { return };
    let events = events_of(&data, |ids| ids.start_configuration, |_| {});
    assert!(matches!(events.as_slice(), [Event::Reconfiguring]), "{events:?}");
}

/// Without a token the account services refuse the player: an ordinary server is not joined, the
/// world of a local network is (its host lets in whom it cannot verify), encrypted all the same.
#[test]
fn a_local_network_world_is_joined_without_a_checked_account() {
    let host = KeyPair::generate().expect("test key");
    let opening =
        Opening { salt: 7, server_name: SERVER_NAME.into(), public_key: host.public.clone(), authenticate: true };
    assert!(answer(&opening, "Guest", None, 1, false).is_err(), "ordinary server");
    let (public_key, keys) = answer(&opening, "Guest", None, 1, true).expect("local network world");
    assert_eq!(as_server(host, &opening, "Guest", &public_key, &keys.signature), Ok(keys), "the host's keys");
}
