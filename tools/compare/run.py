"""Plays scenes on the installed official game and on Rustcraft and compares every tick (development tool,
`tools/compare/README.md`).

    python -I tools/compare/run.py [--only DOMAIN,...] [--scene SCENE ...] [--level quick|full] [--probe PROGRAM]

    --only redstone      these domains and those inside them: a domain is a folder of `scenes/` with a `domain.toml`
    --scene clock        these scenes (`redstone/clock` if two domains have one); no fault is played
    --level full         the long domains too
    --probe PROGRAM      the tests of rc-sim already built, played as they are, however old; without it, they are
                         built first, by `cargo` or the command `COMPARE_CARGO` names

Shows a line per scene, then the table of the domains; `target/compare/report.json` and `report.md` say more,
`target/compare/ours/` keeps our records, `game/` what the game made this time and `packets/` a table by type of packet of
each scene with guests. Fails if something differs which
`known.toml` does not say, if a scene could not be compared, if an entry of `known.toml` no longer serves, or if a
fault is not seen.

The records of the game are kept (`COMPARE_CACHE`, or `target/compare/cache`; can be deleted) and only made again when the
game, its server or the scene changes. Before it is kept, each one is made twice, in two starts of the game and in the
opposite order: a scene of which the game itself gives two records is not comparable.

`domain.toml`, every key but `fault` optional:

    scenes = "../../elsewhere"    folder of the scenes, from this one; this one without it
    before = "../before/a.txt"    script played first in each scene
    world = "--seed 5 ..."        the world, in the words of `reference.py gen`; flat, without structures, without it
    level = "full"                only played with `--level full`
    terrain = true                its scenes are not scripts, but new worlds to make: `worldgen.py`
    [fault]                       a fault of our side, which the comparison must see: in this scene, the first
    scene = "clock"               `replace` becomes `by` before our side plays it
    replace = "delay=1"
    by = "delay=2"
"""

import argparse
import contextlib
import hashlib
import io
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import diff_packets  # noqa: E402
import diff_state  # noqa: E402
import made  # noqa: E402
import reference  # noqa: E402
import report  # noqa: E402
import worldgen  # noqa: E402

ROOT, TARGET = reference.ROOT, reference.TARGET
SCENES = HERE / "scenes"
KNOWN = HERE / "known.toml"
CACHE = Path(os.environ.get("COMPARE_CACHE") or TARGET / "cache")
FLAT = "--no-structures --chunks -3 -3 14 14"
KEYS = {"scenes": str, "before": str, "world": str, "level": str, "terrain": bool, "fault": dict}
# What the client of the guests is made of, from the root.
CLIENT = ("crates/rc-client/examples/scripted.rs", *(f"crates/{c}/src/**/*.rs" for c in ("rc-client", "rc-net", "rc-proto", "rc-proto-v777")))
# Scenes given to one start of our side: Windows takes 32,767 characters a variable.
AT_ONCE = 100


@dataclass(frozen=True)
class Domain:
    name: str
    scenes: tuple[Path, ...]
    before: Path | None
    world: str
    full: bool
    # Scene, what is replaced, by what.
    fault: tuple[str, str, str]
    terrain: bool = False


@dataclass(frozen=True)
class Play:
    """A scene to play, with its fault or not."""

    domain: Domain
    path: Path
    fault: bool = False

    @property
    def name(self) -> str:
        return f"{self.domain.name}/{self.path.stem}"

    @property
    def record(self) -> str:
        return self.name.replace("/", ".") + (".fault" if self.fault else "") + ".txt"

    @property
    def guests(self) -> bool:
        both = [self.path, *([self.domain.before] if self.domain.before else [])]
        return any(re.search(r"^\s*guest\s", path.read_text(encoding="utf-8"), re.MULTILINE) for path in both)

    def script(self) -> str:
        text = made.expanded(self.path.read_text(encoding="utf-8"))
        if self.fault:
            _, old, new = self.domain.fault
            if old not in text or old == new:
                raise SystemExit(f"{self.domain.name}: its fault changes nothing in {self.path}")
            text = text.replace(old, new, 1)
        return text


def domains(scenes: Path) -> list[Domain]:
    return [domain(path, path.parent.relative_to(scenes).as_posix()) for path in sorted(scenes.rglob("domain.toml"))]


def domain(path: Path, name: str) -> Domain:
    given = tomllib.loads(path.read_text(encoding="utf-8"))
    fault = given.get("fault", {})
    if not all(isinstance(value, KEYS.get(key, ())) for key, value in given.items()) or given.get("level", "full") != "full":
        raise SystemExit(f"{path}: expected {', '.join(KEYS)}; the only level is `full`")
    if fault.keys() != {"scene", "replace", "by"}:
        raise SystemExit(f"{path}: a [fault] is expected, with its scene, replace and by")
    folder = path.parent / given.get("scenes", ".")
    scenes = tuple(sorted(p.resolve() for p in folder.glob("*.txt")))
    before = (path.parent / given["before"]).resolve() if "before" in given else None
    if fault["scene"] not in [p.stem for p in scenes] or before and not before.is_file():
        raise SystemExit(f"{path}: no scene {fault['scene']} in {folder}, or no {before}")
    change = (fault["scene"], fault["replace"], fault["by"])
    return Domain(name, scenes, before, given.get("world", FLAT), "level" in given, change, given.get("terrain", False))


def chosen(known: list[Domain], only: list[str], names: list[str], level: str) -> list[Play]:
    """The scenes asked for, then the fault of each domain played whole."""
    for name in only:
        if not any(within(d.name, name) for d in known):
            raise SystemExit(f"no domain {name}: {', '.join(d.name for d in known)}")
    asked = [d for d in known if not only or any(within(d.name, name) for name in only)]
    if names:
        plays = [p for d in asked for p in (Play(d, s) for s in d.scenes) if {p.name, p.path.stem} & set(names)]
        for name in names:
            if not any(name in (p.name, p.path.stem) for p in plays):
                raise SystemExit(f"no scene {name}")
        return plays
    asked = [d for d in asked if level == "full" or not d.full]
    faults = [Play(d, s, fault=True) for d in asked for s in d.scenes if s.stem == d.fault[0]]
    return [Play(d, s) for d in asked for s in d.scenes] + faults


def within(name: str, parent: str) -> bool:
    return name == parent or name.startswith(parent + "/")


def groups(plays: list[Play]) -> dict[tuple[str, Path | None], list[Play]]:
    """The scenes one start can play: the same world and the same script before."""
    found = {}
    for play in plays:
        found.setdefault((play.domain.world, play.domain.before), []).append(play)
    return found


def stage(folder: Path, plays: list[Play]) -> list[Path]:
    """The scripts, under the names of their records: two domains can have a scene of the same name."""
    folder.mkdir(parents=True)
    for play in plays:
        (folder / play.record).write_text(play.script(), encoding="utf-8", newline="\n")
    return [folder / play.record for play in plays]


# ---- the official game ----


class Kept:
    """The worlds and the records of the official game, by what they depend on."""

    def __init__(self, folder: Path, fingerprint: str, client: Path | None = None):
        self.folder, self.fingerprint, self.client = folder, fingerprint, client

    def key(self, *parts: str) -> str:
        return hashlib.sha256("\0".join([self.fingerprint, *parts]).encode()).hexdigest()[:32]

    def record(self, play: Play) -> Path:
        before = play.domain.before.read_text(encoding="utf-8") if play.domain.before else ""
        script = made.expanded(play.path.read_text(encoding="utf-8"))
        # The record holds the packets of our client.
        guests = [client_sources()] if play.guests else []
        return self.folder / "records" / f"{self.key(play.domain.world, before, script, *guests)}.txt"

    def world(self, words: str) -> Path:
        kept = self.folder / "worlds" / self.key(words)
        if not kept.is_dir():
            print(f"the game makes the world {words}", flush=True)
            kept.parent.mkdir(parents=True, exist_ok=True)
            fresh = Path(tempfile.mkdtemp(dir=kept.parent))
            try:
                reference.main(["gen", str(fresh / "world"), *words.split()])
                try:
                    # Whole or not there.
                    fresh.rename(kept)
                except OSError:
                    # Another run has just made the same.
                    if not kept.is_dir():
                        raise
            finally:
                shutil.rmtree(fresh, ignore_errors=True)
        return kept / "world"

    def fill(self, plays: list[Play], made: Path) -> dict[str, str]:
        """Makes the records missing, in the folder `made`; gives, by scene, why some cannot be."""
        problems = {}
        missing = [play for play in plays if not self.record(play).is_file()]
        for n, ((words, before), group) in enumerate(groups(missing).items()):
            world, started = self.world(words), time.monotonic()
            print(f"the game plays {len(group)} scenes, twice", flush=True)
            scripts = stage(made / f"{n}-scripts", group)
            failed, passes = {}, []
            for order in (scripts, scripts[::-1]):
                passes.append(made / f"{n}-{'second' if passes else 'first'}")
                failed |= play_reference(world, [s for s in order if s.name not in failed], passes[-1], before, self.client)
            for script, play in zip(scripts, group):
                if script.name not in failed:
                    texts = [(out / script.name).read_text(encoding="utf-8") for out in passes]
                    if texts[0] == texts[1]:
                        self.keep(play, passes[0] / script.name)
                        continue
                    failed[script.name] = "unstable reference: " + unstable(*texts, self.client)
                problems[play.name] = failed[script.name]
            print(f"    {time.monotonic() - started:.0f} s", flush=True)
        return problems

    def keep(self, play: Play, record: Path) -> None:
        kept = self.record(play)
        kept.parent.mkdir(parents=True, exist_ok=True)
        # Whole or not there, wherever the folder is.
        fresh = kept.with_suffix(f".{os.getpid()}")
        shutil.copyfile(record, fresh)
        fresh.replace(kept)


def client_sources() -> str:
    digest = hashlib.sha256()
    for path in sorted(p for pattern in CLIENT for p in ROOT.glob(pattern)):
        digest.update(path.read_text(encoding="utf-8").encode())
    return digest.hexdigest()


def unstable(one: str, other: str, client: Path | None) -> str:
    found = diff_packets.compare(one, other, client).differences
    return next((report.describe(*first) for first in found.items()), "the game gives two records of it")


def play_reference(world: Path, scripts: list[Path], out: Path, before: Path | None, client: Path | None = None) -> dict[str, str]:
    """Plays the scripts on the game; gives, by file name, why some left no record."""
    problems, told = {}, io.StringIO()
    if scripts:
        try:
            with contextlib.redirect_stderr(told):
                for name, passed, _, _ in reference.play(world, scripts, out, before, guest=client):
                    # What is told before the line of a scene is about it.
                    if not passed:
                        problems[f"{name}.txt"] = "the game does not play it: " + one_line(told.getvalue())
                    told.seek(0)
                    told.truncate()
        except SystemExit as e:
            told.write(str(e))
    for script in scripts:
        if not (out / script.name).is_file():
            problems.setdefault(script.name, "the game does not play it: " + one_line(told.getvalue()))
    return problems


def one_line(text: str) -> str:
    return " ".join(text.split())[:300]


# ---- our side ----


def build_probe() -> Path:
    return build("test", "-p", "rc-sim", "--lib", "--no-run")


def build_client() -> Path:
    return build("build", "-p", "rc-client", "--example", "scripted")


def build(*words: str) -> Path:
    cargo = shlex.split(os.environ.get("COMPARE_CARGO") or "cargo")
    words = [*words, "--release", "--message-format=json-render-diagnostics"]
    built = subprocess.run([*cargo, *words], cwd=ROOT, stdout=subprocess.PIPE, encoding="utf-8")
    if built.returncode:
        raise SystemExit("our side does not build")
    for line in reversed(built.stdout.splitlines()):
        # The command may say something of its own.
        if line.startswith("{") and (program := json.loads(line).get("executable")):
            return Path(program)
    raise SystemExit("our side is built, but cargo does not say where")


def play_ours(program: Path, world: Path, scripts: list[Path], out: Path, before: Path | None, scratch: Path) -> dict[str, str]:
    """Plays the scripts on Rustcraft; gives, by file name, why some left no record."""
    problems = {}
    for i in range(0, len(scripts), AT_ONCE):
        batch = scripts[i : i + AT_ONCE]
        given = {
            "COMPARE_WORLD": world.resolve(),
            "COMPARE_OUT": out.resolve(),
            "COMPARE_SCRIPT": os.pathsep.join(str(s.resolve()) for s in batch),
            "COMPARE_BEFORE": before,
            # Copies of the world.
            **dict.fromkeys(("TMP", "TEMP", "TMPDIR"), scratch.resolve()),
        }
        env = {k: v for k, v in os.environ.items() if k not in given} | {k: str(v) for k, v in given.items() if v}
        command = [str(program), "compare_probe::compare_scene", "--exact", "--ignored", "--nocapture"]
        try:
            played = subprocess.run(
                command,
                cwd=ROOT / "crates/rc-sim",
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                encoding="utf-8",
                errors="replace",
                timeout=reference.LIMIT,
            )
            said = played.stdout
        except subprocess.TimeoutExpired as e:
            # Text on Windows, bytes elsewhere, whatever the encoding asked for.
            said = e.stdout or ""
            if isinstance(said, bytes):
                said = said.decode("utf-8", "replace")
            said += f"\nstopped after {reference.LIMIT} s\n"
        with open(out / "log.txt", "a", encoding="utf-8") as log:
            log.write(said)
        stopped = None
        for script in batch:
            if (out / script.name).is_file():
                continue
            told = re.search(rf"^\[ours\] .*{re.escape(script.name)}: failed: (.*)$", said, re.MULTILINE)
            if told:
                problems[script.name] = one_line(told[1])
            elif stopped:
                problems[script.name] = f"not reached: it stopped in {stopped}"
            else:
                stopped = script.name
                problems[script.name] = one_line("it stopped: " + said[-200:])
    return problems


# ---- both ----


def compare(plays: list[Play], program: Path, kept: Kept, known: report.Known) -> tuple[list[report.Result], list[report.Fault]]:
    ours, game, tables = TARGET / "ours", TARGET / "game", TARGET / "packets"
    for folder in (ours, game, tables):
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(parents=True)
    refused = kept.fill([play for play in plays if not play.fault], game)
    problems = {}
    with tempfile.TemporaryDirectory(prefix="run-", dir=TARGET, ignore_cleanup_errors=True) as scratch:
        scratch = Path(scratch)
        for n, ((words, before), group) in enumerate(groups(plays).items()):
            scripts = stage(scratch / f"ours-{n}", group)
            problems |= play_ours(program, kept.world(words), scripts, ours, before, scratch)
    results, faults = [], []
    # By scene: how it compares without a fault.
    plain = {}
    for play in plays:
        name, where = play.path.stem, play.domain.name
        failed = problems.get(play.record)
        if play.name in refused or failed:
            if play.fault:
                faults.append(report.Fault(where, name, change(play), False, "not played"))
            elif play.name in refused:
                results.append(report.Result(where, name, report.NOT_COMPARABLE, refused[play.name], False))
            else:
                # The game plays it.
                results.append(report.Result(where, name, report.DIFFERENT, f"our side does not play it: {failed}", False))
            continue
        both = [path.read_text(encoding="utf-8") for path in (kept.record(play), ours / play.record)]
        comparison = diff_packets.compare(*both, kept.client)
        if play.guests and not play.fault:
            table = diff_packets.table(*both, comparison, kept.client)
            (tables / play.record).with_suffix(".md").write_text("\n".join(table) + "\n", encoding="utf-8", newline="\n")
        if play.fault:
            # What differs without it proves nothing.
            before = plain.get(play.name)
            says = [report.describe(*d) for d in comparison.differences.items() if before is not None and before.get(d[0]) != d[1]]
            faults.append(report.Fault(where, name, change(play), bool(says), says[0] if says else "nothing more differs"))
        else:
            plain[play.name] = comparison.differences
            results.append(report.judge(where, name, comparison, known))
    return results, faults


def change(play: Play) -> str:
    return "{1} -> {2}".format(*play.domain.fault)


def main(argv=None) -> int:
    sys.stdout.reconfigure(errors="backslashreplace")
    parser = argparse.ArgumentParser(description="Plays scenes on the official game and on Rustcraft (see the top of this file).")
    parser.add_argument("--only", default="")
    parser.add_argument("--scene", nargs="+", default=[])
    parser.add_argument("--level", choices=("quick", "full"), default="quick")
    parser.add_argument("--probe", type=Path)
    a = parser.parse_args(argv)
    everything = domains(SCENES)
    known = report.Known(KNOWN, {Play(d, s).name for d in everything for s in d.scenes})
    plays = chosen(everything, [name for name in a.only.split(",") if name], a.scene, a.level)
    try:
        fingerprint = reference.fingerprint(*reference.installed())
    except OSError as e:
        raise SystemExit(f"the official game is not installed: {e}")
    program = (a.probe or build_probe()).resolve()
    if not program.is_file():
        raise SystemExit(f"{program}: no such program")
    client = build_client() if any(play.guests for play in plays) else None
    kept = Kept(CACHE, fingerprint, client)
    results, faults = compare([play for play in plays if not play.domain.terrain], program, kept, known)
    if terrain := [play for play in plays if play.domain.terrain]:
        made, unseen = worldgen.compare(terrain, program, kept, known, TARGET / "ours")
        results, faults = results + made, faults + unseen
    useless = known.useless({r.name for r in results if r.events})
    failed = report.failures(results, faults, useless)
    built = program.stat().st_mtime
    side = f"{program.name}, built {time.strftime('%Y-%m-%d %H:%M', time.localtime(built))}"
    if a.probe and any(source.stat().st_mtime > built for source in ROOT.glob("crates/**/*.rs")):
        side += ", BEFORE the last change of the sources: what follows may no longer be true"
    about = {"game": reference.oracle.game_version(), "our side": side}
    report.write(TARGET, about, results, faults, failed)
    print("our side:", about["our side"])
    print("\n".join([*report.table(report.scene_rows(results)), "", *report.table(report.domain_rows(results, faults)), ""]))
    print("\n".join(failed) if failed else "nothing unexpected")
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
