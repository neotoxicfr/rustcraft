"""New terrain: the chunks the official game makes and those Rustcraft makes from the same seed, compared
(`terrain = true` in the `domain.toml` of a folder of scenes of `run.py`).

A scene is a world, in the words of `reference.py gen`, then the order in which our side decorates its chunks: the
decoration of a chunk writes into its neighbours, so two orders give two worlds, and the real game takes the one its
threads happen to give.

    --seed 1234 --preset minecraft:normal --dimension minecraft:the_nether --chunks 0 0 7 7
    order replayed

    --from 26.3 --chunks 5 0 12 7

`--from`: an old world the game goes on with (`reference.py`), where the chunks made join those which are there.

`order replayed`: that of the reference. `order reversed` is the fault of a domain: the same, from the end.

Compared: blocks, biomes, heights, block entities, ticks which wait, marks for the first tick, starts of structures,
entities and points of interest of the chunks asked for, then what the two rings of chunks around them already hold.
"""

import hashlib
import os
import re
import subprocess
import tempfile
import time
from pathlib import Path

import diff_state
import diff_world
import reference
import report

nbt, worlds = reference.oracle.nbt, reference.oracle.worlds

ORDERS = ("replayed", "reversed")
# Chunks around those asked for which the game decorates, or gives their terrain, on the way.
RINGS = 2
# Not compared: what our side does not write as the game does, or what the game itself draws from its clock.
NOT_HELD = [
    "light",
    "chunks further than two from those asked for",
    "points of interest around the chunks asked for (ours: once the chunk is full)",
    "identifiers of the entities, time before the next egg or scute, bonuses of the zombies (generator of the entity)",
    "attributes of an entity only our side writes (the game: those it has touched), order of the entities of a chunk,"
    " place of a rider (that of its mount)",
    "entities the templates put in an unfinished chunk, but for their kind and their place (ours: drawn once it is full)",
    "kind of a block entity the game only makes with its chunk (`DUMMY`)",
    "fields of older versions which the templates of structures still have, `id` of the starts of an old world (ours: kept)",
    "loot table of a vault when it is the default one, `chests/trial_chambers/reward` (ours: kept as the template has it)",
    "order of the chunks a structure is referenced from; heights of an unfinished chunk the game computes when it reads it",
    "old worlds: the version of the chunks of entities, and the chunks our side leaves on the disk as the old version wrote them",
]
OWN_DRAWS = {"UUID", "EggLayTime", "scute_time"}
OLD_FIELDS = {"ArmorItems", "HandItems", "Dimension", "CannotHunt", "Leashed", "food_level", "lastRestock", "CatType", "OwnerUUID"}
# The server draws what the template does not say of this entity once its chunk is full.
TO_FINISH = "rc_finalize_structure"
OWN_ATTRIBUTES = {"minecraft:spawn_reinforcements", "minecraft:knockback_resistance"}


def n(kind: str, value) -> nbt.Num:
    return nbt.Num(kind, value)


# The game reads a field which is not there as this value. It writes some all the same, and only once it has read the
# entity or the block entity: what a template placed is kept as it came here.
UNSAID = {
    "block entity": {
        "components": {},
        "server_data": {},
        "shared_data": {},
        "keepPacked": n("b", 1),
        "listener": {"selector": {"tick": n("l", -1)}, "event_delay": n("i", 0)},
        "cursors": [],
        "last_vibration_frequency": n("i", 0),
        "warning_level": n("i", 0),
        "BrewTime": n("i", 0),
        "Fuel": n("i", 0),
        "speed_multiplier": n("f", 1.0),
        "total_brew_time": n("i", 400),
        "total_fuel": n("i", 20),
        "countdown": n("i", -1),
        "patterns": [],
    },
    "entity": {
        "Air": n("s", 300),
        "Fire": n("s", 0),
        "FallFlying": n("b", 0),
        "FlippedRotation": n("b", 0),
        "HurtByTimestamp": n("i", 0),
        "Invulnerable": n("b", 0),
        "OnGround": n("b", 0),
        "PortalCooldown": n("i", 0),
        "current_impulse_context_reset_grace_time": n("i", 0),
        "fall_distance": n("d", 0.0),
        "Brain": {"memories": {}},
        "Inventory": [],
    },
}


def scene(text: str) -> tuple[str, str]:
    """The words of the world and the order of our side."""
    lines = [line for line in text.splitlines() if line.strip() and not line.startswith("#")]
    if len(lines) != 2 or lines[1].split() not in [["order", order] for order in ORDERS]:
        raise SystemExit(f"a scene of terrain is a world, then `order {'|'.join(ORDERS)}`: {text}")
    return " ".join(lines[0].split()), lines[1].split()[1]


# ---- the official game ----


def kept_world(kept, words: str) -> Path:
    old = reference.old_world(reference.asked_world(words))
    return kept.folder / "worlds" / kept.key("terrain", words, *([content(old)] if old else []))


def content(world: Path) -> str:
    digest = hashlib.sha256()
    for path in sorted(p for p in world.rglob("*") if p.is_file()):
        digest.update(path.relative_to(world).as_posix().encode() + b"\0" + path.read_bytes())
    return digest.hexdigest()


def fill(kept, asked: list[str]) -> dict[str, str]:
    """Makes the worlds missing, each one twice, in two starts of the game and in opposite orders; gives why some
    cannot be kept."""
    problems, missing, started = {}, [], time.monotonic()
    for words in dict.fromkeys(asked):
        try:
            if not kept_world(kept, words).is_dir():
                missing.append(words)
        except SystemExit as e:
            problems[words] = str(e)
    if not missing:
        return problems
    print(f"the game makes {len(missing)} worlds, twice", flush=True)
    (kept.folder / "worlds").mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=kept.folder / "worlds", ignore_cleanup_errors=True) as fresh:
        fresh = Path(fresh)
        for turn, order in (("first", missing), ("second", missing[::-1])):
            given = {fresh / f"{missing.index(words)}-{turn}" / "world": reference.asked_world(words) for words in order}
            try:
                reference.generate(given, fresh / f"{turn}.log")
            except SystemExit as e:
                # The worlds made before are there.
                print(f"    {e}", flush=True)
        for i, words in enumerate(missing):
            one, other = (fresh / f"{i}-{turn}" for turn in ("first", "second"))
            if not (one / "world").is_dir() or not (other / "world").is_dir():
                problems[words] = "the game does not make it"
                continue
            box = reference.asked_world(words).chunks
            found, _ = differences(one / "world", other / "world", box)
            if (one / "world.order").read_bytes() != (other / "world.order").read_bytes():
                found = {"order": diff_state.Difference(0, "", "one", "another", 1)} | found
            if found:
                problems[words] = "unstable reference: " + report.describe(*next(iter(found.items())))
                continue
            try:
                # Whole or not there.
                one.rename(kept_world(kept, words))
            except OSError:
                # Another run has just made the same.
                if not kept_world(kept, words).is_dir():
                    raise
    print(f"    {time.monotonic() - started:.0f} s", flush=True)
    return problems


# ---- our side ----


def play_ours(program: Path, jobs: dict[Path, tuple[Path, str, str]], scratch: Path) -> dict[Path, str]:
    """Makes worlds on Rustcraft: by folder to make, the world of the game, its words, the order. Gives why some fail."""
    listed = []
    for out, (world, words, order) in jobs.items():
        a = reference.asked_world(words)
        lines = world.with_name("world.order").read_text(encoding="utf-8").splitlines()
        if order == "reversed":
            lines.reverse()
        given = scratch / f"{len(listed)}.order"
        given.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
        job = [world.resolve(), given.resolve(), a.dimension, " ".join(map(str, a.chunks)), out.resolve()]
        if old := reference.old_world(a):
            job.append(old.resolve())
        listed.append("\t".join(map(str, job)))
    todo = scratch / "worlds.txt"
    todo.write_text("\n".join(listed) + "\n", encoding="utf-8", newline="\n")
    env = os.environ | {"COMPARE_WORLDGEN": str(todo.resolve())}
    command = [str(program), "compare_worldgen::compare_worldgen", "--exact", "--ignored", "--nocapture"]
    with open(scratch / "said.txt", "w+", encoding="utf-8", errors="replace") as said:
        try:
            subprocess.run(
                command, cwd=reference.ROOT / "crates/rc-sim", env=env, stdout=said, stderr=subprocess.STDOUT, timeout=reference.LIMIT
            )
        except subprocess.TimeoutExpired:
            pass
    told = (scratch / "said.txt").read_text(encoding="utf-8", errors="replace")
    problems = {}
    for out in jobs:
        if not re.search(rf"^\[ours\] {re.escape(str(out.resolve()))}: [\d.]+ s$", told, re.MULTILINE):
            why = re.search(rf"^\[ours\] {re.escape(str(out.resolve()))}: failed: (.*)$", told, re.MULTILINE)
            problems[out] = why[1] if why else "it stopped: " + " ".join(told[-300:].split())
    return problems


# ---- both ----


class Found(diff_world.Found):
    """The cells which differ are counted by what they hold on each side, in each chunk: `known.toml` excuses those of
    one chunk only, and only as many."""

    def add(self, part: str, line: str):
        if part in ("region: block_states", "region: biomes"):
            held = line.rpartition(": ")[2].replace("minecraft:", "")
            part += f" {held}, {line.partition(',')[0]}"
        super().add(part, line)


def differences(game: Path, ours: Path, box: list[int]) -> tuple[dict[str, diff_state.Difference], int]:
    """What differs in and around a box of chunks, by part; how many chunks are compared."""
    found, compared = Found(), 0
    x0, z0, x1, z1 = box
    for kind in worlds.KINDS:
        around = RINGS if kind != "poi" else 0
        sides = [chunks(world, kind, (x0 - around, z0 - around, x1 + around, z1 + around)) for world in (game, ours)]
        for at in sorted(sides[0].keys() | sides[1].keys()):
            place = f"chunk {at[0]} {at[1]}"
            if any(at not in side for side in sides):
                # A chunk has mobs or not on its own: named, so that `known.toml` excuses this one only.
                part = f"{kind}: {place}" if kind == "entities" else f"{kind}: chunk"
                found.add(part, f"{place}: a chunk, only in the {'second' if at in sides[1] else 'first'}")
                continue
            if kind == "region" and "Status" in sides[1][at]:
                if x0 <= at[0] <= x1 and z0 <= at[1] <= z1:
                    found.add("region: old format", f"{place}: left in its old format by our side")
                continue
            compared += kind == "region"
            one, other = (cleaned(kind, side[at]) for side in sides)
            if one.get("status") != "minecraft:full" and "Heightmaps" in one and "Heightmaps" in other:
                other["Heightmaps"] = {key: v for key, v in other["Heightmaps"].items() if key in one["Heightmaps"]}
            for key in ("entities", "Entities"):
                for a, b in zip(one.get(key, []), other.get(key, [])):
                    touched(a, b)
            placed = {tuple(b[axis].value for axis in "xyz"): b for b in other.get("block_entities", [])}
            for block in one.get("block_entities", []):
                its = placed.get(tuple(block[axis].value for axis in "xyz"), {})
                if block["id"] == "DUMMY":
                    block["id"] = its.get("id", "DUMMY")
                its.update({key: v for key, v in block.items() if key in its and same(v, its[key])})
            diff_world.chunk(found, kind, place, at, one, other)
    told = {}
    for part, count in sorted(found.count.items(), key=by_weight):
        cells = part.startswith(tuple(f"region: {kind} " for kind in diff_world.CELLS))
        told[f"{part}, {count} in all" if cells else part] = difference(found.first[part][0], count)
    return told, compared


def by_weight(part: tuple[str, int]) -> tuple[bool, bool, int, str]:
    """Blocks and biomes first, those which differ the most: what is seen."""
    name, count = part
    cells = [name.startswith("region: " + kind) for kind in diff_world.CELLS]
    return not cells[0], not cells[1], -count if any(cells) else 0, name


def difference(line: str, count: int) -> diff_state.Difference:
    for told, one, other in ((", only in the first", None, "nothing"), (", only in the second", "nothing", None)):
        if line.endswith(told):
            where, _, value = line.removesuffix(told).partition(": ")
            return diff_state.Difference(0, where, one or value, other or value, count)
    where, _, values = line.partition(": ")
    one, _, other = values.partition(" / ")
    return diff_state.Difference(0, where, one, other, count)


def chunks(world: Path, kind: str, box: tuple[int, int, int, int]) -> dict:
    x0, z0, x1, z1 = box
    found = {}
    for path in sorted((world / "dimensions").rglob(f"{kind}/r.*.mca")):
        _, rx, rz, _ = path.name.split(".")
        for (x, z), chunk in worlds.read_region(path):
            x, z = int(rx) * 32 + x, int(rz) * 32 + z
            if x0 <= x <= x1 and z0 <= z <= z1:
                found[x, z] = chunk
    return found


def cleaned(kind: str, chunk: dict) -> dict:
    """The chunk without what is not compared."""
    chunk = dict(chunk)
    if kind == "region":
        # A section which only holds light is not one of the terrain.
        chunk["sections"] = [
            {key: value for key, value in section.items() if key not in ("BlockLight", "SkyLight")}
            for section in chunk.get("sections", [])
            if "block_states" in section
        ]
        chunk["block_entities"] = [said(b, "block entity") for b in chunk.get("block_entities", [])]
        for vault in chunk["block_entities"]:
            # As it came with its template here, read then written there.
            if vault.get("config", {}).get("loot_table") == "minecraft:chests/trial_chambers/reward":
                vault["config"] = {key: value for key, value in vault["config"].items() if key != "loot_table"}
        if structures := chunk.get("structures"):
            starts = {name: {k: v for k, v in start.items() if k != "id"} for name, start in structures.get("starts", {}).items()}
            refs = {name: nbt.Array(v.kind, sorted(v.values)) for name, v in structures.get("References", {}).items()}
            chunk["structures"] = structures | {"starts": starts, "References": refs}
    elif kind == "entities":
        chunk.pop("DataVersion", None)
    for key in ("entities", "Entities"):
        if key in chunk:
            chunk[key] = sorted((entity(e) for e in chunk[key]), key=lambda e: (e["id"], [at.value for at in e["Pos"]]))
    return chunk


def said(value: dict, kind: str) -> dict:
    return {key: v for key, v in value.items() if key not in UNSAID[kind] or not same(v, UNSAID[kind][key])}


def same(a, b) -> bool:
    """A number is read the same whatever its size: templates write some shorter than the game does."""
    if isinstance(a, nbt.Num) and isinstance(b, nbt.Num):
        return a.value == b.value
    return nbt.to_bytes(a) == nbt.to_bytes(b)


def entity(value: dict) -> dict:
    value = {key: v for key, v in said(value, "entity").items() if key not in OWN_DRAWS}
    if "Rotation" in value:
        # The same angle, some turns further.
        turns = [round(turn.value, 3) % 360 for turn in value["Rotation"]]
        value["Rotation"] = [n("f", round(turn - 360 if turn >= 180 else turn, 3)) for turn in turns]
    if "attributes" in value:
        value["attributes"] = [a for a in value["attributes"] if a["id"] not in OWN_ATTRIBUTES]
    if "Passengers" in value:
        value["Passengers"] = [{key: v for key, v in entity(e).items() if key != "Pos"} for e in value["Passengers"]]
    return value


def touched(game: dict, ours: dict) -> None:
    """Leaves our entity only what the game writes of it: attributes, in the same order, and fields of old versions."""
    own = {attribute["id"]: attribute for attribute in ours.pop("attributes", [])}
    if held := [own[attribute["id"]] for attribute in game.get("attributes", []) if attribute["id"] in own]:
        ours["attributes"] = held
    for key in OLD_FIELDS - game.keys():
        ours.pop(key, None)
    if ours.pop(TO_FINISH, None):
        for one in (game, ours):
            for key in one.keys() - {"id", "Pos", "Rotation"}:
                del one[key]
    for a, b in zip(game.get("Passengers", []), ours.get("Passengers", [])):
        touched(a, b)


def compare(plays: list, program: Path, kept, known: report.Known, out: Path) -> tuple[list[report.Result], list[report.Fault]]:
    """The scenes of terrain among those of `run.py`: the same verdicts, a chunk compared for an event."""
    scenes = {play: scene(play.script()) for play in plays}
    refused = fill(kept, [scene(play.path.read_text(encoding="utf-8"))[0] for play in plays])
    jobs = {
        out / play.record.removesuffix(".txt"): (kept_world(kept, words) / "world", words, order)
        for play, (words, order) in scenes.items()
        if words not in refused
    }
    with tempfile.TemporaryDirectory(prefix="run-", dir=reference.TARGET, ignore_cleanup_errors=True) as scratch:
        problems = play_ours(program, jobs, Path(scratch)) if jobs else {}
    results, faults, plain = [], [], {}
    for play, (words, _) in scenes.items():
        name, where, ours = play.path.stem, play.domain.name, out / play.record.removesuffix(".txt")
        change = "{1} -> {2}".format(*play.domain.fault)
        if words in refused or ours in problems:
            if play.fault:
                faults.append(report.Fault(where, name, change, False, "not played"))
            elif words in refused:
                results.append(report.Result(where, name, report.NOT_COMPARABLE, refused[words], False))
            else:
                results.append(report.Result(where, name, report.DIFFERENT, f"our side does not make it: {problems[ours]}", False))
            continue
        found, compared = differences(kept_world(kept, words) / "world", ours, reference.asked_world(words).chunks)
        if play.fault:
            # What differs without it proves nothing.
            before = plain.get(play.name)
            says = [report.describe(*d) for d in found.items() if before is not None and before.get(d[0]) != d[1]]
            faults.append(report.Fault(where, name, change, bool(says), says[0] if says else "nothing more differs"))
        else:
            plain[play.name] = found
            results.append(report.judge(where, name, diff_state.Comparison(found, NOT_HELD, compared), known))
    return results, faults
