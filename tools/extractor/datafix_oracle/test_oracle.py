"""Reference converter tests (`python -I tools/extractor/datafix_oracle/test_oracle.py`): where the
game and Java are looked for, the notations, the comparison of worlds and, with the official game
installed, the converter's lists, cases and reports (skipped without it)."""

import contextlib
import gzip
import io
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
import nbt  # noqa: E402
import oracle  # noqa: E402
import worlds  # noqa: E402

VERSION = 4950


def environment(**variables):
    return mock.patch.dict(os.environ, variables, clear=True)


def game_installed() -> bool:
    try:
        mc = oracle.game_dir()
        oracle.java(mc)
        return all(Path(p).is_file() for p in oracle.classpath(mc, oracle.game_version()))
    except (OSError, SystemExit):
        return False


def small_nbt() -> bytes:
    """An unnamed root holding only its data version."""
    name = b"DataVersion"
    return b"\x0a\x00\x00" + b"\x03" + struct.pack(">H", len(name)) + name + struct.pack(">i", VERSION) + b"\x00"


class Search(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)

    def file(self, *parts: str) -> Path:
        path = self.dir.joinpath(*parts)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch()
        return path

    def test_game_folder(self):
        home = {"HOME": str(self.dir), "USERPROFILE": str(self.dir)}
        with environment(**home):
            self.assertEqual(oracle.game_dir(), self.dir / ".minecraft")
        with environment(APPDATA=str(self.dir / "roaming"), **home):
            self.assertEqual(oracle.game_dir(), self.dir / "roaming" / ".minecraft")
        with environment(RUSTCRAFT_MC_DIR=str(self.dir / "game"), APPDATA=str(self.dir / "roaming"), **home):
            self.assertEqual(oracle.game_dir(), self.dir / "game")

    def test_a_java_that_is_gone_is_passed_over(self):
        for system, exe in (("Windows", "java.exe"), ("Linux", "java")):
            with mock.patch("platform.system", return_value=system):
                home = self.file(system, "jdk", "bin", exe).parent.parent
                chosen = self.file(system, "chosen", exe)
                gone = str(self.dir / system / "gone" / exe)
                mc = self.dir / system / ".minecraft"
                with environment(RUSTCRAFT_JAVA=gone, JAVA_HOME=str(home)):
                    self.assertEqual(oracle.java(mc), str(home / "bin" / exe))
                with environment(RUSTCRAFT_JAVA=str(chosen), JAVA_HOME=str(home)):
                    self.assertEqual(oracle.java(mc), str(chosen))
                with environment(RUSTCRAFT_JAVA=gone, JAVA_HOME=str(self.dir / "gone")):
                    self.assertRaises(SystemExit, oracle.java, mc)


class Notation(unittest.TestCase):
    def test_every_type_goes_through_bytes_and_text(self):
        text = (
            r'{a: 1b, b: -2s, c: 3, d: 4L, e: 0.1f, f: 1.0E10d, g: "q\"\\\n\u0001é", "h i": [B; -1, 2], '
            r'j: [I;], k: [L; 5], l: [1b, "a", {}], m: [], n: [{}, {a: []}], o: 16777216.0f}'
        )
        value = nbt.from_text(text)
        self.assertEqual(value["f"], nbt.Num("d", 1e10))
        self.assertEqual(value["g"], 'q"\\\n\x01é')
        self.assertEqual(nbt.from_text(nbt.to_text(value, width=10)), value)
        back = nbt.from_bytes(nbt.to_bytes(value))
        self.assertEqual(nbt.one_line(back), nbt.one_line(value))
        self.assertEqual(nbt.from_bytes(nbt.to_bytes(value, named=True), named=True), back)

    def test_text_beyond_sixteen_bits_and_zero(self):
        text = "\0\U0001f600"
        self.assertEqual(nbt.to_bytes(text), b"\x08\0\x08\xc0\x80\xed\xa0\xbd\xed\xb8\x80")
        self.assertEqual(nbt.from_bytes(nbt.to_bytes(text)), text)

    def test_wrong_text_is_refused(self):
        for text in ("{a: 1", "{a 1}", '"a', "[1, 2] 3", "{a: }", "[I; 1, x]"):
            with self.subTest(text), self.assertRaises(ValueError):
                nbt.from_text(text)
        with self.assertRaises(ValueError):
            nbt.to_text([nbt.Num("f", float("inf"))])

    def test_json_keeps_whole_numbers_apart(self):
        value = nbt.from_json('{"a": 3, "b": 1.0, "c": 5000000000, "d": true, "e": [1, "x"]}')
        self.assertEqual(nbt.one_line(value), '{a: 3, b: 1.0d, c: 5000000000L, d: true, e: [1, "x"]}')
        self.assertEqual(nbt.from_json(nbt.to_json(value)), value)

    def test_case_names(self):
        with tempfile.TemporaryDirectory() as folder:

            def read(name: str, text: str):
                path = Path(folder) / name
                path.write_text(text, encoding="utf-8")
                return oracle.read_case(path)

            raids = read("saved_data_raids_1343_to1493_a.in.snbt", "{}")
            self.assertEqual(raids, ("saved_data_raids", "1343..1493", {}))
            self.assertEqual(read("level_-1_no_version.in.snbt", "{}"), ("level", "-1", {}))
            table = read("advancements_1500_a.in.snbt", "{DataVersion: 1500, x: 1}")
            self.assertEqual(table, ("advancements", "1500", {"x": nbt.Num("i", 1)}))
            files = '{level.dat: {Data: {DataVersion: 2860}}}'
            self.assertEqual(read("world_2860_a.in.snbt", files), ("world", "2860", nbt.from_text(files)))
            for name, text in (
                ("world_2861_a.in.snbt", files),
                ("player_a.in.snbt", "{}"),
                ("player_100_a.in.snbt", "{DataVersion: 99}"),
                ("player_100_a.in.snbt", "{"),
            ):
                with self.subTest(name), self.assertRaises(SystemExit):
                    read(name, text)


class Worlds(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)

    def compared(self) -> list[str]:
        with contextlib.redirect_stdout(io.StringIO()) as out:
            worlds.compare(self.dir / "a", self.dir / "b")
        return out.getvalue().splitlines()

    def test_regions(self):
        path = self.dir / "r.-1.2.mca"
        big = nbt.Array("B", list(os.urandom(5000)))
        chunks = {(0, 0): {"a": big._replace(values=[v - 128 for v in big.values])}, (31, 31): {"b": "x"}}
        worlds.write_region(path, chunks)
        self.assertEqual(path.stat().st_size % worlds.SECTOR, 0)
        self.assertEqual(dict(worlds.read_region(path)), chunks)

    def test_whole_worlds(self):
        files = nbt.from_text(
            '{"level.dat": {Data: {a: 1b}}, "region/r.0.0.mca": {"0 31": {b: "x"}}, "stats/a.json": "{}\\n"}'
        )
        worlds.write_world(self.dir / "w", files)
        (self.dir / "w" / "session.lock").write_text("lock")
        self.assertEqual(worlds.read_world(self.dir / "w"), files)

    def test_every_compression_and_a_chunk_in_its_own_file(self):
        path, value = self.dir / "r.-1.2.mca", {"a": nbt.Num("i", 1)}
        raw = nbt.to_bytes(value, named=True)
        blocks = [(1, gzip.compress(raw)), (3, raw), (0x81, b"")]
        table, body = bytearray(2 * worlds.SECTOR), b""
        for i, (scheme, data) in enumerate(blocks):
            table[i * 4 : i * 4 + 4] = ((2 + i) << 8 | 1).to_bytes(4, "big")
            body += (struct.pack(">iB", len(data) + 1, scheme) + data).ljust(worlds.SECTOR, b"\0")
        path.write_bytes(table + body)
        (self.dir / "c.-30.64.mcc").write_bytes(gzip.compress(raw))
        self.assertEqual(dict(worlds.read_region(path)), {(x, 0): value for x in range(3)})
        path.write_bytes(table + body.replace(b"\x03\x0a", b"\x04\x0a", 1))
        with self.assertRaisesRegex(ValueError, "chunk 1 0: compression 4"):
            dict(worlds.read_region(path))

    def test_dimensions(self):
        for folder, name in (
            ("region", "minecraft:overworld"),
            ("DIM-1/entities", "minecraft:the_nether"),
            ("DIM1/poi", "minecraft:the_end"),
            ("dimensions/mymod/deep/cave/region", "mymod:deep/cave"),
        ):
            self.assertEqual(worlds.dimension(Path(folder)), name)
        self.assertRaises(ValueError, worlds.dimension, Path("backup/region"))

    def test_differences(self):
        def found(left: str, right: str) -> list[str]:
            return list(worlds.differences(nbt.from_text(left), nbt.from_text(right)))

        self.assertEqual(found("{a: 1, b: [1, {c: 2}]}", "{b: [1, {c: 2}], a: 1}"), [])
        self.assertEqual(found("{a: 1, b: [1, {c: 2}]}", "{a: 1b, b: [1, {c: 3}]}"), ["a: 1 / 1b", "b[1].c: 2 / 3"])
        self.assertEqual(found("{a: 1}", '{"b c": 1}'), ["a: 1, only in the first", '"b c": 1, only in the second'])
        self.assertEqual(found("[1, 2]", "[2, 1, 3]"), ["the root: [1, 2] / [2, 1, 3]"])
        self.assertEqual(found("[0.0d]", "[-0.0d]"), ["[0]: 0.0d / -0.0d"])
        self.assertEqual(found("[]", "[I;]"), ["the root: [] / [I;]"])

    def test_two_worlds(self):
        one, two = {"a": nbt.Num("i", 1)}, {"a": nbt.Num("i", 2)}
        for side, data in (("a", one), ("b", two)):
            region = self.dir / side / "region"
            worlds.write_region(region / "r.0.0.mca", {(0, 0): data, (1 if side == "a" else 2, 0): one})
            (region.parent / "session.lock").write_text(side)
            (region.parent / "icon.png").write_text(side)
            (region.parent / "level.dat").write_bytes(nbt.to_bytes(data, named=True))
            (region.parent / "stats.json").write_text('{"x": 1, "y": 2}' if side == "a" else '{"y": 2, "x": 1}')
        (self.dir / "a" / "raids.dat").write_bytes(gzip.compress(nbt.to_bytes(one, named=True)))
        self.assertEqual(
            self.compared(),
            [
                "icon.png: other content",
                "level.dat: a: 1 / 2",
                "raids.dat: only in the first",
                "region/r.0.0.mca: chunk 0 0: a: 1 / 2",
                "region/r.0.0.mca: chunk 1 0: only in the first",
                "region/r.0.0.mca: chunk 2 0: only in the second",
                "6 differences in 5 files",
            ],
        )


@unittest.skipUnless(game_installed(), "official game not installed")
class Converter(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name) / "with a space"
        self.dir.mkdir()
        self.input = self.dir / "in.nbt"
        self.input.write_bytes(small_nbt())

    def run_oracle(self, *args) -> subprocess.CompletedProcess:
        cmd = [sys.executable, "-I", str(HERE / "oracle.py"), *map(str, args)]
        # The game writes its log folder where it runs.
        return subprocess.run(
            cmd, cwd=self.dir, stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace"
        )

    def batch(self, *lines) -> subprocess.CompletedProcess:
        path = self.dir / "batch.txt"
        path.write_text("".join(f"{line}\n" for line in lines), encoding="utf-8", newline="\n")
        return self.run_oracle("batch", path)

    def test_paths_with_spaces(self):
        hotbar, chunk = self.dir / "hotbar.nbt", self.dir / "chunk.nbt"
        done = self.batch(
            "",
            f"hotbar\t{VERSION}\t{self.input}\t{hotbar}\t",  # no dimension: an empty last field
            f"chunk\t{VERSION}\t{self.input}\t{chunk}\tminecraft:overworld",
        )
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue(hotbar.is_file())
        self.assertTrue(chunk.is_file())

    def test_a_whole_world(self):
        name = "world_4771_moved"
        (self.dir / f"{name}.in.snbt").write_text(
            '{"level.dat": {Data: {DataVersion: 4771, version: 19133, LevelName: "a", LastPlayed: 5L}}, '
            '"poi/r.0.0.mca": {"0 0": {DataVersion: 4771, Sections: {}}}, "stats/a.json": "{}"}',
            encoding="utf-8",
        )
        done = self.run_oracle("cases", self.dir)
        self.assertEqual(done.returncode, 0, done.stderr)
        files = nbt.from_text((self.dir / f"{name}.out.snbt").read_text(encoding="utf-8"))
        self.assertEqual(files["players/stats/a.json"], "{}")
        self.assertEqual(files["level.dat"]["Data"]["LastPlayed"], nbt.Num("l", 0))
        chunk = files["dimensions/minecraft/overworld/poi/r.0.0.mca"]["0 0"]
        self.assertGreater(chunk["DataVersion"].value, 4899)

    def test_cases(self):
        written = {
            # Stops where the name says; a namespace is completed at reading.
            "v1/entity_chunk_4299_to4300_saddle": '{DataVersion: 4299, Entities: [{id: "pig", Saddle: 1b}]}',
            # An error of the converter is the result.
            "v1/chunk_4289_to4290_number": '{block_entities: [{id: "minecraft:banner", CustomName: "5"}]}',
            # The outermost value cannot be read: given back.
            "v2/chunk_1343_to1466_no_level": "{DataVersion: 1343, a: 1}",
            "v2/stats_1450_to1452_two_keys": '{"stat.killEntity.Zombie": 2, "stat.killEntity.zombie": 4}',
            "v2/advancements_1500_to1501_version": (
                '{DataVersion: 1500, "minecraft:recipes/redstone/noteblock": {done: true}}'
            ),
            "v2/level_1505_to1506_no_value": '{generatorName: "buffet", generatorOptions: "", a: 1}',
        }
        for name, text in written.items():
            path = self.dir / f"{name}.in.snbt"
            path.parent.mkdir(exist_ok=True)
            path.write_text(text, encoding="utf-8")
        done = self.run_oracle("cases", self.dir)
        self.assertEqual(done.returncode, 0, done.stderr)
        status = {Path(f[1]).name.split(".")[0]: f[0] for f in (line.split("\t") for line in done.stdout.splitlines())}
        self.assertEqual(status.pop("chunk_4289_to4290_number"), "failure")
        self.assertEqual(status.pop("chunk_1343_to1466_no_level"), "unread")
        self.assertEqual(list(status.values()), ["ok"] * 4)

        def output(name: str):
            text = (self.dir / f"{name}.out.snbt").read_text(encoding="utf-8")
            return text.strip() if text.startswith("#") else nbt.from_text(text)

        names = list(written)
        pig = output(names[0])["Entities"][0]
        self.assertEqual(pig["id"], "minecraft:pig")
        self.assertIn("saddle", pig)
        self.assertNotIn("equipment", pig)
        self.assertEqual(output(names[1]), "#failure")
        self.assertEqual(output(names[2]), nbt.from_text(written[names[2]]))
        self.assertEqual(output(names[3]), nbt.from_text('{stats: {"minecraft:killed": {"minecraft:zombie": 4}}}'))
        self.assertEqual(output(names[4]), nbt.from_text('{"minecraft:recipes/redstone/note_block": {done: true}}'))
        self.assertEqual(output(names[5]), nbt.from_text('{generatorName: "buffet", a: 1}'))

    def test_a_wrong_type_is_not_a_failure_of_the_converter(self):
        (self.dir / "statistics_1450_a.in.snbt").write_text("{}", encoding="utf-8")
        done = self.run_oracle("cases", self.dir)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("STATISTICS", done.stderr)
        self.assertFalse((self.dir / "statistics_1450_a.out.snbt").exists())

    def test_world(self):
        source, target = self.dir / "old", self.dir / "new"
        chunk = nbt.from_text('{DataVersion: 2831, Level: {Status: "full", Sections: [{Y: 0b, a: 1}]}}')
        broken = nbt.from_text('{DataVersion: 1343, Level: {TileEntities: [{id: "minecraft:flower_pot"}]}}')
        entities = nbt.from_text('{DataVersion: 4299, Entities: [{id: "pig", Saddle: 1b}]}')
        worlds.write_region(source / "region" / "r.0.0.mca", {(0, 0): chunk, (3, 1): broken})
        worlds.write_region(source / "DIM-1" / "region" / "r.0.0.mca", {(0, 0): chunk})
        worlds.write_region(source / "entities" / "r.0.0.mca", {(5, 5): entities})
        done = self.run_oracle("world", source, target)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertRegex(done.stdout, r"(?m)^failure\tregion/r\.0\.0\.mca chunk 3 1\t")
        self.assertIn("3 of 4 converted", done.stdout)
        over = dict(worlds.read_region(target / "region" / "r.0.0.mca"))
        nether = dict(worlds.read_region(target / "DIM-1" / "region" / "r.0.0.mca"))
        self.assertEqual(list(over), [(0, 0)])
        # The dimension and the generator reached the rules, and are gone from the result.
        self.assertEqual((len(over[0, 0]["sections"]), len(nether[0, 0]["sections"])), (24, 16))
        self.assertIn("blending_data", over[0, 0])
        self.assertNotIn("__context", over[0, 0])
        self.assertGreater(over[0, 0]["DataVersion"].value, 2831)
        self.assertTrue((target / "entities" / "r.0.0.mca").is_file())

    def test_an_incomplete_line_is_an_error(self):
        out = self.dir / "out.nbt"
        done = self.batch("", f"hotbar\t{VERSION}\t{self.input}\t{out}", f"hotbar\t{VERSION}\t{self.input}")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("batch.txt:3:", done.stderr)

    def test_a_report_that_cannot_be_written_is_an_error(self):
        if sys.platform != "win32":
            if not os.path.exists("/dev/full"):
                self.skipTest("no full device")
            self.assertNotEqual(self.run_oracle("dump", VERSION, "/dev/full").returncode, 0)
            return
        import msvcrt

        # A range locked by this process refuses the converter's writes, like a full disk.
        report = self.dir / "report.txt"
        with open(report, "wb") as f:
            msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1 << 30)
            try:
                done = self.run_oracle("dump", VERSION, report)
            finally:
                f.seek(0)
                msvcrt.locking(f.fileno(), msvcrt.LK_UNLCK, 1 << 30)
        self.assertNotEqual(done.returncode, 0)


if __name__ == "__main__":
    unittest.main()
