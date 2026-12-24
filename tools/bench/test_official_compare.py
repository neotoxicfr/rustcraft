"""Tests of the comparison with the official client (`python -I tools/bench/test_official_compare.py`,
Windows): the games are stand-ins (no process is started), the screen and the counters too.
Covered: failed screen copies, absolute paths for the games, no game left behind when PresentMon
does not start, runs cut short left out, PresentMon's unpadded dates, flight and loading runs in
one folder."""
import argparse
import contextlib
import ctypes
import datetime
import io
import json
import os
import struct
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import nbt  # noqa: E402
import official_compare as oc  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(HERE))
SIZE = oc.CAP_W * oc.CAP_H


def scratch():
    base = os.path.join(ROOT, "target", "bench-tests")
    os.makedirs(base, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=base)


def model_world(t):
    model = os.path.join(t, "model")
    saved = os.path.join(model, "data", "minecraft")
    os.makedirs(saved)
    nbt.write_dat(os.path.join(model, "level.dat"), {"Data": {"DataVersion": (nbt.INT, 4000)}})
    nbt.write_dat(os.path.join(saved, "world_clocks.dat"),
                  {"data": {"minecraft:overworld": {"total_ticks": (nbt.LONG, 0)}}})
    nbt.write_dat(os.path.join(saved, "game_rules.dat"), {"data": {}})
    return model


class FakeGame:
    """Stands in for the game's process: prints the Rustcraft "in game" line at once, never exits."""

    def __init__(self, cmd, cwd=None, env=None, stdout=None, stderr=None):
        self.cmd, self.cwd, self.env, self.pid = cmd, cwd, env, 0
        self.killed = self.waited = False
        stdout.write("[perf] in game at 5 ms\n")
        stdout.flush()

    def poll(self):
        return None

    def kill(self):
        self.killed = True

    def wait(self, timeout=None):
        self.waited = True
        return 0


class FakePresentMon:
    def __init__(self, *args, **kwargs):
        pass

    def wait(self, timeout=None):
        return 0


class FakeScreen:
    picture = bytes(SIZE)

    def __init__(self, pid):
        pass

    def grab(self):
        return self.picture


def launch(t, mode, games, presentmon_fails=False, **limits):
    """`run_one` of a Rustcraft run with stand-ins (the game's lands in `games`); `limits` replace
    LOAD_MIN, LOAD_QUIET, …"""
    a = argparse.Namespace(out=os.path.join(t, "bench"), model=model_world(t), mode=mode, fullscreen=False,
                           official_backend="", size="320x180", rustcraft="rustcraft.exe", presentmon="PresentMon.exe")

    def popen(cmd, **kwargs):
        if not games:
            games.append(FakeGame(cmd, **kwargs))
            return games[0]
        if presentmon_fails:
            raise FileNotFoundError(cmd[0])
        return FakePresentMon()

    out = os.path.join(a.out, "runs", "one")
    with contextlib.ExitStack() as stack:
        stack.enter_context(mock.patch.object(oc.subprocess, "Popen", popen))
        stack.enter_context(mock.patch.object(oc, "sample", lambda pid: None))
        stack.enter_context(mock.patch.object(oc, "Screen", FakeScreen))
        for k, v in limits.items():
            stack.enter_context(mock.patch.object(oc, k, v))
        meta = oc.run_one(a, "rustcraft", "village", 16, out)
    return meta, out


class Capture(unittest.TestCase):
    def screen(self, blt, dib):
        """A Screen whose copies answer `blt` and `dib`, its buffer holding an older picture."""
        class User:
            def GetClientRect(self, hwnd, r):
                r._obj.right, r._obj.bottom = 1920, 1080
                return 1

            def ClientToScreen(self, hwnd, p):
                return 1

        class Gdi:
            def StretchBlt(self, *args):
                return blt

            def SelectObject(self, dc, obj):
                return 1

            def GetDIBits(self, *args):
                return dib

        s = oc.Screen.__new__(oc.Screen)
        s.pid, s.hwnd, s.u, s.g = 0, 1, User(), Gdi()
        s.screen = s.mem = s.bmp = s.spare = 1
        s.info = oc.BitmapInfo()
        s.buf = ctypes.create_string_buffer(b"\x80" * (SIZE * 4), SIZE * 4)
        return s

    def test_failed_copies_are_not_captures(self):
        self.assertIsNone(self.screen(0, oc.CAP_H).grab())
        self.assertIsNone(self.screen(1, 0).grab())
        self.assertEqual(len(self.screen(1, oc.CAP_H).grab()), SIZE)

    def test_unreadable_view_never_settles(self):
        # Every capture fails after joining: the view cannot be called settled, the run ends at LOAD_MAX.
        with scratch() as t, mock.patch.object(FakeScreen, "picture", None):
            meta, _ = launch(t, "load", [], LOAD_MIN=0.0, LOAD_QUIET=0.3, LOAD_MAX=1.0)
        self.assertEqual(meta["stop"], "load_max")


class Launch(unittest.TestCase):
    def test_game_paths_are_absolute(self):
        calls = []

        def run_one(a, game, scene, rd, out):
            calls.append((a.out, out))
            return {"startup_to_join_s": 1.0}

        with scratch() as t:
            here = os.getcwd()
            os.chdir(t)
            try:
                argv = ["official_compare.py", "run", "--model", "m", "--rustcraft", "r.exe", "--java", "j.exe",
                        "--presentmon", "p.exe", "--out", "bench", "--passes", "1", "--distances", "16",
                        "--scenes", "village", "--games", "rustcraft"]
                with mock.patch.object(sys, "argv", argv), mock.patch.object(oc, "run_one", run_one), \
                        mock.patch.object(oc, "table", lambda out: None), contextlib.redirect_stdout(io.StringIO()):
                    oc.main()
            finally:
                os.chdir(here)
            self.assertEqual(len(calls), 2)
            for base, out in calls:
                self.assertEqual(base, os.path.join(t, "bench"))
                self.assertTrue(os.path.isabs(out), out)

    def test_no_game_left_when_presentmon_does_not_start(self):
        games = []
        with scratch() as t:
            with self.assertRaises(FileNotFoundError):
                launch(t, "flight", games, presentmon_fails=True)
        self.assertTrue(games[0].killed and games[0].waited)

    def test_stop_reasons(self):
        cases = [("flight", {"RUN_FOR": 0.3}, "complete"),
                 ("load", {"LOAD_MIN": 0.0, "LOAD_QUIET": 0.3, "LOAD_MAX": 1e9}, "complete"),
                 ("load", {"LOAD_MIN": 0.0, "LOAD_QUIET": 1e9, "LOAD_MAX": 0.3}, "load_max")]
        for mode, limits, stop in cases:
            games = []
            with self.subTest(mode=mode, stop=stop), scratch() as t:
                meta, out = launch(t, mode, games, **limits)
                self.assertEqual(meta["stop"], stop)
                with open(os.path.join(out, "run.json"), encoding="utf-8") as f:
                    self.assertEqual(json.load(f)["stop"], stop)
                self.assertTrue(games[0].killed and games[0].waited)
                if stop != "complete":
                    with contextlib.redirect_stderr(io.StringIO()):
                        self.assertIsNone(oc.analyse(out))


def load_run(t, stop):
    """A loading run folder: three captures after joining, the view changing up to the last one."""
    out = os.path.join(t, stop or "legacy")
    os.makedirs(out)
    joined = 1000.0
    with open(os.path.join(out, "frames.bin"), "wb") as f:
        for k in range(3):
            f.write(struct.pack("<d", joined + k) + bytes([k * 100]) * SIZE)
    with open(os.path.join(out, "game.log"), "w", encoding="utf-8") as f:
        f.write("")
    meta = {"game": "rustcraft", "scene": "village", "rd": 16, "mode": "load", "joined": joined,
            "startup_to_join_s": 2.0, "samples": []}
    if stop:
        meta["stop"] = stop
    with open(os.path.join(out, "run.json"), "w", encoding="utf-8") as f:
        json.dump(meta, f)
    return out


class Analysis(unittest.TestCase):
    def test_cut_short_loading_is_left_out(self):
        with scratch() as t, contextlib.redirect_stderr(io.StringIO()):
            for stop in ("load_max", "exited", "timeout"):
                self.assertIsNone(oc.analyse(load_run(t, stop)), stop)
            for stop in ("complete", None):
                r = oc.analyse(load_run(t, stop))
                self.assertEqual((r["visible_all_s"], r["watched_s"]), (2.0, 2.0), stop)

    def test_presentmon_dates_without_padding(self):
        # 8 April, 7 h: PresentMon writes "2026-4-8 7:00:20.500000000".
        joined = datetime.datetime(2026, 4, 8, 7, 0, 0).timestamp()
        with scratch() as t:
            out = os.path.join(t, "run")
            os.makedirs(out)
            rows, last = ["CPUStartDateTime,MsBetweenPresents"], None
            for k in range(1900, 3300):
                d = datetime.datetime.fromtimestamp(joined + k / 100)
                rows.append(f"{d.year}-{d.month}-{d.day} {d.hour}:{d.minute:02}:{d.second:02}."
                            f"{d.microsecond * 1000:09},10.0")
                last = d.timestamp()
            with open(os.path.join(out, "frames.csv"), "w", encoding="utf-8") as f:
                f.write("\n".join(rows) + "\n")
            meta = {"game": "official", "scene": "village", "rd": 16, "mode": "flight", "joined": joined,
                    "ended": last, "stop": "complete", "startup_to_join_s": 9.0, "samples": []}
            with open(os.path.join(out, "run.json"), "w", encoding="utf-8") as f:
                json.dump(meta, f)
            r = oc.analyse(out)
        self.assertIsNotNone(r)
        self.assertAlmostEqual(r["avg_fps"], 100.0)
        self.assertTrue(1099 <= r["frames"] <= 1101, r["frames"])

    def test_present_time(self):
        when = datetime.datetime(2026, 4, 8, 7, 5, 3, 123456).timestamp()
        self.assertEqual(oc.present_time("2026-4-8 7:05:03.123456789"), when)
        self.assertEqual(oc.present_time("2026-04-08 07:05:03.123456789"), when)
        self.assertRaises(ValueError, oc.present_time, "12.5")

    def test_flight_and_loading_in_one_folder(self):
        flight = {"game": "rustcraft", "scene": "village", "rd": 16, **{k: 1.0 for k in (
            "avg_fps", "low_1pct_fps", "low_01pct_fps", "p50_ms", "p99_ms", "max_ms", "working_set_mb",
            "working_set_peak_mb", "cpu_cores", "startup_to_join_s")}}
        loading = {"game": "official", "scene": "forest", "rd": 32, **{k: 2.0 for k in (
            "visible_95_s", "visible_all_s", "rustcraft_mark_s", "start_to_all_s", "watched_s")}}
        with scratch() as t:
            for d in ("a", "b"):
                os.makedirs(os.path.join(t, "runs", d))
            text = io.StringIO()
            runs = {"a": flight, "b": loading}
            with mock.patch.object(oc, "analyse", lambda out: runs[os.path.basename(out)]), \
                    contextlib.redirect_stdout(text):
                oc.table(t)
        lines = text.getvalue().splitlines()
        self.assertIn("| village | 16 | rustcraft | 1 | " + " | ".join(["1.00"] * 10) + " |", lines)
        self.assertIn("| forest | 32 | official | 1 | " + " | ".join(["2.00"] * 5) + " |", lines)
        self.assertEqual(sum(line.startswith("| scene |") for line in lines), 2)


if __name__ == "__main__":
    unittest.main()
