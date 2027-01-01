"""Tests of the scenario replay and of the trace summary
(`python -I tools/testmap/test_scenario.py`): `scenario.sh` runs in a copy of its folders, with a
fake client, a fake RCON script and a `taskkill` that only records its arguments (the real one
would close the player's own client). No game, no server, no fixed wait: the fake replay waits
until the fake client runs, and the client's socket tells when it is closed.
"""
import json
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import game_version  # noqa: E402

GUARD = 120  # anti-hang guard only (seconds)

TRACE = 'tp 1.0000 2.0000 3.0000\n1 5.0 1 0.1 0.2 0 1\n1 5.2 1 0.1 -0.1 0 0\n'

CLIENT = r'''
import os, pathlib, socket
s = socket.create_connection(('127.0.0.1', int(os.environ['FAKE_PORT'])), timeout=120)
pathlib.Path(os.environ['RUSTCRAFT_TRACE']).write_text(os.environ['FAKE_TRACE'], encoding='utf-8')
pathlib.Path(os.environ['FAKE_DIR'], 'started').touch()
s.recv(1)  # until killed, or until the test closes its end
'''

RCON = r'''
import json, os, pathlib, sys, time
d = pathlib.Path(os.environ['FAKE_DIR'])
limit = time.monotonic() + 120
while not (d / 'started').exists() and time.monotonic() < limit:
    time.sleep(0.01)
(d / 'rcon.json').write_text(json.dumps(sys.argv[2:]), encoding='utf-8')
print('> execute if block 0 0 0 stone\nTest passed')
sys.exit(os.environ.get('FAKE_RCON_ERROR') or 0)
'''


def bash():
    """The shell and the folder of its tools: on Windows those of Git, never WSL's `bash`."""
    if os.name != 'nt':
        return shutil.which('bash'), None
    for folder in pathlib.Path(shutil.which('git') or HERE).parents:
        if (folder / 'usr' / 'bin' / 'bash.exe').is_file():
            return str(folder / 'usr' / 'bin' / 'bash.exe'), str(folder / 'usr' / 'bin')
    return None, None


BASH, TOOLS = bash()


def script(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding='utf-8', newline='\n')
    path.chmod(0o755)


def summary(trace):
    with tempfile.TemporaryDirectory() as d:
        path = pathlib.Path(d, 'trace.txt')
        path.write_text(trace, encoding='utf-8', newline='\n')
        r = subprocess.run([sys.executable, '-I', str(HERE / 'trace.py'), str(path)], capture_output=True, text=True, timeout=GUARD)
    if r.returncode:
        raise AssertionError(r.stderr)
    return r.stdout.splitlines()


class Trace(unittest.TestCase):
    def test_teleport_without_tick_is_shown(self):
        # A correction received just before the client is closed.
        lines = summary(TRACE + 'tp 7.0000 8.0000 9.0000\n')
        self.assertEqual(lines, summary(TRACE) + ['tp (7.0, 8.0, 9.0)  no tick recorded'])
        self.assertTrue(lines[0].startswith('tp (1.0, 2.0, 3.0)  2 ticks  y 5.000..5.200'), lines)

    def test_line_cut_by_the_kill_is_left_out(self):
        for cut in ('tp 7.0000 8.00', 'tp 7.0000 -', 'tp 7.0000 8.0000 9.0', '1 99.0 1 0.1 0.2 0 1'):
            self.assertEqual(summary(TRACE + cut), summary(TRACE), cut)


@unittest.skipUnless(BASH, 'no bash')
class Scenario(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(tmp.cleanup)
        self.dir = pathlib.Path(tmp.name).resolve()
        self.map = self.dir / 'tools' / 'testmap'
        stubs = self.dir / 'stubs'
        script(self.map / 'rcon.py', RCON)
        script(self.dir / 'client.py', CLIENT)
        for name in ('scenario.sh', 'trace.py'):
            shutil.copy(HERE / name, self.map / name)
        for name in ('tools/game_version.py', 'crates/rc-data/src/game.rs'):
            (self.dir / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(HERE.parents[1] / name, self.dir / name)
        script(self.map / 'scenarios' / 'one.txt', '# comment\n\nexecute if block 0 0 0 stone\nsleep 5\n')
        script(self.dir / 'target' / 'release' / 'rustcraft.exe', '#!/bin/sh\nexec "$FAKE_PYTHON" -I "$FAKE_DIR/client.py"\n')
        script(stubs / 'python', '#!/bin/sh\nexec "$FAKE_PYTHON" "$@"\n')
        script(stubs / 'sleep', '#!/bin/sh\n')
        script(stubs / 'taskkill', '#!/bin/sh\necho "$@" >> "$FAKE_DIR/taskkill.txt"\n')
        script(self.dir / 'local' / 'rustcraft-re' / game_version.VERSION / 'server-test' / 'console.log', 'old line\n')
        self.trace = self.dir / 'rustcraft-scenario' / 'trace.txt'
        self.listener = socket.create_server(('127.0.0.1', 0))
        self.listener.settimeout(GUARD)
        self.addCleanup(self.listener.close)
        self.env = dict(
            os.environ,
            PATH=os.pathsep.join(filter(None, [str(stubs), TOOLS, os.environ['PATH']])),
            LOCALAPPDATA=(self.dir / 'local').as_posix(),
            TMPDIR=self.dir.as_posix(),
            FAKE_DIR=self.dir.as_posix(),
            FAKE_PYTHON=pathlib.Path(sys.executable).as_posix(),
            FAKE_PORT=str(self.listener.getsockname()[1]),
            FAKE_TRACE=TRACE,
        )

    def replay(self, scenario, cwd, **env):
        return subprocess.run(
            [BASH, (self.map / 'scenario.sh').as_posix(), scenario],
            cwd=cwd, env={**self.env, **env}, capture_output=True, text=True, timeout=GUARD, stdin=subprocess.DEVNULL,
        )

    def assert_only_its_client_closed(self):
        client = self.listener.accept()[0]
        self.addCleanup(client.close)
        killed = self.dir / 'taskkill.txt'
        self.assertFalse(killed.exists(), 'closes every client by name: ' + (killed.read_text() if killed.exists() else ''))
        client.settimeout(GUARD)
        try:
            self.assertEqual(client.recv(1), b'')
        except ConnectionResetError:
            pass  # killed

    def commands(self):
        return json.loads((self.dir / 'rcon.json').read_text(encoding='utf-8'))

    def test_scenario_is_found_from_the_caller_folder(self):
        r = self.replay('scenarios/one.txt', self.map)
        self.assert_only_its_client_closed()
        self.assertEqual(self.commands(), ['execute if block 0 0 0 stone', 'sleep 5'], r.stderr)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn('Test passed', r.stdout)
        self.assertIn('no complaints', r.stdout)
        self.assertIn('tp (1.0, 2.0, 3.0)  2 ticks', r.stdout)

    def test_missing_or_empty_scenario_starts_nothing(self):
        for name in ('tools/game_version.py', 'crates/rc-data/src/game.rs'):
            (self.dir / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(HERE.parents[1] / name, self.dir / name)
        script(self.map / 'scenarios' / 'empty.txt', '# nothing\n')
        for name in ('missing.txt', 'empty.txt'):
            r = self.replay('tools/testmap/scenarios/' + name, self.dir)
            self.assertNotEqual(r.returncode, 0, r.stdout)
            self.assertIn(name, r.stderr)
            self.assertFalse((self.dir / 'rustcraft-scenario' / 'client.log').exists(), 'client started')

    def test_failed_replay_gives_no_result(self):
        r = self.replay('tools/testmap/scenarios/one.txt', self.dir, FAKE_RCON_ERROR='RCON password refused')
        self.assert_only_its_client_closed()
        self.assertNotEqual(r.returncode, 0, r.stdout)
        self.assertIn('RCON password refused', r.stderr)
        self.assertNotIn('--- trace', r.stdout)

    def test_trace_of_an_earlier_run_is_not_shown(self):
        # The client does not start: nothing writes the trace.
        self.trace.parent.mkdir()
        self.trace.write_text(TRACE, encoding='utf-8')
        (self.dir / 'target' / 'release' / 'rustcraft.exe').unlink()
        (self.dir / 'started').touch()
        r = self.replay('tools/testmap/scenarios/one.txt', self.dir)
        self.assertNotIn('2 ticks', r.stdout)
        self.assertNotEqual(r.returncode, 0, r.stdout)


if __name__ == '__main__':
    unittest.main()
