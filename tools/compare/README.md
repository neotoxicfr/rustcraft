# Comparison with the official game

Development tools which make Rustcraft and the installed official game do the same thing and compare
what comes out. Nothing here is part of the game delivered, nothing is downloaded, and no output of
the official game enters the repository: everything goes to `target/compare/`.

```bash
python -I tools/compare/run.py                     # every scene
python -I tools/compare/run.py --only redstone     # a domain: a folder of `scenes/`
python -I tools/compare/run.py --scene clock       # a scene
```

`run.py` plays the scenes on both sides, compares every block and every entity at every tick, and shows a line
per scene, then a table:

```
domain    scenes  identical  different  not comparable  fault seen  first difference
redstone  23      22         1          0               yes         tnt, tick 285, tnt.mot (tnt 2 x): ...
```

It fails if anything differs which is not a choice written in `known.toml`. Its top gives its options, the files it
writes and the keys of `domain.toml`, which each folder of scenes has.

A table without a difference is worth nothing if the comparison is blind. So, each time:

- a record of the game is only kept once two starts of the game, which play the scenes in opposite orders, gave the
  same bytes; kept (`target/compare/cache`), it is not made again until the scene, the game or its server changes;
- each domain names a fault, an item less in a chain of hoppers for instance: put in the scene on our side only, it must
  come out as a difference;
- a scene in which nothing changes after the first record is not comparable;
- what a side does not hold (ours, the generator of an item...) is not compared: the line of the scene counts these
  fields, and `report.md` lists them.

Our side is always played. `run.py` builds it with `cargo`, or with the command `COMPARE_CARGO` names (`/` in its
paths); `--probe PROGRAM` plays the tests of rc-sim already built, and tells when the sources have changed since. Working copies which give `COMPARE_CACHE` the same
folder share the records of the game, and those which give `RUSTCRAFT_JAVA_LOCK` the same file start it one at a time.

The scenes of `scenes/items/` are not written by hand: a line such as `every shaped` or `every blocks hand` stands
for one line for each recipe or each loot table of the installed game, which `made.py` reads in its jar when the scenes are
played (`python -I tools/compare/made.py SCENE` shows them). Their line of `run.py` tells how many draws were compared, on
how many subjects.

`diff_state.py` compares two records, `diff_packets.py` the packets of those which have some, `diff_world.py` two
worlds: every file, blocks and biomes cell by cell.

## Packets

A scene can call guests (`guest NAME join`, then `walk`, `ground`, `look`, `keys`, `sprint`, `leave`): players who come by the network
while the first player stays there. Their packets, from the first of the login to the last, both ways, go to the
record, whole and decompressed, and are compared to the last byte. Their client is Rustcraft's own on both sides
(`rc_client::scripted`): the connection of the game delivered, without its socket, its threads and its clock, driven
tick by tick. Our side calls it directly; the official game, in Java, talks to the program
`crates/rc-client/examples/scripted.rs`. So both servers hear the same things, and what differs comes from them.

`target/compare/packets/` receives a table a scene: a line per type of packet, with how many each side sends, how many
are identical, and the first difference; then the types of the game the scene does not make. The names of the differences
(top of `diff_packets.py`) say the field, as our client reads it. A packet whose bytes differ while no field does is still
a difference, `TYPE.bytes`: our client does not read all of it, or not as finely as the game writes it. The lists the game
fills from a set (tags, recipes, attributes...: `UNORDERED`) are compared without their order, which its client loses.
`.order` tells of packets about the same entity, chunk or player, or about nothing in particular, sent in another order
within a tick.

The light of a chunk is compared as a client understands it (`packet_light.py`): a sheet which one side writes and the
other leaves out is no difference when both light the world alike. So are its blocks and biomes (`packet_blocks.py`), cell
by cell: the palette of a section, in the order it was filled in, is not compared. A chunk sent in another tick than the
game's is `.exchanged` instead of `.tick` when both sides send as many chunks at each distance of the player in both ticks:
the nearest leave first, and among equals the game follows the order of a hash table. The seed of a sound, which chooses its variant, is
left out: the game draws it from a source of its own, which no scene seeds.

What stays outside: the encryption and the account (both sides take the guest in as a server without authentication
does), the cut of the bytes into network packets, the compression (each side's is undone before the comparison), and
delays shorter than a tick.

## New terrain

`scenes/worldgen` is not made of scripts: each scene is a world, whose chunks both sides make and `worldgen.py`
compares, blocks, biomes, heights, block entities, ticks which wait, starts of structures and mobs.

The decoration of a chunk writes into its neighbours, so the terrain depends on the order in which the chunks are
decorated: that of the threads in the real game, one of the possible ones in the reference, which writes it down.
Our side replays this order. A scene then has no reason to differ; the fault of the domain is the same order from the end.

`--from OLD` goes on with an old world instead: both sides load it, bring it to this version and make the chunks asked
for next to its own. `tools/extractor/reference/old_worlds.py` makes these worlds, kept outside the repository; without
them, the scenes `old-*` cannot be played.

Not compared: the light, what the game draws from its clock, and what `NOT_HELD` in `worldgen.py` names. The chunks
stay as the generation leaves them, before their first tick. `scenes/waking` and `scenes/waking-nether` play what follows, on
chunks the game made: the columns of bubbles, the shapes, the mushrooms and the fluids which settle once a chunk ticks.

The game itself has two answers for a few cells (`known.toml`): a cell as near to two biomes takes that of the search
its thread made before, and an animal only stands under leaves if the chunks around had their light. The same seed made with
other boxes of chunks shows both.

`crates/rc-sim/src/compare_worldgen.rs` is our side.

## The two sides

`reference.py` is the official side. It starts the world code of the installed game from a small Java
program (`tools/extractor/reference/`), without window, account or dedicated server, and plays scenes
tick by tick, faster than real time. Alone:

```bash
python -I tools/compare/reference.py gen target/compare/flat --no-structures --chunks -3 -3 14 14
python -I tools/compare/reference.py scene target/compare/flat tools/compare/scenes/entities/every-kind.txt --out target/compare/kinds
python -I tools/compare/reference.py scene target/compare/flat tools/testmap/scenarios-blocks/*.txt \
    --before tools/compare/scenes/before/builds.txt --out target/compare/builds
```

The top of `reference.py` gives the commands, the words of a scene and the format of a record.

`crates/rc-sim/src/compare_probe.rs` is our side: an ignored test which plays the same scenes on
Rustcraft's server, in copies of the same world, and writes records of the same format. `-` stands for
what Rustcraft does not hold (the generator of an item...), and is not to be compared. The program
delivered contains none of it.

```bash
COMPARE_WORLD=$PWD/target/compare/flat COMPARE_OUT=$PWD/target/compare/ours \
    COMPARE_BEFORE=$PWD/tools/compare/scenes/before/builds.txt \
    COMPARE_SCRIPT=$PWD/tools/testmap/scenarios-blocks/tnt.txt \
    cargo test --release -p rc-sim compare_scene -- --ignored --nocapture
```

`COMPARE_SCRIPT` takes several scenes, separated like the folders of `PATH`; whole paths, as the test runs
in the folder of its crate.

A scene which says `watch player` records the player as well, and `client ...` makes its client walk, fall,
eat, sleep or respawn (`scenes/survival`): nothing moves the player by itself, a fall is written tick by tick.
Twenty ticks after its death the player leaves the world, and the game lets the chunks around it go; the
respawn reads them again, their entities under other numbers. A scene which goes that far first kills what lies there.
Our side keeps those chunks; its record leaves out what stands in them meanwhile, as the game's does. **This hides a
real difference**: chunks read again two ticks after the respawn there, never left here.

## What makes two runs identical

The game takes seven things from outside its world; the reference fixes each of them
(`FixedSeeds.java`):

| Source | Fixed by |
|---|---|
| Seeds of the generators created without one | a counter, put back to a known value by `seed N` |
| Generators of a thread | the same counter |
| List shuffles without a generator | a generator of their own, which `seed N` puts back too |
| Clock and date | 50 ms a tick from the start of the scene; 15 June 2026 (our side has the clock for the keep-alives of the guests only) |
| Work of the other threads | one queue, run by the server thread between two ticks |
| Hash codes Java draws for the objects which have none (order of decoration of the chunks, recipes used by a furnace...) | the same for all, by an option of Java |
| Order of Java's small fixed sets and maps, drawn at each start (mobs of a trial spawner in its save...) | drawn from zero instead of the clock, in a copy of the class of Java which holds them |

The session identifier which ends the login of a guest is zero on both sides. Not fixed: the identifiers of the boss
bars read back from a world, drawn at each start; only packets carry them, and no scene with guests has one.

The real game varies in all of them: where the result depends on one, the reference gives one of the
results the game can give, not the only one.

## Randomness on both sides

After `load`, both sides hold the same seeds: one generator per level, one counter for the generators
created next (each entity takes one). Two sides which draw the same things in the same order therefore
write the same record. When a record differs, `random min`, `mid` and `max` tell why: they give every draw
of the levels the same value on both sides, so what still differs is a rule, and what no longer does was
only the order of the draws. `scenes/blocks/tnt-imposed.txt` and `wind-imposed.txt` do it for explosions and
wind bursts; `scenes/draws/seeds-taken.txt` shows what takes a seed of the counter
and what does not; `level-draws.txt` shows that a condition read by a command, the seed of `/playsound` and what a
command breaks in another dimension draw from the same generator on both sides.

A difference proves nothing where our side draws from another place:

- `@e[sort=random]`;
- the player's own draws (its level's here), and what the effects which break out of it set off (a wind burst
  at its death: a generator apart here): `random min` covers them;
- the place where a player without a bed comes back: `gamerule respawn_radius 0` leaves one;
- what an item or an experience orb draws after its creation (its push out of a block, an orb thrown up by
  lava, the pitch of their sounds): from its number and its age here, from its own generator in the game;
- the draws of an armour stand or a mannequin: the generator of the entity in the game, a sequence of sounds here;
- the angles tried for the long jump of a goat or a frog, and the cells around a villager kept in at night:
  shuffled apart on both sides, with other values;
- a template placed without a seed (`/place template`, structure block): what an integrity below 1 leaves out
  and the seeds of its chests come from the clock in the game, from a fixed value here. Give it a seed.

None of these takes a seed of the counter, on either side. Where the counts differ, put `seed N` before what is
created next:

- a villager and a copper golem do not take as many as in the game;
- an entity which goes to another dimension is a new one in the game, with new seeds; here only falling
  blocks and primed TNT are, the others keep their generator;
- the passengers this side keeps as data (an armour stand in a boat...) take none here;
- the entities of a chunk read during the scene: the game creates them again each time the player comes back,
  here a chunk once read stays, and what it keeps as data (armour stands, frames, crystals, fangs) takes none;
- each part of the End the dragon's fight builds (portal, pillar, gateway) takes one in the game, none here.

Each scene has its own copy of the world and its own server, so its record does not depend on the
scenes played before it in the same start of Java. `distance` and the size of the area loaded count,
though: each chunk which ticks draws from the generator of its level.

Tests: `test_compare.py`, `test_packets.py` and `test_worldgen.py`, without the game, and `test_reference.py`; those which need the installed game are
skipped without it.
