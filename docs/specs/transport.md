# Transport: frames, compression, encryption (26.4.1)

Sources: community wiki "Java Edition protocol", reading of the official game (`decompilation` procedure), to be confirmed by capture.

## Frame
- Prefix: content length as a VarInt, **at most 3 bytes** (length ≤ 2,097,151). A wider prefix is a fatal error.
- A zero length is a fatal error.
- The sender refuses to send content whose prefix would exceed 3 bytes.

## When compression and encryption start
- The login agrees on them in two times: a threshold (VarInt) and keys (`authentication.md` § 2) are
  announced first and change nothing. They are in force from a packet that carries one byte of
  options: bit 0 encryption, bit 1 compression. It is either the "apply options" packet of the login
  phase or the last packet of the login (the byte ends it).
- The sender of that packet writes everything after it under the options. The receiver reads
  everything after it under them, acknowledges (an empty packet: "options applied", or the login's own
  acknowledgement), still without them, then writes under them too.
- Encryption asked without agreed keys is an error.

## Compression
- Frame content = VarInt "decompressed size" followed by the data.
- Decompressed size = 0: data sent as is.
- Otherwise: zlib data; the announced size must be **≥ threshold** and **≤ 8,388,608** (8 MiB), otherwise fatal error ("badly compressed packet"). The minimum check is active in the official client.
- Sending: compress if the size ≥ threshold, otherwise size 0 + raw data. Refuse to send beyond 8 MiB decompressed.
- Negative threshold received: compression disabled.

## Encryption
- AES-128 in CFB8 mode, no padding, applied to the whole byte stream (prefixes included), in both directions.
- Each direction has its own 16-byte key and its own initialization vector (`authentication.md` § 2), and its own state, kept throughout the connection.
- Order when sending: content → compression → length prefix → encryption. Reverse when receiving.
