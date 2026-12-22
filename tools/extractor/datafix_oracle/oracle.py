"""Runs DatafixOracle.java with the classpath of the installed official game (development tool).

Usage: python -I tools/extractor/datafix_oracle/oracle.py <DatafixOracle arguments...>
       ... oracle.py cases <folder>            converts every *.in.snbt under it to *.out.snbt, in one
                                               start of Java (crates/rc-datafix/tests/oracle/README.md)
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
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import nbt  # noqa: E402

CASE = re.compile(r"(?P<type>[a-z_]+?)_(?P<from>-?\d+)(?:_to(?P<to>\d+))?_(?P<name>[a-z0-9_]+)\.in\.snbt")
JSON_TYPES = ("stats", "advancements")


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


def run(*args, cwd=None) -> int:
    mc = game_dir()
    version = os.environ.get("RUSTCRAFT_ORACLE_VERSION", "26.3")
    cp = os.pathsep.join(classpath(mc, version))
    cmd = [java(mc), "-cp", cp, str(HERE / "DatafixOracle.java"), *map(str, args)]
    return subprocess.run(cmd, stdin=subprocess.DEVNULL, cwd=cwd).returncode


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


def cases(folder: Path) -> int:
    inputs = sorted(folder.rglob("*.in.snbt"))
    if not inputs:
        raise SystemExit(f"no *.in.snbt under {folder}")
    scratch = HERE.parents[2] / "target"
    scratch.mkdir(exist_ok=True)
    # Java runs in the scratch folder: the game writes its log folder where it runs.
    with tempfile.TemporaryDirectory(prefix="datafix-oracle-", dir=scratch) as tmp:
        tmp = Path(tmp)
        lines, outs = [], []
        for i, path in enumerate(inputs):
            kind, versions, value = read_case(path)
            ext = "json" if kind in JSON_TYPES else "nbt"
            source, out = tmp / f"{i}.in.{ext}", tmp / f"{i}.out.{ext}"
            source.write_bytes(nbt.to_json(value).encode() if ext == "json" else nbt.to_bytes(value))
            lines.append(f"{kind}\t{versions}\t{source}\t{out}\n")
            outs.append(out)
        (tmp / "list.txt").write_text("".join(lines), encoding="utf-8", newline="\n")
        if code := run("cases", tmp / "list.txt", tmp / "results.txt", cwd=tmp):
            return code
        results = (tmp / "results.txt").read_text(encoding="utf-8").splitlines()
        for path, out, result in zip(inputs, outs, results, strict=True):
            status, _, notes = result.partition("\t")
            if status == "failure":
                text = "#failure"
            elif out.suffix == ".json":
                text = nbt.to_text(nbt.from_json(out.read_text(encoding="utf-8")))
            else:
                text = nbt.to_text(nbt.from_bytes(out.read_bytes()))
            stored = path.with_name(path.name.removesuffix(".in.snbt") + ".out.snbt")
            stored.write_text(text + "\n", encoding="utf-8", newline="\n")
            print(f"{status}\t{path.relative_to(folder)}\t{notes}".rstrip())
    return 0


def main() -> None:
    sys.stdout.reconfigure(errors="backslashreplace")
    match sys.argv[1:]:
        case ["cases", folder]:
            sys.exit(cases(Path(folder)))
        case args:
            sys.exit(run(*args))


if __name__ == "__main__":
    main()
