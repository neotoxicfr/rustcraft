"""Tests of `hot_map.py` and of the measurement window it reads (`python -I tools/test_hot_map.py`):
small hand-made samply profiles, symbol files, linker map and .pdb."""
import argparse
import contextlib
import gzip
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
sys.path.insert(0, str(HERE / "bench"))
import hot_map  # noqa: E402
import scenes  # noqa: E402

SCRATCH = HERE.parent / "target" / "tools-tests"
CLIENT = ("rustcraft.pdb", "0123456789ABCDEF0123456789ABCDEF1")
CLIENT_SYMS = "01234567-89ab-cdef-0123-456789abcdef-1"
OTHER_BUILD = "11112222-3333-4444-5555-666677778888-a"
DRIVER = ("nvwgf2umx.pdb", "FEDCBA9876543210FEDCBA98765432100")
DRIVER_SYMS = "fedcba98-7654-3210-fedc-ba9876543210"  # age 0: no suffix in the symbol file
MAP = """ rustcraft
 Preferred load address is {base:016x}

 0001:00001000       _ZN9rustcraft4main4loopE   {at:016x} f   main.o
"""


def scratch():
    SCRATCH.mkdir(parents=True, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=SCRATCH)


def write_profile(folder, stacks, syms=(), libs=(CLIENT, DRIVER)):
    """`profile.json.gz` and its symbol file in `folder`: one thread, one sample of 100 µs per stack
    (outermost call first) of frames (resource index, address), one resource per module of `libs`.
    `syms`: [(debug name, debug id, [(rva, size or None, name)], known addresses)]."""
    os.makedirs(folder, exist_ok=True)
    frames, table, tops = [], {"frame": [], "prefix": []}, []
    for stack in stacks:
        prefix = None
        for frame in stack:
            frames.append(frame)
            table["frame"].append(len(frames) - 1)
            table["prefix"].append(prefix)
            prefix = len(frames) - 1
        tops.append(prefix)
    n = len(frames)
    thread = {
        "name": "Main",
        "samples": {"stack": tops, "length": len(tops), "threadCPUDelta": [100] * len(tops),
                    "time": [1000.0 * i for i in range(len(tops))]},
        "stackTable": table,
        "frameTable": {"length": n, "func": list(range(n)), "address": [a for _, a in frames]},
        "funcTable": {"resource": [r for r, _ in frames]},
        "resourceTable": {"lib": list(range(len(libs)))},
    }
    path = os.path.join(folder, "profile.json.gz")
    with gzip.open(path, "wt", encoding="utf-8") as f:
        json.dump({"libs": [{"debugName": d, "breakpadId": b} for d, b in libs], "threads": [thread]}, f)
    strings, data = [], []
    for debug_name, debug_id, rows, known in syms:
        symbols = []
        for rva, size, name in rows:
            strings.append(name)
            symbols.append({"rva": rva, "symbol": len(strings) - 1} | ({} if size is None else {"size": size}))
        data.append({"debug_name": debug_name, "debug_id": debug_id, "symbol_table": symbols, "known_addresses": known})
    with open(os.path.join(folder, "profile.json.syms.json"), "w", encoding="utf-8") as f:
        json.dump({"string_table": strings, "data": data}, f)
    return path


def write_pdb(path, section_rva, procedures):
    """A .pdb reduced to what `load_pdb` reads: one section and one module whose symbols are
    `procedures` = [(offset in the section, code size, name)]."""
    block = 512
    syms = struct.pack("<I", 4)
    for offset, size, name in procedures:
        body = struct.pack("<HIIIIIIIIHB", 0x1110, 0, 0, 0, size, 0, 0, 0, offset, 1, 0) + name.encode() + b"\0"
        body += b"\0" * (-(len(body) + 2) % 4)
        syms += struct.pack("<H", len(body)) + body
    module = b"\0" * 34 + struct.pack("<HI", 5, len(syms)) + b"\0" * 24 + b"m\0o\0"
    dbi = b"\0" * 24 + struct.pack("<iiiiiIii", len(module), 0, 0, 0, 0, 0, 22, 0) + b"\0" * 8
    dbi += module + struct.pack("<11H", *[0xFFFF] * 5, 4, *[0xFFFF] * 5)
    header = b".text\0\0\0" + struct.pack("<II", 0x4000, section_rva) + b"\0" * 24
    streams = [b"", b"", b"", dbi, header, syms]
    blocks, at = [], []
    for s in streams:
        count = -(-len(s) // block)
        at.append(range(3 + len(blocks), 3 + len(blocks) + count))
        blocks += [s[i * block:(i + 1) * block].ljust(block, b"\0") for i in range(count)]
    directory = struct.pack(f"<I{len(streams)}I", len(streams), *map(len, streams))
    directory += b"".join(struct.pack("<I", b) for r in at for b in r)
    head = b"\0" * 32 + struct.pack("<IIIIII", block, 1, 3 + len(blocks), len(directory), 0, 1)
    with open(path, "wb") as f:
        f.write(head.ljust(block, b"\0") + struct.pack("<I", 2).ljust(block, b"\0") + directory.ljust(block, b"\0"))
        f.write(b"".join(blocks))


def run(*args):
    with mock.patch.object(sys, "argv", ["hot_map.py", *map(str, args)]), \
            contextlib.redirect_stderr(io.StringIO()) as err:
        hot_map.main()
    return err.getvalue()


class Names(unittest.TestCase):
    def test_map_addresses_start_at_the_stated_image_base(self):
        with scratch() as t:
            path = write_profile(t, [[(0, 0x2004)]])
            for base in (0x140000000, 0x150000000):
                names = os.path.join(t, "client.map")
                with open(names, "w", encoding="utf-8") as f:
                    f.write(MAP.format(base=base, at=base + 0x2000))
                self.assertEqual(hot_map.load_map(names)[0], [0x2000], hex(base))
                r = subprocess.run([sys.executable, "-I", "-X", "utf8", str(HERE / "cpu_profile.py"), path, "5", names],
                                   capture_output=True, text=True, encoding="utf-8", timeout=120,
                                   env={k: v for k, v in os.environ.items() if k != "PROFIL_FIL"})
                self.assertIn("rustcraft::main::loop", r.stdout, r.stderr)

    def test_code_outside_every_procedure_keeps_the_name_samply_gives(self):
        with scratch() as t:
            pdb = os.path.join(t, "client.pdb")
            write_pdb(pdb, 0x1000, [(0x000, 0x20, "rustcraft::a"), (0x100, 0x40, "rustcraft::b")])
            path = write_profile(t, [[(0, 0x1000)], [(0, 0x101F)], [(0, 0x1080)], [(0, 0x1108)]],
                                 [(CLIENT[0], CLIENT_SYMS, [(0x1080, 6, "memcpy"), (0x1100, 0x40, "fun_1100")], [])])
            self_time = hot_map.scene_stats(path, hot_map.load_pdb(pdb))["self"]
            self.assertEqual(self_time, {"rustcraft::a": 200, "memcpy": 100, "rustcraft::b": 100})

    def test_symbol_files_as_samply_writes_them(self):
        with scratch() as t:
            path = write_profile(
                t, [[(0, 0x104)], [(1, 0x200)], [(1, 0x2F0)], [(-1, 0x10)]],
                [(CLIENT[0], CLIENT_SYMS, [(0x100, None, "sizeless")], [[0x104, 0]]),
                 # Another build of the driver, then the profiled one, with the same name.
                 (DRIVER[0], OTHER_BUILD, [(0x200, 0x100, "stale")], [[0x200, 0]]),
                 (DRIVER[0], DRIVER_SYMS, [(0x200, 0x40, "submit")], [])])
            self.assertEqual(hot_map.scene_stats(path, None)["self"], {
                "sizeless": 100, "nvwgf2umx::submit": 100, "nvwgf2umx::nvwgf2umx.pdb+0x2f0": 100, "?+0x10": 100})


class Calls(unittest.TestCase):
    def test_a_recursive_call_counts_once_per_sample(self):
        a, b, c = (0, 0x100), (0, 0x200), (0, 0x300)
        with scratch() as t:
            path = write_profile(t, [[a, b, a, b], [a, b, c]],
                                 [(CLIENT[0], CLIENT_SYMS, [(0x100, 9, "a"), (0x200, 9, "b"), (0x300, 9, "c")], [])])
            s = hot_map.scene_stats(path, None)
        self.assertEqual(s["incl"], {"a": 200, "b": 200, "c": 100})
        self.assertEqual(s["callees"], {"a": {"b": 200}, "b": {"a": 100, "c": 100}})
        self.assertEqual(s["callers"], {"b": {"a": 200}, "a": {"b": 100}, "c": {"b": 100}})


class Command(unittest.TestCase):
    def scene(self, t, name="rustcraft::main::f"):
        write_profile(os.path.join(t, "in", "plains12-1"), [[(0, 0x100)]],
                      [(CLIENT[0], CLIENT_SYMS, [(0x100, 9, name)], [])])
        return os.path.join(t, "in"), os.path.join(t, "out")

    def test_breakdown_needs_a_function(self):
        with scratch() as t:
            src, out = self.scene(t)
            with self.assertRaises(SystemExit) as stop:
                run(src, out, "--breakdown", "--whole-profile")
            self.assertEqual(stop.exception.code, 2)
            self.assertFalse(os.path.exists(out))

    def test_options_are_accepted_anywhere(self):
        with scratch() as t:
            src, out = self.scene(t)
            names = os.path.join(t, "client.map")
            with open(names, "w", encoding="utf-8") as f:
                f.write(MAP.format(base=0x140000000, at=0x140000100))
            for args in ([src, out, names, "--whole-profile", "--breakdown", "g", "--breakdown", "f"],
                         ["--breakdown", "g", src, out, "--breakdown", "f", "--whole-profile", names]):
                with mock.patch.object(hot_map, "scene_stats", wraps=hot_map.scene_stats) as stats:
                    run(*args)
                _, mapped, everything, roots = stats.call_args.args
                self.assertEqual((mapped[0], everything, roots), ([0x100], True, ["g", "f"]))

    def test_the_sheets_of_a_previous_run_do_not_stay(self):
        with scratch() as t:
            src, out = self.scene(t)
            run(src, out, "--breakdown", "rustcraft::main::f")
            self.assertEqual(set(os.listdir(out)), {"INDEX.md", "BREAKDOWN.md", "rustcraft.md"})
            for name, text in (("notes.md", "# Notes\n"), ("rc_sim.txt", "# rc_sim: hot functions\n")):
                with open(os.path.join(out, name), "w", encoding="utf-8") as f:
                    f.write(text)
            self.scene(t, "rc_sim::tick::f")
            run(src, out)
            self.assertEqual(set(os.listdir(out)), {"INDEX.md", "rc_sim.md", "notes.md", "rc_sim.txt"})


class Window(unittest.TestCase):
    def test_a_dry_run_leaves_the_window_of_the_recorded_profile(self):
        a = argparse.Namespace(exe=["rustcraft.exe"], label="lbl", samply=True, dry_run=True, size="10x10", env=[])
        with scratch() as t:
            folder = os.path.join(t, "lbl", "plains12-1")
            write_profile(folder, [[(0, 0x100)]])
            with mock.patch.multiple(scenes, PERF=t, stage_scene=mock.DEFAULT, seed_cache=mock.DEFAULT,
                                     exe_cache_dir=mock.DEFAULT, cache_source=mock.DEFAULT,
                                     scene_with_positions=lambda sc, info: sc, launch_env=lambda *_: {}), \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(scenes.run_one(a, "plains12", {"from": 25, "secs": 45}, {}, 1), {})
            self.assertIsNone(hot_map.window.load(os.path.join(folder, "profile.json.gz")))


if __name__ == "__main__":
    unittest.main()
