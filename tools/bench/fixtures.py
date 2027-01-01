"""Game-folder fixtures of the off-world scenes of the bench (`scenes.py`): server list with fake
local status servers (favicons), a proxy that never answers, extra worlds in the world list,
resource and data packs. All of it is written into the staged game folder; nothing listens outside
127.0.0.1.
"""
import base64
import json
import os
import shutil
import socket
import struct
import sys
import threading
import zipfile
import zlib

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from game_version import PROTOCOL, VERSION  # noqa: E402
import nbt  # noqa: E402

STATUS_PORT = 25601
PROXY_PORT = 25621


# --- Images ---------------------------------------------------------------------------------


def png(width, height, pixel):
    """PNG (RGB, 8 bits) whose pixel (x, y) is `pixel(x, y)` -> (r, g, b)."""
    raw = b"".join(b"\0" + bytes(c for x in range(width) for c in pixel(x, y)) for y in range(height))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def icon(k):
    """64 × 64 icon number `k`: checkerboard of two colours drawn from k."""
    a = ((k * 53) % 256, (k * 97) % 256, (k * 31 + 80) % 256)
    b = (255 - a[0], 255 - a[1], 255 - a[2])
    return png(64, 64, lambda x, y: a if (x // 8 + y // 8 + k) % 2 else b)


# --- Server list and fake status servers -----------------------------------------------------


def write_servers(game, n, port=STATUS_PORT):
    """`servers.dat` (uncompressed, like the game) listing `n` servers on 127.0.0.1:port…port+n-1."""
    servers = [{"name": (nbt.STRING, f"Perf server {k + 1}"), "ip": (nbt.STRING, f"127.0.0.1:{port + k}")}
               for k in range(n)]
    nbt.write_raw(os.path.join(game, "servers.dat"), {"servers": nbt.List(nbt.COMPOUND, servers)})


def varint(v):
    out = bytearray()
    v &= 0xFFFFFFFF
    while True:
        b = v & 0x7F
        v >>= 7
        out.append(b | (0x80 if v else 0))
        if not v:
            return bytes(out)


def read_varint(conn):
    v, shift = 0, 0
    while True:
        b = conn.recv(1)
        if not b:
            raise ConnectionError("closed")
        v |= (b[0] & 0x7F) << shift
        if not b[0] & 0x80:
            return v
        shift += 7


def read_packet(conn):
    n = read_varint(conn)
    data = b""
    while len(data) < n:
        part = conn.recv(n - len(data))
        if not part:
            raise ConnectionError("closed")
        data += part
    return data


def packet(packet_id, body):
    data = varint(packet_id) + body
    return varint(len(data)) + data


def status_json(k):
    """Status of fake server `k`: the game's version, 3 + k players of 20, MOTD, favicon."""
    return json.dumps({
        "version": {"name": VERSION, "protocol": PROTOCOL},
        "players": {"max": 20, "online": 3 + k, "sample": [{"name": f"Player{k}{i}", "id": f"00000000-0000-3000-8000-{k:06d}{i:06d}"}
                                                          for i in range(3)]},
        "description": {"text": f"Perf server {k + 1}", "color": "gold"},
        "favicon": "data:image/png;base64," + base64.b64encode(icon(k)).decode(),
    })


def serve_status(conn, k):
    """Handshake, status request, ping: answered like a server of the version."""
    # Anti-hang guard only: a client slowed down by a loaded machine must still get its answers.
    conn.settimeout(120)
    read_packet(conn)  # handshake (protocol, address, port, intent)
    while True:
        data = read_packet(conn)
        if data[:1] == b"\x00":
            text = status_json(k).encode()
            conn.sendall(packet(0, varint(len(text)) + text))
        elif data[:1] == b"\x01":
            conn.sendall(packet(1, data[1:9]))
            return


class StatusServers:
    """`n` fake status servers on 127.0.0.1, port `port` + k (`port` 0: ports chosen by the
    system, read from `ports`), for the time of a `with`."""

    def __init__(self, n, port=STATUS_PORT):
        self.stop = threading.Event()
        # Connections being served, so that the end of the `with` can cut them.
        self.lock = threading.Lock()
        self.conns = set()
        self.socks = []
        for k in range(n):
            s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            s.bind(("127.0.0.1", port + k if port else 0))
            s.listen(4)
            s.settimeout(0.5)
            self.socks.append(s)
        self.ports = [s.getsockname()[1] for s in self.socks]
        self.threads = [threading.Thread(target=self._loop, args=(s, k), daemon=True) for k, s in enumerate(self.socks)]

    def serve(self, conn, k):
        serve_status(conn, k)

    def _loop(self, s, k):
        while not self.stop.is_set():
            try:
                conn, _ = s.accept()
            except OSError:
                continue
            with self.lock:
                if self.stop.is_set():
                    conn.close()
                    return
                self.conns.add(conn)
            with conn:
                try:
                    self.serve(conn, k)
                except (OSError, ConnectionError):
                    pass
                finally:
                    with self.lock:
                        self.conns.discard(conn)

    def __enter__(self):
        for t in self.threads:
            t.start()
        return self

    def __exit__(self, *_):
        with self.lock:
            self.stop.set()
            serving = list(self.conns)
        # A client that opened a connection and stopped writing holds its thread in a read until
        # the 120 s guard: shutting the connection down wakes that read at once (a close from
        # this thread would not on Linux); the serving thread then closes its own socket.
        for conn in serving:
            try:
                conn.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
        for t in self.threads:
            t.join(timeout=2)
        for s in self.socks:
            s.close()


class SilentServer(StatusServers):
    """One port that takes every connection, reads what comes and never answers: account services
    out of reach behind the launcher's proxy, for the time of a `with`."""

    def __init__(self, port=PROXY_PORT):
        super().__init__(1, port)

    def serve(self, conn, k):
        while conn.recv(4096):
            pass


# --- Worlds, resource and data packs ----------------------------------------------------------------


def write_worlds(game, model, n):
    """`n` extra worlds in the world list: the model's `level.dat` renamed, its own icon and
    play date each (no terrain: the list reads only the summary)."""
    level = nbt.read_dat(os.path.join(model, "level.dat"))
    for k in range(n):
        d = os.path.join(game, "saves", f"Perf world {k + 1:02d}")
        os.makedirs(d, exist_ok=True)
        level["Data"]["LevelName"] = (nbt.STRING, f"Perf world {k + 1:02d}")
        level["Data"]["LastPlayed"] = (nbt.LONG, 1_780_000_000_000 - k * 3_600_000)
        nbt.write_dat(os.path.join(d, "level.dat"), level)
        with open(os.path.join(d, "icon.png"), "wb") as f:
            f.write(icon(100 + k))


def write_resource_packs(game, n):
    """`n` zipped resource packs (description, icon; no assets), declared for every 26.x format."""
    d = os.path.join(game, "resourcepacks")
    if os.path.exists(d):
        shutil.rmtree(d)
    write_zipped_packs(d, n)


def write_data_packs(world, n):
    """`n` zipped data packs (nothing in them) next to those the world already has."""
    write_zipped_packs(os.path.join(world, "datapacks"), n)


def write_zipped_packs(d, n):
    os.makedirs(d, exist_ok=True)
    for k in range(n):
        meta = {"pack": {"description": f"Perf pack {k + 1}", "min_format": 65, "max_format": 999}}
        with zipfile.ZipFile(os.path.join(d, f"perf-pack-{k + 1:02d}.zip"), "w", zipfile.ZIP_DEFLATED) as z:
            z.writestr("pack.mcmeta", json.dumps(meta))
            z.writestr("pack.png", icon(200 + k))
