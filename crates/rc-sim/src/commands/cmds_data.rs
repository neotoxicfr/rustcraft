//! `data` (get, merge, modify, remove) on block entities, entities and command storage;
//! NBT paths (`a.b[0]{x:1}`); `item` (replace); `loot` (the pack's loot tables).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rc_client::Event;
use rc_commands::reader::Reader;
use rc_data::java_math::{floor_to_i32, floor_to_i64};
use rc_proto::nbt::Nbt;
use rc_text::Component;

use super::cmds_s9b::Holder;
use super::ents::E;
use super::slot_sources::SlotArg;
use super::src::{Fail, Src};
use super::{Parsed, R, Seg, args, snbt, text};
use crate::server::Server;
use crate::tr;

/// What a storage identifier or a block without data reads as.
static EMPTY_COMPOUND: Nbt = Nbt::Compound(Vec::new());

/// Result of `data get <path>`: the size of a collection or a string (UTF-16 units, like
/// Java), otherwise the number rounded down.
fn data_get_result(v: &Nbt) -> i32 {
    match v {
        Nbt::List(l) => l.len() as i32,
        Nbt::Compound(f) => f.len() as i32,
        Nbt::String(t) => t.encode_utf16().count() as i32,
        Nbt::ByteArray(a) => a.len() as i32,
        Nbt::IntArray(a) => a.len() as i32,
        Nbt::LongArray(a) => a.len() as i32,
        n => floor_to_i32(as_f64(n).unwrap_or(0.0)),
    }
}

// ---------- NBT paths ----------

#[derive(Debug, Clone)]
enum Node {
    /// `{…}` at the start: the root if it matches.
    Root(Nbt),
    Named(String),
    NamedFilter(String, Nbt),
    Index(i32),
    All,
    Match(Nbt),
}

impl Node {
    /// Tag created for a missing parent when this node follows it (list or compound).
    fn preferred_parent(&self) -> Nbt {
        match self {
            Node::Index(_) | Node::All | Node::Match(_) => Nbt::List(Vec::new()),
            _ => Nbt::Compound(Vec::new()),
        }
    }
}

/// Path read: nodes and, for each, the length of the text that ends it (error message).
struct ParsedPath<'s> {
    text: &'s str,
    nodes: Vec<(Node, usize)>,
}

impl ParsedPath<'_> {
    /// `arguments.nbtpath.nothing_found` with the start of the path up to and including node `d`.
    fn not_found(&self, d: usize) -> Fail {
        let end = self.nodes.get(d).map_or(self.text.len(), |n| n.1);
        Fail(tr!("arguments.nbtpath.nothing_found", self.text[..end].to_owned()))
    }
}

fn parse_path(s: &str) -> ParsedPath<'_> {
    let c: Vec<char> = s.chars().collect();
    // Byte position of each character (end of the text included).
    let byte_at = |i: usize| c[..i.min(c.len())].iter().map(|ch| ch.len_utf8()).sum::<usize>();
    let mut i = 0;
    let mut out: Vec<(Node, usize)> = Vec::new();
    let mut first = true;
    while i < c.len() {
        let node = match c[i] {
            '{' if first => match snbt::parse_at(&c, &mut i) {
                Ok(v) => Some(Node::Root(v)),
                Err(_) => break,
            },
            '[' => {
                i += 1;
                if c.get(i) == Some(&']') {
                    i += 1;
                    Some(Node::All)
                } else if c.get(i) == Some(&'{') {
                    let v = snbt::parse_at(&c, &mut i).ok();
                    i += 1;
                    v.map(Node::Match)
                } else {
                    let st = i;
                    while i < c.len() && c[i] != ']' {
                        i += 1;
                    }
                    let n: String = c[st..i].iter().collect();
                    i += 1;
                    Some(Node::Index(n.trim().parse().unwrap_or(0)))
                }
            }
            '.' => {
                i += 1;
                None
            }
            '"' | '\'' => {
                let mut r = Reader::new(&c, i);
                let name = r.read_quoted().unwrap_or_default();
                i = r.cursor;
                Some(named(&c, &mut i, name))
            }
            _ => {
                let st = i;
                while i < c.len() && !matches!(c[i], ' ' | '"' | '\'' | '[' | ']' | '.' | '{' | '}') {
                    i += 1;
                }
                if i == st {
                    break;
                }
                let name: String = c[st..i].iter().collect();
                Some(named(&c, &mut i, name))
            }
        };
        if let Some(n) = node {
            out.push((n, byte_at(i)));
        }
        first = false;
    }
    // Quirk of the game: the position of each node is recorded in a table indexed by the
    // node itself, and `[]` is a single object there; the last `[]` read therefore overwrites the position
    // of all the others ("nothing found" cites the path up to the LAST `[]`).
    if let Some(last) = out.iter().rev().find(|n| matches!(n.0, Node::All)).map(|n| n.1) {
        out.iter_mut().filter(|n| matches!(n.0, Node::All)).for_each(|n| n.1 = last);
    }
    ParsedPath { text: s, nodes: out }
}

fn named(c: &[char], i: &mut usize, name: String) -> Node {
    if c.get(*i) == Some(&'{')
        && let Ok(v) = snbt::parse_at(c, i)
    {
        return Node::NamedFilter(name, v);
    }
    Node::Named(name)
}

fn matches(f: &Nbt, v: &Nbt) -> bool {
    super::select::nbt_matches(f, v)
}

// --- Collections: typed lists and arrays (bytes, ints, longs) ---

fn coll_len(v: &Nbt) -> Option<usize> {
    match v {
        Nbt::List(l) => Some(l.len()),
        Nbt::ByteArray(a) => Some(a.len()),
        Nbt::IntArray(a) => Some(a.len()),
        Nbt::LongArray(a) => Some(a.len()),
        _ => None,
    }
}

/// Actual index (`-1`: the last) if it is within the collection.
fn resolve(i: i32, len: usize) -> Option<usize> {
    let r = if i < 0 { len as i64 + i64::from(i) } else { i64::from(i) };
    (0..len as i64).contains(&r).then_some(r as usize)
}

/// Element of a typed array (a copy: it does not exist as a tag).
fn array_elem(v: &Nbt, i: usize) -> Nbt {
    match v {
        Nbt::ByteArray(a) => Nbt::Byte(a[i] as i8),
        Nbt::IntArray(a) => Nbt::Int(a[i]),
        Nbt::LongArray(a) => Nbt::Long(a[i]),
        _ => Nbt::Int(0),
    }
}

/// Numeric conversions of tags: byte and short = integer truncated to their width (reals:
/// from the floor); int = saturated floor; long = truncation of a single-precision float, floor
/// of a double (asymmetry of the game reproduced).
fn byte_value(t: &Nbt) -> Option<i8> {
    Some(match *t {
        Nbt::Byte(v) => v,
        Nbt::Short(v) => v as i8,
        Nbt::Int(v) => v as i8,
        Nbt::Long(v) => v as i8,
        Nbt::Float(f) => floor_to_i32(f64::from(f)) as i8,
        Nbt::Double(d) => floor_to_i32(d) as i8,
        _ => return None,
    })
}

fn int_value(t: &Nbt) -> Option<i32> {
    Some(match *t {
        Nbt::Byte(v) => i32::from(v),
        Nbt::Short(v) => i32::from(v),
        Nbt::Int(v) => v,
        Nbt::Long(v) => v as i32,
        Nbt::Float(f) => floor_to_i32(f64::from(f)),
        Nbt::Double(d) => floor_to_i32(d),
        _ => return None,
    })
}

fn long_value(t: &Nbt) -> Option<i64> {
    Some(match *t {
        Nbt::Float(f) => f as i64,
        Nbt::Double(d) => floor_to_i64(d),
        _ => t.as_i64()?,
    })
}

/// Replaces element `i`; a typed array only accepts a number (converted).
fn coll_set(v: &mut Nbt, i: usize, t: Nbt) -> bool {
    match v {
        Nbt::List(l) => l[i] = t,
        Nbt::ByteArray(a) => match byte_value(&t) {
            Some(x) => a[i] = x as u8,
            None => return false,
        },
        Nbt::IntArray(a) => match int_value(&t) {
            Some(x) => a[i] = x,
            None => return false,
        },
        Nbt::LongArray(a) => match long_value(&t) {
            Some(x) => a[i] = x,
            None => return false,
        },
        _ => return false,
    }
    true
}

/// Inserts at `i`: `Err` if the index falls outside the collection; `Ok(false)` if a typed array refuses
/// a non-numeric value (without checking the index, like the game).
fn coll_add(v: &mut Nbt, i: i64, t: Nbt) -> Result<bool, ()> {
    let len = coll_len(v).ok_or(())?;
    let fits = (0..=len as i64).contains(&i);
    let i = i.max(0) as usize;
    match v {
        Nbt::List(l) => {
            if !fits {
                return Err(());
            }
            l.insert(i, t);
        }
        Nbt::ByteArray(a) => {
            let Some(x) = byte_value(&t) else { return Ok(false) };
            if !fits {
                return Err(());
            }
            a.insert(i, x as u8);
        }
        Nbt::IntArray(a) => {
            let Some(x) = int_value(&t) else { return Ok(false) };
            if !fits {
                return Err(());
            }
            a.insert(i, x);
        }
        Nbt::LongArray(a) => {
            let Some(x) = long_value(&t) else { return Ok(false) };
            if !fits {
                return Err(());
            }
            a.insert(i, x);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn coll_remove(v: &mut Nbt, i: usize) {
    match v {
        Nbt::List(l) => {
            l.remove(i);
        }
        Nbt::ByteArray(a) => {
            a.remove(i);
        }
        Nbt::IntArray(a) => {
            a.remove(i);
        }
        Nbt::LongArray(a) => {
            a.remove(i);
        }
        _ => {}
    }
}

fn coll_clear(v: &mut Nbt) {
    match v {
        Nbt::List(l) => l.clear(),
        Nbt::ByteArray(a) => a.clear(),
        Nbt::IntArray(a) => a.clear(),
        Nbt::LongArray(a) => a.clear(),
        _ => {}
    }
}

fn eq(a: &Nbt, b: &Nbt) -> bool {
    crate::items::nbt_eq(a, b)
}

/// Levels a value written by `data` may hold, itself included.
const MAX_LEVELS: usize = 512;

/// Is `v`, written at level `depth`, too nested to be kept? Compounds and lists go one level
/// down; a number, a string or a typed array counts as the level it stands at.
fn too_deep(v: &Nbt, depth: usize) -> bool {
    depth >= MAX_LEVELS
        || match v {
            Nbt::Compound(f) => f.iter().any(|(_, x)| too_deep(x, depth + 1)),
            Nbt::List(l) => l.iter().any(|x| too_deep(x, depth + 1)),
            _ => false,
        }
}

fn check_depth(v: &Nbt, depth: usize) -> Result<(), Fail> {
    if too_deep(v, depth) { Err(Fail(tr!("arguments.nbtpath.too_deep"))) } else { Ok(()) }
}

// --- Reading ---

/// Children designated by a node (read only); the elements of typed arrays are copies.
fn node_get<'a>(n: &Node, v: &'a Nbt, out: &mut Vec<Cow<'a, Nbt>>) {
    match n {
        Node::Root(f) => {
            if matches!(v, Nbt::Compound(_)) && matches(f, v) {
                out.push(Cow::Borrowed(v));
            }
        }
        Node::Named(k) => out.extend(v.get(k).map(Cow::Borrowed)),
        Node::NamedFilter(k, f) => out.extend(v.get(k).filter(|x| matches(f, x)).map(Cow::Borrowed)),
        Node::Index(i) => match v {
            Nbt::List(l) => out.extend(resolve(*i, l.len()).map(|j| Cow::Borrowed(&l[j]))),
            _ => {
                if let Some(j) = coll_len(v).and_then(|len| resolve(*i, len)) {
                    out.push(Cow::Owned(array_elem(v, j)));
                }
            }
        },
        Node::All => match v {
            Nbt::List(l) => out.extend(l.iter().map(Cow::Borrowed)),
            _ => {
                for j in 0..coll_len(v).unwrap_or(0) {
                    out.push(Cow::Owned(array_elem(v, j)));
                }
            }
        },
        Node::Match(f) => {
            if let Nbt::List(l) = v {
                out.extend(l.iter().filter(|x| matches(f, x)).map(Cow::Borrowed));
            }
        }
    }
}

fn get_all<'a>(root: &'a Nbt, p: &ParsedPath<'_>) -> Result<Vec<Cow<'a, Nbt>>, usize> {
    let mut cur: Vec<Cow<'a, Nbt>> = vec![Cow::Borrowed(root)];
    for (d, (n, _)) in p.nodes.iter().enumerate() {
        let mut next = Vec::new();
        for v in &cur {
            // An array element (copy) is a number: no node finds a child in it.
            if let Cow::Borrowed(v) = v {
                node_get(n, v, &mut next);
            }
        }
        if next.is_empty() {
            return Err(d);
        }
        cur = next;
    }
    Ok(cur)
}

/// Values designated by a path (copies); empty if a node finds nothing.
pub fn path_get(root: &Nbt, path: &str) -> Vec<Nbt> {
    get_all(root, &parse_path(path)).map(|v| v.into_iter().map(Cow::into_owned).collect()).unwrap_or_default()
}

/// Values designated by a path; otherwise `arguments.nbtpath.nothing_found` with the start of the
/// path up to the node that found nothing.
pub fn path_find(root: &Nbt, path: &str) -> Result<Vec<Nbt>, Fail> {
    path_find_ref(root, path).map(|v| v.into_iter().map(Cow::into_owned).collect())
}

/// `path_find` without copies: the values are read in place (an element of a typed array is
/// still a copy, it holds no tag of its own).
pub fn path_find_ref<'a>(root: &'a Nbt, path: &str) -> Result<Vec<Cow<'a, Nbt>>, Fail> {
    let p = parse_path(path);
    get_all(root, &p).map_err(|d| p.not_found(d))
}

/// Number of values a path designates (0 if a node finds nothing), nothing copied.
pub fn path_count(root: &Nbt, path: &str) -> usize {
    get_all(root, &parse_path(path)).map_or(0, |v| v.len())
}

// --- Write traversal ("get or create") ---

/// Traversal of `nodes[d..counts.len()]` from `v` then `leaf` on each tag reached, in
/// the game's order. `create`: missing children are created, of the type the next node
/// requires (`Some(last)` = tag created for the last node of the path, `None` = plain read of the
/// last node); without `create`, plain read everywhere. `counts[d]` receives the number of tags
/// found by node `d`.
fn walk(
    v: &mut Nbt,
    nodes: &[(Node, usize)],
    d: usize,
    create: Option<Option<&Nbt>>,
    counts: &mut [usize],
    leaf: &mut dyn FnMut(&mut Nbt) -> Result<usize, Fail>,
) -> Result<usize, Fail> {
    if d == counts.len() {
        return leaf(v);
    }
    let Some((n, _)) = nodes.get(d) else { return leaf(v) };
    let make: Option<Nbt> = create.and_then(|last| match nodes.get(d + 1) {
        Some((next, _)) => Some(next.preferred_parent()),
        None => last.cloned(),
    });
    let mut go = |child: &mut Nbt, counts: &mut [usize]| -> Result<usize, Fail> {
        counts[d] += 1;
        walk(child, nodes, d + 1, create, counts, leaf)
    };
    match n {
        Node::Root(f) => {
            if matches!(v, Nbt::Compound(_)) && matches(f, v) {
                return go(v, counts);
            }
            Ok(0)
        }
        Node::Named(k) => {
            let Nbt::Compound(fields) = v else { return Ok(0) };
            let at = match fields.iter().position(|(x, _)| x == k) {
                Some(i) => i,
                None => {
                    let Some(m) = make else { return Ok(0) };
                    fields.push((k.clone(), m));
                    fields.len() - 1
                }
            };
            go(&mut fields[at].1, counts)
        }
        Node::NamedFilter(k, f) => {
            let Nbt::Compound(fields) = v else { return Ok(0) };
            match fields.iter().position(|(x, _)| x == k) {
                Some(i) if matches(f, &fields[i].1) => go(&mut fields[i].1, counts),
                Some(_) => Ok(0),
                None if make.is_some() => {
                    // Missing: the pattern itself is created.
                    fields.push((k.clone(), f.clone()));
                    let last = fields.len() - 1;
                    go(&mut fields[last].1, counts)
                }
                None => Ok(0),
            }
        }
        Node::Index(i) => {
            let Some(j) = coll_len(v).and_then(|len| resolve(*i, len)) else { return Ok(0) };
            match v {
                Nbt::List(l) => go(&mut l[j], counts),
                // Typed array element: a number, no child; a copy is enough.
                _ => go(&mut array_elem(v, j), counts),
            }
        }
        Node::All => {
            let Some(len) = coll_len(v) else { return Ok(0) };
            if len == 0 {
                let Some(m) = make else { return Ok(0) };
                if coll_add(v, 0, m.clone()) != Ok(true) {
                    return Ok(0);
                }
                return match v {
                    Nbt::List(l) => go(&mut l[0], counts),
                    _ => go(&mut array_elem(v, 0), counts),
                };
            }
            let mut total = 0;
            match v {
                Nbt::List(l) => {
                    for x in l.iter_mut() {
                        total += go(x, counts)?;
                    }
                }
                _ => {
                    for j in 0..len {
                        total += go(&mut array_elem(v, j), counts)?;
                    }
                }
            }
            Ok(total)
        }
        Node::Match(f) => {
            let Nbt::List(l) = v else { return Ok(0) };
            let mut total = 0;
            let mut any = false;
            for x in l.iter_mut() {
                if matches(f, x) {
                    any = true;
                    total += go(x, counts)?;
                }
            }
            if !any && make.is_some() {
                l.push(f.clone());
                if let Some(last) = l.last_mut() {
                    total += go(last, counts)?;
                }
            }
            Ok(total)
        }
    }
}

/// Traversal creating the parents (`nodes[..n-1]`), `nothing_found` error if a level is
/// empty; `last`: `Some(default)` to also get or create the last node and apply `leaf`
/// to the tags it designates, `None` to apply `leaf` to the parents. The game creates every
/// missing tag before it uses the first one: after an error of `leaf`, the traversal goes on
/// creating, without calling it again.
fn walk_created(
    root: &mut Nbt,
    p: &ParsedPath<'_>,
    last: Option<&Nbt>,
    leaf: &mut dyn FnMut(&mut Nbt) -> Result<usize, Fail>,
) -> Result<usize, Fail> {
    let n = p.nodes.len();
    if n == 0 {
        return Err(Fail(tr!("arguments.nbtpath.node.invalid")));
    }
    let mut counts = vec![0usize; if last.is_some() { n } else { n - 1 }];
    let mut failed = None;
    let changed = walk(root, &p.nodes, 0, Some(last), &mut counts, &mut |t| {
        if failed.is_none() {
            match leaf(t) {
                Ok(changed) => return Ok(changed),
                Err(e) => failed = Some(e),
            }
        }
        Ok(0)
    });
    // An empty parent level (the last node excepted): nothing reached the leaf.
    if let Some(d) = counts[..n - 1].iter().position(|&c| c == 0) {
        return Err(p.not_found(d));
    }
    match failed {
        Some(e) => Err(e),
        None => changed,
    }
}

/// The last node sets its value in `parent`; number of values changed.
fn set_tag(last: &Node, parent: &mut Nbt, value: &Nbt) -> usize {
    match last {
        Node::Root(_) => 0,
        Node::Named(k) => {
            let Nbt::Compound(f) = parent else { return 0 };
            match f.iter_mut().find(|(x, _)| x == k) {
                Some((_, old)) => {
                    let changed = !eq(old, value);
                    *old = value.clone();
                    usize::from(changed)
                }
                None => {
                    f.push((k.clone(), value.clone()));
                    1
                }
            }
        }
        Node::NamedFilter(k, flt) => {
            let Nbt::Compound(f) = parent else { return 0 };
            match f.iter_mut().find(|(x, _)| x == k) {
                Some((_, old)) if matches(flt, old) && !eq(old, value) => {
                    *old = value.clone();
                    1
                }
                _ => 0,
            }
        }
        Node::Index(i) => {
            let Some(j) = coll_len(parent).and_then(|len| resolve(*i, len)) else { return 0 };
            let prev = match parent {
                Nbt::List(l) => eq(&l[j], value),
                _ => eq(&array_elem(parent, j), value),
            };
            usize::from(!prev && coll_set(parent, j, value.clone()))
        }
        Node::All => {
            let Some(size) = coll_len(parent) else { return 0 };
            if size == 0 {
                // Counted as a change even if a typed array refuses the value (like the game).
                let _ = coll_add(parent, 0, value.clone());
                return 1;
            }
            let same = match parent {
                Nbt::List(l) => l.iter().filter(|x| eq(x, value)).count(),
                _ => (0..size).filter(|&j| eq(&array_elem(parent, j), value)).count(),
            };
            let changed = size - same;
            if changed == 0 {
                return 0;
            }
            coll_clear(parent);
            if coll_add(parent, 0, value.clone()) != Ok(true) {
                return 0;
            }
            for j in 1..size {
                let _ = coll_add(parent, j as i64, value.clone());
            }
            changed
        }
        Node::Match(flt) => {
            let Nbt::List(l) = parent else { return 0 };
            if l.is_empty() {
                l.push(value.clone());
                return 1;
            }
            let mut n = 0;
            for x in l.iter_mut() {
                if matches(flt, x) && !eq(x, value) {
                    *x = value.clone();
                    n += 1;
                }
            }
            n
        }
    }
}

/// `set`: parents obtained or created, then value set by the last node; number changed.
pub fn path_set(root: &mut Nbt, path: &str, value: Nbt) -> Result<usize, Fail> {
    let p = parse_path(path);
    let Some((last, _)) = p.nodes.last().cloned() else { return Err(Fail(tr!("arguments.nbtpath.node.invalid"))) };
    // Counted from the length of the path, and before anything is created.
    check_depth(&value, p.nodes.len())?;
    walk_created(root, &p, None, &mut |parent| Ok(set_tag(&last, parent, &value)))
}

/// The last node removes what it designates in `parent`; number removed.
fn remove_tag(last: &Node, parent: &mut Nbt) -> usize {
    match last {
        Node::Root(_) => 0,
        Node::Named(k) => {
            let Nbt::Compound(f) = parent else { return 0 };
            let before = f.len();
            f.retain(|(x, _)| x != k);
            before - f.len()
        }
        Node::NamedFilter(k, flt) => {
            let Nbt::Compound(f) = parent else { return 0 };
            let before = f.len();
            f.retain(|(x, v)| !(x == k && matches(flt, v)));
            before - f.len()
        }
        Node::Index(i) => match coll_len(parent).and_then(|len| resolve(*i, len)) {
            Some(j) => {
                coll_remove(parent, j);
                1
            }
            None => 0,
        },
        Node::All => {
            let n = coll_len(parent).unwrap_or(0);
            coll_clear(parent);
            n
        }
        Node::Match(flt) => {
            let Nbt::List(l) = parent else { return 0 };
            let before = l.len();
            l.retain(|x| !matches(flt, x));
            before - l.len()
        }
    }
}

/// `remove`: parents read (no creation or error), then removal by the last node; number removed.
pub fn path_remove(root: &mut Nbt, path: &str) -> usize {
    let p = parse_path(path);
    let Some(((last, _), parents)) = p.nodes.split_last() else { return 0 };
    let mut counts = vec![0usize; parents.len()];
    walk(root, &p.nodes, 0, None, &mut counts, &mut |parent| Ok(remove_tag(last, parent))).unwrap_or(0)
}

/// Insertion into the targeted collections (obtained or created as a list) at `index` (`-1`: at the
/// end); number of collections modified.
fn path_insert(root: &mut Nbt, path: &str, index: i32, values: &[Nbt]) -> Result<usize, Fail> {
    let p = parse_path(path);
    values.iter().try_for_each(|v| check_depth(v, p.nodes.len()))?;
    walk_created(root, &p, Some(&Nbt::List(Vec::new())), &mut |t| {
        let Some(len) = coll_len(t) else {
            return Err(Fail(tr!("commands.data.modify.expected_list", snbt::to_snbt(t))));
        };
        let mut at = if index < 0 { len as i64 + i64::from(index) + 1 } else { i64::from(index) };
        let mut modified = false;
        for v in values {
            match coll_add(t, at, v.clone()) {
                Ok(true) => {
                    at += 1;
                    modified = true;
                }
                Ok(false) => {}
                Err(()) => return Err(Fail(tr!("commands.data.modify.invalid_index", at))),
            }
        }
        Ok(usize::from(modified))
    })
}

/// Every tag a path designates, the missing ones created as `default`, passed to `f`; a path
/// that fails (invalid, empty parent level) reaches nothing.
pub(crate) fn path_each_created(root: &mut Nbt, path: &str, default: &Nbt, f: &mut dyn FnMut(&mut Nbt)) {
    let p = parse_path(path);
    let _ = walk_created(root, &p, Some(default), &mut |t| {
        f(t);
        Ok(1)
    });
}

/// `merge` of the sub-path: each target (obtained or created as a compound) receives the sources,
/// merged together first (a later source fills a compound that an earlier one replaced, without
/// emptying the target's). `leafwise`: the change is read from the merged leaves
/// (`merge_if_changes`), otherwise from a copy compared whole.
fn path_merge(root: &mut Nbt, path: &str, values: &[Nbt], leafwise: bool) -> Result<usize, Fail> {
    for v in values {
        check_depth(v, 0)?;
        if !matches!(v, Nbt::Compound(_)) {
            return Err(Fail(tr!("commands.data.modify.expected_object", snbt::to_snbt(v))));
        }
    }
    let combined;
    let source = match values {
        [one] => one,
        _ => {
            let mut all = Nbt::Compound(Vec::new());
            values.iter().for_each(|v| merge(&mut all, v));
            combined = all;
            &combined
        }
    };
    let p = parse_path(path);
    walk_created(root, &p, Some(&Nbt::Compound(Vec::new())), &mut |t| {
        if !matches!(t, Nbt::Compound(_)) {
            return Err(Fail(tr!("commands.data.modify.expected_object", snbt::to_snbt(t))));
        }
        let changed = if leafwise {
            merge_if_changes(t, source)
        } else {
            let before = t.clone();
            merge(t, source);
            !eq(&before, t)
        };
        Ok(usize::from(changed))
    })
}

/// Recursive merge of compounds.
pub fn merge(base: &mut Nbt, add: &Nbt) {
    let (Nbt::Compound(b), Nbt::Compound(a)) = (base, add) else { return };
    for (k, v) in a {
        match b.iter_mut().find(|(x, _)| x == k) {
            Some((_, old)) if matches!(old, Nbt::Compound(_)) && matches!(v, Nbt::Compound(_)) => merge(old, v),
            Some((_, old)) => *old = v.clone(),
            None => b.push((k.clone(), v.clone())),
        }
    }
}

/// Would `merge(base, add)` change `base`? The same answer as comparing `base` before and after
/// with `items::nbt_eq` (reals by bits, NaNs equal, 0.0 ≠ -0.0), read from the merged leaves
/// only: a new key, or a replaced value that differs. `add` has one entry per key (an SNBT or a
/// stored compound), so its entries never undo each other.
pub fn merge_would_change(base: &Nbt, add: &Nbt) -> bool {
    let (Nbt::Compound(b), Nbt::Compound(a)) = (base, add) else { return false };
    a.iter().any(|(k, v)| match b.iter().find(|(x, _)| x == k) {
        Some((_, old @ Nbt::Compound(_))) if matches!(v, Nbt::Compound(_)) => merge_would_change(old, v),
        Some((_, old)) => !eq(old, v),
        None => true,
    })
}

/// `merge` done only if it changes something; true if it did. The test reads the leaves, so
/// the merge itself writes exactly what `merge` writes.
pub fn merge_if_changes(base: &mut Nbt, add: &Nbt) -> bool {
    let changes = merge_would_change(base, add);
    if changes {
        merge(base, add);
    }
    changes
}

/// Typed numeric value (`execute store … byte|short|int|long|float|double`). Narrowed like the
/// game's cast: a real goes to a saturated 32-bit integer first (NaN gives 0), then a byte or a
/// short keeps its low bits (5e9 as a short is -1, not the low bits of 5e9).
pub fn numeric(kind: &str, v: f64) -> Nbt {
    match kind {
        "byte" => Nbt::Byte(v as i32 as i8),
        "short" => Nbt::Short(v as i32 as i16),
        "long" => Nbt::Long(v as i64),
        "float" => Nbt::Float(v as f32),
        "double" => Nbt::Double(v),
        _ => Nbt::Int(v as i32),
    }
}

/// `data modify … string <source> [start] [end]`: the part of `t` between the bounds, counted in
/// UTF-16 units like the game's strings (a negative bound counts from the end). A bound that cuts
/// a surrogate pair leaves its half as U+FFFD (one unit, like the lone half the game keeps).
/// `Err((start, end))`: the absolute bounds, out of range.
fn utf16_substring(t: &str, start: Option<i32>, end: Option<i32>) -> Result<String, (i32, i32)> {
    let units: Vec<u16> = t.encode_utf16().collect();
    let len = units.len() as i32;
    let off = |i: i32| if i >= 0 { i } else { len + i };
    let (a, b) = (start.map_or(0, off), end.map_or(len, off));
    if a < 0 || b > len || a > b {
        return Err((a, b));
    }
    Ok(String::from_utf16_lossy(&units[a as usize..b as usize]))
}

// ---------- Storage ----------

/// `data/<namespace>/command_storage.dat` → full id → compound.
pub fn read_storage(world: &Path) -> BTreeMap<String, Nbt> {
    let mut out = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(world.join("data")) else { return out };
    for e in rd.flatten() {
        let ns = e.file_name().to_string_lossy().into_owned();
        let path = e.path().join("command_storage.dat");
        let Some(root) = crate::saved_data::read(&path, rc_datafix::SavedData::CommandStorage) else { continue };
        if let Some(Nbt::Compound(f)) = root.get("data").and_then(|d| d.get("contents")) {
            for (k, v) in f {
                out.insert(format!("{ns}:{k}"), v.clone());
            }
        }
    }
    out
}

/// Namespace of a storage identifier (`minecraft` when it has none).
pub(crate) fn storage_namespace(id: &str) -> &str {
    id.split_once(':').map_or("minecraft", |(ns, _)| ns)
}

/// Save jobs of the namespaces marked dirty, like the game's one file per namespace: an
/// untouched namespace is not rewritten, an emptied one is written empty.
pub(crate) fn storage_jobs(world: &Path, st: &BTreeMap<String, Nbt>, dirty: &BTreeSet<String>) -> Vec<crate::save::Job> {
    let mut by_ns: BTreeMap<&str, Vec<(String, Nbt)>> = dirty.iter().map(|ns| (ns.as_str(), Vec::new())).collect();
    for (id, v) in st {
        let (ns, path) = id.split_once(':').unwrap_or(("minecraft", id));
        if let Some(contents) = by_ns.get_mut(ns) {
            contents.push((path.to_owned(), v.clone()));
        }
    }
    by_ns
        .into_iter()
        .map(|(ns, contents)| {
            let root = Nbt::Compound(vec![
                ("data".into(), Nbt::Compound(vec![("contents".into(), Nbt::Compound(contents))])),
                ("DataVersion".into(), Nbt::Int(crate::chunk::DATA_VERSION)),
            ]);
            crate::save::Job::Dat {
                path: world.join("data").join(ns).join("command_storage.dat"),
                nbt: crate::nbtio::encode_root(&root),
                backup: false,
            }
        })
        .collect()
}

/// Target of `data`: block, entity or storage.
#[derive(Debug, Clone)]
pub enum Acc {
    Block([i32; 3]),
    Entity(E),
    Storage(String),
    /// Another player of the list: its data read with it installed when the command named it
    /// (written from the server's own fields); a player's data is never written.
    OtherPlayer(E, Nbt),
}

impl Server {
    /// NBT of a block entity as the game saves it now (a furnace's or brewing stand's live
    /// state included), `None` without a block entity.
    pub fn data_of_block(&self, p: [i32; 3]) -> Option<Nbt> {
        let mut n = self.live_block_data(p)?;
        crate::nbtio::remove(&mut n, "keepPacked");
        Some(n)
    }

    /// Rewrites a block entity (position and id kept) and marks it changed then its block, like
    /// the game: neighbouring comparators reread the signal, the broadcast sends the block, then
    /// the update tag of the kinds that have one.
    pub fn set_block_data(&mut self, p: [i32; 3], n: Nbt) {
        self.load_block_data(p, n);
        self.container_changed(p);
        self.mark_block_changed(p);
    }

    /// Loading the data of a block entity: the given NBT replaces
    /// everything (position and id kept), then the type's own loading effects
    /// (command block: default values, switch to automatic which schedules a tick).
    pub(crate) fn load_block_data(&mut self, p: [i32; 3], mut n: Nbt) {
        let Some(old) = self.be_get(p).cloned() else { return };
        for k in ["id", "x", "y", "z"] {
            if let Some(v) = old.get(k) {
                crate::nbtio::set(&mut n, k, v.clone());
            }
        }
        crate::loot::be::settle_read(&mut n);
        self.resolve_sign(p, &mut n);
        if let Some(be) = self.be_get_mut(p) {
            *be = n;
        }
        self.reload_live_be(p);
        self.tech_loaded(p); // G6-F14: loading defaults of the game master blocks
        let was_auto = crate::nbtio::int(&old, "auto").is_some_and(|v| v != 0);
        self.cmdblock_loaded(p, was_auto);
        self.be_ticks_reloaded(p, &old); // G6-F01: campfire, jukebox
    }

    /// `block_entity_data` to the client at once (network form: without id or position), for
    /// the command block's screen. A changed block entity marks its block instead
    /// (`mark_block_changed`): sent at once as well, its data would go twice.
    pub fn send_block_entity(&self, p: [i32; 3]) {
        let Some(be) = self.be_get(p) else { return };
        let id = be.get("id").and_then(Nbt::as_str);
        let Some(kind) = self.data.block_entity_types().and_then(|r| id.and_then(|id| r.id(id))) else {
            return;
        };
        let mut nbt = be.clone();
        for k in ["id", "x", "y", "z", "keepPacked"] {
            crate::nbtio::remove(&mut nbt, k);
        }
        let _ = self.send(Event::BlockEntityData { pos: p, kind: kind as i32, nbt: Some(nbt) });
    }

    fn acc_of(&mut self, s: &Src, p: &Parsed, seg: &Seg, kind: &str, arg: &str) -> Result<Acc, Fail> {
        let a = p.arg(seg, arg).unwrap_or_default();
        Ok(match kind {
            "block" => {
                let pos = self.loaded_pos(s, &a)?;
                if self.be_get(pos).is_none() {
                    return Err(Fail(tr!("commands.data.block.invalid")));
                }
                Acc::Block(pos)
            }
            "entity" => match self.arg_entity(s, &a, false)? {
                e @ E::OtherPlayer(_) => Acc::OtherPlayer(e, self.readable_entity_data(e)),
                e => Acc::Entity(e),
            },
            _ => Acc::Storage(args::id(&a)),
        })
    }

    fn acc_get(&self, a: &Acc) -> Nbt {
        match a {
            Acc::Block(p) => self.data_of_block(*p).unwrap_or(Nbt::Compound(Vec::new())),
            Acc::Entity(e) => self.entity_data(*e),
            Acc::Storage(id) => self.cmd.storage.get(id).cloned().unwrap_or(Nbt::Compound(Vec::new())),
            Acc::OtherPlayer(_, data) => data.clone(),
        }
    }

    /// The target's data read in place when it can be: a storage, or a block entity with no
    /// live state to write in; an entity's data is built for the read. The former path
    /// (`RUSTCRAFT_OPT_DATABORROW=0`) copies it for every read.
    fn acc_view(&self, a: &Acc) -> Cow<'_, Nbt> {
        if !self.cmd.paths.data_borrow {
            return Cow::Owned(self.acc_get(a));
        }
        match a {
            Acc::Block(p) => self.block_data_view(*p).unwrap_or(Cow::Borrowed(&EMPTY_COMPOUND)),
            Acc::Entity(e) => Cow::Owned(self.entity_data(*e)),
            Acc::Storage(id) => Cow::Borrowed(self.cmd.storage.get(id).unwrap_or(&EMPTY_COMPOUND)),
            Acc::OtherPlayer(_, data) => Cow::Owned(data.clone()),
        }
    }

    /// `data_of_block` read in place when it is the stored block entity itself: no live furnace
    /// or brewing stand to write in, no field of a sign to add, no `keepPacked` to drop.
    pub(crate) fn block_data_view(&self, p: [i32; 3]) -> Option<Cow<'_, Nbt>> {
        let be = self.be_get(p)?;
        let rewritten = be.get("keepPacked").is_some()
            || self.life.furnaces.contains_key(&p)
            || self.life.brewers.contains_key(&p)
            || crate::solo_packets::sign_lacks_fields(be);
        if rewritten { self.data_of_block(p).map(Cow::Owned) } else { Some(Cow::Borrowed(be)) }
    }

    /// Edits the target's data with `edit` (number of values changed): a storage in place
    /// (`storage_edit_in_place`), otherwise a copy written back. Nothing changed is
    /// `commands.data.merge.failed` unless the edit gave its own error; a failed edit of a
    /// storage keeps what it created, like the game's.
    fn data_edit(&mut self, acc: &Acc, edit: impl FnOnce(&mut Nbt) -> Result<usize, Fail>) -> Result<usize, Fail> {
        if let Acc::Storage(id) = acc
            && self.cmd.paths.data_borrow
        {
            return self.storage_edit_in_place(id, edit);
        }
        let mut data = self.acc_get(acc);
        match edit(&mut data) {
            Ok(n) if n > 0 => {
                self.acc_set(acc, data)?;
                Ok(n)
            }
            failed => {
                self.keep_failed_storage_edit(acc, data);
                Err(failed.err().unwrap_or_else(|| Fail(tr!("commands.data.merge.failed"))))
            }
        }
    }

    /// `data_edit` of a storage on the stored compound itself (a fresh empty one for a missing
    /// identifier): no copy of it, so an edit costs its path, not the storage's size. A success
    /// is written like `storage_put` (an emptied identifier removed, its namespace to save); a
    /// failure keeps what it created, except a fresh compound, thrown away.
    pub(crate) fn storage_edit_in_place(
        &mut self,
        id: &str,
        edit: impl FnOnce(&mut Nbt) -> Result<usize, Fail>,
    ) -> Result<usize, Fail> {
        let existed = self.cmd.storage.contains_key(id);
        if !existed {
            self.cmd.storage.insert(id.to_owned(), Nbt::Compound(Vec::new()));
        }
        let Some(data) = self.cmd.storage.get_mut(id) else { return Err(Fail(tr!("commands.data.merge.failed"))) };
        let edited = edit(data);
        let emptied = matches!(data, Nbt::Compound(f) if f.is_empty());
        match edited {
            Ok(n) if n > 0 => {
                if emptied {
                    self.cmd.storage.remove(id);
                }
                let ns = storage_namespace(id);
                if !self.cmd.storage_dirty.contains(ns) {
                    self.cmd.storage_dirty.insert(ns.to_owned());
                }
                Ok(n)
            }
            failed => {
                if !existed {
                    self.cmd.storage.remove(id);
                }
                Err(failed.err().unwrap_or_else(|| Fail(tr!("commands.data.merge.failed"))))
            }
        }
    }

    /// `data merge`: a merge that changes nothing fails.
    fn data_merge(&mut self, acc: &Acc, add: &Nbt) -> Result<(), Fail> {
        check_depth(add, 0)?;
        if !self.cmd.paths.merge_changed {
            // Former path: a merged copy compared whole with the data.
            let old = self.acc_get(acc);
            let mut new = old.clone();
            merge(&mut new, add);
            if crate::items::nbt_eq(&old, &new) {
                return Err(Fail(tr!("commands.data.merge.failed")));
            }
            return self.acc_set(acc, new);
        }
        self.data_edit(acc, |data| Ok(usize::from(merge_if_changes(data, add)))).map(|_| ())
    }

    /// Comparable entity data (the write without id; player: held item `SelectedItem`).
    pub fn entity_data(&self, e: E) -> Nbt {
        let mut n = self.ent_nbt(e);
        crate::nbtio::remove(&mut n, "id");
        if e == E::Player
            && let Some(Some(st)) = self.slots.get(36 + self.held as usize)
        {
            crate::nbtio::set(&mut n, "SelectedItem", st.to_nbt(None));
        }
        n
    }

    /// [`Server::entity_data`] of any entity; another player is read with it installed (its data
    /// is written from the server's own fields).
    pub(crate) fn readable_entity_data(&mut self, e: E) -> Nbt {
        match e {
            E::OtherPlayer(_) => self.on_player(e, |sv| sv.entity_data(E::Player)).unwrap_or(Nbt::Compound(Vec::new())),
            _ => self.entity_data(e),
        }
    }

    fn acc_set(&mut self, a: &Acc, n: Nbt) -> Result<(), Fail> {
        match a {
            Acc::Block(p) => self.set_block_data(*p, n),
            Acc::Entity(e) => {
                if *e == E::Player {
                    return Err(Fail(tr!("commands.data.entity.invalid")));
                }
                self.ent_set_nbt(*e, &n);
            }
            Acc::OtherPlayer(..) => return Err(Fail(tr!("commands.data.entity.invalid"))),
            Acc::Storage(id) => self.storage_put(id, n),
        }
        Ok(())
    }

    /// Storage written like the game: an empty compound removes the identifier; only the
    /// identifier's namespace is marked to save.
    pub(crate) fn storage_put(&mut self, id: &str, n: Nbt) {
        if matches!(&n, Nbt::Compound(f) if f.is_empty()) {
            self.cmd.storage.remove(id);
        } else {
            self.cmd.storage.insert(id.to_owned(), n);
        }
        self.cmd.storage_dirty.insert(storage_namespace(id).to_owned());
    }

    /// A storage edit that failed after changing its copy: the game edits the stored compound
    /// itself, so what the edit created stays (in memory, unsaved until the namespace is
    /// written for another reason). An identifier that did not exist was a fresh compound,
    /// thrown away.
    fn keep_failed_storage_edit(&mut self, acc: &Acc, data: Nbt) {
        if let Acc::Storage(id) = acc
            && let Some(stored) = self.cmd.storage.get_mut(id)
        {
            *stored = data;
        }
    }

    fn acc_modified(&self, a: &Acc) -> Component {
        match a {
            Acc::Block(p) => tr!("commands.data.block.modified", p[0], p[1], p[2]),
            Acc::Entity(e) | Acc::OtherPlayer(e, _) => tr!("commands.data.entity.modified", self.ent_display(*e)),
            Acc::Storage(id) => tr!("commands.data.storage.modified", id.clone()),
        }
    }

    fn acc_print(&self, a: &Acc, v: &Nbt) -> Component {
        let pretty = snbt::pretty(v);
        match a {
            Acc::Block(p) => tr!("commands.data.block.query", p[0], p[1], p[2], pretty),
            Acc::Entity(e) | Acc::OtherPlayer(e, _) => tr!("commands.data.entity.query", self.ent_display(*e), pretty),
            Acc::Storage(id) => tr!("commands.data.storage.query", id.clone(), pretty),
        }
    }

    /// Data source of `execute if data` and `function … with` (block, entity, storage), read in
    /// place when it can be (`acc_view`).
    pub fn data_source(&mut self, s: &Src, p: &Parsed, seg: &Seg, kind: &str) -> Result<Cow<'_, Nbt>, Fail> {
        let acc = self.acc_of(s, p, seg, kind, "source")?;
        Ok(self.acc_view(&acc))
    }

    /// `execute if items`: number of matching items.
    pub fn count_items(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> Result<i32, Fail> {
        let pred = super::itempred::ItemPred::parse(&p.arg(seg, "item_predicate").unwrap_or_default());
        let slots = self.slot_arg(&p.arg(seg, "slots").unwrap_or_default())?;
        // Source like `/item … from`: entities (at least one) or loaded container; slots of the
        // range that each target owns, through the same slot table as `item` and `loot`
        // (cmds_s9b, mob equipment included).
        let kind = item_source_kind(seg);
        if kind == "entity" {
            // Entities of every world, each counted where it lives (`entity_worlds.rs`).
            let found = self.step_entities_required(s, &p.arg(seg, "source").unwrap_or_default())?;
            let counts = self.read_found(&found, |sv, e| match e {
                // Another player's slots are the server's own once it is installed. A slot source also
                // names the entity that runs the command: nobody is installed for it.
                E::OtherPlayer(_) if matches!(slots, SlotArg::Range(_)) => sv
                    .on_player(e, |x| x.items_matching(s, &Holder::Ents(vec![E::Player]), &pred, &slots))
                    .unwrap_or(0),
                _ => sv.items_matching(s, &Holder::Ents(vec![e]), &pred, &slots),
            });
            return Ok(counts.into_iter().sum());
        }
        let h = self.item_target(s, p, seg, kind, "source")?;
        Ok(self.items_matching(s, &h, &pred, &slots))
    }

    /// Number of items matching `pred` in the slots of `h` that `slots` names.
    fn items_matching(&mut self, s: &Src, h: &Holder, pred: &super::itempred::ItemPred, slots: &SlotArg) -> i32 {
        let mut total = 0;
        if let SlotArg::Source(source, _) = slots {
            let stacks = self.slot_source_copies(s, h, source);
            return stacks.iter().flatten().filter(|st| self.item_pred_test(pred, st)).map(|st| st.count).sum();
        }
        let mut view = super::cmds_s9b::SlotView::default();
        for slot in self.holder_slots(h, slots.range()).into_iter().flat_map(|(_, v)| v) {
            // A read of the slot: a sealed loot container draws its loot (`if slots` does not).
            if let Some(st) = self.command_slot_read(slot, &mut view).filter(|st| self.item_pred_test(pred, st)) {
                total += st.count;
            }
        }
        total
    }

    /// `execute if|unless slots`: number of slots of the range that the source owns (empty ones
    /// included), same sources as `count_items`.
    pub fn count_slots(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> Result<i32, Fail> {
        let slots = self.slot_arg(&p.arg(seg, "slots").unwrap_or_default())?;
        let kind = item_source_kind(seg);
        let owned = |sv: &mut Server, h: &Holder| match &slots {
            SlotArg::Source(source, _) => sv.slot_source_len(s, h, source),
            SlotArg::Range(name) => sv.holder_slots(h, name).iter().map(|(_, v)| v.len() as i32).sum::<i32>(),
        };
        if kind == "entity" {
            let found = self.step_entities_required(s, &p.arg(seg, "source").unwrap_or_default())?;
            return Ok(self.read_found(&found, |sv, e| owned(sv, &Holder::Ents(vec![e]))).into_iter().sum());
        }
        let h = self.item_target(s, p, seg, kind, "source")?;
        Ok(owned(self, &h))
    }

    /// `compute float|integer <provider>` of `data modify`: value of the provider read safely
    /// (0 on an arithmetic error or a value that is not finite).
    pub(crate) fn compute_number(
        &mut self,
        s: &Src,
        p: &Parsed,
        seg: &Seg,
        ctx_kind: &str,
        float: bool,
    ) -> Result<Nbt, Fail> {
        let (_, v) = self.compute_eval(s, p, seg, ctx_kind, float)?;
        Ok(if float {
            Nbt::Float(v.ok().map(|x| x as f32).filter(|x| x.is_finite()).unwrap_or(0.0))
        } else {
            Nbt::Int(v.map_or(0, |x| x as i32))
        })
    }

    /// Value of a numeric provider (registry id or inline content) in the loot context of a
    /// command: entity and position of the source; `block`: state and block entity of the
    /// position; `entity`: the target. Random draw of the world. Gives the registry id when
    /// the provider is named, and the unchecked value (an integer or a float, exact in a
    /// double; `Err`: text of the arithmetic error), shared by `data modify` and `/compute`.
    pub(crate) fn compute_eval(
        &mut self,
        s: &Src,
        p: &Parsed,
        seg: &Seg,
        ctx_kind: &str,
        float: bool,
    ) -> Result<(Option<String>, crate::loot::Arith<f64>), Fail> {
        let reg = provider_registry(float);
        let text = p.arg(seg, "provider").unwrap_or_default();
        let t = text.trim();
        let (name, provider) = if t.starts_with('{') || t.starts_with('[') {
            let n = snbt::parse(t).map_err(|_| Fail(tr!("argument.resource_or_id.failed_to_parse", t.to_owned())))?;
            let v = super::cmds_s9b::nbt_to_json(&n);
            // The game decodes the content as soon as the argument is read and refuses what it cannot read.
            let exists = |r: &str, id: &str| self.life.pack.get(r, &args::id(id)).is_some();
            if !provider_direct_ok(&v, float, &exists) {
                return Err(Fail(tr!("argument.resource_or_id.failed_to_parse", t.to_owned())));
            }
            (None, v)
        } else {
            let id = args::id(t);
            if self.life.pack.get(reg, &id).is_none() {
                return Err(Fail(tr!("argument.resource_or_id.no_such_element", id, reg.to_owned())));
            }
            (Some(id.clone()), serde_json::Value::String(id))
        };
        let target = match ctx_kind {
            "entity" => Some(self.arg_entity(s, &p.arg(seg, "computeTarget").unwrap_or_default(), false)?),
            _ => None,
        };
        let state = match ctx_kind {
            "block" => {
                let pos = self.loaded_pos(s, &p.arg(seg, "computePos").unwrap_or_default())?;
                Some((self.get(pos), self.live_block_data(pos)))
            }
            _ => None,
        };
        let block = state.as_ref().map(|(st, _)| {
            let name = self.data.block_of(*st).map_or("minecraft:air", |b| b.name.as_str());
            (name, crate::loot::BlockProps::of_state(&self.data, *st))
        });
        let (tags, data) = (&self.block_tags, &self.data);
        let tag_fn = |tag: &str, name: &str| {
            let b = data.block_id(name).unwrap_or(u32::MAX);
            tags.get(tag.trim_start_matches('#')).is_some_and(|v| v.binary_search(&b).is_ok())
        };
        let mut rng = self.life.rng;
        let value = {
            use crate::progress::pred::{Ctx as PCtx, Who};
            let world = self.loot_world_with_entities(PCtx {
                this: s.entity.map(Who::E),
                origin: Some(s.pos),
                target: target.map(Who::E),
                block: state.as_ref().map(|(st, _)| *st),
                ..Default::default()
            });
            let loot = crate::loot::Loot { pack: &self.life.pack, items: &self.life.items, block_tag: &tag_fn };
            let ctx = crate::loot::Ctx {
                block,
                block_entity: state.as_ref().and_then(|(_, be)| be.as_ref()),
                world: Some(&world),
                ..Default::default()
            };
            if float {
                loot.float_checked(&provider, &ctx, &mut rng).map(f64::from)
            } else {
                loot.int_checked(&provider, &ctx, &mut rng).map(f64::from)
            }
        };
        self.life.rng = rng;
        Ok((name, value))
    }

    /// Commands `data`, `item`, `loot`.
    pub(crate) fn cmd_data(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let w: Vec<&str> = seg.path.iter().map(String::as_str).collect();
        let op = w.get(1).copied().unwrap_or("");
        let kind = w.get(2).copied().unwrap_or("");
        if op == "modify" {
            return self.data_modify(s, p, seg, kind, &w);
        }
        let acc = self.acc_of(s, p, seg, kind, "target")?;
        match op {
            "get" => self.data_get(s, p, seg, &acc),
            "merge" => {
                let add = snbt::parse(&p.arg(seg, "nbt").unwrap_or_default())
                    .map_err(|_| Fail(tr!("argument.nbt.expected.compound")))?;
                self.data_merge(&acc, &add)?;
                self.ok_with(s, |sv| sv.acc_modified(&acc));
                Ok(1)
            }
            "remove" => {
                let path = p.arg(seg, "path").unwrap_or_default();
                let n = self.data_edit(&acc, |data| Ok(path_remove(data, &path)))?;
                self.ok_with(s, |sv| sv.acc_modified(&acc));
                Ok(n as i32)
            }
            _ => Err(Fail(tr!("command.unknown.command"))),
        }
    }

    /// `data get`: the whole data, or the value at a path (its size, or its number scaled). The
    /// data is read in place and its text is written only when someone receives it.
    fn data_get(&mut self, s: &Src, p: &Parsed, seg: &Seg, acc: &Acc) -> R {
        let wanted = self.feedback_wanted(s);
        let (result, msg) = {
            let data = self.acc_view(acc);
            match p.arg(seg, "path") {
                None => (1, wanted.then(|| self.acc_print(acc, &data))),
                Some(path) => {
                    let found = path_find_ref(&data, &path)?;
                    if found.len() > 1 {
                        return Err(Fail(tr!("commands.data.get.multiple")));
                    }
                    let v = &found[0];
                    match p.arg(seg, "scale") {
                        Some(sc) => {
                            let scale: f64 = sc.parse().unwrap_or(1.0);
                            let Some(x) = as_f64(v) else { return Err(Fail(tr!("commands.data.get.invalid", path))) };
                            let r = floor_to_i32(x * scale);
                            (r, wanted.then(|| self.acc_scaled_get(acc, path, scale, r)))
                        }
                        None => (data_get_result(v), wanted.then(|| self.acc_print(acc, v))),
                    }
                }
            }
        };
        self.ok_built(s, msg);
        Ok(result)
    }

    fn acc_scaled_get(&self, a: &Acc, path: String, scale: f64, r: i32) -> Component {
        let sc = text::f2(scale);
        match a {
            Acc::Block(b) => tr!("commands.data.block.get", path, b[0], b[1], b[2], sc, r),
            Acc::Entity(e) | Acc::OtherPlayer(e, _) => tr!("commands.data.entity.get", path, self.ent_display(*e), sc, r),
            Acc::Storage(id) => tr!("commands.data.storage.get", path, id.clone(), sc, r),
        }
    }

    /// `data modify`: the source is read whole (its own target, its path, the text cut from it, the
    /// draw of a number) before the target of kind `kind` is looked up, so its errors come first.
    fn data_modify(&mut self, s: &Src, p: &Parsed, seg: &Seg, kind: &str, w: &[&str]) -> R {
        // Path: data modify <kind> <target> <targetPath> <op> [<index>] <source…>
        let opi = w.iter().position(|x| matches!(*x, "set" | "merge" | "append" | "prepend" | "insert")).unwrap_or(0);
        let op = w.get(opi).copied().unwrap_or("set");
        let src_i = if op == "insert" { opi + 2 } else { opi + 1 };
        let how = w.get(src_i).copied().unwrap_or("value");
        let values: Vec<Nbt> = match how {
            "value" => vec![
                snbt::parse(&p.arg(seg, "value").unwrap_or_default())
                    .map_err(|_| Fail(tr!("argument.nbt.invalid", "")))?,
            ],
            "from" | "string" => {
                let kind = w.get(src_i + 1).copied().unwrap_or("storage");
                let sacc = self.acc_of(s, p, seg, kind, "source")?;
                let data = self.acc_view(&sacc);
                // Only the values the path reaches are copied.
                let mut vals = match p.arg(seg, "sourcePath") {
                    Some(sp) => path_find(&data, &sp)?,
                    None => vec![data.into_owned()],
                };
                if how == "string" {
                    let start: Option<i32> = p.arg(seg, "start").and_then(|v| v.parse().ok());
                    let end: Option<i32> = p.arg(seg, "end").and_then(|v| v.parse().ok());
                    let mut out = Vec::new();
                    for v in vals {
                        let t = match &v {
                            Nbt::String(x) => x.clone(),
                            Nbt::Compound(_)
                            | Nbt::List(_)
                            | Nbt::ByteArray(_)
                            | Nbt::IntArray(_)
                            | Nbt::LongArray(_) => {
                                return Err(Fail(tr!("commands.data.modify.expected_value", snbt::to_snbt(&v))));
                            }
                            n => snbt::to_snbt(n),
                        };
                        let part = utf16_substring(&t, start, end)
                            .map_err(|(a, b)| Fail(tr!("commands.data.modify.invalid_substring", a, b)))?;
                        out.push(Nbt::String(part));
                    }
                    vals = out;
                }
                vals
            }
            "compute" => {
                let ctx_kind = w.get(src_i + 1).copied().unwrap_or("default");
                // `… compute <context> [<position>|<target>] float|integer <provider>`.
                let float = w[src_i..].contains(&"float");
                vec![self.compute_number(s, p, seg, ctx_kind, float)?]
            }
            _ => return Err(Fail(tr!("command.failed"))),
        };
        let acc = self.acc_of(s, p, seg, kind, "target")?;
        let path = p.arg(seg, "targetPath").unwrap_or_default();
        let index: i32 = p.arg(seg, "index").and_then(|v| v.parse().ok()).unwrap_or(0);
        let merge_changed = self.cmd.paths.merge_changed;
        let n = self.data_edit(&acc, |data| match op {
            "set" => match values.last().cloned() {
                Some(last) => path_set(data, &path, last),
                None => Ok(0),
            },
            "merge" => path_merge(data, &path, &values, merge_changed),
            "append" => path_insert(data, &path, -1, &values),
            "prepend" => path_insert(data, &path, 0, &values),
            _ => path_insert(data, &path, index, &values),
        })?;
        self.ok_with(s, |sv| sv.acc_modified(&acc));
        Ok(n as i32)
    }
}

/// Registry of a context numeric provider.
fn provider_registry(float: bool) -> &'static str {
    if float { "context_float_provider" } else { "context_int_provider" }
}

/// Numeric provider written inline, as the game's decoder accepts it: a number, or a
/// compound whose `type` is known and whose required fields are present and readable (nested
/// providers are checked in turn; conditions, targets, attributes and paths
/// are only checked for presence). `exists(registry, id)`: element of the data registry.
fn provider_direct_ok(v: &serde_json::Value, float: bool, exists: &dyn Fn(&str, &str) -> bool) -> bool {
    use serde_json::Value;
    let o = match v {
        Value::Number(_) | Value::Bool(_) => return true,
        Value::Object(o) => o,
        _ => return false,
    };
    let Some(ty) = o.get("type").and_then(Value::as_str) else { return false };
    let ty = args::id(ty);
    let Some(ty) = ty.strip_prefix("minecraft:") else { return false };
    // Nested provider: existing registry reference, or inline content.
    let holder = |x: &Value, f: bool| match x {
        Value::String(id) => exists(provider_registry(f), id),
        _ => provider_direct_ok(x, f, exists),
    };
    let req = |k: &str, f: bool| o.get(k).is_some_and(|x| holder(x, f));
    let opt = |k: &str, f: bool| o.get(k).is_none_or(|x| holder(x, f));
    let present = |k: &str| o.contains_key(k);
    let string = |k: &str| o.get(k).is_some_and(Value::is_string);
    // List of providers, or a single one (the `#…` tags of this registry do not exist).
    let set = |k: &str| match o.get(k) {
        Some(Value::Array(a)) => a.iter().all(|x| holder(x, float)),
        Some(x) => holder(x, float),
        None => false,
    };
    match ty {
        "constant" => o.get("value").is_some_and(|x| x.is_number() || x.is_boolean()),
        "abs" | "negate" => req("input", float),
        "ceil" | "cos" | "floor" | "round" | "sin" | "sqrt" | "truncate" if float => req("input", true),
        "from_int" if float => req("input", false),
        "from_float" if !float => req("input", true),
        "avg" | "max" | "min" | "mul" | "add" => set("inputs"),
        "length" if float => set("inputs"),
        "sub" | "mod" | "div" => req("left", float) && req("right", float),
        "floor_mod" | "floor_div" if !float => req("left", false) && req("right", false),
        "pow" => req("base", float) && req("exponent", float),
        "uniform" => req("min", float) && req("max", float),
        "binomial" if !float => req("n", false) && req("p", true),
        "conditional" => present("condition") && req("on_true", float) && opt("on_false", float),
        "number_dispatcher" => {
            let cases = match o.get("cases") {
                Some(Value::Array(a)) => {
                    a.iter().all(|c| c.get("condition").is_some() && c.get("value").is_some_and(|x| holder(x, float)))
                }
                _ => false,
            };
            cases && opt("default", float)
        }
        "weighted_list" => match o.get("distribution") {
            Some(Value::Array(a)) if !a.is_empty() => a.iter().all(|w| {
                w.get("data").is_some_and(|x| holder(x, float))
                    && w.get("weight").and_then(Value::as_f64).is_some_and(|x| x as i32 >= 0)
            }),
            _ => false,
        },
        "environment_attribute" if float => {
            o.get("attribute").and_then(Value::as_str).is_some_and(crate::env_attr::is_number)
        }
        "enchantment_level" if float => present("amount"),
        "storage" => string("storage") && string("path") && opt("fallback", float),
        "score" if !float => present("target") && string("score") && opt("fallback", false),
        _ => false,
    }
}

fn as_f64(v: &Nbt) -> Option<f64> {
    match v {
        Nbt::Float(f) => Some(f64::from(*f)),
        Nbt::Double(d) => Some(*d),
        Nbt::Byte(_) | Nbt::Short(_) | Nbt::Int(_) | Nbt::Long(_) => v.as_i64().map(|i| i as f64),
        _ => None,
    }
}

/// Slot ids designated by a slot name (the game's slot table: `contents` 0,
/// container 0-53, hotbar 0-8, inventory 9-35, Ender chest 200-226, mob inventory
/// 300-307, horse 500-514, hands 98-99, armor 100-103, body 105, saddle 106, horse chest and
/// cursor 499, crafting 500-503).
pub fn slot_ids(name: &str) -> Vec<i32> {
    const RANGES: [(&str, i32, i32); 7] = [
        ("container.", 0, 54),
        ("hotbar.", 0, 9),
        ("inventory.", 9, 27),
        ("enderchest.", 200, 27),
        ("mob.inventory.", 300, 8),
        ("horse.", 500, 15),
        ("player.crafting.", 500, 4),
    ];
    for &(prefix, offset, size) in &RANGES {
        let Some(rest) = name.strip_prefix(prefix) else { continue };
        if rest == "*" {
            return (offset..offset + size).collect();
        }
        if let Ok(i) = rest.parse::<i32>()
            && (0..size).contains(&i)
            && rest == i.to_string()
        {
            return vec![offset + i];
        }
    }
    match name {
        "contents" => vec![0],
        "weapon" | "weapon.mainhand" => vec![98],
        "weapon.offhand" => vec![99],
        "weapon.*" => vec![98, 99],
        "armor.head" => vec![103],
        "armor.chest" => vec![102],
        "armor.legs" => vec![101],
        "armor.feet" => vec![100],
        "armor.body" => vec![105],
        "armor.*" => vec![103, 102, 101, 100, 105],
        "saddle" => vec![106],
        "horse.chest" | "player.cursor" => vec![499],
        _ => Vec::new(),
    }
}

/// Kind of source of `execute if|unless items|slots`: the word that follows `items` or `slots`
/// in the path (`block` or `entity`).
fn item_source_kind(seg: &Seg) -> &str {
    let at = seg.path.iter().position(|w| w == "items" || w == "slots");
    at.and_then(|i| seg.path.get(i + 1)).map_or("", String::as_str)
}

/// Equipment slot of a mob (hand, other hand, feet, legs, chest, head, body, saddle)
/// for a slot id.
pub(crate) fn equipment_index(id: i32) -> Option<usize> {
    Some(match id {
        98 => 0,
        99 => 1,
        100..=103 => (id - 98) as usize,
        105 => 6,
        106 => 7,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let mut n = snbt::parse("{a:{b:[1,2,3]},c:[{x:1},{x:2}]}").unwrap();
        assert_eq!(path_get(&n, "a.b[1]"), vec![Nbt::Int(2)]);
        assert_eq!(path_get(&n, "a.b[-1]"), vec![Nbt::Int(3)]);
        assert_eq!(path_get(&n, "c[{x:2}].x"), vec![Nbt::Int(2)]);
        assert_eq!(path_get(&n, "c[].x").len(), 2);
        assert_eq!(path_set(&mut n, "a.d.e", Nbt::Int(5)).unwrap(), 1);
        assert_eq!(path_get(&n, "a.d.e"), vec![Nbt::Int(5)]);
        assert_eq!(path_set(&mut n, "a.d.e", Nbt::Int(5)).unwrap(), 0);
        assert_eq!(path_remove(&mut n, "c[0]"), 1);
        assert_eq!(path_get(&n, "c[].x"), vec![Nbt::Int(2)]);
        assert_eq!(path_insert(&mut n, "a.b", 0, &[Nbt::Int(0)]).unwrap(), 1);
        assert_eq!(path_get(&n, "a.b[0]"), vec![Nbt::Int(0)]);
        let mut m = snbt::parse("{a:{x:1}}").unwrap();
        merge(&mut m, &snbt::parse("{a:{y:2},b:3}").unwrap());
        assert_eq!(path_get(&m, "a.y"), vec![Nbt::Int(2)]);
    }

    fn msg(f: Fail) -> String {
        format!("{:?}", f.0)
    }

    /// `execute store … byte|short|int` of a real beyond the 32-bit range: saturated to the int
    /// range first, then narrowed, like the game. Before: the low bits of the 64-bit value
    /// (5e9 stored as 705032704; 3e9 as a byte, 0 instead of -1).
    #[test]
    fn stored_reals_saturate_to_int_before_narrowing() {
        assert_eq!(numeric("int", 5e9), Nbt::Int(i32::MAX));
        assert_eq!(numeric("int", -5e9), Nbt::Int(i32::MIN));
        assert_eq!(numeric("int", f64::NAN), Nbt::Int(0));
        assert_eq!(numeric("short", 5e9), Nbt::Short(-1));
        assert_eq!(numeric("byte", 3e9), Nbt::Byte(-1));
        assert_eq!(numeric("byte", -3e9), Nbt::Byte(0));
        assert_eq!(numeric("short", 70000.7), Nbt::Short(4464));
        assert_eq!(numeric("long", 5e9), Nbt::Long(5_000_000_000));
    }

    /// `data modify … string` bounds count UTF-16 units, like the game's strings: an emoji counts
    /// two. Before: counted in characters ("a😀b" had 3, `end=4` was refused, `end=2` took the
    /// whole emoji).
    #[test]
    fn substring_bounds_count_utf16_units() {
        let t = "a😀b";
        assert_eq!(utf16_substring(t, Some(0), Some(4)).as_deref(), Ok("a😀b"));
        assert_eq!(utf16_substring(t, Some(1), Some(3)).as_deref(), Ok("😀"));
        assert_eq!(utf16_substring(t, Some(-1), None).as_deref(), Ok("b"));
        // A cut pair: its half stays as one replacement unit.
        assert_eq!(utf16_substring(t, Some(0), Some(2)).as_deref(), Ok("a\u{FFFD}"));
        assert_eq!(utf16_substring(t, Some(0), Some(5)), Err((0, 5)));
        assert_eq!(utf16_substring(t, Some(3), Some(2)), Err((3, 2)));
        assert_eq!(utf16_substring(t, Some(-5), None), Err((-1, 4)));
    }

    /// Index and "all" on typed arrays (read, set, remove, insert).
    #[test]
    fn typed_array_paths() {
        let mut n = snbt::parse("{UUID:[I;1,2,3,4],B:[B;1b],L:[L;5L]}").unwrap();
        assert_eq!(path_get(&n, "UUID[0]"), vec![Nbt::Int(1)]);
        assert_eq!(path_get(&n, "UUID[-1]"), vec![Nbt::Int(4)]);
        assert_eq!(path_get(&n, "UUID[]").len(), 4);
        assert_eq!(path_get(&n, "B[0]"), vec![Nbt::Byte(1)]);
        assert_eq!(path_set(&mut n, "UUID[0]", Nbt::Int(9)).unwrap(), 1);
        assert_eq!(path_set(&mut n, "UUID[0]", Nbt::Int(9)).unwrap(), 0);
        // Numeric conversion: truncated byte, real by floor.
        assert_eq!(path_set(&mut n, "B[0]", Nbt::Int(300)).unwrap(), 1);
        assert_eq!(path_get(&n, "B[0]"), vec![Nbt::Byte(44)]);
        assert_eq!(path_set(&mut n, "UUID[1]", Nbt::Double(-1.5)).unwrap(), 1);
        assert_eq!(path_get(&n, "UUID[1]"), vec![Nbt::Int(-2)]);
        // Long from a single-precision float: truncation (the game), not the floor.
        assert_eq!(path_set(&mut n, "L[0]", Nbt::Float(-1.5)).unwrap(), 1);
        assert_eq!(path_get(&n, "L[0]"), vec![Nbt::Long(-1)]);
        // Non-numeric value refused.
        assert_eq!(path_set(&mut n, "UUID[0]", Nbt::String("x".into())).unwrap(), 0);
        assert_eq!(path_remove(&mut n, "UUID[0]"), 1);
        assert_eq!(n.get("UUID"), Some(&Nbt::IntArray(vec![-2, 3, 4])));
        assert_eq!(path_insert(&mut n, "UUID", 0, &[Nbt::Byte(7)]).unwrap(), 1);
        assert_eq!(path_insert(&mut n, "UUID", 0, &[Nbt::String("x".into())]).unwrap(), 0);
        assert_eq!(n.get("UUID"), Some(&Nbt::IntArray(vec![7, -2, 3, 4])));
        assert_eq!(path_set(&mut n, "UUID[]", Nbt::Int(0)).unwrap(), 4);
        assert_eq!(n.get("UUID"), Some(&Nbt::IntArray(vec![0, 0, 0, 0])));
        assert_eq!(path_remove(&mut n, "UUID[]"), 4);
        assert_eq!(n.get("UUID"), Some(&Nbt::IntArray(vec![])));
        // Quirk of the game: `[]` on an empty array counts a change even if refused.
        assert_eq!(path_set(&mut n, "UUID[]", Nbt::String("x".into())).unwrap(), 1);
        assert_eq!(n.get("UUID"), Some(&Nbt::IntArray(vec![])));
    }

    /// Edge cases of `set` and the game's error messages.
    #[test]
    fn paths_set_and_messages() {
        let mut n = snbt::parse("{l:[],m:[{a:1}],e:[]}").unwrap();
        // `[]` on an empty list: one element added.
        assert_eq!(path_set(&mut n, "l[]", Nbt::Int(1)).unwrap(), 1);
        assert_eq!(n.get("l"), Some(&Nbt::List(vec![Nbt::Int(1)])));
        // `[{…}]` without a match in a non-empty list: nothing; empty list: the value added.
        assert_eq!(path_set(&mut n, "m[{a:2}]", Nbt::Int(5)).unwrap(), 0);
        assert_eq!(path_set(&mut n, "e[{a:2}]", Nbt::Int(5)).unwrap(), 1);
        assert_eq!(n.get("e"), Some(&Nbt::List(vec![Nbt::Int(5)])));
        // `name{…}` missing as the last node: nothing is created.
        assert_eq!(path_set(&mut n, "x{a:1}", Nbt::Int(1)).unwrap(), 0);
        assert!(n.get("x").is_none());
        // Parent not found: start of the path up to the empty node.
        let mut v = snbt::parse("{a:1}").unwrap();
        let e = msg(path_set(&mut v, "a.b.c", Nbt::Int(1)).unwrap_err());
        assert!(e.contains("nothing_found") && e.contains("\"a.b\""), "{e}");
        let e = msg(path_find(&snbt::parse("{a:{b:1}}").unwrap(), "a.c.d").unwrap_err());
        assert!(e.contains("\"a.c\"") && !e.contains("a.c.d"), "{e}");
        // Insertion index: the resolved index.
        let mut v = snbt::parse("{l:[1]}").unwrap();
        let e = msg(path_insert(&mut v, "l", -3, &[Nbt::Int(2)]).unwrap_err());
        assert!(e.contains("invalid_index") && (e.contains("Int(-1)") || e.contains("\"-1\"")), "{e}");
        let e = msg(path_insert(&mut v, "l", 5, &[Nbt::Int(2)]).unwrap_err());
        assert!(e.contains("invalid_index") && (e.contains("Int(5)") || e.contains("\"5\"")), "{e}");
        // `merge`: the missing target is created.
        for leafwise in [false, true] {
            let mut v = snbt::parse("{}").unwrap();
            assert_eq!(path_merge(&mut v, "a", &[snbt::parse("{x:1}").unwrap()], leafwise).unwrap(), 1);
            assert_eq!(path_get(&v, "a.x"), vec![Nbt::Int(1)]);
        }
    }

    /// Quirk of the game: all the `[]` of a path share the position of the last one.
    #[test]
    fn path_all_shared_position() {
        let n = snbt::parse("{a:[]}").unwrap();
        let e = msg(path_find(&n, "a[].b[].c").unwrap_err());
        assert!(e.contains("\"a[].b[]\""), "{e}");
        let e = msg(path_find(&snbt::parse("{a:{b:1}}").unwrap(), "a.c[].d").unwrap_err());
        assert!(e.contains("\"a.c\""), "{e}");
    }

    /// Inline providers: what the game's decoder accepts or refuses.
    #[test]
    fn inline_providers() {
        let exists = |r: &str, id: &str| r == "context_int_provider" && args::id(id) == "minecraft:known";
        let ok = |s: &str, f: bool| {
            provider_direct_ok(&super::super::cmds_s9b::nbt_to_json(&snbt::parse(s).unwrap()), f, &exists)
        };
        assert!(ok("{type:\"minecraft:constant\",value:7}", false));
        assert!(ok("{type:constant,value:1b}", true));
        assert!(!ok("{type:\"minecraft:nope\"}", false));
        assert!(!ok("{}", false));
        assert!(!ok("[1]", false));
        assert!(!ok("{type:constant}", false));
        assert!(!ok("{type:uniform,min:1}", true));
        assert!(ok("{type:uniform,min:1,max:{type:abs,input:known}}", false));
        assert!(!ok("{type:uniform,min:1,max:{type:abs,input:unknown}}", false));
        // Types specific to only one of the two registries.
        assert!(ok("{type:sqrt,input:2}", true));
        assert!(!ok("{type:sqrt,input:2}", false));
        assert!(ok("{type:floor_div,left:1,right:2}", false));
        assert!(!ok("{type:floor_div,left:1,right:2}", true));
        assert!(ok("{type:binomial,n:3,p:0.5}", false));
        assert!(ok("{type:from_float,input:1.5}", false));
        assert!(!ok("{type:from_float,input:known}", false));
        assert!(ok("{type:add,inputs:[1,2]}", false));
        assert!(ok("{type:add,inputs:1}", false));
        assert!(!ok("{type:add,inputs:[1,{type:nope}]}", false));
        assert!(ok("{type:weighted_list,distribution:[{data:1,weight:2}]}", false));
        assert!(!ok("{type:weighted_list,distribution:[]}", false));
        assert!(!ok("{type:weighted_list,distribution:[{data:1,weight:-1}]}", false));
        assert!(ok("{type:conditional,condition:{condition:\"minecraft:survives_explosion\"},on_true:1}", false));
        assert!(!ok("{type:conditional,on_true:1}", false));
        assert!(ok("{type:number_dispatcher,cases:[{condition:x,value:1}],default:2}", true));
        assert!(!ok("{type:storage,storage:\"t:t\"}", false));
        assert!(ok("{type:storage,storage:\"t:t\",path:\"a\",fallback:3}", false));
        assert!(ok("{type:score,target:this,score:s}", false));
        assert!(!ok("{type:score,target:this,score:s}", true));
        assert!(!ok("{type:\"other:constant\",value:1}", false));
    }

    #[test]
    fn entity_slots() {
        assert_eq!(slot_ids("weapon.mainhand"), vec![98]);
        assert_eq!(slot_ids("armor.*"), vec![103, 102, 101, 100, 105]);
        assert_eq!(slot_ids("contents"), vec![0]);
        assert_eq!(slot_ids("container.0"), vec![0]);
        assert_eq!(slot_ids("hotbar.*").len(), 9);
        assert_eq!(slot_ids("horse.chest"), vec![499]);
        assert!(slot_ids("container.54").is_empty());
        assert_eq!([98, 99, 100, 101, 102, 103, 105, 106].map(equipment_index), [0, 1, 2, 3, 4, 5, 6, 7].map(Some));
        assert_eq!(equipment_index(104), None);
    }
}
