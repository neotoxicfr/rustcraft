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
| `<step>` | `v26_1`, `v1_21_5`, `v1_21_2`, `v1_20_5`, `v1_20`, `v1_18`, `v1_16`, `v1_14`, `v1_13`, `v1_12` or `v1_2`: the public versions whose worlds the case comes from |
| `<type>` | the kind of file, below |
| `<version>` | the data version the converter is told; `-1` is allowed (`level_-1_no_version`) |
| `_to<version>` | the version to stop at; without it, the current one (5023) |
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
  (`3`, `1.5d`) and `true` / `false`. The converter receives them as JSON, in the order written.

## Output

- Exactly what the converter returns, with the fields in the order it gives them (a hash order: two
  outputs are compared with the fields sorted, lists in order).
- `DataVersion` stays as in the input: the game writes the new one afterwards, so it is left out of
  the comparison.
- First line `#failure`, and nothing else: the converter raised an error and the game gets nothing
  back. The reason is printed when the tool runs; it is not kept, as its text belongs to the game.
- An output identical to the input is a result too: no rule applies, or the game could not read the
  outermost value and gave it back as it was (the tool then prints `unread`).
- Numbers: `1b`, `2s`, `3`, `4L`, `5.0f`, `6.0d`; arrays `[B; 1, 2]`, `[I; 1, 2]`, `[L; 1, 2]`. JSON
  files: whole numbers without suffix (`L` beyond 32 bits), others with `d`, `true` / `false`.

## Writing the outputs

From the root of the repository, with the official game 26.3 installed:

```
python -I tools/extractor/datafix_oracle/oracle.py cases crates/rc-datafix/tests/oracle/<step>
```

One start of Java converts every `*.in.snbt` of the folder and of its subfolders and rewrites every
`*.out.snbt`. An output that changes for an input that did not is a mistake in the tool or another
version of the game: do not commit it.
