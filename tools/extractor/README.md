# Version facts extractor

Queries the player's official game jar and writes, outside the repository, the per-block-state
facts the client needs and that neither the server nor the official reports provide: collision,
outline, occlusion and support shapes (deduplicated), light emission and dampening, flags (air,
liquid, skylight passing through, replaceable…), fluid, and per block: friction, speed and jump
factors.

Launch (Git Bash; the launcher's Java contains the compiler, no prior compilation):

```bash
D="${RUSTCRAFT_CACHE:-$LOCALAPPDATA/rustcraft/cache}/26.4.1"  # the version's folder in rc-data's cache
S="$D/server"                                               # where the server jar was run (see below)
CP="$(cygpath -w "$S/versions/26.4.1/server-26.4.1.jar")"
while IFS= read -r j; do CP="$CP;$(cygpath -w "$j")"; done < <(find "$S/libraries" -name "*.jar")
"$JAVA" -cp "$CP" tools/extractor/Extractor.java "$D/facts.json"
```

`$JAVA` is the launcher's Java. The server jar must have been run once (it then unpacks `versions/`
and `libraries/`): the preparation does it in `$D/server` only when the installed game is
incomplete; otherwise run the jar in a folder of your own and set `S` to it.
Output: 2.4 MB for 26.4.1; duration: see "Preparation at 1st launch" in `docs/perf.md`. Check: id
ranges and default state of each block identical to the `blocks.json` report (0 differences over
1,286 blocks).

The names called here are the game's public API, as for a mod: no code is copied.
`rc-data` runs this extraction by itself on the first start of a version, from the installed client
jar (the server jar when the game is incomplete).

`PipelineExtractor.java` is apart: it lists the game's render pipelines (what each pair of shaders
receives and draws to), needed only when a resource pack replaces shaders. `rc_data::shader_table` runs
it at that moment, once per version (about 2.5 s), and keeps `shader_pipelines.bin` next to `data.bin`
under a fingerprint of its own: changing it does not rebuild `data.bin`.

`datafix_tables/DatafixTablesExtractor.java` too: it takes out the three long tables that the conversion
of worlds from before 1.13 reads (block numbers, items by damage value, item numbers). `rc_data::datafix_tables`
runs it when the first such file is converted, without starting the game (about 3 s), and keeps `datafix_tables.bin`;
`tables.py`, next to it, runs it by hand.

`datafix_oracle/` (development tool, run by hand through its `oracle.py`) calls the game's own data
conversion on NBT files we write, to give the reference outputs of the `rc-datafix` comparison
tests (`docs/specs/datafix.md`, Proof). Its tests: `test_oracle.py`, in the same folder.

`atlas_oracle/` (development tool, run by hand through its `oracle.py`) has the game place the images
of its atlases, with or without packs, or pieces of any size, and prints the places and fingerprints that the
tests of the two-dimensional atlases compare with (`docs/specs/resource-packs.md`, § 6.2).

`reference/` (development tool, run through `tools/compare/reference.py`) starts the game's own
server code to play scenes and record what happens at each tick: see `tools/compare/README.md`. Its
`probe.py` runs `TerrainProbe` and `DecorationProbe`, which write the values the bit-exact tests of the
terrain read (`docs/specs/generation-noise.md`, § 6.1).
