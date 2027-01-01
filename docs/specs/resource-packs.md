# Resource packs

Sources: reading of the official 26.3 client (server pack manager, download
queue, pack repository, selection screen, resource loading screen).
Complements `protocol-supplements.md` § 9 (packets, states, network-side state machine),
`option-menus.md` § 3.13 (drawing of the screen) and `title-screen-servers.md` (`acceptTextures`).

## 1. Source stack

Priority order, from strongest to weakest (the first one that has a path wins):

1. active server packs, the **last one pushed** first (always above the player's list, position
   fixed);
2. the "Selected" list, in its order (top = priority), **`vanilla` included at its position**.
   `vanilla` (the launcher's jar and asset index) is **required** (never removed) and starts at
   the bottom, but it is not fixed: the player can drag a pack below it, and that pack then
   only supplies what the packs above it (`vanilla` included) do not have.

Ids: `vanilla`; optional built-in packs `programmer_art` and `high_contrast` (zips of the
asset index, `minecraft/resourcepacks/<name>.zip`, absent if the index does not have them); packs from the
`resourcepacks` folder: `file/<file name>`; server packs: `server/<8-hex number>/<uuid>`
(never saved).

Merge exceptions (the game merges instead of taking the first one): language files, sounds
(`sounds.json`), fonts, atlases. Rustcraft takes the first file found (known difference, § 7).

## 2. Packs in the `resourcepacks` folder

- `resourcepacks` folder inside the game folder, created if needed. A pack = a **folder** containing
  `pack.mcmeta`, or a **`.zip` file**. Other files ignored.
- In an archive (data packs too), the checksum and the uncompressed size declared for a file are ignored: the
  content is what decompression gives, up to its end mark. Damaged data = absent file.
- `pack.mcmeta`, `pack` object:
  - `description`: text (string or JSON component);
  - supported versions, in order of preference: `min_format` + `max_format` (integer
    `M` or list `[M, m]`; default minimum `M.0`, default maximum `M.*`); otherwise
    `supported_formats` (integer, list `[a, b]` or object `min_inclusive`/`max_inclusive`, in
    major versions); otherwise `pack_format` alone (accepted only up to 64).
  - unreadable meta or no version: pack **ignored** (absent from the lists); only the description
    readable: compatibility "unknown".
- Resource format of 26.3: **97.1**. Compatibility: max < 97.1 → too old;
  97.1 < min → too new; otherwise compatible. An incompatible pack can still be selected after
  confirmation.
- Icon: `pack.png` at the root of the pack, otherwise `textures/misc/unknown_pack.png`.
- Title: file or folder name; `vanilla`: `resourcePack.vanilla.name` and description
  `resourcePack.vanilla.description`.

## 3. Player choice and `options.txt`

- `resourcePacks`: JSON list of the chosen ids, **from bottom to top** (increasing
  priority), non-fixed packs only (so `vanilla` is in it); `incompatibleResourcePacks`:
  those in the list that are incompatible.
- At startup: each id of `resourcePacks` is looked up (a name without a prefix is also
  tried with `file/`); absent → removed; became incompatible without being in
  `incompatibleResourcePacks` → removed; became compatible again → removed from the incompatible list. The required
  `vanilla` pack, if absent from the list, is put back at the very bottom.

## 4. "Resource Packs" screen (options, `options.resourcepack`)

Drawing: `option-menus.md` § 3.13. Title `resourcePack.title`.
- Two lists: "Available" (packs not chosen, alphabetical order of the ids) and
  "Selected" (top = strongest priority).
- Hovering the icon of an entry: veil, then arrows. Available: click on the icon →
  selection (at the top of the selected ones). Incompatible pack: confirmation screen
  `pack.incompatible.confirm.title` / `pack.incompatible.confirm.<old|new|unknown>`, Yes/No.
  Selected: left half → removal (at the top of the available ones; impossible for a required one),
  upper right quarter → move up, lower right quarter → move down (without crossing a fixed pack).
  Keyboard: Enter = select/remove the chosen entry, Shift+↑/↓ = move. Tab order: search,
  available, selected, buttons. A list is entered by its title (by its last entry with Shift+Tab
  or ↑), or by the entry it had when Tab left it; ↑/↓ walk the entries, and leave the list past
  its ends, like ←/→, dropping the choice. White outline when the list has the focus, else gray;
  a pack that changes list by a click leaves the focus to the clicked list.
- Hovering an incompatible pack: name replaced by `pack.incompatible`, description by
  `pack.incompatible.<old|new|unknown>` (gray).
- Search field (hint `gui.packSelection.search`, initial focus): filters both lists
  (id, title or description containing the text, case-insensitive).
- "Open Pack Folder" (`pack.openFolder`, tooltip `pack.folderInfo`): opens the
  `resourcepacks` folder in the file explorer. The folder is watched, with what each of its own folders directly
  holds (a `pack.mcmeta` edited in place): the packs are re-read 20 ticks after the last change,
  keeping the choices. Only the "Available" list shows the new descriptions and compatibilities: a
  pack that stays selected keeps those already on screen (search included), except its icon,
  re-read for every pack. No entry is highlighted any more after a re-read.
- Dropping files onto the window (`pack.dropInfo`): confirmation `pack.dropConfirm`, copy into
  the folder, packs re-read at once. A copy that fails (a file already there) → notification
  `pack.copyFailure` with the folder; the other files are copied all the same.
- Opening: "Selected" shows the packs as last read (launch, reload of the resources, last visit),
  "Available" as read again now.
- Same screen for the data packs of a new world (`world-screens.md` § 2).
- "Done" / Escape: choice confirmed, `options.txt` rewritten; if the list of ids
  changed, resources are reloaded (§ 6).

## 5. Packs imposed by the server

### 5.1 Preference and prompt

Preference of the server list entry (`acceptTextures`: true = Enabled, false =
Disabled, absent = Prompt; direct connection without an entry = Prompt). Session status
set at login: Enabled → allowed, Disabled → declined, Prompt → pending.

Reception of a `resource_pack_push` (`id`, `url`, `fingerprint`, `required`, `prompt`):
1. URL not `http`/`https` or malformed → state **5**, nothing else.
2. Preference ≠ Prompt and (not required or preference ≠ Disabled) → direct add: status declined
   → **1**; otherwise the pack enters the list (and **3** if the status is allowed).
3. Otherwise: confirmation screen on top of the current screen (a second `push` while the prompt
   is open is added to its requests; title, message and required flag follow the last one):
   - title `multiplayer.requiredTexturePrompt.line1` (required) / `multiplayer.texturePrompt.line1`;
   - message `multiplayer.requiredTexturePrompt.line2` yellow bold (required) /
     `multiplayer.texturePrompt.line2`, wrapped by `multiplayer.texturePrompt.serverPrompt`
     (message, server prompt) if the server gives one;
   - buttons: required "Proceed" (`gui.proceed`) / "Disconnect" (`menu.disconnect`);
     otherwise "Yes" / "No".
   - Accept: back to the previous screen, preference ← Enabled, status ← allowed, each pending
     request added (→ **3**). Decline: status ← declined; required → disconnect
     `multiplayer.requiredTexturePrompt.disconnect` (preference unchanged); otherwise preference ←
     Disabled and each request → **1**. The preference is saved in `servers.dat`
     (entry with the same name and address).
4. A pack added with an `id` already present replaces the old one without a message.

**No network request is made before acceptance** (prompt or Enabled preference).

### 5.2 Download

- `downloads/` folder inside the game folder; one subfolder per `id` (UUID with dashes); the
  file is named after its SHA-1 in lowercase hexadecimal; log `downloads/log.json`
  (one JSON line per download: `id`, `url`, `time` ISO 8601, optional `hash`, then
  `file` {`name`, `size`} or `error`).
- Fingerprint taken into account only if it is 40 hexadecimal digits (case ignored).
  With a fingerprint: if `downloads/<id>/<sha1>` exists and has the right fingerprint, it is reused
  without a request (modification date refreshed); otherwise deleted then downloaded, and a different
  fingerprint on arrival = failure. Without a fingerprint: downloaded into a temporary file then renamed with
  its computed SHA-1.
- GET request, redirects followed, headers `X-Minecraft-Username`, `X-Minecraft-UUID` (without
  dashes), `X-Minecraft-Version` (`26.3`), `X-Minecraft-Version-ID` (`26.3`),
  `X-Minecraft-Pack-Format` (`97.1`, major.minor), `User-Agent: Minecraft Java/26.3`.
- Maximum size 262,144,000 bytes (announced or read): beyond that, failure.
- Packs accepted at the same time go out as a batch, one after the other on a background thread.
  A batch accepted meanwhile waits for the end of the previous one. A result only serves the packs
  the batch was started for: a pack pushed again under the same `id` waits for its own.
  System notification per batch (5 s, updated in place): title `download.pack.title` n/N on
  each file (reused ones included), message `download.pack.progress.percent` (bytes × 100 / announced
  size) or `.bytes` ("1.5 KB", one decimal, powers of 1024) on the response then on each
  read; on the last file: `download.pack.failed` (failures/N, no message) if there was a
  failure, otherwise it is hidden. Quirks: the final hiding only affects a notification already
  created (previous frame); a batch finished in the frame where it started (cached packs) therefore leaves it
  its 5 s. An announced size of zero makes the download fail (division by zero in the
  percentage) without changing the displayed message.
- Singleplayer world pack: `resourcepacks/resources.zip` in the world folder (file), loaded on opening like
  an imposed pack (on top of the stack, source "World", no prompt or network response), after the
  copy offered for experimental settings and before the disk space warning; screen
  "Preparing resources…" during loading; failure (unreadable meta, fallback reload):
  confirmation `multiplayer.texturePrompt.failure.line1`/`line2`, "Proceed"
  (open without the pack) or "Cancel" (back to the list). Removed when leaving the world.
- At queue start: the folder is cleaned, only the **20** most recent files
  (modification date) are kept, empty folders deleted.

### 5.3 States and application

Order of the `resource_pack` responses for an accepted pack: **3** (accepted) → **4** (downloaded) →
**0** (loaded). Failures: **2** for the pack whose download fails and **7** for all the
other packs not yet active at that moment; failed reload → **6** for the packs being
activated, **7** for the inactive ones. Terminal responses go out when the pack leaves the
list.

When no accepted download is in progress any more and a pack must enter or leave:
resource reload (§ 6) with the server packs on top of the stack; an
unreadable pack (invalid meta) makes the reload fail. Success → **0** for each loaded pack.

`resource_pack_pop`: removes the pack (or all) then reloads; no response.
End of connection (except transfer): server packs removed (reload if some were
active), status reset to "pending".

In configuration, the vanilla server waits for a terminal response before continuing.

## 6. Resource reload

- Triggered by: change of the player's list (screen), server packs, F3+T.
- Loading screen: red background 0xEF323D (black if `darkMojangStudiosBackground`), logo
  `textures/gui/title/mojangstudios.png` cut into two halves of 120 × 60 (top, bottom) placed side
  by side, centered, height `min(W × 0.75, H) × 0.25`; white progress bar (1 px frame,
  smoothed fill) at `0.8325 × H`, width of the logo. Fades in over 500 ms when a screen
  is open, fades out over 1 s after the end.
- Everything is re-read from the new stack: block models and textures, items, entities,
  interface (sprites, fonts, language), sky, panorama, weather, particles, sounds. World
  sections are re-meshed.
- Reload failure (default font, shader the game refuses: § 6.1): player choices cleared (`resourcePacks` and
  `incompatibleResourcePacks` too), new attempt with only the required packs, then notification
  `resourcePack.load_fail`.

### 6.1 Shaders and screen effects

Read in every namespace, the top pack winning file by file (filters and overlays as usual). The paths come from the
file lists of the packs: a file whose name is no identifier (upper case…) is ignored.

- **Programs**: `shaders/<path>.vsh` (vertex) and `shaders/<path>.fsh` (fragment), identifier `<ns>:<path>`.
- **Includes**: `.glsl` files whose path starts with `shaders/include`. Identifier: the rest of the path, extension kept,
  after removing **one more character, whichever it is**: `shaders/include/fog.glsl` and `shaders/include-fog.glsl`
  are both `fog.glsl`. Two files with the same identifier, or `shaders/include.glsl` (too short), make the
  whole reload fail.
- `#include <ns:name.glsl>` or `#include "ns:name.glsl"`, `minecraft` when the namespace is absent or empty.
  Resolved while compiling: a missing file or a name that is no identifier is an error of that program only, and
  not even that under a false `#if`.
- **Screen effects**: `post_effect/<path>.json`, strict JSON (byte order mark accepted). One wrong field and the
  effect does not exist: log line, nothing else; the one of the pack below does not come back.
  - `targets`: identifier → `width`, `height` (positive, otherwise the size of the screen), `persistent` (false),
    `clear_color` (0; ARGB integer, or four numbers red, green, blue, alpha). The same identifier twice (with and
    without `minecraft:`): refused.
  - `passes`: `vertex_shader`, `fragment_shader` and `output` required; `inputs` and `uniforms` optional.
  - Input: `sampler_name`, `bilinear` (false), and either `target` with `use_depth_buffer` (false), or `location` with
    `width` and `height` (positive). Complete both ways, or neither: refused. The same `sampler_name` twice in a pass:
    refused.
  - `uniforms`: block name → list of `{type, value}`, types `int`, `ivec3`, `float`, `vec2`, `vec3`, `vec4`,
    `matrix4x4` (16 numbers, row after row), with the exact number of elements.
  - Numbers: an integer is cut towards zero, then to its 32 low bits. `null` counts as absent, except as an
    element of a list or of a table.

`rc-pack-shaders` compares the stack with the game's files: a program is *replaced* when its text, or a text it includes at
any depth, is not the game's; an effect, when its file or one of its programs is. A pack that carries the
game's files unchanged replaces nothing.

**Verdict** (`Judge`): the pipelines that use a replaced program, among those that the game compiles while it loads with the
options of the moment (improved transparency, clouds), are compiled by the compiler of the installed game, with its
settings, then linked by its rules. A refused pipeline makes the whole reload fail. The passes of a screen effect are only compiled when the effect is first shown.

- Compiler: the `shaderc` library that the launcher installs with the game. The archive must have the fingerprint of
  the launcher's list; the library is written next to the prepared data and compared with the archive each time. Missing
  or changed: no verdict (`None`), never a download.
- Settings: Vulkan 1.2, no optimization, debug information, bindings given by the compiler; constants
  `RENDERPEARL_DEPTH_IS_ZERO_TO_ONE` and `RENDERPEARL_INSTANCE_INDEX_INCLUDES_BASE_INSTANCE` (and
  `RENDERPEARL_EXPLICIT_DEPTH_INVARIANCE` on the cards of Apple), then those of the pipeline.
- Vertex data → inputs of the vertex program, by name: an input without data, of another base type (normalized = float) or
  with more components than the data is refused; fewer is accepted. The same name several times in a row in the data
  takes the following locations.
- Vertex → fragment, by location: every input needs an output with the same base type, the same number of components and
  the same `flat`. `noperspective` is not compared, nor are the columns of a matrix, which counts for one location; an
  array takes one per element. Structures, 64 bit numbers and a chosen `component` are refused.
- Resources, by name (that of the block, not of its instance), declared is enough: one the pipeline does not have, a
  different kind in the two programs, a uniform block for an image or the reverse, 1D and 3D images, an image alone, a
  sampler alone, a storage buffer or image: refused. Input attachments are not looked at.
- Pushed constants: refused, no pipeline has any. Outputs of the fragment program: never checked.
- A file that includes itself without end fills the memory of the game; here the program is refused (256 levels, 64 MiB
  in all). An expression of several thousand terms overflows the stack of the compiler, in the game as here.

On every load of the resources (startup, reload), a thread compares and judges while the fonts are read and the block
models baked (`pack_shaders.rs`); without `shaders/`, `post_effect/` or a filter in any pack, there is no thread and the
game's archive is not opened. A refusal is a failed load, like a default font that cannot be read: the player's packs go,
the server packs being loaded are told **6**, those in use stay and are told **0** again (§ 5.3). The verdict does not
depend on the video settings: a fault that only improved transparency would show is refused with the option off too.
Without the compiler (or the list of the pipelines, asked to the game once per version), the packs are kept and the
server told **0**: refusing would shut the player out of a server that requires its pack. `RUSTCRAFT_PACK_SHADERS=0`
ignores the shaders and effects of the packs. The replaced shaders are kept with the resources in use; only the screen
effects, the full-screen copies, the terrain, the sky, light and small things of the world, the particles, the rain and the
snow, the entities, the items, the interface, the texts and the panorama (§ 6.3) are drawn with them, with or without
improved transparency.

**Warning** (`pack_shaders/warning.rs`; the game has none). Once the resources are applied, the server has its reply and the
loading screen is gone, a system notification (10 s) says what the shaders of the packs change for the player. Nothing is
sent and nothing waits for it. As it is shown once, it waits until it can be seen: not with the interface hidden, nor
while something is drawn over the notifications (packs screen, prompt of the server, dialog, question on a link, debug
options, end screen, terrain loading), nor during a connection or the preparation of a world, which end under the terrain
loading screen. The most serious case, of the highest pack:

1. compiler of the game not found: repeated at every load, since the player can repair it;
2. some of the shaders are not drawn with: the programs of `shaders/core/` that are not in `warning::DRAWN`, and what
   is told apart below;
3. the terrain is drawn the way of the pack: fewer frames, more memory;
4. another costly family is (interface, text, entities, items...).

Not drawn from their files: the effects and the full-screen copies with a program we cannot translate (they are compiled
while the resources load, to know). An effect the game itself ignores, or gives up the packs for, is not counted.

Nothing for what costs nothing (screen effects, light, sky), nor for shaders the game does not draw with either: left
from another version, or an effect that cannot be read. A pack is spoken of once per case: the fingerprint of its shaders
and effects (neither its name nor its other files) and the case are added to `shader_warnings.txt` in the cache folder,
so that a pack left out in part is spoken of again once its terrain is drawn. The sentence is in French when the language
of the game is a French one, in English otherwise; the packs screen shows it over the name of the pack, whose files are
looked at and judged on another thread the first time the mouse gets there. Nothing there for a pack the game refuses:
choosing it fails the load.

**Drawing** (`Judge::translate`): an accepted pipeline is compiled a second time by the same compiler (Vulkan 1.1, optimized
for speed: every function is merged into `main`), its SPIR-V is changed, then naga reads and checks it before wgpu
writes it for Vulkan or DX12. An `Err` is not a mistake of the pack: we cannot draw with this program.

- Bindings, all in group 0: `2n` for the image or block of rank `n` in the pipeline, `2n + 1` for the sampler of the image,
  then one block of our own with the height of the target.
- A buffer of texels becomes an image 4,096 texels wide (`TEXELS_PER_ROW`): texel `i` is in column `i mod 4096`, row
  `i / 4096`.
- Rows: the first row of an image is its bottom in the game and its top with wgpu. `Orientation::Game` keeps the rows of the
  game (screen effects, light map, atlases): only the position is turned over, and the front faces are clockwise for
  wgpu. `Orientation::Screen` draws into our images, first row on top: the front faces are counterclockwise,
  `gl_FragCoord.y`, the vertical derivatives and the reads of the images named by the caller (those an earlier pass drew)
  are turned over, so that `texelFetch(image, ivec2(gl_FragCoord.xy), 0)` still reads the pixel being drawn.
- Interpolation: that of the fragment program, as on Vulkan. An output of the fragment program with fewer than four components
  is completed with `(0, 0, 1)`; a target without output needs an empty write mask.
- Added in GLSL when a program uses them, for lack of them in naga: `inverse`, `outerProduct`, `modf`, `frexp`, `ldexp`,
  `interpolateAtCentroid`, `interpolateAtSample` (one sample per pixel: the value at the centre).
- Constants a pipeline could change have the value written in the program.
- Known not to be drawn, though the game accepts them: matrices of two rows in a block, arrays of images, `textureSize` of a
  buffer of texels, `textureQueryLod`, 64 bit numbers, `gl_PointCoord` on DX12, `textureGather` or an offset on an image that an
  earlier pass drew.
- The output of the compiler is kept in `pack_shaders`, next to the prepared data, by fingerprint of the texts, of their
  includes and of the constants: 64 MiB, then the oldest files go. A damaged file is made again. naga checks the module
  at each start.

**Screen effects, applied** (`pack_shaders/post_chain.rs`): one whose file or one of whose programs is not the game's is drawn
from its files; the others stay hard-wired (`post_fx.rs`). The order of a frame is in `miscellaneous.md` § 6.2. Everything is made on
the first use of the effect, once per load of the resources.

- Images: the only one of the game that an effect of the frame may name is `minecraft:main`; one that names another (the
  silhouettes of glowing entities, `minecraft:entity_outline`) or that does not exist is ignored until the next load. An image of the effect takes its own size or that
  of the screen, RGBA of 8 bits, and is filled with `clear_color` on every frame; a `persistent` one only when it is made,
  that is when its size changes or when the effect was not asked for on the frame before. Its depth reads 0 everywhere. An
  effect that declares `minecraft:main` itself no longer sees the frame.
- Depth of `minecraft:main` (`use_depth_buffer`): 1 at the near plane (0.05), 0 at the far one and where nothing is drawn.
  As soon as an effect is applied, the game draws the hand and what goes over it (screen overlays, totem, 3D crosshair)
  into a depth of its own, then lays it over the world's wherever it holds something, nearer or not (`integrate_depth`).
  The "always in front" traces of the debug overlays (cube of the current section, texts of the test blocks) go the same way
  just before, at the end of the world.
  Ours: the same, but only if an effect of the frame reads the depth; without one, nothing changes in the images of the
  frame. The depth is copied into an image of floats laid out like the game's, and blends between texels like it where the
  card can.
- File of an input: `textures/effect/<path>.png` of its namespace, at its real size whatever `width` and `height` say; missing: the
  missing texture. Every image is read clamped to its edges, bilinear or not.
- Pass: three vertices without data, back faces left out, no blending, no depth. Only the passes that the frame or a persistent image
  depends on are run, but all of them are compiled.
- Blocks (std140): `SamplerInfo`, size of the output then of each input in the order of the file; `Globals`, 48 bytes: block of the
  camera, strength of the glint, camera to its block (negative), part of the day gone by, size of the screen, menu blur
  radius, RGSS; then those of the file. One resource per name: a block of the file goes over the one of the game, with its
  values, or with those of the game if its list is empty. Declared that way, three more blocks have values of the game:
  `Projection` (texels of the frame from its bottom left corner, near 0.1, far 1000), `Fog` (none: no colour, distances at
  the largest float) and `Lighting` (the lights of the dimension, those of the 3D items under the totem animation). A block
  named like the image of an input (`InSampler`) hides it: a program that reads the image does not compile, one that reads
  the block makes the effect ignored, one that reads neither is drawn. Ignored too: an effect one of whose passes reads any
  other block declared with an empty list, or one with an image too large for the card. The part of the day counts
  the fraction of the current tick, 1 in a frozen world (`/tick freeze`): the hour stands still.
- A program that does not compile: the pass is built with the files of the game alone. If this fails too, the packs are
  given up, once per load: the player's packs are taken away as in a failed load, the resources loaded again behind an opaque screen, and
  the notification has a second line, `resourcePack.runtime_failure`. If only packs of the server or of the world are left,
  the session ends on the title screen with `resourcePack.load_fail` alone.
- Two effects have a moment of their own; their persistent images are kept from one use to the next (new size or reload
  apart), and one that does not compile, or that names an image it is not given, gives up the packs. Asked for by
  `/posteffect`, they are effects of the frame like the others: one that names another image is only ignored, and one
  that leaves the list loses its persistent images:
  - `entity_outline`, once the world is drawn: it may name `minecraft:entity_outline`, the silhouettes, which it has to turn
    into the outlines, and `minecraft:main`, whose depth is the world's alone. The result is laid over the frame (red, green
    and blue only) after the hand and the picture for the icon of the world, before the effects of the frame. Without
    the effect (hidden, unreadable, given up), or if it leaves the silhouettes alone, these are laid as they are.
  - `blur`, behind the menus: only `minecraft:main`, whose depth has just been cleared. Without the effect, no blur.
  - Where a value that does not exist makes the drawing impossible (block without a value, depth of the silhouettes), the
    game crashes; ours draws its own.
- Ours: the frame is turned over into an image laid out like the game's and back after the last pass; a pass that reads the image it
  draws into reads it as it was before the pass. When the game draws an effect and we cannot (program not translated), the
  hard-wired one stands in if there is one, with a line in the log.
- `/posteffect` offers the effects of the stack, those of the game alone without a compiler: they are the ones drawn.

**Full-screen copies, applied** (`pack_shaders/copies.rs`): one whose program is not the game's is drawn with it, three
vertices without data (`screentriangle`); the others stay ours. Built on the first frame that needs them; one that cannot be
stays ours, with a line in the log.

- `blit_screen`: outlines of the glowing entities laid over the frame.
- `blit_depth_bounds`: in improved transparency, bounds of the depths copied before their culling (four numbers a texel: our
  compact form of the bounds is left aside while a pack replaces one of the copies of this option, or something drawn in
  its stages).
- `oit_depth_bounds_cull` and `oit_composite`: the last steps of improved transparency (`oit.md` § 3). The first one also
  reads the projection of the world.
- `integrate_depth`: depth of the hand laid over the world's, only when an effect reads it.

### 6.2 Atlases of two dimensions

The game puts its images side by side on twelve atlases; we keep them in layers and sheets. A shader of a pack reads the
size of the atlas and computes with the texture coordinates, so the atlas it is given has to be that of the game
(`rc_pack_shaders::Atlas`, then `pack_shaders/atlas.rs` on the card). It is made for a family of shaders that reads
it, never otherwise.

- **Images**: every one that the sources of `atlases/<atlas>.json` name, the packs from the lowest to the highest, the last source
  winning; the missing texture (16 × 16) on each atlas. Left out, and so shown as the missing texture: unreadable PNG; image
  that is not a multiple of its frame; palettes missing or of different sizes; `.mcmeta` with one refused value in
  `animation` or `texture` (`gui` too for that atlas), even `null` in place of the section. Numbers are truncated,
  never refused for their decimals.
- **Levels**: only for the blocks, from the option "Mipmap Levels" (0 to 4), lowered to what the image divisible by 2 the fewest
  times allows (width and height of a frame).
- **Margin**: `1 << levels`, times 1, 2 or 4 when the filtering is anisotropic (2x, 4x, 8x), on the four sides of the
  images of every atlas. Room taken: image and margins, rounded up to a multiple of `1 << levels`.
- **Order**: highest first, then widest, then by path and namespace.
- **Place**: the first free zone with enough room, in the order they were made. A zone is cut in three by its first image:
  the image, what is left below, what is left to the right; the corner common to both goes to the right one when
  `max(height, width left)` is at least `max(width, height left)`, otherwise to the one below. Without room, the atlas grows to
  the next power of two: along the side that has to grow if there is only one, otherwise the width as long as it is not larger
  than the height.
- **Failures of the whole load**: an image without room in the largest atlas (the largest power of two that fits both in the
  longest side of an image on the card and in the square root of a quarter of its largest allocation: 16,384 on the usual ones,
  8,192 under 1 GiB per allocation, up to 32,768 with OpenGL; we never go over 16,384);
  a strip whose animation comes down to a single step; a source that makes a name with a forbidden character.
- **Drawing**: the pipelines `animate_sprite_blit` and `animate_sprite_interpolate`, which a pack can change, draw every
  image and its margin on each level (nearest texel, edges repeated). Block `SpriteAnimationInfo`: projection of the
  level, place of the image, margin divided by its width and by its height, level. Six vertices; the share of the next
  image, in thousandths, is in their numbers above the third bit. Still images are drawn once; animated ones when their
  image changes, blended ones at each tick.
- Reduced images: the empty pixels are filled first (`docs/specs/models.md`), except for the images whose path
  starts with `item/`.

Proof: `tools/extractor/atlas_oracle` has the installed game do the same work; its fingerprints of the places, blocks and pixels
of the twelve atlases, under every setting, are those of our tests, along with 3,000 random placements.

### 6.3 Drawings of the frame

Our shaders read data of their own, packed; those of a pack expect the vertices, the blocks and the images of the game. A
pack that replaces a program sends its **family** to a second way of drawing (`pack_shaders/pipelines.rs`, `draws.rs`):
all the pipelines of the family, touched by the pack or not, so that they keep one order. Without such a pack
nothing of it exists. `pipelines::DRAWN` lists the families drawn this way.

- **Failure**: a pipeline that cannot be translated, that the card refuses, or that reads under a name another kind of image
  than the one the game gives (the game draws something undefined) takes its two programs from the game, and so do all the
  pipelines of the family with the same two. If those fail too, the family is drawn our way. The programs of the pack left
  out so are listed for the warning (§ 6.1): those that cannot be translated while the resources load, those that only the
  card refuses when the pipelines are made, before the notification. The packs screen, which judges a pack without a
  card, does not know of the latter.
- **Improved transparency** (`pack_shaders/oit.rs`): the game draws what blends in the world three times, bounds,
  transmittance then accumulation, each time by a pipeline that stands in for the usual one: same vertices, same values,
  same images, and what the stages before have written. Ours records a draw once: it goes to its three stages by itself
  while the option is on.
  - Not gathered, and drawn by its usual pipeline with the solids: the cracks of the opaque blocks and of the models, the texts without
    a background nor transparency, the patterns of the banners, the separate glints, the cracks of a wolf's armour,
    the opaque particles, the leashes, the portals, the cores of the beams, both lines of the outline in high contrast:
    the wide black one, then the coloured one over it, as nothing shows through them. The hand, the screens and the icons
    never go through the stages.
- **Images drawn before the world** (`targets.rs`): the depths of the inside of the boats (`water_mask`, −1 where there is none),
  that the terrain reads and leaves out its water behind (`_check_water_mask`), and, in improved transparency, the clouds,
  drawn once with their own depth then laid at each stage by `blit_clouds`. When the terrain is ours, the depths of the
  boats are laid in the depth that our water tests.
- **Vertices** (`vertices.rs`): the elements of the pipeline, in its order. Colour: 4 unsigned bytes; normal: 3 signed bytes,
  limited to ±1, times 127, cut towards zero, the fourth byte is 0; light and overlay: 2 signed shorts each. A quad gives the
  triangles 0 1 2 and 2 3 0; a line is written twice at each end, 0 1 2 and 3 2 1; a fan starts each triangle with its
  outer corners, `n`, `n + 1`, then 0.
- **Numbers**: programs tell the corners apart with `gl_VertexID` (`gl_VertexIndex`). In a shared buffer, each draw starts at the
  next multiple of the size of its own vertices: its first number is the bytes before it divided by that size, not always
  a multiple of 4.
  - The interface has one such buffer for the frame.
  - The things of the world (entities, items, blocks out of the terrain, particles, texts, leashes, lines, debug displays) have another,
    which is emptied after each batch: the world, the hand, what covers the eyes (fire, water, block, totem), each icon redrawn in
    the sheet of the items, each model shown in a screen. The first draw of a batch starts from 0. In a batch the draws are
    put kind after kind, in an order of the kinds that the game does not fix (it can change from one launch to another).
  - The rest has buffers of its own. Most start from 0, but some draw a part of a buffer: the moon from 4 times its phase,
    the snow from 4 times the number of columns of rain, a side of the world border from 4 times its number (south, west,
    north, east), the coloured lines of the 3D crosshair from 12, a section of the terrain from its place in a buffer that many share.
- **Blocks** (`uniforms.rs`, std140): `Globals` 48 bytes, `Projection` 64, `DynamicTransforms` 156, `Fog` 40, `Lighting` 28,
  `TerrainUniform` 72, `ChunkSection` 16, `CloudInfo` 44, `LightmapInfo` 92, `SkyOccluderInfo` 8. Past the end of what the game gives, a program
  reads zeros here. Without fog, the colour is 0 0 0 0 and the six distances are the largest number.
- **Images**: without smaller levels, the level read stops at 0.25, which still tells an image seen smaller than it is from one
  seen larger.
- **Entities** (`entities.rs`, `entity_render/handover.rs`): bodies, armours, special models (heads, banners, shields,
  tridents, chests in the hand), frames and paintings, shadows, beams, eyes, swirls, the inside of the boats, silhouettes of
  what glows; in the world, the hand, the screens and the icons. The maps and the lightning are drawn our way among them.
  - The programs read `Sampler0` (the image of the piece, at its own size: 64 by 64 for a zombie), `Sampler1` (16 by 16: red with
    an alpha of 178 for the 8 first rows, then white, less and less covering along the row), `Sampler2` (light levels), and
    `GlintSampler` or `DissolveMaskSampler` when they have one. Chests, shulker boxes, banners, shields, pots, paintings, bells,
    conduits and fires are in the atlases of the game, and the coloured trims in images of 512 by 512: `UV0` is a place in these.
    So the glint, which is read with the same `UV0`, is larger on a shield than on a trident, on a trim than on its armour.
  - Order: what does not blend; the patterns, the cracks of an armour and the separate glints on them; the cracks of the
    models being broken; what blends, the
    shadows first, from the farthest entity to the nearest, the faces of a piece too; the translucent items and blocks;
    the water masks.
  - What lies on something else is nearer to the eye by 1/4096 of its distance (armours, heads, the shulker, shadows; not
    the box of the shulker), what hangs on a wall as much further, by the matrix `ModelViewMat`. In a screen the game moves
    them by 1/512 in depth instead; ours stay where they are, which is not seen.
- **Items and blocks out of the terrain** (same files): what is held, worn, dropped, framed or displayed, the blocks that an
  entity or a machine shows, those that fall or that a piston moves, the icons. The entities may be drawn by the pack without
  them, and the other way round.
  - An image is looked for in the atlas of the items, then in that of the blocks, whose missing texture stands in for the rest.
  - A block shown by an entity (minecart, enderman, display, TNT) is an item for the programs. Only the falling and pushed ones have the
    programs `block`: atlas of the blocks with its smaller levels, light at each corner, whole translucent as soon as one face
    is, otherwise each face with or without holes by its image.
  - Icons: each one is redrawn in the sheet of the items by itself, in the format of the frame, cut at the edges of its cell. The game does not cut a model
    whose definition says `oversized_in_gui`, which it draws apart (none of its own does): ours is cut like the others. Projection
    without perspective over the whole sheet, 2,000 deep; lights of the flat items or of the blocks; full light, read
    in a white image and not in that of the world, like the models of the screens; no fog. `gl_FragCoord` counts from the
    bottom of the sheet, `ScreenSize` stays that of the frame. An icon that neither shines nor has an animated image
    stays as it was drawn the first time, even if the program follows `GameTime`.
- **Terrain** (`terrain.rs`): the programs have no vertices of their own, they find each face in a buffer (`TerrainVertexBuffer`)
  by the number of the vertex.
  - A face, 32 bytes: place of its block from the lowest corner of the section, with what moves a plant aside, to the nearest
    fifteenth of a block (7, and 15 for each block, on a byte per axis); tint; then for each corner what the tint is multiplied by
    (shade and occlusion together, a byte) and its light (two bytes); rank of its shape.
  - A shape, 128 bytes, shared by the faces that have the same: for each corner, its place from the block and in the atlas of
    the blocks.
  - The fluids and the blocks whose faces we send whole carry a colour per corner: the tint is that of the brightest corner.
  - The mesh of a column is written out so on the thread that made it, its shapes then its faces, and goes in buffers that
    the columns share; the translucent faces have 24 more bytes each, of indices. Ours are not made then.
  - A draw per section and layer, all sent at once (`_multi_draw`). The only vertex buffer gives, for each one, the block where the
    section starts, the share of its fade gone by, and where its faces and its shapes are, counted by 16 bytes. The game has
    other pipelines for the cards that cannot send them at once, for its improved fog, for the clouds and for the
    wireframe: never drawn with here.
  - The game numbers the translucent faces from the first one of their section, ours from the first one of their column: only a program
    that reads the number of the vertices for something else can tell.
  - Corners of a face: down from the south-west, up from the north-west, north from the top east, south and west from the top at
    the lowest coordinate, east from the top south; then around. The water has a second face the other way round.
  - Water and glass: indices by section, from the farthest face to the nearest, sorted again when the camera moves; the
    sections from the farthest to the nearest. A flat lake is sorted too, which ours never is: a program may raise waves on it. What hides goes from the nearest section to the farthest, buffer by buffer.
  - When the images move in the atlas, or the pack is changed, every column is written out again.
- **Interface** (`gui/game_faces.rs`): one face of four corners per shape, recorded instead of ours.
  - Corners: from the bottom right one, then up, for a plain rectangle and the sky of the End; from the top left one, then down,
    for a gradient or an image. Colours of 8 bits, rounded down when they are computed (vignette, overlays of the camera).
  - Consecutive faces with the same pipeline, image and scissor make one draw. Our clipping becomes the scissor: position and
    **size** each rounded down to whole pixels. A face wholly outside it is not drawn.
  - The sprites are on the atlases `gui`, `map_decorations` and `banner_patterns`; every other image is one of its own, that
    repeats past its edges unless its `.mcmeta` says `clamp`. A repeated background is thus a single face, whose coordinates go
    past 1; only the background of a tab of the advancements has a face per tile.
  - A sprite with borders or tiles: the four corners with the top and bottom edges, row by row, then the left edge, the middle and the
    right edge, tiles column after column. A part of it is the whole sprite behind a scissor.
  - Items are images that the game has drawn itself: their first row is at the bottom, so their coordinates are turned over.
  - Panorama: a cube of six faces, its veil being the first shape of the interface.
  - Drawn aside in an image of their place times the interface scale, one image for each, then shown as one face of
    `gui_textured_premultiplied_alpha` with its first row at the bottom: the models in the screens, the banner of the loom
    and the pie chart of the debug screen. The edges of the image cut them, without packs too. The slices of the pie chart
    are fans (`debug_primitive_triangle_fan`) and quads (`debug_primitive_quads`) of the program `position_color`.
- **Texts** (`text.rs`, `gui/game_text.rs`; program `text`): one face of four corners per glyph, line, background or object, with
  the depths and the pages of `text.md` § 6. The text of the interface and that of the world are two families: a pack that only
  replaces `gui` leaves both to us, one that replaces `text` leaves us the shapes.
  - `Sampler0` is a page of 256 by 256, or the image of an object; `Sampler2`, in the world, the light levels. Colours of 8 bits: a
    pack that recognizes one finds it exactly.
  - On the screen a text is cut as a whole: the game records it, all its glyphs, or nothing of it when its scissor hides it.
  - In the world, by batch: the texts without a background nor transparency; the names; the other translucent ones; those seen
    through the walls, strictly in their order (`text.md` § 6: a draw per change of page or image); the traces of the debug screen, then those on top; the text of the map in the hand comes with the hand.
- What the fog hides of the terrain is drawn all the same as soon as a family of the world is drawn this way
  (`visibility.md`): its programs may leave the fog out.
- **Sky and light** (`sky.rs`): the light levels are drawn once a tick, into the image that everything reads, ours too. What
  hides the bottom of the sky (`sky_occluder`, in the dimensions that ask for it by `visual/has_sky_occluder`) covers the screen,
  in the colour of the fog, between two angles over the horizon: −1 and −8 degrees, 40 and 20 in water, 15 and 10
  under the world.
- **Small things of the world** (`fx.rs`):
  - Clouds: `clouds` or `clouds_flat`, four numbers a face and no vertex. `CloudFaces`, a buffer of signed bytes in the game, is
    an image 4096 wide: per face, half of its cell in x, half in z, then a byte: direction (bits 0 to 2: down, up, north, south, west,
    east), seen from inside (4), colour of the top (5), what the halves leave of z (6) and of x (7). Made again when the
    camera changes cell or side.
  - Border: a side per draw, with the scrolling in the matrix of the texture and the place of the wall in the offset.
  - Lines: the outline (`lines_translucent`, or `lines_solid` then `lines_solid_with_depth_bias` in high contrast) gives a
    true direction, a fishing line too, away from the other end at its last two vertices; the debug displays give the whole way
    from one end to the other (`debug-f3.md` § 8), under `lines_solid`, or `lines_translucent_no_depth_write`. Everything that the game
    draws "nearer" has 1 − 1/4096 in its model view.
  - 3D crosshair: three axes of length 1 from the origin; the place, the turn and the size are in the model view.
  - Leashes: a strip of 100 vertices and a draw per rope. Beams: per image, the cores then the halos. Cracks: a draw per stage, from
    the file of the stage and not from the atlas, at three moments (`interactions.md` § 2.2). Beams, cracks, lightning and
    faces of the debug displays go from the farthest to the nearest; the rays of a dying dragon, the leashes, the portals and the lines keep their order.
  - Particles: `particles_opaque` with the solids, then `particles_translucent`; in each, a draw per atlas (`blocks`, `items`,
    `particles`), in the order they were born. The image of a block or of an item is looked for in `items`, then in `blocks`.
    Four corners per face (`particles.md` § 2.4), a shriek and a vibration being two faces; `UV0` is a place in the atlas, whose
    level 0 alone is read; colours of 8 bits, rounded down.
  - Rain and snow: `particles_weather`, from the files `environment/rain` and `environment/snow`, a draw each: per column, left and right at
    the top, right and left at the bottom; the scrolling is in `UV0`, the opacity in the colour (`weather-border.md` § 1.7).
    The column where the camera is has four vertices that show nothing in the game, and none here.

## 7. Known differences in Rustcraft

- Improved fog (an option of the game, on by default) does not exist here: the shaders of packs are judged and drawn like in the
  game with that option off.
- The game also has the modules of a pack checked by its validator of SPIR-V when it makes them, which we cannot: a module
  that only this check refuses is accepted here.
- No merging between packs (languages, `sounds.json`, fonts, atlases): the first file found
  wins.
- A pack placed below `vanilla` in the selected list is not stacked (the jar stays the last
  source).
- Reload: the rendering engine is recreated on the same window (all GPU resources
  re-sent); skins are requested again from the disk cache, placed player heads come back on
  their next update.
- An unreadable server pack meta is no reload failure (loading falls back to default values).
- "Always in front" traces of the debug overlays: written straight into the depth of the world that effects read, without the
  `integrate_depth` of a pack that replaces it. When no effect of the frame is applied, the game empties the depth of the world
  before drawing them, and an `entity_outline` of a pack that reads it then finds nothing but them; ours finds the world too.
- The same traces, drawn by the shaders of a pack, are put at the nearest depth, one over the other in their order: the game
  tests them among themselves on an empty depth. An effect that reads the depth finds that value.
- The size of a point (`gl_PointSize`, points of the debug displays) is one pixel on DX12, which has none.
- The chart of the light levels (F3+4) shows ours, even when a pack draws them.
- With "show invisible blocks" of structure blocks, the cubes stay ours beyond 32768 of them, whatever the packs.
- The terrain of a pack takes more memory than in the game: ours writes out whole columns, caves included, where the game only
  meshes the sections that can be seen. A block that changes sends its whole column again.
- Our own terrain draws the images of 16 by 16 of the blocks enlarged to 32, the size of the largest ones: the edges of their
  texels, seen at a slant, are up to 16 levels of 255 away from the game's, and from those of a pack that changes nothing.
- An effect of a pack that asks to blend between the texels of a depth reads the nearest one on the rare cards that cannot
  blend floats of 32 bits.
- The flag shown in the loom is a flat drawing of ours, in an image that the program of the pack shows (§ 6.3), but it does not go
  through `entity`; the slices of the pie chart of the debug screen (F3+1) go through `position_color` only when the pack also
  replaces a program of the interface. The notification says so (partly ignored, § 6.1).
- Within one layer the game sorts the faces of the interface by scissor, pipeline and image; ours keep the order in which they
  are asked for. They do not overlap: only a program that reads the number of the vertices can tell.
- A sprite in a text is an image of its own, 64 by 64, when its atlas is not one of the interface: only a program that reads the size
  of the image or its coordinates can tell.
- The face of a player shown in the interface is an image of 8 by 8 of ours, hat included. The game shows two parts of the whole skin
  (64 by 64), the head then the hat: only a program that reads the size of the image or its coordinates can tell.
- The game reads the image of the portal to the Nether (background of a loading screen, what the camera shows inside a portal) from
  the atlas of the blocks. Ours is an image of its own, that repeats, written again on the clock of the blocks as the `.mcmeta`
  of the texture says (steps, durations, fades): only a program that reads the size of the image or its coordinates can tell.
- Bench: `crates/rc-client/examples/pack_mock.rs` (fake server that pushes packs in
  configuration), demonstrations `RUSTCRAFT_RELOADTEST`, `RUSTCRAFT_PACKPROMPT`,
  `RUSTCRAFT_PACKSCREEN`.
