"""Tests of the CI game download (`python -I tools/ci/test_fetch_game.py`): retries of transient
network errors, no retry of a wrong SHA-1, library selection. No network, no sleeping."""
import hashlib
import io
import os
import sys
import unittest
import urllib.error
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import fetch_game  # noqa: E402


class Reply:
    def __init__(self, body):
        self.body = body

    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False

    def read(self):
        return self.body


def answers(*items):
    """A fake `urlopen`: each call pops the next item, raises it if it is an exception."""
    queue, calls = list(items), []

    def fake(url, timeout):
        calls.append(url)
        item = queue.pop(0)
        if isinstance(item, BaseException):
            raise item
        return Reply(item)

    return fake, calls


def http_error(code):
    e = urllib.error.HTTPError("http://x", code, "err", {}, io.BytesIO())
    e.close()  # no ResourceWarning when it is dropped unread
    return e


class Retries(unittest.TestCase):
    def run_get(self, *items):
        fake, calls = answers(*items)
        with mock.patch.object(fetch_game.urllib.request, "urlopen", fake), \
                mock.patch.object(fetch_game.time, "sleep") as sleep:
            try:
                body = fetch_game.get("http://x/f")
            except Exception as e:  # noqa: BLE001
                body = e
        return body, len(calls), [c.args[0] for c in sleep.call_args_list]

    def test_transient_errors_are_retried(self):
        body, calls, waits = self.run_get(http_error(503), TimeoutError(), http_error(429), b"ok")
        self.assertEqual((body, calls, waits), (b"ok", 4, [1, 2, 4]))

    def test_a_dropped_connection_is_retried(self):
        body, calls, _ = self.run_get(urllib.error.URLError("reset"), ConnectionResetError(), b"ok")
        self.assertEqual((body, calls), (b"ok", 3))

    def test_the_tries_are_limited(self):
        body, calls, _ = self.run_get(*[http_error(503)] * 10)
        self.assertIsInstance(body, urllib.error.HTTPError)
        self.assertEqual(calls, fetch_game.TRIES)

    def test_a_missing_file_is_final(self):
        body, calls, waits = self.run_get(http_error(404), b"ok")
        self.assertIsInstance(body, urllib.error.HTTPError)
        self.assertEqual((calls, waits), (1, []))

    def test_a_wrong_sha1_is_never_retried(self):
        fake, calls = answers(b"corrupt", b"corrupt")
        with mock.patch.object(fetch_game.urllib.request, "urlopen", fake), \
                mock.patch.object(fetch_game.time, "sleep") as sleep:
            with self.assertRaises(SystemExit):
                fetch_game.save("http://x/f", hashlib.sha1(b"good").hexdigest(), os.path.join(HERE, "absent", "f"))
        self.assertEqual((len(calls), sleep.call_count), (1, 0))


def lib(name, path, rules=None, natives=None):
    out = {"name": name, "downloads": {"artifact": {"url": "u/" + path, "sha1": "s", "path": path}}}
    if rules:
        out["rules"] = rules
    if natives:
        out["natives"] = natives
    return out


class Libraries(unittest.TestCase):
    def test_rules_select_this_system(self):
        other = "osx" if fetch_game.OS != "osx" else "linux"
        meta = {"libraries": [
            lib("a", "a.jar"),
            lib("b", "b.jar", [{"action": "allow"}, {"action": "disallow", "os": {"name": fetch_game.OS}}]),
            lib("c", "c.jar", [{"action": "allow", "os": {"name": fetch_game.OS}}]),
            lib("d", "d.jar", [{"action": "allow", "os": {"name": other}}]),
        ]}
        got = [j[2] for j in fetch_game.library_jobs(meta, "root")]
        self.assertEqual(got, [os.path.join("root", "libraries", "a.jar"), os.path.join("root", "libraries", "c.jar")])

    def test_old_natives_are_refused_not_skipped(self):
        # 1.12.x style: the jar of this system hides under `natives` + `downloads.classifiers`.
        meta = {"libraries": [lib("org.lwjgl:lwjgl-platform:2.9.4", "p.jar", natives={fetch_game.OS: "natives-x"})]}
        with self.assertRaises(SystemExit) as e:
            fetch_game.library_jobs(meta, "root")
        self.assertIn("lwjgl-platform", str(e.exception))

    def test_natives_of_another_system_are_ignored(self):
        other = "osx" if fetch_game.OS != "osx" else "linux"
        meta = {"libraries": [lib("n", "n.jar", natives={other: "natives-y"})]}
        self.assertEqual(len(fetch_game.library_jobs(meta, "root")), 1)


if __name__ == "__main__":
    unittest.main()
