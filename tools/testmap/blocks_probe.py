"""Compares an assembly of blocks between the Rust singleplayer and the official server, tick by tick.

Three steps (the test server is shared and may lag, nothing is frozen):

1. `python blocks_probe.py vanilla <server-folder> <script> <singleplayer-readout> <output>`:
   replays the script on the server over RCON. Each group of commands between two
   `tick`/`wait` lines is sent as one batch, framed by two `time query gametime`; the real time of
   the group is noted. During a `tick N`, each position that changes in the singleplayer readout
   (nominal) is read by trying the states it takes in singleplayer (`execute if block x y z <state>`),
   each reading framed by two time reads (same value = snapshot of a single tick). Commands after
   the last `tick`/`wait` form one more group. After the last group, the whole region (cells that
   singleplayer never changed included) is read once more, each cell within a single tick. Writes
   `<output>.trace` (relative tick, position, state, or `?` followed by the states tried) and
   `<output>.txt`: the script with the real gaps between groups, followed by the ticks actually
   seen on the server, to be replayed in singleplayer.
2. Replay `<output>.txt` with the singleplayer probe (`RUSTCRAFT_PROBE`).
3. `python blocks_probe.py compare <realigned-singleplayer-readout> <output>.trace`: differences
   (a `?` whose singleplayer state is none of the states tried cannot be judged: undetermined).

Touches neither the time nor the server's rules. A player must stay connected (the test server
pauses without players): a server clock that does not move for `STALL` seconds stops the readout,
the files are still written and the exit status is 1. Reference scenarios: `scenarios-blocks/*.txt`
(zone 4000..4015; `kill` of dropped items at the top: no effect in singleplayer).
"""
import pathlib
import socket
import struct
import sys
import time

sys.path.insert(0, __file__.rsplit('\\', 1)[0].rsplit('/', 1)[0])
from rcon import props  # noqa: E402

# A server that sends nothing, or whose clock does not move, for this many seconds is stuck: the
# dedicated server's own watchdog stops a single tick at 60 s, and a server with no player pauses
# (its clock stops while RCON still answers).
READ_TIMEOUT = 60.0
STALL = 60.0


class Stalled(ConnectionError):
    """The server's game time did not advance for `STALL` seconds."""


class Rcon:
    def __init__(self, folder):
        p = props(folder)
        self.sock = socket.create_connection(('127.0.0.1', int(p['rcon.port'])), timeout=READ_TIMEOUT)
        self.req = 0
        self.best = None  # highest game time read so far, first read at `self.since`
        self.since = time.monotonic()
        try:
            self.call(p['rcon.password'], 3)
            # The official server answers a wrong password with the id -1 and keeps the connection.
            if self.rid == -1:
                raise ConnectionError('RCON password refused')
        except BaseException:
            self.sock.close()
            raise

    def close(self):
        self.sock.close()

    def call(self, body, kind=2):
        self.req += 1
        data = struct.pack('<ii', self.req, kind) + body.encode('utf-8') + b'\0\0'
        self.sock.sendall(struct.pack('<i', len(data)) + data)
        size = struct.unpack('<i', self._recv(4))[0]
        self.rid = struct.unpack('<ii', self._recv(8))[0]
        return self._recv(size - 8)[:-2].decode('utf-8', 'replace')

    def _recv(self, n):
        buf = b''
        while len(buf) < n:
            part = self.sock.recv(n - len(buf))
            if not part:
                raise ConnectionError('RCON closed')
            buf += part
        return buf

    def gametime(self):
        # An empty reply sometimes arrives (shared server): ask again.
        for _ in range(20):
            t = self.call('time query gametime')
            if 'game time is' in t:
                a = int(''.join(c for c in t if c.isdigit()))
                break
        else:
            raise ConnectionError(f'unreadable time: {t!r}')
        # Every loop that waits for a tick goes through here: a clock that stops ends it.
        now = time.monotonic()
        if self.best is None or a > self.best:
            self.best, self.since = a, now
        elif now - self.since > STALL:
            raise Stalled(f'game time stuck at {a} for {STALL:g} s (no player connected?)')
        return a


def load_trace(path):
    """Readout: {tick: [(pos, state)]} (deltas)."""
    deltas = {}
    for line in pathlib.Path(path).read_text(encoding='utf-8').splitlines():
        if line.startswith('#') or not line.strip():
            continue
        t, x, y, z, st = line.split(maxsplit=4)
        deltas.setdefault(int(t), []).append(((int(x), int(y), int(z)), st.strip()))
    return deltas


def states_at(deltas, upto):
    cur = {}
    for t in sorted(deltas):
        if t > upto:
            break
        for p, st in deltas[t]:
            cur[p] = st
    return cur


def vanilla(folder, script, solo, out):
    """Step 1; returns the exit status (1 if the readout had to stop early)."""
    deltas = load_trace(solo)
    history = {}  # states of each cell in the singleplayer readout, in order of appearance
    moving = {p for t, lst in deltas.items() if t > 0 for p, _ in lst}
    for t in sorted(deltas):
        for p, st in deltas[t]:
            history.setdefault(p, [])
            if st not in history[p]:
                history[p].append(st)
    watched = sorted(moving)
    final = states_at(deltas, max(deltas) if deltas else 0)
    lines = pathlib.Path(script).read_text(encoding='utf-8').splitlines()
    r = Rcon(folder)
    batch = []
    real = []  # lines of the realigned script
    trace = []
    notes = []
    t_solo = 0  # singleplayer tick of the last group
    g_last = None
    last_seen = {}
    status = 0

    def read(p):
        """State of the cell among the singleplayer ones: `?` and the states tried if none."""
        order = history[p]
        # Last seen state first (else the final singleplayer one): a single try most of the time.
        first = last_seen.get(p, final.get(p))
        if first is not None:
            order = [first] + [c for c in order if c != first]
        for cand in order:
            if 'passed' in r.call(f'execute if block {p[0]} {p[1]} {p[2]} {cand}'):
                last_seen[p] = cand
                return cand
        # Never retried as a state: `?` is not a block.
        last_seen.pop(p, None)
        return ' '.join(['?'] + order)

    def group(kind, n):
        nonlocal t_solo, g_last
        g0 = r.gametime()
        for c in batch:
            r.call(c)
        g1 = r.gametime()
        if g0 != g1:
            notes.append(f'# group before tick {t_solo} straddles {g1 - g0 + 1} ticks: uncertain results')
        if g_last is not None:
            gap = g1 - g_last
            # The previous group is followed by `gap` real ticks.
            real.append(f'tick {gap}')
            t_solo += gap
        real.extend(batch)
        batch.clear()
        g_last = g1
        seen = set()
        end = g1 + n
        while True:
            a = r.gametime()
            # The state after the last tick (`end`) is read too: the next group is sent after it.
            if a > end or (a == end and (kind != 'tick' or a in seen)):
                break
            if kind != 'tick' or a - g1 < 1 or a in seen:
                continue
            res = {p: read(p) for p in watched}
            b = r.gametime()
            if a != b:
                continue
            seen.add(a)
            for p, st in res.items():
                trace.append(f'{t_solo + a - g1} {p[0]} {p[1]} {p[2]} {st}')
        notes.append(f'# block after tick {t_solo}: {len(seen)} ticks read out of {n}')

    def end_summary():
        # The whole region, cells that singleplayer never changed included, each cell read within
        # a single tick after the last group: `compare` judges it against the realigned readout at
        # that tick (the server may be further than the nominal readout's end).
        a = r.gametime()
        for p in sorted(final):
            while True:
                if a - g_last < 1:
                    a = r.gametime()
                    continue
                got = read(p)
                b = r.gametime()
                if a == b:
                    break
                a = b
            trace.append(f'{t_solo + a - g_last} {p[0]} {p[1]} {p[2]} {got}')
        notes.append(f'# end: whole region read ({len(final)} cells)')

    try:
        for line in lines:
            s = line.strip()
            if not s or s.startswith('#') or s.startswith('region') or s.startswith('mark'):
                real.append(line)
                continue
            w = s.split()
            if w[0] not in ('tick', 'wait'):
                batch.append(s)
                continue
            group(w[0], int(w[1]))
        # Commands after the last `tick`/`wait` (or a script without any): one more group.
        if batch or g_last is None:
            group('wait', 0)
        end_summary()
    except OSError as e:
        notes.append(f'# readout stopped: {e}')
        status = 1
    finally:
        r.close()
    if g_last is not None:
        # The last group is followed by the ticks seen on the server, up to the last reading.
        real.append(f'tick {max(r.best - g_last, 1)}')
    pathlib.Path(out + '.trace').write_text('\n'.join(notes + trace) + '\n', encoding='utf-8', newline='\n')
    pathlib.Path(out + '.txt').write_text('\n'.join(real) + '\n', encoding='utf-8', newline='\n')
    print('\n'.join(notes))
    return status


def compare(solo, van):
    deltas = load_trace(solo)
    bad = 0
    unknown = 0
    n = 0
    for line in pathlib.Path(van).read_text(encoding='utf-8').splitlines():
        if line.startswith('#') or not line.strip():
            continue
        t, x, y, z, st = line.split(maxsplit=4)
        t, p, (st, *tried) = int(t), (int(x), int(y), int(z)), st.split()
        exp = states_at(deltas, t).get(p, 'minecraft:air')
        n += 1
        if st == '?' and exp not in tried:
            # The official state is none of the states tried, singleplayer has yet another one.
            unknown += 1
        elif exp != st:
            bad += 1
            if bad <= 40:
                print(f'tick {t} {p} singleplayer {exp} official {st}')
    print(f'{n} comparisons, {bad} differences, {unknown} undetermined')
    return bad


if __name__ == '__main__':
    if sys.argv[1] == 'vanilla':
        sys.exit(vanilla(*sys.argv[2:6]))
    else:
        compare(*sys.argv[2:4])
