# Comparison with the official game

Development tools which make Rustcraft and the installed official game do the same thing and compare
what comes out. Nothing here is part of the game delivered, nothing is downloaded, and no output of
the official game enters the repository: everything goes to `target/compare/`.

`reference.py` is the official side. It starts the world code of the installed game from a small Java
program (`tools/extractor/reference/`), without window, account or dedicated server, and plays scenes
tick by tick, faster than real time:

```bash
python -I tools/compare/reference.py gen target/compare/flat --no-structures --chunks -3 -3 14 14
python -I tools/compare/reference.py scene target/compare/flat tools/compare/scenes/entities/every-kind.txt --out target/compare/kinds
python -I tools/compare/reference.py scene target/compare/flat tools/testmap/scenarios-blocks/*.txt \
    --before tools/compare/scenes/before/builds.txt --out target/compare/builds
```

The top of `reference.py` gives the commands, the words of a scene and the format of a record.

## What makes two runs identical

The game takes seven things from outside its world; the reference fixes each of them
(`FixedSeeds.java`):

| Source | Fixed by |
|---|---|
| Seeds of the generators created without one | a counter, put back to a known value by `seed N` |
| Generators of a thread | the same counter |
| List shuffles without a generator | the same counter |
| Clock and date | 50 ms a tick from the start of the scene; 15 June 2026 |
| Work of the other threads | one queue, run by the server thread between two ticks |
| Hash codes Java draws for the objects which have none (order of decoration of the chunks, recipes used by a furnace...) | the same for all, by an option of Java |
| Order of Java's small fixed sets and maps, drawn at each start (mobs of a trial spawner in its save...) | drawn from zero instead of the clock, in a copy of the class of Java which holds them |

Not fixed: the identifiers of the boss bars read back from a world, drawn at each start; only packets
carry them, which no record holds.

The real game varies in all of them: where the result depends on one, the reference gives one of the
results the game can give, not the only one.

Each scene has its own copy of the world and its own server, so its record does not depend on the
scenes played before it in the same start of Java. `distance` and the size of the area loaded count,
though: each chunk which ticks draws from the generator of its level.

Tests: `test_reference.py`; those which need the installed game are skipped without it.
