//! The file rule of data version 4899: in a hardcore world played alone, whose player is a
//! spectator once dead, spectators generate chunks again.

use rc_datafix::SavedData;
use rc_proto::nbt::Nbt;

use super::{Operation, Upgrade, UpgradeError, Work};
use crate::mobs::mob::f64_of;
use crate::nbtio;

pub(super) const SPECTATORS: &[Operation] = &[Operation::Run(spectators_generate_chunks)];

const GAME_RULES: &str = "data/minecraft/game_rules.dat";

fn spectators_generate_chunks(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
    upgrade.progress.set_work(Work::Files);
    let Some(level) = upgrade.read_level()? else { return Ok(()) };
    let hardcore = level.get("difficulty_settings").and_then(|d| d.get("hardcore")).and_then(f64_of);
    // A world has this field once it was opened by its player, not by a server.
    if level.get("singleplayer_uuid").is_none() || hardcore.unwrap_or(0.0) == 0.0 {
        return Ok(());
    }
    let Some(mut rules) = upgrade.read_saved_data(GAME_RULES, SavedData::GameRules)? else { return Ok(()) };
    // A missing rule has its default value, which is the same.
    if let Some(rule) = nbtio::get_mut(&mut rules, "minecraft:spectators_generate_chunks") {
        *rule = Nbt::Byte(1);
    }
    upgrade.write_saved_data(GAME_RULES, rules);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::level_split::tests::{after, content};
    use super::super::tests::compound;
    use super::*;

    const VERSION: (&str, Nbt) = ("DataVersion", Nbt::Int(4899));

    fn level(played_alone: bool, hardcore: Nbt) -> Nbt {
        let mut fields = vec![VERSION, ("difficulty_settings", compound(&[("hardcore", hardcore)]))];
        if played_alone {
            fields.push(("singleplayer_uuid", Nbt::IntArray(vec![0; 4])));
        }
        compound(&fields)
    }

    fn rules(spectators: Option<i8>) -> Nbt {
        let mut fields = vec![("minecraft:pvp", Nbt::Byte(0))];
        fields.extend(spectators.map(|value| ("minecraft:spectators_generate_chunks", Nbt::Byte(value))));
        compound(&fields)
    }

    /// The file of game rules after the rule, when it held these.
    fn game_rules(tag: &str, level: Nbt, before: Option<Nbt>) -> Option<Nbt> {
        // `beside` is lost when the file is written.
        let file = before.map(|data| (GAME_RULES, compound(&[("beside", Nbt::Int(1)), ("data", data), VERSION])));
        let tree = after(tag, spectators_generate_chunks, 4899, level, file.as_slice()).unwrap();
        content(&tree, GAME_RULES)
    }

    #[test]
    fn spectators_generate_chunks_again_when_the_world_is_hardcore() {
        let written = |data: Nbt| Some(compound(&[("data", data), VERSION]));
        let hardcore = || level(true, Nbt::Byte(1));
        assert_eq!(game_rules("hardcore", hardcore(), Some(rules(Some(0)))), written(rules(Some(1))));
        // The rule is not made up, but the file is written all the same.
        assert_eq!(game_rules("hardcore", hardcore(), Some(rules(None))), written(rules(None)));
        assert_eq!(game_rules("hardcore", hardcore(), None), None);
    }

    #[test]
    fn other_worlds_keep_their_game_rules() {
        let not_hardcore = level(true, Nbt::Byte(0));
        let of_a_server = level(false, Nbt::Byte(1));
        let unreadable = level(true, Nbt::String("true".into()));
        for level in [not_hardcore, of_a_server, unreadable, compound(&[VERSION])] {
            let kept = compound(&[("beside", Nbt::Int(1)), ("data", rules(Some(0))), VERSION]);
            assert_eq!(game_rules("not-hardcore", level, Some(rules(Some(0)))), Some(kept));
        }
    }
}
