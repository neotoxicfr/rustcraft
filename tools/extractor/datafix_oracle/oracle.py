"""Runs DatafixOracle.java with the classpath of the installed official game (development tool).

Usage: python -I tools/extractor/datafix_oracle/oracle.py <DatafixOracle arguments...>
       ... oracle.py cases <folder>            converts every *.in.snbt under it to *.out.snbt, in one
                                               start of Java (crates/rc-datafix/tests/oracle/README.md)
       ... oracle.py world <world> <new folder> [generator]
                                               converts the chunks, entity chunks and points of interest
                                               of a world, one by one, into the region files of a new
                                               folder; its other files are left out. The generator is
                                               the overworld's (minecraft:noise without it)
       ... oracle.py compare <world> <world>   lists the differences between two world folders
Game folder: RUSTCRAFT_MC_DIR, or .minecraft in %APPDATA% (in the home folder without it, as on Linux);
version: RUSTCRAFT_ORACLE_VERSION or 26.3; Java: the first that exists of RUSTCRAFT_JAVA, the
launcher's runtime and JAVA_HOME (the same search as rc-data).
"""

import json
import os
import platform
import re
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import nbt  # noqa: E402
import worlds  # noqa: E402

CASE = re.compile(r"(?P<type>[a-z_]+?)_(?P<from>-?\d+)(?:_to(?P<to>\d+))?_(?P<name>[a-z0-9_]+)\.in\.snbt")
JSON_TYPES = ("stats", "advancements")
# The version the game assumes for a chunk that does not say its own.
UNVERSIONED = {"chunk": -1, "entity_chunk": -1, "poi_chunk": 1945}


def game_dir() -> Path:
    env = os.environ.get("RUSTCRAFT_MC_DIR")
    return Path(env) if env else Path(os.environ.get("APPDATA") or Path.home()) / ".minecraft"


def launcher_os() -> str:
    return {"Windows": "windows", "Linux": "linux", "Darwin": "osx"}[platform.system()]


def rules_allow(rules) -> bool:
    if not rules:
        return True
    allowed = False
    for rule in rules:
        if "features" in rule:
            continue
        os_rule = rule.get("os", {}).get("name")
        if os_rule is None or os_rule == launcher_os():
            allowed = rule.get("action") == "allow"
    return allowed


def classpath(mc: Path, version: str) -> list[str]:
    vdir = mc / "versions" / version
    meta = json.loads((vdir / f"{version}.json").read_text(encoding="utf-8"))
    cp = [str(vdir / f"{version}.jar")]
    for lib in meta["libraries"]:
        if not rules_allow(lib.get("rules")):
            continue
        path = lib.get("downloads", {}).get("artifact", {}).get("path")
        if path:
            cp.append(str(mc / "libraries" / path))
    return cp


def java(mc: Path) -> str:
    exe = "java.exe" if platform.system() == "Windows" else "java"
    plat = "windows-x64" if platform.system() == "Windows" else "linux"
    comp = "java-runtime-epsilon"
    local = os.environ.get("LOCALAPPDATA", "")
    store = Path(local) / "Packages" / "Microsoft.4297127D64EC6_8wekyb3d8bbwe" / "LocalCache" / "Local" / "runtime"
    candidates = [root / comp / plat / comp / "bin" / exe for root in (store, mc / "runtime")]
    if env := os.environ.get("RUSTCRAFT_JAVA"):
        candidates.insert(0, Path(env))
    if home := os.environ.get("JAVA_HOME"):
        candidates.append(Path(home) / "bin" / exe)
    for p in candidates:
        if p.is_file():
            return str(p)
    raise SystemExit("no Java runtime found")


def game_version() -> str:
    return os.environ.get("RUSTCRAFT_ORACLE_VERSION", "26.3")


def run(*args, **options) -> int:
    mc = game_dir()
    cp = os.pathsep.join(classpath(mc, game_version()))
    cmd = [java(mc), "-cp", cp, str(HERE / "DatafixOracle.java"), *map(str, args)]
    return subprocess.run(cmd, stdin=subprocess.DEVNULL, **options).returncode


def converted(jobs):
    """Converts every (type, versions, value) in one start of Java; gives (status, notes, value) each."""
    scratch = HERE.parents[2] / "target"
    scratch.mkdir(exist_ok=True)
    # Java runs in the scratch folder: the game writes its log folder where it runs.
    with tempfile.TemporaryDirectory(prefix="datafix-oracle-", dir=scratch) as tmp:
        tmp = Path(tmp)
        lines, outs = [], []
        for i, (kind, versions, value) in enumerate(jobs):
            ext = "json" if kind in JSON_TYPES else "nbt"
            source, out = tmp / f"{i}.in.{ext}", tmp / f"{i}.out.{ext}"
            source.write_bytes(nbt.to_json(value).encode() if ext == "json" else nbt.to_bytes(value))
            lines.append(f"{kind}\t{versions}\t{source}\t{out}\n")
            outs.append(out)
        (tmp / "list.txt").write_text("".join(lines), encoding="utf-8", newline="\n")
        with open(tmp / "java.txt", "wb") as log:
            code = run("cases", tmp / "list.txt", tmp / "results.txt", cwd=tmp, stdout=log, stderr=log)
        if code:
            raise SystemExit((tmp / "java.txt").read_text(encoding="utf-8", errors="replace"))
        # Not splitlines(): a note may quote a text with another line separator (U+2028...).
        results = (tmp / "results.txt").read_text(encoding="utf-8").removesuffix("\n").split("\n")
        for out, result in zip(outs, results, strict=True):
            status, _, notes = result.partition("\t")
            if status == "failure":
                yield status, notes, None
            elif out.suffix == ".json":
                yield status, notes, nbt.from_json(out.read_text(encoding="utf-8"))
            else:
                yield status, notes, nbt.from_bytes(out.read_bytes())


def read_case(path: Path):
    """A case's type, versions and value, from its name and text."""
    parts = CASE.fullmatch(path.name)
    if not parts:
        raise SystemExit(f"{path}: expected <type>_<version>[_to<version>]_<name>.in.snbt")
    try:
        value = nbt.from_text(path.read_text(encoding="utf-8"))
    except ValueError as e:
        raise SystemExit(f"{path}: {e}") from None
    kind, start, stop = parts["type"], parts["from"], parts["to"]
    if isinstance(value, dict) and (held := value.get("DataVersion")) is not None:
        if held != nbt.Num("i", int(start)):
            raise SystemExit(f"{path}: DataVersion is {nbt.one_line(held)}, the name says {start}")
        if kind == "advancements":
            # The root is the table of the advancements: the game takes the version out first.
            del value["DataVersion"]
    return kind, f"{start}..{stop}" if stop else start, value


def cases(folder: Path) -> None:
    inputs = sorted(folder.rglob("*.in.snbt"))
    if not inputs:
        raise SystemExit(f"no *.in.snbt under {folder}")
    for path, (status, notes, value) in zip(inputs, converted(map(read_case, inputs)), strict=True):
        try:
            text = "#failure" if status == "failure" else nbt.to_text(value)
        except ValueError as e:
            raise SystemExit(f"{path}: {e}") from None
        stored = path.with_name(path.name.removesuffix(".in.snbt") + ".out.snbt")
        stored.write_text(text + "\n", encoding="utf-8", newline="\n")
        print(f"{status}\t{path.relative_to(folder)}\t{notes}".rstrip())


def world(source: Path, target: Path, generator: str = "minecraft:noise") -> None:
    if target.exists():
        raise SystemExit(f"{target} exists already")
    places = []

    def jobs():
        for path in sorted(source.rglob("*.mca")):
            region = path.relative_to(source)
            kind = worlds.KINDS.get(region.parent.name)
            if kind is None:
                continue
            dimension = worlds.dimension(region.parent)
            for place, value in worlds.read_region(path):
                held = value.get("DataVersion")
                version = int(held.value) if isinstance(held, nbt.Num) else UNVERSIONED[kind]
                if kind == "chunk":
                    context = {"dimension": dimension}
                    if dimension == "minecraft:overworld":
                        context["generator"] = generator
                    value["__context"] = context
                places.append((region, place))
                yield kind, str(version), value

    with zipfile.ZipFile(classpath(game_dir(), game_version())[0]) as jar:
        current = nbt.Num("i", json.loads(jar.read("version.json"))["world_version"])
    regions = {}
    # A list first: `places` is only complete once every chunk has been read.
    for (region, place), (status, notes, value) in zip(places, list(converted(jobs())), strict=True):
        if status != "ok":
            print(f"{status}\t{region.as_posix()} chunk {place[0]} {place[1]}\t{notes}".rstrip())
        if value is not None:
            regions.setdefault(region, {})[place] = value | {"DataVersion": current}
    for region, chunks in regions.items():
        worlds.write_region(target / region, chunks)
    print(f"{sum(map(len, regions.values()))} of {len(places)} converted")


def main() -> None:
    sys.stdout.reconfigure(errors="backslashreplace")
    match sys.argv[1:]:
        case ["cases", folder]:
            cases(Path(folder))
        case ["world", source, target, *generator] if len(generator) < 2:
            world(Path(source), Path(target), *generator)
        case ["compare", left, right]:
            sys.exit(worlds.compare(Path(left), Path(right)) > 0)
        case args:
            sys.exit(run(*args))


if __name__ == "__main__":
    main()
