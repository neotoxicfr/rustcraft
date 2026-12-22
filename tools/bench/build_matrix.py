"""Builds the shipped executable once per toolchain setting, all from one commit, to measure the
toolchain leads of docs/perf.md (section C7-M04): fat against thin LTO, more codegen units for the
crates on the critical path of the build, a lower opt-level for large cold crates, the rust-lld
linker, `panic = "abort"`. Quiet machine only: the build time and the memory peak are results.

    python -I tools/bench/build_matrix.py list
    python -I tools/bench/build_matrix.py build target/matrix [--variant NAME ...] [--dry-run]
    python -I tools/bench/build_matrix.py test target/matrix --variant NAME [--package P] [-- cargo test arguments]

Tick micro-bench of a variant, built like the shipped executable (protocol B11):
`test target/matrix --variant fat-lto --package rc-sim -- bench_ticks -- --ignored --nocapture`.
`panic = "abort"` cannot be measured that way: cargo builds every test target and all its
dependencies with unwinding, whatever the profile says, so `test` refuses such a variant; that
lead is measured on the executable only (scenes).

Run it with cargo itself, not through another wrapper: it sets what a run needs (temporary
folder `<out>/tmp`, so the copies of the test worlds never land on the system drive; the LAN
server of the tests bound to 127.0.0.1; `SOURCE_DATE_EPOCH` from the commit; the path-hiding
config of the release, `<out>/hide-paths.toml`).

`build` makes a clean `cargo build --profile dist -p rc-app` per variant, all in the same folder
`<out>/target` (emptied before each build, so that the paths written into the executable are the
same for every variant), copies the executable, its PDB and cargo's timing page to `<out>/exes/`,
and records the build time, the memory peak of cargo and of every process below it (empty when
no sample could be taken), the size of `.text` and the sha256 in `<out>/matrix.json`. One matrix
holds one revision: `build` refuses an output folder whose `matrix.json` records another commit,
and adding to a matrix while the tree has uncommitted changes (two dirty trees cannot be told
apart); variants of the same commit can be added run after run. It stops without recording the
variant when the commit or a tracked file changed while it was built. `test` runs the whole test suite
built with the same settings (equivalence: every stored fingerprint must still match); run it
twice, the second time with
`RUSTCRAFT_OPT_NOISE_AVX2=0`, so that both noise paths are covered. Then compare the scenes with
`tools/bench/scenes.py run --exe <out>/exes/shipped.exe --exe <out>/exes/<variant>.exe`.

The variant settings are passed as `--config`, and the profile variables of the trial build
(`CARGO_PROFILE_*`, `RUSTFLAGS`, a linker or target folder from the environment) are removed
from cargo's environment; a cargo config file outside the project (a parent folder's, the cargo
home's) that sets the same things (a profile, a build entry, a target's linker, flags or runner)
is refused, as cargo would merge it under every variant: the variants differ from one another by
their settings only. They are not byte-identical to the published file, whose target folder is
`target/dist`. A variant written for one target (`rust-lld`: the Windows MSVC linker) is left
out of the default selection on another host and refused when asked for there.
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import threading
import time
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
HIDE_PATHS = os.path.join(ROOT, "tools", "release", "hide_paths.py")
PACKAGE = "rc-app"
PROGRAM = "rustcraft"

# Large crates that run outside the frame and the tick: shader translation at startup, TLS and
# HTTP for the downloads, regular expressions, archives, font tables. Never rc-commands (command
# blocks and /test run every tick) nor wgpu / wgpu-core (they encode every frame).
COLD_CRATES = ("naga", "rustls", "ureq", "regex", "zip", "skrifa")
# The crates whose compilation is the end of the critical path of a clean build.
CRITICAL_PATH_CRATES = ("rc-sim", "rc-app")


def per_package(crates, key, value):
    return [f"profile.dist.package.{crate}.{key}={value}" for crate in crates]


# Variant name -> `--config` entries on top of the committed profile.
VARIANTS = {
    # Cargo.toml as committed. Built twice it gives the same bytes (reproducible build), so a
    # second copy only measures the noise of the runs.
    "shipped": [],
    # Same code, other layout: an extra metadata salt changes every symbol hash, so the order of
    # the generic instances in each object and every address. Its distance to `shipped` is the
    # code-layout noise (about 1 to 2 %); a toolchain lead is concluded only beyond it.
    "shipped-layout-salt": ["target.'cfg(all())'.rustflags=['-C', 'metadata=layout-salt']"],
    "fat-lto": ['profile.dist.lto="fat"'],
    "fat-lto-panic-abort": ['profile.dist.lto="fat"', 'profile.dist.panic="abort"'],
    "critical-path-units-4": per_package(CRITICAL_PATH_CRATES, "codegen-units", 4),
    "critical-path-units-8": per_package(CRITICAL_PATH_CRATES, "codegen-units", 8),
    "critical-path-units-16": per_package(CRITICAL_PATH_CRATES, "codegen-units", 16),
    "cold-crates-opt-2": per_package(COLD_CRATES, "opt-level", 2),
    "cold-crates-opt-size": per_package(COLD_CRATES, "opt-level", '"s"'),
    # Windows only: Linux links with lld already.
    "rust-lld": ['target.x86_64-pc-windows-msvc.linker="rust-lld"'],
}

# Environment that would change the profile under a variant's feet (the compilation queue sets
# the first ones for its trial profile).
FOREIGN_BUILD_SETTINGS = re.compile(
    r"^(CARGO_PROFILE_|CARGO_TARGET_.*_(LINKER|RUSTFLAGS|RUNNER)$|CARGO_TARGET_DIR$|CARGO_BUILD_"
    r"|CARGO_INCREMENTAL$|CARGO_ENCODED_RUSTFLAGS$|RUSTFLAGS$|RUSTC_WRAPPER$|RUSTC_WORKSPACE_WRAPPER$)"
)


def build_environment(environ):
    return {k: v for k, v in environ.items() if not FOREIGN_BUILD_SETTINGS.match(k.upper())}


def foreign_config_entries(config):
    """Entries of a parsed cargo config file that would change a variant's build: the settings of
    FOREIGN_BUILD_SETTINGS written as config (any profile or build entry, a target's linker,
    flags or runner)."""
    found = [table for table in ("profile", "build") if table in config]
    for target, settings in config.get("target", {}).items():
        if isinstance(settings, dict):
            found += [f"target.{target}.{key}" for key in ("linker", "rustflags", "runner") if key in settings]
    return found


def foreign_cargo_configs(root, environ):
    """Cargo config files that a build in `root` reads besides the committed one (those of the
    parent folders and of the cargo home), with their entries that would change a variant's
    build: cargo merges them under every variant, out of reach of the environment filter."""
    own = os.path.join(root, ".cargo")
    committed = {}
    for name in ("config", "config.toml"):
        if os.path.isfile(os.path.join(own, name)):
            with open(os.path.join(own, name), "rb") as f:
                committed[name] = f.read()
    folders, folder = [], os.path.dirname(os.path.abspath(root))
    while True:
        folders.append(os.path.join(folder, ".cargo"))
        if os.path.dirname(folder) == folder:
            break
        folder = os.path.dirname(folder)
    folders.append(environ.get("CARGO_HOME") or os.path.join(os.path.expanduser("~"), ".cargo"))
    found, seen = [], {os.path.normcase(os.path.abspath(own))}
    for folder in folders:
        if os.path.normcase(os.path.abspath(folder)) in seen:
            continue
        seen.add(os.path.normcase(os.path.abspath(folder)))
        for name in ("config", "config.toml"):
            path = os.path.join(folder, name)
            if not os.path.isfile(path):
                continue
            with open(path, "rb") as f:
                data = f.read()
            if data == committed.get(name):
                # A checkout nested in another one (a worktree under the main checkout) also reads
                # the outer one's committed file: the same settings for every variant.
                continue
            entries = foreign_config_entries(tomllib.loads(data.decode("utf-8")))
            if entries:
                found.append((path, entries))
    return found


def refuse_foreign_configs():
    foreign = foreign_cargo_configs(ROOT, os.environ)
    if foreign:
        sys.exit("[matrix] cargo config outside the project would change every variant: "
                 + "; ".join(f"{path} ({', '.join(entries)})" for path, entries in foreign)
                 + ". Move it aside for the run.")


def target_only(variant):
    """Target triple a variant's settings are written for (`target.<triple>.…`), None when they
    apply on every host (`target.'cfg(…)'` included)."""
    for entry in VARIANTS[variant]:
        m = re.match(r"target\.([\w-]+)\.", entry)
        if m:
            return m.group(1)
    return None


def host_target(env):
    """Target cargo builds for here: the host of the project's toolchain."""
    out = subprocess.run([env.get("RUSTC") or "rustc", "-vV"], cwd=ROOT, env=env, capture_output=True, text=True).stdout
    m = re.search(r"^host: (\S+)", out, re.M)
    if not m:
        sys.exit("[matrix] `rustc -vV` gave no host target")
    return m.group(1)


def selected_variants(requested, host):
    """The requested variants, refused when one is written for another target (it would build
    the shipped profile under its name); by default every variant that applies on this host."""
    if not requested:
        return [v for v in VARIANTS if target_only(v) in (None, host)]
    wrong = [v for v in requested if target_only(v) not in (None, host)]
    if wrong:
        sys.exit(f"[matrix] {', '.join(f'{v} (for {target_only(v)})' for v in wrong)}: nothing to measure on {host}")
    return requested


def cargo_environment(environ, out, source_date_epoch):
    """The environment of every cargo run of the matrix: the trial profile removed, and what the
    tests need to stay on this machine and in the output folder."""
    env = build_environment(environ)
    # The tests copy their worlds under the system temporary folder: keep those copies here,
    # never on the system drive.
    tmp = os.path.abspath(os.path.join(out, "tmp"))
    os.makedirs(tmp, exist_ok=True)
    env["TMP"] = env["TEMP"] = env["TMPDIR"] = tmp
    # The LAN server of the tests listens on this machine only: no firewall prompt per test program.
    env.setdefault("RUSTCRAFT_LAN_BIND", "127.0.0.1")
    # Like the release workflows: the C code of the dependencies writes this date, not the clock.
    env["SOURCE_DATE_EPOCH"] = source_date_epoch
    return env


def panic_abort_settings(variant):
    return [entry for entry in VARIANTS[variant] if re.search(r'panic\s*=\s*"abort"', entry)]


def cargo_command(cargo, subcommand, variant, target_dir, hide_paths_config, extra=(), packages=()):
    """`build`: the executable. `test`: the given packages, or the whole workspace."""
    command = [*cargo, subcommand, "--locked", "--profile", "dist", "--target-dir", target_dir]
    if subcommand == "build":
        command += ["-p", PACKAGE]
    else:
        command += [arg for p in packages for arg in ("-p", p)] or ["--workspace"]
        command.append("--no-fail-fast")
    command += ["--config", hide_paths_config]
    for entry in VARIANTS[variant]:
        command += ["--config", entry]
    if subcommand == "build":
        command.append("--timings")
    return command + list(extra)


def text_section_size(path):
    """Size of the code (`.text` virtual size, without the file alignment) of a PE executable;
    None for another format."""
    with open(path, "rb") as f:
        head = f.read(4096)
    if head[:2] != b"MZ":
        return None
    pe = struct.unpack_from("<I", head, 0x3C)[0]
    if head[pe:pe + 4] != b"PE\0\0":
        return None
    sections, = struct.unpack_from("<H", head, pe + 6)
    optional_header_size, = struct.unpack_from("<H", head, pe + 20)
    table = pe + 24 + optional_header_size
    for i in range(sections):
        name, virtual_size = struct.unpack_from("<8sI", head, table + 40 * i)
        if name.rstrip(b"\0") == b".text":
            return virtual_size
    return None


def kilobytes(field):
    # "52044 kB" in /proc; any separator of thousands ("123,456 K", "123 456 Ko") is skipped.
    digits = re.sub(r"\D", "", field)
    return int(digits) if digits else 0


def build_memory_bytes(cargo):
    """Memory now held by cargo (process `cargo`) and by every process below it: compilers, build
    scripts, linkers, whatever their names, and no compiler of another build. None when the
    process list cannot be read or cargo is gone."""
    return windows_tree_bytes(cargo) if os.name == "nt" else linux_tree_bytes(cargo)


def tree_bytes(parents, root, probe):
    """Memory of `root` and its descendants. `parents`: {pid: parent pid}; `probe(pid)`: (start
    time, bytes held), None for a process gone or closed to us. A child counts only when started
    after its parent: Windows gives the number of a dead parent to new processes, so an older
    unrelated process can name one of the build's as its parent."""
    first = probe(root) if root in parents else None  # not listed: cargo has ended
    if first is None:
        return None
    children = {}
    for pid, parent in parents.items():
        if pid != parent:
            children.setdefault(parent, []).append(pid)
    total, todo, seen = first[1], [(root, first[0])], {root}
    while todo:
        pid, started = todo.pop()
        for child in children.get(pid, ()):
            got = None if child in seen else probe(child)
            if got is not None and got[0] >= started:
                seen.add(child)
                total += got[1]
                todo.append((child, got[0]))
    return total


def windows_tree_bytes(root):
    """Working sets (the "Mem Usage" of tasklist) of `root` and its descendants: parents from a
    process snapshot, start time and working set of each process of the tree."""
    import ctypes
    from ctypes import wintypes

    class Entry(ctypes.Structure):  # PROCESSENTRY32W
        _fields_ = [("size", wintypes.DWORD), ("usage", wintypes.DWORD), ("pid", wintypes.DWORD),
                    ("heap", ctypes.c_size_t), ("module", wintypes.DWORD), ("threads", wintypes.DWORD),
                    ("parent", wintypes.DWORD), ("priority", wintypes.LONG), ("flags", wintypes.DWORD),
                    ("exe", wintypes.WCHAR * 260)]

    class Counters(ctypes.Structure):  # PROCESS_MEMORY_COUNTERS
        _fields_ = [("size", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
            (name, ctypes.c_size_t) for name in ("peak_working_set", "working_set", "peak_paged_pool", "paged_pool",
                                                 "peak_nonpaged_pool", "nonpaged_pool", "pagefile", "peak_pagefile")]

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    kernel32.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    kernel32.Process32FirstW.argtypes = kernel32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(Entry)]
    kernel32.OpenProcess.restype = wintypes.HANDLE
    kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel32.GetProcessTimes.argtypes = [wintypes.HANDLE] + [ctypes.POINTER(wintypes.FILETIME)] * 4
    kernel32.K32GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD]
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    snapshot = kernel32.CreateToolhelp32Snapshot(0x2, 0)  # every process
    if snapshot in (None, ctypes.c_void_p(-1).value):
        return None
    parents = {}
    try:
        entry = Entry(size=ctypes.sizeof(Entry))
        more = kernel32.Process32FirstW(snapshot, ctypes.byref(entry))
        while more:
            parents[entry.pid] = entry.parent
            more = kernel32.Process32NextW(snapshot, ctypes.byref(entry))
    finally:
        kernel32.CloseHandle(snapshot)

    def probe(pid):
        handle = kernel32.OpenProcess(0x1000 | 0x0010, False, pid)  # limited query, memory read
        if not handle:
            return None
        try:
            created, exited, kernel, user = (wintypes.FILETIME() for _ in range(4))
            counters = Counters(size=ctypes.sizeof(Counters))
            if not (kernel32.GetProcessTimes(handle, ctypes.byref(created), ctypes.byref(exited), ctypes.byref(kernel),
                                             ctypes.byref(user))
                    and kernel32.K32GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.size)):
                return None
            return created.dwHighDateTime << 32 | created.dwLowDateTime, counters.working_set
        finally:
            kernel32.CloseHandle(handle)

    return tree_bytes(parents, root, probe) if parents else None


def linux_tree_bytes(root):
    """Resident sets of `root` and its descendants, from /proc. An orphan is handed to another
    live parent there, so a parent number never names an older process: no start time needed."""
    try:
        pids = [int(p) for p in os.listdir("/proc") if p.isdigit()]
    except OSError:
        return None
    parents, held = {}, {}
    for pid in pids:
        try:
            with open(f"/proc/{pid}/status") as f:
                status = dict(line.split(":", 1) for line in f if ":" in line)
        except OSError:
            continue
        parents[pid] = int(status.get("PPid", "0").strip() or 0)
        held[pid] = kilobytes(status.get("VmRSS", "")) * 1024
    return tree_bytes(parents, root, lambda pid: (0, held[pid]) if pid in held else None)


def run_measured(command, env):
    """Runs the build, sampling twice a second the memory of cargo and of every process below it.
    The time stops when cargo returns; the peak is None when no sample could be taken."""
    peak = [None]
    done = threading.Event()
    start = time.perf_counter()
    cargo = subprocess.Popen(command, cwd=ROOT, env=env)

    def sample():
        while not done.wait(0.5):
            held = build_memory_bytes(cargo.pid)
            if held is not None:
                peak[0] = held if peak[0] is None else max(peak[0], held)

    sampler = threading.Thread(target=sample, daemon=True)
    sampler.start()
    code = cargo.wait()
    seconds = time.perf_counter() - start
    done.set()
    sampler.join()
    return code, seconds, peak[0]


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True).stdout.strip()


def commit():
    return git("rev-parse", "HEAD") + ("-dirty" if git("status", "--porcelain") else "")


def tree_state():
    """What a build compiles: the commit, and the uncommitted changes of the tracked files (bytes,
    in any encoding), so that an edit of a tree already dirty is seen too."""
    diff = subprocess.run(["git", "diff", "--binary", "HEAD"], cwd=ROOT, capture_output=True).stdout
    return commit(), diff


def keep_outputs(target_dir, exes_dir, variant):
    """Copies the executable, its PDB and the timing page out of the variant's target folder."""
    suffix = ".exe" if os.name == "nt" else ""
    built = os.path.join(target_dir, "dist", PROGRAM + suffix)
    os.makedirs(exes_dir, exist_ok=True)
    exe = os.path.join(exes_dir, variant + suffix)
    shutil.copy2(built, exe)
    pdb = os.path.join(target_dir, "dist", PROGRAM + ".pdb")
    if os.path.exists(pdb):
        shutil.copy2(pdb, os.path.join(exes_dir, variant + ".pdb"))
    timings = os.path.join(target_dir, "cargo-timings", "cargo-timing.html")
    if os.path.exists(timings):
        shutil.copy2(timings, os.path.join(exes_dir, variant + "-timings.html"))
    return exe


def record(out, variant, entry):
    path = os.path.join(out, "matrix.json")
    results = {}
    if os.path.exists(path):
        with open(path, encoding="utf-8") as f:
            results = json.load(f)
    results[variant] = entry
    # Written beside it and swapped in once complete: an interrupted run keeps the earlier results.
    partial = path + ".partial"
    try:
        with open(partial, "w", encoding="utf-8") as f:
            json.dump(results, f, indent=1, sort_keys=True)
        os.replace(partial, path)
    finally:
        if os.path.exists(partial):
            os.remove(partial)


def refuse_other_revision(out, revision):
    """A matrix compares settings on one revision: entries of another commit next to this one
    would show a code change as a toolchain effect. Uncommitted changes cannot be matched with
    earlier ones, so a dirty tree only starts a new matrix."""
    path = os.path.join(out, "matrix.json")
    if not os.path.exists(path):
        return
    with open(path, encoding="utf-8") as f:
        recorded = sorted({str(entry.get("commit")) for entry in json.load(f).values()})
    if recorded and (recorded != [revision] or revision.endswith("-dirty")):
        sys.exit(f"[matrix] {path} holds builds of {', '.join(recorded)}; this tree is {revision}: "
                 "use another output folder (or commit first)")


def target_dir_of(out):
    # One folder for every variant: a folder named after the variant would change the length of
    # the paths written into the executable (build-script outputs), and so its layout.
    return os.path.abspath(os.path.join(out, "target"))


def prepare_output(out):
    """Environment and path-hiding config shared by every cargo run of the matrix."""
    refuse_foreign_configs()
    os.makedirs(out, exist_ok=True)
    hide_paths_config = os.path.abspath(os.path.join(out, "hide-paths.toml"))
    subprocess.run([sys.executable, "-I", HIDE_PATHS, "config", hide_paths_config], check=True)
    return cargo_environment(os.environ, out, git("log", "-1", "--format=%ct")), hide_paths_config


def build(args):
    # Read once the output folder exists: one that git does not ignore makes the tree dirty.
    env, hide_paths_config = prepare_output(args.out)
    started = tree_state()
    revision = started[0]
    refuse_other_revision(args.out, revision)
    target_dir = target_dir_of(args.out)
    for variant in selected_variants(args.variant, host_target(env)):
        command = cargo_command(args.cargo, "build", variant, target_dir, hide_paths_config)
        print("[matrix]", variant, ":", subprocess.list2cmdline(command), flush=True)
        if args.dry_run:
            continue
        if os.path.exists(target_dir):
            shutil.rmtree(target_dir)  # a clean build: its time is a result
        code, seconds, peak = run_measured(command, env)
        if code != 0:
            sys.exit(f"[matrix] {variant}: cargo failed ({code})")
        now = tree_state()
        if now != started:
            # Part or all of it is other code: recorded, it would pass for the first revision.
            sys.exit(f"[matrix] tree changed during the build of {variant} (started on {revision}, now {now[0]}): "
                     "this variant is not recorded")
        if peak is None:
            print("[matrix]", variant, ": no memory sample could be taken, memory_peak_bytes left empty", flush=True)
        exe = keep_outputs(target_dir, os.path.join(args.out, "exes"), variant)
        entry = {"settings": VARIANTS[variant], "commit": revision, "build_seconds": round(seconds, 1),
                 "memory_peak_bytes": peak, "text_bytes": text_section_size(exe),
                 "file_bytes": os.path.getsize(exe), "sha256": sha256(exe), "exe": exe}
        record(args.out, variant, entry)
        print("[matrix]", variant, json.dumps(entry), flush=True)
        if args.delete_target:
            shutil.rmtree(target_dir)


def test(args):
    if not os.environ.get("RUSTCRAFT_SOLO_WORLD"):
        # Without it the tests on the test world stop at once and pass: nothing would be proven.
        sys.exit("[matrix] set RUSTCRAFT_SOLO_WORLD to the pristine test world first")
    if panic_abort_settings(args.variant):
        # Cargo builds test targets and all their dependencies with unwinding whatever the profile
        # says: the figure would be the one of the same variant without `panic = "abort"`.
        sys.exit(f"[matrix] {args.variant}: panic = \"abort\" is ignored by cargo test; "
                 "measure it on the executable (scenes)")
    env, hide_paths_config = prepare_output(args.out)
    selected_variants([args.variant], host_target(env))
    command = cargo_command(args.cargo, "test", args.variant, target_dir_of(args.out), hide_paths_config,
                            args.rest, args.package or ())
    print("[matrix]", subprocess.list2cmdline(command), flush=True)
    if not args.dry_run:
        sys.exit(subprocess.run(command, cwd=ROOT, env=env).returncode)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--cargo", default="cargo", help="cargo command (split on spaces)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("list")
    b = sub.add_parser("build")
    b.add_argument("out")
    b.add_argument("--variant", action="append", choices=list(VARIANTS))
    b.add_argument("--dry-run", action="store_true")
    b.add_argument("--delete-target", action="store_true", help="remove the variant's target folder afterwards")
    t = sub.add_parser("test")
    t.add_argument("out")
    t.add_argument("--variant", required=True, choices=list(VARIANTS))
    t.add_argument("--package", action="append", help="only this package (repeatable); default: the workspace")
    t.add_argument("--dry-run", action="store_true")
    # Everything after the first `--` goes to `cargo test` as written (argparse would read it).
    argv = sys.argv[1:]
    split = argv.index("--") if "--" in argv else len(argv)
    args = ap.parse_args(argv[:split])
    args.rest = argv[split + 1:]
    args.cargo = args.cargo.split()
    if args.cmd == "list":
        for name, settings in VARIANTS.items():
            print(f"{name:24} {' '.join(settings) or '(Cargo.toml as committed)'}")
    elif args.cmd == "build":
        build(args)
    else:
        test(args)


if __name__ == "__main__":
    main()
