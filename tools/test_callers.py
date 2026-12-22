"""Tests of `callers.py` (`python -I tools/test_callers.py`): caller chains of a small hand-made
samply profile, its symbol file and its measurement window."""
import gzip
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRATCH = HERE.parent / "target" / "tools-tests"
FUNCTIONS = ["main_loop", "tick", "mesh_section", "load_world"]  # function i at address 0x100 * (i + 1)
# Window of the scene: 1 s to 2 s. Each thread: (time in ms, CPU in µs, stack from the outermost function).
THREADS = {
    # Busiest thread of the whole profile, by its startup alone.
    "Loader": [(500, 90_000, ["load_world", "mesh_section"]), (1500, 200, ["load_world"])],
    "Main": [
        (500, 9_000, ["load_world", "mesh_section"]),
        (1500, 3_000, ["main_loop", "tick", "mesh_section"]),
        (1600, 1_000, ["main_loop", "mesh_section"]),
        (1700, 500, ["main_loop", "tick"]),
        (1800, 0, ["main_loop", "tick", "mesh_section"]),
    ],
}


def thread(name, samples):
    frames, prefixes, stacks = [], [], []
    for _, _, functions in samples:
        for depth, function in enumerate(functions):
            prefixes.append(len(frames) - 1 if depth else None)
            frames.append(FUNCTIONS.index(function))
        stacks.append(len(frames) - 1)
    return {
        "name": name,
        "samples": {
            "stack": stacks,
            "length": len(stacks),
            "threadCPUDelta": [cpu for _, cpu, _ in samples],
            "time": [time for time, _, _ in samples],
        },
        "stackTable": {"frame": frames, "prefix": prefixes},
        "frameTable": {
            "length": len(FUNCTIONS),
            "func": list(range(len(FUNCTIONS))),
            "address": [0x100 * (i + 1) for i in range(len(FUNCTIONS))],
        },
        "funcTable": {"resource": [0] * len(FUNCTIONS)},
        "resourceTable": {"lib": [0]},
    }


def callers(*args, **environ):
    """Lines printed by `callers.py <profile> <args>`."""
    SCRATCH.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=SCRATCH) as tmp:
        path = Path(tmp, "profile.json.gz")
        libs = [{"debugName": "rustcraft.pdb", "breakpadId": "0123456789ABCDEF0123456789ABCDEF1"}]
        with gzip.open(path, "wt", encoding="utf-8") as f:
            json.dump({"libs": libs, "threads": [thread(n, s) for n, s in THREADS.items()]}, f)
        symbols = {
            "debug_name": "rustcraft.pdb",
            "debug_id": "01234567-89ab-cdef-0123-456789abcdef-1",
            "symbol_table": [{"rva": 0x100 * (i + 1), "size": 0x100, "symbol": i} for i in range(len(FUNCTIONS))],
            "known_addresses": [],
        }
        syms = json.dumps({"string_table": FUNCTIONS, "data": [symbols]})
        Path(tmp, "profile.json.syms.json").write_text(syms, encoding="utf-8")
        Path(tmp, "window.json").write_text(json.dumps({"from": 1, "to": 2}), encoding="utf-8")
        env = {k: v for k, v in os.environ.items() if k != "PROFIL_FIL"} | environ
        command = [sys.executable, "-I", str(HERE / "callers.py"), str(path), *args]
        r = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", env=env, timeout=120)
        if r.returncode != 0:
            raise AssertionError(r.stdout + r.stderr)
        return [line.strip() for line in r.stdout.splitlines()]


class Callers(unittest.TestCase):
    def test_chains_of_the_busiest_thread_inside_the_window(self):
        self.assertEqual(
            callers("mesh"),
            ["3.0 ms  mesh_section <- tick <- main_loop", "1.0 ms  mesh_section <- main_loop", "total 4.0 ms"],
        )

    def test_whole_profile_selects_the_thread_and_weighs_its_chains_alike(self):
        self.assertEqual(
            callers("mesh", "--whole-profile"), ["90.0 ms  mesh_section <- load_world", "total 90.0 ms"]
        )

    def test_every_selected_thread_counts(self):
        self.assertEqual(
            callers("main_loop", PROFIL_FIL="all"),
            ["4.5 ms  main_loop", "total 4.5 ms"],
        )
        self.assertEqual(callers("load_world", PROFIL_FIL="all"), ["0.2 ms  load_world", "total 0.2 ms"])


if __name__ == "__main__":
    unittest.main()
