"""Tests of the bench's NBT module (`python -I tools/bench/test_nbt.py`): strings in Java's
modified UTF-8, read and written back unchanged."""
import gzip
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import nbt  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(HERE))
# "Forêt 🌲" then NUL then "x", as the game writes it: ê on two bytes, the tree as two UTF-16
# halves of three bytes each, NUL as C0 80.
NAME = "Forêt 🌲\0x"
JAVA = b"For\xc3\xaat \xed\xa0\xbc\xed\xbc\xb2\xc0\x80x"


def scratch():
    base = os.path.join(ROOT, "target", "bench-tests")
    os.makedirs(base, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=base)


class ModifiedUtf8(unittest.TestCase):
    def test_written_like_the_game(self):
        with scratch() as t:
            path = os.path.join(t, "level.dat")
            nbt.write_dat(path, {"Data": {NAME: (nbt.STRING, NAME)}})
            with open(path, "rb") as f:
                raw = gzip.decompress(f.read())
        field = len(JAVA).to_bytes(2, "big") + JAVA
        # Tag name, then value: both in the game's encoding, nothing in plain four-byte UTF-8.
        self.assertEqual(raw.count(field), 2)
        self.assertNotIn("🌲".encode("utf-8"), raw)

    def test_read_from_the_game_and_back(self):
        field = len(JAVA).to_bytes(2, "big") + JAVA
        raw = b"\x0a\0\0" + b"\x0a\0\4Data" + b"\x08" + field + field + b"\0\0"
        with scratch() as t:
            path = os.path.join(t, "level.dat")
            with open(path, "wb") as f:
                f.write(gzip.compress(raw))
            level = nbt.read_dat(path)
            self.assertEqual(level, {"Data": {NAME: (nbt.STRING, NAME)}})
            nbt.write_dat(path, level)
            with open(path, "rb") as f:
                self.assertEqual(gzip.decompress(f.read()), raw)


if __name__ == "__main__":
    unittest.main()
