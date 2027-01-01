# Reference upgrades of whole worlds

What the official game makes of a world of an older version: files moved and split, `level.dat` and
the chunks converted. Our upgrade (`src/world_upgrade`) followed by "Optimize World" must leave the
same files. The worlds are made up for these tests (`src/world_upgrade/tests_ecarts_am5.rs`), never
taken from a real one: one or two flat chunks around a player, with what each version saved its own
way (items, signs, entities, map, scoreboard, border, dragon fight...).

`world_<version>_<name>.in.snbt`, and the same name in `.out.snbt`: one compound of the files by path.

- A region file (`.mca`) is a compound of chunks by place (`"0 31"`), any other compound a gzip NBT
  file, a text a file as it is.
- `<version>` is that of `Data` in `level.dat` (-1: it says none); the notation is that of
  `crates/rc-datafix/tests/oracle/README.md`.
- In the output, the chunks say the current version. `LastPlayed`, the date of the upgrade, is 0.
  Players and saved data keep the version they were written with, as in the game: they are converted
  when they are read.

From the root of the repository, with the official game 26.4.1 installed (no world is played and no
server is started):

```
python -I tools/extractor/datafix_oracle/oracle.py cases crates/rc-sim/tests/oracle
```
