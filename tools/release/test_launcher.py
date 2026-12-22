"""Tests of the Linux launcher script (`python -I tools/release/test_launcher.py`): it is run by `sh`
next to a stand-in for the game that prints its environment and arguments."""
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "packaging" / "linux" / "rustcraft.sh"
SCRATCH = ROOT / "target" / "tools-tests"
SH = shutil.which("sh")
GAME = """#!/bin/sh
echo "game_dir=$RUSTCRAFT_GAME_DIR"
echo "cache=$RUSTCRAFT_CACHE"
echo "java=$RUSTCRAFT_JAVA"
for a in "$@"; do echo "arg=$a"; done
"""


def program(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.encode())
    path.chmod(0o755)


@unittest.skipUnless(SH, "no POSIX shell on this machine")
class Launcher(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)
        tmp = tempfile.TemporaryDirectory(dir=SCRATCH)
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        program(self.home / "bin" / "rustcraft", GAME)
        program(self.home / "bin" / "rustcraft.sh", SCRIPT.read_text(encoding="utf-8"))

    def launch(self, *args, **environ):
        env = {k: v for k, v in os.environ.items() if not k.startswith(("RUSTCRAFT_", "XDG_"))}
        env |= {"HOME": self.home.as_posix()} | environ
        command = [SH, (self.home / "bin" / "rustcraft.sh").as_posix(), *args]
        r = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", env=env, timeout=120)
        # Paths from the home folder: the Windows shell spells `HOME` differently (/d/... for D:/...).
        r.stdout = re.sub(rf"=.*/{self.home.name}/", "=", r.stdout)
        return r

    def test_the_game_chooses_the_java_of_its_version(self):
        # Other versions played with the official launcher leave their own runtimes, older ones too.
        for name in ("java-runtime-alpha", "java-runtime-epsilon", "jre-legacy"):
            program(self.home / ".minecraft" / "runtime" / name / "linux" / name / "bin" / "java", "#!/bin/sh\n")
        r = self.launch()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("java=", r.stdout.splitlines())
        chosen = self.launch(RUSTCRAFT_JAVA="my-java")
        self.assertIn("java=my-java", chosen.stdout.splitlines())

    def test_folders_and_arguments(self):
        r = self.launch("--username", "two words")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(
            r.stdout.splitlines(),
            [
                "game_dir=.local/share/rustcraft",
                "cache=.cache/rustcraft",
                "java=",
                "arg=--username",
                "arg=two words",
            ],
        )
        self.assertTrue((self.home / ".local" / "share" / "rustcraft").is_dir())
        self.assertTrue((self.home / ".cache" / "rustcraft").is_dir())
        home = self.home.as_posix()
        moved = self.launch(XDG_DATA_HOME=f"{home}/data", XDG_CACHE_HOME=f"{home}/fast")
        self.assertEqual(moved.stdout.splitlines()[:2], ["game_dir=data/rustcraft", "cache=fast/rustcraft"])

    def test_a_folder_that_cannot_be_created_stops_the_launch(self):
        for name in ("RUSTCRAFT_GAME_DIR", "RUSTCRAFT_CACHE"):
            taken = self.home / name
            taken.write_bytes(b"a file")
            with self.subTest(name):
                r = self.launch(**{name: taken.as_posix()})
                self.assertNotEqual(r.returncode, 0)
                self.assertEqual(r.stdout, "")
                self.assertIn(name, r.stderr)


if __name__ == "__main__":
    unittest.main()
