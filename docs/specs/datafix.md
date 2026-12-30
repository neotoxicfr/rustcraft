# Conversion of older saved data (`rc-datafix`)

Every file the game saves carries the data version it was written with (`DataVersion`; the
options file keeps it as a `version:` line). When the game reads a file of an older version, it
first brings it to its own version, then reads it as current data. Rustcraft does the same with the
`rc-datafix` crate, which knows nothing of the server: it works on the NBT tree.

## Versions

- Current data version: 5141 (26.4.1), which is where the rules written here stop. While the rules lag
  behind the game (between two updates of this crate), the game data of an older file are refused
  (`rc_datafix::converts`) rather than read half converted and saved over.
- A file without `DataVersion` takes the default of its reader: -1 for a chunk, an entity chunk,
  a player and `level.dat`; 1945 for a points of interest chunk; 1343 for the hotbars, statistics,
  advancements and the world's saved data; 500 for a structure template; 0 for the options; 4649
  for the debug screen profile. Any integer width is read, cut to 32 bits.
- Data of a newer version is read as it is (the world list offers a backup first).
- Every older version is converted, back to the first one of this format of worlds (1.2.1, which wrote
  no version). Data from before 1.13 need tables of the installed game: see "Without the tables" below.

## World list and file moves

The game moved world files around in its versions 4772, 4773 and 4899. A world whose `level.dat` is
older than the last move (`requires_file_fixing`: data version below 4899, every version before the
first move counting as 0) shows "Upgrade and Play", offers a backup and shows its version in
italics; any newer world shows "Play" and has its data converted as it opens, with editing and
re-creation available. The upgrade (`crates/rc-sim/src/world_upgrade`: the eight file rules, the new
world prepared apart then swapped in) runs behind the screens of `world-screens.md` § 1. A world
opened without them is upgraded by the server before anything else of it is read, without a question,
its progress in the log (at the first operation, then at most once a second).

The first file rule reads the structure lists of before 1.13 (`Monument.dat`, `Temple.dat`...) that the
`data` folder may still hold, in a newer world too, and copies them into the chunks. A saved data file
without a version counts there as older than any (-1), not as 1343.

An upgrade cut in the middle of the swap can leave the world's folder without `level.dat` and the
upgraded world beside it, in `<world> upgraded`. Then nothing is created or opened in the first one
(our rule: the game would make an empty world there): the player is told of the second.

## The chain

A rule changes one kind of data from one version (with a step number for some versions: `4996.1`).
The chain lists the rules in the game's order: by version, then step, then the order the game gives
them within a step. Converting a file applies, one after the other, every rule newer than the file's
version, then writes `DataVersion` = 5141. Each rule is applied everywhere its kind of data lies in
the file, innermost first (a rule on item stacks reaches the stacks in a shulker box item in a chest
minecart ridden by a zombie in a chunk): when a rule sees a value, those it holds are converted
already, and what it creates or moves is not visited again by the same rule.

Each rule goes over the whole file before the next one starts, but for a few neighbours that the
game runs in one pass, value by value (4291 and 4292, for example). What the first of them uncovers
is then not visited by the others.

A rule can fail where the game's does: the conversion of the whole file stops and the file stays as
it was (`Outcome::Failed`).

The registry has 416 rules up to 4899 and 23 above. Of the first, 335 change data in a world and are
all written, in one file per range of versions and subject (`src/ranges`); 63 only add identifiers,
which is the map's business; 18 concern the client's options and are not written, since nothing
imports the official client's options file. The rules give the game's results on the reference
conversions, and a whole world of every range of versions becomes what the game makes of it
(`crates/rc-sim/tests/oracle`).

The rules from before 1.13 need three tables taken out of the player's installed game (old block
states, old items by damage value, item numbers: `src/tables.rs`,
`tools/extractor/datafix_tables`), the first time a file needs them: about 3 s, once per version of the
game (`rc_data::datafix_tables`). Without them, data of version 1451 or older is left as it is (`Outcome::TooOld`).

Rules above 4899, all written: 4996 pot decorations (list of four item ids to four sides, missing
or non-text entry a brick, an empty id keeps the list), 4996.1 decorated pot sherds (same; a pot
without sherds gets four bricks), 5001 debug profile entry renamed, 5002 signs and hanging signs allow operator
features, 5006 block state fields `Name` / `Properties` renamed `id` / `properties`, 5007 swing
animation split into attack and interact animations (among the components of a stack, those it
removes and those its tooltip hides), 5008 explorer maps become their own items
(their old name key dropped) and the map colour component goes, 5009 blending heights as floats
(non-numbers and the largest double become the largest float), 5012 explorer map items renamed,
5013 the old terrain steps merged (carvers to terrain, noise and surface back to biomes, with the
blocks, heights and blending of a chunk stopped in between dropped), 5014 the inline block
transformer component goes, 5016 an empty map named with the old buried treasure key takes the new
item key, 5116 the biomes of a chunk's sections renamed `noise_biomes` (`biomes` now holds one per block),
its `Status` and `below_zero_retrogen` renamed `status` and `retrogen`, and any chunk past the step that
gives each block its biome sent back before it: `retrogen.statuses_to_rerun` lists what runs again on the
way to `target_status`, its old status, 5122 terrain blending data (removed, then recreated in the
overworld: sections -4 to 20 past the biome step, 0 to 16 for an under-zero regeneration towards such a
step), 5123 flowing water and lava named like the still ones where a chunk names a fluid, 5125 the default
sounds of what is worn or eaten written out (none means silence from now on), 5138 the height maps of
finished chunks dropped. 5117 and 5121 concern the client's options and are not written.

## The map of nested data

For each kind (chunk, entity, block entity, item stack, data components, text, villager trade,
particle, spawner, scoreboard objective and team, world generation settings, identifiers...), the
map says which fields hold which other kind, with the fields an entity or block entity gets from its
identifier. It changes with the versions, and a rule reads its input with the map the data has at
that moment: a rule that changes the layout of a kind reads it with the map in force just before its
own step, a rule that only edits values with the map of its own step (what the step adds is visited).
`src/tests/maps.rs` compares the map with the game's at every step. Differences above 4899: 4996
(pot decorations as four item stacks; `can_break` and `can_place_on` back to the layout with a
`predicates` list: the game's own map of the components starts again from an older one there),
4996.1 (the pot's sherds), 4997, 5000 and 5121 (new entities), 5116 (`noise_biomes`), 5123 (the fluids of a
chunk's ticks).

## Reading as the game reads

Before any rule, the data is read with the map of its own version, as the game's conversion does:

- typed identifiers (item, block, entity, biome, recipe, game event names, an entity's or block
  entity's `id`, typed keys of statistics, dimension names) get the `minecraft:` namespace when they
  have none, whatever their characters; block states inside are left as written;
- an item stack written as a bare identifier becomes `{id, count: 1}`;
- a scoreboard criterion `type:id` (any text with a `:`) is unpacked, its id visited, then packed
  again with the canonical dots;
- an optional field whose value does not read as its kind is left out of the whole conversion,
  kept as it is. For example, one entity of unknown identifier in a chunk's `entities` list leaves
  that entire list unconverted (the other entities included), the rest of the chunk converting; a
  block entity of unknown identifier is kept as it is, the others converted. Lists need every
  element to read, required fields must be present, choices need a known key, and named fields need
  a compound, even when every one of them is optional;
- a value with several forms (one block predicate or a list of them, a book page as a compound or
  as a text) takes the first form it reads as: a list never passes for a compound without fields.

What did not read stays so for the whole conversion, even when a later version would know it, unless
a rule writes the value that holds it out and reads it again (an item stack at 3818.5, for example).
The value must then read, or the conversion fails.

A field that a rule moves to another name without its holder being read again stays under its old
name too, as it was when last read (`Equipment` at 100, `hoverEvent` at 4292...). The old copy does no
harm and is written like the game writes it.

## Where it is applied

- `level.dat` (`Data` compound) when the world opens, once the files of a world that needs it are
  moved ("World list and file moves"); the server refuses a world older than the chain.
- Players (`players/data`), at their first read.
- Chunks, at every read, before anything else (the status is never looked at before the version):
  a converted chunk is marked to be written back at the next save. The generation thread converts
  the chunks it rereads the same way; a converted proto-chunk is written back converted. The
  conversion is told the dimension and the type of its chunk generator (2832 asks for it).
- Entity chunks and points of interest, as they are read.
- Saved data (`data/minecraft/*.dat` of the world and of each dimension, command storage, maps):
  one reader for all, `saved_data::read` in `rc-sim`.
- A player's statistics and advancements, when the player enters. JSON: the fields keep their order,
  and the version is taken out of the advancements first (every other field is one).
- Structure templates, from the world's `generated` folder or from a data pack, generated ones
  included.
- Structure starts read without their chunk (`/locate`, exploration maps, mobs of a structure): the
  two places they have had, alone. A reference `/locate` adds converts the whole chunk first, since
  it writes it back.
- "Optimize World": `level.dat` first (`anvil-world.md` § 8.5), then every chunk, entity chunk and
  points of interest chunk of an older version is converted and rewritten ("converted"); one too
  old is "skipped".

World generation settings are converted as they are read, like any other saved data. One reader too
(`saved_data::world_gen_settings`), which reads them whole or not at all: the seed, and for each
dimension its type, its generator and its biome source. A file that does not say whether structures
generate lets them. When they cannot be read (missing or damaged file, a name no pack holds), the
world has a random seed and the dimensions of its data packs: it opens, and keeps those settings, if
a pack gives it an overworld; otherwise it is refused, by the check before the opening, by the
opening and by the optimisation, and nothing is written. It is refused even with such a pack when the
settings list dimensions without an overworld that can be read (absent, damaged, or naming what no
pack holds), whatever else is wrong with them. A flat overworld that lost some of its layers, or a
checkerboard one some of its biomes, counts as read there, so the pack's takes its place; a
`multi_noise` one whose list of biomes lost any does not.

The files other than chunks and players keep the version their content was last changed in, so an
up-to-date world holds older ones: each file and each chunk is converted by its own version, never by
that of `level.dat`. A file of the world that cannot be converted (too old without the tables below)
makes the server refuse the world, naming the file, rather than take default values in its place.

Two things the conversion leaves to the running game:

- How a block from before 1.13 joins its neighbours (fences, stairs, dust...) was not saved: the
  chunk is marked, and its blocks take their shape once the chunks around are there.
- An animal tamed before 1.8 gives its owner by name: the identifier comes from the name cache
  (`usercache.json`), otherwise from the profile service, otherwise it is that of a player without an
  account (`Server::owner_of_name`).

## Without the tables

Data from before 1.13 when the tables of the installed game cannot be read (`Outcome::TooOld`) are
never misread nor written over. A world whose files are to be moved is refused, and left as it was.
In a newer one:

- a chunk is skipped (`Skip::OldVersion`) before its status is read: neither "unfinished" (which
  would have it generated again over the player's terrain) nor empty; it is never rewritten;
- the generation never makes a chunk whose making would read or write such a chunk (one in its
  3 × 3, or next to a neighbour still to decorate); it reports it refused and the server leaves it
  empty;
- an entity chunk is not read, and its file is never written over;
- a points of interest chunk is read as absent (the loaded chunk's blocks give the points again,
  without their claims), and its file is never written over;
- a player does not enter the world, host or guest, and is told the version of their file, which
  is never written over; the same for their statistics and advancements;
- saved data are read as absent, and no save writes over their file;
- a structure template is read as it is (nothing is ever written over it);
- structure starts are none.

## Failed

Data that stop the conversion stop the game's too, and what follows is the game's, but for points of
interest and a player waiting for entities (see "Known differences"). Where the conversion stopped
(`version.step`) and why is always in the log. No rule above 4899 is known to fail.

- `level.dat`: the world does not open and is not optimised; `level.dat_old` is only for a file the
  disk does not give.
- A player does not enter the world (`multiplayer.disconnect.configuration_error`), their file stays
  as it was; `.dat_old` is not tried either.
- A chunk is damaged: the host is told, a new one is generated in its place.
- An entity chunk is not read, and its file is never written over.
- A points of interest chunk is read as absent, as one without its tables is, and never written over.
- Saved data are as good as absent, and the next save takes their place.
- Statistics or advancements turn the player away (`multiplayer.disconnect.invalid_player_data`),
  and their files stay as they were.
- A structure template gives nothing: the next source that holds it is asked (world, then packs).
- Structure starts read alone: the chunk is as good as absent, `/locate` asks the generation.
- "Optimize World" stops there: what was rewritten before that chunk stays so. A chunk whose data are
  damaged past their first bytes does the same (`anvil-world.md` § 8.5).

## Known differences

- At 2967, two dimensions of a world that fall in the same place of the game's hash table come in an
  order that changes from one run of the game to the next. It only shows when one of them does not
  read: the one that comes after it is lost, or not. Here the order is always the same.
- A text nested in itself some 250 times (a sign of before 1.9) overflows the game's stack, and the
  chunk is lost; here it is converted.
- A converted chunk is written back at the next save even when nothing else changes in it (the
  game keeps the old version on the disk until something does); the data read are the same.
- Points of interest whose conversion fails make the game generate their chunk again, over the
  player's terrain, then stop its server. Here the chunk is kept and its blocks give the points again.
- A player who arrives next to entities whose conversion fails waits for them without end in the
  game. Here they enter, without those entities.
- The owner by name of an animal tamed before 1.8 is the host at once when the name is theirs. The
  game asks the name cache, then the profile service: it only differs for a host without an account
  who has the name of a real one and is not in the cache yet.
- An item gone since, held by an item frame or worn by an armor stand, is not shown but stays in the
  file; the game loses it at the next save.

## Proof

`crates/rc-datafix/src/tests/oracle.rs`: inputs written for each kind and version, converted by the
official game's converter (`tools/extractor/datafix_oracle`, an extractor: it calls the game's own
conversion through its API on the player's installed jar) and stored in
`crates/rc-datafix/tests/oracle/`, one folder per range of versions (its README gives the format);
our conversion must give the same tree (compound field order aside, which the game does not keep),
or fail where the game's fails. These files are the game's conversion of inputs we write
ourselves, kept as reference outputs for this comparison, like `tools/bench/test_data/`.
