"""Old worlds the terrain of this version has to join, for `reference.py gen --from` and the scenes `worldgen/old-*`
(development tool). Kept in `RUSTCRAFT_OLD_WORLDS`, or `%LOCALAPPDATA%/rustcraft-re/old-worlds`: nothing of them enters
the repository.

    python -I tools/extractor/reference/old_worlds.py WORLD

WORLD: made by 26.3 (`reference.py gen` of a copy of this repository at that version, `--seed 20261011 --preset
minecraft:normal --chunks 0 0 7 7`): finished chunks, then a ring of decorated ones, one of bare terrain and one of
biomes. Three worlds come out of it:

    26.3          WORLD as it is
    26.3-moved    the same chunks in a world of another seed: relief and biomes break at the limit
    before-1.18   the finished chunks alone, as 26.3 kept the ones of 1.17 no player had come back to: nothing below 0,
                  bedrock at y = 0 but for a few columns, `below_zero_retrogen`; in a world of another seed too
"""

import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "compare"))
import reference  # noqa: E402

nbt, worlds = reference.oracle.nbt, reference.oracle.worlds
OTHER_SEED = 4
VERSION = 5023
SETTINGS = "data/minecraft/world_gen_settings.dat"
# The step `target` some chunks had reached: terrain alone, decorated, the others finished.
BARE, DECORATED = {(0, 0), (4, 3)}, {(0, 7), (5, 5)}
# Columns without bedrock, by chunk: a pit of 4 x 4 blocks.
HOLES = {(7, 2), (7, 5), (2, 7)}


def n(kind: str, value) -> nbt.Num:
    return nbt.Num(kind, value)


def reseed(world: Path) -> None:
    def change(value):
        if isinstance(value, dict):
            return {key: n("l", OTHER_SEED) if key == "seed" else change(v) for key, v in value.items()}
        return value

    settings = worlds.read_file(world / SETTINGS)
    changed = change(settings)
    if changed == settings:
        raise SystemExit(f"{world / SETTINGS}: no seed")
    (world / SETTINGS).write_bytes(worlds.gzip.compress(nbt.to_bytes(changed, named=True), mtime=0))


def bedrock(section: dict, holes: bool) -> dict:
    """The section 0 with a layer of bedrock at its bottom."""
    states = section["block_states"]
    palette, data = states["palette"], states.get("data")
    if data is None:
        cells = [0] * 4096
    else:
        bits = max(4, (len(palette) - 1).bit_length())
        each, mask = 64 // bits, (1 << bits) - 1
        cells = [(data.values[i // each] >> (i % each * bits)) & mask for i in range(4096)]
    palette = [*palette, "minecraft:bedrock", "minecraft:air"]
    floor, air = len(palette) - 2, len(palette) - 1
    for i in range(256):
        pit = holes and 4 <= i & 15 < 8 and 4 <= i >> 4 < 8
        cells[i] = air if pit else floor
    bits = max(4, (len(palette) - 1).bit_length())
    each = 64 // bits
    words = [0] * -(-4096 // each)
    for i, cell in enumerate(cells):
        words[i // each] |= cell << (i % each * bits)
    words = [w - (1 << 64) if w >> 63 else w for w in words]
    return section | {"block_states": {"palette": palette, "data": nbt.Array("L", words)}}


def before_1_18(at: tuple[int, int], chunk: dict) -> dict:
    kept = {key: chunk[key] for key in ("xPos", "zPos", "LastUpdate", "InhabitedTime", "DataVersion")}
    sections = [s for s in chunk["sections"] if 0 <= s["Y"].value < 16 and "block_states" in s]
    sections = [{k: v for k, v in s.items() if k in ("Y", "block_states", "biomes")} for s in sections]
    sections = [bedrock(s, at in HOLES) if s["Y"].value == 0 else s for s in sections]
    target = "terrain" if at in BARE else "features" if at in DECORATED else "spawn"
    retro = {"target_status": f"minecraft:{target}"}
    if at in HOLES:
        # Bits z * 16 + x, in words of 64: rows 4 to 7 are the second word.
        retro["missing_bedrock"] = nbt.Array("L", [0, sum(0xF0 << 16 * row for row in range(4)), 0, 0])
    return kept | {
        "Status": "minecraft:empty",
        "yPos": n("i", -4),
        "sections": sections,
        "below_zero_retrogen": retro,
        "blending_data": {"min_section": n("i", 0), "max_section": n("i", 16)},
        "structures": {"starts": {}, "References": {}},
        "block_entities": [b for b in chunk.get("block_entities", []) if b["y"].value >= 1],
        "isLightOn": n("b", 0),
    }


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    source = Path(sys.argv[1])
    for name in ("26.3", "26.3-moved", "before-1.18"):
        world = reference.OLD_WORLDS / name
        if world.exists():
            print(world, "(already there, kept)")
            continue
        shutil.copytree(source, world, ignore=shutil.ignore_patterns("session.lock"))
        if name != "26.3":
            reseed(world)
        for path in sorted((world / "dimensions").rglob("*.mca")):
            chunks = {at: c for at, c in worlds.read_region(path) if c.get("DataVersion", n("i", VERSION)).value == VERSION}
            _, rx, rz, _ = path.name.split(".")
            if name == "before-1.18":
                box = path.parent.name == "region" and (rx, rz) == ("0", "0")
                chunks = {at: before_1_18(at, c) for at, c in chunks.items() if box and max(at) < 8}
            path.unlink()
            if chunks:
                worlds.write_region(path, chunks)
        print(world)


if __name__ == "__main__":
    main()
