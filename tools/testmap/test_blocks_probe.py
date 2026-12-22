"""Tests of the block probe against a fake RCON server (`python -I tools/testmap/test_blocks_probe.py`).

The fake server answers like the official one (password check, `time query gametime`,
`execute if block`), on 127.0.0.1 with a port given by the system. Its game time advances by one
every two time queries, never with the wall clock: the results do not depend on the machine's load.
"""
import contextlib
import io
import os
import pathlib
import socket
import struct
import sys
import tempfile
import threading
import types
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
import blocks_probe  # noqa: E402

GUARD = 120  # anti-hang guard only (seconds)
S = (0, 0, 0)  # cell set by the scripts
C = (1, 0, 0)  # cell that only the "world" changes


def frame(rid, kind, body):
    data = struct.pack('<ii', rid, kind) + body.encode('utf-8') + b'\0\0'
    return struct.pack('<i', len(data)) + data


class FakeServer:
    def __init__(self, password='pw', world=None):
        self.password = password
        self.world = dict(world or {})
        self.time = 1000
        self.queries = 0
        self.freeze_at = None  # the clock stops at this game time (server paused)
        self.jumps = {}  # game time about to be reached -> game time reached instead (catch-up)
        self.later = []  # (game time, cell, state) applied once the clock gets there
        self.trigger = None  # (command, [(delay, cell, state)], (from, to) jump relative to its arrival)
        self.partial = False  # answer the first command after the login with half a frame, then hold
        self.commands = []
        self.release = threading.Event()
        self.srv = socket.create_server(('127.0.0.1', 0))
        self.port = self.srv.getsockname()[1]
        threading.Thread(target=self.serve, daemon=True).start()

    def close(self):
        self.release.set()
        self.srv.close()

    def serve(self):
        while True:
            try:
                conn, _ = self.srv.accept()
            except OSError:
                return
            with conn:
                try:
                    self.session(conn)
                except OSError:
                    pass

    def recv(self, conn, n):
        buf = b''
        while len(buf) < n:
            part = conn.recv(n - len(buf))
            if not part:
                raise ConnectionError
            buf += part
        return buf

    def session(self, conn):
        authed = False
        while True:
            size = struct.unpack('<i', self.recv(conn, 4))[0]
            rid, kind = struct.unpack('<ii', self.recv(conn, 8))
            body = self.recv(conn, size - 8)[:-2].decode('utf-8')
            if kind == 3:
                authed = body == self.password
                conn.sendall(frame(rid if authed else -1, 2, ''))
                continue
            if not authed:
                conn.sendall(frame(-1, 2, ''))
                continue
            if self.partial:
                conn.sendall(frame(rid, 0, 'The game time is 1000')[:6])
                self.release.wait(GUARD * 2)
                return
            conn.sendall(frame(rid, 0, self.command(body)))

    def command(self, c):
        self.commands.append(c)
        w = c.split()
        if c == 'time query gametime':
            self.queries += 1
            if self.queries % 2 == 1 and self.time != self.freeze_at:
                self.time = self.jumps.pop(self.time + 1, self.time + 1)
            return f'The game time is {self.time}'
        for when, p, st in [e for e in self.later if e[0] <= self.time]:
            self.world[p] = st
            self.later.remove((when, p, st))
        if w[:3] == ['execute', 'if', 'block']:
            p = (int(w[3]), int(w[4]), int(w[5]))
            return 'Test passed' if self.world.get(p) == w[6] else 'Test failed'
        if w[0] == 'setblock':
            self.world[(int(w[1]), int(w[2]), int(w[3]))] = w[4]
        if self.trigger and c == self.trigger[0]:
            for delay, p, st in self.trigger[1]:
                self.later.append((self.time + delay, p, st))
            if self.trigger[2]:
                a, b = self.trigger[2]
                self.jumps[self.time + a] = self.time + b
        return ''


class ProbeTest(unittest.TestCase):
    def setUp(self):
        base = os.path.join(ROOT, 'target', 'testmap-tests')
        os.makedirs(base, exist_ok=True)
        self.tmp = tempfile.TemporaryDirectory(dir=base)
        self.dir = self.tmp.name
        self.server = None

    def tearDown(self):
        if self.server:
            self.server.close()
        self.tmp.cleanup()

    def start(self, password='pw'):
        """Fake server (password `pw`) and the `server.properties` the probe reads."""
        self.server = FakeServer(world={S: 'minecraft:air', C: 'minecraft:stone'})
        with open(os.path.join(self.dir, 'server.properties'), 'w', encoding='utf-8') as f:
            f.write(f'rcon.port={self.server.port}\nrcon.password={password}\n')
        return self.server

    def write(self, name, lines):
        path = os.path.join(self.dir, name)
        with open(path, 'w', encoding='utf-8', newline='\n') as f:
            f.write('\n'.join(lines) + '\n')
        return path

    def guarded(self, fn):
        """Result or exception of `fn`, failing if it does not end within the guard."""
        out = {}

        def body():
            try:
                with contextlib.redirect_stdout(io.StringIO()):
                    out['value'] = fn()
            except BaseException as e:  # noqa: BLE001 (handed to the test)
                out['error'] = e

        t = threading.Thread(target=body, daemon=True)
        t.start()
        t.join(GUARD)
        self.assertFalse(t.is_alive(), 'still running at the guard')
        return out

    def vanilla(self, script, solo=None):
        script = self.write('script.txt', ['region 0 0 0 1 0 0'] + script)
        solo = self.write('solo.txt', solo or [
            '0 0 0 0 minecraft:air',
            '0 1 0 0 minecraft:stone',
            '1 0 0 0 minecraft:target',
        ])
        out = os.path.join(self.dir, 'out')
        res = self.guarded(lambda: blocks_probe.vanilla(self.dir, script, solo, out))
        self.assertNotIn('error', res, res.get('error'))
        trace = pathlib.Path(out + '.trace').read_text(encoding='utf-8').splitlines()
        real = pathlib.Path(out + '.txt').read_text(encoding='utf-8').splitlines()
        return res['value'], trace, real

    def test_refused_password_is_reported(self):
        self.start(password='wrong')
        res = self.guarded(lambda: blocks_probe.Rcon(self.dir))
        self.assertIsInstance(res.get('error'), ConnectionError)
        self.assertIn('refused', str(res['error']))

    def test_incomplete_frame_times_out(self):
        self.start().partial = True
        old = blocks_probe.READ_TIMEOUT
        blocks_probe.READ_TIMEOUT = 0.5
        try:
            res = self.guarded(lambda: blocks_probe.Rcon(self.dir).call('time query gametime'))
        finally:
            blocks_probe.READ_TIMEOUT = old
        self.assertIsInstance(res.get('error'), TimeoutError)

    def test_stopped_clock_ends_the_readout_and_writes_the_files(self):
        server = self.start()
        server.freeze_at = 1003
        # The probe's clock stands still until the server's one stops, then each reading jumps past
        # `STALL`: a slow machine cannot trigger the watchdog earlier.
        now = 0.0

        def monotonic():
            nonlocal now
            if server.time == server.freeze_at:
                now += blocks_probe.STALL + 1
            return now

        with mock.patch.object(blocks_probe, 'time', types.SimpleNamespace(monotonic=monotonic)):
            status, trace, real = self.vanilla(['setblock 0 0 0 minecraft:target', 'tick 10'])
        self.assertEqual(status, 1)
        self.assertTrue(any(line.startswith('# readout stopped') and 'stuck' in line for line in trace), trace)
        self.assertIn('setblock 0 0 0 minecraft:target', real)

    def test_state_after_the_last_tick_is_read(self):
        self.start()
        status, trace, _ = self.vanilla(['setblock 0 0 0 minecraft:target', 'tick 1'])
        self.assertEqual(status, 0)
        self.assertIn('# block after tick 0: 1 ticks read out of 1', trace)
        self.assertIn('1 0 0 0 minecraft:target', trace)

    def test_unknown_state_is_not_sent_as_a_block(self):
        server = self.start()
        # The server ends up with a state that singleplayer never had.
        server.trigger = ('setblock 0 0 0 minecraft:target', [(0, S, 'minecraft:gold_block')], None)
        _, trace, _ = self.vanilla(['setblock 0 0 0 minecraft:target', 'tick 3'])
        self.assertFalse([c for c in server.commands if c.endswith(' ?')])
        # Still `?` in the trace, with the states tried.
        self.assertIn('1 0 0 0 ? minecraft:target minecraft:air', trace)
        self.assertIn('2 0 0 0 ? minecraft:target minecraft:air', trace)

    def test_commands_after_the_last_tick_are_sent(self):
        for script in (['tick 2', 'setblock 1 0 0 minecraft:dirt'], ['setblock 1 0 0 minecraft:dirt']):
            with self.subTest(script=script):
                server = self.start()
                status, _, real = self.vanilla(script)
                self.assertEqual(status, 0)
                self.assertIn('setblock 1 0 0 minecraft:dirt', server.commands)
                at = real.index('setblock 1 0 0 minecraft:dirt')
                self.assertTrue(real[at + 1].startswith('tick '), real)
                server.close()

    def test_end_of_run_is_judged_at_the_server_tick(self):
        server = self.start()
        # C changes 5 ticks after the setblock on both sides; the server takes 8 ticks for the
        # nominal 4 (catch-up after a lag), the nominal readout ends before the change.
        server.trigger = ('setblock 0 0 0 minecraft:target', [(5, C, 'minecraft:dirt')], (3, 8))
        status, trace, real = self.vanilla(['setblock 0 0 0 minecraft:target', 'tick 4'])
        self.assertEqual(status, 0)
        self.assertFalse([line for line in trace if 'differs' in line], trace)
        ends = [line.split() for line in trace if not line.startswith('#')]
        self.assertIn(('1', '0', '0'), {tuple(e[1:4]) for e in ends})
        last = max(int(e[0]) for e in ends)
        self.assertGreaterEqual(int(real[-1].split()[1]), last)
        # Realigned singleplayer readout: the same change, at the same tick after the setblock.
        realigned = self.write('realigned.txt', [
            '0 0 0 0 minecraft:air',
            '0 1 0 0 minecraft:stone',
            '1 0 0 0 minecraft:target',
            '5 1 0 0 minecraft:dirt',
        ])
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            bad = blocks_probe.compare(realigned, os.path.join(self.dir, 'out.trace'))
        self.assertEqual(bad, 0, out.getvalue())
        self.assertIn('1 undetermined', out.getvalue())


if __name__ == '__main__':
    unittest.main()
