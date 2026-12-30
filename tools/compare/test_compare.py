"""Tests of the comparison (`python -I tools/compare/test_compare.py`): two records, two worlds, the verdict on
the scenes and the whole run, with a pretended game and a pretended Rustcraft."""

import contextlib
import copy
import io
import json
import os
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import diff_state  # noqa: E402
import diff_world  # noqa: E402
import made  # noqa: E402
import reference  # noqa: E402
import report  # noqa: E402
import run  # noqa: E402

nbt, worlds = reference.oracle.nbt, reference.oracle.worlds


def double(value: float) -> str:
    return struct.pack(">d", value).hex()


def single(value: float) -> str:
    return struct.pack(">f", value).hex()


def line(tick: int, kind: str, number: int, x=0.0, yaw=0.0, hp="-", rng="5deece66d", ground="true") -> str:
    zero = double(0.0)
    return (
        f"{tick} e minecraft:{kind} id {number} pos {double(x)} {zero} {zero} mot {zero} {zero} {zero} "
        f"rot {single(yaw)} {single(0.0)} ground {ground} hp {hp} rng {rng}"
    )


def text(*lines: str) -> str:
    return "\n".join(lines) + "\n"


class InFolder(unittest.TestCase):
    def setUp(self):
        reference.TARGET.mkdir(parents=True, exist_ok=True)
        folder = tempfile.TemporaryDirectory(dir=reference.TARGET)
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)

    def write(self, name: str, content: str) -> Path:
        path = self.dir / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
        return path


class Records(unittest.TestCase):
    def differences(self, one: str, other: str) -> dict:
        return {name: (d.tick, d.where, d.reference, d.ours, d.count) for name, d in diff_state.compare(one, other).differences.items()}

    def test_the_first_tick_and_both_states_of_a_block(self):
        one = text("0 b 1 2 4 minecraft:air", "0 b 1 2 3 minecraft:air", "5 b 1 2 4 minecraft:stone", "9 b 1 2 3 minecraft:dirt")
        other = text("0 b 1 2 4 minecraft:air", "0 b 1 2 3 minecraft:air", "7 b 1 2 4 minecraft:stone", "8 b 1 2 3 minecraft:dirt")
        self.assertEqual(self.differences(one, one), {})
        self.assertEqual(self.differences(one, other), {"block": (5, "1 2 4", "minecraft:stone", "minecraft:air", 2)})
        # One side stops changing, or never saw the block.
        self.assertEqual(self.differences(one, text(*one.splitlines()[:3]))["block"][:4], (9, "1 2 3", "minecraft:dirt", "minecraft:air"))
        self.assertEqual(self.differences(one, "")["block"], (0, "1 2 3", "minecraft:air", "not recorded", 2))

    def test_every_field_of_an_entity_to_the_last_bit(self):
        one = text(line(1, "pig", 7, x=1.0, hp=single(10)), line(2, "pig", 7, x=1.0, hp=single(10)))
        near = 1.0000000000000002
        other = text(line(1, "pig", 7, x=1.0, hp=single(10)), line(2, "pig", 7, x=near, hp=single(9), rng="1", ground="false"))
        self.assertEqual(
            self.differences(one, other),
            {
                "pig.pos": (2, "pig 1 x", "1.0", repr(near), 1),
                "pig.ground": (2, "pig 1", "true", "false", 1),
                "pig.hp": (2, "pig 1", "10.0", "9.0", 1),
                "pig.rng": (2, "pig 1", "5deece66d", "1", 1),
            },
        )

    def test_neither_the_numbers_nor_the_sign_of_zero_count(self):
        one = text(line(1, "falling_block", 7), line(1, "pig", 9), line(1, "falling_block", 12, x=3.0))
        other = text(line(1, "pig", 4, x=-0.0, yaw=-0.0), line(1, "falling_block", 1073741824), line(1, "falling_block", 1073741825, x=3.0))
        self.assertEqual(self.differences(one, other), {})
        # The state of a generator is a number like another.
        self.assertEqual(list(self.differences(text(line(1, "pig", 1, rng="80000000")), text(line(1, "pig", 1, rng="0")))), ["pig.rng"])

    def test_an_entity_which_dies_does_not_shift_the_others(self):
        one = text(line(1, "pig", 1), line(1, "pig", 2, x=5.0), line(2, "pig", 1), line(2, "pig", 2, x=5.0))
        other = text(line(1, "pig", 1), line(1, "pig", 2, x=5.0), line(2, "pig", 2, x=5.0))
        self.assertEqual(self.differences(one, other), {"pig.present": (2, "pig 1", "true", "false", 1)})

    def test_an_entity_back_after_a_tick_is_another_one(self):
        # The game gives a new number to what it reads back; our side keeps its own.
        for between in (["2 b 0 0 0 minecraft:stone"], []):
            one = text(line(1, "pig", 1), *between, line(3, "pig", 8))
            other = text(line(1, "pig", 1), *between, line(3, "pig", 1))
            self.assertEqual(self.differences(one, other), {})

    def test_two_records_of_the_same_tick(self):
        # `region` in another level, at the end of a tick: the same number, or another one, is met there.
        one = text(line(4, "pig", 1), "4 b 0 0 0 minecraft:air", line(4, "pig", 1, x=2.0))
        self.assertEqual(self.differences(one, one), {})
        other = text(line(4, "pig", 1), "4 b 0 0 0 minecraft:air", line(4, "pig", 1, x=3.0))
        self.assertEqual(self.differences(one, other), {"pig.pos": (4, "pig 1 x", "2.0", "3.0", 1)})

    def test_every_field_of_the_player(self):
        def player(tick: int, health: float, said="nothing", z=0.0) -> str:
            return f"{tick} p z {double(z)} health {single(health)} food 20 said {said}"

        one = text(player(1, 20), player(2, 20), player(3, 17.5, "chat:key(a;b)"))
        self.assertEqual(diff_state.read(one).events, 1)
        self.assertEqual(self.differences(one, text(player(1, 20, z=-0.0), *one.splitlines()[1:])), {})
        other = text(player(1, 20), player(2, 19), player(3, 17.5), player(4, 17.5))
        self.assertEqual(
            self.differences(one, other),
            {
                "player.health": (2, "player", "20.0", "19.0", 1),
                "player.said": (3, "player", "chat:key(a;b)", "nothing", 1),
                "player.present": (4, "player", "false", "true", 1),
            },
        )
        found = diff_state.compare("1 p air 300 bed none", "1 p air -")
        self.assertEqual((found.differences, found.not_held), ({}, ["player.air", "player.bed"]))
        with self.assertRaisesRegex(ValueError, "no value"):
            diff_state.read("1 p health")

    def test_what_our_side_does_not_hold_is_told(self):
        found = diff_state.compare(text(line(1, "item", 1)), text(line(1, "item", 1, rng="-")))
        self.assertEqual((found.differences, found.not_held), ({}, ["item.rng"]))
        # What the game does not have either: nothing to tell.
        self.assertEqual(diff_state.compare(text(line(1, "item", 1)), text(line(1, "item", 1))).not_held, [])

        # What our side alone holds is not compared either, and is told too.
        found = diff_state.compare(text(line(1, "item", 1)), text(line(1, "item", 1, hp=single(5))))
        self.assertEqual((found.differences, found.not_held), ({}, ["item.hp (by the game)"]))

    def test_the_first_difference_comes_first(self):
        # Blocks are compared before the entities.
        one = text("0 b 0 0 0 minecraft:air", line(1, "pig", 1), line(1, "cow", 2), line(2, "pig", 1), line(2, "cow", 2), "5 b 0 0 0 minecraft:stone")
        other = text("0 b 0 0 0 minecraft:air", line(1, "pig", 1, x=1.0), line(1, "cow", 2), line(2, "pig", 1), line(2, "cow", 2, x=1.0))
        self.assertEqual(list(diff_state.compare(one, other).differences), ["pig.pos", "cow.pos", "block"])

    def test_what_happens_in_a_scene(self):
        still = [f"0 b 0 0 {z} minecraft:air" for z in range(3)] + [line(tick, "armor_stand", 1) for tick in range(3)]
        self.assertEqual(diff_state.read(text(*still)).events, 0)
        # The box recorded again.
        self.assertEqual(diff_state.read(text("0 b 0 0 0 minecraft:air", "3 b 0 0 0 minecraft:air")).events, 0)
        lives = ["0 b 0 0 0 minecraft:air", "1 b 0 0 0 minecraft:stone", line(1, "pig", 1), line(2, "pig", 1), line(3, "pig", 1, x=1.0)]
        self.assertEqual(diff_state.read(text(*lives)).events, 3)

    def test_a_line_not_understood_is_never_equal(self):
        good = line(1, "pig", 1)
        for bad in (
            "1 s minecraft:entity.pig.ambient",
            "1 b 0 0 minecraft:air",
            good + " extra 1",
            good.replace(" hp ", " life "),
            good.rsplit(" ", 1)[0],
            "nothing",
        ):
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "line 2, "):
                diff_state.compare(text(good, bad), text(good, bad))
        with self.assertRaisesRegex(ValueError, "back in time"):
            diff_state.read(text(line(2, "pig", 1), line(1, "pig", 1)))


    def test_draws_told_in_words(self):
        one = text("0 t loot/stone hand 1 5 nothing", "0 t loot/stone hand 6 9 stone*1", "3 t loot/dirt hand 1 9 dirt*1")
        self.assertEqual(self.differences(one, one), {})
        # The same draws, in other runs.
        cut = text("0 t loot/stone hand 1 2 nothing", "0 t loot/stone hand 3 5 nothing", *one.splitlines()[1:])
        self.assertEqual(self.differences(one, cut), {})
        other = text("0 t loot/stone hand 1 3 nothing", "0 t loot/stone hand 4 9 stone*1")
        self.assertEqual(
            self.differences(one, other),
            {"loot/stone": (0, "hand 4", "nothing", "stone*1", 2), "loot/dirt": (3, "hand 1", "dirt*1", "not recorded", 9)},
        )
        found = diff_state.compare(one, other)
        self.assertEqual((found.events, found.subjects), (18, 2))

    def test_long_words_are_cut_where_they_part(self):
        self.assertEqual(diff_state.parted("same", "sane"), ("same", "sane"))
        one, other = diff_state.parted("a" * 200 + "b" + "c" * 200, "a" * 200 + "d")
        self.assertEqual((one, other), ("..." + "a" * 60 + "b" + "c" * 99 + "...", "..." + "a" * 60 + "d"))


class Made(unittest.TestCase):
    """The lines written from the data of the game, here from a few files."""

    FILES = {
        "recipe/slab": {"type": "minecraft:stonecutting", "ingredient": "#minecraft:rocks", "result": {"id": "minecraft:slab", "count": 2}},
        "recipe/stair": {"type": "minecraft:stonecutting", "ingredient": ["minecraft:stone"], "result": {"id": "minecraft:stair"}},
        "tags/item/rocks": {"values": ["minecraft:stone", {"id": "#minecraft:hard", "required": False}, "minecraft:stone"]},
        "tags/item/hard": {"values": ["minecraft:deepslate"]},
    }

    def setUp(self):
        self.data = made.Data.__new__(made.Data)
        self.data.files = {name: json.dumps(value).encode() for name, value in self.FILES.items()}
        made.expanded.cache_clear()
        self.addCleanup(made.expanded.cache_clear)
        patcher = mock.patch.object(made, "data", lambda: self.data)
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_the_items_of_an_ingredient(self):
        self.assertEqual(self.data.items("#minecraft:rocks"), ["stone", "deepslate"])
        self.assertEqual(self.data.items(["minecraft:stone", "minecraft:dirt"]), ["stone", "dirt"])

    def test_an_offer_for_each_recipe(self):
        lines = made.expanded("distance 3\n  every stonecutting\ntick 1\n").splitlines()
        self.assertEqual((lines[0], lines[-1]), ("distance 3", "tick 1"))
        shown = [line.removeprefix("show stonecutting/") for line in lines if line.startswith("show ")]
        # An offer each, and one more which is not there.
        slate = ["put", "button0", "button1", "taken"]
        self.assertEqual(shown, [f"deepslate {case}" for case in slate] + [f"stone {case}" for case in [*slate[:3], "button2", "taken"]])

    def test_a_scene_without_such_lines_is_played_as_it_is(self):
        self.data.files = {}
        self.assertEqual(made.expanded("setblock 0 0 0 stone\n# every one\ntick 1\n"), "setblock 0 0 0 stone\n# every one\ntick 1\n")
        with self.assertRaisesRegex(SystemExit, "every thing: expected shaped"):
            made.expanded("every thing")


class Worlds(InFolder):
    STATES = ["minecraft:air", {"id": "minecraft:furnace", "properties": {"lit": "false", "facing": "north"}}, "minecraft:stone"]

    def world(self, name: str, chunks: dict) -> Path:
        self.write(f"{name}/level.dat", "")
        path = self.dir / name / "level.dat"
        path.write_bytes(nbt.to_bytes({"Data": {"Time": nbt.Num("l", 5)}}, named=True))
        worlds.write_region(self.dir / name / "dimensions/minecraft/overworld/region/r.-1.0.mca", chunks)
        return self.dir / name

    def chunk(self, cells: list[int], palette: list, **fields) -> dict:
        longs = []
        for i in range(0, 4096, 16):
            value = sum(n << 4 * k for k, n in enumerate(cells[i : i + 16]))
            longs.append(value - (1 << 64) if value >> 63 else value)
        section = {
            "Y": nbt.Num("b", -4),
            "block_states": {"palette": palette, "data": nbt.Array("L", longs)},
            "biomes": {"palette": ["minecraft:plains"]},
        }
        return {"status": "minecraft:full", "sections": [section], **fields}

    def found(self, one: dict, other: dict) -> dict:
        return dict(diff_world.compare(self.world("one", one), self.world("two", other)).count)

    def test_cells_whatever_the_order_of_the_palette(self):
        cells = [n % 3 for n in range(4096)]
        one = {(31, 2): self.chunk(cells, self.STATES)}
        turned = [self.STATES[2], {"id": "minecraft:furnace", "properties": {"facing": "north", "lit": "false"}}, self.STATES[0]]
        self.assertEqual(self.found(one, {(31, 2): self.chunk([2 - n for n in cells], turned)}), {})
        # x 3, y 1, z 2 of the section.
        cells[1 * 256 + 2 * 16 + 3] = 2
        found = diff_world.compare(self.world("one", one), self.world("two", {(31, 2): self.chunk(cells, self.STATES)}))
        self.assertEqual(dict(found.count), {"region: block_states": 1})
        self.assertTrue(found.first["region: block_states"][0].endswith("chunk -1 2, -13 -63 34: minecraft:air / minecraft:stone"))

    def test_each_part_and_each_file(self):
        base = self.chunk([0] * 4096, self.STATES, fluid_ticks=[], InhabitedTime=nbt.Num("l", 3))
        changed = copy.deepcopy(base) | {"InhabitedTime": nbt.Num("l", 4)}
        changed["sections"][0]["biomes"] = {"palette": ["minecraft:desert"]}
        changed["sections"][0]["SkyLight"] = nbt.Array("B", [1])
        expected = {"region: InhabitedTime": 1, "region: biomes": 64, "region: SkyLight": 1, "region: chunk": 1}
        self.assertEqual(self.found({(0, 0): base}, {(0, 0): changed, (1, 0): base}), expected)
        # A chunk less far in its generation: that alone.
        self.assertEqual(self.found({(0, 0): base}, {(0, 0): changed | {"status": "minecraft:biomes"}}), {"region: status": 1})
        self.write("one/data/minecraft/weather.dat", "")
        left, right = self.dir / "one", self.dir / "two"
        self.assertIn("data/minecraft/weather.dat", diff_world.compare(left, right).count)
        with self.assertRaisesRegex(SystemExit, "no world there"):
            diff_world.compare(left, self.dir / "none")

    def test_cells_on_five_bits(self):
        palette = [f"minecraft:b{n}" for n in range(17)]
        cells = [n * 7 % 17 for n in range(4096)]
        longs = [sum(n << 5 * k for k, n in enumerate(cells[i : i + 12])) for i in range(0, 4096, 12)]
        self.assertEqual(diff_world.cells({"palette": palette, "data": nbt.Array("L", longs)}, 16, 4), [palette[n] for n in cells])

    def test_biomes_take_as_few_bits_as_they_can(self):
        for count, bits in ((2, 1), (3, 2), (4, 2), (5, 3), (7, 3)):
            palette = [f"minecraft:b{n}" for n in range(count)]
            cells = [n * 5 % count for n in range(64)]
            a_long = 64 // bits
            longs = [sum(n << bits * k for k, n in enumerate(cells[i : i + a_long])) for i in range(0, 64, a_long)]
            stored = {"palette": palette, "data": nbt.Array("L", longs)}
            with self.subTest(count=count):
                self.assertEqual(diff_world.cells(stored, *diff_world.CELLS["biomes"]), [palette[n] for n in cells])


KNOWN = """
[[known]]
scene = "redstone/clock"
fields = ["block", "pig.rot"]
reason = "chosen"
date = 2026-12-23
"""
CHANGED = diff_state.Difference(4, "1 2 3", "minecraft:air", "minecraft:stone", 2)


class Verdict(InFolder):
    def judge(self, known: report.Known, scene: str, events: int, **found) -> report.Result:
        differences = {name.replace("_", "."): d for name, d in found.items()}
        return report.judge("redstone", scene, diff_state.Comparison(differences, [], events), known)

    def test_verdicts(self):
        known = report.Known(self.write("known.toml", KNOWN), {"redstone/clock"})
        seen = [
            self.judge(known, "clock", 3),
            self.judge(known, "clock", 3, block=CHANGED),
            self.judge(known, "clock", 3, block=CHANGED, pig_pos=CHANGED),
            self.judge(known, "torch", 3, block=CHANGED),
            self.judge(known, "torch", 0),
        ]
        self.assertEqual(
            [(r.status, r.expected, r.says) for r in seen],
            [
                ("identical", True, ""),
                ("not comparable", True, "choice: chosen"),
                ("different", False, "tick 4, pig.pos (1 2 3): minecraft:air / minecraft:stone"),
                ("different", False, "tick 4, block (1 2 3): minecraft:air / minecraft:stone"),
                ("not comparable", False, "nothing happens in it"),
            ],
        )
        # Half of the entry served; a scene not played says nothing of it.
        self.assertEqual(known.useless({"redstone/clock"}), ["redstone/clock: pig.rot"])
        self.assertEqual(known.useless(set()), [])

    def test_entries_refused(self):
        with self.assertRaisesRegex(SystemExit, "no scene redstone/clock"):
            report.Known(self.write("known.toml", KNOWN), {"redstone/torch"})
        with self.assertRaisesRegex(SystemExit, "expected scene, fields, reason, date"):
            report.Known(self.write("known.toml", KNOWN.replace("date = 2026-12-23", "")), {"redstone/clock"})
        with self.assertRaisesRegex(SystemExit, "expected scene"):
            report.Known(self.write("known.toml", KNOWN.replace("[\"block\", \"pig.rot\"]", '"block"')), {"redstone/clock"})


class Domains(InFolder):
    def test_those_of_the_repository(self):
        domains = run.domains(run.SCENES)
        self.assertEqual(len(next(d for d in domains if d.name == "redstone").scenes), 23)
        scenes = {scene for d in domains for scene in d.scenes}
        # Every scene belongs to one, but the scripts played before others.
        self.assertEqual({p for p in run.SCENES.rglob("*.txt") if p.parent.name != "before"} - scenes, set())
        for play in run.chosen(domains, [], [], "full"):
            if play.fault:
                with self.subTest(domain=play.domain.name):
                    self.assertNotEqual(play.script(), run.Play(play.domain, play.path).script())
        report.Known(run.KNOWN, {run.Play(d, s).name for d in domains for s in d.scenes})

    def test_refused(self):
        self.write("a/clock.txt", "tick 1")
        fault = '[fault]\nscene = "clock"\nreplace = "tick"\nby = "wait"\n'
        for bad, told in (
            ("", "a .fault. is expected"),
            (fault.replace("clock", "torch"), "no scene torch"),
            ('level = "quick"\n' + fault, "only level"),
            ('wolrd = "--seed 5"\n' + fault, "expected scenes, before, world"),
            ('before = "none.txt"\n' + fault, "or no .*none.txt"),
        ):
            self.write("a/domain.toml", bad)
            with self.subTest(bad=bad), self.assertRaisesRegex(SystemExit, told):
                run.domains(self.dir)
        self.write("a/domain.toml", fault.replace('"tick"', '"delay"'))
        plays = run.chosen(run.domains(self.dir), [], [], "quick")
        with self.assertRaisesRegex(SystemExit, "its fault changes nothing"):
            plays[-1].script()

    def test_choice(self):
        fault = '[fault]\nscene = "clock"\nreplace = "tick"\nby = "wait"\n'
        for folder, level in (("mobs/farm", ""), ("mobs/wild", ""), ("long", 'level = "full"\n')):
            self.write(f"{folder}/clock.txt", "tick 1")
            self.write(f"{folder}/{Path(folder).name}.txt", "tick 1")
            self.write(f"{folder}/domain.toml", level + fault)
        domains = run.domains(self.dir)

        def records(only=(), names=(), level="quick"):
            return [play.record for play in run.chosen(domains, list(only), list(names), level)]

        farm = ["mobs.farm.clock.txt", "mobs.farm.farm.txt"]
        wild = ["mobs.wild.clock.txt", "mobs.wild.wild.txt"]
        self.assertEqual(records(), farm + wild + ["mobs.farm.clock.fault.txt", "mobs.wild.clock.fault.txt"])
        self.assertEqual(records(["mobs"]), records())
        self.assertEqual(records(["mobs/farm"]), farm + ["mobs.farm.clock.fault.txt"])
        self.assertEqual(len(records(level="full")), 9)
        self.assertEqual(records(names=["clock"]), ["long.clock.txt", farm[0], wild[0]])
        self.assertEqual(records(names=["mobs/wild/clock"]), [wild[0]])
        for only, names in ((["mob"], []), ([], ["torch"]), (["long"], ["farm"])):
            with self.subTest(only=only, names=names), self.assertRaisesRegex(SystemExit, "no (domain|scene)"):
                records(only, names)


def pretend(script: str) -> str:
    """A record in which each step of the script changes the same block."""
    steps = [step for step in script.splitlines() if step]
    return text("0 b 0 0 0 minecraft:air", *(f"{i} b 0 0 0 {step.replace(' ', '_')}" for i, step in enumerate(steps, 1)))


class Run(InFolder):
    """The whole run; the game and Rustcraft write what `pretend` says, except where a test changes it."""

    def setUp(self):
        super().setUp()
        self.write("scenes/before/builds.txt", "gamerule spawn_mobs false\n")
        self.write("scenes/redstone/domain.toml", 'before = "../before/builds.txt"\n[fault]\nscene = "clock"\nreplace = "=1"\nby = "=2"\n')
        self.write("scenes/redstone/clock.txt", "setblock delay=1\ntick 5\n")
        self.write("scenes/redstone/torch.txt", "setblock torch\ntick 5\n")
        self.write("known.toml", "")
        self.starts = []
        # By record: what a side writes in its place; None, nothing.
        self.game, self.ours = {}, {}
        self.fingerprint = "one"
        target = self.dir / "target"
        self.patch(run, TARGET=target, CACHE=target / "cache", SCENES=self.dir / "scenes", KNOWN=self.dir / "known.toml")
        self.patch(run, play_ours=self.play_ours, build_probe=lambda: Path(sys.executable))
        self.patch(reference, play=self.play, main=self.generate, installed=lambda: ("java", "game.jar"))
        self.patch(reference, fingerprint=lambda java, classpath: self.fingerprint)

    def patch(self, module, **values):
        patcher = mock.patch.multiple(module, **values)
        patcher.start()
        self.addCleanup(patcher.stop)

    def generate(self, words):
        self.starts.append(["gen", *words[2:]])
        Path(words[1]).mkdir()

    def play(self, world, scripts, out, before, guest=None):
        self.starts.append([s.name for s in scripts])
        self.assertTrue(world.is_dir())
        self.assertEqual(before.name, "builds.txt")
        out.mkdir()
        failed = False
        for script in scripts:
            record = self.game.get(script.name, pretend)
            if record:
                (out / script.name).write_text(record(script.read_text()))
            else:
                failed = True
                print(f"{script.name}, line 1: no such block", file=sys.stderr)
            yield script.stem, bool(record), 5, 0.1
        if failed:
            raise SystemExit("the reference failed (code 1)")

    def play_ours(self, program, world, scripts, out, before, scratch):
        problems = {}
        for script in scripts:
            record = self.ours.get(script.name, pretend)
            if record:
                (out / script.name).write_text(record(script.read_text()))
            else:
                problems[script.name] = "stopped by a panic"
        return problems

    def run_it(self, *words) -> tuple[bool, dict[str, str], str]:
        shown = io.TextIOWrapper(io.BytesIO(), encoding="utf-8", newline="")
        with contextlib.redirect_stdout(shown):
            failed = run.main(list(words))
            shown.flush()
        told = json.loads((self.dir / "target/report.json").read_text())
        self.assertEqual(bool(told["failures"]), failed)
        return failed, {s["scene"]: s["status"] for s in told["scenes"]}, shown.buffer.getvalue().decode()

    SAME = {"clock": "identical", "torch": "identical"}

    def test_the_game_is_played_twice_then_no_more(self):
        failed, statuses, shown = self.run_it()
        self.assertEqual((failed, statuses), (False, self.SAME))
        self.assertRegex(shown, r"(?m)^redstone/clock +identical")
        self.assertRegex(shown, r"(?m)^redstone +2 +2 +0 +0 +yes +-$")
        both = ["redstone.clock.txt", "redstone.torch.txt"]
        self.assertEqual(self.starts, [["gen", *run.FLAT.split()], both, both[::-1]])
        self.starts.clear()
        self.assertEqual(self.run_it()[:2], (False, self.SAME))
        self.assertEqual(self.starts, [])
        # Only what changed is played again.
        self.write("scenes/redstone/torch.txt", "setblock torch\ntick 6\n")
        self.assertFalse(self.run_it()[0])
        self.assertEqual(self.starts, [both[1:], both[1:]])
        self.starts.clear()
        self.write("scenes/before/builds.txt", "gamerule spawn_mobs true\n")
        self.assertFalse(self.run_it()[0])
        self.assertEqual(self.starts, [both, both[::-1]])
        self.starts.clear()
        # Another version of the game, or of its server.
        self.fingerprint = "two"
        self.assertFalse(self.run_it()[0])
        self.assertEqual(len(self.starts), 3)

    def test_a_difference(self):
        self.ours["redstone.torch.txt"] = lambda script: pretend(script).replace("tick_5", "tick_6")
        failed, statuses, shown = self.run_it()
        self.assertEqual((failed, statuses), (True, self.SAME | {"torch": "different"}))
        self.assertIn("tick 2, block (0 0 0): tick_5 / tick_6", shown)
        self.assertIn("run.py --scene redstone/torch", shown)
        self.assertIn("tick 2, block (0 0 0): tick_5 / tick_6; 1 in all", (self.dir / "target/report.md").read_text())
        # Alone, without the fault of its domain.
        self.assertEqual(self.run_it("--scene", "torch")[1], {"torch": "different"})
        # A choice, then a choice which no longer serves.
        self.write("known.toml", KNOWN.replace("clock", "torch").replace(', "pig.rot"', ""))
        self.assertEqual(self.run_it()[:2], (False, self.SAME | {"torch": "not comparable"}))
        self.ours.clear()
        failed, statuses, shown = self.run_it()
        self.assertEqual((failed, statuses), (True, self.SAME))
        self.assertIn("no longer serves: redstone/torch: block", shown)

    def test_a_fault_not_seen(self):
        # Our side does not hear the delay.
        self.ours["redstone.clock.fault.txt"] = lambda script: pretend(script.replace("=2", "=1"))
        failed, statuses, shown = self.run_it()
        self.assertEqual((failed, statuses), (True, self.SAME))
        self.assertIn("redstone: a fault is not seen (clock, =1 -> =2): nothing more differs", shown)
        # What differs without the fault does not prove that it is seen.
        for name in ("redstone.clock.txt", "redstone.clock.fault.txt"):
            self.ours[name] = lambda script: pretend("setblock deaf")
        self.assertIn("redstone: a fault is not seen", self.run_it()[2])

    def test_an_unstable_game(self):
        times = iter(range(9))
        self.game["redstone.torch.txt"] = lambda script: pretend(script) + f"9 b 0 0 0 {next(times)}\n"
        for first in (0, 2):
            failed, statuses, shown = self.run_it()
            self.assertEqual((failed, statuses), (True, self.SAME | {"torch": "not comparable"}))
            self.assertIn(f"unstable reference: tick 9, block (0 0 0): {first} / {first + 1}", shown)

    def test_an_old_program_is_told(self):
        source = self.write("crates/rc-sim/src/lib.rs", "")
        program = self.write("rc_sim.exe", "")
        self.patch(run, ROOT=self.dir)
        for age, told in ((-60, False), (60, True)):
            changed = program.stat().st_mtime + age
            os.utime(source, (changed, changed))
            self.assertEqual("BEFORE the last change of the sources" in self.run_it("--probe", str(program))[2], told)
        # Cargo has just said that it is up to date, whatever changed in the crates it does not use.
        self.patch(run, build_probe=lambda: program)
        self.assertNotIn("BEFORE", self.run_it()[2])

    def test_a_side_which_does_not_play(self):
        self.game["redstone.torch.txt"] = None
        failed, statuses, shown = self.run_it()
        self.assertEqual((failed, statuses), (True, self.SAME | {"torch": "not comparable"}))
        self.assertIn("the game does not play it: redstone.torch.txt, line 1: no such block", shown)
        # Refused by the first start, not asked again of the second.
        self.assertEqual(self.starts[1:], [["redstone.clock.txt", "redstone.torch.txt"], ["redstone.clock.txt"]])
        self.game.clear()
        self.ours["redstone.clock.txt"] = None
        failed, statuses, shown = self.run_it()
        self.assertEqual((failed, statuses), (True, self.SAME | {"clock": "different"}))
        self.assertIn("our side does not play it: stopped by a panic", shown)

    def test_what_is_not_compared_is_told_on_the_line(self):
        self.write("scenes/redstone/torch.txt", "pig")
        for side, rng in ((self.game, "1"), (self.ours, "-")):
            side["redstone.torch.txt"] = lambda script, rng=rng: text(line(0, "pig", 1), line(1, "pig", 1, x=1.0, rng=rng))
        failed, statuses, shown = self.run_it()
        self.assertEqual((failed, statuses), (False, self.SAME))
        self.assertRegex(shown, r"(?m)^redstone/torch +identical +1 events, 1 fields not compared$")
        self.assertRegex(shown, r"(?m)^redstone/clock +identical +2 events$")

    def test_no_game(self):
        def none():
            raise FileNotFoundError("no 26.3.jar")

        self.patch(reference, installed=none)
        with self.assertRaisesRegex(SystemExit, "the official game is not installed: no 26.3.jar"):
            self.run_it()

    def test_a_scene_in_which_nothing_happens(self):
        self.write("scenes/redstone/torch.txt", "")
        failed, statuses, shown = self.run_it()
        self.assertEqual((failed, statuses), (True, self.SAME | {"torch": "not comparable"}))
        self.assertIn("nothing happens in it", shown)


class OurSide(InFolder):
    def test_what_the_probe_is_given_and_says(self):
        scripts = [self.write(f"a/{name}.txt", "tick 1") for name in ("clock", "torch", "wire")]
        out = self.dir / "out"
        out.mkdir()
        given = []

        def played(command, env, **_):
            given.append((command[1:], env))
            for script in env["COMPARE_SCRIPT"].split(os.pathsep):
                if Path(script).stem == "clock":
                    (out / "clock.txt").write_text("0 b 0 0 0 minecraft:air\n")
            said = f"[ours] {scripts[1]}: failed: torch.txt, line 1, tick 1: bad\nthread panicked\n"
            return subprocess.CompletedProcess(command, 1, said)

        with (
            mock.patch.object(run.subprocess, "run", played),
            mock.patch.object(run, "AT_ONCE", 2),
            mock.patch.dict(os.environ, {"COMPARE_BEFORE": "left over"}),
        ):
            problems = run.play_ours(Path("rc_sim"), self.dir, scripts, out, None, self.dir)
        self.assertEqual(len(given), 2)
        words, env = given[0]
        self.assertEqual(words[:3], ["compare_probe::compare_scene", "--exact", "--ignored"])
        self.assertNotIn("COMPARE_BEFORE", env)
        self.assertEqual(env["TMP"], str(self.dir.resolve()))
        self.assertEqual(problems.keys(), {"torch.txt", "wire.txt"})
        self.assertEqual(problems["torch.txt"], "torch.txt, line 1, tick 1: bad")
        self.assertRegex(problems["wire.txt"], "^it stopped: .*panicked$")

    def test_a_side_which_never_ends(self):
        scripts = [self.write(f"a/{name}.txt", "tick 1") for name in ("clock", "torch", "wire", "zero")]
        # Windows gives what was said as text, the others as bytes.
        for n, said in enumerate(("torch starts\n", b"torch starts\n", None)):
            out = self.dir / f"out{n}"
            out.mkdir()

            def hangs(command, env, timeout, **_):
                if "clock" not in env["COMPARE_SCRIPT"]:
                    (out / "zero.txt").write_text("0 b 0 0 0 minecraft:air\n")
                    return subprocess.CompletedProcess(command, 0, "")
                (out / "clock.txt").write_text("0 b 0 0 0 minecraft:air\n")
                raise subprocess.TimeoutExpired(command, timeout, output=said)

            with self.subTest(said=said), mock.patch.object(run.subprocess, "run", hangs), mock.patch.object(run, "AT_ONCE", 3):
                problems = run.play_ours(Path("rc_sim"), self.dir, scripts, out, None, self.dir)
                # The scene which hangs, then those it kept from being played; the next start plays its own.
                told = "torch starts " if said else ""
                expected = {"torch.txt": f"it stopped: {told}stopped after 1800 s", "wire.txt": "not reached: it stopped in torch.txt"}
                self.assertEqual(problems, expected)
                self.assertIn("stopped after 1800 s", (out / "log.txt").read_text())

    def test_a_side_which_does_not_build(self):
        with (
            mock.patch.object(run.subprocess, "run", return_value=subprocess.CompletedProcess([], 101, "")),
            self.assertRaisesRegex(SystemExit, "our side does not build"),
        ):
            run.build_probe()

    def test_the_program_cargo_builds(self):
        said = 'cargo-file: waiting\n{"reason":"compiler-artifact","executable":null}\n{"executable":"D:/rc_sim.exe"}\n{"reason":"build-finished"}\ndone\n'
        with (
            mock.patch.object(run.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, said)) as cargo,
            mock.patch.dict(os.environ, {"COMPARE_CARGO": "pwsh -File D:/queue.ps1"}),
        ):
            self.assertEqual(run.build_probe(), Path("D:/rc_sim.exe"))
        self.assertEqual(cargo.call_args[0][0][:4], ["pwsh", "-File", "D:/queue.ps1", "test"])


class Reference(InFolder):
    def test_what_a_record_depends_on(self):
        one = reference.fingerprint("java", "26.3.jar")
        self.assertEqual(one, reference.fingerprint("java", "26.3.jar"))
        self.assertNotEqual(one, reference.fingerprint("java", "26.4.jar"))
        source = self.write("RefServer.java", "class RefServer {}")
        with mock.patch.object(reference, "SOURCES", [source]):
            other = reference.fingerprint("java", "26.3.jar")
            source.write_bytes(b"class RefServer {}\r\n")
            ends = reference.fingerprint("java", "26.3.jar")
            source.write_bytes(b"class RefServer {}\n")
            self.assertEqual(ends, reference.fingerprint("java", "26.3.jar"))
        self.assertEqual(len({one, other, ends}), 3)

    def test_one_game_at_a_time(self):
        path = self.dir / "java.lock"
        with mock.patch.dict(os.environ, {"RUSTCRAFT_JAVA_LOCK": str(path)}), open(path, "a+b") as other:
            with reference.alone():
                self.assertFalse(reference.taken(other))
            self.assertTrue(reference.taken(other))

    def test_a_start_of_the_game_holds_the_lock(self):
        path = self.dir / "java.lock"
        with open(path, "a+b") as other:

            def build(java, classpath):
                self.assertFalse(reference.taken(other))
                return self.dir

            says = [sys.executable, "-c", "print('[ref]\\tscene\\tone')"]
            with (
                mock.patch.dict(os.environ, {"RUSTCRAFT_JAVA_LOCK": str(path)}),
                mock.patch.multiple(reference, TARGET=self.dir, installed=lambda: ("", ""), build=build, command=lambda *_: says),
            ):
                game = reference.run(self.dir / "java.log", "scene")
                self.assertEqual(next(game), ["scene", "one"])
                self.assertFalse(reference.taken(other))
                self.assertEqual(list(game), [])
            self.assertTrue(reference.taken(other))


if __name__ == "__main__":
    unittest.main()
