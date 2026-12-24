//! Trading screen (`docs/specs/special-screens.md` § 1): offers, adjusted price, prediction
//! of the result, payment filling and `select_trade`, experience bar, scrolling.

use rc_proto_v777::item::ItemStack;
use rc_proto_v777::special::{MerchantOffers, Offer};
use rc_text::StyledChar;

use crate::inventory::Container;
use crate::kept_text::Kept;
use crate::menu::{Kind, Menu, Rules};
use crate::menu_special::Sp;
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
    pub scroll: usize,
    dragging: bool,
    /// Offer button (row 0 to 6) last clicked: it keeps the focus, whatever offer it then shows.
    focused: Option<usize>,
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
        self.scroll = self.scroll.min(self.offers.len().saturating_sub(7));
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

/// Rectangle of the offer button of row `i`.
fn offer_button(i: usize, gx: i32, gy: i32) -> (i32, i32, i32, i32) {
    (gx + 5, gy + 18 + 20 * i as i32, 88, 20)
}

/// The button of row `i` is drawn highlighted: under the mouse, or keeping the focus of a click.
fn offer_highlighted(t: &Trade, i: usize, gx: i32, gy: i32, mouse: Option<(f32, f32)>) -> bool {
    let (x, y, w, h) = offer_button(i, gx, gy);
    inside(mouse, x, y, w, h) || t.focused == Some(i)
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

/// Background, titles, offer buttons, list, scrolling, experience bar.
pub fn draw_back(cx: &mut Ctx<'_, '_>, c: &Container) {
    let (gx, gy) = (cx.gx, cx.gy);
    let f = |v: i32| v as f32;
    let t = &c.extra.trade;
    let g = &mut *cx.gui;
    g.sprite_region("container_bg/villager", 512.0, 256.0, 0.0, 0.0, f(gx), f(gy), 276.0, 166.0);
    let n = t.offers.len();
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
    // Offer buttons.
    for i in 0..7.min(n) {
        let (bx, by, w, h) = offer_button(i, gx, gy);
        crate::widgets::button_cursor(inside(cx.mouse, bx, by, w, h), true);
        let hl = offer_highlighted(t, i, gx, gy, cx.mouse);
        let s = if hl { "widget/button_highlighted" } else { "widget/button" };
        g.sprite(s, f(bx), f(by), f(w), f(h), 0xffff_ffff);
    }
    // Scrolling.
    let steps = n as i32 - 6;
    if steps > 1 {
        let rest = 139 - (27 + (steps - 1) * 139 / steps);
        let step = 1 + rest / steps + 139 / steps;
        let mut dy = (t.scroll as i32 * step).min(113);
        if t.scroll as i32 == steps - 1 {
            dy = 113;
        }
        g.sprite("container/villager/scroller", f(gx + 94), f(gy + 18 + dy), 6.0, 27.0, 0xffff_ffff);
        // Only the handle, its lower edge included; nothing over a list that does not scroll.
        crate::widgets::bar_cursor(inside(cx.mouse, gx + 94, gy + 18 + dy, 6, 28), true, t.dragging);
    } else {
        g.sprite("container/villager/scroller_disabled", f(gx + 94), f(gy + 18), 6.0, 27.0, 0xffff_ffff);
    }
    // List (over the buttons).
    let rules = crate::screens::ItemRules { infos: cx.it.infos, names: cx.it.names, ids: cx.it.ids, data: cx.it.data };
    let first = if n <= 7 { 0 } else { t.scroll };
    for (k, o) in t.offers.iter().enumerate().skip(first).take(7) {
        let y = gy + 19 + 20 * (k - first) as i32;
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
    cx.gui.next_layer();
}

/// Tooltips of the offer buttons and of the sold-out offer, shown even with an item in hand.
pub fn draw_front(cx: &mut Ctx<'_, '_>, c: &Container) {
    let Some(m) = cx.mouse else { return };
    let (gx, gy) = (cx.gx, cx.gy);
    let t = &c.extra.trade;
    let n = t.offers.len();
    let first = if n <= 7 { 0 } else { t.scroll };
    let rules = crate::screens::ItemRules { infos: cx.it.infos, names: cx.it.names, ids: cx.it.ids, data: cx.it.data };
    for i in 0..7.min(n) {
        let (bx, by, w, h) = offer_button(i, gx, gy);
        if !inside(Some(m), bx, by, w, h) {
            continue;
        }
        let Some(o) = t.offers.get(first + i) else { continue };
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

/// Press of the mouse button `b` at `m` on the trading screen whose corner is `(gx, gy)`: true if it
/// is on an offer button, which takes any button; the left one gives it the focus.
fn press_at(t: &mut Trade, (gx, gy): (i32, i32), m: (f32, f32), b: u8) -> bool {
    let n = t.offers.len();
    // Scrollbar, whatever the button: held, the list follows the mouse once it moves (not at the
    // press), and the press goes on to the slots (nothing underneath).
    t.dragging |= n > 7
        && m.0 > (gx + 94) as f32
        && m.0 < (gx + 100) as f32
        && m.1 > (gy + 18) as f32
        && m.1 <= (gy + 158) as f32;
    let over = |i: &usize| {
        let (x, y, w, h) = offer_button(*i, gx, gy);
        inside(Some(m), x, y, w, h)
    };
    let Some(i) = (0..7.min(n)).find(over) else { return false };
    if b == 0 {
        t.focused = Some(i);
    }
    true
}

/// Offer shown now by the button that has the focus; `None` without focus or once the button is
/// gone (shorter list).
fn focused_offer(t: &Trade) -> Option<usize> {
    let n = t.offers.len();
    t.focused.filter(|&i| i < n).map(|i| i + if n <= 7 { 0 } else { t.scroll })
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
        let Some(corner) = self.trade_origin() else { return false };
        let Some(c) = &mut self.inventory.container else { return false };
        let on_offer = press_at(&mut c.extra.trade, corner, m, b);
        if on_offer && b == 0 {
            self.trade_button();
        }
        on_offer
    }

    /// The offer button that has the focus is activated: by the click that gave it the focus, then by
    /// Enter or Space. False if there is none.
    pub(crate) fn trade_button(&mut self) -> bool {
        let Some(c) = &self.inventory.container else { return false };
        let Some(index) = focused_offer(&c.extra.trade) else { return false };
        self.play_ui(crate::widgets::CLICK_SOUND, 1.0);
        self.trade_select(index);
        true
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
        c.extra.trade.selected = index;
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
        let _ = link.send_raw(link.ids.select_trade, |w| rc_proto_v777::special::write_select_trade(w, index as i32));
    }

    /// Any button coming up lets the scrollbar go; the release then reaches the slots.
    pub(crate) fn trade_release(&mut self) -> bool {
        if let Some(c) = &mut self.inventory.container {
            c.extra.trade.dragging = false;
        }
        false
    }

    pub(crate) fn trade_motion(&mut self, m: (f32, f32)) {
        let Some((_, gy)) = self.trade_origin() else { return };
        let Some(c) = &mut self.inventory.container else { return };
        let t = &mut c.extra.trade;
        let n = t.offers.len();
        if !t.dragging || n <= 7 {
            return;
        }
        let s = (m.1 - (gy + 18) as f32 - 13.5) / 112.0;
        t.scroll = ((s * (n - 7) as f32 + 0.5).floor() as i32).clamp(0, (n - 7) as i32) as usize;
    }

    pub(crate) fn trade_wheel(&mut self, _m: (f32, f32), dy: f64) -> bool {
        let Some(c) = &mut self.inventory.container else { return false };
        let t = &mut c.extra.trade;
        let n = t.offers.len();
        if n <= 7 {
            return false;
        }
        t.scroll = wheel_offset(t.scroll, n, dy);
        true
    }
}

/// First offer shown after a wheel motion: the offset minus the motion, truncated toward zero
/// (a small motion upwards still moves by one, a small one downwards does nothing).
fn wheel_offset(scroll: usize, offers: usize, dy: f64) -> usize {
    ((scroll as f64 - dy) as i32).clamp(0, offers as i32 - 7) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wheel over 10 offers (3 hidden): offset minus the motion, truncated toward zero.
    #[test]
    fn merchant_wheel_truncates_the_motion() {
        assert_eq!(wheel_offset(2, 10, 1.0), 1);
        assert_eq!(wheel_offset(2, 10, 0.3), 1, "small motion up: one offer");
        assert_eq!(wheel_offset(2, 10, -0.3), 2, "small motion down: nothing");
        assert_eq!(wheel_offset(1, 10, -2.0), 3, "two notches at once");
        assert_eq!(wheel_offset(3, 10, -1.0), 3, "at the end");
        assert_eq!(wheel_offset(0, 10, 0.5), 0);
    }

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

    /// The button of the last offer clicked stays highlighted once the mouse is gone, at the same
    /// place whatever the scroll; the sold-out arrow answers one pixel around it.
    #[test]
    fn clicked_offer_keeps_the_highlight() {
        let mut t = Trade { offers: vec![offer(st(1, 3), None, 9); 9], ..Default::default() };
        let over_third = Some((10.0, 18.0 + 45.0));
        assert!(offer_highlighted(&t, 2, 0, 0, over_third));
        assert!(!offer_highlighted(&t, 1, 0, 0, over_third));
        t.focused = Some(1);
        t.scroll = 2;
        let lit: Vec<usize> = (0..7).filter(|&i| offer_highlighted(&t, i, 0, 0, None)).collect();
        assert_eq!(lit, [1]);
        let over = |x, y| over_sold_out_arrow(0, 0, (x, y));
        assert!(over(185.0, 34.0) && over(208.9, 56.9));
        assert!(!over(184.9, 34.0) && !over(185.0, 33.9) && !over(209.0, 40.0) && !over(190.0, 57.0));
    }

    /// The button clicked last is activated again by Enter or Space: it shows another offer once the
    /// list has scrolled, and none once the list is shorter. Every mouse button is taken by an offer,
    /// the left one alone gives the focus.
    #[test]
    fn the_focused_button_follows_the_offer_it_shows() {
        let mut t = Trade { offers: vec![offer(st(1, 3), None, 9); 9], ..Default::default() };
        let third = (110.0, 50.0 + 18.0 + 45.0);
        for b in [1, 2] {
            assert!(press_at(&mut t, (100, 50), third, b), "button {b} goes no further");
            assert_eq!(focused_offer(&t), None);
        }
        assert!(press_at(&mut t, (100, 50), third, 0));
        assert_eq!(focused_offer(&t), Some(2));
        t.scroll = 2;
        assert_eq!(focused_offer(&t), Some(4));
        assert!(!press_at(&mut t, (100, 50), (100.0 + 120.0, 60.0), 0), "beside the offers");
        assert_eq!(focused_offer(&t), Some(4), "the focus stays");
        t.offers.truncate(5);
        assert_eq!(focused_offer(&t), Some(2), "whole list shown: no scroll");
        t.offers.truncate(2);
        assert_eq!(focused_offer(&t), None, "button gone");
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
