//! What a transfer and a return to the configuration keep of the server left.

use super::*;

/// A transfer goes on under the entry of the server left, however many follow one another: only the
/// address on the network changes. The old code made an entry of the transfer address, and the icon,
/// the quick play log and the server's packs were those of a server never added to the list.
#[test]
fn a_transfer_keeps_the_entry_of_the_server_left() {
    let left = ("Survival".to_owned(), "play.example.com".to_owned());
    let mut server = left.clone();
    for address in ["lobby.example.com:25566", "mini.example.com"] {
        let transfer = Transfer { address: address.into(), properties: Vec::new(), cookies: Default::default() };
        let entry = transfer_entry(Some(&server), &transfer);
        assert_eq!(network_address(&entry, Some(&transfer)), address);
        server = (entry.name, entry.ip);
        assert_eq!(server, left);
    }
    let entry = ServerEntry::new(&left.0, &left.1);
    assert_eq!(network_address(&entry, None), "play.example.com");
}

/// Return to the configuration (`Event::Reconfiguring`): the players, the header and the footer of
/// the old server do not show on the next one, nor its latency on the F3 graph.
#[test]
fn a_new_configuration_forgets_the_old_server() {
    let mut players = crate::players::PlayerList::default();
    players.map.insert(7, Default::default());
    let text = |s: &str| Some(rc_proto::nbt::Nbt::String(s.into()));
    let mut tab_list = crate::tablist::TabList::default();
    (tab_list.header, tab_list.footer) = (text("Lobby"), text("Vote!"));
    let mut logs = crate::debug_charts::ChartLogs { bytes_prev: Some(1), subscribed: true, ..Default::default() };
    let (mut skins, _) = crate::skins::Skins::recorded();
    forget_server(&mut players, &mut tab_list, &mut skins, &mut logs, &mut Default::default());
    assert!(players.map.is_empty());
    assert_eq!((tab_list.header, tab_list.footer), (None, None));
    assert_eq!((logs.bytes_prev, logs.subscribed), (None, false));
}

/// List holding one player, whose profile carries an appearance.
fn list_with(uuid: u128) -> crate::players::PlayerList {
    let textures =
        rc_packets::players::Property { name: "textures".into(), value: "same skin".into(), signature: None };
    let mut players = crate::players::PlayerList::default();
    players.map.insert(uuid, crate::players::PlayerEntry { properties: vec![textures], ..Default::default() });
    players
}

/// A proxy changes server, and the next one lists the same player with the same appearance: it is
/// requested again, the list having lost the face. Without that, everyone already seen, the local
/// player included, kept the default head in the player list.
#[test]
fn the_faces_come_back_after_a_new_configuration() {
    let (mut skins, mut requested) = crate::skins::Skins::recorded();
    let mut players = list_with(7);
    skins.update(&players, 1);
    skins.update(&players, 1);
    assert_eq!(requested(), [7], "one request while the list keeps the face");
    let (mut tab_list, mut logs) = Default::default();
    forget_server(&mut players, &mut tab_list, &mut skins, &mut logs, &mut Default::default());
    skins.update(&list_with(7), 1);
    assert_eq!(requested(), [7]);
}

/// Same for a player who leaves the server and comes back; the others are not requested again.
#[test]
fn the_face_of_a_returning_player_comes_back() {
    let (mut skins, mut requested) = crate::skins::Skins::recorded();
    for uuid in [7, 8] {
        skins.update(&list_with(uuid), 1);
    }
    assert_eq!(requested(), [7, 8]);
    skins.forget_departed(&[7]);
    for uuid in [7, 8] {
        skins.update(&list_with(uuid), 1);
    }
    assert_eq!(requested(), [7]);
}
