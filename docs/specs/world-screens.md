# World screens (singleplayer)

Expected behaviour of the 26.3 client, described in our own words. Code: `apps/client/src/world_list.rs`,
`create_world.rs`, `edit_world.rs`; disk: `crates/rc-sim/src/storage.rs`.

## 1. List ("Select World")

- Header of 49: title at y = 8, search 200 × 20 at y = 21 (initial focus, gray italic hint text). Footer of 60:
  grid of 4 columns of 71, spacing 8 × 4: "Play" and "Create" (150 each) at the top,
  "Edit", "Delete", "Re-Create", "Back" at the bottom.
- Worlds = folders of `saves` containing `level.dat` or, failing that, `level.dat_old` (then shown
  unreadable, so that it can be recovered). Sort: last played (`LastPlayed`)
  descending, then folder name. Filter: name or folder contains the search (case ignored).
  No world: creation opens directly ("Cancel" goes back to the title).
- Row of 36 by 270: icon 32 (`icon.png` 64 × 64, otherwise the unknown server icon), then at
  x + 35: name (white), "folder (short local date)" gray, gray info line: mode (hardcore
  in pure red), ", Cheats", ", Experimental" (yellow), ", Version: X" (red if more
  recent, italic if its files are to be moved). Texts that are too long are cut, tooltip with the
  whole text.
- What `level.dat` says is converted to this version first, whatever its own: difficulty and hardcore
  of an old world are its own. Missing fields: `LastPlayed` 0, `GameType` 0 (an unknown one too),
  `allowCommands` on in creative, no `Version` → unknown version; `Version` without `Name` or `Id` →
  those of this version. `version` is 19133; 19132 (before 1.2) → red line `selectWorld.conversion`,
  only "Delete" left; anything else, or nothing → unreadable world.
- Two versions decide: `DataVersion` says whether the files are to be moved ("Upgrade and Play",
  "Edit" and "Re-Create" inactive), `Version.Id` whether a backup is offered first, and which one.
- Hover: gray veil on the icon and pictogram (play; error; error + play marked for a
  more recent version; error + play marked for an unreadable world; play marked for files to move).
  Click on the icon or double click: play. Icon tooltips: locked, conversion, incompatible, more
  recent version.
- Locked world (other process): "Play", "Edit", "Re-Create" inactive. Unreadable
  world (`level.dat`): "Recover" button → recovery screen (state of `level.dat` and
  `level.dat_old`, "Try to restore" if only the old one is readable: zip copy then
  restore, then "Proceed" / "Back").
- More recent version: screen "backup then play / play without backup / cancel".
- Every question ("yes" / "no", links, recovered world, packs) is laid out like the game's: 8 between
  the title, the message and the buttons, these 16 lower still, the whole centred.
- As soon as "Play" is clicked, before any reading of the world (recovery, offered backup, pack): the
  lock is taken; world open elsewhere or folder unreadable → notification `selectWorld.access_failure`
  with the folder name, and the title screen; a disallowed symbolic link in the folder → symlink
  warning, "Back" (and Escape) to the title screen, nothing loaded.
- Then `level.dat` is read again, for a quick launch and after a recovery too: unreadable → recovery;
  other series → alert `selectWorld.incompatible.*` (red title); files to move or more recent version
  → backup offered (`selectWorld.backupQuestion.*`, red for the more recent one only).
- Then the files of an old world are moved (`rc_sim::world_upgrade`), its lock held until the answer
  to the last question. Progress screen, `y` from h/2 − 50: title (white), then in 0xa0a0a0
  "Scanning…" at +12 until something is counted; after that a bar of 200 × 2 at +12 (file rules begun),
  operations done at +19, their total at +31, rule number at +43, kind of work at +77, a bar at +89 and
  its percentage, rounded down, at +96. "Cancel" (200 wide, h/2 + 100) becomes inactive once pressed,
  and the screen stays until the upgrade has stopped; Escape does nothing. Closing the window cancels
  and waits.
- After the upgrade: `upgradeWorld.done` / `upgradeWorld.joinNow`, "Yes" goes on with the opening, "No"
  and Escape give the list back. Otherwise: canceled ("OK"), symbolic link, new world left beside the
  old one (its folder named in 0x808080): alerts; name already taken, or any other failure:
  `upgradeWorld.aborted.*` with "Back" and "Report a Bug".
- Data packs of the world that stop the loading (`rc_sim::packs::check_world`: a file of a registry
  that is not readable JSON or not an object, a registry left empty) → `datapackFailure.title`, "Safe
  Mode" / "Back" (y = h/6 + 96, 150 wide), without an answer to Escape. Safe mode opens the world with
  `vanilla` and the feature packs its features need, and saves that choice, nothing disabled (quirk:
  the packs of the folder turn themselves on again at the next opening); failing too →
  `datapackFailure.safeMode.failed.*`, "Back".
- Then, in the game's order (`rc_sim::packs::backup_question`, `world_list.rs` `open_step`):
  old customized world or experimental settings (non-vanilla dimension, one of the three
  dimensions of the game missing from the settings and from an enabled world pack, registry entry of a
  pack from the enabled `datapacks` folder; read on a thread under "Loading resources") →
  same backup screen (uncolored question); world pack
  `resourcepacks/resources.zip` (`resource-packs.md` § 5.2); less than 64 MiB free on the volume →
  "Low Disk Space" (red title, "Proceed" / "Back"). An abort removes the world
  pack and goes back to the list (to the title screen for a quick launch).
- Reading of the list, like the game: in the background (one task per world on the shared pool),
  the list showing a single "Loading worlds" row (`selectWorld.loading_list`, gray dots below)
  until the first reading arrives; worlds shown at the first frame after it, sorted by last played
  then by folder name compared in UTF-16 units. Listed: folders with `level.dat` or, failing that,
  `level.dat_old` (unreadable entry, dated by the file). `level.dat` read without `Data.Player`
  and `Data.WorldGenSettings` (skipped, never decoded). Read again in the background on each
  return the game reads again (edit, deletion and its cancel, creation, opening abandoned), the
  current list staying shown until then, selection kept by folder; not read again back from a
  notice (symbolic link) or the re-creation alert.
- List re-read empty (last world deleted): creation opens in its place; cancelling it goes back to
  the title screen.
- Alerts (re-creation impossible, recovery failed): a "Back" button (title at 70, message at
  90); Escape goes back to the title screen (quirk of the game).
- "Delete": confirmation, then deletion (lock taken; failure → notification).

## 2. Creation (tabs Game / World / More)

- Tab bar of 24 (width min(400, w) − 28, three equal parts), footer of 33 with "Create"
  and "Cancel" at h − 27, footer separator. Content placed at one sixth of the free height.
- Game: name (208, label above, tooltip "Will be saved in: folder"), mode
  (Survival, Hardcore, Creative), difficulty (forced to Hard and inactive in hardcore), cheats
  (default: enabled in creative; disabled in hardcore).
- World: type (Default, Superflat, Large Biomes, Amplified, Single Biome, and Debug Mode while Alt
  is held; tooltip for Amplified), "Customize" (flat and single biome), seed (308, hint "leave empty…"),
  "Structures" and "Bonus Chest" (inactive in hardcore) as switches of 44.
- The world types, the flat presets and the biomes are those of the chosen packs, read again at each
  loading. Types offered: the tag `normal`, or `extended` while Alt is held; an empty `normal` gives
  every type, an empty `extended` the ordinary list. Name of a type: `generator.<namespace>.<path>`.
  After a loading the chosen type stays if it still exists (even when no list offers it any more),
  otherwise the first of the ordinary list replaces it. Quirk of the game: the dimensions settled for
  a flat or single biome world survive as they are, even under the name of that first type. The
  packs are refused when a world type, or the dimensions already settled, name an element they
  do not have.
- More: game rules (same screen as the in-game version, game defaults), experiments (three
  feature packs), data packs.
- Data packs: the screen of the resource packs (`resource-packs.md` § 4) on the temporary folder of
  the creation, title `dataPack.title`. Titles: raw id of the feature packs, folder name of the
  others; description followed by the source (`pack.nameAndSource`). Compatibility against the data
  format. "Default" can be removed and moved; chosen again, it goes to the bottom. The world stores
  the list from the lowest to the highest priority, i.e. the screen's order reversed.
- "Done" (data packs or experiments): same list → nothing. Otherwise, from the data pack screen only,
  a chosen pack asking for non-vanilla features (`features.enabled` of any pack) → warning, whose
  "Back" and Escape open the screen again on the packs kept so far. Then the packs are loaded in the
  background under `dataPack.validation.working`; failure → `dataPack.validation.failed`, "Go Back"
  (packs kept so far) or "Reset to Default" (`vanilla` alone, Escape too), both opening the screen
  again. The features of the world are those of the packs kept.
- That load reads the folder again: a pack gone since is no longer chosen, one added since and not yet
  listed is. No pack left (even `vanilla` removed; "Done" stays active) → `vanilla` alone, without a
  question; a list that is not empty but lacks `vanilla` fails.
- Temporary folder that cannot be made → notification `pack.copyFailure`, creation left.
- Folder: name sanitized (forbidden characters and `.`, `/`, `"` → `_`, reserved Windows names
  surrounded by `_`), free "(n)" suffix. Empty name → folder "New World", the world's name staying
  empty. Blanks cut at both ends: U+0020 and below only.
- Seed: blanks cut the same way, decimal digits of any script.
- "Create": screen "Preparing to create the world…", generation in a background task
  (`rc_sim::newworld::create_world`, then packs and features in `level.dat`), then opening. Asked
  first (`selectWorld.warning.experimental.*`) when a chosen pack brings registry entries or changes
  one of the three dimensions, and for a re-creation with non-vanilla features. Folder of the world
  that cannot be made, or packs that cannot be copied → notification `pack.copyFailure` with the
  folder name, creation left.
- Copy of the packs: a linked folder arrives empty, a linked file as its content.
- Re-create: name (even empty: only a new world starts with the default one), mode, difficulty,
  cheats, seed, structures, chest, rules and packs carried over;
  type deduced from the generator like the game: flat → "Superflat" (layers kept), debug → debug,
  any noise generator → "Default" reset (quirk: an amplified, large biomes or single biome world
  is re-created as a normal world); when the packs no longer have that type, "Custom", which keeps
  the dimensions and cannot be changed. Generation settings that cannot be read refuse the re-creation
  with the "cannot re-create" alert, like the game: file missing, no seed, no Overworld, or any
  dimension without its type, with an unknown generator (a mod's), a generator without its settings,
  or a noise generator whose biome source is missing, has no type or an unknown one (only `fixed`,
  `multi_noise`, `checkerboard` and `the_end` exist: no pack can add any). Packs chosen like the
  opening of the world would (new ones of its folder turned on, those needing other features left
  out). Their copy failing → notification `pack.copyFailure` with the original folder, creation shown
  without them. Old "customized" world → `selectWorld.recreate.customized.*` first; "Cancel" goes back
  to the list.
- Single biome: typing in the search outlines no row any more; the chosen biome stays the one "Done"
  gives. Flat presets: the arrows only outline, a click, Enter or Space takes the settings.
- Changing the type resets the setting of the chosen type to its default (flat layers, single biome
  "Plains"): a customized setting is lost when cycling through the types.
- Enter creates the world when no component uses it (name field focus included).

## 3. Editing

Centered column of 200 (height 234, spacing 5), title at y = 15: name (Enter = save),
"Reset Icon" (deletes `icon.png`), world folder, "Make Backup"
(zip `backups/YYYY-MM-DD_HH-MM-SS_<folder>.zip`, entries `<folder>/…`, without `session.lock`,
dated with the local time of the copy like the game's entries,
notification "Saved: … / Size: n MB" rounded up to the next MiB), backups
folder, "Optimize World" (offered backup, "erase cache" checkbox, progress
screen: count, converted, skipped, bar per dimension, percentage). The world is
locked while editing.

## 4. Exit and autosave

- "Save and Quit": "Saving world…" on top of everything until the end of the
  write and the lock released, then the title screen.
- Indicator: "Saving world…" at the bottom right (5 from the edge), opacity smoothed by 0.2 per
  tick towards 1 during an integrated server save, 0 otherwise (`showAutosaveIndicator`).

## 5. Local network

The "Open to LAN" button of the world options is present but inactive: the integrated server
cannot yet open itself to the network (reason in the tooltip).

## 6. Known differences

- Worlds older than our conversion (`datafix.md`): "Upgrade and Play" inactive with one more tooltip
  line; reached without the list, the upgrade is refused by an alert in our own words, and the world
  stays as it was.
- World from before 1.2 opened by a quick launch: alert `selectWorld.conversion` (the game goes on, and
  finds no chunk in it).
- Upgrade stopped by a bug: the screen of the aborted upgrade (the game stops on a crash report).
- Folder that lost its `level.dat` in the middle of an upgrade: no world is created in it, and the demo
  world names the folder its upgraded world is in (the game makes a new, empty world there).
- Flat world lists: a layer block whose item has another name than the block shows no icon (no
  block-to-item table in our data; the layers of the game's presets all have one).
- Lists of worlds, servers, layers, presets and biomes: neither Tab nor the arrows of the other
  components enter them, and the arrows stop at the first and last rows (the game drops the outline
  there, which greys out the buttons that need a row, and moves on to the next component).
- World types of a data pack: an element written in place of its name (noise settings, dimension
  type) is not looked into when the packs are loaded.
- Loading of the data packs before they are kept or a world opened: unreadable files and emptied
  registries are refused like in the game, wrong values inside a readable file and references to
  missing elements are not (the entry is left out, or logged).
- JSON of a data pack: decoded like the game (invalid UTF-8 replaced, one byte order mark skipped); a
  file the game reads with more than 127 nested levels, an escaped half character or a number too
  large for a double does not stop the load, but its entry is left out.
- A failed creation removes the folder it had begun (the game leaves it).
