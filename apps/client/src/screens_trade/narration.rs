//! What the narrator reads of the trades (`docs/specs/narrator.md` § 7).

use super::{ItemStack, Offer, Rules, Trade, adjusted_a, offer_list, out_of_stock};
use crate::narrator::Reader;
use crate::slot_narration::{self, Around, Group};
use crate::widgets::tr;

/// An offer in words: its costs, its result, and whether it is sold out; `words`: a stack's own.
pub(super) fn offer_words(
    o: &Offer,
    rules: &dyn Rules,
    lang: &rc_text::Lang,
    words: &dyn Fn(&ItemStack) -> String,
) -> String {
    let told = |s: &ItemStack| tr(lang, "narration.count_and_item", &[s.count.to_string(), words(s)]);
    let cost = told(&adjusted_a(o, rules));
    let result = o.result.as_ref().map_or_else(String::new, told);
    let offer = match &o.cost_b {
        None => tr(lang, "narration.trade_offer.one_cost", &[cost, result]),
        Some(b) => tr(lang, "narration.trade_offer.two_costs", &[cost, told(b), result]),
    };
    if out_of_stock(o) { tr(lang, "narration.trade_offer.out_of_stock", &[offer]) } else { offer }
}

/// The list of the offers, each told in words, tooltips of its stacks included.
pub(crate) fn told_offers(
    t: &Trade,
    corner: (i32, i32),
    rules: &dyn Rules,
    around: &Around<'_>,
    out: &Reader<'_>,
) -> Group {
    let words = |s: &ItemStack| {
        let lines = [(around.name_of)(s), (around.tooltip_of)(s).replace('\n', " ")];
        lines.join(" ").trim_end().to_owned()
    };
    // An offer is read without the word "button".
    let read = |i: usize| (offer_words(&t.offers[i], rules, out.lang, &words), None);
    let list = offer_list(t, corner).node(super::BEFORE_INPUT_TAB, &t.scroll);
    slot_narration::of_buttons(&list, (t.offers.len(), 1, "trade"), around, out, &read)
}
