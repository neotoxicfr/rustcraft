"""Reference values of the terrain, computed by the installed game for the bit-exact tests of rc-worldgen
(development tool): draws, noises, densities, biomes, chunks before and after their decoration.

    python -I tools/extractor/reference/probe.py [FOLDER] [--only terrain|decoration]

FOLDER: that the tests read, `RUSTCRAFT_WORLDGEN_REF`, or `%LOCALAPPDATA%/rustcraft-re/<version>/worldgen-ref` without it.
Nothing of it enters the repository. The game is used as `tools/compare/reference.py` does: installed, never
downloaded, one start at a time.
"""

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "compare"))
import reference  # noqa: E402

TERRAIN = ["", "densities", "column", "zoom", "terrain"]
A, B, C = 0, -6214586474519478921, 1234567890123456789
# Chunks decorated alone, by dimension: each has a biome, or a feature, the others have not.
CHUNKS = {
    "overworld": {
        A: "-117:15 -129:3 -12:-15 -12:-30 -147:141 -153:150 -180:180 -189:165 -207:207 -21:-21 -3:0 -42:-60 -51:114 -63:78"
        " -66:78 -75:18 -75:24 -75:99 -9:60 0:-219 0:0 15:-48 18:-120 204:-108 24:192 30:-30 30:72 39:-117 39:72 3:9 42:-6"
        " 42:69 45:-102 48:-102 51:-102 57:174 6:60 9:-114 -159:126 -159:129"
        " -36:-36 54:-36 -93:60 -114:111 -30:144 -39:147 162:-84 -255:123 18:3 -183:180",
        B: "-3:-48 -3:96 117:99 153:-282 159:-159 15:-15 21:6 54:24 96:-105 -9:-15 -12:-15",
        C: "-120:-33 -126:105 -141:-60 -150:-78 -204:-144 -3:-3 -9:-18 0:-4 219:108 21:0 21:3 258:108 306:144 6:-2 18:-360 255:105",
    },
    "nether": {A: "-6:3 -9:-9 0:0 15:18 3:3 3:6", B: "-24:-18 -6:-6 6:9", C: "-3:-3 2:-6 3:-3 3:-33"},
    "end": {A: "-3:-1 -48:-48 -48:45 -60:-60 0:0 0:2 2:0 45:48 45:51 6:0", B: "-3:1 -48:48 0:-3", C: "-1:-3 -48:45 2:1 48:-48"},
}
# Features too rare to come out of a whole decoration: how many tries, in which chunks.
FORCED = {
    "iceberg_packed:300": [f"{A}:-153:150", f"{A}:-147:141"],
    "iceberg_blue:600": [f"{B}:-3:-48"],
    "blue_ice:200": [f"{A}:-147:141", f"{A}:-153:150"],
    "warm_ocean_vegetation:40": [f"{A}:48:-102", f"{C}:-141:-60"],
    "rooted_azalea_tree:200": [f"{A}:-51:114"],
    "lush_caves_ceiling_vegetation:40": [f"{A}:-51:114"],
    "sea_pickle:60": [f"{A}:48:-102"],
    "bamboo_light:100": [f"{A}:6:60"],
    "ice_crevasse:200": [f"{A}:-207:207", f"{B}:-9:-15", f"{C}:18:-360"],
    "large_icicle:200": [f"{A}:-207:207", f"{B}:-9:-15"],
    "icicle_cluster:60": [f"{A}:-207:207", f"{B}:-9:-15", f"{C}:255:105"],
    "snow_layers:60": [f"{A}:-207:207", f"{B}:-9:-15"],
    "amethyst_geode:60": [f"{B}:-3:-48", f"{C}:-3:-3"],
}
# Several of them in the same chunks, one after the other, where the biome is the one given: those a biome only has
# where the ground, or the chance, never lets them (most mushrooms ask for leaves above them: trees first). By dimension and name.
MIXED = {
    "overworld": {
        "swamp:swamp:trees_swamp=8,brown_mushroom_swamp=60,red_mushroom_swamp=400,patch_firefly_bush_near_water_swamp=100,"
        "patch_sugar_cane_swamp=100": [f"{A}:-75:24"],
        "desert:desert:patch_sugar_cane_desert=100": [f"{A}:-75:24"],
        "badlands:badlands:patch_sugar_cane_badlands=300": [f"{A}:-75:24"],
        "taiga:taiga:trees_taiga=3,brown_mushroom_taiga=60,red_mushroom_taiga=1000": [f"{B}:21:6"],
        "dark_forest:dark_forest:dark_forest_vegetation=6,brown_mushroom_normal=1500,red_mushroom_normal=9000": [f"{B}:21:6"],
        "old_growth:old_growth_spruce_taiga:red_mushroom_old_growth=700": [f"{C}:219:108"],
        "dappled:dappled_forest:trees_dappled_forest=2,brown_mushroom_dappled_forest=40": [f"{A}:204:-108"],
        "ice_caves:ice_caves:ice_cave_ore_andesite_upper=60,ice_cave_ore_coal_upper=4,ice_cave_ore_diamond_large=100,"
        "ice_cave_ore_diorite_upper=60,ice_cave_ore_gold_lower=60,ice_cave_ore_iron_upper=4,ice_cave_ore_redstone_lower=20": [f"{A}:57:174"],
        # The ground of an ancient city, where the sculk meets every shape.
        "sculk_city:deep_dark:sculk_patch_deep_dark=1,sculk_vein=1:cave_air,water,deepslate,deepslate_tiles,"
        "deepslate_brick_slab,deepslate_tile_stairs,polished_deepslate_wall,gray_carpet,gray_wool,soul_sand,soul_fire,candle,campfire,"
        "chest,comparator,dark_oak_fence,glass,glass_pane,iron_trapdoor,ladder,lectern,lever,ice,piston_head,redstone_wire,"
        "reinforced_deepslate,sculk_sensor,skeleton_skull,smooth_basalt,snow,soul_lantern,stone_pressure_plate,torch": [f"{A}:57:174"],
        "frozen:jagged_peaks:spring_lava_frozen=1000:cave_air,snow_block,packed_ice,powder_snow": [f"{A}:57:174"],
        "dripstone:dripstone_caves:large_dripstone=40,dripstone_cluster=20": [f"{A}:-207:207", f"{C}:-3:-3"],
        "crystals:ice_caves:ice_crystals=60": [f"{A}:-207:207", f"{C}:18:-360"],
        "spikes:sulfur_caves:sulfur_spike_cluster=20:cave_air,cave_air,sulfur": [f"{A}:-207:207", f"{C}:-3:-3"],
        "warm_ocean:warm_ocean:warm_ocean_vegetation=20": [f"{A}:-21:-21", f"{B}:75:78", f"{C}:-51:-51"],
    },
    "nether": {
        "wastes:nether_wastes:brown_mushroom_nether=60,red_mushroom_nether=600,spring_open=60": [f"{A}:0:0"],
        "deltas:basalt_deltas:spring_delta=60": [f"{A}:-9:-9"],
    },
}
AREAS = {"overworld": f"area:{C}:4:-4:8:0", "nether": f"area:{C}:0:-8:5:-3"}
# The structures that start around the origin, before anything is placed: seeds, radius in chunks.
STRUCTURES = {"overworld": ([A, B, C], 64), "nether": ([A, C], 48), "end": ([A], 96)}


def starts(out: Path, only: str | None):
    """Each start of the game: the program, its words, the dimension."""
    if only != "decoration":
        for mode in TERRAIN:
            yield "TerrainProbe", [str(out), *([mode] if mode else [])], "overworld"
    if only != "terrain":
        for dimension, seeds in CHUNKS.items():
            chunks = [f"{seed}:{at}" for seed, listed in seeds.items() for at in listed.split()]
            yield "DecorationProbe", [str(out / "decor"), *chunks], dimension
        for dimension, area in AREAS.items():
            yield "DecorationProbe", [str(out / "decor"), area], dimension
        for dimension, (seeds, radius) in STRUCTURES.items():
            for seed in seeds:
                yield "DecorationProbe", [str(out), f"structures:{seed}:{radius}"], dimension
        for feature, chunks in FORCED.items():
            yield "DecorationProbe", [str(out / "decor"), f"force:minecraft:{feature}", *chunks], "overworld"
        for dimension, mixes in MIXED.items():
            for mix, chunks in mixes.items():
                yield "DecorationProbe", [str(out / "decor"), f"mix:{mix}", *chunks], dimension


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    default = os.environ.get("RUSTCRAFT_WORLDGEN_REF") or Path(os.environ.get("LOCALAPPDATA", "."), "rustcraft-re", reference.oracle.game_version(), "worldgen-ref")
    parser.add_argument("folder", type=Path, nargs="?", default=default)
    parser.add_argument("--only", choices=["terrain", "decoration"])
    a = parser.parse_args()
    out = Path(a.folder).resolve()
    # The tests refuse the values of another version: its folder is never completed with this one's.
    version, mark = reference.oracle.game_version(), out / "version.txt"
    if out.is_dir() and any(out.iterdir()) and (not mark.is_file() or mark.read_text(encoding="utf-8").strip() != version):
        raise SystemExit(f"{out} holds values of another version of the game, or of an unknown one: give an empty folder")
    out.mkdir(parents=True, exist_ok=True)
    mark.write_text(version + "\n", encoding="utf-8", newline="\n")
    shutil.copy(HERE / "densities.jsonl", out / "synthetic.jsonl")
    java, classpath = reference.installed()
    # The game writes a folder of logs where it runs.
    work = reference.TARGET / "run"
    work.mkdir(parents=True, exist_ok=True)
    with reference.alone():
        for program, words, dimension in starts(out, a.only):
            print(program, dimension, *words[1:3], flush=True)
            command = [java, "-Xmx3G", "-cp", classpath, str(HERE / f"{program}.java"), *words]
            if code := subprocess.run(command, cwd=work, env=os.environ | {"DECOR_DIM": dimension}).returncode:
                raise SystemExit(f"{program} failed (code {code})")


if __name__ == "__main__":
    main()
