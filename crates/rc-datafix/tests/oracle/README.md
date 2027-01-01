# Reference conversions

What the official game makes of saved data written by an older version. Our conversion must give the
same result on the same input. The inputs are made up for these tests, small, and never taken from a
real world; the outputs are written by the game's own converter through
`tools/extractor/datafix_oracle`, never by hand.

The `*.nbt` files of this folder belong to the cases written in `src/tests/oracle.rs`. Everything
else is a pair of text files, described below.

## Files

`<step>/<type>_<version>[_to<version>]_<name>.in.snbt`, and the same name in `.out.snbt`.

| Part | Meaning |
|---|---|
| `<step>` | `v26_3`, `v26_1`, `v1_21_5`, `v1_21_2`, `v1_20_5`, `v1_20`, `v1_18`, `v1_16`, `v1_14`, `v1_13`, `v1_12` or `v1_2`: the public versions whose worlds the case comes from |
| `<type>` | the kind of file, below |
| `<version>` | the data version the converter is told; `-1` is allowed (`level_-1_no_version`) |
| `_to<version>` | the version to stop at; without it, the current one (5141) |
| `<name>` | what the case shows: lower case letters, digits, `_`, not starting with `to` and a digit |

| `<type>` | `FileKind` | What the root is |
|---|---|---|
| `level`, `level_summary` | `Level`, `LevelSummary` | the `Data` compound of `level.dat` |
| `player` | `Player` | the file |
| `chunk`, `entity_chunk`, `poi_chunk` | `Chunk`, `EntityChunk`, `PoiChunk` | one chunk of a `region`, `entities` or `poi` file |
| `hotbar`, `structure`, `debug_profile` | `Hotbar`, `Structure`, `DebugProfile` | the file |
| `options` | `Options` | one text per option |
| `stats`, `advancements` | `Stats`, `Advancements` | the JSON file, see below |
| `world_gen_settings` | `WorldGenSettings` | the settings alone, as taken out of `level.dat` |
| `saved_data_<file>` | `SavedData(..)` | the file: a compound that holds `data` |

`<file>`: `command_storage`, `custom_boss_events`, `ender_dragon_fight`, `game_rules`,
`forced_chunks` (`Tickets`), `map_data`, `map_index`, `raids`, `random_sequences`,
`scheduled_events`, `scoreboard`, `stopwatches`, `structure_feature_indices`, `wandering_trader`,
`weather`, `world_border`, `world_clocks`, `world_gen_settings`.

The tool also accepts the kinds found inside files (`item_stack`, `entity`, `block_entity`,
`text_component`...), to look at one rule closely. The comparison tests only know the kinds above.

Versions to stop at: some versions are made of several steps. Stopping there applies them all, but the
game then writes the value with the layout of the first one, which may no longer fit (the tool prints
`unread` and the output is the input). Name the version after it: `_to1452` for the steps of 1451,
`_to3819` for those of 3818, and the same for 808, 2511, 3439, 3564, 3807, 3808 and 4996.

## Input

One value in the game's text notation of NBT (`{key: 1b, list: ["a", "b"], longs: [L; 1, 2]}`), on as
many lines as wanted, without comments.

- `DataVersion`: when present it must be the version of the file name (the tool checks it). When the
  case is about data without a version, leave it out and put in the name the version the game assumes
  for that kind of file.
- Chunk: the dimension and the kind of generator the game gives to its rules go in the chunk itself,
  as the game does it: `__context: {dimension: "minecraft:overworld", generator: "minecraft:noise"}`
  (`generator` may be left out, and so may `__context`). It never appears in the output. The test
  takes it out and passes it as the `Context`.
- Fields are given to the game in the order they are written in, as if read from a file.
- Text with anything but letters, digits, `_`, `-`, `.` and `+` is quoted. In quotes: `\\`, `\"`,
  `\'`, `\n`, `\r`, `\t`, `\uXXXX`.
- `stats` and `advancements` are JSON in the game: write them in the same notation, with plain numbers
  (`3`, `1.5d`) and `true` / `false`. The converter receives them as JSON, in the order written, and
  that order counts: of two old statistics that become one, the last keeps its value.
- `advancements`: the root is the table of the advancements. The game takes `DataVersion` out before
  the conversion and so does the tool: it is in the input only, not in the output.

## Output

- Exactly what the converter returns, with the fields in the order it gives them (a hash order: two
  outputs are compared with the fields sorted, lists in order).
- `DataVersion` stays as in the input: the game writes the new one afterwards, so it is left out of
  the comparison.
- First line `#failure`, and nothing else: the converter raised an error and the game gets nothing
  back. The reason is printed when the tool runs; it is not kept, as its text belongs to the game.
- An output identical to the input is a result too: no rule applies, or the game could not read the
  outermost value and gave it back as it was. In that case the tool prints `unread`: the game logged an
  error and went on with what it had, which is the original or, for a holder that reads its entries
  one by one, what is left of it (`world_gen_settings` with an unknown generator; `hotbar`, whose
  `DataVersion` is not a list and always gives this message). It is a result like another.
- Two things a file cannot hold are kept out: a field that the conversion leaves with no value at all
  (options of a `buffet` world holding only a JSON null) is dropped, and the tool says so; an infinite
  number has no text form and stops the tool: do not make a case of it.
- Numbers: `1b`, `2s`, `3`, `4L`, `5.0f`, `6.0d`; arrays `[B; 1, 2]`, `[I; 1, 2]`, `[L; 1, 2]`. JSON
  files: whole numbers without suffix (`L` beyond 32 bits), others with `d`, `true` / `false`.

## Writing the outputs

From the root of the repository, with the official game 26.4.1 installed:

```
python -I tools/extractor/datafix_oracle/oracle.py cases crates/rc-datafix/tests/oracle/<step>
```

Cases to look at without adding them here go in another folder: give it to the tool, then to the test
(`RUSTCRAFT_DATAFIX_CASES=<folder> cargo test -p rc-datafix files_convert_like_the_games`).

One start of Java converts every `*.in.snbt` of the folder and of its subfolders and rewrites every
`*.out.snbt`. An output that changes for an input that did not is a mistake in the tool or another
version of the game: do not commit it.

## Whole worlds

`oracle.py world <world> <new folder> [generator]` converts the chunks, entity chunks and points of
interest of a copy of a world the same way, one by one, and `oracle.py compare <world> <world>` lists
what differs between two world folders, chunk by chunk and field by field. `oracle.py upgrade <world>`
moves the files of a copy, in place, the way the game does before it opens an old world. No real world
is ever committed; those made up for the tests are in `crates/rc-sim/tests/oracle`.
