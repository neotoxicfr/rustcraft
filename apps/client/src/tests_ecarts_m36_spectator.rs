//! Teams of the spectator menu: their order, and who is left out of an opened team. Each test fails on
//! the code before it.

use super::*;
use rc_proto_v777::scores::ScoreEvent;

fn scene(teams: &[(&str, &[&str])]) -> (PlayerList, Scoreboard) {
    let (mut players, mut scores) = (PlayerList::default(), Scoreboard::default());
    for (name, members) in teams {
        for m in *members {
            let entry = crate::players::PlayerEntry { name: (*m).into(), ..Default::default() };
            players.map.insert(players.map.len() as u128 + 1, entry);
        }
        let members = members.iter().map(|m| (*m).to_owned()).collect();
        scores.apply(ScoreEvent::Team { name: (*name).into(), mode: 0, params: None, members });
    }
    (players, scores)
}

/// The teams come in the order of the game's table (hash of the name), not in alphabetical order.
#[test]
fn teams_are_listed_in_table_order() {
    let names = ["alpha", "beta", "gamma", "delta", "red", "blue"];
    let teams: Vec<(&str, &[&str])> = names.iter().map(|n| (*n, std::slice::from_ref(n))).collect();
    let (players, mut scores) = scene(&teams);
    let mut table = rc_sim::commands::hash_order::HashOrder::new(16, 0.75);
    names.iter().for_each(|n| table.insert(n));
    let listed = |scores: &Scoreboard| {
        let items = team_items(&players, scores);
        items.iter().map(|t| t.players[0].name.clone()).collect::<Vec<_>>()
    };
    let expected: Vec<&str> = table.iter_stream().collect();
    assert!(!expected.is_sorted(), "names chosen to tell both orders apart");
    assert_eq!(listed(&scores), expected);
    scores.apply(ScoreEvent::Team { name: "red".into(), mode: 1, params: None, members: Vec::new() });
    table.remove("red");
    assert_eq!(listed(&scores), table.iter_stream().collect::<Vec<_>>(), "team removed");
}

/// A team opened from the menu leaves out the members who became spectators since.
#[test]
fn opened_team_leaves_out_new_spectators() {
    let (mut players, scores) = scene(&[("team", &["ann", "ben", "cal"])]);
    let teams = team_items(&players, &scores);
    let mut ui = SpectatorUi { menu: Some(Menu::new(Category::Teams(teams))), ..Default::default() };
    players.map.values_mut().find(|p| p.name == "ben").expect("ben").game_mode = 3;
    assert_eq!(ui.hotbar_key(0, &players, &scores), Action::None, "selected");
    assert_eq!(ui.hotbar_key(0, &players, &scores), Action::None, "opened");
    let Category::Players(shown) = &ui.menu.as_ref().expect("menu").category else { panic!("not opened") };
    let names: Vec<&str> = shown.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["ann", "cal"]);
}
