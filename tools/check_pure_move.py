#!/usr/bin/env python3
"""Checks that a refactoring only MOVED Rust items between files.

    python -I tools/check_pure_move.py <base-rev> <old-file> <new-file>... [--rename old=new] [--ignore name]

`old-file` is read at `base-rev` (git show); the new files are read from the working tree
(the old file itself, slimmed down, belongs in that list). Every item of the old file (function,
struct, constant, macro, impl method, test...) must exist exactly as many times in the new files
with the same code: crate-internal visibility keywords (`pub(crate)`, `pub(super)`) and doc comments
(`///`) are ignored, everything else (statement order included) must be identical. A plain `pub` is
compared: it can widen an item to the public API of a library crate. The attributes of an `impl` or
inline `mod` block (`#[cfg(...)]`) go with every item inside it. Exit status 1 if an item is missing
or changed, or if a line is not understood (listed: no code is passed over without being compared).

`--rename old=new` accepts an item that kept its body under another name (for example `main=run`).
`--ignore name` skips an item that was restructured on purpose (it is listed, to be read by eye).
Items only present in the new files are listed (wrappers, new tests...) for a human to read.
"""

import re
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

VISIBILITY = r"(?:pub(?:\((?:crate|super|self|in\s+[\w:]+)\))?\s+)?"
QUALIFIERS = r'(?:default\s+)?(?:(?:const|async|unsafe|safe|extern(?:\s+"")?)\s+)*'
# Start of an item, matched on the code part of a line (see `scan`): keyword, `macro_rules!`, inner
# attribute or macro invocation.
ITEM = re.compile(
    r" *"
    + VISIBILITY
    + QUALIFIERS
    + r"(?:(fn|struct|enum|union|trait|type|const|static|mod|impl|use|extern)\b"
    + r"|(macro_rules)!|(#)!\[|((?:[A-Za-z_]\w*::)*[A-Za-z_]\w*)!\s*[({\[])"
)
NAMED = ("fn", "struct", "enum", "union", "trait", "type", "const", "static", "mod")
PLUMBING = ("use", "mod")  # imports and module declarations legitimately change
UNSUPPORTED = "?"
RAW_STRING = re.compile(r'(?<!\w)[bc]?r(#*)"')
CHAR = re.compile(r"'(?:\\(?:u\{[0-9a-fA-F_]*\}|x[0-9a-fA-F]{2}|.)|[^\\'])'")


def indent_of(line):
    return len(line) - len(line.lstrip(" "))


def scan(lines):
    """Lexes the lines, following strings, raw strings, character literals and nested block comments
    from one line to the next: for each line, (state at its start, state at its end, code part, text),
    a state being "code", "str", "raw" or "block", the code part the line without its comments and
    with its literals emptied (`""`, `''`) and the text the line without its comments only."""
    out, state, depth, hashes = [], "code", 0, 0
    for ln in lines:
        start, code, kept, k = state, [], [], 0
        while k < len(ln):
            k0, was = k, state
            if state == "block":
                if ln.startswith("*/", k):
                    depth, k = depth - 1, k + 2
                    state = "block" if depth else "code"
                elif ln.startswith("/*", k):
                    depth, k = depth + 1, k + 2
                else:
                    k += 1
            elif state == "str":
                if ln[k] == "\\":
                    k += 2
                elif ln[k] == '"':
                    state, k = "code", k + 1
                    code.append('"')
                else:
                    k += 1
            elif state == "raw":
                if ln.startswith('"' + "#" * hashes, k):
                    state, k = "code", k + 1 + hashes
                    code.append('"')
                else:
                    k += 1
            elif ln.startswith("//", k):
                break
            elif ln.startswith("/*", k):
                state, depth, k = "block", 1, k + 2
            elif m := RAW_STRING.match(ln, k):
                state, hashes, k = "raw", len(m.group(1)), m.end()
                code.append('"')
            elif ln[k] == '"':
                state, k = "str", k + 1
                code.append('"')
            elif ln[k] == "'" and (m := CHAR.match(ln, k)):
                k = m.end()
                code.append("''")
            else:
                code.append(ln[k])
                k += 1
            if was != "block" and state != "block":
                kept.append(ln[k0:k])
        out.append((start, state, "".join(code), "".join(kept)))
    return out


def item_end(info, i, closing=(";", "}")):
    """Last line of the item (or attribute) starting at line `i`: the first line after which every
    bracket opened since line `i` is closed and whose code ends with `closing`, outside any literal
    or comment. None if there is none (or a bracket closes more than was opened)."""
    depth = 0
    for k in range(i, len(info)):
        _, end, code, _ = info[k]
        depth += sum(map(code.count, "([{")) - sum(map(code.count, ")]}"))
        if depth < 0:
            return None
        if depth == 0 and end == "code" and code.rstrip().endswith(closing):
            return k
    return None


def normalize(lines, info):
    """Item text without doc comments and crate-internal visibility keywords (outside literals)."""
    out = []
    for ln, (start, _, _, _) in zip(lines, info):
        if start == "code" and ln.lstrip().startswith("///"):
            continue
        out.append(re.sub(r"^(\s*)pub\((?:crate|super)\) ", r"\1", ln) if start == "code" else ln)
    return "\n".join(out)


def kind_and_name(m, code):
    if m.group(1) in NAMED:
        name = re.match(r"\s+(?:mut\s+)?(\w+)", code[m.end(1) :])
        return m.group(1), name.group(1) if name else code.strip()
    if m.group(2):
        name = re.match(r"\s*(\w+)", code[m.end() :])
        return "macro_rules", name.group(1) if name else code.strip()
    if m.group(4):
        return "macro", m.group(4)
    return m.group(1) or "attr", code.strip()  # impl, use, extern, inner attribute


def parse(lines, info, indent=0, container="", first=1):
    """Items of a block of lines: (container, name, kind, text) for every item and every child of an
    `impl` or inline `mod` block (the block wrapper itself is not an item: its header, attributes
    included, is the container of its children). A line that is part of no item comes out as an
    UNSUPPORTED item named after its line number (`first` = number of the block's first line)."""
    items = []
    i, n = 0, len(lines)

    def unsupported(k, why):
        items.append((container, f"line {first + k}: {lines[k].strip()} ({why})", UNSUPPORTED, ""))

    while i < n:
        start, _, code, _ = info[i]
        if start in ("code", "block") and not code.strip():  # blank line, comment, doc comment
            i += 1
            continue
        attrs = []
        while i < n and info[i][0] == "code" and indent_of(lines[i]) == indent and info[i][2].lstrip().startswith("#["):
            k = item_end(info, i, ("]",))
            if k is None:
                break
            attrs += range(i, k + 1)
            i = k + 1
            while i < n and info[i][0] in ("code", "block") and not info[i][2].strip():
                i += 1  # doc comment, comment or blank line between the attributes and the item
        m = ITEM.match(info[i][2]) if i < n and info[i][0] == "code" and indent_of(lines[i]) == indent else None
        if not m:
            if i >= n:
                unsupported(attrs[0], "attribute without an item")
                break
            unsupported(i, "not understood")
            i += 1
            continue
        kind, name = kind_and_name(m, info[i][2])
        j = item_end(info, i, ("]",) if kind == "attr" else (";", "}"))
        if j is None:
            unsupported(i, "end not found")
            break
        sig = info[i][2].rstrip()
        if kind in ("impl", "mod") and sig.endswith("{") and info[i][1] == "code":
            name = info[i][3].strip().rstrip("{ ").removeprefix("pub ") if kind == "impl" else "mod"
            header = " ".join([info[r][3].strip() for r in attrs] + [name])
            inner = f"{container} > {header}" if container else header
            items += parse(lines[i + 1 : j], info[i + 1 : j], indent + 4, inner, first + i + 1)
        else:
            rows = attrs + list(range(i, j + 1))
            items.append((container, name, kind, normalize([lines[r] for r in rows], [info[r] for r in rows])))
        i = j + 1
    return items


def collect(texts):
    """{(container, name, kind): [item texts]} over (label, text) pairs; the name of an UNSUPPORTED
    line starts with the label of its file."""
    found = defaultdict(list)
    for label, text in texts:
        lines = text.split("\n")
        for container, name, kind, body in parse(lines, scan(lines)):
            found[(container, f"{label} {name}" if kind == UNSUPPORTED else name, kind)].append(body)
    return found


def rename_decl(body, kind, name, new_name):
    """Item text with the identifier of its declaration renamed (generic parameters or not)."""
    keyword = re.escape("macro_rules!" if kind == "macro_rules" else kind)
    pattern = rf"(\b{keyword}\s+(?:mut\s+)?){re.escape(name)}\b"
    return re.sub(pattern, lambda m: m.group(1) + new_name, body, count=1)


def compare(old_label, old_text, new_texts, renames, ignored):
    """(items moved unchanged, failures, lines not understood, items only in the new files). The
    copies expected under one key are summed over the old items mapped to it (two renames to the
    same name need two copies)."""
    old, new = collect([(old_label, old_text)]), collect(new_texts)

    def target(container, name):
        return (container, renames.get(name, name) if container == "" else name)

    expected, sources = defaultdict(Counter), defaultdict(list)
    for (container, name, kind), bodies in old.items():
        if kind in PLUMBING or kind == UNSUPPORTED or name in ignored:
            continue
        key = (*target(container, name), kind)
        if key[1] != name:
            bodies = [rename_decl(b, kind, name, key[1]) for b in bodies]
        expected[key].update(bodies)
        sources[key].append(name)
    same, failures = 0, []
    for key, want in expected.items():
        got = Counter(new.get(key, []))
        if got == want:
            same += len(sources[key])
        else:
            failures.append((key[0], ", ".join(sources[key]), want.total(), got.total()))
    unsupported = [name for (_, name, kind) in [*old, *new] if kind == UNSUPPORTED]
    mapped = {(*target(c, nm), kd) for c, nm, kd in old}
    added = sorted(k for k in new if k not in mapped and k[2] not in PLUMBING and k[2] != UNSUPPORTED)
    return same, failures, unsupported, added


def main(argv):
    renames, ignored = {}, set()
    args = []
    k = 0
    while k < len(argv):
        if argv[k] == "--rename":
            old_name, new_name = argv[k + 1].split("=")
            renames[old_name] = new_name
            k += 2
        elif argv[k] == "--ignore":  # restructured by hand: the reviewer reads it
            ignored.add(argv[k + 1])
            k += 2
        else:
            args.append(argv[k])
            k += 1
    base, old_path, new_paths = args[0], args[1], args[2:]
    old_text = subprocess.run(
        ["git", "show", f"{base}:{old_path}"], capture_output=True, text=True, encoding="utf-8", check=True
    ).stdout
    new_texts = [(p, Path(p).read_text(encoding="utf-8")) for p in new_paths]
    same, failures, unsupported, added = compare(f"{base}:{old_path}", old_text, new_texts, renames, ignored)
    print(f"{same} items moved unchanged; {len(failures)} missing or changed")
    for container, name, want, got in failures:
        why = "the code differs" if want == got else f"expected {want} copy(ies), found {got}"
        print(f"  FAIL {container or '<root>'}::{name}: {why}")
    for name in unsupported:
        print(f"  NOT UNDERSTOOD {name}")
    for container, name, kind in added:
        print(f"  new item {container or '<root>'}::{name} ({kind})")
    for name in sorted(ignored):
        print(f"  ignored (check by eye): {name}")
    return 1 if failures or unsupported else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
