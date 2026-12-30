"""Bench tests (`python -I tools/bench/test_scenes.py`): log analysis (real and new formats),
exclusion of cold launches, camera-centred pre-generation, scene consistency, profile
window, compatibility with data written before the English renaming. Expected values are
stored here; explicit failure if the data is missing."""
import argparse
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))
import window  # noqa: E402
import scenes  # noqa: E402

DATA = os.path.join(HERE, "test_data")


def data(name):
    p = os.path.join(DATA, name)
    if not os.path.exists(p):
        raise AssertionError(f"test data missing: {p}")
    return p


def analyse(log, images="absent.txt"):
    return scenes.analyse(data(log), os.path.join(DATA, images), 25, 45)


class Logs(unittest.TestCase):
    def test_real_logs_cold_and_warm(self):
        # Rerun of 2026-10-19, plains12 of the reference exe: pass 1 (cache to write) and pass 2.
        cold, warm = analyse("plains12-cold.log"), analyse("plains12-warm.log")
        self.assertEqual(cold["cold"], 1.0)
        self.assertEqual(warm["cold"], 0.0)
        expected = {
            "load_ms": (1296.0, 1347.0), "first_frame_ms": (679.0, 710.0), "in_game_ms": (808.0, 885.0),
            "audio_ready_ms": (26.0, 394.0), "generator_ms": (474.0, 513.0), "closing_total_ms": (94.9, 91.8),
            "cpu_ms": (0.107, 0.106), "gpu_ms": (0.105, 0.104), "last_mesh_ms": (44700.0, 44800.0),
        }
        for k, (c, w) in expected.items():
            self.assertAlmostEqual(cold[k], c, places=6, msg=k)
            self.assertAlmostEqual(warm[k], w, places=6, msg=k)

    def test_new_formats(self):
        m = analyse("new.log", "images.txt")
        self.assertEqual(m["cold"], 0.0)
        self.assertEqual(m["startup:data"], 12.0)  # first milestone of that name
        self.assertEqual(m["startup:resources"], 70.0)
        self.assertEqual((m["audio_ready_ms"], m["audio_joined_ms"], m["audio_wait_ms"]), (22.0, 3.0, 0.0))
        self.assertEqual((m["open_ms"], m["generator_ms"]), (318.0, 450.0))
        self.assertEqual((m["generated"], m["gen_first_batch_ms"]), (64, 40.0))
        self.assertAlmostEqual(m["gen_ms_per_chunk"], 120.0 / 64)
        self.assertAlmostEqual(m["gen_chunks_s"], 64e3 / 120.0)
        self.assertEqual(m["c:write_buffer"], 40.0)  # 26 and 27 s only (window 25-44 s)
        self.assertEqual((m["saves"], m["save_snapshot_ms"], m["save_snapshot_max_ms"]), (3, 25.0, 30.0))
        self.assertEqual(m["closing_total_ms"], 94.9)
        self.assertAlmostEqual(m["frames_s"], 3 / 0.012)
        self.assertEqual((m["frame_med_ms"], m["frame_max_ms"]), (4.0, 6.0))

    def test_absent_stay_empty(self):
        m = analyse("plains12-warm.log")
        for k in ("audio_joined_ms", "open_ms", "save_snapshot_ms", "gen_first_batch_ms"):
            self.assertTrue(math.isnan(m[k]), k)
        self.assertFalse(any(k.startswith(("startup:", "c:")) for k in m))


class Table(unittest.TestCase):
    def setUp(self):
        self.cold, self.warm = analyse("plains12-cold.log"), analyse("plains12-warm.log")

    def row(self, text, label):
        line = next(l for l in text.splitlines() if l.startswith(f"| {label} |"))
        return [c.strip() for c in line.strip("|").split("|")][1:]

    def test_cold_excluded_by_default(self):
        res = {"plains12#0": [self.cold, self.warm]}
        self.assertEqual(self.row(scenes.table(res), "meshed load ms"), ["1347"])
        self.assertEqual(self.row(scenes.table(res), "cold runs excluded"), ["1"])
        self.assertEqual(self.row(scenes.table(res, True), "meshed load ms"), ["1322 (1296–1347)"])

    def test_cold_scenes_keep_everything(self):
        res = {"cold-resources": [self.cold], "fresh-install#1": [self.cold]}
        self.assertEqual(self.row(scenes.table(res), "meshed load ms"), ["1296", "1296"])

    def test_noise_and_verdict(self):
        a = [{"frames_s": v} for v in (100.0, 104.0, 102.0)]
        b = [{"frames_s": v} for v in (103.0, 105.0, 104.0)]
        c = [{"frames_s": v} for v in (120.0, 121.0, 122.0)]
        rep = scenes.noise_report({"s#0": a, "s#1": b, "s#2": c})
        self.assertIn("| s#0 | 3.9 % |", rep)
        self.assertIn("+2.0 % (within noise)", rep)
        self.assertIn("+18.6 % (above)", rep)
        rep = scenes.noise_report({"s#0": a[:1], "s#1": c[:1]})
        self.assertIn("(noise unknown)", rep)

    def test_noise_unknown_in_both_orders(self):
        three = [{"frames_s": v} for v in (1000.0, 1010.0, 1020.0)]
        one = [{"frames_s": 1015.0}]
        for ref, var in ((three, one), (one, three)):
            rep = scenes.noise_report({"s#0": ref, "s#1": var})
            self.assertIn("(noise unknown)", rep)
            self.assertNotIn("(within noise)", rep)
        self.assertTrue(math.isnan(scenes.noise_of([1000.0, 1010.0, 1020.0], [1015.0])))
        self.assertTrue(math.isnan(scenes.noise_of([1015.0], [1000.0, 1010.0, 1020.0])))
        self.assertAlmostEqual(scenes.noise_of([100.0, 102.0], [100.0, 110.0]), 10.0 / 105.0 * 100)

    def test_cache_filled_with_subfolders(self):
        base = os.path.join(scenes.ROOT, "target", "bench-tests")
        os.makedirs(base, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=base) as t:
            src, dest = os.path.join(t, "src"), os.path.join(t, "dest")
            os.makedirs(os.path.join(src, "generated", "reports", "biome_parameters", "minecraft"))
            for f in ("data.bin", "assets-0123.bin", "x.tmp",
                      os.path.join("generated", "reports", "biome_parameters", "minecraft", "overworld.json")):
                open(os.path.join(src, f), "w").close()
            scenes.seed_cache(dest, src)
            d = os.path.join(dest, scenes.VERSION)
            self.assertTrue(os.path.isfile(os.path.join(d, "generated", "reports", "biome_parameters", "minecraft", "overworld.json")))
            self.assertTrue(os.path.isfile(os.path.join(d, "data.bin")))
            self.assertFalse(os.path.exists(os.path.join(d, "assets-0123.bin")))
            self.assertFalse(os.path.exists(os.path.join(d, "x.tmp")))
            # File already present: kept as is (a second pass copies nothing).
            with open(os.path.join(d, "data.bin"), "w") as f:
                f.write("kept")
            scenes.seed_cache(dest, src)
            with open(os.path.join(d, "data.bin")) as f:
                self.assertEqual(f.read(), "kept")

    def test_folders_reread(self):
        self.assertEqual(scenes.parse_run_dir("crowd-1000-1"), ("crowd-1000", 1, None))
        self.assertEqual(scenes.parse_run_dir("crowd-1000-2-1"), ("crowd-1000", 2, 1))
        self.assertEqual(scenes.parse_run_dir("crowd-2-1"), ("crowd", 2, 1))
        self.assertEqual(scenes.parse_run_dir("lan-1-2"), ("lan-1", 2, None))
        self.assertEqual(scenes.parse_run_dir("plains12-2-1"), ("plains12", 2, 1))
        self.assertEqual(scenes.parse_run_dir("plains12-3"), ("plains12", 3, None))
        self.assertEqual(scenes.parse_run_dir("particles-1000-1"), ("particles-1000", 1, None))
        self.assertEqual(scenes.parse_run_dir("particles-1000-2-0"), ("particles-1000", 2, 0))
        self.assertIsNone(scenes.parse_run_dir("warmup-0"))


class Scenes(unittest.TestCase):
    FOUND = {"plains": (100, None, 200), "forest": (1000, None, 1000), "village": (-500, 70, 300),
             "ocean": (3000, None, -3000), "cave": (50, 20, 50), "nether": (16, 64, 16)}
    SITES = {"crowd": (740, 200), "redstone": (740, 840)}

    def test_camera_centred_pregeneration(self):
        z = {(d, x, zz): r for d, x, zz, r in scenes.pregen_zones(self.FOUND, self.SITES)}
        ow = "minecraft:overworld"
        self.assertEqual(z[(ow, 100 >> 4, 200 >> 4)], 33)
        self.assertEqual(z[(ow, 740 >> 4, (200 - 22) >> 4)], 16)  # crowd camera, 22 blocks north
        self.assertEqual(z[(ow, 740 >> 4, (840 - 26) >> 4)], 16)
        self.assertEqual(z[(ow, -500 >> 4, (300 - 20) >> 4)], 16)
        self.assertEqual(z[("minecraft:the_nether", 1, 1)], 16)
        old = scenes.pregen_zones(self.FOUND, self.SITES, 13, "site")
        self.assertIn((ow, 740 >> 4, 200 >> 4, 13), old)
        self.assertEqual(len(old), len(z))

    def test_tnt_explodes_in_the_window(self):
        sc = scenes.SCENES["tnt"]
        wait = int(sc["cmd"].split("|")[0][1:])
        f = scenes.pack_functions({"crowd": (740, 64, 200), "redstone": (740, 64, 840)})
        # Fuse and period are read from the generated pack, not repeated here.
        fuses = set(re.findall(r"summon minecraft:tnt .*\{fuse:(\d+)s\}", f["tnt"]))
        self.assertEqual(len(fuses), 1, fuses)
        fuse = int(fuses.pop()) / 20
        period = int(re.search(r"schedule function perf:tnt (\d+)t", f["tnt"]).group(1)) / 20
        self.assertGreater(fuse, 0)
        self.assertGreater(period, 0)
        for load in (0.9, 1.5):  # entering the game, measured in game
            boom = load + wait / 20 + fuse
            self.assertGreaterEqual(boom, sc["from"], load)
            self.assertLess(boom, sc["from"] + period, load)  # the first volley opens the window
            # The window is `from` to `secs - 1` seconds (see `analyse`).
            volleys = [boom + k * period for k in range(int(sc["secs"] / period) + 1)]
            inside = [t for t in volleys if sc["from"] <= t <= sc["secs"] - 1]
            self.assertGreaterEqual(len(inside), 3, (load, volleys))

    def test_rotation_alone_in_the_window(self):
        sc = scenes.SCENES["plains32-rotation"]
        self.assertNotIn("perf_walk", sc["cmd"])
        self.assertNotIn("remove perf_turn", sc["cmd"])
        # The rotation must be switched on before the window, or the scene measures a fixed view.
        steps, ticks = sc["cmd"].split("|"), 0
        at = next(i for i, s in enumerate(steps) if s == "ttag @s add perf_turn")
        ticks = sum(int(s[1:]) for s in steps[:at] if re.fullmatch(r"w\d+", s))
        self.assertLess(1.5 + ticks / 20, sc["from"])  # 1.5 s: entering the game, measured in game

    def test_radius_covers_the_distance(self):
        for n, sc in scenes.SCENES.items():
            if n == "place-blocks-generating":
                continue  # goes past it on purpose (`test_waits.py`)
            if sc.get("world") != "fresh" and sc.get("at", sc.get("site")) != "plains":
                self.assertGreaterEqual(16, sc["rd"] + 2, n)

    def test_consistent_scenes(self):
        funcs = scenes.pack_functions({"crowd": (740, 64, 200), "redstone": (740, 64, 840)})
        views = {"plains", "forest", "village", "ocean", "cave", "nether", "crowd", "redstone", "trial", "fortress",
                 "basalt", "portal"}
        steps = {"/", "o", "tab", "stab", "up", "down", "left", "right", "esc", "enter", "bs"}
        located = set(scenes.LOCATED_FRESH_BIOMES) | {"nether"}

        def valid(s):
            # A key, a wait in ticks (`w17`, digits only) or typed text (`t` + a non-empty text).
            return s in steps or bool(re.fullmatch(r"w\d+", s) or re.fullmatch(r"t.+", s))

        for bad in ("", "w", "w17x", "wt", "t", "ent", "Enter"):
            self.assertFalse(valid(bad), bad)
        for good in ("w17", "enter", "tgive @s ", "t~ ~1 ~"):
            self.assertTrue(valid(good), good)
        for n, sc in scenes.SCENES.items():
            self.assertTrue(sc.get("at") in views or sc.get("site") in ("crowd", "redstone") or "pos" in sc
                            or sc.get("fresh_path") in located, n)
            self.assertLess(sc["from"], sc["secs"] - 5, n)
            for s in sc.get("cmd", "").split("|") if sc.get("cmd") else []:
                self.assertTrue(valid(s), f"{n}: step {s!r}")
                if s.startswith("tfunction perf:"):
                    self.assertIn(s[len("tfunction perf:"):], funcs, n)
        self.assertEqual(scenes.COLD_SCENES, {"cold-resources", "first-launch", "fresh-install"})

    def test_function_quantities(self):
        f = scenes.pack_functions({"crowd": (0, 64, 0), "redstone": (0, 64, 0)})
        self.assertTrue(all(isinstance(t, str) for t in f.values()))
        self.assertEqual([l.split("tag=")[1][:9] for l in f["tick"].splitlines()],
                         ["perf_fly]", "perf_glid", "perf_turn", "perf_walk", "perf_chat", "perf_reap", "perf_data"])
        count = lambda name, word: f[name].count(word)  # noqa: E731
        self.assertEqual(count("mobs", "summon"), 100)
        self.assertEqual(count("mobs1000", "summon"), 1000)
        self.assertEqual(count("names", "CustomNameVisible"), 200)
        self.assertEqual(count("glowing", "Glowing"), 100)
        self.assertEqual(count("humanoids", "summon"), 160)
        self.assertEqual(count("keyframes", "summon"), 201)
        self.assertEqual((count("items", "minecraft:item "), count("items", "item_frame"), count("items", "oak_shelf")), (500, 100, 100))
        self.assertEqual((count("signs", "oak_sign"), count("signs", "text_display")), (50, 20))
        self.assertEqual(count("signs", "§k"), 25)
        self.assertEqual(count("tnt", "summon"), 64)
        self.assertIn("schedule function perf:fireworks", f["fireworks"])
        # Chests: 42 × 48 = 2016, signs 20 × 25, spawners 20 × 10, beacons 10 × 5.
        self.assertIn("fill -21 65 -24 20 65 23 minecraft:chest", f["block_entities"])
        self.assertIn("fill -21 66 -24 -2 66 0 minecraft:oak_sign", f["block_entities"])
        self.assertIn("fill 0 66 -24 19 66 -15 minecraft:spawner", f["block_entities"])
        self.assertIn("fill 0 67 19 9 67 23 minecraft:beacon", f["block_entities"])

    def test_matrix_and_order(self):
        self.assertEqual(scenes.expand_matrix(["a.exe"], ["X=0", "Y=0"]), ["a.exe", "a.exe|X=0", "a.exe|Y=0", "a.exe|X=0|Y=0"])
        self.assertEqual(scenes.expand_matrix(["a.exe", "b.exe"], []), ["a.exe", "b.exe"])
        self.assertEqual([scenes.rotated(3, p) for p in (1, 2, 3, 4)], [[0, 1, 2], [1, 2, 0], [2, 0, 1], [0, 1, 2]])

    def test_view_by_site(self):
        info = {"sites": {"crowd": [740, 64, 200]}, "scenes": {}}
        v = scenes.view_of(scenes.SCENES["crowd-close-up"], info)
        self.assertEqual(v["pos"], [740.5, 66.0, 193.5])


RUST_READ = re.compile(r'env_(flag|str|os)!\(\s*"(RUSTCRAFT_[A-Z0-9_]+)"|read_os\("(RUSTCRAFT_[A-Z0-9_]+)"\)')
OFF_VALUES = {"0", "false", "off", ""}


def rust_env_reads():
    """`RUSTCRAFT_*` variables read by the Rust sources: name -> {"flag"} (presence only) and/or
    {"value"}. Explicit failure if no source is found."""
    reads = {}
    for top in ("apps", "crates"):
        for d, dirs, files in os.walk(os.path.join(scenes.ROOT, top)):
            dirs[:] = [x for x in dirs if x != "target"]
            for f in (f for f in files if f.endswith(".rs")):
                with open(os.path.join(d, f), encoding="utf-8", errors="replace") as fh:
                    for m in RUST_READ.finditer(fh.read()):
                        kind = "flag" if m.group(1) == "flag" else "value"
                        reads.setdefault(m.group(2) or m.group(3), set()).add(kind)
    if len(reads) < 50:
        raise AssertionError(f"Rust sources not found under {scenes.ROOT}")
    return reads


def bench_dir():
    base = os.path.join(scenes.ROOT, "target", "bench-tests")
    os.makedirs(base, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=base)


class Drivers(unittest.TestCase):
    """The variables the scenes drive the client with are the ones it reads."""

    @classmethod
    def setUpClass(cls):
        cls.reads = rust_env_reads()

    def test_presence_flags_never_set_off(self):
        # The client tests some variables for presence only: "0" leaves them ON (the trap of the
        # fresh-world flights, `RUSTCRAFT_GENLOG: "0"`).
        self.assertEqual(self.reads["RUSTCRAFT_GENLOG"], {"flag"})
        envs = [("launch", scenes.FIXED_ENV)] + [(n, sc.get("env", {})) for n, sc in scenes.SCENES.items()]
        traps = [(n, k, v) for n, env in envs for k, v in env.items()
                 if self.reads.get(k) == {"flag"} and v.strip().lower() in OFF_VALUES]
        self.assertEqual(traps, [])

    def test_every_driver_is_read(self):
        unread = sorted({(n, v) for n, sc in scenes.SCENES.items() for v in scenes.scene_drivers(sc) if v not in self.reads})
        self.assertEqual(unread, [])
        self.assertEqual(set(scenes.SCENE_VARS) - set(self.reads), set())

    def test_scene_variables_never_leak_into_other_scenes(self):
        # A variable left exported after a manual run of one scene (the camera turned every frame by
        # RUSTCRAFT_BENCH_TURN) would drive every other scene: each one is cleared or fixed at launch.
        driven = {v for sc in scenes.SCENES.values() for v in sc.get("env", {})}
        self.assertEqual(driven - set(scenes.SCENE_VARS) - set(scenes.FIXED_ENV), set())

    def test_menu_names_exist(self):
        with open(os.path.join(scenes.ROOT, "apps", "client", "src", "menus.rs"), encoding="utf-8") as f:
            text = f.read()
        body = text[text.index("pub fn test_path"):]
        names = set(re.findall(r'"(\w+)" =>', body[:body.index("_ => return None")])) | {"title"}
        self.assertIn("pause", names)
        for n, sc in scenes.SCENES.items():
            if "menu" in sc:
                self.assertIn(sc["menu"], names, n)

    def test_exe_without_a_driver_is_skipped(self):
        with bench_dir() as t:
            exe = os.path.join(t, "old.exe")
            with open(exe, "wb") as f:
                f.write(b"\0RUSTCRAFT_CMDTEST\0RUSTCRAFT_MENUTEST\0RUSTCRAFT_MENUCLICKS\0")
            a = argparse.Namespace(exe=[exe], sound_device="", connect="")
            scenes._EXE_LACKS.clear()
            self.assertIsNone(scenes.skip_reason(a, scenes.SCENES["first-locate"]))
            self.assertIn("does not read RUSTCRAFT_DEBUGTEST", scenes.skip_reason(a, scenes.SCENES["f3-open"]))
            scenes._EXE_LACKS.clear()

    def test_missing_view_or_path_is_skipped(self):
        a = argparse.Namespace(exe=[], sound_device="", connect="")
        with bench_dir() as t:
            os.makedirs(os.path.join(t, "model"))
            os.makedirs(os.path.join(t, "model-1234"))
            saved, scenes.PERF = scenes.PERF, t
            try:
                info = {"scenes": {"plains": {}}, "sites": {}}
                self.assertIn("view trial missing", scenes.skip_reason(a, scenes.SCENES["trial-chamber"], info))
                self.assertIsNone(scenes.skip_reason(a, scenes.SCENES["first-locate"], info))
                self.assertIn("path swamp missing", scenes.skip_reason(a, scenes.SCENES["fresh-swamp-rd16"], info))
                with open(os.path.join(t, "model-1234", scenes.FRESH_PATHS_FILE), "w") as f:
                    json.dump({"swamp": {"dim": "minecraft:overworld", "pos": [1.5, 90.0, 2.5], "rot": [90.0, 25.0]}}, f)
                self.assertIsNone(scenes.skip_reason(a, scenes.SCENES["fresh-swamp-rd16"], info))
                self.assertEqual(scenes.view_of(scenes.SCENES["fresh-swamp-rd16"], info)["pos"], [1.5, 90.0, 2.5])
            finally:
                scenes.PERF = saved


class Positions(unittest.TestCase):
    INFO = {"scenes": {"nether": {"dim": "minecraft:the_nether", "pos": [1.5, 64.0, -2.5], "rot": [0.0, 5.0]},
                       "plains": {"dim": "minecraft:overworld", "pos": [10.5, 70.0, 20.5], "rot": [90.0, 15.0]}},
            "sites": {"crowd": [740, 64, 200]}}

    def test_placeholders(self):
        self.assertEqual(scenes.resolve_positions("tp @s {view:nether}", self.INFO), "tp @s 1.50 64.00 -2.50")
        self.assertEqual(scenes.resolve_positions("{site:crowd:0:1:-18}", self.INFO), "740,65,182")
        self.assertEqual(scenes.resolve_positions("{site:crowd}", self.INFO), "740,64,200")
        with self.assertRaises(SystemExit):
            scenes.resolve_positions("{view:trial}", self.INFO)

    def test_scene_placeholders_name_known_positions(self):
        known = {"view": {"plains", "forest", "village", "ocean", "cave", "nether", "crowd", "redstone", "trial", "fortress"},
                 "site": {"crowd", "redstone"}}
        for n, sc in scenes.SCENES.items():
            for text in [sc.get("cmd", ""), sc.get("keys", "")] + list(sc.get("env", {}).values()):
                for m in scenes.PLACEHOLDER.finditer(text):
                    self.assertIn(m.group(2), known[m.group(1)], n)

    def test_resolved_copy(self):
        sc = scenes.SCENES["first-nether-trip"]
        out = scenes.scene_with_positions(sc, self.INFO)
        self.assertIn("tp @s 1.50 64.00 -2.50", out["cmd"])
        self.assertIn("{view:nether}", sc["cmd"])  # the scene itself is untouched
        inv = scenes.scene_with_positions(scenes.SCENES["survival-inventory"], self.INFO)
        self.assertEqual(inv["env"]["RUSTCRAFT_INVTEST"], "740,65,182")

    def test_views(self):
        self.assertEqual(scenes.view_of(scenes.SCENES["end-fight"], self.INFO)["dim"], "minecraft:the_end")
        v = scenes.view_of(scenes.SCENES["first-bonemeal"], self.INFO)
        self.assertEqual((v["pos"], v["rot"]), ([10.5, 70.0, 20.5], [0.0, 90.0]))
        self.assertEqual(self.INFO["scenes"]["plains"]["rot"], [90.0, 15.0])

    def test_survival_player(self):
        with bench_dir() as t:
            model, game = os.path.join(t, "model"), os.path.join(t, "game")
            os.makedirs(model)
            view = {"dim": "minecraft:overworld", "pos": [0.5, 65.0, 0.5], "rot": [0.0, 0.0]}
            for survival, mode in ((True, 0), (False, 1)):
                scenes.stage(game, view, 12, model=model, survival=survival)
                p = scenes.nbt.read_dat(os.path.join(game, "saves", "perf", "players", "data", scenes.offline_uuid(scenes.NAME) + ".dat"))
                self.assertEqual(p["playerGameType"][1], mode)
                self.assertEqual(p["abilities"]["flying"][1], mode)
                self.assertEqual(p["abilities"]["mayBuild"][1], 1)


class TimedAnalysis(unittest.TestCase):
    TICK = "[perf] server: tick median 1.000 ms, p95 2.000 ms, p99 {} ms, mean 1.100 ms"

    def test_tick_reports_dated_by_the_line_before(self):
        t = self.TICK.format
        lines = [t("50.0"), "[  24.0 s] 100 fps", t("3.0"), "[  25.0 s] x", t("9.5"), "[  26.0 s] x",
                 "[  30.0 s] x", t("7.0"), "[  34.0 s] x",  # client stall inside the window
                 "[  42.0 s] x", t("80.0"), "[  48.0 s] x",  # stall across the end of the window
                 t("4.0")]
        self.assertEqual(scenes.dated_ticks(lines),
                         [(24.0, 25.0, 3.0), (25.0, 26.0, 9.5), (30.0, 34.0, 7.0), (42.0, 48.0, 80.0), (48.0, None, 4.0)])
        window = lambda s: 25 <= s <= 44  # noqa: E731
        m = scenes.timed_tick_metrics(lines, window, 25, 45)
        # The 50 ms before any date (loading) and the 80 ms of unknown time are left out.
        self.assertEqual(m["tick_max_ms"], 9.5)
        self.assertTrue(math.isnan(m["tick_p99_last_minute_ms"]))  # 45 s scene: no full minute after 25 s
        long = scenes.timed_tick_metrics(lines, window, 25, 90)
        self.assertEqual(long["tick_p99_last_minute_ms"], 43.5)  # 7.0 and 80.0, both gaps within 29..89 s
        self.assertTrue(math.isnan(scenes.timed_tick_metrics(lines, lambda s: s > 60, 25, 70)["tick_max_ms"]))

    def test_load_and_memory(self):
        ram = ("[perf] [{t:6.1f} s] ram: private 900 MB, allocator {a} MB committed (peak 700), outside the allocator 300 MB; "
               "server: {c} chunks, sections 10.0 MB, light 2.0 MB (5 layers), heightmaps 1.0 MB, block entities 0.5 MB, "
               "kept compound 3.5 MB (x 1.0), frozen entities 0 (0.0 MB); pending: generator outputs 0, write batches 0")
        stat = "[{t:6.1f} s] 100 fps, CPU 0.1 ms/frame, 12 entities drawn, block entities {b} of which 3 drawn"
        lines = [ram.format(t=20.0, a=100, c=5), ram.format(t=26.0, a=500, c=400), ram.format(t=31.0, a=600, c=450),
                 stat.format(t=26.0, b=40), stat.format(t=27.0, b=40), stat.format(t=10.0, b=99)]
        win = lambda t: 25 <= t <= 44  # noqa: E731
        mem = scenes.memory_metrics(lines, win)
        self.assertEqual((mem["allocator_mb"], mem["allocator_growth_mb"], mem["server_chunks"]), (600.0, 100.0, 450))
        self.assertAlmostEqual(mem["server_mem_mb"], 17.0)
        self.assertAlmostEqual(mem["server_mem_growth_mb"], 0.0)
        load = scenes.load_metrics(lines, win)
        self.assertEqual((load["entities_drawn"], load["block_entities"], load["block_entities_drawn"]), (12, 40, 3))

    def test_generation_phases(self):
        # Shape written by `generation_timing.rs` (its test `batch_line_shape` pins the Rust side).
        batch = ("[perf] [  12.3 s] generation batch {n}: {c} chunks, {t} ms, 32 threads; phases ms: load 1.00, "
                 "biomes 2.00, terrain {terrain}, bookkeeping 0.10, decoration 6.00, post-processing {post}, "
                 "light and conversion 3.00, relight 0.50, sending 0.01, proto-chunks 0.00, eviction 0.40; "
                 "single-threaded {post} ms; decoration ms/regions: 0.25/4; light CPU ms: post-processing 0.00 "
                 "(0 chunks) with 0 mushroom chunks, new 20.00 (24 chunks), relit 0.00 (0 chunks)")
        lines = [batch.format(n=1, c=24, t=40.0, terrain=20.0, post=4.0),
                 batch.format(n=2, c=8, t=20.0, terrain=4.0, post=1.0),
                 "singleplayer: generator minecraft:overworld setup ms: game data 80.5, dimension generator 30.0, "
                 "structures 9.0, block states, after ready 2.5, light tables, after ready 0.4"]
        m = scenes.generation_phase_metrics(lines)
        self.assertAlmostEqual(m["gen:terrain ms/chunk"], 24.0 / 32)
        self.assertAlmostEqual(m["gen:light and conversion ms/chunk"], 6.0 / 32)
        self.assertAlmostEqual(m["gen:proto-chunks ms/chunk"], 0.0)
        self.assertAlmostEqual(m["gen:single-threaded %"], 100.0 * 5.0 / 60.0)
        self.assertEqual(len([k for k in m if k.startswith("gen:") and k.endswith("ms/chunk")]), 11)
        self.assertEqual((m["gen setup:game data ms"], m["gen setup:block states, after ready ms"],
                          m["gen setup:light tables, after ready ms"]), (80.5, 2.5, 0.4))
        self.assertEqual(scenes.generation_phase_metrics(["singleplayer: generated 24 chunks in 30.0 ms"]), {})

    def test_new_measures_shown(self):
        m = analyse("new.log", "images.txt")
        shown = {k for k, _, _ in scenes.KEYS}
        for k in ("tick_max_ms", "save_chunks_med", "reload_ms", "entities_drawn", "allocator_mb", "server_mem_growth_mb"):
            self.assertIn(k, m)
            self.assertIn(k, shown)
        self.assertEqual(m["save_chunks_med"], 250)  # saves of 240, 250 and 260 chunks in the stored log

    def test_load_report_flags_moving_load(self):
        rep = scenes.noise_report({"a": [{"entities_drawn": 12.0}, {"entities_drawn": 12.0}],
                                   "b": [{"entities_drawn": 12.0}, {"entities_drawn": 15.0}]})
        self.assertIn("| a | 12 |", rep)
        self.assertIn("| b | 12–15 (differs) |", rep)


class LoadingLandmarks(unittest.TestCase):
    """Frozen log of a world scene: loading screen, world entry, load landmarks of client and server."""
    # Text pinned by the Rust test `statistics_line_keeps_its_text` (`apps/client/src/perf_log.rs`).
    STAT_LINE = ("[  13.0 s] 144 fps, CPU 0.412 ms/frame, GPU 0.100 ms/frame, 625 columns loaded, 600 on GPU (1.23 M faces), "
                 "300 drawn (0.46 M faces), 3 meshes in progress, sort 0.012 ms (walk 0.500 ms), VRAM 31.0 MB "
                 "(regions 10.0 of which 5.0 used, textures 20.0, other 1.0), translucent 12 columns of which 4 "
                 "unsorted, 7 entities drawn, block entities 9 of which 2 drawn")
    PERF = ("[perf] [{t:6.1f} s] frames 60, median 4.000 ms, p99 6.000 ms, max 7.000 ms; columns meshed {m}/s; "
            "light: {c} chunks in {ms} ms, 0 relights (0 changes) in 0.0 ms; private memory 900 MB, "
            "working set 800 MB; last mesh at 0.0 s; 0 columns")
    RECV = "[perf] [{t:6.1f} s] work: receive {r} ms/s, 10 events/s"

    def journal(self, world=True):
        p, r = self.PERF.format, self.RECV.format
        loading = [p(t=1.0, m=0, c=200, ms=400.0), r(t=1.0, r=50.0),
                   "singleplayer: first chunk sent 610 ms after opening"]
        entered = ["[perf] world entered at 1500 ms"] if world else []
        rest = ["[perf] first chunk received at 1520 ms", "[perf] in game at 1700 ms (100 columns)",
                p(t=2.5, m=300, c=10, ms=10.0), r(t=2.5, r=5.0),
                "singleplayer: chunk queue empty 900 ms after opening (625 chunks sent)",
                "[perf] meshing caught up at 2300 ms",
                "[perf] initial load meshed at 2600 ms (625 columns; column count stable since 2100 ms)",
                self.STAT_LINE]
        return loading + entered + rest

    def analysed(self, lines):
        base = os.path.join(scenes.ROOT, "target", "bench-tests")
        os.makedirs(base, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=base) as t:
            log = os.path.join(t, "game.log")
            with open(log, "w", encoding="utf-8") as f:
                f.write("\n".join(lines) + "\n")
            return scenes.analyse(log, os.path.join(t, "absent.txt"), 10, 45)

    def test_statistics_line_of_the_client_is_read(self):
        m = self.analysed(self.journal())
        self.assertEqual((m["cpu_ms"], m["gpu_ms"], m["columns"]), (0.412, 0.1, 625))
        s = scenes.STAT.search(self.STAT_LINE)
        self.assertEqual(s.group(6), "3")  # meshes in progress
        import ab  # noqa: PLC0415 (only this test needs it)
        self.assertIs(ab.LINE, scenes.STAT, "ab.py reads the same line format as scenes.py")

    def test_landmarks(self):
        m = self.analysed(self.journal())
        self.assertEqual((m["first_chunk_ms"], m["in_game_ms"], m["caught_up_ms"], m["load_ms"], m["stable_ms"]),
                         (1520.0, 1700.0, 2300.0, 2600.0, 2100.0))
        self.assertEqual(m["meshing_after_last_column_ms"], 200.0)
        self.assertEqual((m["server_first_chunk_ms"], m["server_queue_empty_ms"]), (610.0, 900.0))
        # The load ends at the later of the catch-up and half a second of stable count.
        self.assertEqual(m["load_ms"], max(m["caught_up_ms"], m["stable_ms"] + 500))
        for k in ("first_chunk_ms", "caught_up_ms", "meshing_after_last_column_ms", "server_queue_empty_ms"):
            self.assertIn(k, {k for k, _, _ in scenes.KEYS})

    def test_loading_screen_stays_out_of_the_whole_run_sums(self):
        m = self.analysed(self.journal())
        # Only the line after the world entry: 10 chunks in 10 ms, receive 5 ms (not 210 chunks, 55 ms).
        self.assertEqual((m["light_chunks_total"], m["light_ms_per_chunk"], m["receive_load_ms"]), (10, 1.0, 5.0))
        self.assertEqual(m["meshed_s_max"], 300.0)
        # Without a world (title screen), every line counts.
        title = self.analysed(self.journal(world=False))
        self.assertEqual((title["light_chunks_total"], title["receive_load_ms"]), (210, 55.0))

    def test_generation_request_landmarks(self):
        m = self.analysed(self.journal() + [
            "singleplayer: first chunk sent 150 ms after a far move",
            "singleplayer: 3x3 around the player sent 300 ms after a far move",
            "singleplayer: generation stopped in 41 ms, 3100 chunks left in the queue"])
        self.assertEqual((m["far_move_first_chunk_ms"], m["far_move_around_ms"]), (150.0, 300.0))
        self.assertEqual((m["generation_stop_ms"], m["generation_left"]), (41.0, 3100.0))
        # The opening's own landmark is another line.
        self.assertEqual(m["server_first_chunk_ms"], 610.0)

    def test_absent_landmarks_stay_empty(self):
        m = analyse("plains12-warm.log")
        for k in ("first_chunk_ms", "caught_up_ms", "meshing_after_last_column_ms", "server_first_chunk_ms"):
            self.assertTrue(math.isnan(m[k]), k)


class Launch(unittest.TestCase):
    def test_remove_and_fixed_variables(self):
        a = argparse.Namespace(env=["-RUSTCRAFT_GENLOG", "X_PERF_TEST=1"])
        env = scenes.launch_env(a, {"secs": 45, "env": {"RUSTCRAFT_TABTEST": "1"}}, "out", "game", "cache", ["-RUSTCRAFT_VSYNC"])
        self.assertNotIn("RUSTCRAFT_GENLOG", env)
        self.assertNotIn("RUSTCRAFT_VSYNC", env)
        self.assertEqual((env["X_PERF_TEST"], env["RUSTCRAFT_TABTEST"], env["RUSTCRAFT_HALLOWEEN"]), ("1", "1", "0"))
        env = scenes.launch_env(argparse.Namespace(env=[]), {"secs": 45}, "out", "game", "cache", [])
        self.assertEqual(env["RUSTCRAFT_GENLOG"], "1")

    def test_removal_written_as_documented(self):
        # Through the real parser: the documented spelling must reach launch_env.
        a = scenes.build_parser().parse_args(["run", "--exe", "a.exe|-RUSTCRAFT_VSYNC", "--env=-RUSTCRAFT_GENLOG"])
        self.assertEqual((a.env, a.exe), (["-RUSTCRAFT_GENLOG"], ["a.exe|-RUSTCRAFT_VSYNC"]))
        self.assertNotIn("RUSTCRAFT_GENLOG", scenes.launch_env(a, {"secs": 45}, "out", "game", "cache", []))
        self.assertIn("--env=-VAR", scenes.__doc__)

    def test_groups(self):
        for g, names in scenes.SCENE_GROUPS.items():
            self.assertEqual([n for n in names if n not in scenes.SCENES], [], g)
        self.assertEqual(len(scenes.SCENE_GROUPS["reference"]), 15)
        names = scenes.expand_scene_names("@first-use,first-locate,plains12,@first-use")
        self.assertEqual(names, scenes.SCENE_GROUPS["first-use"] + ["plains12"])
        with self.assertRaises(SystemExit):
            scenes.expand_scene_names("@nothing")

    def test_mission_scenes_exist(self):
        # Scenes asked by the series-3 plan (renamed: autosave-1 is `save`, newworld-taiga and
        # newworld-nether are `fresh-taiga-rd16` and `fresh-nether-rd16`).
        asked = ["save", "flight", "long-flight", "hoppers-1", "smelter-1", "sculk-1", "carts-1", "items-merge-1",
                 "redstone-dense", "tnt-cannon", "fresh-taiga-rd16", "fresh-nether-rd16", "fresh-swamp-rd16",
                 "fresh-badlands-rd16", "crowd-1000-lan-1", "tnt-lan-1", "lan-4-spread", "redstone-published",
                 "maps-1", "hidden-1", "flight-rotation-32", "ocean-transparency", "survival-hud", "hud-busy", "trade",
                 "tab-80", "chat-flood", "recipe-book", "cmd-give", "stats-screen", "advancements", "f3-open",
                 "team-crowd", "signs-chests", "displays-1", "structure-show-air", "reload-f3t", "multiplayer",
                 "world-list", "world-create", "packs-20", "long-flight-save", "village-night", "raid",
                 "crowd-1000-melee", "crowd-1000-archers", "pen-babies", "crowd-villagers", "trial-chamber",
                 "bee-nests-night", "nether-fortress", "end-fight", "swamp-bastion", "survival-inventory", "datapack",
                 "tnt-first-volley", "first-locate", "first-bonemeal", "first-ender-eye", "first-nether-trip"]
        self.assertEqual([n for n in asked if n not in scenes.SCENES], [])

    def test_scripted_inputs(self):
        clicks = scenes.crafting_clicks().split(",")
        self.assertEqual(len(clicks), 108)
        self.assertTrue(all(len(c.split(":")) == 3 and all(p.isdigit() for p in c.split(":")) for c in clicks))
        self.assertEqual(clicks[:3], ["37:0:0", "1:0:0", "0:0:1"])
        self.assertEqual(scenes.right_clicks(600, 2),
                         "600:+:key.mouse.right,601:-:key.mouse.right,610:+:key.mouse.right,611:-:key.mouse.right")
        self.assertEqual(scenes.SCENES["cmd-give"]["cmd"], "w40|/|tgive @s |w200")

    def test_clicks_inside_the_interface(self):
        # 1600 × 900 at scale 3: 533 × 300 interface units.
        point = re.compile(r"(?:^|:)(-?\d+):(-?\d+)$")

        def outside(step):
            m = point.search(step)
            if not m or step.split(":")[-3:-2] == ["t"]:
                return False  # no coordinates (`quit`) or a typing step
            return not (0 <= int(m.group(1)) < 533 and 0 <= int(m.group(2)) < 300)

        for n, sc in scenes.SCENES.items():
            for step in sc.get("env", {}).get("RUSTCRAFT_MENUCLICKS", "").split(","):
                self.assertFalse(outside(step), f"{n}: {step}")
        # The check itself: signed coordinates count, a step without any is left alone.
        self.assertFalse(outside("319:117"))
        self.assertTrue(outside("-1:117"))
        self.assertTrue(outside("~560:m:0:-3"))
        self.assertTrue(outside("533:10"))
        self.assertFalse(outside("quit"))

    def test_folders_of_new_scenes(self):
        self.assertEqual(scenes.parse_run_dir("tab-20-1"), ("tab-20", 1, None))
        self.assertEqual(scenes.parse_run_dir("maps-1-2-0"), ("maps-1", 2, 0))
        self.assertEqual(scenes.parse_run_dir("crowd-1000-lan-1-3"), ("crowd-1000-lan-1", 3, None))

    def test_chat_commands_of_a_script(self):
        script = "w100|/|tfunction perf:x|enter|w5|/|tgi|tab|enter|o|thello|enter|/|ttp @s |t~ ~1 ~|enter"
        self.assertEqual(scenes.chat_commands(script), ["function perf:x", "tp @s ~ ~1 ~"])

    def test_chat_commands_written_with_positions(self):
        with bench_dir() as out:
            self.assertEqual(scenes.write_chat_commands(out), sum("cmd" in sc for sc in scenes.SCENES.values()))
            with open(os.path.join(out, "chat-commands", "first-nether-trip.txt"), encoding="utf-8") as f:
                self.assertEqual(f.read().splitlines()[0], "execute in minecraft:the_nether run tp @s 64.50 -60.00 8.50")
            for name in os.listdir(os.path.join(out, "chat-commands")):
                with open(os.path.join(out, "chat-commands", name), encoding="utf-8") as f:
                    self.assertIsNone(scenes.PLACEHOLDER.search(f.read()), name)

    def test_every_run_folder_reads_back_to_its_scene(self):
        # A scene named `<other scene>-<pass number>` makes `<other>-<p>-<e>` ambiguous: the
        # A/B folder of one scene would be reread as a single-exe pass of the other.
        for n in scenes.SCENES:
            for p in range(1, 10):
                self.assertEqual(scenes.parse_run_dir(f"{n}-{p}"), (n, p, None), n)
                for e in range(10):
                    self.assertEqual(scenes.parse_run_dir(f"{n}-{p}-{e}"), (n, p, e), n)

    def test_run_folders_that_read_both_ways(self):
        # `run --passes 1000` is accepted: with two exes, pass 1000 of `crowd` on exe 1 is `crowd-1000-1`,
        # the folder name of pass 1 of the scene `crowd-1000` in a single-exe bench.
        pairs = [(m.group(1), int(m.group(2)), n) for n in scenes.SCENES
                 if (m := re.fullmatch(r"(.+)-(\d+)", n)) and m.group(1) in scenes.SCENES]
        self.assertIn(("crowd", 1000, "crowd-1000"), pairs)
        for scene, p, whole in pairs:
            # The pass before must itself read one way only.
            self.assertNotIn(f"{scene}-{p - 1}", scenes.SCENES)
            for e in range(10):
                d = f"{scene}-{p}-{e}"
                self.assertEqual(scenes.parse_run_dir(d, {d, f"{scene}-{p - 1}-{e}"}), (scene, p, e), whole)
                self.assertEqual(scenes.parse_run_dir(d, {d, f"{scene}-1-{e}"}), (whole, e, None), whole)

    def reanalysed(self, folders, exes=None):
        """Columns and number of passes that `reanalyse` finds in a bench made of `folders`, with the
        `resultats.json` of a bench of `exes`."""
        with bench_dir() as t:
            for d in folders:
                run = os.path.join(t, "bench", d)
                os.makedirs(run)
                for src, dst in (("new.log", "client.log"), ("images.txt", "images.txt")):
                    shutil.copy(data(src), os.path.join(run, dst))
            if exes:
                with open(os.path.join(t, "bench", "resultats.json"), "w", encoding="utf-8") as f:
                    json.dump({"exe": exes}, f)
            saved, scenes.PERF = scenes.PERF, t
            try:
                return {k: len(v) for k, v in scenes.reanalyse("bench").items()}
            finally:
                scenes.PERF = saved

    def test_reanalyse_tells_pass_1000_from_the_scene_crowd_1000(self):
        self.assertEqual(self.reanalysed(["crowd-1000-1"]), {"crowd-1000": 1})
        self.assertEqual(self.reanalysed(["crowd-999-1", "crowd-1000-1"]), {"crowd#1": 2})

    def test_reanalyse_ignores_the_results_of_an_earlier_bench(self):
        # `resultats.json` is written at the end of a bench only: after an interrupted one it still
        # describes the bench run before it in the same label.
        self.assertEqual(self.reanalysed(["plains12-1-0", "plains12-1-1"], ["a.exe"]),
                         {"plains12#0": 1, "plains12#1": 1})
        self.assertEqual(self.reanalysed(["plains12-1", "plains12-1-0", "plains12-1-1"], ["a.exe"]),
                         {"plains12#None": 1, "plains12#0": 1, "plains12#1": 1})
        self.assertEqual(self.reanalysed(["plains12-1", "crowd-1000-1"], ["a.exe", "b.exe"]),
                         {"plains12": 1, "crowd-1000": 1})


class Micro(unittest.TestCase):
    def test_bench_lines(self):
        with bench_dir() as t:
            paths = []
            for k, v in enumerate(("120.5", "130.5")):
                paths.append(os.path.join(t, f"pass{k}.txt"))
                with open(paths[-1], "w", encoding="utf-8") as f:
                    f.write(f"running 1 test\n[bench] datapack_tick crowd us_per_tick {v}\n"
                            "[bench] datapack_tick crowd allocs_per_tick 3\nok\n")
            res = scenes.micro_results(paths)
        self.assertEqual(res[("datapack_tick", "crowd", "us_per_tick")], [120.5, 130.5])
        table = scenes.micro_table(res)
        self.assertIn("| datapack_tick | crowd | us_per_tick | 125.5 (120.5–130.5) | 8.0 % | 2 |", table)


class OldData(unittest.TestCase):
    """Data written before the English renaming stays readable."""

    def test_old_scenes_json(self):
        old = {"seed": "1", "found": {"plaine": [1, None, 2], "foret": [3, None, 4], "village": [5, 70, 6],
                                      "grotte": [7, 8, 9]},
               "sites": {"foule": [10, 64, 11], "redstone": [12, 64, 13]},
               "scenes": {"plaine": {"dim": "d", "pos": [0, 0, 0], "rot": [0, 0]}, "foule": {"dim": "d"}, "ocean": {}}}
        base = os.path.join(scenes.ROOT, "target", "bench-tests")
        os.makedirs(base, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=base) as t:
            with open(os.path.join(t, "scenes.json"), "w", encoding="utf-8") as f:
                json.dump(old, f)
            saved, scenes.PERF = scenes.PERF, t
            try:
                info = scenes.load_info()
            finally:
                scenes.PERF = saved
        self.assertEqual(set(info["found"]), {"plains", "forest", "village", "cave"})
        self.assertEqual(set(info["sites"]), {"crowd", "redstone"})
        self.assertEqual(set(info["scenes"]), {"plains", "crowd", "ocean"})
        self.assertEqual(info["sites"]["crowd"], [10, 64, 11])
        # The pack functions take the old sites once mapped.
        scenes.pack_functions({k: tuple(v) for k, v in info["sites"].items()})

    def test_old_results(self):
        old = {"exe": ["a.exe"], "plaine12#0": [{"images_s": 100.0, "froid": 1.0, "dem:data": 12.0, "c:x": 3.0}],
               "particules-1000": [{"cpu_ms": 1.0, "invites_entres": 2}]}
        up = scenes.upgrade_results(old)
        self.assertEqual(up["exe"], ["a.exe"])
        self.assertEqual(up["plains12#0"], [{"frames_s": 100.0, "cold": 1.0, "startup:data": 12.0, "c:x": 3.0}])
        self.assertEqual(up["particles-1000"], [{"cpu_ms": 1.0, "guests_joined": 2}])
        # Every old scene name maps to a current scene, every metric to a metric the analysis writes.
        self.assertTrue(set(scenes.OLD_SCENES.values()) <= set(scenes.SCENES))
        written = set(analyse("plains12-cold.log")) | set(analyse("new.log", "images.txt"))
        written |= {"guests_joined", "guest_join_ms"}
        self.assertTrue(set(scenes.OLD_METRICS.values()) <= written, set(scenes.OLD_METRICS.values()) - written)


class Window(unittest.TestCase):
    def test_profile_window(self):
        # samply times counted from the start of the recording: the window starts at the process start.
        th = {"processStartupTime": 2000.0,
              "samples": {"length": 4, "time": [2500.0, 26500.0, 28000.0, 50100.0], "threadCPUDelta": [5, 7, 9, 11]}}
        self.assertEqual(window.weights(th, (25000.0, 44000.0)), [0, 0, 9, 0])
        self.assertEqual(window.weights(th, None), [5, 7, 9, 11])
        th2 = {"processStartupTime": 0.0, "samples": {"length": 2, "timeDeltas": [1000.0, 25500.0], "threadCPUDelta": [3, 4]}}
        self.assertEqual(window.weights(th2, (25000.0, 44000.0)), [0, 4])
        self.assertEqual(window.strip_flag(["x", "--whole-profile", "y"]), (["x", "y"], True))


class FakeRcon:
    """Answers `execute … if loaded` as the server would: a chunk listed in `late` fails its
    first `late[chunk]` questions."""

    def __init__(self, late):
        self.late, self.asked = dict(late), {}

    def cmd(self, c):
        x, z = (int(v) // 16 for v in re.search(r"if loaded (-?\d+) 0 (-?\d+)", c).groups())
        self.asked[(x, z)] = self.asked.get((x, z), 0) + 1
        return "Test passed" if self.asked[(x, z)] > self.late.get((x, z), 0) else "Test failed"


class ModelPreparation(unittest.TestCase):
    def test_every_chunk_of_the_square_is_waited_for(self):
        # An inside chunk still generating when its corners are done: it must be waited for,
        # or the tickets go and the model keeps a half-generated chunk.
        r = FakeRcon({(11, 20): 3})
        with mock.patch.object(scenes.time, "sleep"):
            scenes.wait_loaded(r, "minecraft:overworld", 10, 20, 2)
        self.assertEqual(set(r.asked), {(x, z) for x in range(8, 13) for z in range(18, 23)})
        self.assertEqual(r.asked[(11, 20)], 4)
        self.assertEqual(max(n for c, n in r.asked.items() if c != (11, 20)), 1)  # a loaded chunk is asked once

    def test_server_folder_needs_the_users_eula_and_draws_its_password(self):
        with bench_dir() as t:
            jar = os.path.join(t, "server.jar")
            with open(jar, "wb") as f:
                f.write(b"jar")
            srv = os.path.join(t, "srv")
            a = argparse.Namespace(server_jar=jar, accept_eula=False)
            with self.assertRaises(SystemExit) as refused:
                scenes.server_folder(srv, a, {"enable-rcon": "true"})
            self.assertIn("--accept-eula", str(refused.exception.code))
            self.assertFalse(os.path.exists(srv))
            a.accept_eula = True
            passwords = []
            for _ in range(2):
                passwords.append(scenes.server_folder(srv, a, {"enable-rcon": "true"}))
                with open(os.path.join(srv, "server.properties"), encoding="utf-8") as f:
                    props = dict(line.rstrip("\n").split("=", 1) for line in f)
                self.assertEqual(props, {"enable-rcon": "true", "rcon.password": passwords[-1]})
                with open(os.path.join(srv, "eula.txt"), encoding="utf-8") as f:
                    self.assertEqual(f.read(), "eula=true\n")
            self.assertNotEqual(passwords[0], passwords[1])
            self.assertGreaterEqual(min(len(p) for p in passwords), 20)


class FakeProcess:
    def __init__(self, running=True, stdout=None):
        self.running, self.killed, self.stdout = running, False, stdout

    def poll(self):
        return None if self.running else 0

    def kill(self):
        self.killed, self.running = True, False

    def wait(self, timeout=None):
        if self.running:
            raise subprocess.TimeoutExpired("fake", timeout)
        return 0


class LanLaunch(unittest.TestCase):
    SCENE = {"secs": 300, "from": 25, "guests": 1, "guests_after": 0}

    def guests(self, host, on_sleep=lambda n: None):
        launched, sleeps = [], []

        def popen(cmd, **kw):
            with open(os.path.join(self.out, "client.log"), encoding="utf-8") as f:
                launched.append(scenes.LAN_OPEN in f.read())
            return FakeProcess(stdout=kw["stdout"])

        def sleep(_):
            sleeps.append(1)
            on_sleep(len(sleeps))

        procs = []
        with mock.patch.object(scenes.subprocess, "Popen", popen), mock.patch.object(scenes.time, "sleep", sleep):
            scenes.start_guests(argparse.Namespace(connect="connect.exe"), self.SCENE, self.out, {}, host, procs)
        for _, f in procs:
            f.close()
        return launched

    def test_guests_wait_for_the_host_to_publish(self):
        with bench_dir() as self.out:
            log = os.path.join(self.out, "client.log")
            with open(log, "w", encoding="utf-8") as f:
                f.write("[perf] in game at 9000 ms\n")
            # The host quits without ever publishing: no guest is launched.
            self.assertEqual(self.guests(FakeProcess(running=False)), [])

            def publish(n):
                if n == 3:
                    with open(log, "a", encoding="utf-8") as f:
                        f.write(f"singleplayer: {scenes.LAN_OPEN} 25599\n")
            self.assertEqual(self.guests(FakeProcess(), publish), [True])

    def run_one(self, t, sc, popen, name="lan-2"):
        a = argparse.Namespace(exe=["rustcraft.exe"], label="lbl", samply=False, dry_run=False, size="10x10",
                               connect="connect.exe", env=[])
        seen = {}

        def analyse(log, frames, frm, secs):
            seen["stale"] = os.path.exists(frames)
            return {"cpu_ms": 1.0}

        with mock.patch.multiple(scenes, PERF=t, stage_scene=mock.DEFAULT, seed_cache=mock.DEFAULT,
                                 exe_cache_dir=mock.DEFAULT, cache_source=mock.DEFAULT, analyse=analyse,
                                 scene_with_positions=lambda sc, info: sc, launch_env=lambda *_: {}), \
                mock.patch.object(scenes, "wait_published", lambda *_: True, create=True), \
                mock.patch.object(scenes.subprocess, "Popen", popen), mock.patch.object(scenes.time, "sleep"):
            return scenes.run_one(a, name, sc, {}, 1), seen

    def test_a_launch_never_reads_an_earlier_launchs_files(self):
        with bench_dir() as t:
            out = os.path.join(t, "lbl", "plains12-1")
            os.makedirs(out)
            for name in ("images.txt", "invite-0.log"):
                with open(os.path.join(out, name), "w", encoding="utf-8") as f:
                    f.write("earlier launch\n")
            m, seen = self.run_one(t, {"secs": 45, "from": 25}, lambda cmd, **kw: FakeProcess(running=False), "plains12")
            self.assertEqual(m, {"cpu_ms": 1.0})
            self.assertFalse(seen["stale"])
            self.assertFalse(os.path.exists(os.path.join(out, "invite-0.log")))
            self.assertTrue(os.path.exists(os.path.join(out, "window.json")))

    def test_a_guest_that_cannot_start_stops_everything_already_running(self):
        started = []

        def popen(cmd, **kw):
            if len(started) == 2:
                raise OSError("no more processes")
            started.append(FakeProcess(stdout=kw["stdout"]))
            return started[-1]

        with bench_dir() as t:
            with self.assertRaises(OSError):
                self.run_one(t, {**self.SCENE, "guests": 2}, popen)
        host, guest = started
        self.assertTrue(host.killed and guest.killed)
        self.assertTrue(guest.stdout.closed)

    def test_a_pass_whose_guests_did_not_all_join_is_left_out(self):
        with bench_dir() as t:
            m, _ = self.run_one(t, {**self.SCENE, "guests": 2}, lambda cmd, **kw: FakeProcess(running=False))
        self.assertEqual(m, {})
        # More guests than seats (tab-80): the refused ones are expected.
        self.assertEqual(scenes.guests_missing({"guests": 79}, {"guests_joined": scenes.LAN_GUEST_SEATS}), 0)
        self.assertEqual(scenes.guests_missing({"guests": 2}, {"guests_joined": 1}), 1)
        self.assertEqual(scenes.guests_missing({}, {}), 0)

    def test_reanalysis_rereads_the_guest_logs(self):
        with bench_dir() as t:
            for run_dir, joined in (("lan-1-1", 1), ("lan-2-1", 1)):
                d = os.path.join(t, "lbl", run_dir)
                os.makedirs(d)
                with open(os.path.join(d, "client.log"), "w", encoding="utf-8") as f:
                    f.write("[perf] in game at 9000 ms\n")
                for k in range(joined):
                    with open(os.path.join(d, f"invite-{k}.log"), "w", encoding="utf-8") as f:
                        f.write("in game (1234 ms): minecraft:overworld , height None, view 12\n")
            with mock.patch.multiple(scenes, PERF=t, analyse=lambda *_: {"cpu_ms": 1.0}):
                res = scenes.reanalyse("lbl")
        # lan-2 had one guest of two: left out, as by `run`.
        self.assertEqual(res, {"lan-1": [{"cpu_ms": 1.0, "guests_joined": 1, "guest_join_ms": 1234.0}]})


if __name__ == "__main__":
    unittest.main()
