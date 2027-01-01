//! The ordered chain of conversion rules, from the oldest version covered to the current one.
//!
//! The order is the game's: by version, then by step, then in the order the game lists rules of
//! the same step. A file is read once, with the map of the version it was written with, then
//! every newer rule applies, one after the other, to every piece of data of its kind. The rules
//! themselves, and how to declare one, are in [`crate::ranges`].

use std::sync::LazyLock;

use rc_proto::nbt::Nbt;

use crate::kind::Kind;
use crate::map::{self, Layouts, Schema};
use crate::walk;
use crate::{Context, Failure, ranges};

/// `RUSTCRAFT_OPT_DATAFIX_SKIP_WALKS_WITHOUT_TARGET` (default on; `0`: every rule walks the
/// whole file): no walk for a rule whose kind the file cannot hold.
fn skip_walks_without_target() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_DATAFIX_SKIP_WALKS_WITHOUT_TARGET")
}

/// Result of a rule that can fail: `Err`, with what the data had wrong, stops the conversion of
/// the whole file, which stays as it was.
pub(crate) type Fixed = Result<(), &'static str>;

#[derive(Clone, Copy)]
enum Fix {
    Sure(fn(&mut Nbt, &Step<'_>)),
    Fallible(fn(&mut Nbt, &Step<'_>) -> Fixed),
}

/// One conversion rule: on which kind of data, from which version (what it changes: its
/// function's documentation).
#[derive(Clone, Copy)]
pub(crate) struct Rule {
    pub(crate) version: i32,
    /// Step within the version (the game numbers some rules `version.step`).
    pub(crate) step: i32,
    nth: i32,
    pub(crate) target: Kind,
    layouts: &'static [Kind],
    whole: bool,
    pass: Pass,
    fix: Fix,
}

/// Whether a rule goes over the file by itself, or with the one before it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Own,
    Shared,
    /// Shared in files of this kind only.
    SharedIn(Kind),
}

/// A rule that never fails, on every `target` of the file.
pub(crate) const fn rule(version: i32, step: i32, target: Kind, fix: fn(&mut Nbt, &Step<'_>)) -> Rule {
    Rule { version, step, nth: 0, target, layouts: &[], whole: false, pass: Pass::Own, fix: Fix::Sure(fix) }
}

/// A rule that can stop the conversion.
pub(crate) const fn fallible_rule(
    version: i32,
    step: i32,
    target: Kind,
    fix: fn(&mut Nbt, &Step<'_>) -> Fixed,
) -> Rule {
    Rule { version, step, nth: 0, target, layouts: &[], whole: false, pass: Pass::Own, fix: Fix::Fallible(fix) }
}

impl Rule {
    /// Rank among the game's rules of the same step, from 0 (the default). Rules of the same rank
    /// apply in the order of the one list that holds them.
    pub(crate) const fn nth(mut self, nth: i32) -> Rule {
        self.nth = nth;
        self
    }

    /// Once this rule has run, data of these kinds are in the map of its step; until then they are
    /// in the one before. A kind no rule of a step names is in the step's map from the start.
    pub(crate) const fn layouts(mut self, kinds: &'static [Kind]) -> Rule {
        self.layouts = kinds;
        self
    }

    /// Every value of the kind is written out before the rule ([`Step::write_out`]) and read again
    /// after it ([`Step::read_again`]).
    pub(crate) const fn whole(mut self) -> Rule {
        self.whole = true;
        self
    }

    /// The game applies this rule in one pass with the one before it in the chain, of those whose
    /// kind the file can hold: both to a value, then both to its holder. What the first one
    /// uncovers, the second one does not visit.
    pub(crate) const fn same_pass(mut self) -> Rule {
        self.pass = Pass::Shared;
        self
    }

    /// [`Rule::same_pass`] in files of kind `file` only: how the game groups its rules depends on
    /// all those the file goes through.
    pub(crate) const fn same_pass_in(mut self, file: Kind) -> Rule {
        self.pass = Pass::SharedIn(file);
        self
    }

    fn shares_the_pass(&self, file: Kind) -> bool {
        self.pass == Pass::Shared || self.pass == Pass::SharedIn(file)
    }

    /// The rule's version key (`version * 10 + step`), the game's ordering.
    pub(crate) fn key(&self) -> i32 {
        self.version * 10 + self.step
    }

    fn run(&self, value: &mut Nbt, step: &Step<'_>) -> Fixed {
        if self.whole {
            step.write_out(self.target, value, &[])?;
        }
        match self.fix {
            Fix::Sure(fix) => fix(value, step),
            Fix::Fallible(fix) => fix(value, step)?,
        }
        if self.whole { step.read_again(self.target, value, &[]) } else { Ok(()) }
    }
}

/// What a rule is given besides the value it changes: what the reader of a chunk knows of it, and
/// how to have a value read again.
#[derive(Clone, Copy)]
pub(crate) struct Step<'a> {
    /// The dimension of the chunk.
    pub(crate) dimension: Option<&'a str>,
    /// The type of its dimension's generator.
    pub(crate) generator: Option<&'a str>,
    /// The map the data are in until the rule has run, then once it has.
    now: Layouts<'a>,
    /// The map of what a value holds when the rule changes it.
    inside: Layouts<'a>,
    after: Layouts<'a>,
}

impl Step<'_> {
    /// Writes out a part of `holder` (of `kind`), before a change and [`Step::read_again`]: what
    /// was put aside in it has its name back. The part is the one at `path`, names of fields from
    /// the outermost one (`&[]`: the whole of it); nothing happens when it is not there. `Err` when
    /// it holds an identifier the map no longer knows.
    pub(crate) fn write_out(&self, kind: Kind, holder: &mut Nbt, path: &[&str]) -> Fixed {
        if walk::write_out(kind, holder, path, self.now, self.inside) {
            Ok(())
        } else {
            Err("an identifier unknown by now")
        }
    }

    /// Reads that part again: what does not read is put aside. `Err` when nothing reads.
    pub(crate) fn read_again(&self, kind: Kind, holder: &mut Nbt, path: &[&str]) -> Fixed {
        if walk::read_again(kind, holder, path, self.after) { Ok(()) } else { Err("a value that does not read again") }
    }

    /// The component `old` becomes each of `new` wherever `components` names a component without
    /// holding it, for the game's rules on one component: among the hidden ones of the tooltip, and
    /// as a removed one (`!minecraft:old`). With `held`, the components that the map does not list,
    /// or that did not read, change too. Every name met on the way is completed, changed or not.
    pub(crate) fn rename_component(&self, components: &mut Nbt, old: &str, new: &[&str], held: bool) {
        walk::rename_component(components, self.now, old, new, held);
    }
}

/// Every rule, in the game's order.
pub(crate) static CHAIN: LazyLock<Vec<Rule>> = LazyLock::new(|| in_order(ranges::ALL));

fn in_order(lists: &[&[Rule]]) -> Vec<Rule> {
    let mut chain: Vec<Rule> = lists.concat();
    // Stable: rules of the same rank keep the order of their list.
    chain.sort_by_key(|rule| (rule.key(), rule.nth));
    chain
}

/// Applies to `root` (of `kind`, written at data version `from`) every rule newer than `from`,
/// those of version `to` included. `false`: the game cannot read these data at all, or not write
/// them once converted, and goes on with the original. `root` is then not to be used, nor after a
/// failure.
pub(crate) fn apply(kind: Kind, root: &mut Nbt, from: i32, to: i32, context: &Context<'_>) -> Result<bool, Failure> {
    apply_with(&CHAIN, kind, root, from, to, context, skip_walks_without_target())
}

/// [`apply`] of the rules of `chain`, with the walks of rules whose kind the file cannot hold
/// skipped or not (`skip`).
pub(crate) fn apply_with(
    chain: &[Rule],
    kind: Kind,
    root: &mut Nbt,
    from: i32,
    to: i32,
    context: &Context<'_>,
    skip: bool,
) -> Result<bool, Failure> {
    if !map::knows_file(kind, Schema::of_version(from)) {
        return Err(Failure { from, version: from, step: 0, reason: "no such file at this version" });
    }
    let first = chain.partition_point(|rule| rule.key() <= from.saturating_mul(10));
    let end = chain.partition_point(|rule| rule.version <= to);
    let rules = chain.get(first..end).unwrap_or_default();
    let steps = || rules.chunk_by(|a, b| a.key() == b.key());
    // The kinds each step's rules change, still in the map before it: the next rule's first.
    let layouts_of = |rules: &[Rule]| rules.iter().flat_map(|rule| rule.layouts).copied().collect();
    let pending: Vec<Vec<Kind>> = steps().map(layouts_of).collect();
    let mut ready = Vec::with_capacity(rules.len());
    for (rules, mut pending) in steps().zip(pending.iter().map(Vec::as_slice)) {
        for rule in rules {
            let now = Layouts::within(rule.key(), pending);
            pending = &pending[rule.layouts.len()..];
            let after = Layouts::within(rule.key(), pending);
            let inside = now.once_converted(rule.target);
            let step = Step { dimension: context.dimension, generator: context.generator, now, inside, after };
            ready.push((rule, step, map::can_hold(kind, rule.target, now)));
        }
    }

    // Data no rule can reach are not even read: nothing in them changes. Nor does such a rule part
    // two others that the game applies together (1961, of chunks, 1955 from 1963 in a player).
    let mut read = false;
    let reaches = |&(rule, _, nested): &(&Rule, Step<'_>, bool)| nested || rule.target == kind;
    for pass in ready.chunk_by(|_, next| next.0.shares_the_pass(kind) || !reaches(next)) {
        let first = pass.iter().find(|rule| reaches(rule));
        let now = first.unwrap_or(&pass[0]).1.now;
        let nested = pass.iter().any(|&(_, _, nested)| nested);
        if first.is_some() && !read {
            if !walk::read(kind, root, Layouts::of(Schema::of_version(from))) {
                return Ok(false);
            }
            read = true;
        }
        let mut stopped_at = (0, 0);
        let mut apply = |kind: Kind, value: &mut Nbt| {
            pass.iter().filter(|(rule, ..)| rule.target == kind).try_for_each(|(rule, step, _)| {
                stopped_at = (rule.version, rule.step);
                rule.run(value, step)
            })
        };
        let fixed = if nested || !skip {
            walk::visit(kind, root, now, &mut apply)
        } else {
            // The file's own kind, which it cannot hold again inside: the root alone, no walk.
            apply(kind, root)
        };
        let (version, step) = stopped_at;
        fixed.map_err(|reason| Failure { from, version, step, reason })?;
    }
    if read {
        let layouts = Layouts::of(Schema::after_version(to));
        if !walk::writes(kind, root, layouts) {
            return Ok(false);
        }
        join_criteria(kind, root, layouts);
        walk::restore(root);
    }
    Ok(true)
}

/// Writes back as a text the criterion of every objective the rules saw taken apart.
fn join_criteria(kind: Kind, root: &mut Nbt, layouts: Layouts<'_>) {
    let split = layouts.schema(Kind::Objective).criteria_are_unpacked();
    if split && (kind == Kind::Objective || map::can_hold(kind, Kind::Objective, layouts)) {
        let joined = walk::visit(kind, root, layouts, &mut |kind, value| {
            if kind == Kind::Objective {
                walk::join_criterion(value);
            }
            Ok(())
        });
        debug_assert!(joined.is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ranges::{compound, list_mut, rename, set, text, text_or};
    use crate::tests::snbt::{nbt, sorted};

    const CURRENT: i32 = crate::CURRENT_VERSION;

    /// The chain is in the game's order, within the versions the conversion knows, and each step
    /// says once which rule changes a layout.
    #[test]
    fn rules_are_in_order() {
        let keys: Vec<(i32, i32)> = CHAIN.iter().map(|rule| (rule.key(), rule.nth)).collect();
        assert!(keys.is_sorted(), "rules out of order: {keys:?}");
        assert!(CHAIN.iter().all(|rule| (100..=CURRENT).contains(&rule.version) && (0..10).contains(&rule.step)));
        for rules in CHAIN.chunk_by(|a, b| a.key() == b.key()) {
            let changed: Vec<Kind> = rules.iter().flat_map(|rule| rule.layouts).copied().collect();
            let twice = (1..changed.len()).find(|&i| changed[..i].contains(&changed[i]));
            assert_eq!(twice, None, "step {}: layouts changed twice in {changed:?}", rules[0].key());
        }
    }

    /// Rules of the same rank apply in the order of their list: one list holds them all.
    #[test]
    fn a_rank_belongs_to_one_list() {
        let ranks = |rules: &[Rule]| rules.iter().map(|rule| (rule.key(), rule.nth)).collect::<Vec<_>>();
        for (i, rules) in ranges::ALL.iter().enumerate() {
            let own = ranks(rules);
            assert!(own.is_sorted(), "rules out of order: {own:?}");
            for others in &ranges::ALL[i + 1..] {
                let shared: Vec<_> = ranks(others).into_iter().filter(|rank| own.contains(rank)).collect();
                assert!(shared.is_empty(), "same step and rank in two files (`nth`): {shared:?}");
            }
        }
    }

    fn note(value: &mut Nbt, letter: &str) {
        let trace = text(format!("{}{letter}", text_or(value, "trace", "")));
        set(value, "trace", trace);
    }

    /// Lists of several files are put in order by version, step, rank, then place in the list;
    /// the rules of the version stopped at apply, all steps included, not those of the start.
    #[test]
    fn rules_of_several_files_interleave() {
        let one = [rule(200, 0, Kind::Level, |v, _| note(v, "a")), rule(201, 1, Kind::Level, |v, _| note(v, "e"))];
        let two = [
            rule(200, 0, Kind::Level, |v, _| note(v, "b")).nth(1),
            rule(200, 0, Kind::Level, |v, _| note(v, "c")).nth(1),
            rule(201, 0, Kind::Level, |v, _| note(v, "d")),
            rule(202, 0, Kind::Level, |v, _| note(v, "f")),
        ];
        let chain = in_order(&[&two, &one]);
        let trace = |from: i32, to: i32| {
            let mut level = nbt("{}");
            let done = apply_with(&chain, Kind::Level, &mut level, from, to, &Context::default(), true);
            assert_eq!(done, Ok(true));
            text_or(&level, "trace", "").to_owned()
        };
        assert_eq!((trace(199, 202), trace(199, 201)), ("abcdef".to_owned(), "abcde".to_owned()));
        assert_eq!((trace(200, 201), trace(201, 202)), ("de".to_owned(), "ef".to_owned()));
        assert_eq!(trace(202, 202), "");
    }

    /// Until the rule that changes a layout has run, the walk follows the map before the step; it
    /// follows the step's map afterwards (a decorated pot's sherds: names up to 4996.1).
    #[test]
    fn a_layout_changes_with_its_rule() {
        let seen: fn(&mut Nbt, &Step<'_>) = |name, _| {
            if let Nbt::String(name) = name {
                name.push('+');
            }
        };
        let sides: fn(&mut Nbt, &Step<'_>) = |pot, _| {
            let id = list_mut(pot, "sherds").and_then(Vec::pop).unwrap_or_else(|| text(""));
            set(pot, "sherds", compound([("back", compound([("id", id)]))]));
        };
        let converted = |rules: &[Rule]| {
            let mut chunk = nbt(r#"{block_entities: [{id: "minecraft:decorated_pot", sherds: ["minecraft:a"]}]}"#);
            let done = apply_with(rules, Kind::Chunk, &mut chunk, 4995, 4996, &Context::default(), true);
            assert_eq!(done, Ok(true));
            chunk
        };
        let names = rule(4996, 1, Kind::ItemName, seen);
        let change = rule(4996, 1, Kind::BlockEntity, sides).layouts(&[Kind::BlockEntity]);
        let expected = |id: &str| {
            nbt(&format!(
                r#"{{block_entities: [{{id: "minecraft:decorated_pot", sherds: {{back: {{id: "{id}"}}}}}}]}}"#
            ))
        };
        assert_eq!(converted(&[names, change]), expected("minecraft:a+"));
        assert_eq!(converted(&[change, names.nth(1)]), expected("minecraft:a+"));
        assert_eq!(converted(&[names, change, names.nth(2)]), expected("minecraft:a++"));
        // Named by no rule, the layout is the new one from the start: the names are not found.
        let unnamed = rule(4996, 1, Kind::BlockEntity, sides);
        assert_eq!(converted(&[names, unnamed]), expected("minecraft:a"));
    }

    /// Two rules in one pass: the second does not visit what the first one uncovers.
    #[test]
    fn rules_of_one_pass_visit_the_same_values() {
        let uncover = rule(5001, 0, Kind::TextComponent, |text, _| rename(text, "kept", "extra"));
        let mark = rule(5002, 0, Kind::TextComponent, |text, _| note(text, "x"));
        let run = |rules: &[Rule], from: i32| {
            let mut text = nbt(r#"{extra: [{text: "a"}], text: "b"}"#);
            if from < 5001 {
                rename(&mut text, "extra", "kept");
            }
            let done = apply_with(rules, Kind::TextComponent, &mut text, from, 5002, &Context::default(), true);
            assert_eq!(done, Ok(true));
            sorted(&text)
        };
        let all = nbt(r#"{extra: [{text: "a", trace: "x"}], text: "b", trace: "x"}"#);
        let holder = nbt(r#"{extra: [{text: "a"}], text: "b", trace: "x"}"#);
        assert_eq!(run(&[uncover, mark], 5000), all);
        assert_eq!(run(&[uncover, mark.same_pass()], 5000), holder);
        assert_eq!(run(&[uncover, mark.same_pass()], 5001), all, "the first rule does not run");
        // A rule between them on what a text cannot hold does not part them; one on texts does.
        let of_chunks = rule(5002, 0, Kind::Chunk, |_, _| ());
        assert_eq!(run(&[uncover, of_chunks, mark.same_pass()], 5000), holder);
        assert_eq!(run(&[uncover, of_chunks, mark.same_pass()], 5001), all);
        let of_texts = rule(5002, 0, Kind::TextComponent, |_, _| ());
        assert_eq!(run(&[uncover, of_texts, mark.same_pass()], 5000), all);
        // Together in some files only.
        assert_eq!(run(&[uncover, mark.same_pass_in(Kind::TextComponent)], 5000), holder);
        assert_eq!(run(&[uncover, mark.same_pass_in(Kind::Chunk)], 5000), all);
    }

    /// A failed rule stops everything and says where; a file no rule reaches is not even read.
    #[test]
    fn failures_and_files_out_of_reach() {
        let rules = [
            fallible_rule(3000, 2, Kind::ItemStack, |stack, _| {
                if stack.get("bad").is_some() { Err("a bad stack") } else { Ok(()) }
            }),
            rule(3001, 0, Kind::Player, |player, _| rename(player, "a", "b")),
        ];
        let run = |kind: Kind, file: &str| {
            let mut root = nbt(file);
            apply_with(&rules, kind, &mut root, 2999, 3001, &Context::default(), true).map(|_| root)
        };
        let failure = Failure { from: 2999, version: 3000, step: 2, reason: "a bad stack" };
        assert_eq!(run(Kind::Player, "{a: 1, Inventory: [{id: \"x\"}, {bad: 1}]}"), Err(failure));
        assert_eq!(run(Kind::Player, "{a: 1, Inventory: []}"), Ok(nbt("{Inventory: [], b: 1}")));
        assert_eq!(run(Kind::Player, "3"), Ok(nbt("3")), "a root that does not read");
        // Numbers of statistics become ints when they are read: these are not.
        let stats = r#"{stats: {"minecraft:used": {stone: 1.5d}}}"#;
        assert_eq!(run(Kind::Stats, stats), Ok(nbt(stats)));
    }

    /// `whole`: what did not read is under its name again while the rule runs, and is read again.
    #[test]
    fn a_whole_rule_sees_what_did_not_read() {
        let fix: fn(&mut Nbt, &Step<'_>) = |stack, _| {
            let read = stack.get("components").is_some();
            set(stack, "components", compound([("read", Nbt::Byte(i8::from(read)))]));
        };
        let run = |rule: Rule| {
            let mut player = nbt(r#"{Inventory: [{id: "minecraft:x", components: 5}]}"#);
            let done = apply_with(&[rule], Kind::Player, &mut player, 5000, 5001, &Context::default(), true);
            assert_eq!(done, Ok(true));
            // What is written out comes first: the order of the fields changes, not what they say.
            sorted(&player)
        };
        let expected = |read: i32| {
            sorted(&nbt(&format!(r#"{{Inventory: [{{id: "minecraft:x", components: {{read: {read}b}}}}]}}"#)))
        };
        assert_eq!(run(rule(5001, 0, Kind::ItemStack, fix)), expected(0));
        assert_eq!(run(rule(5001, 0, Kind::ItemStack, fix).whole()), expected(1));
    }
}
