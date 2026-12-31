//! Trading screen (`docs/specs/special-screens.md` § 1): offers, adjusted price, prediction
//! of the result, payment filling and `select_trade`, experience bar, scrolling.

use rc_packets::item::ItemStack;
use rc_packets::special::{MerchantOffers, Offer};
use rc_text::StyledChar;

use crate::inventory::Container;
use crate::kept_text::Kept;
use crate::menu::{Kind, Menu, Rules};
use crate::menu_special::Sp;
use crate::scroll_list::{List, Scroll};
use crate::slot_focus::{BEFORE_INPUT_TAB, Node};
use crate::special::{Ctx, TITLE_COLOR, inside};

mod narration;

pub(crate) use narration::told_buttons;

/// Experience thresholds of the merchant levels.
const XP_LEVELS: [i32; 5] = [0, 10, 70, 150, 250];

#[derive(Default)]
pub struct Trade {
    pub offers: Vec<Offer>,
    pub level: i32,
    pub xp: i32,
    pub show_progress: bool,
    pub can_restock: bool,
    /// Offer chosen on screen (and menu selection index).
    pub selected: usize,
    /// An offer has been chosen since the screen opened: the repeat key takes it again.
    chosen: bool,
    scroll: Scroll,
    /// Experience of the predicted offer.
    pub future_xp: i32,
    /// Payment slots at the last computation.
    last: (Option<ItemStack>, Option<ItemStack>),
    /// Title as drawn and its width, kept until other offers arrive (they carry the level).
    title: std::cell::RefCell<Kept<(Vec<StyledChar>, i32)>>,
}

impl Trade {
    pub fn set_offers(&mut self, o: MerchantOffers) {
        self.offers = o.offers;
        self.level = o.level;
        self.xp = o.xp;
        self.show_progress = o.show_progress;
        self.can_restock = o.can_restock;
        self.title.get_mut().forget();
        if self.selected >= self.offers.len() {
            self.selected = 0;
        }
        let list = offer_list(self, (0, 0));
        list.refresh(&mut self.scroll);
    }
}

fn out_of_stock(o: &Offer) -> bool {
    o.uses >= o.max_uses
}

/// Adjusted price A (§ 1.1). Base times demand is a product of integers that wraps around, like the
/// sum: only an offer written by a command or a server gets there.
pub fn adjusted_a(o: &Offer, rules: &dyn Rules) -> ItemStack {
    let b = o.cost_a.count;
    let d = ((b.wrapping_mul(o.demand) as f32 * o.price_multiplier).floor() as i32).max(0);
    let max = rules.max_stack(&o.cost_a);
    ItemStack { count: b.wrapping_add(d).wrapping_add(o.special_diff).clamp(1, max.max(1)), ..o.cost_a.clone() }
}

/// The stack carries the cost item and its required components.
fn matches_cost(cost: &ItemStack, s: &ItemStack) -> bool {
    s.item == cost.item && cost.added.iter().all(|c| s.added.iter().any(|a| a.0 == c.0 && a.1 == c.1))
}

fn satisfied(o: &Offer, a: &ItemStack, b: Option<&ItemStack>, rules: &dyn Rules) -> bool {
    if !matches_cost(&o.cost_a, a) || a.count < adjusted_a(o, rules).count {
        return false;
    }
    match (&o.cost_b, b) {
        (None, None) => true,
        (None, Some(_)) | (Some(_), None) => false,
        (Some(c), Some(b)) => matches_cost(c, b) && b.count >= c.count,
    }
}

/// Offers matched by the payment slots (§ 1.2): (active offer, offer whose result is shown). A
/// sold-out first match stays the active offer, without a result, when the swapped attempt finds
/// no offer still in stock.
fn lookup(
    t: &Trade,
    s0: Option<&ItemStack>,
    s1: Option<&ItemStack>,
    rules: &dyn Rules,
) -> (Option<usize>, Option<usize>) {
    let (a, b) = if s0.is_none() { (s1, None) } else { (s0, s1) };
    let Some(a) = a else { return (None, None) };
    let n = t.offers.len();
    let find = |a: &ItemStack, b: Option<&ItemStack>| -> Option<usize> {
        let h = t.selected;
        if h > 0 && h < n {
            return satisfied(&t.offers[h], a, b, rules).then_some(h);
        }
        (0..n).find(|&i| satisfied(&t.offers[i], a, b, rules))
    };
    let first = find(a, b);
    if first.is_some_and(|i| !out_of_stock(&t.offers[i])) {
        return (first, first);
    }
    match b.and_then(|b| find(b, Some(a))) {
        Some(j) if !out_of_stock(&t.offers[j]) => (Some(j), Some(j)),
        _ => (first, None),
    }
}

/// Predicted result (§ 1.2): offer found and not sold out.
pub fn predict(t: &Trade, s0: Option<&ItemStack>, s1: Option<&ItemStack>, rules: &dyn Rules) -> Option<usize> {
    lookup(t, s0, s1, rules).1
}

/// The result slot can be taken: the active offer is paid by the payment slots in either order
/// (none without an active offer, offers not received included).
pub(crate) fn payable(t: &Trade, slots: &[Option<ItemStack>], rules: &dyn Rules) -> bool {
    let (s0, s1) = (slots[0].as_ref(), slots[1].as_ref());
    let Some(i) = lookup(t, s0, s1, rules).0 else { return false };
    let o = &t.offers[i];
    s0.is_some_and(|a| satisfied(o, a, s1, rules)) || s1.is_some_and(|b| satisfied(o, b, s0, rules))
}

/// Result slot and predicted experience recomputed from the payment slots. With payment but no
/// offer received yet, the result slot is left as it is.
fn refresh(t: &mut Trade, slots: &mut [Option<ItemStack>], rules: &dyn Rules) {
    t.last = (slots[0].clone(), slots[1].clone());
    if (slots[0].is_some() || slots[1].is_some()) && t.offers.is_empty() {
        return;
    }
    match predict(t, slots[0].as_ref(), slots[1].as_ref(), rules) {
        Some(i) => {
            slots[2] = t.offers[i].result.clone();
            t.future_xp = t.offers[i].xp;
        }
        None => {
            slots[2] = None;
            t.future_xp = 0;
        }
    }
}

/// Result just taken out of slot 2 (§ 1.4): the active offer consumes its payment (in either slot
/// order) and counts one use, the merchant's experience grows by the offer's in any case, then the
/// result is predicted again from what is left. Without this the client never sees an offer sell
/// out before the screen is reopened (the server does not resend the offers after a trade).
pub(crate) fn take(t: &mut Trade, slots: &mut [Option<ItemStack>], rules: &dyn Rules) {
    if let (Some(i), _) = lookup(t, slots[0].as_ref(), slots[1].as_ref(), rules) {
        let o = &mut t.offers[i];
        if pay(o, slots, 0, 1, rules) || pay(o, slots, 1, 0, rules) {
            o.uses = o.uses.wrapping_add(1);
        }
        t.xp = t.xp.wrapping_add(o.xp);
    }
    refresh(t, slots, rules);
}

/// Payment of `o` with slot `a` as first cost and slot `b` as second; nothing taken when unmet.
fn pay(o: &Offer, slots: &mut [Option<ItemStack>], a: usize, b: usize, rules: &dyn Rules) -> bool {
    let Some(sa) = &slots[a] else { return false };
    if !satisfied(o, sa, slots[b].as_ref(), rules) {
        return false;
    }
    let shrink = |s: &mut Option<ItemStack>, n: i32| {
        if let Some(st) = s {
            st.count -= n;
            if st.count <= 0 {
                *s = None;
            }
        }
    };
    shrink(&mut slots[a], adjusted_a(o, rules).count);
    if let Some(c) = &o.cost_b {
        shrink(&mut slots[b], c.count);
    }
    true
}

/// Payment slots put back into the inventory, one after the other: only a slot nothing could leave
/// stops it, a partly emptied one keeps the rest. True if both are empty at the end.
fn put_payment_back(m: &mut Menu<'_>) -> bool {
    let end = m.slots.len();
    for s in 0..2 {
        if let Some(mut st) = m.slots[s].clone() {
            if !m.move_to(&mut st, 3, end, true) {
                break;
            }
            m.slots[s] = (st.count > 0).then_some(st);
        }
    }
    m.slots[0].is_none() && m.slots[1].is_none()
}

/// Buttons of the offers, for the image's corner.
fn offer_list(t: &Trade, (gx, gy): (i32, i32)) -> List {
    let area = (gx + 5, gy + 18, 88, 139);
    List { area, gap: 1, handle: (6, 27), columns: 1, cell: (88, 20), count: t.offers.len() }
}

/// Mouse over the arrow of a sold-out offer, one pixel wider than the arrow on each side.
fn over_sold_out_arrow(gx: i32, gy: i32, m: (f32, f32)) -> bool {
    inside(Some(m), gx + 185, gy + 34, 24, 23)
}

/// Payment slots other than at the last computation.
fn payment_changed(t: &Trade, slots: &[Option<ItemStack>]) -> bool {
    slots.len() >= 2 && (&slots[0], &slots[1]) != (&t.last.0, &t.last.1)
}

/// Title of the window, with the merchant's level when the progress is shown.
fn title_component(t: &Trade, title: Option<&rc_text::Component>) -> rc_text::Component {
    let title = title.cloned().unwrap_or_else(|| rc_text::Component::text(""));
    if !((1..=5).contains(&t.level) && t.show_progress) {
        return title;
    }
    rc_text::Component::translate(
        "merchant.title",
        vec![
            rc_text::Arg::Component(title),
            rc_text::Arg::Component(rc_text::Component::translate(format!("merchant.level.{}", t.level), vec![])),
        ],
    )
}

/// What the keyboard reaches besides the slots.
pub(crate) fn nodes(t: &Trade, corner: (i32, i32)) -> Vec<Node> {
    vec![offer_list(t, corner).node(BEFORE_INPUT_TAB, &t.scroll)]
}

/// Background, titles, offer buttons, list, scrolling, experience bar.
pub fn draw_back(cx: &mut Ctx<'_, '_>, c: &Container) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let t = &c.extra.trade;
    let mouse = cx.mouse;
    let g = &mut *cx.gui;
    g.sprite_region("container_bg/villager", 512.0, 256.0, 0.0, 0.0, f(gx), f(gy), 276.0, 166.0);
    // Chosen offer sold out.
    if let Some(o) = t.offers.get(t.selected)
        && out_of_stock(o)
    {
        g.sprite("container/villager/out_of_stock", f(gx + 182), f(gy + 35), 28.0, 21.0, 0xffff_ffff);
    }
    // Experience bar.
    if t.show_progress && (1..5).contains(&t.level) {
        g.sprite("container/villager/experience_bar_background", f(gx + 136), f(gy + 16), 102.0, 5.0, 0xffff_ffff);
        let lv = t.level as usize;
        let (min, max) = (XP_LEVELS[lv - 1], XP_LEVELS[lv]);
        let m = 102.0 / (max - min) as f32;
        let mut w = 0;
        if t.xp >= min {
            w = ((m * (t.xp - min) as f32).floor() as i32).min(102);
            if w > 0 {
                let s = "container/villager/experience_bar_current";
                g.sprite_region(s, 102.0, 5.0, 0.0, 0.0, f(gx + 136), f(gy + 16), f(w), 5.0);
            }
        }
        if t.future_xp > 0 {
            let wf = ((t.future_xp as f32 * m).floor() as i32).min(102 - w);
            if wf > 0 {
                let s = "container/villager/experience_bar_result";
                g.sprite_region(s, 102.0, 5.0, f(w), 0.0, f(gx + 136 + w), f(gy + 16), f(wf), 5.0);
            }
        }
    }
    // Titles.
    let mut kept = t.title.borrow_mut();
    let (title, tw) = kept.get(g, g.keeps_translated_texts(), |g| {
        let title = crate::special::chars(g, &title_component(t, c.title.as_ref()));
        let width = rc_text::width(g, &title);
        (title, width)
    });
    g.text(cx.queue, title, f(gx + 187 - tw / 2), f(gy + 6), TITLE_COLOR, false, 0);
    let trades = g.translated("merchant.trades");
    let ttw = rc_text::width(g, &trades);
    g.text(cx.queue, &trades, f(gx + 53 - ttw / 2), f(gy + 6), TITLE_COLOR, false, 0);
    let inv = g.translated("container.inventory");
    g.text(cx.queue, &inv, f(gx + 107), f(gy + 72), TITLE_COLOR, false, 0);
    // Offer buttons, cut at the edges of their area.
    let list = offer_list(t, (gx, gy));
    let sprites = ["container/villager/scroller", "container/villager/scroller_disabled"];
    list.draw_bar(g, sprites, &t.scroll, mouse);
    let over = list.hit(&t.scroll, mouse);
    crate::widgets::button_cursor(over.is_some(), true);
    g.set_clip(Some(list.clip()));
    for i in list.shown(&t.scroll) {
        let (bx, by, w, h) = list.cell(&t.scroll, i);
        let s = if over == Some(i) { "widget/button_highlighted" } else { "widget/button" };
        g.sprite(s, f(bx), f(by), f(w), f(h), 0xffff_ffff);
    }
    let rules = crate::screens::ItemRules { infos: cx.it.infos, names: cx.it.names, ids: cx.it.ids, data: cx.it.data };
    for i in list.shown(&t.scroll) {
        let o = &t.offers[i];
        let y = list.cell(&t.scroll, i).1 + 1;
        let adj = adjusted_a(o, &rules);
        crate::special::fake_item(cx.gui, cx.it, &adj, f(gx + 10), f(y));
        if adj.count == o.cost_a.count {
            crate::special::decorations(cx.gui, cx.queue, cx.it, &adj, f(gx + 10), f(y), false);
        } else {
            crate::special::decorations(cx.gui, cx.queue, cx.it, &o.cost_a, f(gx + 10), f(y), true);
            crate::special::decorations(cx.gui, cx.queue, cx.it, &adj, f(gx + 24), f(y), true);
            cx.gui.next_layer();
            let s = "container/villager/discount_strikethrough";
            cx.gui.sprite(s, f(gx + 17), f(y + 12), 9.0, 2.0, 0xffff_ffff);
        }
        if let Some(b) = &o.cost_b {
            crate::special::fake_stack(cx.gui, cx.queue, cx.it, b, gx + 40, y);
        }
        let arrow = if out_of_stock(o) {
            "container/villager/trade_arrow_out_of_stock"
        } else {
            "container/villager/trade_arrow"
        };
        cx.gui.sprite(arrow, f(gx + 60), f(y + 3), 10.0, 9.0, 0xffff_ffff);
        if let Some(r) = &o.result {
            crate::special::fake_stack(cx.gui, cx.queue, cx.it, r, gx + 73, y);
        }
    }
    cx.gui.set_clip(None);
    cx.gui.next_layer();
}

/// Tooltips of the offer buttons and of the sold-out offer, shown even with an item in hand.
pub fn draw_front(cx: &mut Ctx<'_, '_>, c: &Container) {
    let Some(m) = cx.mouse else { return };
    let (gx, gy) = (cx.gx, cx.gy);
    let t = &c.extra.trade;
    let rules = crate::screens::ItemRules { infos: cx.it.infos, names: cx.it.names, ids: cx.it.ids, data: cx.it.data };
    let list = offer_list(t, (gx, gy));
    if let Some(i) = list.hit(&t.scroll, Some(m)) {
        let (o, r @ (bx, ..)) = (&t.offers[i], list.cell(&t.scroll, i));
        // The keyboard is on the whole button: its offer in words.
        if crate::input_mode::focus_rect().is_some() {
            let words = |s: &ItemStack| {
                let advanced = crate::screens::advanced();
                let lines =
                    crate::tooltips::shared_cache::item_tooltip(s, cx.it, cx.enchantments, cx.gui, advanced, false).lines;
                let plain = |l: &Vec<StyledChar>| l.iter().map(|c| c.c).collect::<String>();
                lines.iter().map(plain).collect::<Vec<_>>().join(" ")
            };
            let line = narration::offer_words(o, &rules, &cx.gui.lang, &words);
            let line = rc_text::styled_chars(&rc_text::flatten(&rc_text::Component::text(line), &cx.gui.lang));
            return crate::widgets::draw_tooltip(cx.gui, cx.queue, &[line], r, Some(m));
        }
        let x = m.0.floor();
        let st = if x < (bx + 20) as f32 {
            Some(adjusted_a(o, &rules))
        } else if x > (bx + 30) as f32 && x < (bx + 50) as f32 {
            o.cost_b.clone()
        } else if x > (bx + 65) as f32 {
            o.result.clone()
        } else {
            None
        };
        if let Some(st) = st {
            crate::special::item_tooltip(cx.gui, cx.queue, cx.it, cx.enchantments, &st, m);
        }
        return;
    }
    if t.can_restock && t.offers.get(t.selected).is_some_and(out_of_stock) && over_sold_out_arrow(gx, gy, m) {
        // A single line, never cut (plain text, no component tooltip with width).
        let line = crate::special::tr(cx.gui, "merchant.deprecated");
        crate::special::text_tooltip(cx.gui, cx.queue, &[line], m);
    }
}

/// Press of the mouse button `b` at `m` on the trading screen whose corner is `corner`: the offer
/// button under the left one. A press on the bar holds it.
fn press_at(t: &mut Trade, corner: (i32, i32), m: (f32, f32), b: u8) -> Option<usize> {
    let list = offer_list(t, corner);
    if b != 0 || list.grab(&mut t.scroll, m) { None } else { list.hit(&t.scroll, Some(m)) }
}

impl crate::App {
    fn trade_origin(&self) -> Option<(i32, i32)> {
        let r = self.renderer.as_ref()?;
        Some(((r.gui.width as i32 - 276) / 2, (r.gui.height as i32 - 166) / 2))
    }

    /// Recompute of the predicted result from the payment slots.
    pub(crate) fn trade_predict(&mut self) {
        let rules = crate::screens::ItemRules {
            infos: &self.data.items,
            names: &self.item_names,
            ids: &self.component_ids,
            data: &self.data,
        };
        let Some(c) = &mut self.inventory.container else { return };
        if c.kind != Kind::Special(Sp::Merchant) || c.slots.len() < 3 {
            return;
        }
        refresh(&mut c.extra.trade, &mut c.slots, &rules);
    }

    pub(crate) fn trade_tick(&mut self) {
        let changed = self.inventory.container.as_ref().is_some_and(|c| payment_changed(&c.extra.trade, &c.slots));
        if changed {
            self.trade_predict();
        }
    }

    pub(crate) fn trade_press(&mut self, m: (f32, f32), b: u8) -> bool {
        let (Some(corner), Some(c)) = (self.trade_origin(), &mut self.inventory.container) else { return false };
        let offer = press_at(&mut c.extra.trade, corner, m, b);
        if let Some(i) = offer {
            self.trade_activate(i);
        }
        offer.is_some()
    }

    /// Offer `i` is chosen by its button, clicked or activated by the keyboard.
    pub(crate) fn trade_activate(&mut self, i: usize) {
        self.play_ui(crate::widgets::CLICK_SOUND, 1.0);
        self.trade_select(i);
    }

    /// The repeat key takes the last chosen offer again: false if there is none.
    pub(crate) fn trade_repeat(&mut self) -> bool {
        let Some(c) = &self.inventory.container else { return false };
        let t = &c.extra.trade;
        let again = (c.kind == Kind::Special(Sp::Merchant) && t.chosen).then_some(t.selected);
        if let Some(i) = again {
            self.trade_activate(i);
        }
        again.is_some()
    }

    /// The keyboard goes to the button of offer `i`: the list shows it.
    pub(crate) fn trade_reveal(&mut self, i: usize) {
        if let (Some(corner), Some(c)) = (self.trade_origin(), &mut self.inventory.container) {
            let t = &mut c.extra.trade;
            offer_list(t, corner).reveal(&mut t.scroll, i);
        }
    }

    /// Choice of an offer: selection, predicted payment filling, `select_trade` (§ 1.3).
    fn trade_select(&mut self, index: usize) {
        let creative = self.env.game_mode == 1;
        let rules = crate::screens::ItemRules {
            infos: &self.data.items,
            names: &self.item_names,
            ids: &self.component_ids,
            data: &self.data,
        };
        let Some(c) = &mut self.inventory.container else { return };
        (c.extra.trade.selected, c.extra.trade.chosen) = (index, true);
        let offer = c.extra.trade.offers.get(index).cloned();
        let n = c.slots.len();
        let mut carried = None;
        let mut m = Menu { kind: c.kind, slots: &mut c.slots, carried: &mut carried, rules: &rules, creative, trade: None, disabled: 0 };
        if put_payment_back(&mut m)
            && let Some(o) = &offer
        {
            let a = adjusted_a(o, &rules);
            for (target, cost) in [(0usize, Some(a)), (1, o.cost_b.clone())] {
                let Some(cost) = cost else { continue };
                for j in 3..n {
                    let Some(s) = m.slots[j].clone() else { continue };
                    if !matches_cost(&cost, &s) {
                        continue;
                    }
                    if let Some(cur) = &m.slots[target]
                        && !crate::menu::same(cur, &s)
                    {
                        continue;
                    }
                    let have = m.slots[target].as_ref().map_or(0, |x| x.count);
                    let room = rules.max_stack(&s) - have;
                    if room <= 0 {
                        break;
                    }
                    let take = room.min(s.count);
                    m.slots[target] = Some(ItemStack { count: have + take, ..s.clone() });
                    m.slots[j] = (s.count > take).then(|| ItemStack { count: s.count - take, ..s });
                }
            }
        }
        self.inventory.sync_from_container();
        self.trade_predict();
        let link = &self.session.link;
        let _ = link.send_raw(link.ids.select_trade, |w| rc_packets::special::write_select_trade(w, index as i32));
    }

    /// Any button coming up lets the scrollbar go; the release then reaches the slots.
    pub(crate) fn trade_release(&mut self) -> bool {
        if let Some(c) = &mut self.inventory.container {
            c.extra.trade.scroll.release();
        }
        false
    }

    pub(crate) fn trade_motion(&mut self, m: (f32, f32)) {
        if let (Some(corner), Some(c)) = (self.trade_origin(), &mut self.inventory.container) {
            let t = &mut c.extra.trade;
            offer_list(t, corner).drag(&mut t.scroll, m);
        }
    }

    pub(crate) fn trade_wheel(&mut self, m: (f32, f32), dy: f64) -> bool {
        let (Some(corner), Some(c)) = (self.trade_origin(), &mut self.inventory.container) else { return false };
        let t = &mut c.extra.trade;
        offer_list(t, corner).wheel(&mut t.scroll, m, dy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct R;
    impl Rules for R {
        fn max_stack(&self, _: &ItemStack) -> i32 {
            64
        }
        fn equip_slot(&self, _: &ItemStack) -> u8 {
            0
        }
        fn is_fuel(&self, _: &ItemStack) -> bool {
            false
        }
        fn smeltable(&self, _: &ItemStack) -> bool {
            false
        }
        fn is_potion(&self, _: &ItemStack) -> bool {
            false
        }
        fn brew_fuel(&self, _: &ItemStack) -> bool {
            false
        }
        fn brew_ingredient(&self, _: &ItemStack) -> bool {
            false
        }
    }

    fn st(item: i32, count: i32) -> ItemStack {
        ItemStack { item, count, added: vec![], removed: vec![] }
    }

    /// The payment is compared with the one of the last computation, both slots, components
    /// included; a menu whose slots have not arrived yet never counts as changed.
    #[test]
    fn payment_change_is_seen_on_both_slots() {
        let mut t = Trade::default();
        let mut slots = vec![None; 39];
        assert!(!payment_changed(&t, &slots) && !payment_changed(&t, &slots[..1]));
        slots[0] = Some(ItemStack { added: vec![(1, vec![1].into())], ..st(1, 3) });
        assert!(payment_changed(&t, &slots));
        refresh(&mut t, &mut slots, &R);
        assert!(!payment_changed(&t, &slots));
        slots[0].as_mut().unwrap().added[0].1 = vec![2].into();
        assert!(payment_changed(&t, &slots), "another component value");
        refresh(&mut t, &mut slots, &R);
        slots[1] = Some(st(2, 1));
        assert!(payment_changed(&t, &slots), "second slot");
        slots[1] = None;
        slots[2] = Some(st(2, 1));
        assert!(!payment_changed(&t, &slots), "the result is not a payment");
    }

    fn offer(a: ItemStack, b: Option<ItemStack>, out: i32) -> Offer {
        Offer {
            cost_a: a,
            result: Some(st(out, 1)),
            cost_b: b,
            out_of_stock: false,
            uses: 0,
            max_uses: 12,
            xp: 5,
            special_diff: 0,
            price_multiplier: 0.05,
            demand: 0,
        }
    }

    #[test]
    fn adjusted_price_demand_and_discount() {
        let mut o = offer(st(1, 5), None, 9);
        o.demand = 10;
        assert_eq!(adjusted_a(&o, &R).count, 7);
        o.demand = -4;
        o.special_diff = -6;
        assert_eq!(adjusted_a(&o, &R).count, 1, "clamped to 1");
    }

    /// Price of an offer written by a command: base times demand is a product of 32-bit integers that
    /// wraps around (64 × 50,000,000 becomes a negative number), so only the discount is left.
    #[test]
    fn adjusted_price_wraps_around_like_the_integers_of_the_game() {
        let mut o = offer(st(1, 64), None, 9);
        o.demand = 50_000_000;
        o.special_diff = -20;
        assert_eq!(adjusted_a(&o, &R).count, 44);
    }

    /// Click on an offer with a nearly full inventory: 4 of the 64 paying items fit, the slot keeps
    /// 60, and the second slot is emptied all the same. Only a slot nothing leaves stops the rest.
    #[test]
    fn payment_goes_back_as_far_as_it_fits() {
        let mut slots = vec![Some(st(7, 64)); 39];
        (slots[0], slots[1], slots[2]) = (Some(st(1, 64)), Some(st(2, 1)), None);
        (slots[10], slots[20]) = (Some(st(1, 60)), Some(st(2, 10)));
        let put_back = |slots: &mut Vec<Option<ItemStack>>| {
            let (mut carried, kind) = (None, Kind::Special(Sp::Merchant));
            put_payment_back(&mut Menu {
                kind,
                slots,
                carried: &mut carried,
                rules: &R,
                creative: false,
                trade: None,
                disabled: 0,
            })
        };
        assert!(!put_back(&mut slots), "something is left");
        assert_eq!((slots[0].clone(), slots[1].clone()), (Some(st(1, 60)), None));
        assert_eq!((slots[10].clone(), slots[20].clone()), (Some(st(1, 64)), Some(st(2, 11))));
        // Nothing of the first slot fits any more: the second one is not looked at.
        slots[1] = Some(st(2, 1));
        assert!(!put_back(&mut slots));
        assert_eq!((slots[0].clone(), slots[1].clone()), (Some(st(1, 60)), Some(st(2, 1))));
        slots[0] = None;
        assert!(put_back(&mut slots));
    }

    /// The sold-out arrow answers one pixel around it.
    #[test]
    fn the_sold_out_arrow_answers_around_it() {
        let over = |x, y| over_sold_out_arrow(0, 0, (x, y));
        assert!(over(185.0, 34.0) && over(208.9, 56.9));
        assert!(!over(184.9, 34.0) && !over(185.0, 33.9) && !over(209.0, 40.0) && !over(190.0, 57.0));
    }

    /// Nine offers scrolled by 30 pixels: the left button chooses the one that shows under the mouse;
    /// the bar takes the press; fewer offers bring the list and the choice back.
    #[test]
    fn the_offer_under_the_mouse_is_chosen() {
        let mut t = Trade { offers: vec![offer(st(1, 3), None, 9); 9], scroll: Scroll::at(30.0), ..Default::default() };
        let corner = (100, 50);
        let top = (110.0, 50.0 + 18.0);
        for b in [1, 2] {
            assert_eq!(press_at(&mut t, corner, top, b), None, "button {b}");
        }
        assert_eq!(press_at(&mut t, corner, top, 0), Some(1));
        assert_eq!(press_at(&mut t, corner, (110.0, 50.0 + 18.0 + 10.0), 0), Some(2));
        assert_eq!(press_at(&mut t, corner, (110.0, 50.0 + 17.0), 0), None, "above the list");
        assert_eq!(press_at(&mut t, corner, (195.0, 100.0), 0), None, "the bar");
        t.selected = 8;
        let offers = |n| MerchantOffers {
            window: 1,
            offers: vec![offer(st(1, 3), None, 9); n],
            level: 1,
            xp: 0,
            show_progress: true,
            can_restock: true,
        };
        t.set_offers(offers(9));
        assert_eq!((t.selected, t.scroll.amount()), (8, 30.0));
        t.set_offers(offers(7));
        assert_eq!((t.selected, t.scroll.amount()), (0, 1.0));
    }

    /// An offer in words: count and name of each stack, one or two costs, sold out.
    #[test]
    fn an_offer_is_told_in_words() {
        let texts = br#"{"narration.count_and_item": "%s %s", "narration.trade_offer.one_cost": "%s for %s",
            "narration.trade_offer.two_costs": "%s and %s for %s",
            "narration.trade_offer.out_of_stock": "%s, sold out"}"#;
        let lang = rc_text::Lang::load(texts, None, None);
        let name = |s: &ItemStack| format!("item{}", s.item);
        let told = |o: &Offer| narration::offer_words(o, &R, &lang, &name);
        let mut o = offer(st(1, 5), None, 9);
        assert_eq!(told(&o), "5 item1 for 1 item9");
        o.special_diff = -2;
        o.cost_b = Some(st(2, 4));
        assert_eq!(told(&o), "3 item1 and 4 item2 for 1 item9", "discounted price");
        o.uses = o.max_uses;
        assert_eq!(told(&o), "3 item1 and 4 item2 for 1 item9, sold out");
    }

    #[test]
    fn prediction_tries_swapped_inputs_and_skips_out_of_stock() {
        let mut t =
            Trade { offers: vec![offer(st(1, 3), Some(st(2, 1)), 9), offer(st(3, 1), None, 8)], ..Default::default() };
        // B in slot 0, A in slot 1: reversed attempt.
        assert_eq!(predict(&t, Some(&st(2, 1)), Some(&st(1, 4)), &R), Some(0));
        // Slot 0 empty: A = slot 1.
        assert_eq!(predict(&t, None, Some(&st(3, 1)), &R), Some(1));
        t.offers[1].uses = 12;
        assert_eq!(predict(&t, None, Some(&st(3, 1)), &R), None);
        // Insufficient quantity.
        assert_eq!(predict(&t, Some(&st(1, 2)), Some(&st(2, 1)), &R), None);
    }

    /// Click on the merchant menu (payment 0-1, result 2, inventory 3..39); returns the carried stack.
    fn click(t: &mut Trade, slots: &mut [Option<ItemStack>], slot: i16, mode: i32) -> Option<ItemStack> {
        let mut carried = None;
        let kind = Kind::Special(Sp::Merchant);
        let mut m = Menu { kind, slots, carried: &mut carried, rules: &R, creative: false, trade: Some(t), disabled: 0 };
        m.click(slot, 0, mode, &mut |_| None);
        carried
    }

    /// Taking the result counts a use, consumes the adjusted payment and raises the merchant's
    /// experience; the result comes back while the offer is in stock and disappears once sold out
    /// (the server never resends the offers after a trade).
    #[test]
    fn taking_the_result_counts_a_use_until_sold_out() {
        let mut t = Trade { offers: vec![offer(st(1, 3), None, 9)], xp: 10, ..Default::default() };
        t.offers[0].uses = 10;
        let mut slots = vec![None; 39];
        slots[0] = Some(st(1, 7));
        refresh(&mut t, &mut slots, &R);
        assert_eq!(slots[2], Some(st(9, 1)));
        assert_eq!(click(&mut t, &mut slots, 2, 0), Some(st(9, 1)));
        assert_eq!((t.offers[0].uses, t.xp), (11, 15));
        assert_eq!(slots[0], Some(st(1, 4)), "payment consumed");
        assert_eq!(slots[2], Some(st(9, 1)), "still in stock: result predicted again");
        // Shift-click: trades repeated while the result comes back, here once (12 uses = sold out).
        assert_eq!(click(&mut t, &mut slots, 2, 1), None);
        assert_eq!((t.offers[0].uses, t.xp), (12, 20));
        assert_eq!(slots[0], Some(st(1, 1)));
        assert_eq!(slots[2], None, "sold out: no result");
        assert_eq!(slots[38], Some(st(9, 1)), "result moved to the end of the inventory");
    }

    /// The result slot is taken only while the payment pays the active offer: a result left by
    /// the server with too small a payment, or before any offer arrived, stays put; Q throws the
    /// whole result of a paid offer.
    #[test]
    fn result_slot_needs_the_active_offer_paid() {
        let mut t = Trade { offers: vec![offer(st(1, 3), None, 9)], ..Default::default() };
        let mut slots = vec![None; 39];
        slots[0] = Some(st(1, 2));
        slots[2] = Some(st(9, 1));
        assert_eq!(click(&mut t, &mut slots, 2, 0), None, "payment too small");
        assert_eq!((slots[2].clone(), t.offers[0].uses), (Some(st(9, 1)), 0));
        let mut none = Trade::default();
        assert_eq!(click(&mut none, &mut slots, 2, 0), None, "no offer received");
        slots[0] = None;
        slots[1] = Some(st(1, 3));
        assert_eq!(click(&mut t, &mut slots, 2, 0), Some(st(9, 1)), "paid by slot 1 alone");
        assert_eq!((t.offers[0].uses, slots[1].clone()), (1, None));
        // A right click takes the whole result (two items), not half of it.
        t.offers[0].result = Some(st(9, 2));
        slots[1] = Some(st(1, 6));
        refresh(&mut t, &mut slots, &R);
        let mut carried = None;
        let mut m = Menu {
            kind: Kind::Special(Sp::Merchant),
            slots: &mut slots,
            carried: &mut carried,
            rules: &R,
            creative: false,
            trade: Some(&mut t),
            disabled: 0,
        };
        m.click(2, 1, 0, &mut |_| None);
        assert_eq!(carried, Some(st(9, 2)), "right click: whole result");
    }

    /// Payment placed in the swapped order (cost B in slot 0, cost A in slot 1): both consumed.
    #[test]
    fn taking_the_result_pays_in_either_slot_order() {
        let mut t = Trade { offers: vec![offer(st(1, 3), Some(st(2, 2)), 9)], ..Default::default() };
        let mut slots = vec![None; 39];
        slots[0] = Some(st(2, 2));
        slots[1] = Some(st(1, 5));
        refresh(&mut t, &mut slots, &R);
        assert_eq!(click(&mut t, &mut slots, 2, 0), Some(st(9, 1)));
        assert_eq!(t.offers[0].uses, 1);
        assert_eq!((slots[0].clone(), slots[1].clone(), slots[2].clone()), (None, Some(st(1, 2)), None));
    }
}
