"""Reference converter tests (`python -I tools/extractor/datafix_oracle/test_oracle.py`): where the
game and Java are looked for, and, with the official game installed, the converter's lists and
reports (skipped without it)."""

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
import oracle  # noqa: E402

VERSION = 4950


def environment(**variables):
    return mock.patch.dict(os.environ, variables, clear=True)


def game_installed() -> bool:
    try:
        mc = oracle.game_dir()
        oracle.java(mc)
        return all(Path(p).is_file() for p in oracle.classpath(mc, "26.3"))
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


@unittest.skipUnless(game_installed(), "official game 26.3 not installed")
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
