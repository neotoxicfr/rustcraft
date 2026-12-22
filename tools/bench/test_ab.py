"""Client A/B tests (`python -I tools/bench/test_ab.py`): a launch whose RCON teleport the server
did not confirm is left out, a client that does not quit is stopped and left out, the summary
shows the median of the passes with their range. No client is started: the launches are fakes."""
import os
import subprocess
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import ab  # noqa: E402
import scenes  # noqa: E402

READING = "[ {t:.1f} s] 500 fps, CPU 2.000 ms/frame, GPU 1.000 ms/frame, 100 columns loaded, 0 meshes in progress\n"


def scratch():
    base = os.path.join(scenes.ROOT, "target", "bench-tests")
    os.makedirs(base, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=base)


class FakeClient:
    """A launch writing three steady readings; `hangs` makes it wait for a kill."""
    hangs = False

    def __init__(self, cmd, env, stdout, stderr):
        self.killed = False
        for t in (11.0, 12.0, 13.0):
            stdout.write(READING.format(t=t))
        stdout.flush()

    def wait(self, timeout=None):
        if self.hangs and not self.killed:
            if timeout is None:
                raise AssertionError("unbounded wait on a client that never quits")
            raise subprocess.TimeoutExpired("client", timeout)
        return 0

    def kill(self):
        self.killed = True


def options(view=""):
    return SimpleNamespace(env=[], secs=25, frm=10.0, host="127.0.0.1", port=25565, name="Bench", view=view,
                           cache_source="")


def launch(tmp, rcon_answer=None, hangs=False):
    """One `run` with the fakes; `rcon_answer` = (exit code, printed text) of the RCON helper."""
    client = type("Client", (FakeClient,), {"hangs": hangs})
    patches = [
        mock.patch.object(ab.scenes, "seed_cache", return_value="cache"),
        mock.patch.object(ab.scenes, "exe_cache_dir", return_value="cache"),
        mock.patch.object(ab.subprocess, "Popen", client),
        mock.patch.object(ab.time, "sleep"),
        mock.patch.dict(os.environ, {"RUSTCRAFT_BENCH_SRV": "srv"}),
    ]
    if rcon_answer is not None:
        code, text = rcon_answer
        patches.append(mock.patch.object(ab.subprocess, "run", return_value=subprocess.CompletedProcess("rcon", code, text, "")))
    for p in patches:
        p.start()
    try:
        return ab.run("client.exe", {}, options("0 64 0 90 0" if rcon_answer is not None else ""), tmp)
    finally:
        for p in reversed(patches):
            p.stop()


class Teleport(unittest.TestCase):
    def test_only_the_server_confirmation_counts(self):
        self.assertIsNone(ab.teleport_failure(0, "> tp Bench 0 64 0 90 0\nTeleported Bench to 0.5, 64.0, 0.5\n"))
        refused = ab.teleport_failure(0, "> tp Bench 0 64 0 90 0\nNo player was found\n")
        self.assertIn("No player was found", refused)
        self.assertIn("password refused", ab.teleport_failure(1, "RCON password refused\n"))
        self.assertIn("exit code 2", ab.teleport_failure(2, ""))
        self.assertIn("no answer", ab.teleport_failure(0, "> tp Bench 0 64 0 90 0\n"))

    def test_launch_seen_from_another_view_is_left_out(self):
        # Stale RCON password, or the player not joined yet: the readings come from the spawn
        # view, not from the one asked for.
        with scratch() as tmp:
            refused = launch(tmp, (1, "RCON password refused\n"))
            not_joined = launch(tmp, (0, "> tp Bench 0 64 0 90 0\nNo player was found\n"))
            confirmed = launch(tmp, (0, "> tp Bench 0 64 0 90 0\nTeleported Bench to 0.5, 64.0, 0.5\n"))
        self.assertIn("password refused", refused[5])
        self.assertIn("No player was found", not_joined[5])
        self.assertEqual(confirmed[5], "")
        self.assertEqual(confirmed[:5], (2.0, 1.0, 500, 3, False))

    def test_launch_without_view_counts(self):
        with scratch() as tmp:
            r = launch(tmp)
        self.assertEqual(r, (2.0, 1.0, 500, 3, False, ""))


class Quit(unittest.TestCase):
    def test_client_that_never_quits_is_stopped_and_left_out(self):
        with scratch() as tmp:
            r = launch(tmp, hangs=True)
        self.assertIn("stopped", r[5])
        self.assertIn(str(25 + ab.QUIT_MARGIN), r[5])


class Summary(unittest.TestCase):
    def test_cell_shows_the_median_and_the_range(self):
        self.assertEqual(ab.summary([2.0, 10.0, 4.0], ".3f"), "4.000 (2.000–10.000)")
        self.assertEqual(ab.summary([480, 500], ".0f"), "490 (480–500)")

    def test_left_out_launches_never_reach_the_summary(self):
        good = (2.0, 1.0, 500, 15, False, "")
        bad = (9.0, 9.0, 50, 15, False, "teleport not confirmed (No player was found)")
        printed = []
        with scratch() as tmp, mock.patch.object(ab.scenes, "PERF", tmp), \
                mock.patch.object(sys, "argv", ["ab.py", "--warmup", "0", "--passes", "2", "base", "X=1"]), \
                mock.patch.object(ab, "run", side_effect=lambda exe, env, a, tmp: bad if env else good), \
                mock.patch("builtins.print", side_effect=lambda *a, **k: printed.append(" ".join(map(str, a)))):
            ab.main()
        text = "\n".join(printed)
        self.assertEqual(text.count("left out"), 2)
        self.assertIn("base | 2.000 (2.000–2.000) | 1.000 (1.000–1.000) | 500 (500–500)", text)
        self.assertIn("X=1 | no launch kept", text)


if __name__ == "__main__":
    unittest.main()
