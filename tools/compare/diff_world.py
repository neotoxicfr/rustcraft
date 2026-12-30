"""Compares every file of two worlds, part by part (development tool, `tools/compare/README.md`).

    python -I tools/compare/diff_world.py WORLD WORLD

Blocks and biomes are compared cell by cell, whatever the order of the palettes; the fields of a
compound have no order, nor have the block entities and the points of interest of a chunk, compared by their
place; the ticks which wait have one, told apart from the ticks themselves. Of two chunks which did not get as
far in their generation, only that is told.
"""

import collections
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "extractor/datafix_oracle"))
import worlds  # noqa: E402

# Cells of a section on a side, and the fewest bits its numbers take.
CELLS = {"block_states": (16, 4), "biomes": (4, 1)}
SHOWN = 3


class Found:
    """Differences by part: how many, and the first ones."""

    def __init__(self):
        self.count, self.first = collections.Counter(), collections.defaultdict(list)

    def add(self, part: str, line: str):
        self.count[part] += 1
        if len(self.first[part]) < SHOWN:
            self.first[part].append(line)


def compare(left: Path, right: Path) -> Found:
    found = Found()
    for world in (left, right):
        if not (world / "level.dat").is_file():
            raise SystemExit(f"{world}: no world there")
    files = [
        {f.relative_to(world) for f in world.rglob("*") if f.is_file() and f.name != "session.lock" and f.suffix != ".mcc"}
        for world in (left, right)
    ]
    for path in sorted(files[0] | files[1]):
        if path.suffix != ".mca":
            for line in worlds.file_differences(path, left, right, files):
                found.add(path.as_posix(), line)
            continue
        # A region file without a chunk says nothing more than no file.
        a, b = (dict(worlds.read_region(world / path)) if path in inside else {} for world, inside in zip((left, right), files))
        _, *region, _ = path.name.split(".")
        for at in sorted(a.keys() | b.keys()):
            x, z = (int(r) * 32 + n for r, n in zip(region, at))
            place = f"{path.parent.as_posix()}, chunk {x} {z}"
            if at not in a or at not in b:
                found.add(f"{path.parent.name}: chunk", f"{place}: only in the {'second' if at in b else 'first'}")
            else:
                chunk(found, path.parent.name, place, (x, z), a[at], b[at])
    return found


def fields(found: Found, kind: str, place: str, a: dict, b: dict) -> None:
    """Each field of two compounds is a part."""
    for key in sorted(a.keys() | b.keys()):
        for line in worlds.differences(*({key: side[key]} if key in side else {} for side in (a, b))):
            found.add(f"{kind}: {key}", f"{place}: {line}")


def chunk(found: Found, kind: str, place: str, at: tuple[int, int], a: dict, b: dict) -> None:
    if a.get("Status") != b.get("Status"):
        found.add(f"{kind}: Status", f"{place}: {a.get('Status')} / {b.get('Status')}")
        return
    if kind == "region":
        a, b = dict(a), dict(b)
        sections = [{s["Y"].value: s for s in side.pop("sections", [])} for side in (a, b)]
        for y in sorted(sections[0].keys() | sections[1].keys()):
            section(found, place, (at[0], y, at[1]), *(dict(side.get(y, {})) for side in sections))
    a, b = by_place(a), by_place(b)
    for ticks in ("block_ticks", "fluid_ticks"):
        if ticks in a and ticks in b and a[ticks] == b[ticks] and [*a[ticks]] != [*b[ticks]]:
            one, other = next(pair for pair in zip(a[ticks], b[ticks]) if pair[0] != pair[1])
            found.add(f"{kind}: {ticks}, order", f"{place}: {one} / {other}")
    fields(found, kind, place, a, b)


def by_place(chunk: dict) -> dict:
    """The chunk with its lists of things which have a place as compounds, by this place."""
    chunk = dict(chunk)
    for key, more in (("block_entities", []), ("block_ticks", ["i"]), ("fluid_ticks", ["i"])):
        if key in chunk:
            chunk[key] = placed(chunk[key], lambda item: [item[axis].value for axis in "xyz"] + [item[m] for m in more])
    if "Sections" in chunk:
        chunk["Sections"] = {
            y: {**inside, "Records": placed(inside.get("Records", []), lambda item: item["pos"].values)}
            for y, inside in chunk["Sections"].items()
        }
    return chunk


def placed(items: list, place) -> dict:
    found = {}
    for item in items:
        where = " ".join(map(str, place(item)))
        while where in found:
            where += " again"
        found[where] = item
    return found


def section(found: Found, place: str, at: tuple[int, int, int], a: dict, b: dict) -> None:
    for key, (side, fewest) in CELLS.items():
        if key not in a or key not in b:
            continue
        u, v = a.pop(key), b.pop(key)
        if u == v:
            continue
        for i, (p, q) in enumerate(zip(cells(u, side, fewest), cells(v, side, fewest), strict=True)):
            if p != q:
                x, y, z = (n * 16 + c * 16 // side for n, c in zip(at, (i % side, i // side // side, i // side % side)))
                found.add(f"region: {key}", f"{place}, {x} {y} {z}: {p} / {q}")
    fields(found, "region", f"{place}, section {at[1]}", a, b)


def cells(stored: dict, side: int, fewest: int) -> list[str]:
    """The text of each cell: x first, then z, then y."""
    palette = [text(state) for state in stored["palette"]]
    if len(palette) == 1:
        return palette * side**3
    bits = max(fewest, (len(palette) - 1).bit_length())
    mask = (1 << bits) - 1
    # A number is never cut between two longs.
    numbers = [
        (long & 0xFFFF_FFFF_FFFF_FFFF) >> shift & mask
        for long in stored["data"].values
        for shift in range(0, 64 - bits + 1, bits)
    ]
    return [palette[n] for n in numbers[: side**3]]


def text(state) -> str:
    if isinstance(state, str):
        return state
    return f"{state['id']}[{','.join(f'{k}={v}' for k, v in sorted(state.get('properties', {}).items()))}]"


def main() -> int:
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    sys.stdout.reconfigure(errors="backslashreplace")
    found = compare(*map(Path, sys.argv[1:]))
    for part, count in sorted(found.count.items()):
        print(f"{part}: {count}")
        for line in found.first[part]:
            print(f"    {line}")
    print(f"{found.count.total()} differences")
    return bool(found.count)


if __name__ == "__main__":
    sys.exit(main())
