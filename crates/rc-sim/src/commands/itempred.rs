//! Item predicate of commands (`item_predicate`, `commands.md`): `type[conditions]` read
//! once (the text is already validated by parsing), then applied to each stack.
//!
//! Conditions: `a,b` (all), `a|b` (any), `!a` (negation); a test is `component=value`
//! (equality with the effective component: the stack's, otherwise the item's), `predicate~value`
//! (partial component predicate), or `component` alone (presence, item defaults included).
//! `count` is a pseudo-component: `count=..`, `count~..` compare the quantity; `count` alone
//! is always true.

use rc_proto::nbt::Nbt;
use serde_json::Value;

use super::cmds_s9b::nbt_to_json;
use super::snbt;
use crate::player::Stack;
use crate::server::Server;

const COUNT: &str = "minecraft:count";
const CUSTOM_DATA: &str = "minecraft:custom_data";

#[derive(Debug, Clone, PartialEq)]
enum Head {
    Any,
    Item(String),
    Tag(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Test {
    /// `count` alone: always true.
    Always,
    /// Quantity bounds (`count=`, `count~`); `None`: not bounds, never matches, even negated.
    Count(Option<Value>),
    /// Presence of the effective component.
    Has(String),
    /// Equality of the effective component.
    Eq(String, Want),
    /// Partial predicate (`~`).
    Pred(String, Value),
    /// `custom_data~`: the NBT as written, types kept (`{a:2s}` is a short, not an int);
    /// `None`: unreadable text, never matches, even negated.
    Data(Option<Nbt>),
}

/// Expected value of an equality: typed components go through their decoder (numbers brought back
/// to their type, comparison by value); those carrying raw NBT are compared tag by
/// tag, type included (`{a:1}` ≠ `{a:1b}`, `"stone"` ≠ `"minecraft:stone"`).
#[derive(Debug, Clone, PartialEq)]
enum Want {
    Typed(Value),
    Raw(Nbt),
}

/// Components whose value is a free NBT compound.
const RAW_NBT: [&str; 4] =
    ["minecraft:custom_data", "minecraft:entity_data", "minecraft:block_entity_data", "minecraft:bucket_entity_data"];

/// NBT compound of a raw component; the text form (quoted SNBT) is read.
fn raw_compound(n: Nbt) -> Option<Nbt> {
    match n {
        Nbt::String(s) => snbt::parse(&s).ok(),
        o => Some(o),
    }
}

/// A number of any NBT type read as an int, like the game's integer decoding: low 32 bits of a
/// long, a real cut towards zero (saturated, NaN 0).
fn as_int(n: &Nbt) -> Option<i32> {
    Some(match n {
        Nbt::Byte(v) => i32::from(*v),
        Nbt::Short(v) => i32::from(*v),
        Nbt::Int(v) => *v,
        Nbt::Long(v) => *v as i32,
        Nbt::Float(v) => *v as i32,
        Nbt::Double(v) => *v as i32,
        _ => return None,
    })
}

/// Quantity bounds of `count=` / `count~`: a number, or `{min, max}` of numbers, each read as an
/// int (`1b` is the quantity 1, never a boolean); `None` for anything else (already refused when
/// the command is parsed).
fn count_bounds(n: &Nbt) -> Option<Value> {
    let Nbt::Compound(f) = n else { return as_int(n).map(Value::from) };
    let bounds = f.iter().filter(|(k, _)| k == "min" || k == "max");
    bounds.map(|(k, v)| Some((k.clone(), as_int(v)?.into()))).collect::<Option<_>>().map(Value::Object)
}

#[derive(Debug, Clone, PartialEq)]
struct Term {
    neg: bool,
    test: Test,
}

/// Predicate read: type then groups of alternatives (all groups must pass).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemPred {
    head: Head,
    all: Vec<Vec<Term>>,
}

fn id_char(c: char) -> bool {
    matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '-' | '.' | ':' | '/')
}

struct Rd<'a> {
    c: &'a [char],
    i: usize,
}

impl Rd<'_> {
    fn ws(&mut self) {
        while self.c.get(self.i).is_some_and(|c| c.is_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, ch: char) -> bool {
        self.ws();
        if self.c.get(self.i) == Some(&ch) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn id(&mut self) -> String {
        self.ws();
        let st = self.i;
        while self.c.get(self.i).copied().is_some_and(id_char) {
            self.i += 1;
        }
        super::args::id(&self.c[st..self.i].iter().collect::<String>())
    }

    fn nbt(&mut self) -> Option<Nbt> {
        self.ws();
        snbt::parse_at(self.c, &mut self.i).ok()
    }

    fn value(&mut self) -> Value {
        self.nbt().map(|n| nbt_to_json(&n)).unwrap_or(Value::Null)
    }

    fn count(&mut self) -> Test {
        Test::Count(self.nbt().and_then(|n| count_bounds(&n)))
    }

    fn term(&mut self) -> Term {
        let neg = self.eat('!');
        let id = self.id();
        let test = if self.eat('=') {
            if id == COUNT {
                self.count()
            } else if RAW_NBT.contains(&id.as_str()) {
                let v = self.nbt().and_then(raw_compound).unwrap_or(Nbt::Compound(Vec::new()));
                Test::Eq(id, Want::Raw(v))
            } else {
                let v = self.value();
                Test::Eq(id, Want::Typed(v))
            }
        } else if self.eat('~') {
            if id == COUNT {
                self.count()
            } else if id == CUSTOM_DATA {
                Test::Data(self.nbt().and_then(raw_compound))
            } else {
                Test::Pred(id, self.value())
            }
        } else if id == COUNT {
            Test::Always
        } else {
            Test::Has(id)
        };
        Term { neg, test }
    }
}

impl ItemPred {
    pub fn parse(text: &str) -> ItemPred {
        let chars: Vec<char> = text.chars().collect();
        let mut r = Rd { c: &chars, i: 0 };
        let head = if r.eat('*') {
            Head::Any
        } else if r.eat('#') {
            Head::Tag(r.id())
        } else {
            Head::Item(r.id())
        };
        let mut all = Vec::new();
        if r.eat('[') {
            r.ws();
            if r.c.get(r.i) != Some(&']') {
                loop {
                    let mut alts = vec![r.term()];
                    while r.eat('|') {
                        alts.push(r.term());
                    }
                    all.push(alts);
                    if !r.eat(',') {
                        break;
                    }
                }
            }
        }
        ItemPred { head, all }
    }
}

impl Server {
    /// Stack matching the read predicate.
    pub fn item_pred_test(&self, p: &ItemPred, s: &Stack) -> bool {
        let ok = match &p.head {
            Head::Any => true,
            Head::Item(id) => *id == s.id,
            Head::Tag(t) => self.life.items.has_tag(t, &s.id),
        };
        ok && p.all.iter().all(|alts| alts.iter().any(|t| self.item_term(t, s) != t.neg))
    }

    fn item_term(&self, t: &Term, s: &Stack) -> bool {
        match &t.test {
            Test::Always => true,
            Test::Count(None) | Test::Data(None) => t.neg,
            Test::Count(v) => crate::progress::pred::ints(v.as_ref(), i64::from(s.count)),
            Test::Has(id) => self.p_component(s, id).is_some(),
            Test::Eq(id, Want::Typed(want)) => {
                self.p_component(s, id).is_some_and(|have| crate::progress::pred::json_eq_nbt(want, &have))
            }
            Test::Eq(id, Want::Raw(want)) => {
                self.p_component(s, id).and_then(raw_compound).is_some_and(|have| crate::items::nbt_eq(want, &have))
            }
            Test::Pred(id, v) => self.p_partial(id, v, s),
            // A stack without custom data is compared as an empty compound, like the game's.
            Test::Data(Some(want)) => {
                let have = self.p_component(s, CUSTOM_DATA).unwrap_or(Nbt::Compound(Vec::new()));
                super::select::nbt_matches(want, &have)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_conditions() {
        let p = ItemPred::parse("*[damage=0|!count=2, enchantments~{levels:{sharpness:1}},food]");
        assert_eq!(p.head, Head::Any);
        assert_eq!(p.all.len(), 3);
        assert_eq!(p.all[0].len(), 2);
        assert_eq!(p.all[0][0].test, Test::Eq("minecraft:damage".into(), Want::Typed(Value::from(0))));
        assert!(p.all[0][1].neg);
        assert_eq!(p.all[0][1].test, Test::Count(Some(Value::from(2))));
        assert!(matches!(&p.all[1][0].test, Test::Pred(k, _) if k == "minecraft:enchantments"));
        assert_eq!(p.all[2][0].test, Test::Has("minecraft:food".into()));
        // SNBT value with an inner comma: a single test.
        let p = ItemPred::parse("stick[custom_data={a:1,b:2}]");
        assert_eq!(p.head, Head::Item("minecraft:stick".into()));
        assert_eq!(p.all.len(), 1);
        let p = ItemPred::parse("#minecraft:logs");
        assert_eq!(p.head, Head::Tag("minecraft:logs".into()));
        assert!(p.all.is_empty());
    }

    fn stack(id: &str, count: i32, components: Vec<(&str, Nbt)>) -> Stack {
        let c = components.into_iter().map(|(k, v)| (k.to_owned(), v)).collect::<Vec<_>>();
        Stack { id: id.into(), count, components: (!c.is_empty()).then_some(Nbt::Compound(c)) }
    }

    /// Like the game: `count` reads its bounds as ints whatever the number's type (`1b` is 1,
    /// before: a boolean, so no bound at all and `clear @s *[count=1b]` took a stack of 64);
    /// `custom_data~` keeps the written types (before: `{a:2s}` read back as an int) and compares
    /// a stack without custom data as an empty compound; an integer component equals exactly
    /// (before: a relative margin let `repair_cost=1000000` match 1000001).
    #[test]
    fn counts_custom_data_and_integers_compared_like_the_game() {
        let (p, _dir) = crate::tests_g3f13::open("itempred");
        let test = |pred: &str, s: &Stack| p.s.item_pred_test(&ItemPred::parse(pred), s);
        let full = stack("minecraft:stick", 64, Vec::new());
        let one = stack("minecraft:stick", 1, Vec::new());
        assert!(!test("*[count=1b]", &full), "count=1b took a stack of 64");
        assert!(test("*[count=1b]", &one));
        assert!(test("*[count=64s]", &full));
        assert!(!test("*[count~{min:1b,max:2b}]", &full));
        assert!(test("*[count~{min:1b,max:2b}]", &one));
        assert!(test("*[count~{min:1.5}]", &one), "a real bound is cut to an int");
        for unreadable in ["count=\"1\"", "count~[1]", "count~{min:\"2\"}", "count=[I;1L]", "custom_data~{a:[I;1L]}"] {
            assert!(!test(&format!("*[{unreadable}]"), &full), "{unreadable} read as no bound");
            assert!(!test(&format!("*[!{unreadable}]"), &full), "!{unreadable} took everything");
        }
        let short = stack(
            "minecraft:stick",
            1,
            vec![("minecraft:custom_data", Nbt::Compound(vec![("a".into(), Nbt::Short(2))]))],
        );
        assert!(test("stick[custom_data~{a:2s}]", &short), "the short was read back as an int");
        assert!(test("stick[custom_data~\"{a:2s}\"]", &short));
        assert!(!test("stick[custom_data~{a:2}]", &short), "an int is not a short");
        let flag = stack(
            "minecraft:stick",
            1,
            vec![("minecraft:custom_data", Nbt::Compound(vec![("b".into(), Nbt::Byte(5))]))],
        );
        assert!(test("stick[custom_data~{b:5b}]", &flag));
        assert!(test("stick[custom_data~{}]", &one), "no custom data: an empty compound");
        assert!(!test("stick[custom_data~{a:2s}]", &one));
        let cost = stack("minecraft:stick", 1, vec![("minecraft:repair_cost", Nbt::Int(1_000_001))]);
        assert!(!test("*[repair_cost=1000000]", &cost), "1000000 matched 1000001");
        assert!(test("*[repair_cost=1000001]", &cost));
    }
}
