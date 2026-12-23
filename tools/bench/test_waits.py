"""Tests of the scenes and readings of the single waits (`python -I tools/bench/test_waits.py`):
composition of the longest frame and tick, frames around a save and after a click, click to world,
staging of the scenes in time, portal room of the model, silent account services, second client that
hosts the world being joined. Explicit failure if a line the client writes changed."""
import argparse
import json
import math
import os
import re
import socket
import sys
import tempfile
import unittest
import zipfile
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import fixtures  # noqa: E402
import nbt  # noqa: E402
import scenes  # noqa: E402
import waits  # noqa: E402

LOG = """\
demo outside a world at 3000 ms: m:0:0
demo outside a world at 13000 ms: 266:133
demo outside a world at 15000 ms: dc:266:69
[perf] world entered at 15400 ms
[perf] in game at 15900 ms (12 columns)
demo outside a world at 16000 ms: 1:1
[perf] [  24.0 s] slowest frame 90.000 ms = tick 90.000, client relight 0.000
[perf] [  26.0 s] slowest frame 9.500 ms = packets 6.000 + light_and_meshing 3.500, client relight 1.250
[perf] [  27.0 s] slowest frame 4.000 ms = frame 4.000, client relight 0.000
[perf] [  28.1 s] server slowest tick 1234 (game time 24047, mod 400 = 47, mod 20 = 7): 6.000 ms = \
block_change_flush 5.000 + rest 1.000, light 4.000; next ticks: 1.000 ms = blocks 1.000 + rest 0.000, light 0.000
[perf] [  33.0 s] server slowest tick 1334 (game time 24147, mod 400 = 147, mod 20 = 7): 5.000 ms = \
entities 4.000 + rest 1.000, light 0.000; next ticks: 9.000 ms = blocks 9.000 + rest 0.000, light 0.000
singleplayer: save: 40 chunks, snapshot 1.50 ms
singleplayer: save snapshot ms: level.dat 0.50, chunks 1.00 (chunks of every dimension: prepare 0.40, encode 0.55)
[perf] [  34.0 s] slowest frame 5.000 ms = frame 5.000, client relight 0.000
singleplayer: save: 441 chunks, snapshot 3.10 ms
singleplayer: save snapshot ms: level.dat 0.60, chunks 2.50 (chunks of every dimension: prepare 1.10, encode 1.30)
network: 12 large packets read on the pool, waited 0.250 ms on average and 1.500 ms at most, read in 0.700 ms on average
""".splitlines()


def window(t):
    return 25 <= t <= 44


def source(*path):
    with open(os.path.join(scenes.ROOT, *path), encoding="utf-8") as f:
        return f.read()


def bench_dir():
    base = os.path.join(scenes.ROOT, "target", "bench-tests")
    os.makedirs(base, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=base)


class Readings(unittest.TestCase):
    def test_longest_frame_and_tick_of_the_window(self):
        m = waits.metrics(LOG, [], window)
        frame = {k: v for k, v in m.items() if k.startswith("worst frame:")}
        self.assertEqual(frame, {"worst frame:total ms": 9.5, "worst frame:packets ms": 6.0,
                                 "worst frame:light_and_meshing ms": 3.5, "worst frame:(client relight) ms": 1.25})
        # Its own composition: neither the ticks after it, nor another report's.
        tick = {k: v for k, v in m.items() if k.startswith("worst tick:")}
        self.assertEqual(tick, {"worst tick:total ms": 6.0, "worst tick:block_change_flush ms": 5.0, "worst tick:rest ms": 1.0,
                                "worst tick:(light) ms": 4.0})

    def test_longest_save(self):
        m = waits.metrics(LOG, [], window)
        save = {k: v for k, v in m.items() if k.startswith("worst save:")}
        self.assertEqual(save, {"worst save:level.dat ms": 0.6, "worst save:chunks ms": 2.5,
                                "worst save:(chunk prepare) ms": 1.1, "worst save:(chunk encode) ms": 1.3})

    def test_frames_around_a_save(self):
        # The first save lies between the lines dated 33 and 34 s: 33 to 35 s. The second one comes
        # after the last date: 34 to 35 s.
        self.assertEqual(waits.save_ranges(LOG), [(33.0, 35.0), (34.0, 35.0)])
        frames = [(24.5, 80.0), (32.9, 70.0), (33.5, 11.0), (34.9, 12.0), (35.1, 60.0)]
        self.assertEqual(waits.metrics(LOG, frames, window)["frame_max_after_save_ms"], 12.0)
        self.assertTrue(math.isnan(waits.metrics(LOG[:6], frames, window)["frame_max_after_save_ms"]))

    def test_click_to_world(self):
        m = waits.metrics(LOG, [(15.1, 30.0), (16.5, 45.0), (18.2, 99.0)], window)
        # The double click opened the world; the click made in it does not count.
        self.assertEqual((m["click_to_world_ms"], m["click_to_game_ms"]), (400.0, 900.0))
        self.assertEqual(m["frame_max_after_click_ms"], 45.0)  # after the very last click, for two seconds
        m = waits.metrics(LOG[6:], [(15.1, 30.0)], window)
        for k in ("click_to_world_ms", "click_to_game_ms", "frame_max_after_click_ms"):
            self.assertTrue(math.isnan(m[k]), k)

    def test_a_freeze_longer_than_the_range(self):
        # Dated at its end, half a second after the last second looked at; so is the one of a save.
        click = "demo outside a world at 21000 ms: 266:235"
        m = waits.metrics([click], [(20.9, 5.0), (23.5, 2500.0), (26.0, 2900.0)], window)
        self.assertEqual(m["frame_max_after_click_ms"], 2500.0)
        after_save = [(33.2, 5.0), (37.0, 2100.0), (39.0, 2000.0)]
        self.assertEqual(waits.metrics(LOG, after_save, window)["frame_max_after_save_ms"], 2100.0)
        # The window still decides what counts.
        self.assertEqual(waits.metrics(LOG, after_save, lambda t: t <= 36)["frame_max_after_save_ms"], 5.0)

    def test_changes_of_dimension(self):
        change = "singleplayer: minecraft:the_nether → minecraft:overworld at 800.5 71.0 -1600.5"
        self.assertEqual(waits.metrics(LOG + [change] * 2, [], window)["dimension_changes"], 2)
        for name in ("nether-portal-crossing", "end-portal-crossing"):
            sc = scenes.SCENES[name]
            self.assertEqual([scenes.crossings_missed(sc, {"dimension_changes": n}) for n in (3, 2, 0)], [0, 1, 3], name)
        self.assertEqual(scenes.crossings_missed(scenes.SCENES["plains12"], {"dimension_changes": 0}), 0)

    def test_packets_read_on_the_pool(self):
        m = waits.metrics(LOG, [], window)
        self.assertEqual([m[k] for k in ("pool_packets", "pool_wait_ms", "pool_wait_max_ms", "pool_read_ms")], [12.0, 0.25, 1.5, 0.7])

    def test_shown_in_the_table(self):
        with bench_dir() as t:
            log, frames = os.path.join(t, "client.log"), os.path.join(t, "images.txt")
            with open(log, "w", encoding="utf-8") as f:
                f.write("\n".join(LOG))
            with open(frames, "w", encoding="utf-8") as f:
                f.write("26000.0 4.0\n34500.0 12.5\n")
            text = scenes.table({"save": [scenes.analyse(log, frames, 25, 45)]})
        for row in ("| frame max ms | 12.500 |", "| frame max after a save ms | 12.500 |", "| click to world ms | 400 |",
                    "| worst tick:block_change_flush ms | 5.000 |", "| worst frame:packets ms | 6.000 |",
                    "| worst save:chunks ms | 2.500 |", "| packet wait for the pool max ms | 1.500 |"):
            self.assertIn(row, text)

    def test_the_client_still_writes_those_lines(self):
        for path, texts in {
            ("apps", "client", "src", "perf_log.rs"): ["s] slowest frame {}", "[perf] world entered at {:.0} ms", "[perf] in game at {"],
            ("apps", "client", "src", "frame_stages.rs"): ['"{:.3} ms = {}, client relight {:.3}"', '"{} {:.3}"', 'join(" + ")'],
            ("apps", "client", "src", "flow.rs"): ["demo outside a world at {:.0} ms: {step}"],
            ("crates", "rc-sim", "src", "tick_stages.rs"): ["s] server slowest tick {} (game time {}", '"{:.3} ms = {}, light {:.3}"'],
            ("crates", "rc-sim", "src", "save.rs"): [
                '"singleplayer: {}save: {written} chunks, snapshot {:.2} ms{}"', "singleplayer: save snapshot ms: {} (chunks of every dimension: prepare {:.2}, encode {:.2})", '"{name} {:.2}"'],
            ("crates", "rc-sim", "src", "dims.rs"): ['"singleplayer: {} → {} at {:.1} {:.1} {:.1}"'],
            # The connection closed before the exit: the network thread writes its line at its end.
            ("apps", "client", "src", "app_frame.rs"): ["self.close_connection();\n            std::process::exit(0);"],
        }.items():
            text = source(*path)
            for t in texts:
                self.assertIn(t, text, path[-1])


    def test_the_client_still_writes_the_line_of_the_pool(self):
        if "## FL-M8" not in source("docs", "perf.md"):
            self.skipTest("the network thread does not count its packets yet (FL-M8)")
        for t in ("network: {packets} large packets read on the pool, waited {:.3} ms on average and {:.3} ms at \\\n",
                  "most, read in {:.3} ms on average"):
            self.assertIn(t, source("crates", "rc-client", "src", "netstats.rs"))


def command_ticks(script):
    """(tick of the `enter`, command) of a `RUSTCRAFT_CMDTEST` script: a tick per step, n for `wn`."""
    tick, typed, out = 0, "", []
    for step in script.split("|"):
        tick += int(step[1:]) if re.fullmatch(r"w\d+", step) else 1
        if step.startswith("t"):
            typed = step[1:]
        elif step == "enter":
            out.append((tick, typed))
    return out


def seconds(tick):
    """Date of a tick of the world for a launch that enters it after 1 s (measured: 0.9 to 1.5 s)."""
    return 1 + tick / 20


class Staging(unittest.TestCase):
    """What a scene does happens inside its window, in the order it needs."""

    def inside(self, name, ticks):
        sc = scenes.SCENES[name]
        for t in ticks:
            # Half a second of margin at the start: the entry varies.
            self.assertGreaterEqual(seconds(t) + 0.5, sc["from"], name)
            self.assertLessEqual(seconds(t) + 0.5, sc["secs"] - 1, name)

    def test_every_wait_has_its_scene(self):
        names = scenes.SCENE_GROUPS["waits"]
        self.assertEqual(len(names), len(set(names)))
        # The other missions' groups hold those of the generation queue and of the disk reads.
        for n in ("particles-fresh-flight", "portal-items", "place-blocks-generating", "world-optimize-cancel", "join-lan-32"):
            self.assertIn(n, names)

    def test_particles_during_the_flight(self):
        flight, sc = scenes.SCENES["fresh-forest-rd16"], scenes.SCENES["particles-fresh-flight"]
        self.assertEqual({**sc, "env": None}, {**flight, "env": None})
        self.assertGreater(int(sc["env"]["RUSTCRAFT_PARTICLES_BENCH"]), 2048)  # count from which the pool took part

    def test_items_cross_one_by_one_after_the_first(self):
        ticks = [t for t, _ in command_ticks(scenes.SCENES["portal-items"]["cmd"])]
        self.assertEqual(len(ticks), 13)
        self.assertLess(seconds(ticks[0]) + 1, scenes.SCENES["portal-items"]["from"])
        # The first item's portal ticket (300 ticks) must be over: it would keep the chunks in memory.
        self.assertGreater(ticks[1] - ticks[0], 300)
        self.inside("portal-items", ticks[1:])
        self.assertTrue(all(b - a >= 10 for a, b in zip(ticks[1:], ticks[2:])))

    def test_crossings(self):
        steps = command_ticks(scenes.SCENES["nether-portal-crossing"]["cmd"])
        self.inside("nether-portal-crossing", [t for t, _ in steps])
        # In, out, in, out, in: back at the start line each time it leaves, never standing in the
        # portal it came out of (the player would not be let in again).
        self.assertEqual([c for _, c in steps], [f"tp @s ~ ~ ~{d}" for d in (6, 4, -4, -4, 4)])
        self.assertTrue(all(b - a > 40 for (a, _), (b, _) in zip(steps, steps[1:])))
        for name, block in (("end-portal-crossing", "end_portal"), ("end-gateway", "end_gateway")):
            steps = command_ticks(scenes.SCENES[name]["cmd"])
            self.assertEqual(steps[0][1], f"setblock ~ ~ ~3 minecraft:{block}")
            entries = [t for t, c in steps if c == "tp @s ~ ~ ~3"]
            self.assertEqual(len(entries), 2, name)
            self.inside(name, entries)

    def test_first_arrival_with_f3_open(self):
        (tick, command), = command_ticks(scenes.SCENES["f3-first-nether"]["cmd"])
        self.assertIn("minecraft:the_nether", command)
        self.inside("f3-first-nether", [tick])
        self.assertGreater(seconds(tick), 14)  # F3 opens 12 s after the arrival
        # The generator's lines are not among the default ones: without them nothing waits for it.
        with tempfile.TemporaryDirectory() as game:
            scenes.write_f3_entries(game, scenes.SCENES["f3-first-nether"]["f3_entries"])
            with open(os.path.join(game, "debug-profile.json"), encoding="utf-8") as f:
                self.assertEqual(json.load(f), {"custom": {"minecraft:chunk_generation_stats": "inOverlay"}})

    def test_blocks_placed_then_broken(self):
        for name in ("place-blocks", "place-blocks-generating"):
            sc = scenes.SCENES[name]
            presses = [(int(t), k) for t, d, k in (s.split(":") for s in sc["keys"].split(",")) if d == "+"]
            places = [t for t, k in presses if k == "key.mouse.right"]
            breaks = [t for t, k in presses if k == "key.mouse.left"]
            self.assertEqual([b - p for p, b in zip(places, breaks)], [5] * len(places), name)
            self.assertEqual(presses, sorted(presses), name)
            # The chat is closed before the first click, and the clicks reach the end of the window.
            self.assertGreater(places[0], command_ticks(sc["cmd"])[-1][0] + 20, name)
            self.assertLessEqual(seconds(places[0]), sc["from"], name)
            self.assertGreaterEqual(seconds(breaks[-1]) + 1, sc["secs"] - 1, name)
        # Around the player the model is generated, so the world shows before the clicks; up to the
        # render distance it is not, so chunks are generated during them.
        sc = scenes.SCENES["place-blocks-generating"]
        found = {n: (0, 0, 0) for n in ("plains", "forest")}
        radius = {r for *_, r in scenes.pregen_zones(found, {})[1:]}
        self.assertEqual((sc["at"], sc.get("world")), ("forest", None))
        self.assertEqual((radius, sc["rd"]), ({16}, 32))

    def test_screenshots_in_the_window(self):
        presses = [s.split(":") for s in scenes.SCENES["screenshot-f2"]["keys"].split(",")]
        self.assertEqual({k for _, _, k in presses}, {"key.keyboard.f2"})
        self.inside("screenshot-f2", [int(t) for t, d, _ in presses if d == "+"])

    def test_title_scripts(self):
        # Date of each step: 3 s, then the delay each one asks for (`~N:`, 10 ticks by default).
        def dates(name):
            tick, out = 60, {}
            for step in scenes.SCENES[name]["env"]["RUSTCRAFT_MENUCLICKS"].split(","):
                m = re.fullmatch(r"~(\d+):(.*)", step)
                out[m.group(2) if m else step] = tick / 20
                tick += int(m.group(1)) if m else 10
            return out

        for name in ("create-world-packs-0", "create-world-packs-30"):
            at, sc = dates(name), scenes.SCENES[name]
            self.assertLess(at[scenes.CREATE_DATA_PACKS] + 1, sc["from"])  # the screen is open for the whole window
            self.assertGreaterEqual(at["quit"], sc["secs"])
        at, sc = dates("world-optimize-cancel"), scenes.SCENES["world-optimize-cancel"]
        self.assertTrue(sc["from"] < at[scenes.OPTIMIZE_CANCEL] < sc["secs"] - 10)
        self.assertEqual(at[scenes.OPTIMIZE_CANCEL] - at[scenes.OPTIMIZE_NO_BACKUP], 1.0)

    def test_simulation_distances(self):
        for n in (8, 32):
            sc = scenes.SCENES[f"plains{n}-sim{n}"]
            self.assertEqual((sc["rd"], sc["opts"]), (n, {"simulationDistance": n}))


class PortalRoom(unittest.TestCase):
    """The room `prepare` builds in the Nether, block by block."""

    def test_closed_room_with_a_whole_frame(self):
        at, (x, y, z) = {}, (-31, 70, 45)
        for c in scenes.nether_portal_room(x, y, z):
            w = c.split()
            if w[0] == "setblock":
                at[tuple(map(int, w[1:4]))] = w[4]
                continue
            self.assertEqual(w[0], "fill")
            lo, hi = tuple(map(int, w[1:4])), tuple(map(int, w[4:7]))
            for bx in range(lo[0], hi[0] + 1):
                for by in range(lo[1], hi[1] + 1):
                    for bz in range(lo[2], hi[2] + 1):
                        shell = any(b in (l, h) for b, l, h in zip((bx, by, bz), lo, hi))
                        at[(bx, by, bz)] = w[7] if w[8:] != ["hollow"] or shell else "minecraft:air"
        camera = [at[(x, y + k, z)] for k in (0, 1)]
        self.assertEqual(camera, ["minecraft:air"] * 2)
        # Opening of 2 × 3, one block of it lit, a full obsidian ring around.
        opening = {(px, py): at[(px, py, z + 6)] for px in (x - 1, x) for py in range(y, y + 3)}
        self.assertEqual(sorted(opening.values()), ["minecraft:air"] * 5 + ["minecraft:fire"])
        ring = [(px, py) for px in range(x - 2, x + 2) for py in range(y - 1, y + 4) if (px, py) not in opening]
        self.assertEqual({at[(px, py, z + 6)] for px, py in ring}, {"minecraft:obsidian"})
        # Nothing between the camera and the portal; walls everywhere on the outside.
        self.assertTrue(all(at[(px, py, pz)] == "minecraft:air" for px in (x - 1, x) for py in (y, y + 1) for pz in range(z, z + 6)))
        lo = [min(p[i] for p in at) for i in range(3)]
        hi = [max(p[i] for p in at) for i in range(3)]
        holes = [p for p, b in at.items() if b in ("minecraft:air", "minecraft:fire") and any(v in (l, h) for v, l, h in zip(p, lo, hi))]
        self.assertEqual(holes, [])

    def test_the_two_new_views_are_generated_in_the_nether(self):
        found = {"plains": (800, None, -1600), "basalt": (160, 64, 320), "portal": (100, None, -200)}
        zones = scenes.pregen_zones(found, {"crowd": (1440, -1600)})
        for x, z in ((160, 320), (100, -200)):
            self.assertIn(("minecraft:the_nether", x >> 4, z >> 4, 16), zones)

    def test_written_for_the_parser(self):
        with bench_dir() as out:
            scenes.pack_files(argparse.Namespace(out=out))
            with open(os.path.join(out, "chat-commands", "prepare-portal-room.txt"), encoding="utf-8") as f:
                self.assertEqual(f.read().splitlines(), scenes.nether_portal_room(64, -60, 8))


class SilentServices(unittest.TestCase):
    def test_arguments(self):
        self.assertEqual(scenes.scene_args(scenes.SCENES["plains12"]), [])
        args = scenes.scene_args(scenes.SCENES["title-services-down"])
        given = dict(zip(args[::2], args[1::2]))
        self.assertEqual((given["--proxyHost"], given["--proxyPort"]), ("127.0.0.1", str(fixtures.PROXY_PORT)))
        # Same player file as without an account; a value the client takes for a token (16
        # characters at least) that says what it is.
        self.assertEqual(given["--uuid"], scenes.offline_uuid(scenes.NAME))
        self.assertGreaterEqual(len(given["--accessToken"]), 16)
        self.assertIn("no-account", given["--accessToken"])
        launch = source("apps", "client", "src", "launch.rs")
        for a in args[::2] + scenes.scene_args(scenes.SCENES["join-lan-32"])[::2]:
            self.assertIn(f'"{a[2:]}"', launch)

    def test_connection_taken_and_never_answered(self):
        with fixtures.SilentServer(0) as server:
            with socket.create_connection(("127.0.0.1", server.ports[0]), timeout=120) as s:
                s.sendall(b"\x05\x01\x00")
                s.setblocking(False)
                with self.assertRaises(BlockingIOError):  # still open, nothing to read
                    s.recv(1)
                s.setblocking(True)
                s.settimeout(120)  # anti-hang guard only
                server.__exit__()
                try:
                    end = s.recv(1)
                except OSError:
                    end = b""
                self.assertEqual(end, b"")  # cut at the end of the scene, without a byte


class DataPacks(unittest.TestCase):
    def test_added_next_to_the_packs_of_the_world(self):
        with bench_dir() as t:
            os.makedirs(os.path.join(t, "datapacks", "perf"))
            fixtures.write_data_packs(t, 30)
            names = sorted(os.listdir(os.path.join(t, "datapacks")))
            self.assertEqual((len(names), names[0]), (31, "perf"))
            with zipfile.ZipFile(os.path.join(t, "datapacks", names[30])) as z:
                self.assertIn("pack", json.loads(z.read("pack.mcmeta")))


class FakeClient:
    def __init__(self):
        self.running, self.killed = True, False

    def poll(self):
        return None if self.running else 0

    def kill(self):
        self.killed, self.running = True, False

    def wait(self, timeout=None):
        self.running = False
        return 0


class HostedWorld(unittest.TestCase):
    SCENE = {"at": "plains", "rd": 32, "secs": 60, "from": 30, "title": True, "host": 60}
    INFO = {"scenes": {"plains": {"dim": "minecraft:overworld", "pos": [0.5, 70.0, 0.5], "rot": [0.0, 15.0]}}, "sites": {}}

    def setUp(self):
        self.measured = {"cpu_ms": 1.0, "in_game_ms": 2800.0}

    def launch(self, t, published, on_client=lambda: None):
        """(result, launches) of the scene in the bench folder `t`: each launch is its command, the
        variables given to it and the process."""
        a = argparse.Namespace(exe=["rustcraft.exe"], label="lbl", samply=False, dry_run=False, size="1600x900",
                               connect="", env=[], fullscreen=False, sound_device="")
        model = os.path.join(t, "model")
        os.makedirs(model)
        nbt.write_dat(os.path.join(model, "level.dat"), {"Data": {"LevelName": (nbt.STRING, "perf")}})
        launches = []

        def popen(cmd, **kw):
            if launches:
                on_client()
            launches.append((cmd, kw["env"], FakeClient()))
            return launches[-1][2]

        with mock.patch.multiple(scenes, PERF=t, seed_cache=mock.DEFAULT, exe_cache_dir=mock.DEFAULT, cache_source=mock.DEFAULT,
                                 analyse=lambda *_: dict(self.measured), wait_published=lambda *_: published), \
                mock.patch.object(scenes.subprocess, "Popen", popen), mock.patch.object(scenes.time, "sleep"):
            scenes.seed_cache.return_value = "cache"
            try:
                return scenes.run_one(a, "join-lan-32", self.SCENE, self.INFO, 1), launches
            except OSError as e:
                return e, launches

    def test_the_client_joins_the_world_of_the_host(self):
        with bench_dir() as t:
            m, ((host, host_env, host_process), (client, env, _)) = self.launch(t, True)
            for game in ("game", "game-host"):
                players = os.listdir(os.path.join(t, game, "saves", "perf", "players", "data"))
                self.assertIn(scenes.offline_uuid(scenes.NAME) + ".dat", players, game)
            # Both stand at the view: the joining player's file is read from the host's world.
            self.assertEqual(len(players), 2)
        self.assertEqual(m, self.measured)
        self.assertIn(f"tpublish false {scenes.LAN_PORT}", host_env["RUSTCRAFT_CMDTEST"])
        self.assertEqual((host_env["RUSTCRAFT_SOLO"], host_env["RUSTCRAFT_LAN_AUTH"]), ("perf", "0"))
        self.assertNotIn("RUSTCRAFT_SOLO", env)
        self.assertEqual(client[-2:], ["--quickPlayMultiplayer", f"127.0.0.1:{scenes.LAN_PORT}"])
        self.assertNotEqual(host[2], client[2])  # two player names
        self.assertNotEqual(host_env["RUSTCRAFT_GAME_DIR"], env["RUSTCRAFT_GAME_DIR"])
        self.assertTrue(host_process.killed)

    def test_a_pass_whose_client_was_refused_is_left_out(self):
        self.measured = {"cpu_ms": 1.0, "in_game_ms": float("nan")}
        with bench_dir() as t:
            m, launches = self.launch(t, True)
        self.assertEqual((m, len(launches)), ({}, 2))
        # Scenes without a host keep their pass: some never enter a world.
        self.assertFalse(scenes.host_refused({}, self.measured))

    def test_nothing_is_measured_without_the_host(self):
        with bench_dir() as t:
            m, launches = self.launch(t, False)
        self.assertEqual((m, len(launches)), ({}, 1))
        self.assertTrue(launches[0][2].killed)

    def test_the_host_never_outlives_a_client_that_cannot_start(self):
        def fail():
            raise OSError("no more processes")
        with bench_dir() as t:
            m, launches = self.launch(t, True, fail)
        self.assertIsInstance(m, OSError)
        self.assertTrue(launches[0][2].killed)


if __name__ == "__main__":
    unittest.main()
