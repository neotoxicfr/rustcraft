# Debug screen (F3), debug options, F3 + … keys (26.4.1)

Clean-room spec, written from a reading of the decompiled 26.4.1 client (kept outside the repository). In our
own words; only data identifiers (entries, option keys, translation keys, displayed strings) are taken as is,
because they are visible to the player or persisted.

Cross-references:
- `hud.md`: GUI frame, layer order (the debug screen comes after the open screen,
  § 1 point 6), 2D crosshair that the 3D crosshair replaces.
- `option-menus.md`: `key.debug.*` assignments (§ 3.10, keys = physical positions),
  `reducedDebugInfo`, `debugGuiScale`, `pauseOnLostFocus`, `advancedItemTooltips`,
  `improvedTransparency`, F3+Escape pause (§ 2.1), frame limit and inactivity.
- `text.md`: font, glyph width, `§` formatting codes (underline, colours).
- `chat.md`: client system message (the F3 + … feedback arrives there and is read by the narrator).
- `sounds.md`: channels (§ 3.5), mood.
- `targeting.md`: targeted block and entity.

Conventions: colours `0xAARRGGBB`; "GUI" = virtual interface pixels; integer divisions
truncated; numbers formatted in the "root" locale style (decimal point, no thousands separator).

---

## 1. Model: entries, statuses, profiles

### 1.1 Entries

The debug screen is no longer a fixed block: it is a **list of identified entries**
(`minecraft:<name>`), each producing zero or more lines, or driving a renderer.
Two categories (for the options screen):
- **text** (`debug.options.category.text`, "Debug Screen Text", sort key 1);
- **renderers** (`debug.options.category.renderer`, "Debug Renderers", sort key 2): entries with no
  text that enable a 3D rendering (§ 4).

### 1.2 Status of an entry

Three statuses (serialised name):
- `alwaysOn`: always displayed, even with F3 closed;
- `inOverlay`: displayed only when the F3 screen is open;
- `never`: never. **Default status of any entry absent from the table.**

"F3 screen open" (called *overlay visible* here) is a runtime boolean, **not persisted**,
false at startup.

### 1.3 Active list

Recomputed on every change of status, overlay visibility, profile, and when the
"reduced info" state changes (option `reducedDebugInfo`, or the "reduced debug info" flag
received from the server in the world join packet / entity event, see `option-menus.md`).
Reduced info = server flag **or** local option.

An entry is active if its status is `alwaysOn`, or `inOverlay` with the overlay visible, **and**
if it is allowed in the current reduced-info state (§ 3, "reduced" column).
The active list is **sorted by identifier path** (lexicographic order of the string after
`minecraft:`, then namespace): this order fixes the order in which entries are called, hence
the order of the lines (§ 2). A version counter is incremented on every rebuild (the 3D
renderers resynchronise on it).

### 1.4 Profiles

Two predefined profiles (status of the entries; everything else `never`):

| Entry | `default` | `performance` |
|---|---|---|
| `3d_crosshair` | inOverlay | — |
| `game_version` | inOverlay | — |
| `fps` | inOverlay | **alwaysOn** |
| `tps` | inOverlay | inOverlay |
| `memory` | inOverlay | inOverlay |
| `system_specs` | inOverlay | — |
| `player_position` | inOverlay | — |
| `player_section_position` | inOverlay | — |
| `simple_performance_impactors` | inOverlay | inOverlay |
| `gpu_utilization` | — | inOverlay |

Labels: `debug.options.profile.default` "Default profile", `debug.options.profile.performance`
"Performance profile".

Loading a profile replaces the whole status table. Changing a status by hand switches to
"custom" (no current profile any more).

### 1.5 Quick toggle of an entry (used by F3+B, F3+G…)

| Current status | Overlay visible | New status | "Shown" result |
|---|---|---|---|
| alwaysOn | either | never | no |
| inOverlay | yes | never | no |
| inOverlay | no | alwaysOn | yes |
| never | yes | inOverlay | yes |
| never | no | alwaysOn | yes |
| absent | either | alwaysOn | yes |

Each toggle switches to custom and **saves** the file (§ 5.2).

---

## 2. Text layout

### 2.1 Display conditions

Nothing is drawn until the game's initial loading is finished, nor if the HUD is hidden
(F1) **unless** a screen is open, whichever it is (chat, death, dialog, book, game mode
switcher, server packs prompt, screens outside a world); the resource loading overlay is no
screen (`pause.rs` `f3_drawn`). Nothing either if the active list is empty (the help
§ 2.3 is therefore only displayed if there is at least one active entry). Without a world (title
screen, connection, loading, reconfiguration) the screen shows too, with the entries that read
neither the world nor the player: version, frames, memory, system, GPU, settings that weigh,
sound cache, particles, screen effects. The network
charts need a connection. The F3 screen is drawn in
its own GUI layer, above the HUD and the open screen (`hud.md`). The debug options screen
redraws it under its background blur.

### 2.2 Collection

Each active entry, in the order of § 1.3, may write:
- a **priority line**: added on the left if the left has **at most** as many lines as the right,
  otherwise on the right (alternating left, right, left…);
- in a titled **group**, a **fact** (name, value), a **line**, or a **drawing**. Several entries may
  write in the same group, in their call order; groups keep the order of their first appearance.

| Group | Title | Accent | Preferred side |
|---|---|---|---|
| position | `Position` | `FFFFFF` | left |
| memory | `Memory` | `FF9B00` | right |
| system | `System Specs` | `FF0000` | right |
| impactors | `Performance Impactors` | `00FF00` | right |
| light | `Light` | `FFFF00` | — |
| block | `Looking At Block` | `CC00FF` | — |
| fluid | `Looking At Fluid` | `FFCC00` | — |
| entity | `Looking At Entity` | `00FFCC` | — |
| rendering | `Chunk Rendering` | `F0B0A0` | — |
| heightmap | `Heightmap` | `00AAFF` | — |
| generation | `Chunk Generation` | `99FFAA` | — |
| spawns | `Entity Spawn Counts` | `FF4444` | — |
| misc | none | none | — |
| help | `Help` | none | — |

The "server" values only exist in singleplayer (integrated server); in multiplayer the "server
chunk" is always absent. In singleplayer they come from `rc_sim::debug_report`: while one of the
entries `tps`, `player_position`, `heightmap`, `local_difficulty`, `entity_spawn_counts`,
`chunk_source_stats` is shown,
the screen posts its dimension and feet block every frame and the server answers at its next loop
turn with the values of its last tick (server chunk of the feet when loaded, forced chunks, sprint,
local difficulty, last natural spawn census); nothing is computed otherwise. The targeted block
and fluid always read the client world.

Reals (`%.Nf` of the game): rounding **half up** on the shortest decimal digits of the value (a
single-precision value widened to double first), e.g. `%.0f` of 2.5 = `3`, where Rust's `{:.N}`
rounds the exact binary value half to even (`java_fixed`).

### 2.3 Help and columns

The misc group goes after all the others. If the overlay is visible, the help group follows it:
- `Debug charts: [M+1] Profiler <state>; [M+2] <fps> <state>;`
- `[M+3] <network> <state>; [M+4] Lightmap <state>`
- `To edit: press [M+F6]`

where `[M+X]` = `[` + translated name of the modifier key + `+` (omitted if it is not assigned) +
translated name of the action key + `]` (current keys, e.g. `[F3+2]`); `<state>` = `visible` /
`hidden`; `<fps>` = `fps + tps` in singleplayer, `fps` otherwise; `<network>` = `Ping` in
singleplayer, `Bandwidth + Ping` otherwise.

Each column starts at y = 2, under its priority lines (and 9 empty pixels) if it has any; each group
takes its height and 9 empty pixels. Empty groups are left out. A column whose next group would
start at or past the bottom of the screen is full. In order:
1. the groups drawn on the previous frame, in the same column and in the same order, while that column
   is not full: a group that grows does not make the others change sides;
2. the groups that prefer a side, unless that column is full;
3. the others: on the left if it is strictly shorter than the right and not full, otherwise on the
   right if it is not full, otherwise not drawn.

The columns are forgotten when the active list changes and when the screen is not shown.

### 2.4 Scale

`debugGuiScale` (−1 "Unchanged", 0 "Auto" **default**, otherwise integer):
- −1: current GUI scale;
- 0: `max / 2`, where `max` is the window's maximum automatic scale (the largest `s` such that
  width/s ≥ 320 and height/s ≥ 240, bounded by the forced Unicode setting);
- n > 0: n bounded by that same maximum scale.

If the resulting scale `e` satisfies `0 < e < GUI scale`, a factor `e / GUI scale` is applied
and the virtual surface becomes `pixel_width / e` × `pixel_height / e`
(integer divisions). Otherwise we stay at the GUI scale (never enlarged beyond it). This factor
also applies to the charts, the lightmap and the pie chart.

### 2.5 Drawing

- Width of a group: the widest of its lines, of its title + 3, of its drawings, and of its facts (the
  widest name + 5 + the value). `x = 3` on the left, `x = L − 3 − width` on the right (L = virtual
  width of § 2.4). Height: 9 per fact, per line and for a title, plus its drawings.
- Title: background `0x90303030` over `[x − 1, y − 1] → [x + width + 1, y + 8]`, white text at
  `x + 3`. The rest of the group has one background, `0x90505050`, down to 1 pixel under it.
- Accent: opaque stroke one pixel wide against the edge of the screen, over the height of the group
  (1 more above and below).
- Facts: the names, `0xFFE0E0E0`, end on the same column and are followed by `:`; the values start 5
  pixels further. A value has parts in white (what is measured) and the rest in `0xFFD0D0D0`.
- Then the lines, `0xFFE0E0E0`, 2 pixels lower if there are facts, then the drawings.
- Text **without shadow**. The `§` codes present in the strings apply normally.

---

## 3. Text entries

"Group" column: P = priority line, otherwise the group of § 2.2. "Reduced" column: yes = stays
displayed with reduced info. "Singleplayer only" = writes nothing on another server. In the formats
below, a fact is `Name: value`.

| Identifier | Group | Reduced | Condition |
|---|---|---|---|
| `game_version` | P | yes | always |
| `fps` | P | yes | always |
| `tps` | misc | yes | connection and world present |
| `memory`, `detailed_memory` | memory | yes | always |
| `system_specs` | system | yes | always |
| `gpu_utilization` | misc | yes | always |
| `simple_performance_impactors` | impactors | yes | always |
| `chunk_render_stats` | rendering | yes | view area exists |
| `chunk_section_status` | rendering | no | world present |
| `entity_render_stats` | misc | yes | world present |
| `chunk_source_stats` | impactors | yes | world present |
| `sound_cache` | misc | yes | always |
| `lightmap_texture` | light | yes | world present |
| `player_section_position` | position | yes | camera entity present |
| `player_position`, `player_speed` | position | no | camera entity present |
| `looking_at_block_state` / `_tags` | block | no | block targeted |
| `looking_at_fluid_state` / `_tags` | fluid | no | fluid targeted |
| `looking_at_entity` / `_tags` | entity | no | entity targeted |
| `light_levels` | misc | no | camera and world |
| `heightmap` | heightmap | no | camera, world and client chunk |
| `biome` | position | no | feet within the buildable height |
| `local_difficulty` | misc | no | **singleplayer only** |
| `day_count` | misc | no | world present |
| `entity_spawn_counts` | spawns | no | **singleplayer only** |
| `chunk_generation_stats`, `chunk_load_status` | generation | no | **singleplayer only** |
| `sound_mood` | misc | no | player present |
| `post_effects` | misc | no | at least one active effect |
| `particle_render_stats` | impactors | no | always |

The renderer entries (§ 4) are all "no" (hidden with reduced info). `environment_attribute` and
`visualize_environment_attribute` (F3+5) are only allowed in a development build: neither shown nor
listed (§ 5), kept in the file like any unknown entry.

### 3.1 Version — `game_version`

`Minecraft <version name> (<launched version>/<client brand>)`, e.g.
`Minecraft 26.4.1 (26.4.1/vanilla)`. Version name = `26.4.1`; launched version = value passed by the
launcher (for us: `26.4.1`); client brand = `vanilla` (implementation choice: keep
`vanilla`, which is also the brand announced to the server, or announce `rustcraft` everywhere
consistently).

### 3.2 Frames — `fps`

`<fps> fps T: <limit><mode> @<Hz>Hz`, e.g. `144 fps T: inf (fifo) @144Hz`.
- `<fps>`: number of frames rendered during the last elapsed second (counter reset
  every 1,000 ms).
- `<limit>`: **effective** frame limit (option, or 60 out of world in a menu, 10 minimised window
  or long inactivity, min(option, 30) short inactivity, see `option-menus.md`);
  `inf` if it equals 260 (= "unlimited").
- `<mode>`: surface presentation mode: ` (immediate)`, ` (mailbox)`, ` (fifo)`,
  ` (fifo relaxed)`, empty if unknown. Direct correspondence with the wgpu modes.
- `<Hz>`: refresh rate of the screen's active video mode, an integer if round otherwise `%.2f`; `0`
  if unknown. The rate is the window library's single-precision value, truncated to hundredths
  (60.001 Hz is shown `60`, 143.859 Hz `143.85`); `%.2f` rounds half up the shortest digits of
  that value widened to double (`video::rate_label`, also the fullscreen mode labels).

### 3.3 Server — `tps`

`Server` in multiplayer: `"<server brand>"<state>`, e.g. `"Paper"`; `Packets`: `<tx> tx, <rx> rx`.
- Brand: last value received on the `minecraft:brand` channel (`null` if never received).
- `<state>`: ` (frozen - stepping)` if the world advances step by step, ` (frozen)` if it is frozen,
  otherwise empty (tick-rate state received from the server).
- `<tx>`/`<rx>`: smoothed averages of the **packets** sent/received per second, `%.0f`. Every
  20 iterations of the network loop (1 s): `avg = 0.25·count + 0.75·avg`, then count reset to 0.

`Server` in singleplayer: `Integrated @ <ms>/<target> ms<state>`: smoothed tick
duration `%.1f`, target = milliseconds per tick `%.1f`; while the integrated server sprints
(`/tick sprint`), `<state>` = ` (sprinting)` and `<target>` = `-`.

### 3.4 Memory — `memory`, `detailed_memory` (group "memory")

JVM values. `memory` writes 3 facts:
- `Used: <p>% <u>/<m>MiB` with `%2d%%` and `%03d` (e.g. `Used: 23% 941/4096MiB`); u = used,
  m = maximum allowed, p = u·100/m as an integer;
- `Alloc rate: <r>MiB/s` (`%03d`): recomputed at most every 500 ms; if no garbage
  collector has run since the previous measurement, `r = (u − u_prev) / Δt` rounded, otherwise the
  previous value is kept;
- `Allocated: <p>% <a>MiB`: a = memory reserved by the JVM, p = a·100/m.

`detailed_memory` writes 2 facts, **before** those of `memory` (alphabetical order):
`Heap: i=%03dMiB u=%03dMiB c=%03dMiB m=%03dMiB` then the same named `Non-heap`
(initial, used, committed, maximum). MiB = bytes / 1024 / 1024 truncated.

**Implementation choice (native client)** — keep the formats, change the source:
- `Used`: u = live bytes counted by our global allocator (atomic counter), m = total physical
  memory of the machine;
- `Alloc rate`: bytes allocated (cumulative, not net) per second, 500 ms window;
- `Allocated`: committed memory of the process ("commit" / private working set);
- `detailed_memory`: `Heap` = Rust allocator, `Non-heap` = GPU memory allocated by the rendering
  engine (wgpu allocation report); fields without an equivalent set to 0.

### 3.5 System — `system_specs` (group "system")

Four facts (five on Windows), then two lines:
1. `Java: <Java version>` — **choice**: `Rust: <compiler version>` (e.g. `Rust: 1.99.0`),
   same place.
2. `CPU: <n>x <name>`: number of logical processors and commercial name, multiple spaces reduced
   to one; `<unknown>` if unreadable. Computed only once.
3. `Display: <W>x<H> (<GPU vendor>)`: size of the framebuffer in pixels; vendor named from its
   PCI identifier like the game's Vulkan backend: `AMD` (0x1002, 0x1022), `IMGTEC` (0x1010),
   `APPLE` (0x106B), `NVIDIA` (0x10DE, 0x12D2), `ARM` (0x13B5), `MICROSOFT` (0x1414), `BROADCOM`
   (0x14E4), `QUALCOMM` (0x168C, 0x17CB, 0x1969, 0x5143), `INTEL` (0x8086), otherwise `0x<hex>`
   (lowercase, no padding).
4. `Window: <w>x<h> (<d>x pixel density)`: size of the window in screen coordinates, density
   `%.2f` (buffer pixels / screen coordinates).
5. Windows only, `DXGI: On` or `Off`: the frames go through that API. **Choice**: `On` with our DX12
   backend, `Off` with Vulkan, which presents by itself (the game's option of a Vulkan image
   presented through DXGI has no equivalent here; its value stays in options.txt).
6. `<GPU name><type>`: type ` (iGPU)` integrated, ` (dGPU)` discrete, ` (vGPU)` virtual,
   ` (software)` processor, empty otherwise (direct correspondence with the wgpu adapter type).
7. `<backend> <driver>`: name of the API (`Vulkan`, `DX12`…) then the **first line** of the
   driver description, not trimmed. Vulkan: `<API major.minor.patch> <driver name> <driver
   info>` (API version of the device, e.g. `Vulkan 1.3.289 NVIDIA 566.36`). DX12 (no game
   equivalent): driver name and information, trimmed. The same texts fill "Graphics Backend",
   "Graphics Vendor" and "Graphics Drivers" of the F3+L system report.

### 3.6 GPU — `gpu_utilization`

`GPU Utilization: <n>%` with n = GPU time of the last measured frame / CPU duration of that frame × 100,
rounded. Above 100: `100%` in red. The measurement (GPU timing query)
is only made if the entry is active; otherwise the value is reset to 0. Native equivalent:
wgpu timestamp queries around the frame (implementation choice; if not supported,
display `0%`).

### 3.7 Settings that weigh — `simple_performance_impactors`

- `OIT`: improved transparency, `On` / `Off`; `Clouds`: `Off` / `Fast` / `Fancy`; `Biome Blend`:
  radius (0–7);
- `Filtering`: translated label (`None`, `RGSS`, `Anisotropic`), followed for the last one by
  ` <k>x` (k = effective level);
- `Multi-draw`: `On` if the terrain is drawn by indirect multi-draws, otherwise `Off`.

### 3.8 Rendering statistics

- `chunk_render_stats`: `Chunk Sections: <rendered> / <total>` (sections visible this frame having at
  least one non-empty layer / all those of the view area, whose side is 2 × the distance + 1);
  `Culling: off` only while the smart section sorting is off; `View Distance` (effective); `Queued`
  (sections waiting to be compiled); `Avail Buffers` (compile buffers available).
- `chunk_section_status`: map of the columns of the view area, x to the right and z down, one cell of 3
  pixels per column, 2 apart, with a white border of 1 pixel if one of its sections is seen this frame.
  Green: a section has something to draw; yellow: a mesh is to come; red: chunk not received; black
  otherwise. Difference: the game's pink of a column still without light does not exist here, light
  comes with the chunk.
- `entity_render_stats`: `Entities: <rendered> / <total>` (entities whose render state was extracted
  this frame / entities of the client world); `Simulation Distance` (received from the server).
- `chunk_source_stats`: `Client Chunks: <loaded> loaded (<capacity> max)`: capacity = number of cells
  of the client chunk array (square grid of the view distance); `Client Entities: <entities> in
  <sections> sections (<chunks> ticking chunks)`: entities known, the local player among them,
  sections holding some, chunks where entities are active, that is all those loaded. In singleplayer
  two more, `Server Chunks: <chunks> loaded` (those on their way included) and
  `Server Entities: <a>,<b>,<c>,<d>,<e>,<f>,<g>`: entities known; entities visible; sections holding
  some; chunks whose entities are loaded or loading; chunks where they are visible; loads received and
  not handled yet; chunks to unload. Differences: our server reads and puts away the entities of a
  chunk within one tick, so the last two are always 0, d counts the chunks in memory and e those of
  them at level 33 or less; the chunks held are counted from the tickets of the players and of the
  forced chunks.
- `particle_render_stats`: `Particles: <number of live particles>`.
- `post_effects`: `Post Effects: <id1>, <id2>` (post-processing effects applied to the last frame drawn, in
  their order, e.g. `minecraft:spider` when spectating a spider); nothing if none.

### 3.9 Position — "position" group

`player_position` (**camera** entity, the one we are watching as a spectator):
1. `XYZ: %.3f / %.5f / %.3f`.
2. `Block: x y z` (block of the feet, integer coordinates by floor).
3. `Chunk: cx sy cz [rx rz in r.RX.RZ.mca]`: chunk, vertical section (`y >> 4`), position
   within the region (`c & 31`), region (`c >> 5`).
4. `Facing: <dir> (<text>) (%.1f / %.1f)`: horizontal direction in lowercase (`north`,
   `south`, `west`, `east`, from the yaw: `floor(yaw/90 + 0.5) & 3` → south, west, north,
   east), text `Towards negative Z` / `Towards positive Z` / `Towards negative X` /
   `Towards positive X`, then yaw and pitch brought into [−180, 180).
5. `Dimension: <identifier>` (e.g. `minecraft:overworld`).
6. `Forced Chunks: <n>`: chunks forced on the integrated server (`/forceload`), only if there are any
   (never in multiplayer).

`player_section_position`: `Section-Relative: %02d %02d %02d` (x & 15, y & 15, z & 15 of the feet
block).

`player_speed`: `Speed: %.3f blocks/tick` = 3D norm of the camera entity's displacement between
its last two ticks (if it has a controlling player passenger: that player's speed).

Order within the group (alphabetical by entry): `Biome` (§ 3.11), facts of `player_position`, then
`player_section_position`, then `player_speed`.

### 3.10 Targeted target

Ray cast from the camera entity, range **20 blocks**, with frame interpolation = 0: from where
its eyes were at the previous tick (current eye height), along its view at the previous tick (head
yaw of a living entity; the local player's view, which the mouse turns at once, only lags by the
rotation of a boat), so one tick behind the crosshair. Block outline shapes, independent of the interaction
range; two casts: without fluids (block) and stopped by any fluid, source or not
(fluid). The fluid cast also tests, in each block, the fluid's own shape: a box as high as the
fluid (1 under the same fluid, otherwise amount / 9); the nearer of the outline and the fluid box
counts, the outline on a tie. Nothing if the ray does not hit a block.

- `looking_at_block_state`: `Coordinates: x, y, z`, `Type: <identifier>` (`minecraft:oak_stairs`),
  then one fact per property, **sorted by name**; a true value is green (`0x00FF00`), a false one red
  (`0xFF0000`).
- `looking_at_block_tags`: one line `#<tag>` per block tag
  (e.g. `#minecraft:mineable/axe`), from the tags received from the server.
- `looking_at_fluid_state` / `_tags`: same with the fluid: its identifier (`minecraft:empty` if the hit
  block has no fluid), its properties `source` and `level` (1 to 8; 8 for a source and for falling
  fluid), its tags.
- `looking_at_entity`: if an entity is under the crosshair (same entity as in `targeting.md`,
  interaction range): `Coordinates: %.2f, %.2f, %.2f`, `Type: <identifier>` (`minecraft:pig`).
  `looking_at_entity_tags`: `#<tag>` per tag of the type.

The "server" states (development flag) are not concerned.

### 3.11 Environment

- `light_levels`: `Light: <raw> (<sky> sky, <block> block)` at the feet
  block; raw = max(sky, block) (sky darkening ignored); values from the client light engine
  (`lighting.md`).
- `lightmap_texture`: § 7.6.
- `heightmap`: at the feet's (x, z), y of the **highest block taken** (one below the first free height
  stored by the map), in this order: `(WG) Surface`, `Surface`, `(WG) Ocean Floor`, `Ocean Floor`,
  `Motion`, `Motion (w/o Leaves)`. `Surface` and the two `Motion` are sent to the client: its value, or
  `<c> (client), <s> (server)` if the server chunk is loaded and differs. The others are the server's
  alone, empty without its chunk (always in multiplayer). The `(WG)` maps no longer exist in a finished
  chunk: worked out from its blocks, they show the same as the two after them. Difference: the game
  works them out once and does not follow the changes made to the blocks afterwards.
- `biome`: `Biome: <identifier>` (e.g. `minecraft:plains`) at the feet block, only if its y
  is within the buildable height; `[unregistered …]` for a biome without a key.
- `day_count`: `Day: <n>` = total ticks of the Overworld day clock / period (24,000),
  truncated; the fact only exists if the `overworld_day` timeline exists in the received
  registries.
- `sound_mood`: `Sounds: <a>/<A> static + <b>/<B> streaming`: point sources used/max,
  streaming sources used/max (`sounds.md` § 3.5, e.g. 247 and 8; a sound gives its source back at
  the tick after its end; all 0 without an audio output); `Mood: %.2f%%`: ambient mood × 100 (0 if the
  dimension has no biome ambience handler).
- `sound_cache`: `Sound Cache: <n> buffers, <t> MiB` (decoded buffers in cache, size rounded
  **up** to the MiB).
- Singleplayer only (nothing in multiplayer):
  - `local_difficulty`: `Local Difficulty: %.2f // %.2f` (effective difficulty, special
    multiplier) at the feet block, only if the server chunk is loaded and the feet within the
    build height;
  - `entity_spawn_counts`: `Chunks` (spawn chunks), then mobs per category `Monsters`, `Creatures`,
    `Ambients`, `Axolotls`, `UG Water Creatures`, `Water Creatures`, `Water Ambients`, `Misc` (always
    0), as of the last natural spawn pass of the dimension (counts after that pass's spawns); nothing
    before the first pass;
  - `chunk_generation_stats`: at the feet block, the labelled functions listed by the noise settings
    of the dimension (`debug_functions` of the data: `Final Density`…, `%.3f`), then, with a biome
    source by climate, `(BB) Peaks/Valleys`, `(BB) Continents`, `(BB) Erosion`, `(BB) Temperature`,
    `(BB) Humidity`, then `Blending: Old` in a chunk of the old generation;
  - `chunk_load_status`: map of the chunks the server holds (§ 8.7).

---

## 4. Renderer entries (no text)

| Identifier | Effect | Access |
|---|---|---|
| `entity_hitboxes` | entity boxes (§ 8.1) | F3+B |
| `chunk_borders` | chunk borders (§ 8.2) | F3+G |
| `3d_crosshair` | 3D crosshair instead of the 2D one (§ 8.3) | default profile |
| `chunk_section_paths`, `chunk_section_octree`, `chunk_section_visibility` | section sorting diagnostics | options screen |
| `visualize_water_levels`, `visualize_heightmap`, `visualize_collision_boxes`, `visualize_entity_supporting_blocks`, `visualize_block_light_levels`, `visualize_sky_light_levels`, `visualize_solid_faces`, `visualize_sky_light_sections` | 3D development visualisations | options screen |
| `visualize_chunks_on_server` | levels of the integrated server's chunks | singleplayer only |

All those of the options screen are reachable by the player, hence to be reproduced. Done: the
first three, the eight `visualize_*` (§ 8.4), `chunk_section_paths` and
`chunk_section_visibility` (nodes of the occlusion walk, § 8.5), `chunk_section_octree` (§ 8.6)
and `visualize_chunks_on_server` (§ 8.7).

### 8.5 Section paths and visibility

For each section reached by the occlusion walk and within the view:

- paths: segment from the centre of the section to the centre of each neighbour from which the
  walk arrived there (all arrivals, not just the first), width 3, opaque, HSV hue
  (step / 50, 0.9, 0.9); black for the starting nodes (step 0: camera section, or
  edge layer when the camera is outside the world);
- visibility, only if the section has geometry: for each ordered pair of faces
  (a, b) that do not communicate, opaque red segment from the middle of a to the middle of b; if there
  is at least one, solid box of the section shrunk by 0.5 per side, colour
  (alpha 0.2; 0.9; 0.9; 0).

---

## 5. Debug options screen (F3+F6)

### 5.1 Content

- Title `debug.options.title` "Debug Options", preceded by a space of 1/3 of the list width
  and followed by a search field (width 1/3, height 20, hint `debug.options.search`
  "Search..." in the search hint style); the field has focus on opening.
- Centred subtitle `debug.options.warning`, colour `0xFFDF5050`, wrapped to the list width.
- Header 61, footer 33; list of rows of 20, row width 350.
- List: all entries sorted by category (text then renderers) then by identifier; a
  category row (bold underlined label, centred) before each category change. The
  filter keeps the entries whose **path contains** the typed text (case-sensitive).
- Entry row: the path (`fps`, not `minecraft:fps`) on the left in white; in grey
  `0xFF808080` and italic if the entry is not allowed under reduced info while that is
  active (tooltip `debug.options.notAllowed.tooltip` when hovering the name). On the right, three
  buttons of 60×16 joined, from left to right: `options.off` "OFF", `debug.entry.overlay`
  "In Overlay", `debug.entry.always` "Always". The button of the current status is **inactive** and
  coloured (OFF white, In Overlay `0xFFFFFF55`, Always `0xFFDF5050`); the other two active, text
  `0xFFBABABA`. Clicking sets the status, saves, and re-enables the profile buttons.
- Footer: button "Default profile" (120), "Performance profile" (120), option button
  `debugGuiScale` (110; GUI scale label, values `Unchanged` / `Auto` / integer,
  tooltip `options.debugGuiScale.tooltip`), "Done" (60); spacing 4. The button of the current
  profile is inactive; clicking a profile loads it, saves and refreshes the rows.
- Narration of a button: `debug.entry.currently.<status>` ("<name>: Currently only in debug
  overlay", etc.) + value.
- The F3 screen stays drawn behind the blur. An F3+… action made in this screen refreshes the
  rows.

### 5.2 File `debug-profile.json`

In the game folder. Compact JSON, two exclusive forms, written with a `DataVersion` field:
- `{"profile":"default"}` or `{"profile":"performance"}`;
- `{"custom":{"minecraft:fps":"alwaysOn","minecraft:entity_hitboxes":"inOverlay",…}}`.

The format is versioned like the other data (data version field added on
writing; absent = old version). Read at startup: file absent → `default` profile
(without writing); unreadable → `default` profile **and** the file is rewritten. A file is taken
or refused as a whole: refused if the root is no object, if the profile is neither of the two, if
`custom` is no object, if one of its statuses is not one of the three or one of its keys is no
identifier, or if an entry is there twice (with and without `minecraft:`), even beside a valid
profile. A valid profile wins over `custom`; neither of the two is an empty table, not the
`default` profile. An older file is brought up to date first (`DataVersion` absent = 4649): below
4650 the status `inF3` is `inOverlay`; below 4763 `looking_at_block` and `looking_at_fluid` get
their `_state` suffix (an entry already there under the new name wins); below 5001 `post_effect` is
`post_effects` (the old name wins). Written on
every status change or profile choice. Unknown identifiers kept but ignored. The custom table
holds every status set, **explicit `never` included**; an entry never set stays absent (which
matters for the quick toggle, § 1.5).

---

## 6. F3 + … keys

### 6.1 F3 alone

`key.debug.overlay` and `key.debug.modifier` are both on F3 by default. When they are on the
same key, the overlay toggles on the **release** of F3, unless an F3+… action was
triggered during the press (F3 served as a modifier). If they differ, the overlay toggles when
its own key is pressed. This also works with any screen open, those outside a world included;
only a key binding waiting for its key keeps the press for itself. A screen that takes the whole
keyboard (text field, question, book…) still receives the letter of an F3+… action.

F3+F6 closes the current screen, as Escape would, before it opens the options; a screen Escape does
not close (connection, loading, question, death) stays and nothing opens. Without a world, closing
the options gives a new title screen. The warnings about online play and
symbolic links and the alerts give way, the code of conduct and the questions do not. Over the end poem or credits, the player respawns first; over a server dialog that
Escape closes, its cancel action runs first; over the chat in bed, the player asks to get up.
Difference: over a dialog received during configuration, F3+F6 does nothing.

The chat only consumes its editing keys (arrows, Enter, Escape, Tab in a suggestion list, Ctrl
shortcuts…): with it open, F3 alone and F3+… act as in game, and the letter pressed is written in
the field as well, since typed text arrives separately. F3+F6 closes it, then opens the options.
Opening any screen releases the held keys, the modifier included: an F3 held since before the
opening no longer turns letters into actions, and its release still toggles the overlay.

While the modifier is held, the global keys (fullscreen, screenshot…) are ignored,
and a key that triggered an F3+… action is **not** passed to the game (no opening of the
inventory on F3+E, etc.). F3+Escape: pause without menu (`option-menus.md` § 2.1).

### 6.2 Feedback in the chat

Each feedback is a client system message: `[Debug]:` (`debug.prefix`, **bold**, yellow `§e`,
red `§c` for warnings) + space + text (white). See `chat.md`.

### 6.3 Actions (default keys; each action checks its own assignment)

| Key | Key id | Effect | Message |
|---|---|---|---|
| A | `reloadChunk` | recompiles all terrain sections | `debug.reload_chunks.message` "Reloading all chunks" |
| B | `showHitboxes` | toggles `entity_hitboxes` (§ 1.5); ignored without a player or with reduced info | `debug.show_hitboxes.on/off` "Hitboxes: shown/hidden" |
| D | `clearChat` | clears the **displayed** chat history (not the history of sent messages) | none |
| G | `showChunkBorders` | toggles `chunk_borders`; same restrictions as B | `debug.chunk_boundaries.on/off` "Chunk borders: shown/hidden" |
| H | `showAdvancedTooltips` | toggles `advancedItemTooltips`, saves options.txt | `debug.advanced_tooltips.on/off` "Advanced tooltips: shown/hidden" |
| I | `copyRecreateCommand` | copies the recreate command of the target (§ 6.4); nothing with reduced info | `debug.inspect.*` |
| N | `spectate` | "game master" permission required (level 2): if not a spectator → requests spectator mode, otherwise → previous mode (creative if unknown), through the game mode change packet | without permission: `debug.creative_spectator.error` "Unable to switch game mode; no permission" |
| F4 | `switchGameMode` | if world present and **no screen**: opens the mode switcher (§ 6.5) if permitted, otherwise message | `debug.gamemodes.error` "Unable to open game mode switcher; no permission" |
| F6 | `debugOptions` | closes the options screen if open; otherwise, if the current screen can be interrupted, closes it and opens the options screen | none |
| P | `focusPause` | toggles `pauseOnLostFocus`, saves | `debug.pause_focus.on/off` "Pause on lost focus: enabled/disabled" |
| S | `dumpDynamicTextures` | writes the dynamic atlases as PNG in `screenshots/debug/` | `debug.dump_dynamic_textures` "Saved dynamic textures to %s" (underlined relative path, clickable → opens the file) |
| T | `reloadResourcePacks` | message **then** reload of resources | `debug.reload_resourcepacks.message` "Reloaded resource packs" |
| L | `profiling` | starts a 10 s profiling, or stops it if running | `debug.profiling.start` "Profiling started for 10 seconds. Use F3 + L to stop early"; at the end `commands.debug.stopped` (duration `%.2f` s, ticks, ticks/s `%.2f`) and `debug.profiling.stop` "Profiling ended. Saved results to %s" (underlined clickable path) |
| C | `copyLocation` | copies `/execute in <dimension> run tp @s %.2f %.2f %.2f %.2f %.2f` (x, y, z, yaw, pitch **not wrapped**); ignored without a player or with reduced info | `debug.copy_location.message` "Copied location to clipboard" |
| C (held) | `crash` | see § 6.6 | |
| V | `dumpVersion` | version info in the chat | `debug.version.header` "Client version info:" then the `commands.version.*` lines (id, name, data, series, protocol `779 (0x30b)`, build_time, pack.resource, pack.data, stable/unstable) |
| 1 | `profilingChart` | toggles the profiler pie chart | none |
| 2 | `fpsCharts` | toggles the frame charts (+ tick) | none |
| 3 | `networkCharts` | toggles the network charts | none |
| 4 | `lightmapTexture` | entry `lightmap_texture`: `inOverlay` and overlay opened if it is not shown, otherwise `never` | none |
| X | `improvedTransparency` | toggles `improvedTransparency`, saves | `debug.improvedTransparency.on/off` "Improved transparency: enabled/disabled" |

**F3+Q no longer exists**: the `debug.*.help` and `debug.help.*` strings are present
in the language but no key displays them. Do not implement it.

Chart toggles (1–3): if the overlay is hidden, the toggle **forces** the chart to be displayed
(and opens the overlay); if the overlay is visible, it inverts the state. The frame charts (2),
network charts (3) are **mutually exclusive** (enabling one switches off the
other); the pie chart (1) is independent. A chart is only drawn if the overlay is
visible; its state is remembered during the session. While the pie chart is displayed, the
digits 0–9 **without** a modifier navigate the profiler tree (0 = parent).

Profiling, the pie chart and the texture dump depend on an internal profiler:
**implementation choice** — hook them to our own measurement zones, or only display the
messages for the time being.

F3+S writes one file per sheet and per detail level, `minecraft_textures_atlas_<sheet>.png_<level>.png`,
off the render thread; the message comes whether or not the files could be written. Differences: the
sheets are those of our renderer (`blocks`, `large_blocks`, `gui`, `items`, `particles`,
`celestials`, `entities`, `font`), a sheet made of layers is laid out in a grid of equal cells, and
the game's `.txt` lists of the sprites are not written (`render/texture_dump.rs`).

### 6.4 F3+I: recreate command

From the current crosshair target (`targeting.md`); nothing if nothing is targeted (no message).
- With the "game master" permission and **without Shift**: request to the server for the NBT data
  (block/entity tag query packets with a transaction number); on the answer,
  copy and message `debug.inspect.server.block` / `.entity` ("Copied server-side … data to
  clipboard").
- With the permission and Shift: NBT data known to the client (local block entity / locally
  saved entity), message `debug.inspect.client.*`. The game writes the
  whole save of the entity there: the values received from the server, and the client's defaults
  for what it never receives. We write (`tech_blocks/client_entity.rs`): what every entity saves
  (motion, rotation, air, name, silence, gravity, frost…), its passengers with their own identity
  and position (players left out), health, equipment, `LeftHanded` and `NoAI` of the mobs, the
  baby side of the age and its lock, the colour or variant of the type, the size of the cubes,
  shape and pose of the armour stand, item, rotation, side and invisibility of the frames, side
  of the painting, `powered` and `ignited` of the creeper. The glow never shows there: only the
  server knows its field. Difference, fields left out although their real value is known: the
  attributes, the leash, gliding and the sleeping place, the owner of a tamed animal and the state
  of a few types (horse, fox, bee, panda, goat horns, shulker side and opening, block an enderman
  carries, phantom size, end crystal, primed TNT, snow golem pumpkin, wolf sounds). The fields the
  client only knows by their default are left out as well: the command starts from the type's.
- Without permission: without NBT, message `debug.inspect.client.*`.
- Block: `/setblock x y z <state>` + NBT appended directly, state in the format
  `minecraft:oak_stairs[facing=east,half=bottom,shape=straight,waterlogged=false]` (properties
  sorted by name).
- Entity: `/summon <type> %.2f %.2f %.2f` + ` <SNBT>` if NBT; the keys `UUID` and `Pos` are
  removed.
- The clipboard is not modified if the string is empty.

### 6.5 Game mode switcher (F3+F4)

- Background: texture `textures/gui/container/gamemode_switcher.png`, area 125×75 from (0, 0) of
  a 128×128 sheet, placed at `(L/2 − 62, H/2 − 58)`.
- Four slots 26×26 (sprite `gamemode_switcher/slot`, selection `gamemode_switcher/selection`),
  step 31, together `4·31 − 5 = 119` wide, at `x = L/2 − 59 + 31·i`, `y = H/2 − 31`; item
  icon at (+5, +5): creative = grass block, survival = iron sword, adventure = buried treasure
  map, spectator = Eye of Ender. Order and cycle: creative → survival → adventure →
  spectator → creative.
- Name of the hovered mode centred at `y = H/2 − 51`, white; at `y = H/2 + 5`:
  `debug.gamemodes.select_next` "%s Next" with the name of the F4 key in aqua.
- Initial selection: previous mode; failing that survival if we are in creative, otherwise creative.
- F4 (while F3 is held) advances the selection; the mouse changes it as soon as it has moved
  since opening (or since the last F4).
- **Releasing F3** (or the mouse button assigned to the modifier) applies: if the chosen mode
  differs from the current mode and the permission is there, sends the game mode change packet;
  then closes. The screen does not pause the game.

### 6.6 F3+C held: deliberate crash

With `crash` and the modifier pressed together, a timer starts; releasing either
cancels it. Beyond 100 ms, any other F3+… action is blocked. Every second: first
`debug.crash.message` ("F3 + C is held down. This will crash the game unless released.",
yellow), then `debug.crash.warning` "Crashing in %s..." (red, remaining seconds rounded
up). At 10 s: crash with report "Manually triggered debug crash".
**Implementation choice**: write a crash report (log) and exit cleanly with
an error code; no real crash. Since C is also used by `copyLocation`, the initial press
copies the position.

---

## 7. Charts

### 7.1 Common geometry

- 240 samples at most (ring). Width = `min(240 + 2, L / 2)`; height of the area 60,
  placed on the **bottom** of the (virtual) screen. A row of 9 above for the labels
  (total height 69).
- Left chart at `x = 0`, right chart stuck to the right edge (`x = L − width`).
- Background `0x90505050` over `[x, bottom − 60] → [x + width, bottom]`.
- Bars: one pixel wide per sample, from `x + 1` to the right, from the oldest to the most
  recent; only the last `width − 2` (and at most 240) are shown. Bar from the bottom upwards,
  height according to the chart's own scale (no clamping: may exceed the top).
- White 1 px frame: horizontal lines at `bottom − 60` and `bottom − 1`, verticals at both edges.
- Above (y = `bottom − 69`), if there is at least one sample: `<min> min` on the left (x + 2),
  `<avg> avg` centred, `<max> max` on the right (− 2), colour `0xFFE0E0E0` with shadow.
- Inner labels: background `0x90505050` of the text width + 1 and height 9, text
  `0xFFE0E0E0` without shadow offset by (1, 1).
- Colour of a bar: three-point gradient (min → middle → max, value clamped), **linear
  per-channel interpolation in sRGB space**, each channel `c0 + floor(t·(c1 − c0))`.

### 7.2 Frames (F3+2, left)

- Sample = real duration of each frame (ns, from the start of the frame to the next, limiter
  included).
- Height = `round(ms × 60 / 33.333…)` (top = 30 fps). Text value `%d ms` rounded.
- Colours: 0 ms green `0xFF00FF00`, 28 ms yellow `0xFFFFFF00`, 56 ms red `0xFFFF0000`.
- Marks: label `30 fps` at the top, `60 fps` at mid-height with a white line at `bottom − 30`;
  if the option's frame limit is between 1 and 250, cyan line `0xFF00FFFF` at the height of
  `1/limit` (minus 1).

### 7.3 Server tick (F3+2, right)

Displayed only if there are samples. In multiplayer they come from the debug sample packet
(type "tick time"), to which the client **subscribes** (debug subscription packet) as long as the
frame charts are displayed; the server only answers players having the required permission
(operators). Each sample has 4 dimensions: full tick, tick method, scheduled tasks, wait (ns).
- Scale: `ms × 60 / mspt` with mspt = milliseconds per tick of the current tick rate (50).
- Main bar = full tick, colour green (≤ mspt) → yellow (1.125·mspt) → red
  (1.25·mspt); then on top, stacked from the bottom: tick method `0xFF991111`, tasks
  `0xFFBA995F`, other (= full − wait − method − tasks) `0xFF5F0E8C`.
- min/avg/max computed on full − wait. Label `%.1f tps` (= 1000 / mspt) at the top.
- On disconnection, the tick, ping and bandwidth logs are cleared (not the frames one).
- The set of subscriptions sent restarts empty on each entry into the game (`login`, including
  after a reconfiguration): chart open, the subscription is sent again to the new server.
- Subscription and ping requests go out from the play phase on (no waiting for the position).
- Singleplayer: the integrated server ALWAYS logs its ticks directly into the client's log
  (full = time since the previous reading, method = world tick, tasks = message processing,
  wait = sleep); chart visible without subscription. F3 server line:
  `Integrated server @ <smoothed>/<mspt> ms<state>, <tx> tx, <rx> rx`, smoothed = 0.8 × old +
  0.2 × method duration, on every server tick.
- Negative height ("other" part < 0): rectangle with its corners put back in order, hence drawn
  downwards, over the method and tasks parts.

### 7.4 Ping (F3+3, right)

- As long as the network charts are displayed, the client sends **on every tick** a ping
  request packet carrying the local time (ms, monotonic clock); sample = now −
  returned time, computed when the main thread processes the answer (start of the next frame),
  hence frame wait included.
- Singleplayer: the integrated server answers on its I/O thread, without waiting for its tick
  (≈ 0 ms); only the ping is shown (no bandwidth), help `Ping`, and
  `fps + tps` for F3+2.
- Scale: top = 500 ms (`round(ms × 60 / 500)`). Colours: 0 green, 250 yellow, 500 red.
  Label `500 ms`. Text `%d ms`.

### 7.5 Bandwidth (F3+3, left, multiplayer only)

- Sample per tick = bytes **received** during the tick (all packets, measured at raw
  reception), logged continuously since the connection.
- Value in bytes/s = bytes/tick × 20. Logarithmic height:
  `round(ln(v + 1) × 60 / ln(1,048,576))` (top = 1 MiB/s).
- Colours: 0 cyan `0xFF00FFFF`, 8,192 lavender `0xFFA0A0FF`, 10,485,760 red.
- White labelled lines at 64 B/s, 1.0 KiB/s, 16.0 KiB/s; label `1.0 MiB/s` at the top.
- Text: `≥ 1 MiB/s` → `%.1f MiB/s`, `≥ 1 KiB/s` → `%.1f KiB/s`, otherwise `%d B/s` (floor).

### 7.6 Lightmap (F3+4)

Entry `lightmap_texture`: lightmap texture (16×16) drawn at 64×64 in the "light" group, nearest
filtering, flipped vertically (sky 15 at the top), without a frame.

### 7.7 Profiler pie chart (F3+1)

Block 260 wide at the bottom right (centre x = `L − 140`), above the displayed charts
(bottom offset = 69 if a chart is shown, otherwise 10, plus 5 margin). Background `0x90505050`.
Disc of radius 105, thickness 10; title = current node (`[0] ` if it is not the root),
global percentage on the right; below, one line per child `[n] name`, local and
global percentage `##0.00%`, in the child's colour. Content depending on the profiler: to be adapted (§ 6.3).

Details:
- Profiler (on as long as F3+1 is shown): nested named zones, paths separated by
  0x1E, cumulative (duration, passes) since switch-on, never reset per frame; live
  reading during the frame. Nothing is shown on the first frame (results set at the end of
  the frame). Shares of a node: direct children, total = max(sum of children, node duration),
  global = max(root, total); the remainder is "unspecified" (single-precision float comparison); sorted
  by decreasing share then decreasing name; at the top the node itself (100%).
- Colour of a node: `(Java hash of the name & 0xAAAAAA) + 0xFF444444`.
- Layout: `cx = L − 140`, bottom = `H − offset − 5`, child lines above the bottom
  (9 px each), disc centre 67 px above the lines (drawn into the band from 52 above to 62 below
  that centre, whose middle is 5 lower, and clipped to it); title split on the dots
  (first line ≤ width − global % − 5 − "[0]", following ones 10 less, offset by
  10 + "[0]"); text with shadow, title white; "unspecified" child noted `[?]` (the
  numbers follow the index).
- Disc: per share, a fan of `floor(% / 4) + 1` segments, angle = cumulative × 2π / 100,
  x = sin × 105, y = cos × 52.5 (y downwards: the first share starts from the bottom); then a slice of
  10 px (colour × 128 / 255) under the segments whose middle has y ≥ 0.
- Digits (row or pad, F3 not held, pie chart shown and results set): 0 goes up to the
  parent (nothing at the root), n goes down into the n-th child except "unspecified"; the key
  keeps its ordinary effect.
- Our zones (game names): `root` → `scheduledPacketProcessing`, `scheduledExecutables`,
  `mouse`, `tick` (→ `Keybindings`, `gui`, `entities`, `blockEntities`, `animateTick`, `level`,
  `particles`, `playerSync`), `sound`, `frame` (→ `update`, `extract`, `render`, `fpsUpdate`).

### 7.8 F3+L recording

- Start: recording profiler switched on (it counts frames as "ticks"), start message; F3+L during
  recording requests the stop, effective at the end of the frame; otherwise end at the first
  end of frame after 10 s.
- End: `commands.debug.stopped` (seconds `%.2f`, frames, frames/s `%.2f`), then archive
  `debug/profiling/<local date>-<world or server entry name>-<version>.zip`, name
  passed through the game's free-name search (dots and forbidden characters → `_`); message
  `debug.profiling.stop` with the relative path (system separator), underlined, click = opens
  the folder.
- Content: `system.txt` (`key: value`), `client/options.txt` (options sorted `name: value`),
  `client/metrics/<category>.csv` (`@tick` then columns, CRLF, numbers in Java's `Double`
  format, first partial frame not recorded): `ticking` (`ticktime`, frame ns), `chunk
  rendering`, `gpu`, `jvm` (`heap MiB`, here the working set in whole MiB), `cpu` (`cpu#n`:
  busy share of each logical processor, read again at most every 501 ms; absent when the system
  does not tell); `client/deviations/ticktime/<frame>@<yyyy-MM-dd_HH.mm.ss.SSS>.txt` for each
  frame whose time grew by 200 % or more over the previous one (report of that frame alone,
  its time counted from the end of the previous frame, tick span 1); `client/profiling.txt`
  (profiling report header, durations, tree `[nn] |   name(passes/per tick) - %local/%global`,
  each zone's counters `#name total/per tick` listed before its children, then when a counter
  was increased `--- BEGIN COUNTER DUMP ---`: per counter `-- Counter: name --` and the tree
  `[nn] zone total:own/subtree average: own/subtree` per tick, children by decreasing subtree,
  whole divisions). The client counts `clientTick` in `tick` for each client tick of the frame.
- Singleplayer: the same under `server/` from the integrated server's ticks seen during the
  recording (`metrics/ticking.csv` with the full tick time including the wait, deviations,
  `profiling.txt` with the time and tick spans). Not reproduced: the server's zone tree and
  counters, its debug report (`levels/`, `gamerules.txt`, `stats.txt`, `threads.txt`,
  `classpath.txt`, `modules.txt`), and the Java executor tables (`event-loops`,
  `consecutive-executors`, `chunk rendering dispatching`).

---

## 8. Associated 3D rendering

World primitives: lines (thickness in screen pixels, world fog), points (square of
N pixels, no fog), solid faces (translucent, no fog, sorted from farthest to
nearest) and floating text facing the camera (interface glyphs, `scale / 16` block per pixel,
0.32 by default, centred, descending from its point, full light, no background). Depth-tested
unless stated otherwise, drawn with the block outlines, **before** the translucent terrain
(water in front tints them). Ordering by colour opacity: opaque strokes (alpha 255)
write depth (points never do since 26.4.1), then translucent ones pass without writing it (≤ test) — this is what makes the
edges of the current chunk purplish where 50 % red overlays blue. Order of the kinds:
each at its first appearance in "opaque faces, opaque lines, opaque texts, faces,
translucent lines, texts". Lines shrunk towards the camera by (1 − 1/256)(1 − 1/4096), faces
by (1 − 1/4096).

A line is cut 0.05 block in front of the eye, then widened like the outline of the targeted block
(`targeting.md` § 4), but its direction is given to the shader as the whole way from one end to the other,
limited to ±1 on each axis, in 127ths cut towards zero: a slanted line longer than a block on an axis is not
widened square to its way, and its two ends are not cut along the same direction. A line shorter than 1/127
block on each axis does not show.

Arrow: segment plus four strokes from the tip towards points moved back by
`l = clamp(0.1 × length, 0.1, 1)` and spread by `l`, frame rotated from +X towards the direction.

### 8.1 Entity boxes (`entity_hitboxes`, F3+B)

For each entity rendered this frame (same culling as rendering), **not invisible**, and except
the camera entity in first person. Interpolated position of the frame; the boxes are
offset by (interpolated position − end-of-tick position).
- Collision box: **white** outline `0xFFFFFFFF`, thickness 2.5; white point of size 2 at
  the position (feet).
- If the entity is mounted: **yellow** plate `0xFFFFFF00` at the seat point provided by the
  vehicle, half-width = min(vehicle width, entity width)/2, height 1/16.
- Living entities: **red** plate `0xFFFF0000` at eye height, full width of the
  box, from `eyes − 0.01` to `eyes + 0.01`.
- Ender Dragon: outline of each part `0xFF3FFF00` (head 1×1, neck 3×3, body 5×3, three
  tails 2×2, two wings 4×2), placed as the client places them on each tick from the
  flight history, interpolated between two ticks; never placed (no AI since spawning):
  at the world origin.
- Gaze: **blue** arrow `0xFF0000FF` from the eye (position + eye height) over 2 blocks in
  the interpolated gaze direction (head for living entities, entity rotation otherwise), for
  **all** entities, living or not.
- Box = current box of the entity (`Entity::bounding_box`): dimensions according to pose, babies
  with their own size per type, the size of slimes/magma cubes and phantoms, the pufferfish's
  inflation, the salmon's size, the scale attribute (clamped for happy ghast, shulker,
  dragon), interaction (data 8 and 9), the effect cloud (radius × 2 over 0.5), the small
  or marker armour stand; own boxes of paintings, item frames (map: whole block) and leash
  knots (recomputed position), of the shulker (opening).
- Spectator following an entity: borders around the followed entity, its box omitted in
  first person, the local player's drawn.

### 8.2 Chunk borders (`chunk_borders`, F3+G)

Around the section that contains the camera entity's block; `x0`, `z0` = corner of the chunk;
verticals from the world's `y_min` to `y_max + 1`.
- Corners of the 8 neighbouring chunks (x, z ∈ {−16, 0, 16, 32} relative): **semi-transparent
  red** verticals `0x7FFF0000`, thickness 4.
- Faces of the current chunk: verticals every 2 blocks (2…14) on the 4 faces; colour
  `0xFF009B9B` (dark cyan) if the offset is a multiple of 4, otherwise **yellow** `0xFFFFFF00`;
  thickness 1.
- Horizontals: square outline of the chunk every 2 blocks in y (from `y_min` to `y_max + 1`),
  dark cyan if y is a multiple of 8, otherwise yellow; thickness 1.
- **Blue** major lines `0xFF3F3FFF`, thickness 4: the 4 vertical edges of the chunk, and
  the square outline at each y multiple of 16 starting from `y_min`.
- Cube of the current **section** (16×16×16): blue outline `0xFF3F3FFF` thickness 1, **always
  in the foreground** (no depth test with the world; its own depth is what the effects of a pack read there, `resource-packs.md` § 6.1).

### 8.3 3D crosshair (`3d_crosshair`)

Replaces the 2D crosshair (the 2D one and the attack indicator are not drawn), only in
first person and with the HUD not hidden. Three axes of unit length, placed 1 in front of the camera,
oriented along the **world** axes (rotated by the camera's pitch then yaw),
scale `0.01 × GUI scale`, X and Z inverted. First the three axes in black thickness 4
(outline), then on top with a slight depth bias: X red `0xFFFF0000`, Y green
`0xFF00FF00`, Z light blue `0xFF7F7FFF`, thickness 2.
Hand projection, without fog, sway or shake, whether the hand is shown or not. Both sets of lines test and write the depth,
in that of the hand: a nearer hand hides them, and the effects of a pack read them one block away. The bias of the second
is 1 (constant) and 1 (slope). Drawn with the world only: neither out of a world nor over the panorama of a loading screen.

### 8.4 Visualisations of the F3+F6 screen

- `visualize_collision_boxes`: collision shapes that touch the camera entity's box
  inflated by 6 (whole shape of a block as soon as one of its boxes touches; those of the local player
  depending on its state: scaffolding, powder snow), then boxes of solid entities; white outline
  2.5; list rebuilt every 100 ms.
- `visualize_solid_faces`: blocks (except plain air) within ±6 of the camera's block; for each
  outline box inflated by 0.002, faces of the sturdy sides, solid `0x80FF0000` (order west,
  south, east, north, down, up).
- `visualize_water_levels`: water within ±10 of the player's block; solid shape `0x2600FF00` from
  (x + 0.01, y + 0.01, z + 0.01) to (x + 0.99, y + height, z + 0.99), then the amount as black
  text at the centre of the top (height 1 under water, otherwise amount / 9).
- `visualize_heightmap`: 5 × 5 chunks around the camera, each known heightmap of the
  column (type order): solid plate from x + 0.25 to x + 0.75, height 3/32, placed at the
  first free block + type rank × 3/32; colours per type (generation surface yellow,
  generation ocean floor magenta, surface green 0.7, ocean floor blue 0.5, motion blocking cyan 0.3,
  motion blocking without leaves cyan 0.5).
- `visualize_block_light_levels`, `visualize_sky_light_levels`: within ±10 of the camera's block; at
  each touched section, its sky light section type in red, scale 4.8, at the centre
  ("0" the section has blocks, "1" one of the 26 neighbours has some, "2" otherwise); sky ≠ 15 as
  text at (x + 0.5, y + 0.25, z + 0.5), colour blended from `0xFF0000FF` to `0xFF00FFFF`; block ≠ 0
  at the centre, from `0xFFAA0000` to `0xFFFFFF00` (channel-by-channel blend, truncation).
- `visualize_entity_supporting_blocks`: supporting block of the local player in red, of the other
  entities on the ground (non-invisible, within 16 of the camera entity's box, list rebuilt every
  100 ms) in green, effect block (supporting, or column 0.2 below the feet) in cyan if it differs;
  outline of the block at 40 % widened by 2 × offset on each side (offset 0.02, 0.04 for the effect, plus
  a per-entity bias drawn from the hash of the decimal text of "identifier + 0.132453657"), then its
  collision shape in full colour.
- `visualize_sky_light_sections`: sections within ±10 of the player's (rebuilt every 500 ms);
  volumes "with blocks" (`0x3FFFFF00`) and "light" (with blocks or neighbour: `0x1F3F1F00`):
  merged edges in opaque colour, thickness 3, then solid outer faces.

### 8.6 Tree of the sections (`chunk_section_octree`)

The sections reached by the occlusion walk that hold at least one block (faces to draw or not) are
sorted in a tree of boxes cut in eight, made again every frame (`debug_render/octree.rs`):

- root: view distance V, side of N sections, N = first power of two from 2V + 1; low corner V
  sections before the camera's section in x and z; in y too, unless N reaches the height of the
  world: then the bottom of the world. A box is cut at its middle down to the sections; empty
  boxes do not exist;
- visit: from the camera outwards. For each box, the axis on which the camera's section is the
  farthest from its middle weighs 4, the next 2, the last 1 (equal distances: z first, then y);
  the children come by the sum of the weights of the axes where they are on the side opposite the
  camera;
- a box out of the view hides all it holds; a box wholly in the view makes all it holds "fully
  visible" without another test; a section is only tested for being in view;
- drawing: outline 2.5 of the box shrunk by 0.1 per level below the root; with s = side in
  sections, each colour channel is the fraction of m × (s + 5), times 0.9, plus 0.1, m = 0.3, 0.8
  and 0.5; opacity 0.4 when fully visible, 1 otherwise;
- each section carries its rank in the visit, scale 4.8, green when the camera's section is within
  32 blocks of it and of every box around it, white otherwise.

### 8.7 Chunks of the integrated server (`visualize_chunks_on_server`, `chunk_load_status`)

Host of a singleplayer world only (`rc_sim::debug_chunks`, `debug_render/server_chunks.rs`).

- `visualize_chunks_on_server`: texts over the 25 × 25 chunks around the camera, from a snapshot taken every 3 seconds, at the
  middle of the chunk, always in front, white, scale 2.4, the first line at 0.85 × the camera's
  height and each next one 2 blocks lower: `Client: ` (then `0n/a` if the client does not have the
  chunk); once the server has answered, `Server: null` or `Server: <level>`, then
  `St: §<n><status>§r` (status reached), `Ch: §<n><status>§r` (status of the chunk itself), both
  left out as long as there is none, and `§<n><STATE>§r`. The digit is the rank of the status (0
  `empty` to 9 `full`) or of the state (3 `ENTITY_TICKING`, 2 `BLOCK_TICKING`, 1 `FULL`, 0
  `INACCESSIBLE`), hence its colour.
- `chunk_load_status`: map in the "generation" group, 274 pixels wide: 55 × 55 chunks around the
  player, one cell of 3 pixels per chunk, 2 apart, in the colours of the loading screen
  (black without a status), over a red square of 6 pixels at the player's chunk. Difference: the
  corners of the player's square stay black, our server loads the circle the player is sent where
  the game loads the whole square.
- Levels: 31 within the view distance of a player and for a forced chunk, one more per chunk away
  (pearls, portals and the dragon fight have their own); 31 ticks entities, 32 blocks, 33 is full;
  nothing past 44. Status aimed at: full up to 33, then `initialize_light`, `terrain`, `biomes`, and
  `structure_starts` from 37. Difference: our generator makes a chunk in one go, so a chunk on its
  way shows the status it aims at.

---

## 9. Summary of implementation choices (native client)

| Topic | Vanilla | Proposal |
|---|---|---|
| `Java` fact | JVM version | `Rust: <rustc version>` |
| `Used` / `Allocated` / `Alloc rate` | JVM heap | global allocator counter, physical memory, committed memory of the process, raw allocation rate |
| `detailed_memory` | JVM heap / non-heap | Rust allocator / wgpu GPU memory |
| GPU % | GPU timing query | wgpu timestamp queries, 0 % if unavailable |
| `Multi-draw` | MDI or not | according to our drawing path |
| `Queued` / `Avail Buffers` | compile queue / free buffers | meshing queue / available buffers of our pool |
| Profiler, pie chart, F3+L | internal profiler | our measurement zones, game names (§ 7.7, 7.8); `system.txt`: our real values (no JVM fields) |
| F3+C 10 s | real crash | written report + clean exit |
| Client brand | `vanilla` | consistent with the one sent to the server |

---

## Uncertain points

1. **Order of the tags** (`#…`) of the targets: it follows the registry's tag set, with no
   explicit sort; the vanilla order is not guaranteed. Proposal: order of reception of the
   tags, or alphabetical.
2. **Line thickness** of the boxes and borders: values (1; 2.5; 4) read as screen
   pixels; not verified whether they are scaled with the resolution (the "adapted" width
   `max(2.5; width/1920 × 2.5)` is used by other strokes).
3. (Settled: § 5.2.)
4. `debug.crash.message` and `debug.profiling.start` exist in `.rebindable` variants with the
   key names, but the code uses the plain keys (fixed text "F3 + C", "F3 + L") even
   if the keys were reassigned.
5. SNBT of F3+I on the entity side: "pretty" form (spaces after `:` and `,`) — format detail to
   confirm against the NBT spec before implementing.
6. `Day`: the period (24,000) comes from the data of the `overworld_day` timeline received from the
   server; not verified whether modified servers can alter it.
7. (Settled: § 8.4 to 8.7.)
8. The tick charts (§ 7.3) depend on the server permission for the subscription; on a server
   where one is not an operator, nothing is displayed (expected), not verified on Paper.
