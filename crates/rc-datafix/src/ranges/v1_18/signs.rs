//! Rules on signs: 3097, 3439 and 3439.1.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    // In the pass of the rule on books, which uncovers entities that may hold signs.
    fallible_rule(3097, 0, Kind::BlockEntity, drop_filtered_lines).nth(1).same_pass(),
    fallible_rule(3439, 0, Kind::BlockEntity, |sign, step| lines_to_sides(sign, step, "minecraft:sign"))
        .layouts(&[Kind::BlockEntity]),
    fallible_rule(3439, 1, Kind::BlockEntity, |sign, step| lines_to_sides(sign, step, "minecraft:hanging_sign"))
        .layouts(&[Kind::BlockEntity]),
];

const LINES: [&str; 4] = ["Text1", "Text2", "Text3", "Text4"];
const FILTERED_LINES: [&str; 4] = ["FilteredText1", "FilteredText2", "FilteredText3", "FilteredText4"];
const EMPTY_LINE: &str = r#"{"text":""}"#;

/// 3097: signs lose their filtered lines, to be filtered again. Every sign is read again.
fn drop_filtered_lines(sign: &mut Nbt, step: &Step<'_>) -> Fixed {
    if text_or(sign, "id", "") != "minecraft:sign" {
        return Ok(());
    }
    step.write_out(Kind::BlockEntity, sign, &[])?;
    for line in FILTERED_LINES {
        remove(sign, line);
    }
    step.read_again(Kind::BlockEntity, sign, &[])
}

/// 3439 and 3439.1: the four lines of a sign go to its front, with their color; its back is empty.
/// Sides the sign already had are replaced, whatever its lines. Every such sign is read again.
fn lines_to_sides(sign: &mut Nbt, step: &Step<'_>, id: &str) -> Fixed {
    if text_or(sign, "id", "") != id {
        return Ok(());
    }
    step.write_out(Kind::BlockEntity, sign, &[])?;
    let lines = LINES.map(|line| remove(sign, line).unwrap_or_else(|| text(EMPTY_LINE)));
    let filtered = FILTERED_LINES.map(|line| remove(sign, line));
    let color = remove(sign, "Color").unwrap_or_else(|| text("black"));
    let glowing = remove(sign, "GlowingText").unwrap_or(Nbt::Byte(0));
    let mut front = side(lines.to_vec(), color, glowing);
    if filtered.iter().any(Option::is_some) {
        let lines = filtered.into_iter().zip(lines).map(|(filtered, line)| filtered.unwrap_or(line));
        set(&mut front, "filtered_messages", Nbt::List(lines.collect()));
    }
    set(sign, "front_text", front);
    set(sign, "back_text", side(vec![text(EMPTY_LINE); 4], text("black"), Nbt::Byte(0)));
    set(sign, "is_waxed", Nbt::Byte(0));
    // For the rules that repair the signs the first versions with two sides wrote wrong.
    set(sign, "_filtered_correct", Nbt::Byte(1));
    step.read_again(Kind::BlockEntity, sign, &[])
}

fn side(messages: Vec<Nbt>, color: Nbt, glowing: Nbt) -> Nbt {
    compound([("messages", Nbt::List(messages)), ("color", color), ("has_glowing_text", glowing)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Context;
    use crate::chain::apply;
    use crate::tests::snbt::{nbt, sorted};

    /// Given by the game's converter: the sign and the cat inside an entity that only reads once
    /// the book is read again are not seen by the rule on signs, but they are by the one on cats.
    #[test]
    fn a_sign_uncovered_by_a_book_keeps_its_filtered_lines() {
        let book = |cat: &str| {
            nbt(&format!(
                r#"{{Inventory: [{{id: "minecraft:writable_book", tag: {{EntityTag: {{id: "minecraft:allay",
                    HandItems: [{{id: "minecraft:oak_sign",
                        tag: {{BlockEntityTag: {{id: "minecraft:sign", FilteredText1: "f"}}}}}}],
                    Passengers: [{{id: "minecraft:cat", variant: "{cat}"}}]}}}}}}]}}"#
            ))
        };
        let mut player = book("minecraft:british");
        assert_eq!(apply(Kind::Player, &mut player, 3000, 3202, &Context::default()), Ok(true));
        assert_eq!(sorted(&player), sorted(&book("minecraft:british_shorthair")));
    }
}
