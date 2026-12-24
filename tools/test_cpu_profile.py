"""Tests of `cpu_profile.py` (`python -I tools/test_cpu_profile.py`): symbolication of a small
hand-made samply profile (one thread, one frame per sample) and its symbol file."""
import gzip
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "cpu_profile.py"
SCRATCH = HERE.parent / "target" / "tools-tests"
OTHER_BUILD = "11112222333344445555666677778888A"  # same exe name, another build
CLIENT_SYMS = "01234567-89ab-cdef-0123-456789abcdef-1"
CLIENT_PROFILE = "0123456789ABCDEF0123456789ABCDEF1"
DRIVER_SYMS = "fedcba98-7654-3210-fedc-ba9876543210"  # age 0: no suffix in the symbol file
DRIVER_PROFILE = "FEDCBA9876543210FEDCBA98765432100"


def run(libs, frames, syms, map_lines=None):
    """Self-time names printed for `frames` = [(resource index, address)], with `libs` =
    [(debugName, breakpadId)] (one resource per lib, in that order) and `syms` = [(debug_name,
    debug_id, symbol rows, known addresses)] where a row is (rva, size or None, name)."""
    SCRATCH.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=SCRATCH) as t:
        n = len(frames)
        thread = {
            "name": "Main",
            "samples": {"stack": list(range(n)), "length": n, "threadCPUDelta": [10] * n},
            "stackTable": {"frame": list(range(n)), "prefix": [None] * n},
            "frameTable": {"length": n, "func": list(range(n)), "address": [a for _, a in frames]},
            "funcTable": {"resource": [r for r, _ in frames]},
            "resourceTable": {"lib": list(range(len(libs)))},
        }
        profile = {"libs": [{"debugName": d, "breakpadId": b} for d, b in libs], "threads": [thread]}
        path = Path(t, "profile.json.gz")
        with gzip.open(path, "wt", encoding="utf-8") as f:
            json.dump(profile, f)
        strings, data = [], []
        for debug_name, debug_id, rows, known in syms:
            table = []
            for rva, size, name in rows:
                strings.append(name)
                row = {"rva": rva, "symbol": len(strings) - 1}
                if size is not None:
                    row["size"] = size
                table.append(row)
            data.append({"debug_name": debug_name, "debug_id": debug_id, "code_id": "", "symbol_table": table, "known_addresses": known})
        Path(t, "profile.json.syms.json").write_text(json.dumps({"string_table": strings, "data": data}), encoding="utf-8")
        args = [sys.executable, "-I", "-X", "utf8", str(SCRIPT), str(path), "20"]
        if map_lines:
            Path(t, "client.map").write_text("\n".join(map_lines) + "\n", encoding="utf-8")
            args.append(str(Path(t, "client.map")))
        env = {k: v for k, v in os.environ.items() if k != "PROFIL_FIL"}
        r = subprocess.run(args, capture_output=True, text=True, encoding="utf-8", env=env, timeout=120)
        if r.returncode != 0:
            raise AssertionError(r.stdout + r.stderr)
        out = r.stdout.split("--- self time ---\n")[1].split("--- inclusive time ---")[0]
        return {line.split("%", 1)[1].strip() for line in out.splitlines()}


class Symbols(unittest.TestCase):
    def test_symbol_without_size_resolved_through_known_addresses(self):
        names = run(
            [("rustcraft.pdb", CLIENT_PROFILE)],
            [(0, 0x104)],
            [("rustcraft.pdb", CLIENT_SYMS, [(0x100, None, "client_fn")], [[0x104, 0]])],
        )
        self.assertEqual(names, {"client_fn"})

    def test_symbols_of_another_build_are_not_used(self):
        names = run(
            [("rustcraft.pdb", OTHER_BUILD)],
            [(0, 0x200)],
            [("rustcraft.pdb", CLIENT_SYMS, [(0x200, 0x100, "stale_fn")], [[0x200, 0]])],
        )
        self.assertEqual(names, {"rustcraft.pdb+0x200"})

    def test_linker_map_applies_to_the_client_only(self):
        names = run(
            [("rustcraft.pdb", CLIENT_PROFILE), ("nvwgf2umx.pdb", DRIVER_PROFILE)],
            [(0, 0x2004), (1, 0x2010)],
            [("nvwgf2umx.pdb", DRIVER_SYMS, [(0x2000, 0x100, "DriverFn")], [])],
            [" 0001:00001000       _ZN4test6map_fnE      0000000140002000 f   test.o"],
        )
        self.assertEqual(names, {"test::map_fn", "DriverFn"})

    def test_frame_without_module(self):
        names = run(
            [("nvwgf2umx.pdb", DRIVER_PROFILE)],
            [(-1, 0x10), (0, 0x10)],
            [("nvwgf2umx.pdb", DRIVER_SYMS, [(0x10, 0x10, "DriverLow")], [])],
        )
        self.assertEqual(names, {"?+0x10", "DriverLow"})


if __name__ == "__main__":
    unittest.main()
