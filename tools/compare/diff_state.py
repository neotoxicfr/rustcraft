"""Compares two records of a scene, every block, every entity and the player at every tick (development tool,
`tools/compare/README.md`; the lines of a record: `reference.py`).

    python -I tools/compare/diff_state.py REFERENCE OURS

Numbers are compared to the last bit; only 0 and -0 are the same. The number of an entity is not
compared: the first pig met on one side is compared with the first pig met on the other, and so on.
`-` stands for what a side does not hold, and is not compared: `not_held` lists what one side alone lacks.
A line which is not understood stops the comparison: what cannot be read is never taken as equal.
"""

import collections
import struct
import sys
from dataclasses import dataclass, field
from pathlib import Path

# After `TICK e KIND id N`: the word of each field and the names of its values.
FIELDS = {"pos": ("x", "y", "z"), "mot": ("x", "y", "z"), "rot": ("yaw", "pitch"), "ground": ("",), "hp": ("",), "rng": ("",)}
VALUES = [(name, axis) for name, axes in FIELDS.items() for axis in axes]
FLOATS = [i for i, (name, _) in enumerate(VALUES) if name not in ("ground", "rng")]
# Those of the player are named in its line.
PLAYER_FLOATS = set(
    "x y z yaw pitch health absorption saturation exhaustion fall last_hurt progress".split()
)
PLUS_ZERO = {"8000000000000000": "0" * 16, "80000000": "0" * 8}


@dataclass
class Difference:
    """A field which differs: where it does first, and how many times (blocks, or ticks of an entity)."""

    tick: int
    where: str
    reference: str
    ours: str
    count: int = 0


@dataclass
class Record:
    # States of each block recorded, as (tick, state), one per change.
    blocks: dict = field(default_factory=dict)
    # Values of each entity, by (kind, rank among those of its kind), then by (tick, record of the tick).
    entities: dict = field(default_factory=dict)
    # Fields of the player, by (tick, record of the tick).
    player: dict = field(default_factory=dict)
    # What a scene says in words, by (subject, case): (tick, first draw, last draw, what these draws give).
    texts: dict = field(default_factory=dict)
    # What happens after the first record: blocks changed, entities which come or are not as the tick before.
    events: int = 0


@dataclass
class Comparison:
    differences: dict[str, Difference]
    not_held: list[str]
    events: int
    # Subjects of the texts: recipes, loot tables...
    subjects: int = 0


def read(text: str) -> Record:
    record = Record()
    ranks = collections.Counter()
    # `region` records at once: a tick can hold two records, each its blocks, then its entities.
    first, when, there, before = None, (-1, 0), {}, {}
    for number, line in enumerate(text.splitlines(), 1):
        try:
            tick, letter, *words = line.split(" ")
            tick = int(tick)
            if letter == "t":
                subject, case, first_draw, last_draw = words[:4]
                draws = (int(first_draw), int(last_draw))
                record.texts.setdefault((subject, case), []).append((tick, *draws, line.split(" ", 6)[6]))
                record.events += draws[1] - draws[0] + 1
                continue
            if tick < when[0]:
                raise ValueError("goes back in time")
            if tick > when[0] or letter == "b" and there:
                # An entity away for a tick is another one when it is back.
                before = there if tick <= when[0] + 1 else {}
                when, there = (tick, when[1] + 1 if tick == when[0] else 0), {}
                first = first or when
            if letter == "b":
                x, y, z, state = words
                history = record.blocks.setdefault((int(x), int(y), int(z)), [])
                record.events += bool(history) and history[-1][1] != state
                history.append((tick, state))
            elif letter == "e":
                kind, values = entity(words)
                key = (kind, words[2])
                rank, last = before.get(key) or (ranks[kind], None)
                ranks[kind] += last is None
                record.events += values != last and when != first
                there[key] = rank, values
                record.entities.setdefault((kind, rank), {})[when] = values
            elif letter == "p":
                if len(words) % 2:
                    raise ValueError("a field of the player has no value")
                last = next(reversed(record.player.values()), None)
                # A tick can hold two records: the player ends each of them.
                again = (tick, sum(1 for t, _ in record.player if t == tick))
                record.player[again] = fields = dict(zip(words[::2], words[1::2]))
                for name in PLAYER_FLOATS & fields.keys():
                    fields[name] = PLUS_ZERO.get(fields[name], fields[name])
                record.events += last is not None and last != fields
            else:
                raise ValueError(f"unknown line {letter!r}")
        except ValueError as e:
            raise ValueError(f"line {number}, {line[:120]}: {e}") from None
    return record


def entity(words: list[str]) -> tuple[str, list[str]]:
    kind, name, _, *rest = words
    values = []
    for expected, axes in FIELDS.items():
        if rest[:1] != [expected] or len(rest) <= len(axes):
            raise ValueError(f"`{expected}` and {len(axes)} values expected")
        values += rest[1 : len(axes) + 1]
        rest = rest[len(axes) + 1 :]
    if name != "id" or rest:
        raise ValueError("not the fields of an entity")
    for i in FLOATS:
        values[i] = PLUS_ZERO.get(values[i], values[i])
    return kind.removeprefix("minecraft:"), values


def compare(reference: str, ours: str) -> Comparison:
    a, b = read(reference), read(ours)
    found, not_held = {}, set()

    def differs(name: str, tick: int, where: str, *sides: str, count: int = 1):
        first = found.get(name)
        if first is None or tick < first.tick:
            found[name] = first = Difference(tick, where, *sides, count=first.count if first else 0)
        first.count += count

    for cell in sorted(a.blocks.keys() | b.blocks.keys()):
        x, y = a.blocks.get(cell, []), b.blocks.get(cell, [])
        if x != y:
            i = next((i for i, (u, v) in enumerate(zip(x, y)) if u != v), min(len(x), len(y)))
            tick = min(change[0] for change in x[i : i + 1] + y[i : i + 1])
            states = [([state for at, state in h[: i + 1] if at <= tick] or ["not recorded"])[-1] for h in (x, y)]
            differs("block", tick, "{} {} {}".format(*cell), *states)
    for kind, rank in sorted(a.entities.keys() | b.entities.keys()):
        x, y = a.entities.get((kind, rank), {}), b.entities.get((kind, rank), {})
        where = f"{kind} {rank + 1}"
        for when in sorted(x.keys() | y.keys()):
            if when not in x or when not in y:
                differs(f"{kind}.present", when[0], where, *(str(when in side).lower() for side in (x, y)))
                continue
            seen = set()
            for (name, axis), u, v in zip(VALUES, x[when], y[when]):
                if u != v and "-" in (u, v):
                    not_held.add(f"{kind}.{name}" + (" (by the game)" if u == "-" else ""))
                elif u != v and name not in seen:
                    seen.add(name)
                    differs(f"{kind}.{name}", when[0], f"{where} {axis}".strip(), shown(name, u), shown(name, v))
    for when in sorted(a.player.keys() | b.player.keys()):
        x, y = a.player.get(when), b.player.get(when)
        if x is None or y is None:
            differs("player.present", when[0], "player", *(str(side is not None).lower() for side in (x, y)))
            continue
        for name in dict.fromkeys([*x, *y]):
            u, v = x.get(name, "-"), y.get(name, "-")
            if u != v and "-" in (u, v):
                not_held.add(f"player.{name}" + (" (by the game)" if u == "-" else ""))
            elif u != v:
                differs(f"player.{name}", when[0], "player", *(shown(name, w) if name in PLAYER_FLOATS else w for w in (u, v)))
    for subject, case in dict.fromkeys([*a.texts, *b.texts]):
        for tick, draw, count, *sides in apart(a.texts.get((subject, case), []), b.texts.get((subject, case), [])):
            differs(subject, tick, f"{case} {draw}" if draw else case, *parted(*sides), count=count)
    subjects = len({subject for subject, _ in a.texts})
    return Comparison(dict(sorted(found.items(), key=lambda f: f[1].tick)), sorted(not_held), a.events, subjects)


def apart(x: list, y: list):
    """The draws two sides do not give the same for: (tick, first of them, how many, the two texts)."""
    x, y = [[[*run] for run in side] for side in (x, y)]
    while x or y:
        if not x or not y:
            missing = not y
            tick, first, last, text = (x or y).pop(0)
            yield tick, first, last - first + 1, *((text, "not recorded") if missing else ("not recorded", text))
            continue
        (tick, first, last, u), (_, other, end, v) = x[0], y[0]
        count = min(last - first, end - other) + 1
        if u != v:
            yield tick, first, count, u, v
        for side in (x, y):
            side[0][1] += count
            if side[0][1] > side[0][2]:
                side.pop(0)


def parted(u: str, v: str) -> tuple[str, str]:
    """Two long texts cut around the first place where they are not the same."""
    at = next((i for i, (c, d) in enumerate(zip(u, v)) if c != d), min(len(u), len(v)))
    start = max(0, at - 60)
    return tuple(("..." if start else "") + s[start : at + 100] + ("..." if len(s) > at + 100 else "") for s in (u, v))


def shown(name: str, value: str) -> str:
    if name in ("ground", "rng"):
        return value
    form = ">d" if len(value) == 16 else ">f"
    return repr(struct.unpack(form, bytes.fromhex(value))[0])


def main() -> int:
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    result = compare(*(Path(p).read_text(encoding="utf-8") for p in sys.argv[1:]))
    for name, d in result.differences.items():
        print(f"{name}: tick {d.tick}, {d.where}: {d.reference} / {d.ours} ({d.count} in all)")
    print(f"{len(result.differences)} fields differ, {result.events} events; not held by a side: {', '.join(result.not_held) or 'nothing'}")
    return bool(result.differences)


if __name__ == "__main__":
    sys.exit(main())
