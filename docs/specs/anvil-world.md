# On-disk world format (26.4.1, data version 5141)

Sources: reading of the decompiled server (kept outside the repository), reworded; checked against the real world of
the test map (`server-test/rustcraft-test`, read from a copy, never opened for writing). Frame:
`docs/architecture.md` § 14 (Rust singleplayer reads and writes worlds in the official game's format). First
milestone: open an existing world, play in it, save it; no generation.

Conventions: all on-disk integers are **big-endian**. "NBT" = the game's binary format
(§ 1). File names, NBT keys and ids (`minecraft:…`) are data.

---

## 0. Layout of a 26.4.1 world

The layout changed compared with old versions (no more `playerdata/`, no more
`DIM-1`/`DIM1`, no more rules or weather in `level.dat`). The official game moves the
files of old worlds on opening. Rust singleplayer moves none yet: it **only opens worlds already
laid out this way**, and converts their data when they are older than 26.3 (§ 9).

```
<world>/
  level.dat, level.dat_old          world settings (§ 2)
  session.lock                      lock (§ 8.1)
  icon.png                          optional
  datapacks/                        world data packs (not interpreted at milestone 1)
  data/minecraft/*.dat              global data (§ 6.1)
  data/minecraft/maps/<n>.dat       maps, + last_id.dat
  players/data/<uuid>.dat(+_old)    players (§ 5)
  players/advancements/<uuid>.json  advancements
  players/stats/<uuid>.json         statistics
  dimensions/<namespace>/<name>/    one dimension, e.g. dimensions/minecraft/overworld
    region/r.<X>.<Z>.mca            block chunks (§ 3, § 4)
    entities/r.<X>.<Z>.mca          entities (§ 4.8)
    poi/r.<X>.<Z>.mca               points of interest (§ 4.9)
    data/minecraft/*.dat            dimension data (§ 6.2)
```

Seen on the test map: `overworld`, `the_nether`, `the_end` (the latter with
`ender_dragon_fight.dat`). A dimension without any chunk may have only `data/`.

---

## 1. On-disk NBT

- Root: type byte (10 = compound), **name** (`u16` string + modified UTF-8, empty in practice),
  payload. (Network NBT has no root name: `chunks.md`.)
- Types: 1 byte, 2 `i16`, 3 `i32`, 4 `i64`, 5 `f32`, 6 `f64`, 7 byte array (`i32` + bytes),
  8 string, 9 list (element type + `i32` + elements), 10 compound (typed, named entries
  up to type 0), 11 `i32` array, 12 `i64` array.
- **Heterogeneous lists (26.3 rule)**: a list whose elements do not all have the same type is
  written as a list of compounds; each element that is not a compound (or that is a compound
  reduced to a single empty key) is wrapped in a compound with **a single entry named `""`**.
  On reading, a compound with a single entry with key `""` is unwrapped. A homogeneous list stays
  native (e.g. biome palette: list of strings). Seen in block state palettes (§ 4.3).
- `.dat` files: whole NBT compressed with **gzip**. Tolerant reading recommended (gzip, otherwise zlib,
  otherwise raw).
- The game bounds the nesting depth (512); refuse beyond that rather than crash.

---

## 2. `level.dat`

Gzip. Root `{ Data: { … } }`. Keys seen in 26.3 (test world):

| Key | Type | Role |
|---|---|---|
| `DataVersion` | int | **5023** for 26.3 |
| `Version` | compound | `Id` (5023), `Name` (`"26.3"`), `Series` (`"main"`), `Snapshot` (byte) |
| `version` | int | 19133 (constant of the "anvil" format); 19132 before 1.2, refused everywhere: play, "Optimize World", upgrade, re-creation |
| `version_history` | list of int | data versions that opened the world (5023 appended unless it is already the last entry) |
| `LevelName` | string | displayed name |
| `LastPlayed` | long | ms since the epoch, rewritten on every save |
| `Time` | long | **game time** (ticks, +1 per tick; ≠ time of day, § 6.1 `world_clocks`) |
| `GameType` | int | default mode for new players (0 survival, 1 creative, 2 adventure, 3 spectator) |
| `difficulty_settings` | compound | `difficulty` (string `peaceful`/`easy`/`normal`/`hard`), `hardcore` (byte), `locked` (byte) |
| `spawn` | compound | `pos` (int[3]), `yaw`, `pitch` (float), `dimension` (string): the world's spawn point |
| `allowCommands` | byte | cheats allowed |
| `initialized` | byte | 1 |
| `WasModded` | byte | 0 (Rust singleplayer must not set it to 1, § 9) |
| `ServerBrands` | list of strings | brands that opened the world, once each in first-seen order; the server's own brand appended if new: `vanilla` (our brand, decision of 12/10, so the world is never shown as modded) |
| `DataPacks` | compound | `Enabled`, `Disabled` (lists of strings: `vanilla`, `file/<name>`, experimental flags) |
| `enabled_features` | list | optional (feature flags) |
| `removed_features` | list | optional |
| `singleplayer_uuid` | int[4] | owner's UUID in singleplayer (§ 5); absent on a dedicated-server world |

Reading: `Time` absent ⇒ 0; `spawn` absent ⇒ (0, 64?, 0) at the surface — see uncertain points.
Writing: the official game **rebuilds** `Data` from its model: the keys of the table above and
nothing else, anything another tool or an older version left there is lost at the first save
(`removed_features` is written only when it is not empty), and the root holds `Data` alone.
Rust singleplayer starts from the compound it read, updates `Time`, `LastPlayed`, `spawn`,
`difficulty_settings`, `GameType`, `singleplayer_uuid`, and at every save the version fields the
game rewrites whatever the file said (`Version`, `DataVersion`, `version`, `ServerBrands`,
`WasModded`, `version_history`, rules above), then drops the same keys. Renaming the world and
choosing its data packs only change their own key, in both.

Gzip files are read as far as their content goes, like in the game: a wrong checksum, or bytes after
the end, are nothing.

Safe replacement (§ 8.2) with backup copy `level.dat_old`. On opening: if `level.dat` is
unreadable, try `level.dat_old`. Recovery ("Restore" of the recovery screen): the damaged
`level.dat` is moved to `level.dat_corrupted_<YYYY-MM-DD_HH-MM-SS>` (local time), then
`level.dat_old` is moved to `level.dat` (no `level.dat_old` left).

---

## 3. `.mca` region files

A region = 32 × 32 chunks. Name `r.<X>.<Z>.mca` with `X = floor(cx / 32)`, `Z = floor(cz / 32)`
(division rounded toward −∞). Local index `i = (cx & 31) + (cz & 31) · 32`.

### 3.1 Header (8,192 bytes)
- Bytes 0–4095: 1024 `u32` "location" integers: `sector << 8 | sector_count`
  (sector = 4,096 bytes, counted from the start of the file; 24 bits of sector, 8 bits of
  count). 0 = chunk absent.
- Bytes 4096–8191: 1024 "timestamp" integers (seconds since the epoch, last write or
  erasure of the chunk).
- Location rejected (treated as absent, with a warning): sector < 2 (overlaps the header),
  count 0, or sector beyond the end of the file. **Only the header is authoritative**: seen on the test
  map, an entity region with a completely empty header still contains stale data
  in its sectors.
- Truncated header (file < 8,192 bytes): read what exists, the rest is 0.

### 3.2 Chunk within its sectors
At `sector · 4096`: `u32 length` (= bytes of the compressed stream **+ 1**), `u8 type`, then the stream.
- Types: **1 gzip, 2 zlib ("deflate", the game's default), 3 none, 4 LZ4 (block format of
  `lz4-java`)**, 127 = custom compression (a modified UTF string follows: the game refuses ⇒
  chunk unreadable). Unknown type ⇒ unreadable.
- LZ4 stream: blocks of a 21-byte header then the data: 8 bytes `LZ4Block`, a byte (method in the
  high half: `0x10` stored, `0x20` compressed; class of the block size in the low half,
  `1 << (10 + class)`), then in little-endian the data length, the length once decompressed, and
  the xxHash32 (seed `0x9747b28c`, 28 low bits) of the decompressed bytes. An empty block ends the
  stream; what follows it is not read. Checked against streams made by the game's own library.
- Bit `0x80` of the type: **external stream** in `c.<cx>.<cz>.mcc` (absolute chunk coordinates,
  in the region's folder); the sector then contains only a stub (`length = 1`,
  type `| 0x80`). The `.mcc` contains the compressed stream alone, with no header.
- Length 0 ⇒ "allocated but empty" (absent). Length − 1 > reserved space ⇒ truncated (unreadable).
- `xPos`/`zPos` differing from the place of the chunk (region file renamed or copied by hand, or no
  position at all): the chunk is used **where it is stored**, its block entities follow, its
  scheduled ticks are dropped, and the failure is told (§ 8.4). Same for the `Position` of an
  entity chunk.
- The choice of write type comes from the server property `region-file-compression`
  (`deflate`, `lz4`, `none`); Rust singleplayer writes **2 (zlib)**, and reads all four.

### 3.3 Writing a chunk (copy on write)
1. Compress; `size = 5 + stream`; `sectors = ceil(size / 4096)`.
2. If `sectors ≥ 256` (≈ 1 MiB): write the stream to a temporary file in the folder, reserve
   **1** sector, write the stub in it; the `.mcc` is put in place (rename) **after** the header.
   Otherwise: reserve `sectors` sectors and write the data in them; delete any old `.mcc`
   after the header.
3. Reservation: first free gap large enough in the map of occupied sectors (starting from the
   beginning; the end of the file counts as free). Sectors 0–1 are always occupied. The game
   keeps that map as a bit set and frees a chunk's old sectors without looking at the other
   slots: with two slots sharing sectors (damaged file), the other chunk can be overwritten
   later. Rustcraft counts the slots covering each sector and frees a sector only once no slot
   points at it (difference kept from before, `docs/quirks-to-reproduce.md`).
4. Update location and timestamp, **rewrite the whole header**, and only then free the
   old sectors. An abrupt stop thus leaves the old chunk intact, except for an external stream
   (step 2): stopped between the header and the rename, the header points to a stub whose `.mcc` is
   missing (chunk unreadable) or still the previous one (old chunk). The game has the same
   window; its order is kept. Rustcraft writes only the two
   words of the chunk (location, timestamp) when the rest of the header on disk already
   matches memory, the whole header otherwise (invalid slot cleared at opening, truncated
   header, failed write): the same bytes end up on disk.
5. Erasing a chunk (e.g. no entity left, § 4.8): location 0, timestamp = now,
   header rewritten, `.mcc` deleted, sectors freed.
6. On closing the file: **pad** up to the next multiple of 4,096 bytes (write a null byte
   at the last byte of the last sector), then force the write to disk. While the
   server is running, the size is therefore not necessarily a multiple of 4,096 (seen: 562 bytes left over).
7. "Synchronous writes" option (`sync-chunk-writes`, client setting `syncChunkWrites`): file
   opened in synchronous write mode. Rust singleplayer: normal write + `fsync` on closing and at the end
   of each full save.

---

## 4. Block chunk (NBT, `region/`)

### 4.1 Root
| Key | Type | Notes |
|---|---|---|
| `DataVersion` | int | 5141 |
| `xPos`, `zPos` | int | chunk coordinates |
| `yPos` | int | lowest section (−4 at the surface: −64 / 16) |
| `status` | string | generation state; **empty or absent string ⇒ chunk ignored** |
| `LastUpdate` | long | the world's `Time` at the chunk's last save |
| `InhabitedTime` | long | cumulative ticks with a player nearby (used for local difficulty) |
| `sections` | list | § 4.2 |
| `isLightOn` | byte | written **only** if it is 1: stored light is valid |
| `Heightmaps` | compound | § 4.5 |
| `block_entities` | list | § 4.6 |
| `block_ticks`, `fluid_ticks` | lists | § 4.7 |
| `PostProcessing` | list of lists of `short` | one list per section (index 0 = lowest section); each `short` = packed local position `x | y << 4 | z << 8` of a block taken up once the chunk and its 8 neighbours are `full` (a fluid flows, another block recomputes its shape), in the list's order, duplicates included. Filled in a `full` chunk whose neighbours were never all there (edge of the explored area), empty lists afterwards |
| `structures` | compound | `starts` (structure starts, by id, which a start no longer repeats in its own `id` since 26.4.1; read back: `generation-terrain.md` § 11.6) and `References` (by id, long array = packed chunks, `x` low bits / `z` high bits, containing the start) |
| `entities` | list | **only** in non-`full` chunks (entities waiting for generation) and in the chunks of a world of 1.16.5 or older (§ 4.8) |
| `UpgradeData` | compound | optional, blocks the conversion of an old world marked for a shape update (below) |
| `blending_data`, `retrogen` | compounds | optional, old worlds or generation blending (`retrogen`: below) |

`UpgradeData`: `Indices` (compound, one int array per section, by its number from the bottom: cells
`y << 8 | z << 4 | x`), `Sides` (byte, one bit per side or corner to walk whole, from the north then
clockwise), `neighbor_block_ticks` and `neighbor_fluid_ticks` (ticks held for the chunks around, as in
§ 4.7). Run once, when the chunk and its 8 neighbours are there, between `PostProcessing` and the
saved ticks (`rc-sim/src/upgrade_data.rs`): fences, panes and walls join, chests pair up. Until then it
is saved with the chunk, empty lists left out, and not at all once no list and no side is left.

`retrogen`: a chunk whose generation starts again from an earlier step. The conversion puts it on every
chunk of 26.3 or older past `noise_biomes`: biomes were saved by cells of 4 blocks, they are now saved
by block. Such a chunk comes with the status `noise_biomes`, its old cells in `noise_biomes` and no
`biomes`; `target_status` is the step it had reached. When it is read, only its biomes by block are
made again, from its cells and those of the 8 chunks around (their cells, or their blocks if they are
already of this version; its own edge goes on where there is none); its blocks, entities and ticks stay
as they are, it is back at the step it had reached, and it is written back so at the next save
(`rc-sim/src/biome_rerun.rs`). A chunk whose cells cannot be read is damaged.

26.4.1 statuses (generation order, read from the registry): `empty`, `structure_starts`,
`structure_references`, `noise_biomes`, `biomes`, `terrain` (groups noise, surface and caves of the old
versions), `features`, `initialize_light`, `light`, `spawn`, `full`. Seen on `r.0.0` of the test
map: 882 `full`, and at the border 68 `structure_starts`, 28 `initialize_light`, 24 `terrain`, 22
`biomes`.

**Milestone 1 (no generation)**: only `full` chunks are playable; an absent or non-`full` chunk is
treated as **empty** (air, full sky light, the dimension's default biome), it is
**never rewritten** (its original NBT stays in place, byte for byte), and a block placed in it
is refused (the chunk is not loaded on the server side).

**With the generation**: a chunk absent, not `full` or damaged (stream, NBT or section unreadable,
conversion stopped by its data, length beyond the sectors, external stream missing) is generated, and
saved over what was there, like the game. Only a chunk too old to convert, or that may be sound
(§ 8.4), is still left as above.

### 4.2 Section
Compound: `Y` (byte, section index), `block_states` (§ 4.3), `biomes` (§ 4.3), `noise_biomes` (64 biomes, 4×4×4 cells, only while the
generation still needs them), `BlockLight`
and `SkyLight` (optional, 2,048 bytes, § 4.4).
- A section that would have nothing to write is not written. Order: bottom to top.
- **Light** sections may exist outside the world bounds (`Y` = −5 and 20 at the
  surface): they only have `SkyLight`/`BlockLight`. To be kept.
- Block section missing within the bounds ⇒ air, default biome.
- An entry of the list that is not a compound is skipped, `Y` missing ⇒ 0, a field of another type than
  the one expected ⇒ left out. A light layer of another size than 2,048 bytes ⇒ damaged chunk.

### 4.3 Paletted containers (disk)
`{ palette: [...], data: long[]? }`.
- **Entries**: blocks 4,096, index `(y · 16 + z) · 16 + x`; biomes 4,096 too, one per block, same
  index; `noise_biomes` 64, index `(y · 4 + z) · 4 + x`.
- **Palette** always local on disk (never global ids).
  - Blocks: a block's **default** state is written as a **string** (`"minecraft:air"`);
    otherwise compound `{ id: "minecraft:oak_fence", properties: { east: "true", … } }` with **all**
    properties as strings. On reading, an absent property takes its default value;
    `properties` absent ⇒ default state. Since the palette mixes strings and compounds, the strings
    are wrapped as `{ "": "minecraft:stone" }` (§ 1); a palette of strings only is a list
    of strings.
  - Biomes: list of strings (`"minecraft:plains"`).
  - Unknown id: the game replaces it with the default value (air / default biome) while
    logging; Rust singleplayer does the same **and** refuses to rewrite this chunk (otherwise loss).
- **On-disk width** `b` depending on palette size `n`, `k = ceil(log2(n))`:
  - blocks: `n = 1` ⇒ 0 bits, no `data`; `k ≤ 4` ⇒ **4**; `k` from 5 to 8 ⇒ `k`; `k > 8` ⇒ `k`
    (in memory the game then switches to direct, but the disk keeps palette + `k` bits);
  - biomes: `n = 1` ⇒ 0 bits; otherwise `b = k` (1, 2, 3, then `k`).
- **`data`**: `b` bits per entry, `floor(64 / b)` entries per long, **never straddling two
  longs**, first entry in the low-order bits; length `ceil(entries / floor(64/b))`
  (checked: palette of 17 ⇒ 5 bits ⇒ 342 longs). Different length ⇒ corrupted chunk.
  The bits are palette indices (value outside the palette ⇒ corrupted).
- Writing: repack the palette (only the values present, in order of first
  appearance when walking the entries) before writing, like the game.

### 4.4 Light
`BlockLight`, `SkyLight`: 2,048 bytes = 4,096 nibbles, same index as the blocks; even entry
in the low nibble. Absent ⇒ unknown (not "zero"). If `isLightOn` is absent, the
official game recomputes all of the chunk's light on loading.
Rust singleplayer: on reading, if `isLightOn` is 1, the stored light is sent as is to the client
(format identical to `chunks.md` § "Chunk packet with light"); after block changes,
the light is recomputed by the engine of `lighting.md`, then rewritten with `isLightOn = 1`.
Without the mark (converted chunk, cached data erased by "Optimize World"), a finished chunk is lit
as soon as it is read, with the neighbours that are loaded, and again as each of the others comes
(`rc-sim/src/relight_on_load.rs`); it is marked, and saved, once its 8 neighbours are there. The
game waits for the 8 first.
- **What crosses the borders**: only light computed since the chunks were loaded. The chunk starts dark;
  its own sources spread into it and into its neighbours, stopping at a cell that already has as much
  light. The light a neighbour was read with does not come in: next to its torch, or under a roof open on
  its side, the chunk keeps a **dark seam**, sent to the players and saved like that. Light a neighbour
  received or computed since then does come in, and so does that of a neighbour just generated: a furnace
  lit in the neighbour while the chunk still waits for its other neighbours keeps lighting it. Where the
  light of the neighbour goes down, the game clears the cells and lets light in again; what they hold
  afterwards comes in too, even if it was there before.
- **How long the seam stays**: in the game, until a block whose light properties change next to it pulls
  the light in, and only where that light reaches. Here the relight after a change computes its whole
  zone (15 blocks around) again, so a change nearby is enough and the zone is complete.

### 4.5 Heightmaps
`Heightmaps`: one long array per type. 256 columns, index `x + z · 16`, value = `y_free −
y_min` (first height above the highest retained block; 0 = empty column), width
`ceil(log2(height + 1))` = 9 bits at the surface (384 + 1), 7 per long, **37 longs**; same packing
as § 4.3. Seen: value 5 on the flat map (grass at y −60, free at −59, `−59 − (−64) = 5`).
- Types of a `full` chunk: `WORLD_SURFACE` (non-air), `OCEAN_FLOOR` (blocks movement by
  material), `MOTION_BLOCKING` (tag `blocks_motion_in_heightmap` or non-empty fluid),
  `MOTION_BLOCKING_NO_LEAVES` (same excluding foliage). The `_WG` variants only exist during generation.
- The client receives `WORLD_SURFACE`, `MOTION_BLOCKING`, `MOTION_BLOCKING_NO_LEAVES`.
- Type absent on loading ⇒ the game recomputes it; a **wrong** type stays wrong. Hence: Rust singleplayer
  keeps the maps up to date on every block change, or failing that **deletes them** from the
  modified chunk before writing.
- Recomputation (seeding): for each column, descent from the top of the highest non-empty
  section; pure air is skipped, every other block is tested against each still-open map, the
  first one that accepts it takes `y + 1`. No block accepted: bottom of the world.
- Update on a placement at (x, y, z), maps in the order `MOTION_BLOCKING`,
  `MOTION_BLOCKING_NO_LEAVES`, `OCEAN_FLOOR`, `WORLD_SURFACE`; let `h` be the current free height:
  y ≤ h − 2 → nothing; block accepted and y ≥ h → `y + 1`; block refused and y = h − 1 → descent from
  y − 1 to the first accepted block (`+ 1`), otherwise bottom of the world. Done by Rust singleplayer
  (`rc-sim/chunk.rs`), maps written as is on save (W12, 18 Oct).

### 4.6 Block entities
List of compounds: `id`, `x`, `y`, `z` (absolute), `keepPacked` (byte), `components` (item
components carried by the block, often empty), plus the type's own fields (e.g. comparator:
`OutputSignal`; chest: `Items` [{`Slot`, `id`, `count`, `components`}], `CustomName`, `Lock`,
`LootTable`…; sign: `front_text`/`back_text`, `is_waxed`). Milestone 1: Rust singleplayer **keeps the
compound it read as is** and only modifies it for the blocks it knows how to handle; a block entity whose
block disappears is deleted; a placed block that requires one creates a minimal one (`id`, `x`, `y`, `z`,
`components: {}`). A container read with a `LootTable` is empty: the `Items` written beside it do not count.

### 4.7 Scheduled ticks
`block_ticks` / `fluid_ticks`: compounds `{ i: block or fluid id, x, y, z (absolute),
t: remaining delay (ticks), p: priority (int, −3 "extremely high" … 3 "extremely low", 0
normal) }`. On loading: due time = current `Time` + `t`. On writing: `t = due time − Time`.
The order of the list is the execution order at equal due time and priority: keep it. Seen: water
(`t` 4 or 9), observer (`t` 2). Engine: `block-behaviours.md` § 1.3. Milestone 1 without
behaviours: reread and rewrite the list **as is** (delays unchanged) for unmodified
chunks; see uncertain points for modified chunks.

### 4.8 Entity regions (`entities/`)
Same `.mca` container. Root: `DataVersion`, `Position` (int[2] = chunk), `Entities` (list).
An entity: `id`, `UUID` (int[4], most significant first), `Pos` (3 doubles), `Motion` (3 doubles),
`Rotation` (2 floats: yaw, pitch), `OnGround`, `fall_distance` (double), `Fire` (short), `Air`
(short), `PortalCooldown`, `Invulnerable`, optional `CustomName`, `CustomNameVisible`, `Silent`,
`NoGravity`, `Glowing`, `Tags`, `Passengers` (list of nested entities), `data`, then the specific
fields (e.g. item frame: `Item`, `Facing`, `block_pos`, `ItemRotation`, `ItemDropChance`, `Fixed`,
`Invisible`; mobs: `Health`, `attributes`, `equipment`, `Brain`, `PersistenceRequired`…).
- The `entities` a chunk itself holds come to life when it becomes `full`, before its entity file is
  read: of two with the same UUID, the one of the chunk stays. The chunk is then saved without them,
  the entity file with them. Rust singleplayer (`rc-sim/src/chunk_entities.rs`): they stay in the chunk
  as long as the entity file cannot be read nor written, and a chunk never rewritten (unknown block)
  gives them only until its entity file has something for it.
- The entity chunk is written **in full** on each save of its entities; if none
  remain, the location is **erased** (§ 3.3.5).
- Milestone 1: entities kept as raw NBT, rewritten as is (except those removed by the
  player, § integrated-server.md).

### 4.9 Points of interest (`poi/`)
Root: `DataVersion`, `Sections` (compound indexed by the section Y as text: `"-4"`), each
section `{ Valid: byte, Records: [{ pos: int[3], type: "minecraft:home", free_tickets: int }] }`.
The official game only rebuilds a section **if `Valid` is 0 or if it is absent** (and the
block section contains a "point of interest" state: beds, workstations, bell, beehives,
Nether portal, lodestone…). It walks the section along x, then up, then along z, and keeps the whole
record of a position that still has such a state, even of another type; so does singleplayer. Rust singleplayer rule: when a block change adds or removes a
point-of-interest state, write the matching `poi` section with `Valid = 0` (keeping its
`Records`); the official game will fix it.

---

## 5. Players (`players/data/<uuid>.dat`)

Gzip. UUID as text with dashes. In singleplayer, the game loads the file of the UUID `singleplayer_uuid`
from `level.dat` for the owner (whatever their session UUID), their own without that key; the player nonetheless
keeps the UUID of their account, even when the file read holds another: the file, the statistics and the advancements are
saved under it, and it replaces `singleplayer_uuid` in `level.dat`. The file of the former owner stays as it was. Rust
singleplayer does the same. A stack whose item is not in the registry is not read, hence lost at the next save.

Useful fields (seen and read):
| Key | Content |
|---|---|
| `DataVersion` | 5023 |
| `Pos`, `Motion` (3 doubles), `Rotation` (yaw, pitch), `OnGround`, `fall_distance` | physical state |
| `Dimension` | `"minecraft:overworld"` |
| `playerGameType`, `previousPlayerGameType` | mode (int; absent ⇒ the world's default mode) |
| `abilities` | `flying`, `mayfly`, `instabuild`, `invulnerable`, `mayBuild` (bytes), `walkSpeed` (0.1), `flySpeed` (0.05) |
| `Health` (float), `AbsorptionAmount`, `HurtTime`, `DeathTime`, `Fire`, `Air` | health |
| `foodLevel`, `foodSaturationLevel`, `foodExhaustionLevel`, `foodTickTimer` | hunger (`server-gameplay.md` § 1.2) |
| `XpLevel`, `XpP`, `XpTotal`, `XpSeed`, `Score` | experience |
| `SelectedItemSlot` | held slot 0–8 |
| `Inventory` | list `{ Slot: byte 0–35, id, count: int, components? }`; 0–8 hotbar, 9–35 bag; empty slots absent |
| `equipment` | optional compound `head`, `chest`, `legs`, `feet`, `offhand`, `body` → stack `{ id, count, components? }` |
| `EnderItems` | list `{ Slot 0–26, … }` |
| `attributes` | `[{ id, base, modifiers? }]` (e.g. interaction ranges 4.5 / 3.0) |
| `active_effects`, `respawn`, `LastDeathLocation`, `RootVehicle`, `ender_pearls`, `ShoulderEntityLeft/Right`, `entered_nether_pos`, `raid_omen_position`, `recipeBook`, `warden_spawn_tracker`, `seenCredits`, `post_effects`, `Brain`, `SleepTimer`, `spawn_extra_particles_on_fall`, `current_impulse_context_reset_grace_time` | optional: kept as is |

Item stack (common format): `id`, `count` (int, default 1), `components` (components differing
from the default values, format of `item-components.md`).

Reading: `.dat`; if it is there and cannot be read, it is copied to
`<uuid>_corrupted_<YYYY-MM-DD_HH-MM-SS>.dat` (local time) and `.dat_old` is read. Missing
file ⇒ new player (world spawn point, `GameType`). A file that is read but not converted keeps the
player out of the world (`datafix.md`, "Without the tables" and "Failed"). Writing: temporary file
`<uuid>-<random>.dat` in `players/data`, then safe replacement with `.dat_old` (§ 8.2). The
`advancements/` and `stats/` files are not touched at milestone 1.

---

## 6. `data/` data

Each file: gzip, `{ data: { … }, DataVersion: int }`, written **directly** (without a temporary
file) by the game; Rust singleplayer still uses the safe replacement (§ 8.2) without `_old`.

### 6.1 Global (`<world>/data/minecraft/`)
- `game_rules.dat`: `data` = rules `"minecraft:<name>"` → byte (boolean) or int. E.g.
  `minecraft:advance_time`, `minecraft:advance_weather`, `minecraft:keep_inventory`,
  `minecraft:fall_damage`, `minecraft:player_movement_check`, `minecraft:max_entity_cramming`…
  Rule absent ⇒ the game's default value.
- `world_clocks.dat`: per clock of the `minecraft:world_clock` registry (`minecraft:overworld`,
  `minecraft:the_end`, those of the data packs) `{ total_ticks: long, partial_tick: float, rate:
  float, paused: byte }`; this is the **time of day** (`environment.md` § 2). `partial_tick` (the
  fraction of a tick a fractional rate leaves over), `rate` and `paused` are left out at their
  default value (0, 1, false); a `rate` that is not above zero makes the game refuse the clock,
  which then starts from zero. A clock absent from the file starts at zero; a saved clock that
  the registry no longer knows is dropped.
- `weather.dat`: `raining`, `thundering` (bytes), `rain_time`, `thunder_time`,
  `clear_weather_time` (ints, remaining ticks).
- `world_gen_settings.dat`: `seed`, `generate_structures`, `bonus_chest`, `dimensions` (generator
  per dimension). Read for information at milestone 1 (generation later).
- `scheduled_events.dat`: the `/schedule` queue, `{ events: [ { trigger_time: long, id: string,
  callback: { type: "minecraft:function" | "minecraft:function_tag", id: identifier } } ] }` in
  run order (due tick, then scheduling order); `id` is what `clear` and `append` compare
  (`ns:path`, `#ns:path` for a tag). Written empty at the first save when missing or unreadable;
  read back event by event in the file's order (an id already waiting for the same tick skipped,
  an event with a missing field, an unknown callback type or an invalid identifier skipped).
- `scoreboard.dat`, `custom_boss_events.dat`, `random_sequences.dat`, `stopwatches.dat`: kept as
  is at milestone 1.
- `maps/<n>.dat` (one map per file) and `maps/last_id.dat` (`data.map` = last number):
  kept; format described in `maps.md` on the client side.

### 6.2 Per dimension (`dimensions/…/data/minecraft/`)
- `world_border.dat`: `center_x`, `center_z`, `size`, `lerp_target`, `lerp_time`, `safe_zone`,
  `damage_per_block`, `warning_blocks`, `warning_time`.
- `chunk_tickets.dat`: persistent tickets `{ chunk_pos: int[2], level, type, ticks_left }`:
  `minecraft:forced` (`/forceload`, level 31) and `minecraft:portal` (level 30, up to 300 ticks);
  `ticks_left` (long) is left out at 0. Rewritten whole from memory.
- `raids.dat`: `tick`, `next_id`, raids in progress.
- `ender_dragon_fight.dat` (End).
All kept as is at milestone 1, except `world_border` (read to send it to the client).

---

## 7. Unknown fields and rewrite fidelity

Principle: **Rust singleplayer rewrites the compound it read**, replacing only the keys it
handles; any unknown key (including from a future version or a mod) is copied as is.
- Modified chunk: replace `sections` (blocks, unchanged biomes copied, light), `Heightmaps`,
  `block_entities`, `block_ticks`/`fluid_ticks` if handled, `LastUpdate`, `InhabitedTime`; keep
  `structures`, `PostProcessing`, `UpgradeData`, `blending_data`, etc.
- What the chunk keeps of the compound between saves need not hold what memory holds: a section
  memory gives back byte for byte (palette as held, keys in our order or in the game's) keeps only
  its key order. The game writes a compound in the order of its hash table (Java string hash,
  spread, 16 slots doubled past three quarters, ties in insertion order); it inserts a section's
  keys as `block_states`, `biomes`, `BlockLight`, `SkyLight`, `Y`, and a block state's properties
  by name from the last.
- Unmodified chunk: **do not rewrite it** (not even for `LastUpdate`).
- Unhandled entities and block entities: original raw NBT.
- Write `DataVersion = 5023` wherever we write.

---

## 8. Safe writing

### 8.1 `session.lock` lock
On opening: create/open `session.lock`, write the 3 UTF-8 bytes of "☃" (U+2603) in it, force
to disk, then take an **exclusive system lock** on the file (non-blocking). Failure ⇒ the
world is already open (official game, server or other instance): refuse to open. Keep the lock
until fully closed (after the last write). To know whether a world is locked
(world list): try the lock and release it immediately; access denied ⇒ locked; file
absent ⇒ free.

### 8.2 Replacing a file
1. Write the new content to a temporary file in the **same folder** (`level<random>.dat`,
   `<uuid>-<random>.dat`) and force it to disk.
2. If the target exists: delete the old backup copy, rename the target to the backup copy
   (`level.dat_old`, `<uuid>.dat_old`).
3. Delete the target if it still exists; rename the temporary file to the target.
4. Each step is retried up to 10 times (files locked by an antivirus on Windows).
   If the final rename fails, restore the target from the backup copy.
Regions: no temporary file, but copy on write of the sectors (§ 3.3).

Rust singleplayer: the final rename replaces a target still there in one step, without the deletion
of step 3 (a file without backup copy is never missing), and a temporary whose write failed is
deleted.

### 8.3 Order of a full save (like the game)
Players → chunks of each dimension (blocks, entities, poi) → `level.dat` → `data/`. On
closing: same, then closing the regions (padding, § 3.3.6), then releasing the lock.

### 8.4 What the host is told
A failure to read or write a chunk (blocks, entities, points of interest) is shown to the host
alone, over any screen, and goes on being shown once the world is left (closing save): system
notification with a red title `chunk.toast.loadFailure` or `chunk.toast.saveFailure` (argument
`[x, z]`), message `chunk.toast.checkLog`, 5 s; one for the reads and one for the writes, a new
failure replacing the one shown. Its details go to
`debug/chunk-<world folder>-<date>-server.txt` in the game folder (layout of a crash report, title
"Minecraft Chunk IO Error Report", section "Chunk Info": level, dimension, storage `chunk`,
`entities` or `poi`, position), unless less than 8,192 bytes are left.
- Reported: input/output errors, stream, NBT or section damaged, conversion stopped by the data, chunk
  in the wrong place. Rust singleplayer: also when the generation of a neighbour is the first to read the
  chunk (then only its input/output errors and damage), once for both readers.
- Only logged, the chunk being taken as absent: header cut, length beyond the sectors, unknown
  compression, external stream missing. The `.dat` files are only logged too.
- An entity chunk that could not be read is never written over, except one cut short or whose external
  stream is missing: nothing can be got from it any more, it is written anew as soon as an entity lies
  there. Rust singleplayer: one of unknown compression is kept (the game writes it anew too).
- Points of interest that could not be read are found again from the blocks and saved, like the game:
  only the claims of the villagers are lost.
- Rust singleplayer: a block chunk that may be sound is never written over either (the game makes new
  terrain there), and the chunks whose generation reaches it are not made: unknown compression,
  input/output error, region file that is there but does not open (its chunks count as absent only
  when there is no such file, or a folder in its place), chunk of a newer version not readable here.
- Rust singleplayer: what an input/output error kept from being read (blocks, entities, and the chunks
  not made because of it) is read again away from the server thread, 5 s later then twice
  as long after each failure (up to 2 min 40 s), without telling the host again. Once read, it
  is sent to the players that have the place in view, its entities beside those that came there in the
  meantime, and saved again like any other. Until then nothing that lies there is saved.
- An unknown block is read as air and an unknown biome as the default one, by the generation of the
  neighbours too: the rest of the chunk is kept.
- Less than 64 MiB left under the world: "low disk space" notification (`miscellaneous.md` § 5.7)
  when the world opens, after each save of a running world (not the closing one) and after each
  failure. The free space is unknown (never low) outside Windows and 64-bit Linux.

### 8.5 "Optimize World"
`level.dat` is first read, converted and written back (the game would fall back on `level.dat_old`,
we do not: the "Edit" screen does not open on a damaged file), its former version kept as
`level.dat_old`: version fields and `LastPlayed` of now, no brand added. A damaged file, one whose
conversion fails, or a world whose files are still to be moved: nothing is written, back to the title
screen. The dimensions worked on are those of the world, data packs included. The chunks counted are
those with a sound header: known compression, length from 1 to the reserved sectors + 1, or external
stream present. The first chunk whose conversion fails, or whose data are damaged past their first
bytes, ends the whole work (status `optimizeWorld.stage.failed`, then back to the list as when it is
finished): it is neither "converted" nor "skipped", its file does not move the bar on, those before
it stay rewritten.

Damaged, but only "skipped" (the end of its file, not of the work), is a chunk the disk does not give,
or one with nothing to read from the start: no data, an end mark, a root that is not a compound, a
stream that fails at once. The game decompresses as it reads, 512 compressed bytes and at most 8 KiB
of result at a time (LZ4: a block), and a piece that fails gives nothing: a small chunk with a wrong
checksum is "skipped", a large one stops everything, and one whose data end before the damage is
converted like any other.

---

## 9. Compatibility and refusals

- `level.dat` `DataVersion` (rules and limits in `datafix.md`; refusing everything but the current version was the
  rule before the conversion existed):
  - 5141 ⇒ opened as it is;
  - older, or none ⇒ **refused for now**, nothing of it is written: the conversion rules of 26.4.1 are not
    all there (`datafix.md`). Once they are: 4899 and later opened, data converted as it is read;
    before, upgraded first, its files moved, then opened;
  - newer ⇒ opened as it is, like the game, after the backup the world list offers.
- Chunk with `DataVersion` < 5141, or none, whatever the world's own version: converted as it is read.
- World data pack other than `vanilla` that adds registries (biomes, dimensions…): taken at the
  opening, terrain included (`integrated-server.md`, "Data packs and terrain"). The dimensions a
  pack declares are not written back to `world_gen_settings.dat`, unlike the game: a world whose
  pack is removed loses them here, and keeps them in the game.
- Never write `WasModded = 1` nor add a brand other than `vanilla` to `ServerBrands` without an
  explicit decision: the official game would flag the world as modded.

---

## Uncertain points

- Default value of an absent `spawn` (exact height) not verified; all real worlds
  have it.
- Scheduled ticks of a chunk modified without a behaviour engine: keeping them as is may
  trigger, once reopened by the official game, a tick on a replaced block (the game generally ignores a tick
  whose block no longer matches). To be confirmed block by block when the engine arrives.
- `InhabitedTime`: exact increment rule (per tick, if a player is within the simulation radius)
  not reread; no visible effect at milestone 1.
- Exact list of "point of interest" states: to be extracted from the game's data by
  the extractor rather than by hand.
