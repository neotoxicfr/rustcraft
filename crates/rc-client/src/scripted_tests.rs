//! The player of the scenes compared: what it says and when, with a pretended server.

use rc_proto::varint::write_varint;

use super::*;

fn frames(enc: &mut FrameEncoder, packets: &[Vec<u8>]) -> Vec<u8> {
    let mut wire = Vec::new();
    packets.iter().for_each(|p| enc.encode(p, &mut wire).expect("frame"));
    wire
}

fn packet(id: i32, body: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut w = Vec::new();
    write_varint(&mut w, id);
    body(&mut w);
    w
}

/// Way, phase and name of each line.
fn heads(lines: &str) -> Vec<String> {
    lines.lines().map(|l| l.rsplit_once(' ').expect("bytes").0.to_owned()).collect()
}

/// The whole login, then a server which says nothing more: every packet of the player, in its phase.
fn session(data: &Arc<VersionData>) -> (Player, String, Vec<u8>) {
    let ids = Ids::resolve(data).expect("packet identifiers");
    let mut player = Player::new("Walker", data).expect("player");
    let (mut lines, mut wire) = player.tick().expect("hello");
    let mut enc = FrameEncoder::new();
    let mut bytes = frames(&mut enc, &[packet(ids.login_setup_compression, |w| write_varint(w, 256))]);
    let finished = packet(ids.login_finished, |w| {
        w.extend_from_slice(&crate::offline_uuid("Walker").to_be_bytes());
        rc_proto::write_str(w, "Walker");
        write_varint(w, 0);
        w.extend_from_slice(&[0; 16]);
        w.push(2);
    });
    bytes.extend(frames(&mut enc, &[finished]));
    enc.set_compression(256);
    // Cut anywhere: a packet is only read whole.
    for part in bytes.chunks(3) {
        lines.push_str(&player.receive(part).expect("login"));
    }
    let (sent, more) = player.tick().expect("configuration");
    lines.push_str(&sent);
    wire.extend(more);
    lines.push_str(&player.receive(&frames(&mut enc, &[packet(ids.cfg_finish, |_| {})])).expect("end of it"));
    let (sent, more) = player.tick().expect("play");
    lines.push_str(&sent);
    wire.extend(more);
    (player, lines, wire)
}

#[test]
fn a_session_says_the_same_things_each_time_in_the_phases_of_the_protocol() {
    let Some(data) = rc_testdata::version_data().map(Arc::new) else { return };
    let (mut player, lines, wire) = session(&data);
    let heads = heads(&lines);
    assert_eq!(heads[..2], ["> handshake intention", "> login hello"]);
    assert_eq!(heads[2..4], ["< login setup_compression", "< login login_finished"]);
    assert_eq!(heads[4], "> login login_acknowledged");
    assert!(heads[5..heads.len() - 2].iter().all(|h| h.starts_with("> configuration ")), "{heads:?}");
    assert_eq!(
        heads[heads.len() - 2..],
        ["< configuration finish_configuration", "> configuration finish_configuration"]
    );
    let (_, again, again_wire) = session(&data);
    assert_eq!((lines, wire), (again, again_wire));
    // Not in a world yet: nothing of its own.
    assert_eq!(player.tick().expect("tick"), Default::default());
}

#[test]
fn in_its_world_it_walks_once_its_chunk_is_there() {
    let Some(data) = rc_testdata::version_data().map(Arc::new) else { return };
    let (mut player, ..) = session(&data);
    player.in_world = true;
    player.act("walk 0.5 0 0").expect("walk");
    let names = |p: &mut Player| heads(&p.tick().expect("tick").0);
    assert_eq!(names(&mut player), ["> play client_tick_end"]);
    player.positioned = true;
    player.chunks.insert((0, 0));
    let first = ["> play player_loaded", "> play move_player_pos", "> play client_tick_end"];
    assert_eq!(names(&mut player), first);
    assert_eq!(player.pos, [0.5, 0.0, 0.0]);
    for line in ["look 90 10", "keys 1", "sprint 1", "walk 0 0 0"] {
        player.act(line).expect(line);
    }
    let turned = ["> play player_input", "> play player_command", "> play move_player_rot", "> play client_tick_end"];
    assert_eq!(names(&mut player), turned);
    assert_eq!(names(&mut player), ["> play client_tick_end"]);
    // A jump says so, the way up with it; the landing too.
    for (lines, name, flags) in [(["ground 0", "walk 0 0.4 0"], "move_player_pos", "00"), (["ground 1", "walk 0 0 0"], "move_player_status_only", "01")] {
        lines.iter().for_each(|line| player.act(line).expect(line));
        let told = player.tick().expect("tick").0;
        let said = told.lines().next().expect("a packet");
        assert!(said.starts_with(&format!("> play {name} ")) && said.ends_with(flags), "{told}");
    }
    for line in ["walk 1 2", "keys 256", "ground 2", "sprint 2", "look a b", "dance"] {
        assert!(player.act(line).is_err(), "{line}");
    }
}

#[test]
fn every_value_has_its_path() {
    #[derive(Debug)]
    #[allow(dead_code)]
    struct Told {
        id: i32,
        at: (f64, bool),
        entries: Vec<Option<Named>>,
        empty: Vec<u8>,
        text: String,
    }
    #[derive(Debug)]
    #[allow(dead_code)]
    struct Named {
        name: &'static str,
    }
    let told = Told {
        id: 3,
        at: (0.5, true),
        entries: vec![None, Some(Named { name: "a: [" })],
        empty: Vec::new(),
        text: "b\n}".into(),
    };
    let mut found = Vec::new();
    fields::<()>(&format!("{told:#?}"), |path, value| {
        found.push(format!("{path}={value}"));
        Ok(())
    })
    .expect("no error of its own");
    let expected = [
        "=Told",
        "id=3",
        "at[0]=0.5",
        "at[1]=true",
        "entries[0]=None",
        "entries[1]=Some",
        "entries[1][0]=Named",
        "entries[1][0].name=\"a: [\"",
        "empty=[]",
        "text=\"b\\n}\"",
    ];
    assert_eq!(found, expected);
}

#[test]
fn the_fields_of_the_lines_asked_for() {
    let Some(data) = rc_testdata::version_data().map(Arc::new) else { return };
    let ids = Ids::resolve(&data).expect("packet identifiers");
    let names = super::Names::new(&data);
    let mut record = String::from("0 b 0 0 0 minecraft:air\n");
    let mut add = |phase, p: Vec<u8>| record += &format!("1 n Walker {}", names.line(phase, Bound::ToClient, &p));
    // The record goes through the phases as the session did.
    let finished = packet(ids.login_finished, |w| {
        w.extend_from_slice(&[1; 16]);
        rc_proto::write_str(w, "Walker");
        write_varint(w, 0);
        w.extend_from_slice(&[0; 17]);
    });
    add(rc_data::Phase::Login, finished);
    add(rc_data::Phase::Configuration, packet(ids.cfg_finish, |_| {}));
    for health in [7.5f32, 8.5] {
        let body = [&health.to_be_bytes()[..], &[20], &5f32.to_be_bytes()].concat();
        add(rc_data::Phase::Play, packet(ids.set_health, |w| w.extend(body)));
    }
    let mut out = Vec::new();
    write_fields(&record, |line| line == 5, &data, &mut out).expect("fields");
    let text = String::from_utf8(out).expect("text");
    assert!(text.lines().all(|l| l.starts_with("5\t")), "{text}");
    assert!(text.contains("\t8.5\n") && !text.contains("7.5"), "{text}");
    assert!(write_fields("1 n Walker < play set_health 5", |_| false, &data, &mut Vec::new()).is_err());
}
