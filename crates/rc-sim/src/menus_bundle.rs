//! W8c: bundle (`bundle_contents`) in menus — click on a slot with a bundle carried by the
//! cursor or placed in the slot (insertion, removal of a stack), weight in exact fractions,
//! emptying by use in hand. Rules of game 26.3, in our own words.

use rc_proto::nbt::Nbt;

use super::{Env, Menu};
use crate::items::{Items, component, remove_component, same, set_component};
use crate::player::Stack;

/// Positive exact fraction (weight of a bundle: 1 = full).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Frac {
    n: i128,
    d: i128,
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs().max(1)
}

impl Frac {
    pub(crate) const ZERO: Frac = Frac { n: 0, d: 1 };
    pub(crate) const ONE: Frac = Frac { n: 1, d: 1 };

    pub(crate) fn new(n: i128, d: i128) -> Frac {
        let g = gcd(n, d);
        Frac { n: n / g, d: d / g }
    }
    /// Reduced result, refused when its numerator or denominator leaves 32 bits: the game's
    /// fractions overflow there and its bundle weight becomes an error. Every stored weight then
    /// stays within 32 bits, so the products below cannot overflow.
    fn bounded(n: i128, d: i128) -> Option<Frac> {
        let f = Frac::new(n, d);
        (i32::try_from(f.n).is_ok() && i32::try_from(f.d).is_ok()).then_some(f)
    }
    fn add(self, o: Frac) -> Option<Frac> {
        Frac::bounded(self.n.checked_mul(o.d)?.checked_add(o.n.checked_mul(self.d)?)?, self.d.checked_mul(o.d)?)
    }
    fn sub(self, o: Frac) -> Option<Frac> {
        Frac::bounded(self.n.checked_mul(o.d)?.checked_sub(o.n.checked_mul(self.d)?)?, self.d.checked_mul(o.d)?)
    }
    fn times(self, k: i32) -> Option<Frac> {
        Frac::bounded(self.n.checked_mul(i128::from(k))?, self.d)
    }
    /// Whether a bundle of this weight still takes something.
    pub(crate) fn is_below_one(self) -> bool {
        self.n < self.d
    }
    /// Integer part of `self / o` (division of one fraction by another, then integer part).
    fn div_floor(self, o: Frac) -> i128 {
        (self.n * o.d) / (self.d * o.n)
    }
}

/// Contents of a bundle: stacks of the component (set on the stack or by default on the item).
pub(crate) fn contents(items: &Items, s: &Stack) -> Option<Vec<Stack>> {
    match component(s, "minecraft:bundle_contents") {
        Some(Nbt::List(l)) => Some(l.iter().filter_map(Stack::from_nbt).collect()),
        Some(_) => Some(Vec::new()),
        None => items.default_component(s, "minecraft:bundle_contents").map(|_| Vec::new()),
    }
}

/// The stack is a bundle (`contents` would give a list), told without decoding its contents:
/// the component on the stack, or by default on the item when the stack does not remove it.
fn is_bundle(items: &Items, s: &Stack) -> bool {
    component(s, "minecraft:bundle_contents").is_some()
        || (component(s, "!minecraft:bundle_contents").is_none()
            && !items.defaults(&s.id)["minecraft:bundle_contents"].is_null())
}

/// Weight of a unit stack: nested bundle = its weight + 1/16; occupied hive =
/// 1; otherwise 1 / maximum size. `None`: impossible weight (overflow).
pub(crate) fn weight(items: &Items, s: &Stack) -> Option<Frac> {
    if let Some(inner) = contents(items, s) {
        return contents_weight(items, &inner)?.add(Frac::new(1, 16));
    }
    if matches!(component(s, "minecraft:bees"), Some(Nbt::List(l)) if !l.is_empty()) {
        return Some(Frac::ONE);
    }
    Some(Frac::new(1, i128::from(items.max_stack(s))))
}

pub(crate) fn contents_weight<'a>(items: &Items, list: impl IntoIterator<Item = &'a Stack>) -> Option<Frac> {
    let mut w = Frac::ZERO;
    for s in list {
        w = w.add(weight(items, s)?.times(s.count)?)?;
    }
    Some(w)
}

/// The weight `w` of a bundle once `s` is out of it, whole.
pub(crate) fn weight_without(items: &Items, w: Frac, s: &Stack) -> Option<Frac> {
    w.sub(weight(items, s)?.times(s.count)?)
}

/// The weight `w` of a bundle once `s` is in it, whole; `None` when it does not take it.
pub(crate) fn weight_with(items: &Items, w: Frac, s: &Stack) -> Option<Frac> {
    let w = w.add(weight(items, s).filter(|_| fits(s))?.times(s.count)?)?;
    (w.n <= w.d).then_some(w)
}

/// The identical stacks of a bundle put together, each group where its last one was.
pub(crate) fn merge(items: &Items, list: &mut Vec<Stack>) {
    let mut at = 0;
    while at < list.len() {
        let twin = if stackable(items, &list[at]) { (at + 1..list.len()).find(|&k| same(&list[k], &list[at])) } else { None };
        match twin {
            Some(k) => {
                list[k].count += list[at].count;
                list.remove(at);
            }
            None => at += 1,
        }
    }
}

/// Can go into a bundle: everything except shulker boxes.
fn fits(s: &Stack) -> bool {
    s.count > 0 && !s.id.ends_with("shulker_box")
}

/// Stackable: size > 1 and not damaged.
fn stackable(items: &Items, s: &Stack) -> bool {
    items.max_stack(s) > 1 && items.damage(s) == 0
}

/// Editable content.
pub(crate) struct Bag {
    pub items: Vec<Stack>,
    weight: Frac,
}

impl Bag {
    /// An impossible weight gives an empty bundle.
    pub(crate) fn of(items: &Items, list: Vec<Stack>) -> Bag {
        match contents_weight(items, &list) {
            Some(weight) => Bag { items: list, weight },
            None => Bag { items: Vec::new(), weight: Frac::ZERO },
        }
    }

    fn max_to_add(&self, w: Frac) -> i32 {
        Frac::ONE.sub(self.weight).map_or(0, |left| left.div_floor(w).clamp(0, i128::from(i32::MAX)) as i32)
    }

    /// Stack `s` loses what goes in; number inserted (at the head of the list).
    pub(crate) fn try_insert(&mut self, items: &Items, s: &mut Stack) -> i32 {
        if !fits(s) {
            return 0;
        }
        let Some(w) = weight(items, s) else { return 0 };
        let n = s.count.min(self.max_to_add(w));
        if n == 0 {
            return 0;
        }
        let Some(nw) = w.times(n).and_then(|x| self.weight.add(x)) else { return 0 };
        self.weight = nw;
        let found = if stackable(items, s) { self.items.iter().position(|t| same(t, s)) } else { None };
        match found {
            Some(k) => {
                let mut merged = self.items.remove(k);
                merged.count += n;
                self.items.insert(0, merged);
            }
            None => self.items.insert(0, Stack { count: n, ..s.clone() }),
        }
        s.count -= n;
        n
    }

    /// The stack chosen with the wheel if the index is valid, otherwise the first. Nothing comes
    /// out when the new weight cannot be computed (the game's removal fails there).
    pub(crate) fn remove_one(&mut self, items: &Items, selected: i32) -> Option<Stack> {
        if self.items.is_empty() {
            return None;
        }
        let at = usize::try_from(selected).ok().filter(|&k| k < self.items.len()).unwrap_or(0);
        let s = &self.items[at];
        self.weight = weight(items, s).and_then(|w| w.times(s.count)).and_then(|w| self.weight.sub(w))?;
        Some(self.items.remove(at))
    }

    /// Component rewritten on the bundle stack (removed if it becomes the default again).
    pub(crate) fn store(&self, items: &Items, bag: &mut Stack) {
        if self.items.is_empty() && items.default_component(bag, "minecraft:bundle_contents").is_some() {
            remove_component(bag, "minecraft:bundle_contents");
        } else {
            set_component(
                bag,
                "minecraft:bundle_contents",
                Nbt::List(self.items.iter().map(|s| s.to_nbt(None)).collect()),
            );
        }
    }
}

impl Menu {
    /// `bundle_item_selected` (the choice of the bundle item then the toggle of the selected item): same
    /// index or index outside the bundle = deselection.
    pub(crate) fn select_bundle(&mut self, items: &Items, inv: &[Option<Stack>], slot: i32, index: i32) {
        let Ok(slot) = usize::try_from(slot) else { return };
        if slot >= self.len() {
            return;
        }
        let Some(n) = self.get(inv, slot).and_then(|s| contents(items, s)).map(|l| l.len()) else { return };
        let cur = self.bundle_sel.filter(|&(k, _)| k == slot).map_or(-1, |(_, k)| k);
        let valid = index >= 0 && (index as usize) < n;
        self.bundle_sel = (cur != index && valid).then_some((slot, index));
    }

    /// Simple click (mode 0) diverted by a bundle: bundle carried
    /// onto a slot, then slot containing a bundle
    /// (the replacement of stacking onto itself). True if the click is consumed.
    pub(crate) fn bundle_click(&mut self, env: &mut dyn Env, inv: &mut [Option<Stack>], i: usize, button: i32) -> bool {
        // Every simple click asks first; without a bundle on either side nothing is diverted,
        // so the two stacks are not copied (nor a bundle's contents decoded) for nothing.
        if super::MenuSwitches::current().fewer_allocations {
            let is_bag = |s: &Stack| is_bundle(env.items(), s);
            if !self.carried.as_ref().is_some_and(is_bag) && !self.get(inv, i).is_some_and(is_bag) {
                return false;
            }
        }
        let primary = button == 0;
        let clicked = self.get(inv, i).cloned();
        if let Some(mut bag_stack) = self.carried.clone()
            && let Some(list) = contents(env.items(), &bag_stack)
        {
            let mut bag = Bag::of(env.items(), list);
            if primary && let Some(other) = &clicked {
                // Take limited to what fits, if the item can go in.
                if let Some(w) = weight(env.items(), other)
                    && fits(other)
                {
                    let max = bag.max_to_add(w);
                    if let Some(mut taken) = self.safe_take(env, inv, i, other.count, max) {
                        bag.try_insert(env.items(), &mut taken);
                    }
                }
                bag.store(env.items(), &mut bag_stack);
                self.carried = Some(bag_stack);
                return true;
            }
            if !primary && clicked.is_none() {
                // The carried bundle has no menu slot: no selection (index -1).
                if let Some(s) = bag.remove_one(env.items(), -1) {
                    let n = s.count;
                    if let Some(mut rest) = self.safe_insert(env, inv, i, s, n) {
                        bag.try_insert(env.items(), &mut rest);
                    }
                }
                bag.store(env.items(), &mut bag_stack);
                self.carried = Some(bag_stack);
                return true;
            }
        }
        let Some(mut bag_stack) = clicked else { return false };
        let Some(list) = contents(env.items(), &bag_stack) else { return false };
        let carried = self.carried.clone();
        let allow = self.may_pickup(env, inv, i) && self.may_place(env, i, &bag_stack);
        let sel = self.bundle_sel.filter(|&(k, _)| k == i).map_or(-1, |(_, k)| k);
        let mut bag = Bag::of(env.items(), list);
        match (primary, carried) {
            (true, Some(mut c)) => {
                if allow {
                    bag.try_insert(env.items(), &mut c);
                }
                self.carried = (c.count > 0).then_some(c);
            }
            (false, None) => {
                if allow && let Some(s) = bag.remove_one(env.items(), sel) {
                    self.carried = Some(s);
                    self.bundle_sel = None; // Removing one copy resets the selection to -1
                }
            }
            _ => {
                self.bundle_sel = None; // The toggle of the selected item when the click is not taken
                return false;
            }
        }
        bag.store(env.items(), &mut bag_stack);
        *self.get_mut(inv, i) = Some(bag_stack);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Frac;

    /// Weights stay within the game's 32-bit fractions: one unit of stacks of sizes 7, 11, …, 29
    /// still has a weight, adding a stack of size 31 pushes the denominator past 32 bits and the
    /// weight fails (the game's "Excessive total bundle weight"), where 128-bit arithmetic used to
    /// accept it and a later removal could overflow.
    #[test]
    fn weights_fail_past_32_bits_like_the_game() {
        let unit = |m: i128| Frac::new(1, m);
        let mut w = Frac::ZERO;
        for m in [7, 11, 13, 17, 19, 23, 29] {
            w = w.add(unit(m)).expect("within 32 bits");
        }
        assert_eq!(w, Frac::new(107_850_959, 215_656_441));
        assert_eq!(w.add(unit(31)), None, "denominator 6,685,349,671 leaves 32 bits");
        assert_eq!(unit(46_349).sub(unit(46_351)), None, "2/2,148,322,499 leaves 32 bits");
        assert_eq!(w.sub(unit(29)).and_then(|x| x.add(unit(29))), Some(w), "removal then insertion");
        assert_eq!(unit(1).times(i32::MAX), Some(Frac::new(i128::from(i32::MAX), 1)));
        assert_eq!(unit(2).times(i32::MAX).and_then(|x| x.times(2)), Some(Frac::new(i128::from(i32::MAX), 1)));
        assert_eq!(unit(1).times(i32::MAX).and_then(|x| x.times(2)), None);
    }
}
