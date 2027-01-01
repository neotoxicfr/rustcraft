"""Compares the packets of two records of a scene which has guests: every packet, both ways, to the last byte
(development tool, `tools/compare/README.md`).

    python -I tools/compare/diff_packets.py REFERENCE OURS [--client PROGRAM]

    --client PROGRAM     `scripted` of rc-client, built (`cargo build --release -p rc-client --example scripted`): names
                         the fields which differ and the types of packets never seen; without it, bytes only

A line of a record is `TICK n GUEST WAY PHASE TYPE BYTES`; WAY is `<` from the server, `>` from the client, TICK the one
which made the packet or took it in. The other lines are compared by `diff_state.py`.

Each packet of the game is paired with one of ours of the same type, about the same thing (entity, chunk, block):
the same bytes in the same tick first, then the same bytes in another tick, then what is left of the tick in
its order. A type which differs has one name per way of differing, `login.` in front of the types which are not of
the play phase and `>` in front of the client's:

    TYPE.FIELD           this field, as our client reads it
    TYPE.bytes           no field our client reads: the byte where the packets part. It is a difference all the same
    TYPE.tick            the same packet, in another tick
    TYPE.exchanged       the same chunk in another tick, in exchange for one as near: in both ticks, both sides send as
                         many chunks at each distance of the player
    TYPE.missing, .extra a packet only the game sends, or only we do
    TYPE.order           packets about the same thing, or about nothing in particular, in another order within a tick

What the game writes in the order of one of its sets, which its client puts back in a set, has no order here. The light
of a chunk (`packet_light.py`) and its blocks (`packet_blocks.py`) are compared as a client understands them. The number which chooses the variant of a sound is
left out: the game draws it from a source of its own, which no scene seeds.
"""

import argparse
import collections
import itertools
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import diff_state  # noqa: E402
import packet_blocks  # noqa: E402
import packet_light  # noqa: E402
from diff_state import Comparison, Difference  # noqa: E402

# What a packet is about: its first values, `v` a number of variable length, 4 or 8 a number of so many bytes.
# A type which is not there is about nothing in particular.
ABOUT = {
    **dict.fromkeys(("add_entity", "animate", "damage_event", "entity_position_sync", "hurt_animation"), "v"),
    **dict.fromkeys(("move_entity_pos", "move_entity_pos_rot", "move_entity_rot", "rotate_head", "set_entity_data"), "v"),
    **dict.fromkeys(("set_entity_motion", "set_equipment", "set_passengers", "take_item_entity", "teleport_entity"), "v"),
    **dict.fromkeys(("update_attributes", "update_mob_effect", "remove_mob_effect", "projectile_power"), "v"),
    **dict.fromkeys(("block_entity_data", "block_event", "block_update", "forget_level_chunk", "section_blocks_update"), "8"),
    "entity_event": "4",
    "level_chunk_with_light": "44",
    "light_update": "vv",
}
# Lists the game fills from a set or the keys of a map, inner ones first; `[]`: any element. Two packets which have the
# same elements, and as many bytes of each value, say the same thing.
TAGS = ("[0][][1]", "[0]")
UNORDERED = {
    "login": ("login.dimensions",),
    "configuration.update_tags": TAGS,
    "update_tags": TAGS,
    "update_recipes": ("[0].sets[][1]", "[0].sets"),
    "update_advancements": ("[0][0].added", "[0][0].progress[][1]", "[0][0].progress"),
    "update_attributes": ("attributes",),
    "system_chat": (),
}
# The packets which hold the light of a chunk: a whole one or not. Those which end with the seed of a sound, in 8 bytes.
LIGHT = {"level_chunk_with_light": True, "light_update": False}
CHUNK = ("level_chunk_with_light",)
SOUNDS = ("sound", "sound_entity")
# Packets of a type which differ, whose fields are read: a chunk has thousands of them.
FIELDS_OF = 40


@dataclass(frozen=True)
class Packet:
    tick: int
    guest: str
    # `login.hello` or `>move_player_pos`.
    type: str
    about: str
    # Those which are compared: without the seed of a sound, the sections and the sheets of light in full.
    bytes: str
    # These, by name.
    parts: tuple[tuple[str, str], ...]
    # Line of the record, from 1; also its rank among the packets.
    line: int


def packets(text: str) -> list[Packet]:
    return [packet(line, i) for i, line in enumerate(text.splitlines(), 1) if is_packet(line)]


def is_packet(line: str) -> bool:
    return line.split(" ", 2)[1:2] == ["n"]


def packet(line: str, number: int) -> Packet:
    tick, _, guest, way, phase, name, body = line.split(" ")
    if way not in "<>" or not re.fullmatch(r"(?:[0-9a-f]{2})+", body):
        raise ValueError(f"line {number}, {line[:120]}: not a packet")
    kind = ("" if way == "<" else ">") + ("" if phase == "play" else f"{phase}.") + name
    said, parts = body, ()
    if kind in SOUNDS:
        said = body[:-16]
    elif kind in LIGHT:
        try:
            before, sheets = packet_light.understood(LIGHT[kind], body)
            said, parts = before + "".join(sheets.values()), tuple(sheets.items())
            if LIGHT[kind]:
                before, sections = packet_blocks.understood(before)
                parts = (*sections.items(), *parts)
                said = before + "".join(value for _, value in parts)
        except (IndexError, ValueError):
            pass  # not in the form we know: every byte counts
    return Packet(int(tick), guest, kind, about(kind, body), said, parts, number)


def about(kind: str, body: str) -> str:
    # The number of the type comes first: one byte or two.
    start = end = after_number(body, 0)
    for value in ABOUT.get(kind, ""):
        end = after_number(body, end) if value == "v" else end + 2 * int(value)
    return body[start:end]


def after_number(body: str, at: int) -> int:
    while body[at : at + 2] >= "80":
        at += 2
    return at + 2


def content(p: Packet) -> str:
    """The bytes of a packet, in no order if it holds a set."""
    return bytes(sorted(bytes.fromhex(p.bytes))).hex() if p.type in UNORDERED else p.bytes


def pair(ref: list[Packet], ours: list[Packet]) -> list[tuple[Packet | None, Packet | None]]:
    """Packets of the same guest and type about the same thing, in their order; None: only one side has it."""
    pairs = []

    def take(key, near=None):
        waiting = collections.defaultdict(list)
        for p in ours:
            waiting[key(p)].append(p)
        for p in list(ref):
            there = waiting.get(key(p))
            if not there:
                continue
            # The nearest in time, the first of them.
            q = min(there, key=lambda q: abs(q.tick - p.tick)) if near else there[0]
            there.remove(q)
            ref.remove(p)
            ours.remove(q)
            pairs.append((p, q))

    ref, ours = list(ref), list(ours)
    take(lambda p: (p.tick, content(p)))
    take(content, near=True)
    take(lambda p: p.tick)
    return pairs + [(p, None) for p in ref] + [(None, q) for q in ours]


def pairs(ref: list[Packet], ours: list[Packet]) -> dict[str, list[tuple[Packet | None, Packet | None]]]:
    """By type, every packet of both sides."""
    groups = collections.defaultdict(lambda: ([], []))
    for side, all_packets in enumerate((ref, ours)):
        for p in all_packets:
            groups[p.type, p.guest, p.about][side].append(p)
    found = collections.defaultdict(list)
    for (kind, _, _), sides in groups.items():
        found[kind] += pair(*sides)
    return found


def fields(client: Path | None, text: str, lines: list[int]) -> dict[int, list[tuple[str, str]]]:
    """Fields and values of the packets on these lines of a record."""
    found = {line: [] for line in lines}
    if client and lines:
        with tempfile.TemporaryDirectory() as folder:
            record = Path(folder) / "record.txt"
            record.write_text(text, encoding="utf-8", newline="\n")
            asked = "".join(f"{line}\n" for line in lines)
            told = subprocess.run([str(client), "fields", str(record)], input=asked, capture_output=True, encoding="utf-8")
        if told.returncode:
            raise ValueError(f"the client cannot read the record: {told.stderr.strip()[:300]}")
        for line in told.stdout.splitlines():
            number, name, value = line.split("\t", 2)
            found[int(number)].append((name, value))
    return found


def settled(p: Packet, fields: list[tuple[str, str]]) -> list[tuple[str, str]]:
    """The fields of a packet, the lists without an order sorted, its blocks and its light as they are compared."""
    if p.parts:
        apart = "|".join({re.split(r"[.\[]", name)[0] for name, _ in p.parts})
        fields = [(name, value) for name, value in fields if not re.search(rf"(^|\.)({apart})(\.|\[|$)", name)] + list(p.parts)
    elif p.type in SOUNDS:
        fields = [(name, value) for name, value in fields if not name.endswith(".seed")]
    for path in UNORDERED.get(p.type, ()):
        list_of = re.escape(path).replace(r"\[\]", r"\[\d+\]")
        element = re.compile(rf"({list_of})\[(\d+)\](.*)")
        found = [(element.fullmatch(name), name, value) for name, value in fields]
        fields = []
        for of, lines in itertools.groupby(found, lambda f: f[0] and f[0][1]):
            if of is None:
                fields += [(name, value) for _, name, value in lines]
                continue
            elements = [[(m[3], value) for m, _, value in e] for _, e in itertools.groupby(lines, lambda f: f[0][2])]
            fields += [(f"{of}[{i}]{rest}", value) for i, e in enumerate(sorted(elements)) for rest, value in e]
    return fields


def unlike(one: list[tuple[str, str]], other: list[tuple[str, str]]) -> dict[str, tuple[str, str, str]]:
    """Fields which differ, elements of a list together: where first, and both values."""
    sides = []
    for side in (one, other):
        by_name = collections.defaultdict(list)
        for name, value in side:
            by_name[re.sub(r"\[\d+\]", "[]", name)].append((name, value))
        sides.append(by_name)
    found = {}
    for name in sorted(sides[0].keys() | sides[1].keys()):
        x, y = sides[0].get(name, []), sides[1].get(name, [])
        if [value for _, value in x] == [value for _, value in y]:
            continue
        i = next((i for i, (u, v) in enumerate(zip(x, y)) if u[1] != v[1]), min(len(x), len(y)))
        where = (x[i : i + 1] or y[i : i + 1])[0][0]
        found[name] = (where, *(side[i][1] if i < len(side) else "nothing" for side in (x, y)))
    return found


def compare(reference: str, ours: str, client: Path | None = None) -> Comparison:
    """Blocks and entities included, for the records which hold some."""
    texts = (reference, ours)
    state = diff_state.compare(*("\n".join(line for line in t.splitlines() if not is_packet(line)) for t in texts))
    ref, own = map(packets, texts)
    if not ref and not own:
        return state
    found = {}

    def differs(name: str, tick: int, where: str, one: str, other: str):
        first = found.get(name)
        if first is None or tick < first.tick:
            found[name] = first = Difference(tick, where, one, other, count=first.count if first else 0)
        first.count += 1

    unread, together, near = {}, pairs(ref, own), [distances(side) for side in (ref, own)]
    for kind, both in together.items():
        both.sort(key=lambda b: (b[0] or b[1]).tick)
        for p, q in both:
            if q is None:
                differs(f"{kind}.missing", p.tick, subject(p), shown(p.bytes), "nothing")
            elif p is None:
                differs(f"{kind}.extra", q.tick, subject(q), "nothing", shown(q.bytes))
            elif p.bytes != q.bytes:
                unread.setdefault(kind, []).append((p, q))
            elif p.tick != q.tick:
                as_near = kind in CHUNK and all(near[0][p.guest, t] == near[1][p.guest, t] for t in (p.tick, q.tick))
                name = "exchanged" if as_near else "tick"
                differs(f"{kind}.{name}", min(p.tick, q.tick), subject(p), f"tick {p.tick}", f"tick {q.tick}")
    read = [pair for both in unread.values() for pair in both[:FIELDS_OF]]
    values = [fields(client, text, [pair[side].line for pair in read]) for side, text in enumerate(texts)]
    for kind, both in unread.items():
        for i, (p, q) in enumerate(both):
            sides = [settled(packet, told[packet.line]) for told, packet in zip(values, (p, q))] if i < FIELDS_OF else ((), ())
            names = unlike(*sides)
            for name, (where, one, other) in names.items():
                differs(f"{kind}.{name}", p.tick, f"{subject(p)} {where}".strip(), one[:200], other[:200])
            if not names and sides[0] and kind in UNORDERED and content(p) == content(q):
                if p.tick != q.tick:
                    differs(f"{kind}.tick", min(p.tick, q.tick), subject(p), f"tick {p.tick}", f"tick {q.tick}")
            elif not names:
                at = next((i for i, (u, v) in enumerate(zip(p.bytes, q.bytes)) if u != v), min(len(p.bytes), len(q.bytes))) // 2
                sides = (shown(side.bytes[2 * at :]) for side in (p, q))
                name = "bytes" if i < FIELDS_OF else "unread"
                differs(f"{kind}.{name}", p.tick, f"{subject(p)} byte {at}".strip(), *sides)
    for name, tick, where, one, other in disorder(together):
        differs(name, tick, where, one, other)
    differences = {**state.differences, **found}
    return Comparison(dict(sorted(differences.items(), key=lambda f: f[1].tick)), state.not_held, state.events + len(ref), state.subjects)


def distances(side: list[Packet]) -> dict[tuple[str, int], collections.Counter]:
    """How many chunks a guest receives in a tick at each distance (squared) of the chunk it was last told it is in."""
    middles, found = {}, collections.defaultdict(collections.Counter)
    for p in side:
        if p.type == "set_chunk_cache_center":
            middles[p.guest] = numbers(p.bytes)[1:]
        elif p.type in CHUNK and p.guest in middles:
            away = (signed(p.about[i : i + 8]) - middle for i, middle in zip((0, 8), middles[p.guest]))
            found[p.guest, p.tick][sum(d * d for d in away)] += 1
        elif p.type in CHUNK:
            found[p.guest, p.tick][p.about] += 1
    return found


def disorder(together):
    """Packets about the same thing (or about nothing) which both sides send in the same tick, in another order."""
    ticks = collections.defaultdict(list)
    for kind, both in together.items():
        for p, q in both:
            if p and q and p.tick == q.tick:
                ticks[p.tick, p.guest, p.about].append((p, q))
    for (tick, _, _), both in ticks.items():
        both.sort(key=lambda b: b[0].line)
        for (p, q), (r, s) in zip(both, both[1:]):
            # Of two of the same bytes, either is the first.
            if q.line > s.line and p.bytes != r.bytes:
                yield f"{r.type}.order", tick, subject(r), f"after {p.type}", f"before {p.type}"


def subject(p: Packet) -> str:
    kinds = ABOUT.get(p.type, "")
    if kinds == "44":
        return "chunk {} {}".format(*(signed(p.about[i : i + 8]) for i in (0, 8)))
    if kinds == "8":
        return f"at {p.about}"
    if kinds == "4":
        return f"entity {signed(p.about)}"
    if not kinds:
        return ""
    told = [str(value) for value in numbers(p.about)]
    return ("entity " if len(told) == 1 else "chunk ") + " ".join(told)


def numbers(body: str) -> list[int]:
    """Numbers of variable length, one after the other."""
    found, at = [], 0
    while at < len(body):
        end, value = after_number(body, at), 0
        for i, byte in enumerate(bytes.fromhex(body[at:end])):
            value |= (byte & 0x7F) << 7 * i
        found.append(value - (1 << 32) if value >> 31 else value)
        at = end
    return found


def signed(word: str) -> int:
    return int.from_bytes(bytes.fromhex(word), signed=True)


def shown(body: str) -> str:
    return body if len(body) <= 48 else f"{body[:48]}... ({len(body) // 2} bytes)"


def table(reference: str, ours: str, comparison: Comparison, client: Path | None = None) -> list[str]:
    """A line per type of packet, then the types the scene does not make."""
    ref, own = map(packets, (reference, ours))
    rows = []
    for kind, both in sorted(pairs(ref, own).items()):
        first = next(((n, d) for n, d in comparison.differences.items() if n.startswith(f"{kind}.")), None)
        same = sum(1 for p, q in both if not first or p and q and (p.tick, p.bytes) == (q.tick, q.bytes))
        says = "{0}: tick {1.tick}, {1.where}: {1.reference} / {1.ours}".format(*first) if first else ""
        counts = [sum(1 for pair in both if pair[side]) for side in (0, 1)]
        rows.append([kind, *map(str, (*counts, same)), says.replace("|", "\\|")])
    head = ["type", "the game's", "ours", "identical", "first difference"]
    lines = ["| " + " | ".join(row) + " |" for row in [head, ["---"] * len(head), *rows]]
    if client:
        types = subprocess.run([str(client), "types"], capture_output=True, encoding="utf-8", check=True).stdout.split("\n")
        for way, side in (("<", "server"), (">", "client")):
            known = {line.split(" ")[2] for line in types if line.startswith(f"play {way} ")}
            seen = {p.type.lstrip(">") for p in ref if p.type.startswith(">") == (way == ">")}
            line = f"{len(known & seen)} of the {len(known)} types of the {side} in play seen on the game's side"
            lines += ["", f"{line}; not seen: {', '.join(sorted(known - seen)) or 'none'}."]
    return lines


def main() -> int:
    sys.stdout.reconfigure(encoding="utf-8", errors="backslashreplace")
    parser = argparse.ArgumentParser(description="Compares the packets of two records (see the top of this file).")
    parser.add_argument("reference", type=Path)
    parser.add_argument("ours", type=Path)
    parser.add_argument("--client", type=Path)
    a = parser.parse_args()
    texts = [path.read_text(encoding="utf-8") for path in (a.reference, a.ours)]
    result = compare(*texts, a.client)
    print("\n".join(table(*texts, result, a.client)))
    print()
    for name, d in result.differences.items():
        print(f"{name}: tick {d.tick}, {d.where}: {d.reference} / {d.ours} ({d.count} in all)")
    print(f"{len(result.differences)} differences, {result.events} events")
    return bool(result.differences)


if __name__ == "__main__":
    sys.exit(main())
