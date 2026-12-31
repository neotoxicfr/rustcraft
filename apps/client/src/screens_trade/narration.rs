//! What the narrator reads of the trades (`docs/specs/narrator.md` § 7).

use super::{ItemStack, Offer, Rules, Trade, adjusted_a, offer_list, out_of_stock};
use crate::widgets::{Kind, Widget, tr};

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

/// The buttons of the offers, named by the offer.
pub(crate) fn told_buttons(
    t: &Trade,
    corner: (i32, i32),
    rules: &dyn Rules,
    lang: &rc_text::Lang,
    words: &dyn Fn(&ItemStack) -> String,
) -> Vec<Widget> {
    let list = offer_list(t, corner);
    let button = |(i, o): (usize, &Offer)| {
        let (x, y, w, h) = list.cell(&t.scroll, i);
        // An offer is read without the word "button".
        let title = Some(offer_words(o, rules, lang, words));
        Widget::new(i as u32 + 1, Kind::Button, x, y, w, h, Vec::new()).saying(|s| s.title = title)
    };
    t.offers.iter().enumerate().map(button).collect()
}
