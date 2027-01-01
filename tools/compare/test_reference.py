"""Reference server tests (`python -I tools/compare/test_reference.py`): what is refused before the
game starts and, with the official game installed, that two runs give the same bytes, in any order of
the scenes, and that a mistake in a scene is reported (skipped without it)."""

import contextlib
import io
import re
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import reference  # noqa: E402

oracle = reference.oracle

# Every door of the randomness and the clock, seen in blocks and positions.
DOORS = (
    """
distance 3
tp @a 8 -60 8
load -1 -1 1 1
region 0 -60 0 15 -58 15
"""
    + "".join(f'summon minecraft:pig {x}.5 -60 4.5 {{Tags:["pen"]}}\n' for x in range(8))
    + """
summon minecraft:armor_stand 6.5 -60 4.5 {Tags:["far"]}
# The generators of a thread, then the list shuffles.
spreadplayers 8 8 1 6 false @e[tag=far]
tp @e[tag=pen,sort=random,limit=4] 12 -60 12
# One second is 20 ticks.
stopwatch create test:watch
settle 18
execute if stopwatch test:watch 1.. run setblock 0 -60 0 minecraft:stone
tick 1
execute if stopwatch test:watch 1.. run setblock 0 -60 0 minecraft:stone
tick 1
execute if stopwatch test:watch 1.. run setblock 0 -60 0 minecraft:stone
tick 3
"""
)
# What only the player's own tick does: it picks up the item at its feet, its statistics count the time,
# it gets hungry, and is fed in peaceful every 10 ticks counted from the end of `load`.
PLAYER = """
distance 3
tp @a 8 -60 8
gamemode survival @a
load -1 -1 1 1
region 0 -60 0 0 -60 4
scoreboard objectives add awake minecraft.custom:minecraft.time_since_rest
scoreboard objectives add food food
scoreboard objectives add before dummy
effect give @a minecraft:hunger 100 255
summon minecraft:item 8 -60 8 {Item:{id:"minecraft:stick"},PickupDelay:5,Tags:["stick"]}
tick 3
execute if entity @e[tag=stick] run setblock 0 -60 0 minecraft:stone
tick 7
execute unless entity @e[tag=stick] if entity @a[nbt={Inventory:[{id:"minecraft:stick"}]}] run setblock 0 -60 1 minecraft:stone
execute if entity @a[scores={awake=5..}] run setblock 0 -60 2 minecraft:stone
tick 200
execute if entity @a[scores={food=..19}] run setblock 0 -60 0 minecraft:gold_block
effect clear @a
difficulty peaceful
execute as @a run scoreboard players operation @s before = @s food
tick 9
execute as @a if score @s food = @s before run setblock 0 -60 3 minecraft:stone
tick 1
execute as @a if score @s food > @s before run setblock 0 -60 4 minecraft:stone
tick 1
"""
# What a client sends: a fall of 4 blocks, a loaf eaten, a death and the way back.
CLIENT = """
distance 3
gamerule respawn_radius 0
tp @a 8.5 -56 8.5
gamemode survival @a
load -1 -1 1 1
watch player
region 0 -60 0 0 -60 0
tick 1
client move 8.5 -58 8.5 air
tick 1
client move 8.5 -60 8.5 ground
client look 90 45
tick 1
give @a bread
effect give @a minecraft:hunger 1 255
tick 20
client use main
tick 33
kill @a
tick 1
client respawn
tick 2
"""
# A natural world, in which the chunks met on the way are generated during the scene.
WILD = (
    """
distance 3
time set midnight
tp @a 0 100 0
load -1 -1 1 1
region 0 60 0 15 70 15
# The game saves the mobs of a trial spawner in one of Java's small fixed sets.
"""
    + "".join(f"summon minecraft:armor_stand 4 101 4 {{UUID:[I;0,0,0,{n}],NoGravity:1b}}\n" for n in range(1, 13))
    + f"""
setblock 4 100 4 minecraft:trial_spawner{{current_mobs:[{",".join(f"[I;0,0,0,{n}]" for n in range(1, 13))}]}}
tick 30
execute if data block 4 100 4 current_mobs[11] run setblock 0 70 0 minecraft:gold_block
# Recorded before the chunk goes, which it does in the very tick its player leaves.
tick 1
tp @a 200 100 200
tick 30
advancement grant @a only minecraft:story/root
"""
)
# A primer lit by an explosion burns for 10 ticks and a draw below 20 (`compare_probe_tests.rs` asks
# the same of Rustcraft).
IMPOSED = "distance 3\ntp @a 8 -60 8\nload -1 -1 1 1\nregion 0 -60 0 0 -60 0\n" + "".join(
    f"random {value}\nsetblock 8 -60 8 minecraft:tnt\nsummon minecraft:tnt 7.5 -60 8.5 {{fuse:1}}\ntick 40\n"
    for value in ("min", "mid", "max")
)
KINDS = HERE / "scenes/entities/every-kind.txt"
MISTAKE = "settle 1\nsummon minecraft:no_such_animal\n"


def game_installed() -> bool:
    try:
        mc = oracle.game_dir()
        oracle.java(mc)
        return all(Path(p).is_file() for p in oracle.classpath(mc, oracle.game_version()))
    except (OSError, SystemExit):
        return False


def files(folder: Path) -> dict[str, bytes]:
    # The lock of a world is the game's, not the world's.
    return {
        f.relative_to(folder).as_posix(): f.read_bytes()
        for f in folder.rglob("*")
        if f.is_file() and f.name != "session.lock"
    }


class InFolder(unittest.TestCase):
    def setUp(self):
        reference.TARGET.mkdir(parents=True, exist_ok=True)
        folder = tempfile.TemporaryDirectory(dir=reference.TARGET)
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)

    def write(self, name: str, text: str) -> Path:
        path = self.dir / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path


class Refused(InFolder):
    def test_scene_without_a_world(self):
        with self.assertRaisesRegex(SystemExit, "no world there"):
            list(reference.play(self.dir, [self.write("a.txt", "tick 1")], self.dir / "out"))
        self.assertFalse((self.dir / "out").exists())

    def test_missing_scene(self):
        with self.assertRaisesRegex(SystemExit, "no such scene"):
            reference.scene_list([self.dir / "none.txt"], self.dir, None)

    def test_two_scenes_with_the_same_record(self):
        scenes = [self.write("a/clock.txt", ""), self.write("b/clock.txt", "")]
        with self.assertRaisesRegex(SystemExit, "same record"):
            reference.scene_list(scenes, self.dir, None)

    def test_generation_over_a_folder(self):
        with self.assertRaisesRegex(SystemExit, "exists already"):
            reference.main(["gen", str(self.dir)])


class SceneList(InFolder):
    def test_the_script_before_comes_first(self):
        scene, before = self.write("clock.txt", ""), self.write("before.txt", "")
        line = reference.scene_list([scene], self.dir / "out", before)
        self.assertEqual(
            line.rstrip("\n").split("\t"),
            list(map(str, [self.dir / "out/clock.txt", self.dir / "out/worlds/clock", before.resolve(), scene.resolve()])),
        )

    def test_scenes_of_the_repository(self):
        words = {"region": 6, "load": 4, "seed": 1, "nextid": 1, "settle": 1, "tick": 1, "wait": 1, "distance": 1}
        scenes = [*(HERE / "scenes").rglob("*.txt"), *(reference.ROOT / "tools/testmap/scenarios-blocks").glob("*.txt")]
        self.assertGreater(len(scenes), 24)
        for scene in scenes:
            for line in scene.read_text(encoding="utf-8").splitlines():
                word, *rest = line.split() or ["#"]
                if word in words:
                    with self.subTest(scene=scene.name, line=line):
                        self.assertEqual(len(rest), words[word])
                        self.assertTrue(all(re.fullmatch(r"-?\d+", n) for n in rest))
                elif word == "random":
                    with self.subTest(scene=scene.name, line=line):
                        self.assertIn(rest, [["min"], ["mid"], ["max"], ["drawn"]])


class Game(InFolder):
    def test_a_game_which_dies_leaves_no_half_record(self):
        def dies(log, *args, scenes, guest):
            for line in scenes.splitlines():
                Path(line.split("\t")[0]).write_text("0 b 0 0 0 minecraft:air\n")
            yield ["scene", str(self.dir / "out/whole.txt"), "ok", "1", "0.10"]
            raise SystemExit("the reference failed")

        self.write("world/level.dat", "")
        scenes = [self.write("whole.txt", "tick 1"), self.write("half.txt", "tick 1")]
        with mock.patch.object(reference, "run", dies), self.assertRaisesRegex(SystemExit, "failed"):
            list(reference.play(self.dir / "world", scenes, self.dir / "out"))
        self.assertEqual([path.name for path in (self.dir / "out").iterdir()], ["whole.txt"])

    def test_a_build_left_without_its_files_is_built_again(self):
        done = mock.Mock(returncode=0)
        with mock.patch.object(reference, "TARGET", self.dir), mock.patch.object(subprocess, "run", return_value=done) as started:
            built = reference.build("java", "game.jar")
            self.assertEqual(reference.build("java", "game.jar"), built)
            self.assertEqual(started.call_count, 2)
            (built / "agent.jar").unlink()
            (built / "base/java").mkdir(parents=True)
            self.assertEqual(reference.build("java", "game.jar"), built)
        self.assertEqual(started.call_count, 4)
        self.assertEqual([path.name for path in built.iterdir()], ["agent.jar"])

    def test_a_game_which_hangs_is_stopped(self):
        hung = subprocess.Popen([sys.executable, "-c", "input()"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.addCleanup(hung.stdin.close)
        self.addCleanup(hung.stdout.close)
        self.assertEqual(list(reference.lines_until(hung, 0)), [])
        self.assertNotEqual(hung.wait(), 0)


@unittest.skipUnless(game_installed(), "the official game is not installed")
class Repeatable(InFolder):
    def play(self, world: Path, scenes: list[Path], out: str, keep: bool = False) -> dict[str, bool]:
        return {name: passed for name, passed, _, _ in reference.play(world, scenes, self.dir / out, keep=keep)}

    def generate(self, name: str, preset: str) -> Path:
        world = self.dir / name
        with contextlib.redirect_stdout(io.TextIOWrapper(io.BytesIO())):
            reference.main(["gen", str(world), *f"--seed 1234 --preset {preset} --chunks 0 0 1 1".split()])
        return world

    def test_same_bytes_in_any_order(self):
        world, again = self.generate("one", "minecraft:normal"), self.generate("two", "minecraft:normal")
        self.assertEqual(files(world), files(again))
        order = world.with_name("one.order").read_text().splitlines()
        self.assertGreaterEqual(len(order), 4)
        self.assertRegex(order[0], r"^minecraft:overworld -?\d+ -?\d+$")
        self.assertEqual(order, again.with_name("two.order").read_text().splitlines())

        first, second = self.write("first.txt", WILD), self.write("second.txt", WILD)
        self.assertEqual(self.play(world, [first, second], "a", keep=True), {"first": True, "second": True})
        # Another start, one scene alone.
        self.assertEqual(self.play(world, [second], "b", keep=True), {"second": True})
        records = [self.dir / place for place in ("a/first.txt", "a/second.txt", "b/second.txt")]
        self.assertIn(" e minecraft:", records[0].read_text())
        self.assertIn("\n60 e ", records[0].read_text())
        self.assertIn(" b 0 70 0 minecraft:gold_block\n", records[0].read_text())
        for record in records[1:]:
            self.assertEqual(records[0].read_bytes(), record.read_bytes())
        worlds = [files(self.dir / place) for place in ("a/worlds/first", "a/worlds/second", "b/worlds/second")]
        self.assertTrue(any(name.endswith(".json") and b"2026-06-15" in data for name, data in worlds[0].items()))
        for other in worlds[1:]:
            self.assertEqual(worlds[0].keys(), other.keys())
            self.assertEqual([name for name in worlds[0] if worlds[0][name] != other[name]], [])

    def test_doors_of_the_randomness_clock_and_mistakes(self):
        world = self.generate("flat", "minecraft:flat")
        doors, mistake = self.write("doors.txt", DOORS), self.write("mistake.txt", MISTAKE)
        silent, value = self.write("silent.txt", "tick 1\n"), self.write("value.txt", "random low\n")
        unknown = self.write("unknown.txt", "client jump\n")
        played = {}
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors), self.assertRaisesRegex(SystemExit, "failed"):
            for name, passed, _, _ in reference.play(world, [mistake, silent, value, unknown, doors], self.dir / "a"):
                played[name] = passed
        # The mistake is told, with its place, and the scenes after it are played all the same.
        self.assertEqual(played, {"mistake": False, "silent": False, "value": False, "unknown": False, "doors": True})
        self.assertIn("mistake.txt, line 2, summon minecraft:no_such_animal", errors.getvalue())
        self.assertIn("records nothing", errors.getvalue())
        self.assertIn("value.txt, line 1, random low: ", errors.getvalue())
        self.assertIn("unknown.txt, line 1, client jump: ", errors.getvalue())
        self.assertFalse((self.dir / "a/mistake.txt").exists())
        self.assertFalse((self.dir / "a/silent.txt").exists())
        self.assertFalse((self.dir / "a/worlds").exists())

        player = self.write("player.txt", PLAYER)
        imposed = self.write("imposed.txt", IMPOSED)
        client = self.write("client.txt", CLIENT)
        passed = {"player": True, KINDS.stem: True, "client": True, "imposed": True, "doors": True}
        self.assertEqual(self.play(world, [player, KINDS, client, imposed, doors], "b"), passed)
        self.assertEqual(self.play(world, [KINDS], "c"), {KINDS.stem: True})
        kinds = (self.dir / "b" / f"{KINDS.stem}.txt").read_bytes()
        self.assertEqual(kinds, (self.dir / "c" / f"{KINDS.stem}.txt").read_bytes())
        self.assertGreater(len(set(re.findall(rb" e (\S+)", kinds))), 130)
        lived = (self.dir / "b/player.txt").read_text()
        for change in (
            "4 b 0 -60 0 minecraft:stone",
            "11 b 0 -60 1 minecraft:stone",
            "11 b 0 -60 2 minecraft:stone",
            "211 b 0 -60 0 minecraft:gold_block",
            "220 b 0 -60 3 minecraft:stone",
            "221 b 0 -60 4 minecraft:stone",
        ):
            self.assertIn(f"\n{change}\n", lived)

        does = [dict(zip(w[2::2], w[3::2])) for w in map(str.split, (self.dir / "b/client.txt").read_text().splitlines()) if w[1] == "p"]
        self.assertEqual([p["health"] for p in does[:4]], ["41a00000"] * 3 + ["41980000"])
        self.assertEqual([does[3][name] for name in ("yaw", "pitch", "ground")], ["42b40000", "42340000", "true"])
        self.assertEqual([p["using"] for p in (does[24], does[56])], ["31", "0"])
        self.assertIn("0=minecraft:bread*1~0", does[23]["items"])
        self.assertEqual(does[56]["items"], "none")
        self.assertEqual(does[57]["said"], "died:death.attack.genericKill(AgentS6)|chat:death.attack.genericKill(AgentS6)")
        self.assertEqual([p["health"] for p in does[57:]], ["00000000", "41a00000", "41a00000"])

        lit = re.findall(r"^(\d+) e minecraft:tnt ", (self.dir / "b/imposed.txt").read_text(), re.MULTILINE)
        burnt = [sum(40 * i < int(tick) <= 40 * (i + 1) for tick in lit) for i in range(3)]
        self.assertEqual([ticks - burnt[0] for ticks in burnt], [0, 10, 19])

        record = (self.dir / "a/doors.txt").read_text()
        self.assertEqual(record, (self.dir / "b/doors.txt").read_text())
        # Placed when the clock says one second, after the second tick: seen by the third.
        self.assertIn("\n3 b 0 -60 0 minecraft:stone\n", record)
        self.assertGreaterEqual(len(re.findall(r"^1 e minecraft:pig ", record, re.MULTILINE)), 8)

    def test_open_to_players(self):
        world = self.generate("flat", "minecraft:flat")
        with socket.socket() as free:
            free.bind(("127.0.0.1", 0))
            port = free.getsockname()[1]
        words = reference.run(self.dir / "java.log", "serve", world, port, 600)
        with contextlib.closing(words):
            self.assertIn(["listening", str(port)], words)
            with socket.create_connection(("127.0.0.1", port), timeout=60) as asks:
                asks.sendall(hello(0, port, 1) + packet(0))
                protocol = int(re.search(rb'"protocol":(\d+)', received(asks))[1])
            with socket.create_connection(("127.0.0.1", port), timeout=60) as enters:
                enters.sendall(hello(protocol, port, 2) + packet(0, text("Guest"), bytes(16)))
                # The size from which packets are compressed, once the login is over; then the player let in.
                self.assertEqual(received(enters)[0], 3)
                answer = received(enters)
                self.assertEqual(answer[0], 2)
                self.assertIn(b"Guest", answer)
        # Left alone, it closes the world once the time is over, without an error.
        self.assertEqual(list(reference.run(self.dir / "java.log", "serve", world, port, 1))[-1], ["listening", str(port)])


# The few packets a client starts with.


def varint(n: int) -> bytes:
    out = bytearray()
    while n > 127:
        out.append(n & 127 | 128)
        n >>= 7
    return bytes([*out, n])


def text(value: str) -> bytes:
    return varint(len(value)) + value.encode()


def packet(number: int, *fields: bytes) -> bytes:
    body = varint(number) + b"".join(fields)
    return varint(len(body)) + body


def hello(protocol: int, port: int, intention: int) -> bytes:
    return packet(0, varint(protocol), text("127.0.0.1"), port.to_bytes(2, "big"), varint(intention))


def received(peer: socket.socket) -> bytes:
    """The next packet, without its length."""

    def exactly(count: int) -> bytes:
        data = b""
        while len(data) < count:
            if not (part := peer.recv(count - len(data))):
                raise EOFError("closed by the server")
            data += part
        return data

    length = shift = 0
    while True:
        byte = exactly(1)[0]
        length |= (byte & 127) << shift
        shift += 7
        if byte < 128:
            return exactly(length)


if __name__ == "__main__":
    unittest.main()
