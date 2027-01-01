# `rc-capture` capture format (`.rccap`)

Files are produced outside the repository (`%LOCALAPPDATA%\rustcraft-re\captures\`) and never committed.

- Header: 8 bytes `RCCAP\0\0\x01` (version 1).
- Then a sequence of records, one per decoded packet:
  - little-endian `u64`: nanoseconds since the connection was opened;
  - `u8` direction: 0 = server → client, 1 = client → server;
  - `u8` phase at the time of the packet: 0 handshake, 1 status, 2 login, 3 configuration, 4 play;
  - VarInt: packet length;
  - the decompressed, decrypted packet: VarInt id + body.

The proxy relays the bytes unmodified; it updates the phase and compression before forwarding, which guarantees that the other end cannot reply before the state change. Offline only (online, the traffic is encrypted end to end).

## Reference files the tests read

Both live in the captures folder; without them the tests that need them do nothing.

- `commands-op-<version>.bin`: body of the `commands` packet an operator of level 4 is sent by the dedicated server. No server
  is needed: run a copy of `tools/extractor/CommandsExtractor.java` with the dedicated selection of commands in place of the
  integrated one, then keep the last of the five trees of its output (each after its length, big-endian `u32`).
- The biggest `.rccap` whose client announces the current protocol: a session of the official client on the official dedicated
  server (offline mode), through `rc-capture`. Whoever makes it accepts the licence of the server first (`eula.txt`). Join in
  survival, without being an operator; walk far enough for some hundreds of chunks to come; open a chest and the inventory; let
  mobs and items be seen; leave by the menu.
