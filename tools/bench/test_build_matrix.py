"""Build matrix tests (`python -I tools/bench/test_build_matrix.py`): every variant builds the
shipped profile plus its own settings only, the trial profile of the shell never reaches cargo
(environment or config file), the named crates exist, the hot crates keep their optimisation, a
variant for another target is never built, one matrix holds one revision (also when the tree
changes during a build), `.text` is read from the PE section table, memory figures are read in any locale and from the build's process tree
only, the build time stops with cargo, an interrupted record keeps the earlier results. Expected
values are stored here."""
import contextlib
import json
import os
import struct
import subprocess
import sys
import tempfile
import threading
import tomllib
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import build_matrix  # noqa: E402

WINDOWS = "x86_64-pc-windows-msvc"
LINUX = "x86_64-unknown-linux-gnu"


def isolated(host=WINDOWS):
    """This machine left out of a run: no cargo config outside the project, a fixed host target."""
    stack = contextlib.ExitStack()
    stack.enter_context(mock.patch.object(build_matrix, "foreign_cargo_configs", return_value=[]))
    stack.enter_context(mock.patch.object(build_matrix, "host_target", return_value=host))
    return stack


def scratch():
    base = os.path.join(build_matrix.ROOT, "target", "bench-tests")
    os.makedirs(base, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=base)


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


class FakeCargo:
    """Stands for cargo in `run_measured`: returns 0 once `ready` is set (120 s anti-hang guard).
    It also speaks the protocol `subprocess.run` uses, so that the code before can be run on it."""
    pid = 4242
    args = "cargo"
    returncode = 0

    def __init__(self, ready):
        self.ready = ready

    def wait(self, timeout=None):
        self.ready.wait(120)
        return 0

    def communicate(self, input=None, timeout=None):
        self.wait()
        return None, None

    def poll(self):
        return 0

    def kill(self):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def config_entries(command):
    return [command[i + 1] for i, arg in enumerate(command) if arg == "--config"]


def minimal_pe(sections):
    """DOS stub pointing at a PE header with an empty optional header area and the given
    (name, virtual size) sections."""
    pe_offset = 0x80
    optional_header_size = 0xF0
    head = bytearray(pe_offset)
    head[:2] = b"MZ"
    struct.pack_into("<I", head, 0x3C, pe_offset)
    head += b"PE\0\0" + struct.pack("<HHIIIHH", 0x8664, len(sections), 0, 0, 0, optional_header_size, 0x22)
    head += bytes(optional_header_size)
    for name, virtual_size in sections:
        head += struct.pack("<8sI", name, virtual_size) + bytes(28)
    return bytes(head)


class Variants(unittest.TestCase):
    def test_every_variant_is_the_shipped_build_plus_its_own_settings(self):
        for variant, settings in build_matrix.VARIANTS.items():
            command = build_matrix.cargo_command(["cargo"], "build", variant, "T", "H.toml")
            self.assertEqual(command[:8], ["cargo", "build", "--locked", "--profile", "dist", "--target-dir", "T", "-p"], variant)
            self.assertEqual(command[8], "rc-app", variant)
            self.assertEqual(config_entries(command), ["H.toml", *settings], variant)
            self.assertIn("--timings", command, variant)

    def test_tests_cover_the_whole_workspace_with_the_same_settings(self):
        command = build_matrix.cargo_command(["cargo"], "test", "fat-lto", "T", "H.toml", ["--", "--ignored"])
        self.assertEqual(command[:7], ["cargo", "test", "--locked", "--profile", "dist", "--target-dir", "T"])
        self.assertIn("--workspace", command)
        self.assertNotIn("-p", command)
        self.assertEqual(config_entries(command), ["H.toml", 'profile.dist.lto="fat"'])
        self.assertEqual(command[-2:], ["--", "--ignored"])
        bench = build_matrix.cargo_command(["cargo"], "test", "shipped", "T", "H.toml", ["bench_ticks"], ["rc-sim"])
        self.assertEqual(bench[7:], ["-p", "rc-sim", "--no-fail-fast", "--config", "H.toml", "bench_ticks"])

    def test_every_variant_builds_in_the_same_folder_with_the_release_path_config(self):
        # A folder named after the variant would change the length of the paths written into the
        # executable, so its layout: the variants would differ by more than their settings. The
        # argument lists are read as built (a space in the folder would split the printed line).
        with tempfile.TemporaryDirectory(prefix="bench temp ") as out:
            args = mock.Mock(cargo=["cargo"], out=out, variant=None, dry_run=True)
            commands, real = [], build_matrix.cargo_command

            def recorded(*a, **kw):
                commands.append(real(*a, **kw))
                return commands[-1]

            recording = mock.patch.object(build_matrix, "cargo_command", recorded)
            with isolated(), mock.patch("builtins.print"), recording:
                build_matrix.build(args)
            self.assertEqual(len(commands), len(build_matrix.VARIANTS))
            target_dirs = {c[c.index("--target-dir") + 1] for c in commands}
            self.assertEqual(target_dirs, {os.path.join(out, "target")})
            hide_paths_config = os.path.join(out, "hide-paths.toml")
            with open(hide_paths_config, encoding="utf-8") as f:
                self.assertIn("--remap-path-prefix=", f.read())
            for c in commands:
                self.assertEqual(config_entries(c)[0], hide_paths_config)

    def test_settings_are_valid_cargo_config(self):
        for variant, settings in build_matrix.VARIANTS.items():
            for entry in settings:
                tomllib.loads(entry)  # raises on a malformed entry
        salt = tomllib.loads(build_matrix.VARIANTS["shipped-layout-salt"][0])
        self.assertEqual(salt["target"]["cfg(all())"]["rustflags"], ["-C", "metadata=layout-salt"])
        units = tomllib.loads(build_matrix.VARIANTS["critical-path-units-8"][0])
        self.assertEqual(units["profile"]["dist"]["package"]["rc-sim"]["codegen-units"], 8)
        size = tomllib.loads(build_matrix.VARIANTS["cold-crates-opt-size"][0])
        self.assertEqual(size["profile"]["dist"]["package"]["naga"]["opt-level"], "s")

    def test_named_crates_are_in_the_lockfile(self):
        # A misspelt package in a profile override is only a warning: the variant would build the
        # shipped profile under another name.
        with open(os.path.join(build_matrix.ROOT, "Cargo.lock"), "rb") as f:
            names = {package["name"] for package in tomllib.load(f)["package"]}
        for crate in build_matrix.COLD_CRATES + build_matrix.CRITICAL_PATH_CRATES:
            self.assertIn(crate, names)

    def test_hot_crates_keep_full_optimisation(self):
        for crate in ("rc-commands", "wgpu", "wgpu-core"):
            self.assertNotIn(crate, build_matrix.COLD_CRATES)

    def test_variant_for_another_target_is_left_out_or_refused(self):
        # On Linux the Windows linker key is never read: `rust-lld` would record the shipped
        # build under its name.
        self.assertEqual(build_matrix.target_only("rust-lld"), WINDOWS)
        self.assertIsNone(build_matrix.target_only("shipped-layout-salt"))  # cfg(all()): every host
        self.assertIsNone(build_matrix.target_only("fat-lto"))
        self.assertEqual(build_matrix.selected_variants(None, WINDOWS), list(build_matrix.VARIANTS))
        on_linux = build_matrix.selected_variants(None, LINUX)
        self.assertEqual(on_linux, [v for v in build_matrix.VARIANTS if v != "rust-lld"])
        self.assertEqual(build_matrix.selected_variants(["rust-lld"], WINDOWS), ["rust-lld"])
        with self.assertRaises(SystemExit) as refused:
            build_matrix.selected_variants(["fat-lto", "rust-lld"], LINUX)
        self.assertIn("rust-lld", str(refused.exception.code))
        with tempfile.TemporaryDirectory() as out:
            args = mock.Mock(cargo=["cargo"], out=out, variant=None, dry_run=True)
            with isolated(LINUX), mock.patch("builtins.print") as printed:
                build_matrix.build(args)
            self.assertEqual([call.args[1] for call in printed.call_args_list], on_linux)
            args.variant = ["rust-lld"]
            with isolated(LINUX), self.assertRaises(SystemExit):
                build_matrix.build(args)
            tests = mock.Mock(cargo=["cargo"], variant="rust-lld", out=out, rest=[], package=None, dry_run=True)
            with isolated(LINUX), mock.patch.dict(os.environ, {"RUSTCRAFT_SOLO_WORLD": "w"}), self.assertRaises(SystemExit):
                build_matrix.test(tests)

    def test_host_target_is_the_toolchain_host(self):
        answer = subprocess.CompletedProcess("rustc", 0, f"rustc 1.99.0\nbinary: rustc\nhost: {LINUX}\nrelease: 1.99.0\n", "")
        with mock.patch.object(build_matrix.subprocess, "run", return_value=answer) as ran:
            self.assertEqual(build_matrix.host_target({"RUSTC": "my-rustc"}), LINUX)
        self.assertEqual(ran.call_args.args[0], ["my-rustc", "-vV"])
        with mock.patch.object(build_matrix.subprocess, "run", return_value=subprocess.CompletedProcess("rustc", 1, "", "")):
            with self.assertRaises(SystemExit):
                build_matrix.host_target({})

    def test_matrix_of_another_revision_is_refused(self):
        # Shipped built at A, fat-lto added at B in the same folder: the scenes would compare a
        # code change as an effect of the LTO.
        with tempfile.TemporaryDirectory() as out:
            build_matrix.record(out, "shipped", {"commit": "aaa"})
            args = mock.Mock(cargo=["cargo"], out=out, variant=["fat-lto"], dry_run=True)
            with isolated(), mock.patch("builtins.print"):
                with mock.patch.object(build_matrix, "commit", return_value="bbb"), self.assertRaises(SystemExit) as refused:
                    build_matrix.build(args)
                self.assertIn("aaa", str(refused.exception.code))
                with mock.patch.object(build_matrix, "commit", return_value="aaa-dirty"), self.assertRaises(SystemExit):
                    build_matrix.build(args)
                with mock.patch.object(build_matrix, "commit", return_value="aaa"):
                    build_matrix.build(args)  # the same commit: variants are added run after run
        with tempfile.TemporaryDirectory() as out:
            args = mock.Mock(cargo=["cargo"], out=out, variant=["fat-lto"], dry_run=True)
            with isolated(), mock.patch("builtins.print"), mock.patch.object(build_matrix, "commit", return_value="aaa-dirty"):
                build_matrix.build(args)  # a dirty tree may start a new matrix

    def test_tree_changed_during_a_build_is_not_recorded(self):
        # Ten clean builds take hours: a commit or an edit made meanwhile would be compiled by the
        # next variants and recorded as the revision the run started on.
        def commit_all(root, message):
            # Plumbing only: no hook and no identity of this machine.
            who = {f"GIT_{role}_{key}": value for role in ("AUTHOR", "COMMITTER")
                   for key, value in (("NAME", "bench"), ("EMAIL", "user@example.com"))}

            def git(*args):
                return subprocess.run(["git", *args], cwd=root, env={**os.environ, **who}, check=True,
                                      capture_output=True, text=True).stdout.strip()

            git("add", "--all")
            git("update-ref", "HEAD", git("commit-tree", git("write-tree"), "-m", message))
            return git("rev-parse", "HEAD")

        def edit(root):
            write(os.path.join(root, "code.rs"), "// edited\n")

        def edit_and_commit(root):
            edit(root)
            commit_all(root, "second")

        for dirty, change in ((False, edit_and_commit), (False, edit), (True, edit), (False, None), (True, None)):
            with self.subTest(dirty=dirty, change=change and change.__name__), scratch() as base:
                root, out = os.path.join(base, "project"), os.path.join(base, "matrix")
                write(os.path.join(root, "code.rs"), "// first\n")
                subprocess.run(["git", "init", "--quiet"], cwd=root, check=True, capture_output=True)
                revision = commit_all(root, "first")
                if dirty:
                    write(os.path.join(root, "code.rs"), "// dirty\n")
                    revision += "-dirty"
                built = []

                def fake_build(command, env, root=root, change=change, built=built):
                    dist = os.path.join(command[command.index("--target-dir") + 1], "dist")
                    write(os.path.join(dist, build_matrix.PROGRAM + (".exe" if os.name == "nt" else "")), "exe")
                    built.append(command)
                    if change and len(built) == 2:
                        change(root)
                    return 0, 1.0, 1

                args = mock.Mock(cargo=["cargo"], out=out, variant=["shipped", "fat-lto"], dry_run=False,
                                 delete_target=False)
                with isolated(), mock.patch("builtins.print"), mock.patch.object(build_matrix, "ROOT", root), \
                        mock.patch.object(build_matrix, "run_measured", fake_build):
                    if change:
                        with self.assertRaises(SystemExit) as stopped:
                            build_matrix.build(args)
                        self.assertIn("tree changed during the build of fat-lto", str(stopped.exception.code))
                    else:
                        build_matrix.build(args)
                self.assertEqual(len(built), 2)
                kept = ["shipped"] if change else ["fat-lto", "shipped"]
                with open(os.path.join(out, "matrix.json"), encoding="utf-8") as f:
                    self.assertEqual({name: entry["commit"] for name, entry in json.load(f).items()},
                                     dict.fromkeys(kept, revision))
                self.assertEqual(sorted(os.path.splitext(name)[0] for name in os.listdir(os.path.join(out, "exes"))), kept)


class Environment(unittest.TestCase):
    def test_trial_profile_of_the_shell_never_reaches_cargo(self):
        shell = {
            "CARGO_PROFILE_RELEASE_LTO": "false",
            "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16",
            "cargo_profile_release_debug": "false",
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER": "rust-lld",
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS": "-Copt-level=1",
            "CARGO_TARGET_DIR": "elsewhere",
            "CARGO_BUILD_JOBS": "2",
            "CARGO_INCREMENTAL": "1",
            "RUSTFLAGS": "-Ctarget-cpu=native",
            "CARGO_ENCODED_RUSTFLAGS": "-Ctarget-cpu=native",
            "RUSTC_WRAPPER": "sccache",
            "PATH": "p",
            "CARGO_HOME": "h",
            "RUSTCRAFT_SOLO_WORLD": "w",
            "RUSTCRAFT_OPT_NOISE_AVX2": "0",
        }
        self.assertEqual(
            build_matrix.build_environment(shell),
            {"PATH": "p", "CARGO_HOME": "h", "RUSTCRAFT_SOLO_WORLD": "w", "RUSTCRAFT_OPT_NOISE_AVX2": "0"},
        )

    def test_tests_refuse_to_run_without_the_test_world(self):
        args = mock.Mock(cargo=["cargo"], variant="shipped", out="o", rest=[], dry_run=True)
        with mock.patch.dict(os.environ, {"PATH": os.environ.get("PATH", "")}, clear=True):
            with self.assertRaises(SystemExit):
                build_matrix.test(args)

    def test_tests_refuse_a_panic_abort_variant(self):
        # cargo test builds every test target and its dependencies with unwinding: the figure
        # would be the one of the same variant without panic = "abort".
        self.assertEqual(build_matrix.panic_abort_settings("fat-lto"), [])
        with tempfile.TemporaryDirectory() as out:
            args = mock.Mock(cargo=["cargo"], variant="fat-lto-panic-abort", out=out, rest=[], package=None, dry_run=True)
            with mock.patch.dict(os.environ, {"RUSTCRAFT_SOLO_WORLD": "w"}):
                with self.assertRaises(SystemExit) as refused:
                    build_matrix.test(args)
                self.assertIn("panic", str(refused.exception.code))
                args.variant = "fat-lto"
                with isolated(), mock.patch("builtins.print"):
                    build_matrix.test(args)  # dry run: no refusal

    def test_cargo_keeps_its_temporary_files_in_the_output_folder(self):
        # The tests copy their worlds under the system temporary folder: with the shell's TMP they
        # would land on the system drive.
        shell = {"TMP": r"C:\Users\x\AppData\Local\Temp", "TEMP": r"C:\Users\x\AppData\Local\Temp", "PATH": "p"}
        with tempfile.TemporaryDirectory() as out:
            env = build_matrix.cargo_environment(shell, out, "1700000000")
            tmp = os.path.join(out, "tmp")
            self.assertTrue(os.path.isdir(tmp))
            self.assertEqual((env["TMP"], env["TEMP"], env["TMPDIR"]), (tmp, tmp, tmp))
            self.assertEqual(env["RUSTCRAFT_LAN_BIND"], "127.0.0.1")
            self.assertEqual(env["SOURCE_DATE_EPOCH"], "1700000000")
            self.assertEqual(env["PATH"], "p")
            chosen = build_matrix.cargo_environment({"RUSTCRAFT_LAN_BIND": "192.0.2.2"}, out, "0")
            self.assertEqual(chosen["RUSTCRAFT_LAN_BIND"], "192.0.2.2")

    def test_cargo_config_outside_the_project_is_refused(self):
        # A `[profile.dist] lto = "fat"` in the cargo home would build `shipped` with fat LTO:
        # the matrix would compare fat with fat. Cargo merges the parent folders' and the cargo
        # home's config files under the committed one; the environment filter cannot reach them.
        committed = '[target.x86_64-pc-windows-msvc]\nrustflags = ["-C", "link-arg=/Brepro"]\n'
        with scratch() as base:
            root, home = os.path.join(base, "outer", "project"), os.path.join(base, "home")
            write(os.path.join(root, ".cargo", "config.toml"), committed)
            write(os.path.join(base, "outer", ".cargo", "config.toml"), '[profile.dist]\nlto = "fat"\n')
            write(os.path.join(base, ".cargo", "config.toml"), committed)  # a nested checkout: the same file
            write(os.path.join(home, "config.toml"), '[net]\nretry = 3\n[target.x86_64-pc-windows-msvc]\nlinker = "rust-lld"\n'
                                                     "[build]\njobs = 2\n")

            def found():
                # Only this tree: the real folders above it are this machine's.
                return [(os.path.relpath(path, base), entries)
                        for path, entries in build_matrix.foreign_cargo_configs(root, {"CARGO_HOME": home})
                        if os.path.normcase(path).startswith(os.path.normcase(base))]

            self.assertEqual(found(), [
                (os.path.join("outer", ".cargo", "config.toml"), ["profile"]),
                (os.path.join("home", "config.toml"), ["build", "target.x86_64-pc-windows-msvc.linker"]),
            ])
            write(os.path.join(base, ".cargo", "config.toml"), committed + "[profile.dist]\nopt-level = 1\n")
            self.assertIn((os.path.join(".cargo", "config.toml"), ["profile", "target.x86_64-pc-windows-msvc.rustflags"]),
                          found())
            write(os.path.join(home, "config"), "[net]\nretry = 3\n[target.'cfg(all())']\nrunner = 'x'\n")  # older name
            self.assertIn((os.path.join("home", "config"), ["target.cfg(all()).runner"]), found())
        with mock.patch.object(build_matrix, "foreign_cargo_configs", return_value=[("H/config.toml", ["profile"])]):
            with self.assertRaises(SystemExit) as refused:
                build_matrix.refuse_foreign_configs()
        self.assertIn("H/config.toml (profile)", str(refused.exception.code))


class Measures(unittest.TestCase):
    def test_text_size_comes_from_the_section_table(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "a.exe")
            with open(path, "wb") as f:
                f.write(minimal_pe([(b".rdata", 999), (b".text", 123_456), (b".pdata", 7)]))
            self.assertEqual(build_matrix.text_section_size(path), 123_456)
            with open(path, "wb") as f:
                f.write(b"\x7fELF" + bytes(60))
            self.assertIsNone(build_matrix.text_section_size(path))

    @unittest.skipUnless(os.name == "nt", "PE executables only")
    def test_text_size_of_a_real_executable(self):
        size = build_matrix.text_section_size(sys.executable)
        self.assertIsInstance(size, int)
        self.assertGreater(size, 0)
        self.assertLess(size, os.path.getsize(sys.executable))

    def test_memory_figures_in_any_locale(self):
        self.assertEqual(build_matrix.kilobytes("123,456 K"), 123_456)
        self.assertEqual(build_matrix.kilobytes("123 456 Ko"), 123_456)
        self.assertEqual(build_matrix.kilobytes("  52044 kB"), 52_044)
        self.assertEqual(build_matrix.kilobytes("N/A"), 0)

    def test_memory_counts_the_build_tree_only(self):
        # cargo 10 -> rustc 11 -> linker 13, cargo -> build script 12 (its name is cut to 15
        # characters in /proc); 20: the compiler of another build; 30: an older process naming
        # 11 as its parent, a number Windows gave again after that parent died.
        parents = {0: 0, 1: 0, 5: 1, 10: 1, 11: 10, 12: 10, 13: 11, 20: 5, 30: 11}
        probes = {0: (0, 0), 1: (0, 0), 5: (1, 0), 10: (100, 1), 11: (101, 10), 12: (102, 100), 13: (103, 1000),
                  20: (104, 10_000), 30: (50, 100_000)}
        self.assertEqual(build_matrix.tree_bytes(parents, 10, probes.get), 1111)
        self.assertEqual(build_matrix.tree_bytes(parents, 11, probes.get), 1010)
        self.assertIsNone(build_matrix.tree_bytes(parents, 99, probes.get))  # cargo gone
        closed = build_matrix.tree_bytes(parents, 10, lambda pid: None if pid == 12 else probes.get(pid))
        self.assertEqual(closed, 1011)

    def test_memory_of_a_live_process_tree(self):
        child = subprocess.Popen([sys.executable, "-I", "-c", "import sys; print('up', flush=True); sys.stdin.read()"],
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        try:
            self.assertEqual(child.stdout.readline().strip(), b"up")
            alone = build_matrix.build_memory_bytes(child.pid)
            with_parent = build_matrix.build_memory_bytes(os.getpid())
        finally:
            child.stdin.close()
            child.wait(timeout=120)  # anti-hang guard only
            child.stdout.close()
        self.assertGreater(alone, 0)
        self.assertGreater(with_parent, alone)  # this process plus the child below it
        self.assertIsNone(build_matrix.build_memory_bytes(child.pid))  # gone

    def test_build_time_stops_when_cargo_returns(self):
        # Cargo returns while a sample is being taken: the end of the build is read at once, not
        # after the sample.
        sampling, release = threading.Event(), threading.Event()
        clock, reads, pids = [0.0], [], []

        def perf_counter():
            now = clock[0]
            reads.append(now)
            if len(reads) == 2:
                release.set()  # the end is read: the sample may finish
            return now

        def slow_sample(*pid):
            pids.append(pid)
            sampling.set()
            release.wait(120)  # anti-hang guard only
            clock[0] += 100.0
            return 1

        with mock.patch.object(build_matrix.subprocess, "Popen", lambda *a, **k: FakeCargo(sampling)), \
                mock.patch.object(build_matrix, "build_memory_bytes", slow_sample), \
                mock.patch.object(build_matrix.time, "perf_counter", perf_counter):
            code, seconds, peak = build_matrix.run_measured(["cargo", "build"], {})
        self.assertEqual((code, seconds, peak), (0, 0.0, 1))
        self.assertEqual(set(pids), {(FakeCargo.pid,)})  # samples of cargo's own tree

    def test_memory_peak_is_empty_without_a_sample(self):
        # Process list unreadable at every sample: the peak is unknown, not 0 bytes.
        for answers, expected in (([None], None), ([None, 7 << 20, None], 7 << 20)):
            ready = threading.Event()

            def sample(*pid, answers=answers, ready=ready):
                value = answers.pop(0) if answers else None
                if not answers:
                    ready.set()
                return value

            with mock.patch.object(build_matrix.subprocess, "Popen", lambda *a, ready=ready, **k: FakeCargo(ready)), \
                    mock.patch.object(build_matrix, "build_memory_bytes", sample):
                self.assertEqual(build_matrix.run_measured(["cargo", "build"], {})[2], expected)

    def test_interrupted_record_keeps_the_earlier_results(self):
        with tempfile.TemporaryDirectory() as tmp:
            build_matrix.record(tmp, "shipped", {"build_seconds": 1.0})

            def cut(obj, f, **kwargs):
                f.write('{"fat-lto": {')
                raise KeyboardInterrupt

            with mock.patch.object(build_matrix.json, "dump", cut), self.assertRaises(KeyboardInterrupt):
                build_matrix.record(tmp, "fat-lto", {"build_seconds": 2.0})
            with open(os.path.join(tmp, "matrix.json"), encoding="utf-8") as f:
                self.assertEqual(json.load(f), {"shipped": {"build_seconds": 1.0}})
            self.assertEqual(os.listdir(tmp), ["matrix.json"])

    def test_results_of_separate_runs_accumulate(self):
        with tempfile.TemporaryDirectory() as tmp:
            build_matrix.record(tmp, "shipped", {"build_seconds": 1.0})
            build_matrix.record(tmp, "fat-lto", {"build_seconds": 2.0})
            build_matrix.record(tmp, "shipped", {"build_seconds": 3.0})
            with open(os.path.join(tmp, "matrix.json"), encoding="utf-8") as f:
                self.assertEqual(
                    json.load(f),
                    {"fat-lto": {"build_seconds": 2.0}, "shipped": {"build_seconds": 3.0}},
                )


if __name__ == "__main__":
    unittest.main()
