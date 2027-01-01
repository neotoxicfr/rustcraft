"""Tests of the comparison of new terrain (`python -I tools/compare/test_worldgen.py`), without the game: small worlds
stand for those of both sides."""

import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import reference  # noqa: E402
import report  # noqa: E402
import run  # noqa: E402
import worldgen  # noqa: E402

n, worlds = worldgen.n, worldgen.worlds
WORDS = "--seed 5 --preset minecraft:normal --dimension minecraft:overworld --chunks 0 0 0 0"
SCENE = f"# A place.\n{WORDS}\n\norder replayed\n"


def chunk(block: str = "minecraft:stone", **fields) -> dict:
    states = {"palette": [block]}
    if " " in block:
        # The second one alone in the first cell.
        rest, first = block.split(" ")
        states = {"palette": [first, rest], "data": worldgen.nbt.Array("L", [0x1111111111111110] + [0x1111111111111111] * 255)}
    section = {"Y": n("b", 4), "block_states": states, "biomes": {"palette": ["minecraft:plains"]}}
    return {"status": "minecraft:full", "sections": [section], **fields}


class InFolder(unittest.TestCase):
    def setUp(self):
        reference.TARGET.mkdir(parents=True, exist_ok=True)
        folder = tempfile.TemporaryDirectory(dir=reference.TARGET)
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)

    def world(self, path: Path, chunks: dict, kind: str = "region") -> Path:
        """Chunks 0 to 31 only."""
        worlds.write_region(path / f"dimensions/minecraft/overworld/{kind}/r.0.0.mca", chunks)
        return path


class Differences(InFolder):
    def found(self, one: dict, other: dict, box=(4, 4, 4, 4), kind: str = "region"):
        sides = [self.world(Path(tempfile.mkdtemp(dir=self.dir)), side, kind) for side in (one, other)]
        found, compared = worldgen.differences(*sides, list(box))
        return {part: (d.where, d.reference, d.ours, d.count) for part, d in found.items()}, compared

    def test_cells_by_what_each_side_holds(self):
        found, compared = self.found({(4, 4): chunk("minecraft:stone minecraft:sand")}, {(4, 4): chunk()})
        self.assertEqual(found, {"region: block_states sand / stone, chunk 4 4, 1 in all": ("chunk 4 4, 64 64 64", "minecraft:sand", "minecraft:stone", 1)})
        self.assertEqual(compared, 1)

    def test_two_rings_around_the_chunks(self):
        full = {(x, 4): chunk() for x in range(1, 8)}
        self.assertEqual(self.found(full, full), ({}, 5))
        found, _ = self.found(full, {at: c for at, c in full.items() if at[0] not in (1, 6)})
        self.assertEqual(found, {"region: chunk": ("chunk 6 4", "a chunk", "nothing", 1)})
        # The points of interest: of the chunks asked for.
        self.assertEqual(self.found({(3, 4): {"Sections": {}}}, {}, kind="poi")[0], {})
        self.assertEqual(self.found({(4, 4): {"Sections": {}}}, {}, kind="poi")[0].keys(), {"poi: chunk"})
        # The mobs: each chunk by its place.
        mobs = {(x, 4): {"Entities": []} for x in (3, 5)}
        self.assertEqual(self.found(mobs, {}, kind="entities")[0].keys(), {"entities: chunk 3 4", "entities: chunk 5 4"})

    def test_what_is_not_compared(self):
        light = chunk()
        light["sections"] = [light["sections"][0] | {"SkyLight": worldgen.nbt.Array("B", [1])}, {"Y": n("b", -5)}]
        self.assertEqual(self.found({(4, 4): light}, {(4, 4): chunk()})[0], {})

        def of(**fields) -> dict:
            pig = {"id": "minecraft:pig", "Pos": [n("d", 0.0)] * 3, **fields}
            return {(4, 4): {"Entities": [{"id": "minecraft:cow", "Pos": pig["Pos"], "Passengers": [pig]}]}}

        self.assertEqual(self.found(of(UUID=n("i", 1), Air=n("s", 300)), of(UUID=n("i", 2)), kind="entities")[0], {})
        found, _ = self.found(of(Air=n("s", 299)), of(), kind="entities")
        self.assertEqual(found, {"entities: Entities": ("chunk 4 4", "Entities[0].Passengers[0].Air: 299s", "nothing", 1)})

    def test_what_an_old_world_leaves(self):
        def of(references, **fields) -> dict:
            return chunk(structures={"References": {"a": worldgen.nbt.Array("L", references)}}, **fields)

        self.assertEqual(self.found({(4, 4): of([1, 2])}, {(4, 4): of([2, 1])})[0], {})
        self.assertEqual(len(self.found({(4, 4): of([1, 2])}, {(4, 4): of([1, 3])})[0]), 1)
        # A chunk our side has not read: around those asked for only.
        self.assertEqual(self.found({(3, 4): chunk()}, {(3, 4): chunk("minecraft:sand", Status="full")}), ({}, 0))
        found, compared = self.found({(4, 4): chunk()}, {(4, 4): chunk(Status="full")})
        self.assertEqual((list(found), compared), (["region: old format"], 0))
        # Heights which are only missing.
        one, other = ({"a": n("i", 1), **more} for more in ({}, {"b": n("i", 2)}))
        for status, count in (("minecraft:light", 0), ("minecraft:full", 1)):
            sides = [{(4, 4): chunk() | {"status": status, "Heightmaps": maps}} for maps in (one, other)]
            self.assertEqual(len(self.found(*sides)[0]), count)
        mobs = [{(4, 4): {"Entities": [], "DataVersion": n("i", version)}} for version in (1, 2)]
        self.assertEqual(self.found(*mobs, kind="entities")[0], {})

    def test_what_our_side_still_has_to_draw(self):
        def of(**fields) -> dict:
            return {(4, 4): {"Entities": [{"id": "minecraft:cow", "Pos": [], **fields}]}}

        ours = of(rc_finalize_structure={"next": n("b", 1)}, Leash=n("b", 1))
        self.assertEqual(self.found(of(variant="a"), ours, kind="entities")[0], {})
        self.assertEqual(len(self.found(of(variant="a"), of(), kind="entities")[0]), 1)
        at = {"id": "a", "x": n("i", 1), "y": n("i", 0), "z": n("i", 0)}
        sides = [{(4, 4): chunk(block_entities=[at | {"time": n(kind, value)}])} for kind, value in (("i", 3), ("s", 3), ("s", 4))]
        self.assertEqual(self.found(*sides[:2])[0], {})
        self.assertEqual(len(self.found(sides[0], sides[2])[0]), 1)

    def test_the_same_angle(self):
        def of(yaw: float) -> dict:
            return {(4, 4): {"Entities": [{"id": "minecraft:cow", "Pos": [], "Rotation": [n("f", yaw), n("f", 0.0)]}]}}

        self.assertEqual(self.found(of(197.97697), of(-162.02303), kind="entities")[0], {})
        self.assertEqual(self.found(of(180.0), of(-180.0), kind="entities")[0], {})
        self.assertEqual(len(self.found(of(10.0), of(11.0), kind="entities")[0]), 1)

    def test_attributes_the_game_has_not_touched(self):
        def of(*attributes) -> dict:
            held = [{"id": name, "base": n("d", base)} for name, base in attributes]
            return {(4, 4): {"Entities": [{"id": "minecraft:cow", "Pos": [], "attributes": held}]}}

        game = of(("minecraft:speed", 0.25))
        self.assertEqual(self.found(game, of(("minecraft:max_health", 10.0), ("minecraft:speed", 0.25)), kind="entities")[0], {})
        own = [("minecraft:speed", 0.25), ("minecraft:spawn_reinforcements", 0.03)]
        self.assertEqual(self.found(game, of(*own), kind="entities")[0], {})
        found, _ = self.found(game, of(("minecraft:speed", 0.5)), kind="entities")
        self.assertEqual([d[1:3] for d in found.values()], [("Entities[0].attributes[0].base: 0.25d", "0.5d")])
        # One of the game which we forget.
        for ours in (of(), of(("minecraft:max_health", 10.0))):
            self.assertEqual(self.found(game, ours, kind="entities")[0].keys(), {"entities: Entities"})

    def test_entities_in_any_order(self):
        cows = [{"id": "minecraft:cow", "Pos": [n("d", x)]} for x in (1.0, 2.0)]
        both = [{(4, 4): {"Entities": listed}} for listed in (cows, cows[::-1])]
        self.assertEqual(self.found(*both, kind="entities")[0], {})
        found, _ = self.found(both[0], {(4, 4): {"Entities": cows[:1]}}, kind="entities")
        self.assertEqual(found.keys(), {"entities: Entities"})

    def test_block_entities_and_ticks_by_place(self):
        def at(x: int, **fields) -> dict:
            return {"id": "a", "x": n("i", x), "y": n("i", 0), "z": n("i", 0), **fields}

        game = chunk(block_entities=[at(1, components={}), at(2)], block_ticks=[at(1, i="a"), at(2, i="a")])
        self.assertEqual(self.found({(4, 4): game}, {(4, 4): game | {"block_entities": [at(2), at(1)]}})[0], {})
        found, _ = self.found({(4, 4): game}, {(4, 4): game | {"block_ticks": game["block_ticks"][::-1]}})
        self.assertEqual(found.keys(), {"region: block_ticks, order"})
        # One the game has not made yet.
        waiting = game | {"block_entities": [at(1, id="DUMMY"), at(2)]}
        self.assertEqual(self.found({(4, 4): waiting}, {(4, 4): game})[0], {})
        found, _ = self.found({(4, 4): waiting}, {(4, 4): game | {"block_entities": [at(2)]}})
        self.assertEqual(found.keys(), {"region: block_entities"})


class Whole(InFolder):
    """`run.py` on a domain of terrain; the game and Rustcraft make what `made` says."""

    def setUp(self):
        super().setUp()
        domain = self.dir / "scenes/worldgen"
        domain.mkdir(parents=True)
        fault = '[fault]\nscene = "plains"\nreplace = "order replayed"\nby = "order reversed"\n'
        (domain / "domain.toml").write_text("terrain = true\n" + fault)
        (domain / "plains.txt").write_text(SCENE)
        (domain / "sea.txt").write_text(SCENE.replace("seed 5", "seed 6"))
        (self.dir / "known.toml").write_text("")
        self.starts, self.game, self.ours = [], {}, {"reversed": {(0, 0): chunk("minecraft:dirt")}}
        target = self.dir / "target"
        for module, values in (
            (run, dict(TARGET=target, CACHE=target / "cache", SCENES=self.dir / "scenes", KNOWN=self.dir / "known.toml")),
            (run, dict(build_probe=lambda: Path(sys.executable))),
            (reference, dict(generate=self.generate, installed=lambda: ("java", "game.jar"), fingerprint=lambda *_: "one")),
            (worldgen.subprocess, dict(run=self.rustcraft)),
        ):
            patcher = mock.patch.multiple(module, **values)
            patcher.start()
            self.addCleanup(patcher.stop)

    def generate(self, given: dict, log: Path):
        self.starts.append([a.seed for a in given.values()])
        for world, a in given.items():
            made = self.game.get((a.seed, len(self.starts)), {(0, 0): chunk()})
            if made is None:
                raise SystemExit("the reference failed (code 1)")
            self.world(world, made)
            world.with_name("world.order").write_text("minecraft:overworld 0 0\nminecraft:overworld 1 0\n")

    def rustcraft(self, command, env, stdout, **_):
        for line in Path(env["COMPARE_WORLDGEN"]).read_text(encoding="utf-8").splitlines():
            world, order, dimension, box, out = line.split("\t")
            self.assertEqual((dimension, box), ("minecraft:overworld", "0 0 0 0"))
            turned = Path(order).read_text().startswith("minecraft:overworld 1")
            made = self.ours.get("reversed" if turned else Path(out).name, {(0, 0): chunk()})
            if made is None:
                stdout.write(f"[ours] {out}: failed: no generator\n")
                continue
            self.world(Path(out), made)
            stdout.write(f"[ours] {out}: 0.10 s\n")

    def run_it(self) -> tuple[bool, str]:
        shown = io.TextIOWrapper(io.BytesIO(), encoding="utf-8", newline="")
        with contextlib.redirect_stdout(shown):
            failed = run.main([])
            shown.flush()
        return failed, shown.buffer.getvalue().decode()

    def test_the_game_makes_each_world_twice_then_no_more(self):
        failed, shown = self.run_it()
        self.assertFalse(failed)
        self.assertRegex(shown, r"(?m)^worldgen/plains +identical +1 events, 11 fields not compared$")
        self.assertRegex(shown, r"(?m)^worldgen +2 +2 +0 +0 +yes +-$")
        self.assertEqual(self.starts, [[5, 6], [6, 5]])
        self.assertFalse(self.run_it()[0])
        self.assertEqual(len(self.starts), 2)

    def test_a_difference_and_a_fault_not_seen(self):
        self.ours = {"worldgen.sea": {(0, 0): chunk("minecraft:sand")}, "reversed": {(0, 0): chunk()}}
        failed, shown = self.run_it()
        self.assertTrue(failed)
        self.assertIn("region: block_states stone / sand, chunk 0 0, 4096 in all (chunk 0 0, 0 64 0): minecraft:stone / minecraft:sand", shown)
        self.assertIn("worldgen: a fault is not seen (plains, order replayed -> order reversed)", shown)

    def test_an_unstable_game_and_a_side_which_fails(self):
        self.game = {(6, 2): {(0, 0): chunk("minecraft:sand")}}
        self.ours["worldgen.plains"] = None
        failed, shown = self.run_it()
        self.assertTrue(failed)
        self.assertRegex(shown, r"(?m)^worldgen/sea +not comparable .*unstable reference: .*stone / minecraft:sand")
        self.assertRegex(shown, r"(?m)^worldgen/plains +different .*our side does not make it: no generator$")
        # The other one is kept.
        self.assertRaises(IndexError, lambda: self.starts[2])
        self.run_it()
        self.assertEqual(self.starts[2:], [[6], [6]])

    def test_an_old_world_which_is_not_there(self):
        (self.dir / "scenes/worldgen/edge.txt").write_text("--from none --chunks 0 0 7 7\norder replayed\n", encoding="utf-8")
        with mock.patch.object(reference, "OLD_WORLDS", self.dir):
            told = self.run_it()[1]
        self.assertRegex(told, r"(?m)^worldgen/edge +not comparable .*no world there")
        self.assertRegex(told, r"(?m)^worldgen/sea +identical")

    def test_a_world_the_game_does_not_make(self):
        self.game = {(6, 1): None}
        self.assertRegex(self.run_it()[1], r"(?m)^worldgen/sea +not comparable .*the game does not make it$")


class Scenes(unittest.TestCase):
    def test_what_a_scene_says(self):
        self.assertEqual(worldgen.scene(SCENE), (WORDS, "replayed"))
        for bad in (WORDS, SCENE.replace("replayed", "as you like"), SCENE + "tick 5\n"):
            with self.subTest(bad=bad), self.assertRaisesRegex(SystemExit, "a scene of terrain is a world"):
                worldgen.scene(bad)

    def test_those_of_the_repository(self):
        plays = [run.Play(d, s) for d in run.domains(run.SCENES) if d.terrain for s in d.scenes]
        self.assertGreater(len(plays), 14)
        for play in plays:
            with self.subTest(scene=play.name):
                words, order = worldgen.scene(play.script())
                self.assertEqual(order, "replayed")
                x0, z0, x1, z1 = reference.asked_world(words).chunks
                for side in (x1 - x0 + 1, z1 - z0 + 1):
                    self.assertIn(side, range(5, 11))
        self.assertEqual(report.NOT_COMPARABLE, "not comparable")


if __name__ == "__main__":
    unittest.main()
