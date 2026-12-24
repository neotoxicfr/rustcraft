# Integrated server: the minimum to join and play (26.3, Rust singleplayer `rc-sim`)

Sources: reading of the decompiled server and integrated server (kept outside the repository), reworded. Context:
`docs/architecture.md` § 14. First milestone: open an **existing** world (`anvil-world.md`), move
around in it, place and break blocks, manage the inventory, let time and weather pass, save;
no generation, no mob AI.

Cross-references (not repeated here): handshake, configuration and entering the game on the client side →
`connection.md`; chunk packet contents, registries, paletted containers → `chunks.md`;
player physics and sending its position → `movement.md`; mining, placing, sequences and
prediction → `interactions.md`; tick rate (`ticking_state`), miscellaneous → `protocol-supplements.md`;
entity packets → `entities.md`; windows and clicks → `inventories.md`; clocks and time →
`environment.md` § 2; order of the phases of a world tick, scheduled ticks →
`block-behaviours.md` § 1; health, hunger, modes, respawn → `server-gameplay.md` § 1.

---

## 0. Client ↔ simulation boundary

- Same process, thread(s) dedicated to `rc-sim`, **in-memory channels** in both directions. No
  encoding, no compression, no encryption: the simulation directly produces the
  events that the client today draws from network decoding (`rc-client`: `Event`, entity
  events, already-decoded chunks), and receives the messages that `Link` serializes today (position,
  inputs, actions, clicks…). Above this boundary, the client keeps exactly its code.
- In what follows, packet names (`login`, `player_position`…) designate the corresponding
  **logical message**; their content is that of the packet described in the client specs.
- The local player is the **singleplayer owner**: the official game spares them the speed check
  (§ 4.2) and the keep-alive (§ 2.5).
- As long as the official game itself considers the connection "in memory", it sends **all**
  pending chunks at each tick (no quota, § 3.2): same rule here.

---

## 1. Opening the world (before the player)

1. Take the `session.lock` lock (`anvil-world.md` § 8.1); refusal ⇒ message "world already open".
2. Read `level.dat` (§ 2 of `anvil-world.md`), `data/minecraft/game_rules.dat`, `weather.dat`,
   `world_clocks.dat`, `world_gen_settings.dat` (seed, flat type), and per dimension
   `world_border.dat`. Refusal if the data version is not 5023 (`anvil-world.md` § 9).
3. Registries and tags: built from the jar's data (rc-data / extractor), **the same as
   those of a vanilla server** (dimensions, biomes, damage types, variants…), in the same order
   of entries (§ 2.2).
4. Worlds: overworld, Nether, End (registration order), each with its height (dimension
   type) and its `dimensions/minecraft/<name>/` folder.
5. Nothing is loaded in advance (the official game loads a radius around the spawn point at
   startup; unnecessary for milestone 1).

---

## 2. Player connection

### 2.1 Configuration phase (in the official server's order)
1. `custom_payload` server brand (`minecraft:brand`, "vanilla" on the official side; ours may
   say "rustcraft", with no effect on the world).
2. (`server_links`: never in singleplayer.)
3. `update_enabled_features`: world flags (`level.dat` → `enabled_features`, otherwise
   `minecraft:vanilla`).
4. Negotiation of known packs (`select_known_packs`) then, for **each synchronized registry**,
   `registry_data`, then `update_tags`. In memory, the negotiation may be skipped: the simulation
   hands the client the full content of the registries (this is the "no known pack" case of
   `connection.md`).
5. (Code of conduct, server resource pack: never in singleplayer.)
6. **Spawn preparation** (§ 2.3) — the configuration waits until it is finished.
7. `finish_configuration`; the client answers with its acknowledgement ⇒ play phase (§ 2.4).
Meanwhile the client sends its information (language, view distance, skin parts, hand…):
keep them (requested view distance, § 3.1; skin parts and hand for the player's data).

### 2.2 Registries and tags
- Registries synchronized in 26.3 (fixed list of the game, about thirty): notably `dimension_type`,
  `worldgen/biome`, `damage_type`, `chat_type`, `enchantment`, `painting_variant`, `wolf_variant`
  and the other animal variants (+ sound variants), `trim_pattern`, `trim_material`,
  `banner_pattern`, `jukebox_song`, `instrument`, `dialog`, `timeline`, `world_clock`, …
- Order of the entries = numeric identifier in game (container biomes, dimension types of the
  `login`, variants in entity data): **must** be that of a vanilla server.
- `update_tags`: for each registry carrying tags (blocks, items, fluids, entity types,
  game events, and data registries), each tag with the **flattened** list of numeric
  identifiers (`#other_tag` references resolved). Block tags are
  essential to the client's physics (climbing, friction, `blocks_motion_in_heightmap`…).

### 2.3 Spawn preparation
1. Read the owner's `players/data/<uuid>.dat` (`anvil-world.md` § 5).
2. Dimension = the file's `Dimension` if it exists, otherwise that of `spawn` in `level.dat`, otherwise the
   overworld. Position = the file's `Pos`, otherwise search for a safe spot around `spawn.pos`
   (`server-gameplay.md` § 1.5). Rotation = the file's `Rotation`, otherwise `spawn.yaw`/`spawn.pitch`.
3. Load the chunks within a **radius of 3 chunks** around the spawn chunk (temporary
   ticket), wait for loading to finish.
4. Create the player entity (server-unique entity id), apply the rest of the file
   (inventory, health, mode: `playerGameType` otherwise the world's `GameType`, abilities…).

### 2.4 Entering the game (official order, in a single send)
1. `login`: entity id, hardcore flag (`hardcore`), keys of all dimensions, max players
   (8 in singleplayer), view distance, simulation distance, reduced debug info (rule
   `reduced_debug_info`), death screen (= not `immediate_respawn`), limited crafting (rule
   `limited_crafting`), then spawn info: dimension type (index), dimension
   key, **hashed seed** (first 8 bytes of the SHA-256 of the seed's 8 little-endian bytes,
   read little-endian), mode, previous mode, debug (false), **flat** (generator
   `minecraft:flat` in `world_gen_settings`), last death, portal cooldown, **sea level**
   (63 in the normal overworld, −63 in a flat world); online mode, enforced secure chat: false.
2. `change_difficulty` (difficulty, locked).
3. `player_abilities` (flags, flying speed, field of view).
4. `set_held_slot` (`SelectedItemSlot`).
5. `update_recipes` (synchronized item sets, stonecutter recipes) — may be
   empty in milestone 1.
6. `entity_event` permission level (24 + level, 0–4; 4 if `allowCommands`), then `commands`
   (tree: root only in milestone 1).
7. Initial recipe book, scoreboard (`scoreboard.dat`: teams, displayed objectives).
8. System message "joined the game" (yellow).
9. **`player_position`** (teleport no. 1: absolute position and rotation, zero movement); the
   server waits for the acknowledgement (§ 4.1).
10. `player_info_update` (all players, self included: profile, mode, latency, listed).
11. World information: `initialize_border`, **full `set_time`** (game time + state of
    all clocks), `set_default_spawn_position`, then if raining: `game_event` 1 (rain
    start), 7 (rain level), 8 (thunder level); then `game_event` 13 (start of chunk
    loading); then `ticking_state` (tick rate, frozen).
12. Adding the player to the world: chunk tracking (§ 3) ⇒ `set_chunk_cache_center` then chunks
    in batches at the next tick; entity tracking (§ 5).
13. Persistent boss bars, active effects (`update_mob_effect`), inventory:
    **`container_set_content` window 0** (46 slots + carried item, state number).
On the first tick after that: `set_health` (health, hunger, saturation), `set_experience`,
`set_entity_data` and `update_attributes` of the player for their non-default values.

### 2.5 Keep-alive
The official server sends `keep_alive` every 15 s and cuts the connection without a reply, **except for the
singleplayer owner**. In memory: send nothing. LAN guests (`lan/mod.rs`):
challenge = clock in ms, smoothed latency (old × 3 + measurement) / 4, `disconnect.timeout` if the
previous challenge was left unanswered (or if the reply does not match); everyone's latencies sent
every 600 ticks (`UPDATE_LATENCY`), the host's at 0.
The configuration phase of a LAN guest (`lan/conn.rs`) follows the same rule from the login's
acknowledgement on, with that phase's own packets, and the latency measured there is the one the
player enters with. Once `finish_configuration` is sent, no challenge follows: the connection has
15 s to acknowledge it, and is then closed without a message (the phase can no longer carry one).

### 2.6 "Loaded" player
The player's actions (movement, mining, use, world clicks) are **ignored** until the
client has sent `player_loaded` or 60 ticks have elapsed since entering (same
rule after a respawn).

---

## 3. Chunks around the player

### 3.1 Tracked area
- Effective view distance = `clamp(distance requested by the client, 2, server distance)`;
  in singleplayer, server distance = `max(2, client render distance)`, and simulation distance =
  `max(2, client setting)` (changes ⇒ `set_chunk_cache_radius` /
  `set_simulation_distance`).
- Chunk `(x, z)` tracked (sent, kept, forgotten on leaving) if, with `dx = max(0, |x − cx| − 2)`
  and `dz = max(0, |z − cz| − 2)` (center = the player's chunk), `dx² + dz² < view²`: the
  displayed disc (same test with a margin of 1, the client's and the locator bar's) plus one ring
  of neighbours, so that every displayed column has the eight neighbours its client needs to build
  it (637 chunks at view 12 for 533 displayed). Those chunks all lie within `view + 1` chunks on
  each axis, where the player's ticket keeps them "ticking", the state a chunk must reach to be
  sent.
- When the player's chunk changes (or the distance): `set_chunk_cache_center` if the center has
  changed, then difference between old and new area: entering ⇒ "to send", leaving ⇒
  removed from the queue if they were in it, otherwise `forget_level_chunk`.
- Only the chunks asked for by the players' views wait in a queue sorted by distance (the game lets
  four of them through at a time): they are generated by square rings around the players (the larger
  of the two offsets), in the order asked within a ring.
  Those a ticket holds (forced, portal, pearl, dragon fight) do not go through it: they are generated
  before the views', however far they are. One the server's thread needs at once is generated before
  all the others. One whose generation has not started is given up as soon as no view and no ticket
  holds it. A portal's or a pearl's ticket does not count down while a chunk within 11 of its own on
  each axis is being generated (making a chunk relies on all those), the chunks only a view waits for
  aside until they start: a ticket never ends before every chunk it holds is made.
- A chunk is only sent once **loaded and complete**; in milestone 1, a missing or non-`full`
  chunk is sent **empty** (air sections, default biome, sky light 15 above the ground…)
  so that the client does not end up with a hole: to be decided (uncertain points).

### 3.2 Sending in batches and acknowledgements
- Queue of pending chunks per player. At the end of the server tick, for each player, if the number
  of unacknowledged batches < maximum (1 at the start, 10 after the first acknowledgement):
  - quota = `min(quota + wanted, max(1, wanted))` (wanted = 9 at the start); nothing if quota < 1;
  - **in-memory connection: take the whole queue**, sorted by distance to the player (otherwise: the
    `floor(quota)` closest);
  - `chunk_batch_start`, one `level_chunk_with_light` per chunk (blocks, biomes, client
    heightmaps, block entities with their update data, stored light), `chunk_batch_finished`
    (count); quota −= count.
- Acknowledgement `chunk_batch_received(wanted)`: unacknowledged batches − 1 (≥ 0); wanted = `clamp(wanted, 0.01,
  64)` (NaN ⇒ 0.01); if no batch is pending any more, quota = 1; maximum = 10.

### 3.3 Block changes toward the client
Each modified block is recorded per section. During the "chunk source" phase of the world tick
(`block-behaviours.md` § 1.2 step 9), for each modified and tracked chunk:
1. if the light changed: `light_update` of the sections concerned, to the players who have the
   chunk on the border of their view only (they hold it, but not all of its eight neighbours):
   further in, a client computes the light itself from the blocks. The blocks and the block
   entity data below go to every player holding the chunk;
2. per section: a single block ⇒ `block_update`; several ⇒ `section_blocks_update`; then, for
   each block that carries a block entity, `block_entity_data`.

### 3.4 Loaded without being sent
- What is loaded does not depend on what is sent. Around each player that holds tickets (not a
  spectator under `spectators_generate_chunks` false, nor a dead player removed from the world), a
  whole square is loaded by the **server's** view distance, whatever view the client asked for and
  however slow its connection; the client only gets the disc of § 3.1. The corners of the square
  must live like the rest: ranges in `server-mobs.md`, "Ranges (chunk tickets)".
- The game loads up to view + 2 chunks (Chebyshev), the nearest first, four at a time. Here the
  square stops at min(view, simulation) + 2: the chunks whose blocks tick, and the neighbours they
  need. Nothing lives between the two squares.
- Order here (`zone_loading.rs`): the chunks to show first, then the square, the nearest first,
  sixteen a tick at most and none while the last ones asked for are being generated, so that a
  chunk to show never waits behind more than those. For a guest, "to show" counts for the chunks of
  its next batch only: its zone does not wait for its connection.
- At 12 and 12: 637 chunks sent, 841 loaded.
- A map in the hand draws up to 128 blocks around its player (64 under a ceiling), whatever the
  view distance: the chunks it lacks are loaded or generated, four a tick at most and none while
  sixteen are being generated; their pixels come when their column is drawn again, 16 ticks later at
  best (the game waits for each chunk on the spot).
- A batch for a guest takes the nearest chunks **among those that are ready**: a near one still
  being generated does not hold back the others. A guest who loads nothing is only sent the chunks
  another player loaded.

---

## 4. The player in the tick

### 4.1 Server teleports
- Each `player_position` carries a number (incremented, wraps to 0 before the maximum of an `i32`); the
  server places the player at the destination and remembers an "expected position".
- `accept_teleportation(n)`: if `n` = last number and expected position present ⇒ the player is
  placed at the expected position (it becomes the "last good one"), the wait is lifted, then the
  packet is processed as a movement. Non-finite values ⇒ disconnect.
- While a teleport is pending: received movements only change the rotation, and the
  teleport is **resent** if more than 20 ticks have elapsed since the last send.

### 4.2 Validating movements (`move_player_*`)
In order:
1. NaN coordinate or non-finite rotation ⇒ disconnect "invalid movement". Two packets with a
   position in the same tick (between two `client_tick_end`) ⇒ disconnect.
2. Player not yet loaded (§ 2.6) ⇒ ignored. Teleport pending ⇒ § 4.1.
3. Target clamped: x, z within ±3·10⁷; y within ±2·10⁷; rotations brought within ±180°.
4. Passenger: only the rotation is taken.
5. Asleep: displacement² > 1 ⇒ snap back in place.
6. **Speed check** — skipped for the singleplayer owner (and if the rule
   `player_movement_check` is false, or while gliding if `elytra_movement_check` is false):
   `d² = |target − tick start|²`, `expected = |server velocity|²`; if `d² − expected > 100 × n`
   (300 while gliding; `n` = movement packets received since the previous tick, 1 if > 5) ⇒
   snap back to the server position.
7. Server movement: the server replays the movement `target − last good` with its collisions
   (`movement.md` § 6), jump detected if the player was on the ground, no longer is and rises.
8. Remaining difference = target − position obtained, **the vertical difference always being ignored** (the official
   game has an always-true condition here). Difference² > 0.0625 outside creative/spectator/sleeping/
   grace period after an impulse ⇒ "failure".
9. Accepted if: no collision (entity without physics), or asleep, or [no failure **or** the old box
   was already colliding] **and** the new box touches no shape that it did not touch
   before. That last test shrinks both boxes by the single-precision 1.0E-5: a block shape
   counts where it meets the shrunk new box, a solid entity as soon as the entity search (the
   shrunk new box grown by 1.0E-7) finds it, touching or not; either is new when it does not meet
   the shrunk old box. Accepted ⇒ position = exact client target, client ground / horizontal collision,
   fall damage, statistics, "last good" = target. Refused ⇒ `player_position` to the
   position at the start of processing (snap back).
10. "Floating": if the player has no flight permission, no levitation, no glider, touches nothing below,
    is not descending (dy ≥ −0.03125) and has no block around, a counter goes up each tick; beyond
    80 ticks (weighted by gravity) ⇒ disconnect "flying". **The integrated server always
    allows flight** (only the dedicated server reads `allow-flight`): this check therefore never applies
    in singleplayer — do not implement it.
- `client_tick_end` resets "position received this tick" and the known movement (zero if no
  movement was received).

### 4.3 Player tick (in the "network" phase of the server tick)
1. Send `block_changed_ack(s)` if a sequence is pending (§ 6.3), only once.
2. If the server is not paused: reference position = current position, player tick
   (health, hunger, effects, deferred mining § 6.1, synchronization of the open window: modified
   slots ⇒ `container_set_slot`), then the player is **put back** at the tick-start position
   (movements only come from the client); "player loaded" countdown; "floating" check.

---

## 5. Entities (milestone 1)

- Entities are read from the `entities/` regions (`anvil-world.md` § 4.8) with their chunks.
- An entity is shown to the player when its chunk has been sent to them and it is within tracking range
  (range of its type in blocks, multiplied by the host's "entity distance" setting and cut to a
  whole number, then bounded by the view distance): `add_entity`, `set_entity_data` (non-default
  values), `update_attributes` and `set_equipment` for mobs, `set_passengers`; removal
  by `remove_entities` when it leaves.
- **Milestone 1: frozen entities** (no tick, no AI, no physics); only those whose
  NBT → entity data conversion is written are shown; all are rewritten as they are.

---

## 6. Placing and breaking (minimal rules)

### 6.1 Breaking (`player_action` 0 start, 2 abort, 3 stop; full list in `interactions.md` § 0)
Processed only if the player is loaded; in all cases (except range), the action is acknowledged
(§ 6.3).
- Block out of range (eyes → block box distance ≥ interaction range + 1): nothing, except an
  abort which cancels the mining in progress.
- Above the world ⇒ `block_update` of the true state.
- **Start**: interaction forbidden ⇒ `block_update`. Creative (`instabuild`) ⇒ immediate break.
  Adventure without right ⇒ `block_update`. Otherwise: progress = player's mining speed on this block
  (`server-gameplay.md` § 3.2); if progress ≥ 1 ⇒ immediate break; otherwise start of the server countdown
  (start tick, position, face; `block_destruction` crack at stage `progress × 10` to the other players).
- **Stop**: on the same position, progression = progress × (ticks elapsed + 1); ≥ 0.7 ⇒ break; otherwise
  deferred break: the server continues alone and breaks as soon as the progression reaches 1.
- **Abort**: end of the mining, crack cleared (−1).
- During mining, each tick: progression, crack if the stage changes, world event
  2020 every 4 ticks otherwise 2019 (hit sounds), not for the miner themselves.
- Break: the held item must be able to break (sword in creative: no); operator block without
  right ⇒ refused; removal of the block (water if waterlogged), destruction effects for the other players
  (event 2001, except to the miner), tool wear, loot if suitable tool and not creative (in milestone 1
  with no item entities: **no loot**, to be decided). Break failure ⇒ `block_update`.

### 6.2 Place / use on a block (`use_item_on`)
1. Acknowledge the sequence (§ 6.3). Ignored if the player is not loaded or the item is not enabled.
2. Targeted block in range (range + 1) and hit point within 1.0000001 of the block's center on each
   axis, otherwise ignored (logged).
3. Height outside the world ⇒ build limit message (action bar).
4. If no teleport is pending and interaction is allowed: same sequence as the client's prediction
   (`interactions.md` § 3.2) — block reaction, then item use; for a block item:
   position (replaceable ⇒ the clicked one, otherwise the neighboring one), placement state, survival, obstruction
   (no entity whose box blocks, the player included), placement, "placed" sound to the **other** players,
   count −1 outside infinite materials, block entity created if the block carries one (stack data
   applied). **The same placement code as the client's prediction** must serve both.
5. Always afterwards: `block_update` of the clicked position **and** of its neighbor on the face side (this is
   what corrects a wrong prediction).
6. Top face at the top of the world, or bottom at the bottom, on a block item that did nothing ⇒ limit
   message.

### 6.3 Sequence acknowledgements
`ack = max(received sequences)` during the tick; sent once at the start of the next player tick
(§ 4.3) — hence **after** the `block_update`s broadcast during the world tick. Actions acknowledged:
start / stop / abort of mining, `use_item_on`, `use_item`.

### 6.4 Inventory
- Window clicks (`container_click`): replay the rules of `inventories.md` § 2 on the server side;
  different state number ⇒ resend the whole content (`container_set_content`); otherwise apply and
  resend only the slots that differ from what the client announced.
- Creative (`set_creative_mode_slot`): if the player has infinite materials, slot 1–45 valid and
  quantity ≤ maximum stack ⇒ the slot takes the stack; slot < 0 ⇒ item dropped (rate-limited).
- `set_carried_item` (0–8), offhand swap (`player_action` 7), drop (4 whole stack, 5 one item).
- End of the player's tick: window differences ⇒ `container_set_slot`.

---

## 7. Tick loop

- **20 ticks per second** (50 ms; changeable with `/tick rate`). Next tick deadline +=
  50 ms; if the server is more than 1 s + 20 ticks behind, it skips the lag (warning at most
  every 10 s); otherwise it catches up by chaining ticks without waiting.
- What a tick sends is kept until its chunks are sent, then reaches each player in one piece (the
  host's client as a batch of events, a guest's in one write to its connection): no client ever
  draws a tick half done, however long it takes. What answers a player's packet, before the tick,
  leaves at once; the arrival of a guest is kept and sent whole too.
- One tick: (1) process the queued messages received from the client; (2) server tick
  (`block-behaviours.md` § 1.1: functions, clocks, time sync every 20 ticks,
  each world § 1.2, network = player ticks § 4.3, player list); (3) **sending of
  chunks** to each player (§ 3.2) then flushing the sends; (4) autosave countdown
  (§ 8).
- Time: `Time` += 1 per tick (overworld); clocks: one per entry of the `world_clock` registry
  (the End's clock ticks from the creation of the world). If the rule `advance_time` is true,
  each clock that is not paused adds its rate to its fraction of a tick, in single precision,
  and gains the whole part (also at rate 1). Setting a clock (command, time marker, sleepers'
  wake-up) restarts the fraction; adding ticks keeps it. `set_time`: every clock on login, on a
  dimension change and when the rule `advance_time` changes; the changed clock alone at each
  clock change (set, add, pause, rate, wake-up); otherwise every 20 ticks with the game time
  only (the client's clocks advance on their own). A clock travels as total, fraction and rate
  (0 when paused or when `advance_time` is off). A clock change and the rule change reach
  every player whatever the dimension the command ran in (`execute in`). A move to a time
  marker that is refused (clock already on the marker, marker the clock does not have) still
  sends that clock; `time set <ticks>` already at these ticks sends nothing.
- Data reload (`/reload`, `/datapack enable|disable`): recipes, loot tables, predicates, item
  modifiers, value providers, slot sources, advancements, functions and every tag are read
  again from the pack stack; the other registries stay those of the opening. The ids the
  commands accept (loot tables, predicates, item modifiers, number providers, recipes,
  advancements, structure templates) are listed again from that stack before the functions are
  compiled: an id added is accepted, an id taken out is refused when the command is read.
  Every player then receives `update_tags`, `update_recipes`, `recipe_book_settings` and
  `recipe_book_add` (replacing), in that order.
- Weather (if the dimension has weather and rule `advance_weather`): if `clear_weather_time` > 0,
  it decreases and rain/thunder are forced to false (counters reset to 0 or 1); otherwise for thunder then
  rain: counter > 0 ⇒ −1, at 0 it flips; zero counter ⇒ uniform draw (thunder: active
  3,600–15,600, wait 12,000–180,000; rain: active 12,000–24,000, wait 12,000–180,000).
  Rain and thunder levels ±0.01 per tick toward 1 or 0; change ⇒ `game_event` 7 / 8;
  rain start / end ⇒ `game_event` 1 / 2 then 7 and 8.

---

## 8. Saves

- **Automatic**: first countdown 6,000 ticks, then `max(100, tick rate × 300)` ticks
  (5 minutes). Full save without waiting for disk writes to finish.
- **Full** (official order): players (`players/data`) → chunks of each dimension (only
  the modified chunks and entities, `anvil-world.md` § 7) → `level.dat` (with `singleplayer_uuid`) →
  `data/` files. To be done off the tick thread (snapshot of the modified data, write on
  a worker thread), without blocking the game.
- **Entering pause**: full save (§ 9).
- **Closing** (leaving the world): save and remove the player, unload the chunks (only the
  generation already started is waited for, the chunks still waiting for theirs are given up),
  full save **waiting** for the writes to finish, close the regions (padding), data,
  then release the lock. The client waits for the end before going back to the menu.
- Chunks unloaded during play (the player moves away): written if modified.

---

## 9. Singleplayer pause

- The server is **paused** when the client is paused (pause screen or another "pausing"
  screen open, in singleplayer not opened to the network) **or** there is no player. The client
  signals this flag to the simulation at each change.
- Entering pause ⇒ full save. While paused: only message processing and the "connection"
  part run (no world, player, clock or weather tick); the statistic
  "total time in the world" advances anyway.
- Leaving pause ⇒ `set_time` (game time) to resynchronize, then normal resumption.
- The client freezes its own tick on its side when paused (existing client behavior).

---

## 10. Dimensions and portals (S6)

- All the world's dimensions (the game's three, then those of the settings) can be loaded
  together; the host's is active, the others are parked with their chunks, tick queues,
  entities, furnaces and generator. Save: each dimension writes its modified chunks. Like the
  game, which ticks every world, a parked dimension ticks in full when a LAN guest stands there
  (§ 11), when it keeps force-loaded chunks or while it holds a portal ticket: nobody standing
  there, its forced chunks and their neighbours, and the chunks around a portal arrival, tick
  their blocks, entities and block entities, without natural spawns, raids' spawns or special
  spawners (the game's spawning chunks need a player). A portal ticket is placed at the chunk an
  entity arrives in through a portal and lasts 300 ticks of its world after its last renewal; at
  its own chunk it has level 30 (full level 33 − radius 3): entities tick one chunk around,
  blocks two around, chunks stay loaded three around (loaded at the arrival). Each dimension
  keeps its own forced chunks (`forceload`), portal tickets and border; the first two are saved in
  its folder's `chunk_tickets.dat`. On opening, a portal ticket goes on with the time it had left:
  its dimension is opened and the chunks around it are loaded.
- `execute` across worlds (`commands/entity_worlds.rs`): every entity argument of a step or of a
  final condition is searched like the game's: a selector limited to one world (`distance`,
  `x`…`dz`) in the source's world (players: only those standing there), `@s` where its entity
  lives whatever its options, a UUID in every open world, the player list from every world, any
  other selector in every open world in the game's order (overworld, Nether, End, then the others
  by name), sorted and limited once over all of them (`@n` takes the nearest coordinates whatever
  the world). Each entity found is read in its own world (position, rotation, names, score
  holder, data, `on` relations, the `this` of `if predicate`, whose other conditions read the
  source's world, like the location parts of its entity properties: `location`, `stepping_on`,
  `movement_affected_by`, nested ones included, read the source's world at the coordinates the
  entity has in its own); `store … entity` writes it there. A step reading or changing the world at a
  position (`if block`, `if blocks`, `if biome`, `if loaded`, `if predicate`, `if data|items
  block`, `positioned over`, `summon`, `store … block`) runs in the source's world. `execute at`
  takes the entity's world. Parked worlds keep every chunk read in memory where the game unloads
  them: in a world nobody stands in, a search of every world (a UUID's included) counts only the
  entities of chunks a ticket holds (forced chunk and the chunks up to 2 away, pearl, dragon
  fight), and a parked world without any ticket is not searched. Known differences: a final command other than `tp` acts on
  the entities of the world it runs in (`execute as @e run kill @s` leaves another world's
  entities alive, "no entity found"); `tp` moves an entity of another world within its own world
  (the game brings it into the source's); a world-limited search under `execute in` still counts
  every entity kept in the parked world. Nothing of a world nobody stands in reaches or touches the
  players (cracks, particles, explosions, other players' tickets); a global event (wither, dragon,
  End portal) reaches them at their own position.
- Nether portal: lit by a fire placed in an empty obsidian frame (2 to 21 wide, 3 to
  21 tall, X axis preferred), including by lighter and fireball; broken as soon as a block of the frame
  is missing (shape update). Player delay: rule `players_nether_portal_default_delay` (80) or
  `..._creative_delay` (0) if invulnerable; other entities: immediate; return delay 10 (player)
  or 300. Arrival: coordinates × scale (1/8 toward the Nether), nearest existing portal within
  a square of 16 (toward the Nether) or 128 blocks (distance, then lowest Y, then the first chunk in
  the order z, x; a chunk read from disk for it is read once per session, its generation finished or
  not: the surface of a converted world of before 1.18 is not), otherwise creation:
  spiral of radius 16, columns scanned from the `MOTION_BLOCKING` height, complete frame preferred,
  otherwise partial, otherwise 3×2 obsidian platform in the air (Y 70 at least). Relative position in
  the portal kept, yaw + 90° if the axes differ, velocity kept. Packets: `respawn`
  (data kept), difficulty, operator level, position, abilities, border, times, spawn
  point, rain (overworld), waiting for chunks, inventory, sound 1032.
- End: 12 eyes placed on the frame (5×5 pattern searched like the game) open the 3×3 portal
  (global event 1038). Arrival at (100.5; 49; 0.5), yaw 90, 5×5 obsidian platform
  dug out (blocks broken). Portal in the End: credits the first time (event 4), then respawn
  point; items: world point. Gateways: 40-tick delay, exit created at ~1024 blocks
  (islet if the chunk is empty), return gateway placed 10 blocks above. The chunks around an exit
  are loaded before its highest block is looked for, a known exit's included.
- Respawn: remembered point looked up in ITS dimension (anchor charged where it works, bed
  where the bed rule allows it, forced point), otherwise the world point of the spawn dimension;
  anchor: glowstone charge, one charge consumed per respawn. Bed outside the overworld and
  anchor outside the Nether: explosion of power 5 with fire (`bad_respawn_point`).
- Known differences: no `poi/` files written (the official server rebuilds them from the
  blocks); gateway without age or periodic radius; explosions without loot; the client's loading
  screen on `respawn` not displayed.
- Forced chunks (`forceload`): `forceload add` loads each forced chunk with every chunk within two
  of it (read or generated), like the game's forced ticket, so it ticks wherever the player stands.
  The command ends once the forced chunks themselves are there: the next command of the same
  function can place blocks in them.
  On opening, the saved forced chunks of every dimension, the player's own included, are loaded with
  the same two rings and waited for (a dimension that has some is opened for it): they tick from the
  first tick. The wait stops after 60 s (the game has no limit): only forced chunks never generated
  before can take that long, they then come during play. The tests' copies of the S2 test world drop the 172 its surface keeps (`fresh_copy`).
- Each dimension ticks once per server tick, also when the host changes dimension during the tick
  (portal, teleport): the one it leaves is not ticked again, and the one it reaches ticks without
  it, like the game which moves the players after every world has ticked.
- A player sent to another dimension while its world ticks (a command block's teleport during the
  scheduled ticks, a scheduled function) leaves at once, and the world left finishes its tick
  without that player, in that world (the rest of its scheduled ticks, raids, spawns, random
  ticks, block events, entities, block entities), like the game where the world goes on after the
  player's removal; the world reached then ticks once. Same for a guest sent away during the tick
  of its world. The world left loses the player's simulation at once, like the game, whose chunk
  source recomputes which chunks tick (the player's simulation ticket has no delay) before that
  world's entities: mobs by its departure point stop for the rest of that tick. When the host is
  the one sent away and no guest stands in the world reached, that world ticks once in any case
  (forced chunks or not, alone in singleplayer included), with the host present and its own world
  part run there, like the game which ticks it after the world left with the player in it.
  Known difference: a guest sent away, or the host reaching a world where a guest stands, skips
  its own world part (the one walked at its rank: mining, menu broadcast, advancements) for that
  tick.
- While a player is kept out of the tick of a world it does not stand in (the end of the tick of
  the world it left, the tick of a world nobody stands in with forced chunks), a command run in
  that tick (command blocks, functions) still finds it at its real place in its own world: `@p`,
  `@a`, `execute at`, distances, damage and teleports read and move the real player. A teleport
  moves the player from its own world: to the command's world when that is another one (`tp @a`
  from a forced Nether takes a player standing in the overworld to the Nether, the server then
  goes on in the player's new world), within its world otherwise. What the command did to the
  player is kept when that world's tick ends.

## 11. Opening to the local network (S9, `rc-sim/src/lan/`)

- Rights and modes (`lan/rights.rs`): the options screen sends what changed (commands allowed, default mode, the host's own mode, mode forced on the guests, their access to commands, opening), whether the world is open or not, and the server applies it without a line in the chat. The host has level 4 when the world allows commands, a guest 2 when the world allows them and the access is given, 0 otherwise; the access outlives a closing. A change sends each player its level and its command tree again, and a player losing its rights in a mode it could no longer choose goes back to the default one. The forced mode applies to a guest arriving without rights, never in hardcore.
- Trigger: opening from the options screen or `/publish`. The server listens on TCP on all interfaces (`RUSTCRAFT_LAN_BIND=127.0.0.1` to limit it to the machine) and announces the world every 1.5 s on 224.0.2.60:4445: `[MOTD]<player> - <world>[/MOTD][AD]<port>[/AD]`. Message to the host: `menu.multiplayerOptions.publish.started.lan` (copyable port), closing `menu.multiplayerOptions.publish.stopped`.
- Guest connection: handshake, status (JSON: version, players, description), **authenticated and encrypted** connection like the game (`lan/auth.rs`: 1024-bit RSA keys created at opening, 4-byte challenge, AES/CFB8, `hasJoined` at the `verify` address of the discovery document; unrecognized guest or services unreachable: entry anyway with the offline profile, like the game's singleplayer; same UUID already in game: the old connection receives `duplicate_login`; host's username: refused — the game, for its part, would kick the host and close the world), status like the game (description as plain text, at most 12 players from a drawn offset then shuffled, "Anonymous Player" for whoever refuses to be listed, the world's 64 × 64 `icon.png` icon, redone every 5 s), compression at threshold 256, configuration (brand, features, known packs, registries, tags), then play. An opened world no longer pauses.
- Known packs and registry contents (`lan/conn.rs`, `registries.rs`): the server asks about the known packs of the current selection, in its order (the base pack as `minecraft:core`, each chosen feature pack of the jar by its id, all at the game's version; a world folder's pack is never known). A client whose answer names exactly those packs, in the same order, gets the entries whose file a known pack placed without contents; any other answer agrees on nothing and every entry carries its contents. An entry whose file a world pack placed (a new one, or one of the game's it replaces) always carries its contents: its stacked JSON as NBT. The stack remembers, for each file the base pack did not place, the pack that did (`Jar::origins`); the registries stay those of the opening, the question follows `/datapack` and `/reload`. The host's client, which shares the game's jar, gets the registries it reads (variants, enchantments, dialogs, banner patterns, trims, instruments, jukebox songs, damage types, test instances: `rc_client::registry_kept_by_app`) handed over directly, a world pack's entries with their contents. The server sizes the paintings from the stacked definitions (`Registries::painting_sizes`), a data pack's included.
- Data packs and terrain (`packs.rs`, `rc_worldgen::PackOverlay`): the stack keeps apart the files the chosen packs change among those the generation reads (`worldgen/`, `structure/`, the tags of blocks, fluids, biomes and structures) and the patterns of their filters. The generation data are the game's under that overlay, shared by content; a world without packs has an empty overlay and reads exactly the same bytes as before. Taken at the creation of a world (its preset, its dimensions, the spawn search) and at its opening. Generator settings and climate lists may be written in place instead of named. Dimension types, biomes and timelines of a pack replace the game's everywhere in the server (`pack_types.rs`) and reach the clients (`Registries::types`); an invalid timeline refuses the world, as it refuses a connection, and so does a timeline or a dimension type naming a clock, a timeline or a timeline tag that nothing declares (`WorldEntries::resolve`), the game's own types included. `/reload` renews the structure templates and the block tags, for the chunks generated from then on; everything else waits for the next opening, like the game. As in the game, a world does not open, nor is it created, when a pack placed a file that is no JSON in a registry frozen at the opening (`pack_types::check_files`), or when one of its dimensions, visited or not, has no generator under its packs (`generation::check_dimensions`, not asked of a world of the game's three dimensions without packs, which starts as before); the refusal names the file or the dimension. Under packs, a tag of a registry frozen at the opening that requires an entry nothing declares refuses the world too, and so does a tag that an entry of these registries names and that does not exist (`pack_types::check_tags`); `/reload` only leaves such a tag out. The check made before the opening (`packs::check`, which offers the safe mode) runs the same checks of files, tags and types. Limits: the tags looked for are those named by a field at the top of an entry (`NAMED_TAGS`), not those inside a feature, a condition or a loot function; a readable file whose fields the game would refuse is refused here only when a generator of the world needs it, for a timeline, or for the clock and the timelines a dimension type names; the pattern filters read at the opening stay those of the templates after `/reload`.
- Processing: the server stays single-player in its code; each player's state (position, inventory, health, menus, advancements, statistics…) is swapped with the host's for the time needed to process their packets and their tick (`ctx.rs`), in the player's own world (the one its client shows), where its commands run too. "World" events (blocks, entities, time, weather, sounds): to everyone; the others: to the current player. Guests receive encoded packets (`encode.rs`), the host the in-memory events. The messages of the players (chat, `say`, `me`, `msg`, `teammsg`; `player_message.rs`) reach a guest as `player_chat`, numbered per connection, or as `disguised_chat` when no player typed them.
- Players seen: entry in the player list, "player" entity with position, rotation, equipment; `multiplayer.player.joined` / `left` in yellow: the arrival is read by the players already there (never the newcomer, nobody for the host's), the departure before the entity and the list entry go. What a leaving guest rides leaves with it (root vehicle, every mob it carries) unless another player rides it, and returns with it. `players/data/`, `players/advancements/`, `players/stats/` files of each guest written when they leave and at each save.
- Tick: the server-wide systems (time, weather, functions, every world's border) and the host's world (night skip, blocks, entities, command block minecarts) run once per tick, in the host's context. Each world keeps its own sleep status and decides its own night skip among the players standing there (in bed and in deep sleep, spectators excluded), like the game: the status is refreshed on lying down, getting up, a mode change, a player's arrival in or departure from the world (left as it was when nobody stands there), announced to that world's players only, and a skip wakes that world's sleepers only; the wake-up marker belongs to the overworld clock, so only a world whose default clock is the overworld's moves it. Like the game, which ticks every world, each other world where a guest stands then ticks its night skip, blocks (raids and spawns included), dragon fight, entities and block entities, with the first guest seated there installed: its own phases run in that world's entity walk, like the host's in its own, and its tick below skips them. Each guest then has their own tick: mining, survival, held item and combat memory, parrots, swimming, stingers, mount, mob pushing, contact with slimes and pufferfish, picked-up arrows, then the items its box touches and one touched orb (the host, and the first guest of a world ticked away from the host's, pick up right after their world's entity walk), spin attack, held maps (send state specific to each holder), advancements. Player body swapped with the context: parrots, swimming, stingers, mount, speed seen by slimes. Orbs fly to the nearest player of the world within 8 blocks, host or guest.
- Checks of the guests' movements (the host's are not checked): more than 10 blocks from the place of the start of the tick (times the packets of the tick; 300 squared blocks gliding), or a piloted vehicle more than 10 blocks from its own whatever the packets, its speed aside, is sent back; a second position before `client_tick_end`, or a place or rotation that is not a number (player or vehicle, the host's too), ends the connection. A client moving a vehicle it does not pilot is told where the vehicle is, once every 20 ticks or at once beyond a block.
- Waypoints (`waypoints.rs`): each world has its own, among the players and entities standing there, sent after the worlds have ticked; a player reaching a world or respawning shows after its first tick there, a dead one leaves the bar with its body.
- Each player has its own fishing bobber: the world keeps a list of bobbers with their owner, each ticked at its rank in the entity walk with its owner installed (position, hands, death); a bobber whose owner left the game disappears, the one of a player changing world stays behind and is discarded.
- Mobs and the players (`mobs/bound_player.rs`): a mob's code names "the player", the one installed. A mob that picks a player of its world, or that a player hurts, is bound to that player by entity id and ticks with them installed: it chases, attacks, stares at that player, and its death is credited to them. The searches go over every living player standing in the mob's world, each tried with that player installed: the nearest one passing the target test (measured from the mob's eyes) for the nearest-target objective, the highest one for the phantom, the nearest provoking one for the enderman's stare, for the iron golem defending its village the last one a villager near it resents (the host, then the guests by seat, for each villager), and, for the creaking, every player its sensor found nearby (nearest first), the gaze of any one freezing it and the first gaze from close by activating it against that player. A mob whose player is not in its world (another world, out of the game, dead) stops chasing them (target, attacker, its brain's attack target; a running target objective stops instead of going on with the player installed), the host included; its anger at that player lasts its time, like the game's, which names the player wherever they are (back within it, they are attacked again), then it forgets them; a mob carrying the installed player keeps it. A neutral mob's own anger only names its bound player while a search tries the others (the universal anger names everyone). A mob that takes a player target from another (a call for help of its kind, a zombie's reinforcement) takes that mob's player; the bees a player releases from a hive deal with that player, and the bees a hive angers each draw one of the players in its area (spectators aside). A dead player's forgiveness only reaches the mobs bound to that player (or unbound). An allay thinks with the player it likes installed, found by profile among the players of its world (it follows them and throws them its items, the advancement trigger theirs), whoever it is bound to; the goals of a tamed wolf, cat or parrot about its owner (sitting, following, teleporting to them in panic too, lying against them asleep, landing on their shoulder, taking up their fights) likewise run with that owner installed, and a wolf turns on another player its owner hit or was hit by, if the owner may hurt them; an axolotl's support effects go to the player who killed its target, if within 20 blocks of it.
- A world's events for its players (`mobs/bar_viewers.rs`): the dragon fight's bar and each raid's keep their own set of players (by profile), refreshed from the living players standing in their world (within 192 blocks of the fight's origin raised by 128, every 20 ticks; standing in the raid's area), a newcomer getting the bar and a leaver losing it, each alone; every change of the bar goes to each registered player alone; the fight ticks and holds its arena while one player is registered. At a respawn's end every registered player gets `summoned_entity`; at a raid's victory each hero standing in its world (not a spectator) gets the effect, `raid_win` and its trigger on its own side; the raid horn goes to each player of the world within 64 blocks (horizontally) or registered, placed 13 blocks from that player. The cat and wandering trader spawners draw one living player of the world with the world random (spectators count); without one, the cat waits and the trader's attempt counts as a success. A zombie siege is set up around the first living player of the world (spectators aside) standing in a village. A built golem or wither gives `summoned_entity` to every living player of its world, spectators aside, whose box touches its own (inflated by 5, by 50 for the wither). The ravager's roar strikes the guests (hurt, never pushed), the mannequins (hurt and pushed) and, with `mob_griefing`, the armor stands (pushed; a mob's attack breaks none). A projectile owned by a player, wherever that player stands, or whose owner no longer resolves, may always act on blocks (TNT, chorus flower, pot, dripstone); a mob's needs `mob_griefing`.
- Projectiles and the players (`projectiles/other_players.rs`): a projectile, and a lingering cloud, of a player standing in its world ticks with its owner installed (credit of its hits and kills, the pearl's teleport, the rocket's boost). The other players of the world are among the targets of every projectile (an arrow of a player passes through a player it may not hurt: `pvp` rule, team without friendly fire) and the victims of splash potions, clouds and rocket blasts; the hit is resolved on the victim's side, the shooting player known there as its author (death message, refusal like a hit), then on the shooter's side come the arrow's hit sound (game event 6, to the shooting player only), `player_hurt_entity`, the kill and `killed_by_arrow`. A bobber hooks and pulls another player.
- Each player is told the world by its own view: a block change, a block entity's data and `/fillbiome` go to the players holding the chunk, the light computed for a change to the guests who have it on the border of their view and to the host if it holds it (its client, linked in memory, waits for it), and the kept entities of a chunk (decorations) to the player just given that chunk. A player removed after its death holds no chunk nor entity until it respawns, the host included.
- Mobs, minecarts and boats, projectiles, crystals, effect clouds, evoker fangs, lightning bolts, fishing bobbers, ominous item spawners, primed TNT and falling blocks are tracked per player, like the game's tracked entities: each player (host, then guests by seat) is paired with one within its tracking range (the type's, raised by passengers, scaled by the host's entity distance setting) capped by that player's view, in a chunk that player received; the add, data, equipment, passengers and lead go to that player alone, and every later change goes once to the players paired with it. A player paired while others hold it is given the state last sent to them (position the next moves are coded from, rotations, velocity). Other entities (items, orbs, decorations once announced) and the mobs' own events (hurt, animations, sounds) still reach every client, which ignores those it does not hold. The wither's boss bar goes with the wither: a player paired with it gets the bar right after it and loses it right before it, each alone, and every change of the bar goes to the players paired with the wither. A player changing world is paired afresh in the world it reaches and leaves the pairings of the world it left; the other players' pairings stay, so the host is never paired with a mob of a world it does not stand in.
- Worlds of the clients: each player keeps the world its client shows (login, then each `respawn`). Players of different worlds are never paired by the tracking, and a world's events reach only the players whose client shows it (the host gone through a portal disappears from the guests' view, and the guests from the host's). A world counts only the players standing in it: targets, simulated chunks (blocks and mobs), natural spawns, spawners, trial spawners and waypoints. Like the game, each player stands in its own world: a guest's portal (Nether, End, gateway), respawn or `execute in … tp` takes it alone to its world (`respawn` to its client, the server keeps working in the host's), its own commands and actions run there, and it enters the game in the world of its file (otherwise the spawn's) at the position of its file. A player leaving a world where others stay drops its boss bars alone; the world's entities stay known to the others.
- Commands and players: like the game, a command sees every player of the list. Another player is an entity reference of its own (`E::OtherPlayer`, `commands/other_players.rs`): `@a`, `@p`, `@r` and a name walk the player list (host, then guests by arrival; a name case-insensitively), `@e` finds the guests among the entities by identifier after the host, a UUID finds any player; a guest's options are read in its kept state (mode, level, team, tags, scores, position, box), its NBT, advancements and predicates with it installed after the search. A player command acts on the player it names, installed for the effect only, the replies staying with the source (`ride` mounts and gets off another player, `execute on vehicle|attacker` read its own, `trigger` and `loot … mainhand` run as another player read that player, `damage … by` another player credits it with the hit on an entity); a custom bar's progress is sent only when its float value changes (`bossbar set`, `execute store … bossbar`), like the game; `msg`, `teammsg`, `tellraw`, `title`, sounds, particles with viewers and custom boss bars go to their players alone. Login: the last packet carries the profile then the session identifier of the opening. Arrival: teams, displayed objectives with their scores and the custom bars naming the newcomer go to it alone. Chat tags, as the host's own client gives them on its local server: the host's messages (chat, `say`, `me`, `msg`, `teammsg` it typed) secure, a guest's unsigned message not secure, a message without a player sender (command block, function, server) disguised as a system one.
- Known differences: the weather advances only while the host stands in a world with weather (the game: the overworld's, whatever the players), the players' chat relayed unsigned to the guests ("not secure" mark; the game relays signed chat), `enchant`, `item` and `attribute` fail on another player than the one running the command, `execute on passengers|controller` of a mount carrying a guest name the player the command runs for (a mount records "a player", not which one), `damage <player> … by <another player>` has no author, the mobs' other ways of sensing players (looking at the nearest player, tempting, begging, fleeing from a player, trading and reputation, bartering and gold anger, a raid's start (its bar, horn and heroes reach every player)) still only know the installed player (the host in its own world), a mob bound to one player reads every memory it has of "the player" (an older attacker, its anger) as that player, a player who reconnects is a new entity (the anger of the mobs bound to them is not found again; the game finds it by UUID), while a mob's angry player is away the game mode read by its anger's end is the installed player's (the host in its own world), the thorns of a player hurt by another player's projectile spare the shooter, a player killed by another player's piercing arrow is missing from that arrow's list of the killed at its later hits, a projectile whose owner stands in another world has no owner (a guest's pearl left behind by a portal breaks without teleporting it; on a block it still acts as a player's, but the target block's statistic and advancement are not credited and the TNT it primes has no author), a dead player is out of the summoning searches and of the bars from its death (the game keeps it 20 more ticks), the registry contents are the stacked JSON converted as written (the game encodes the decoded entry: tag types may differ, the decoded value is the same), and our network client confirms the base pack alone (an official client confirms the feature packs too).

## 12. Decorations (G5-F08, `rc-sim/src/decoration/`)

Paintings, item frames, armor stands, cushions, mannequins: the NBT compound stays the truth, a
light registry carries the unsaved state. Simulated only in an "entity ticking" chunk
(simulated, 8 neighbors loaded). Player seated on a cushion: they get off on `/tp`, on
`/spreadplayers`, on a pearl, on a chorus fruit, on respawn, on a dimension change
and on switching to spectator, as from a mount; the player's re-mount delay is reset to 0 at
each dismount (the game overwrites it after the mount's 60). Comparator behind a
conductive block: reads the frame facing it (rotation % 8 + 1 with an item, 0 without).

Known differences (not faithful):
- Invulnerable mannequin: in the game it is a living entity (health 20, base attributes) that
  takes hits and explosions, recoils if not immobile and dies. Here the hit is
  absorbed and the explosion ignores it. Cause: the living-entity damage chain only
  covers mobs, the mannequin is an NBT compound; to be wired up with it.
- Effects of a stand or a mannequin (`/effect`, `active_effects`): kept in its compound, counted
  down each tick, read by its damage (fire resistance, resistance), its breath and the cobweb
  rule. Not played yet: the ones that act on their own (poison, regeneration, wither, instant),
  slow falling and levitation, the attribute modifiers, the particles, invisibility and glow; the
  clients are told by the effect packets (the game keeps those for riders).
- Item held on a stand or a mannequin: only the named tag acts (items
  to equip on click are not tried). Mobs do not accept the tag yet.
- Direct source of an End crystal explosion: never "in water" (crystals without fluid
  state); the game then spares the hanging items.

## Uncertain points

- Exact order of the entries of the synchronized registries and exact list of the registries: to be taken from
  the reference capture of a vanilla 26.3 server (`rc-testdata`) rather than assuming the alphabetical
  order of the files.
- Missing or non-`full` chunks in milestone 1: send an empty chunk (the player can fall into the
  void) or send nothing (the client shows a hole and blocks the player at the edge, like an unloaded
  chunk) — to be decided; the official game, for its part, generates them.
- Loot on break and item entities: without entity simulation, no loot in milestone 1;
  to confirm with the roadmap (survival unusable without it).
- NBT → entity data conversion (`set_entity_data`) per type: work specific to each type, not
  specified here (`entities.md` gives the client-side indices).
- Minimal content of `update_recipes` and of the recipe book accepted by the client without error:
  to verify on our client (empty lists expected to work fine).
- `player_info_update` of the local player in singleplayer: the displayed latency and the skin properties (singleplayer
  has no online account) — take what the client expects for its own model.
