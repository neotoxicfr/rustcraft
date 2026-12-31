"""The installed official game as a reference: it plays scenes, generates chunks or serves a world,
without window, account, download or dedicated server (development tool, `tools/compare/README.md`).

    python -I tools/compare/reference.py gen WORLD [--seed 1] [--preset minecraft:flat] [--no-structures]
                                             [--dimension minecraft:overworld] [--chunks X0 Z0 X1 Z1]
                                             [--from OLD]
        creates WORLD, or goes on with a copy of the world OLD (its seed and settings; a folder, or a name in
        OLD_WORLDS, made by `tools/extractor/reference/old_worlds.py`), and generates the box of chunks; the order in which the game decorated them, a
        `dimension x z` line each, goes to WORLD.order
    python -I tools/compare/reference.py scene WORLD SCENE... --out FOLDER [--before SCENE] [--keep] [--guest PROGRAM]
        plays each scene in its own copy of WORLD, all in one start of the game; FOLDER receives
        NAME.txt for each scene and the game's log, java.log. --before: a script played first in each
        copy; --keep: the copies are saved and stay in FOLDER/worlds
    python -I tools/compare/reference.py serve WORLD [--port 25599] [--seconds 60]
        opens WORLD itself to players, in offline mode, on 127.0.0.1 only

A scene is a text file, one step a line, `#` for a comment; what is not a word below is a command of
the game, run by the server (`/tick`, `/seed`: with their slash). A step which cannot be read fails the
scene, whose record is then removed. The player (creative) must be sent near the scene, or its chunks
do not tick. It lives as on any server (it picks up items, gets hungry, pushes what it touches...), in a
single player world, but its client only accepts teleports and does what `client` says: without it the
player stays where it was put, even in the air, and once dead stays dead.

    distance N                view and simulation distances, in chunks; 12 without this word. Each chunk
                              which ticks draws from its level's generator: two sides to compare must
                              have the same distance
    load X0 Z0 X1 Z1          waits, the world standing still, for these chunks to tick, then puts the
                              randomness back to a known state
    region X0 Y0 Z0 X1 Y1 Z1  box of blocks to record, in the player's dimension; recorded at once.
                              A scene without it fails, unless --keep keeps its world
    seed N                    seed of the next generator created (the following ones: N + 1, N + 2...)
    nextid N                  number of the next entity
    random min (or mid, max)  every draw of the levels and of the player gives its lowest value, the middle
                              or the highest, until `random drawn`: 0, N/2 or N-1 for an integer below N;
                              0, 1/2 or just under 1; false, true or true; -2, 0 or 2 for a Gaussian. The
                              entities keep drawing from their own generators. Two sides which do not draw
                              in the same order then only differ by their rules
    watch player              the player itself is recorded too, from here on
    client WHAT               what the player's client sends before the next tick, once it has accepted the
                              teleport it was sent, in the order of the lines (HAND: main or off; FACE:
                              down, up, north, south, west or east):
                                move X Y Z ground|air     its position; the world's owner is believed, how
                                                          fast it falls is up to the scene
                                look YAW PITCH            where it looks
                                use HAND                  uses the item held
                                release                   stops using it
                                click X Y Z FACE HAND     uses a block, in the middle of its face
                                dig X Y Z FACE start|abort|stop   mines a block
                                sprint|sneak on|off       starts or stops running, holds or lets go of sneak
                                glide                     opens the elytra
                                wake                      leaves the bed
                                respawn                   leaves the death screen
    guest NAME join           a player comes by the network. Its client is Rustcraft's, played step by step
                              (`crates/rc-client/examples/scripted.rs`): both sides of a comparison are asked
                              the same things. It comes into the world with the next tick
    guest NAME walk DX DY DZ  from the next tick on, it moves by so much a tick, whatever stands in its way;
                              `0 0 0` stops it
    guest NAME ground 0       it says it stands on nothing any more (a jump if it goes up), until ground 1
    guest NAME look YAW PITCH, keys N (the bits of the keys held), sprint 1 (or 0)
    guest NAME leave
    settle N                  N ticks, not recorded
    tick N (or wait N)        N ticks, recorded

What a player does with things (`DataScenes.java`), as its client would send it:

    useon X Y Z               clicks the block, the main hand first
    use main (or off)         uses what this hand holds
    interact K                clicks the K-th entity created by the draw
    break X Y Z               breaks the block
    put SLOT ITEM [COUNT]     this item in this slot of the open menu
    click SLOT BUTTON MODE    clicks the slot
    button N                  presses the button of the menu (a recipe, an offer of enchantment)
    rename TEXT               the text of the anvil
    close                     closes the menu
    xpseed N                  seed of the player's enchantments
    bob X Y Z                 its bobber at rest there, with a generator of its own drawn from the level's
    bite N                    waits for a bite, N ticks at most, and says how long it waited

and what is written of it, a line `TICK t SUBJECT CASE FIRST LAST TEXT` each:

    rolls SUBJECT CASE N | STEP ; STEP...
                              the same steps for N draws, from the seeds 1 to N (`%n` in a step): what came into the
                              world each time (items, experience, entities), which is then taken away. One line
                              for the draws in a row which gave the same
    states SUBJECT N FIRST LAST | STEP ; STEP...
                              the same with N draws for each state of the blocks FIRST to LAST (`%s` in a step)
    show [SUBJECT CASE]       the slots of the menu, its numbers, the stack held by the cursor and by the hand, the
                              level of experience. Without a subject, at the end of the text of the draw
    read X Y Z                the data of the block, at the end of the text of the draw
    contents SUBJECT CASE X Y Z
                              the data of the block
    drawn                     the next number of the level's generator: both sides have drawn as many times

A scene of `scenes/` may also hold lines `every WHAT`, which `made.py` replaces by one line for each recipe,
loot table, enchantment... of the installed game.

A record is a line per change of a block, `TICK b X Y Z STATE`, and per entity (players aside) and
tick, `TICK e KIND id N pos X Y Z mot X Y Z rot YAW PITCH ground BOOL hp HEALTH rng STATE`: numbers as
the bits of the game's own, and the state of the entity's generator after the tick. The player's line,
`TICK p NAME VALUE NAME VALUE...`, holds its place, health, food, air, fire, frost, fall, bed, experience,
effects (`ID:AMPLIFIER:TICKS`), items (`SLOT=ID*COUNT~DAMAGE`), respawn point, the time of day and what the
tick showed it (`chat:`, `bar:` above the hotbar, `died:` on the death screen; the keys of the texts).
With guests, a line per packet too, recorded tick or not, `TICK n GUEST WAY PHASE TYPE BYTES`: `<` for the
server's, sent during the tick, `>` for the client's, taken in at its start.

Two runs give the same bytes: seeds, dates, clock and orders are fixed (`tools/compare/README.md`),
and a tick only starts when the work of the one before is over. A scene gives the same record alone or
among others. `serve` follows the real clock, with the game's threads: two runs of it differ.
Game folder, version and Java: as `tools/extractor/datafix_oracle/oracle.py`. One start of the game
at a time, as it takes up to 3 GB: the next one waits for the file `RUSTCRAFT_JAVA_LOCK` names, or
`target/compare/java.lock`.
"""

import argparse
import contextlib
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/extractor/datafix_oracle"))
import oracle  # noqa: E402

try:
    import msvcrt
except ImportError:
    import fcntl

SOURCES = [ROOT / "tools/extractor/reference" / name for name in ("FixedSeeds.java", "RefServer.java", "DataScenes.java")]
TARGET = ROOT / "target/compare"
OLD_WORLDS = Path(os.environ.get("RUSTCRAFT_OLD_WORLDS") or Path(os.environ.get("LOCALAPPDATA", "."), "rustcraft-re", "old-worlds"))
MARK = "[ref]\t"
# A game which hangs must not hold an unattended run for ever.
LIMIT = 1800


def installed() -> tuple[str, str]:
    """Java and the class path of the installed game."""
    mc = oracle.game_dir()
    return oracle.java(mc), os.pathsep.join(oracle.classpath(mc, oracle.game_version()))


def fingerprint(java: str, classpath: str) -> str:
    """What a record depends on besides its world and its scripts: the game, how it is started, the server."""
    digest = hashlib.sha256("\0".join(command(java, classpath, Path("built"))).encode())
    for source in SOURCES:
        digest.update(source.read_text(encoding="utf-8").encode())
    return digest.hexdigest()[:16]


@contextlib.contextmanager
def alone():
    """Waits until no other reference server runs on this machine, or none which shares the lock."""
    path = Path(os.environ.get("RUSTCRAFT_JAVA_LOCK") or TARGET / "java.lock")
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "a+b") as lock:
        waits = False
        while not taken(lock):
            if not waits:
                print(f"waiting for another start of the game ({path})", flush=True)
            waits = True
            time.sleep(1)
        # Closing the file, or dying, gives it back.
        yield


def taken(lock) -> bool:
    try:
        if os.name == "nt":
            lock.seek(0)
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return False
    return True


def build(java: str, classpath: str) -> Path:
    """Folder of the compiled reference server, compiled once per version of its sources and the game."""
    built = TARGET / "java" / fingerprint(java, classpath)
    # The archive is written last. A build cache which only keeps cargo's files brings back the folders empty.
    if (built / "agent.jar").is_file():
        return built
    shutil.rmtree(built, ignore_errors=True)
    built.parent.mkdir(parents=True, exist_ok=True)
    fresh = Path(tempfile.mkdtemp(dir=built.parent))
    try:
        compiler = [java, "-m", "jdk.compiler/com.sun.tools.javac.Main", "-proc:none", "-nowarn", "-XDsuppressNotes", "-d", str(fresh)]
        if subprocess.run([*compiler, "-cp", classpath, *map(str, SOURCES)]).returncode:
            raise SystemExit("the reference server does not build with this game and this Java")
        if subprocess.run([java, "-cp", str(fresh), "FixedSeeds", str(fresh / "base")]).returncode:
            raise SystemExit("the reference server does not know this Java")
        # The agent's classes are found on the class path, with the server's.
        with zipfile.ZipFile(fresh / "agent.jar", "w") as jar:
            jar.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nPremain-Class: FixedSeeds\n\n")
        try:
            fresh.rename(built)
        except OSError:
            # Another run has just built the same.
            if not (built / "agent.jar").is_file():
                raise
    finally:
        shutil.rmtree(fresh, ignore_errors=True)
    return built


def command(java: str, classpath: str, built: Path, *args) -> list[str]:
    return [
        java,
        "-Xmx3G",
        # The same hash code for all objects: Java's own, drawn at each start, orders the game's maps and
        # sets of objects which have none (chunks to decorate, recipes used by a furnace...).
        "-XX:+UnlockExperimentalVMOptions",
        "-XX:hashCode=2",
        f"--patch-module=java.base={built / 'base'}",
        "-Duser.timezone=UTC",
        "-Duser.language=en",
        "-Duser.country=US",
        f"-javaagent:{built / 'agent.jar'}",
        "-cp",
        str(built) + os.pathsep + classpath,
        "RefServer",
        *map(str, args),
    ]


def run(log: Path, *args, scenes: str = "", limit: float = LIMIT, guest: Path | None = None):
    """Runs the reference server; gives each line it reports, as its words, and fails if it does."""
    java, classpath = installed()
    # The game writes a folder of logs where it runs.
    work = TARGET / "run"
    work.mkdir(parents=True, exist_ok=True)
    log.parent.mkdir(parents=True, exist_ok=True)
    with alone(), tempfile.TemporaryFile("w+", encoding="utf-8", dir=TARGET) as given, open(log, "w", encoding="utf-8") as kept:
        given.write(scenes)
        given.seek(0)
        built = build(java, classpath)
        with subprocess.Popen(
            command(java, classpath, built, *args),
            cwd=work,
            env=os.environ | ({"REFERENCE_GUEST": str(guest.resolve())} if guest else {}),
            stdin=given,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            encoding="utf-8",
            errors="replace",
        ) as game:
            try:
                for line in lines_until(game, limit):
                    kept.write(line)
                    if line.startswith(MARK):
                        yield line.rstrip("\n").split("\t")[1:]
                code = game.wait()
            finally:
                game.kill()
    if code:
        raise SystemExit(f"the reference failed (code {code}): see {log}")


def lines_until(game: subprocess.Popen, limit: float):
    """Lines of the game's output; the game is stopped once the limit, in seconds, is over."""
    stop = threading.Timer(limit, game.kill)
    stop.start()
    try:
        yield from game.stdout
    finally:
        stop.cancel()


def scene_list(scenes: list[Path], out: Path, before: Path | None) -> str:
    """What the server reads: a line per scene, its record, its copy of the world and its scripts."""
    names = {}
    for scene in scenes:
        if not scene.is_file():
            raise SystemExit(f"{scene}: no such scene")
        if (other := names.setdefault(scene.stem, scene)) is not scene:
            raise SystemExit(f"{scene} and {other} would write the same record")
    head = [before.resolve()] if before else []
    return "".join(
        "\t".join(map(str, [out / f"{name}.txt", out / "worlds" / name, *head, scene.resolve()])) + "\n"
        for name, scene in names.items()
    )


def play(world: Path, scenes: list[Path], out: Path, before: Path | None = None, keep: bool = False, guest: Path | None = None):
    """Plays the scenes; gives (name, passed, ticks, seconds) for each. `guest`: the program of the guests' clients."""
    if not (world / "level.dat").is_file():
        raise SystemExit(f"{world}: no world there")
    out = out.resolve()
    listed = scene_list(scenes, out, before)
    # Of an earlier run, perhaps interrupted.
    shutil.rmtree(out / "worlds", ignore_errors=True)
    (out / "worlds").mkdir(parents=True)
    # A scene cut short leaves no record: it would pass for a whole one.
    unfinished = {out / f"{scene.stem}.txt" for scene in scenes}
    for record in unfinished:
        record.unlink(missing_ok=True)
    try:
        for word, *rest in run(out / "java.log", "scene", world.resolve(), *(["keep"] if keep else []), scenes=listed, guest=guest):
            if word == "error":
                print(*rest, file=sys.stderr)
            elif word == "scene":
                record, state, ticks, seconds = rest
                if state == "ok":
                    unfinished.discard(Path(record))
                yield Path(record).stem, state == "ok", int(ticks), float(seconds)
    finally:
        for record in unfinished:
            record.unlink(missing_ok=True)
        if not keep:
            shutil.rmtree(out / "worlds", ignore_errors=True)


def generate(worlds: dict[Path, argparse.Namespace], log: Path) -> None:
    """Makes worlds, each as `gen` is asked for it, in one start of the game."""
    listed = ""
    for world, a in worlds.items():
        if world.exists():
            raise SystemExit(f"{world} exists already")
        world.parent.mkdir(parents=True, exist_ok=True)
        preset = a.preset
        if old := old_world(a):
            shutil.copytree(old, world, ignore=shutil.ignore_patterns("session.lock"))
            preset = "-"
        listed += "\t".join(map(str, [world.resolve(), a.seed, preset, str(a.structures).lower(), a.dimension, *a.chunks])) + "\n"
    unfinished = {world.resolve() for world in worlds}
    try:
        for word, *rest in run(log, "gen", scenes=listed):
            print(word, *rest, flush=True)
            if word == "world" and rest[1] == "ok":
                unfinished.discard(Path(rest[0]))
    finally:
        # Half a world would pass for a whole one.
        for world in unfinished:
            shutil.rmtree(world, ignore_errors=True)


def old_world(a: argparse.Namespace) -> Path | None:
    """The world to go on with."""
    if a.old is None:
        return None
    if not (OLD_WORLDS / a.old / "level.dat").is_file():
        raise SystemExit(f"{OLD_WORLDS / a.old}: no world there (tools/extractor/reference/old_worlds.py makes it)")
    return OLD_WORLDS / a.old


def asked_world(words: str) -> argparse.Namespace:
    """What `gen` is asked for by these words, those of its options."""
    parser = argparse.ArgumentParser(prog="world", add_help=False)
    world_options(parser)
    return parser.parse_args(words.split())


def world_options(p: argparse.ArgumentParser) -> None:
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--preset", default="minecraft:flat")
    p.add_argument("--no-structures", dest="structures", action="store_false")
    p.add_argument("--dimension", default="minecraft:overworld")
    p.add_argument("--chunks", type=int, nargs=4, default=[0, 0, 0, 0], metavar=("X0", "Z0", "X1", "Z1"))
    p.add_argument("--from", dest="old", metavar="OLD")


def serve(world: Path, port: int, seconds: int) -> None:
    for words in run(world.with_name(world.name + ".log"), "serve", world.resolve(), port, seconds, limit=LIMIT + seconds):
        print(*words, flush=True)


def main(argv=None) -> None:
    sys.stdout.reconfigure(errors="backslashreplace")
    parser = argparse.ArgumentParser(description="The installed official game as a reference (see the top of this file).")
    modes = parser.add_subparsers(dest="mode", required=True)
    p = modes.add_parser("scene", help="play scenes and record them")
    p.add_argument("world", type=Path)
    p.add_argument("scenes", type=Path, nargs="+")
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--before", type=Path)
    p.add_argument("--keep", action="store_true")
    p.add_argument("--guest", type=Path, help="the program of the guests' clients, built")
    p = modes.add_parser("gen", help="create a world and generate chunks")
    p.add_argument("world", type=Path)
    world_options(p)
    p = modes.add_parser("serve", help="open a world to players of this machine")
    p.add_argument("world", type=Path)
    p.add_argument("--port", type=int, default=25599)
    p.add_argument("--seconds", type=int, default=60)
    a = parser.parse_args(argv)
    match a.mode:
        case "scene":
            for name, passed, ticks, seconds in play(a.world, a.scenes, a.out, a.before, a.keep, a.guest):
                print(f"{name:32} {'ok' if passed else 'FAILED':6} {ticks:6} ticks {seconds:7.2f} s", flush=True)
        case "gen":
            generate({a.world: a}, a.world.with_name(a.world.name + ".log"))
        case "serve":
            serve(a.world, a.port, a.seconds)


if __name__ == "__main__":
    main()
