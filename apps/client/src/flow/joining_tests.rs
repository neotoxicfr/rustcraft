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
        let transfer = Transfer { address: address.into(), cookies: Default::default() };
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
    forget_server(&mut players, &mut tab_list, &mut logs, &mut Default::default());
    assert!(players.map.is_empty());
    assert_eq!((tab_list.header, tab_list.footer), (None, None));
    assert_eq!((logs.bytes_prev, logs.subscribed), (None, false));
}
