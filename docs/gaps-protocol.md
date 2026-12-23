# Unhandled server → client packets (survey of 12/10/2026, updated in the evening)

Starting point is an automatic survey: the packet list of the official report (`reports/packets.json`,
26.3) minus the ones `rc-client` recognised. Play: 71 of 144; configuration: 13 of 21.
Sorted by consequence for an exact replacement of the client.

## A. Game or connection correctness — DONE (`protocol-supplements.md`)

Batches, tick rate and freeze, explosions, forced rotation and camera, vehicle (receiving and sending;
mount physics: mission in progress, `mounts.md`), cookies, resource packs (replies;
download not done: refusal or disconnection if required), transfer, server dialogs (simple
screen), features, biomes, simulation distance, difficulty, game rules, brand
(`vanilla`), ping. Not tested in game: cookies, packs (the test server does not send any).

## B. Visible in game

- DONE: block entities (`block_entity_data`, `block_event`), interactions (`block_changed_ack`,
  `block_destruction`, `cooldown`, `animate`…), border (`initialize_border`, `set_border_*`),
  `waypoint`.
- In progress: `map_item_data` (maps), `merchant_offers`, `mount_screen_open`, `open_book`,
  `open_sign_editor` (special screens).
- DONE (`miscellaneous.md`, `rc-client/src/misc.rs`): `set_entity_link` (leashes),
  `take_item_entity`, `player_combat_enter`/`end` (ignored), `post_effects`, `projectile_power`,
  `add_transient_block`, `move_minecart_along_track` (not tested: experimental mode; the steps move
  the minecart on each tick, but the experiment's own drawing is missing: orientation without the
  rail probe, position by steps between two ticks for the minecart, its passengers and the camera,
  `entities-objects.md` "new behaviour" and `miscellaneous.md` § 5.6; to do with
  `rotateWithMinecart`).

## C. Screens and comfort

- In progress: `commands`, `command_suggestions`, `custom_chat_completions`, `delete_chat`
  (chat commands); `recipe_book_add`/`remove`/`settings`, `place_ghost_recipe`
  (creative inventory and recipe book).
- Spec done (`advancements-stats.md`), implementation to come: `update_advancements`,
  `select_advancements_tab`, `award_stats`.
- DONE: `server_data` (icon written to `servers.dat`), `low_disk_space_warning` (simple
  notification, not tested: dedicated server only).
- Remaining: `update_recipes` (stonecutter).

## D. Debugging and tests (to ignore without error)

`debug/*`, `debug_sample` (F3 tick graph: done), `tag_query`, `game_test_highlight_pos`
(done: `/test pos` marker, `special-screens.md` § 6.3), `test_instance_block_status`.

## E. Online connection — DONE (`authentication.md`)

Account provided by the launcher (arguments of the official game, including the Java line of the
official launcher), encryption, `join`, chat keys and signatures. Not tested with a real token.

## F. Pistons: entities pushed (G5-F14, 22/10/2026; completed by L18-P2-04)

The game pushes every entity whose piston reaction is "push" (the default). Rustcraft pushes, on
the server side, mobs, minecarts and boats, projectiles and fishing bobbers, items, orbs, primed
TNT, falling blocks, End crystals, armor stands (markers ignored, a weightless stand placed without
collisions or cap), mannequins and players (nothing is told to the pushed one, whose client replays
the push; its next movement is checked from the pushed place), each with its own cap of 0.51 block per axis and per tick (L10-ENT); what
hangs on a block (frame, painting, knot, cushion) is knocked off with its item by the first
non-zero push, a fixed frame excepted. A pushed mob then feels the blocks the push carried it
through (the block stepped on, then cobweb, berries, fire, plates…), the push itself kept out of
the movements its own tick sweeps; a pushed projectile does the same with its own block effects
(plates, tripwire, fire, wooden buttons), and a stuck arrow whose tip is freed starts falling. A
pushed item, orb, primed TNT or falling block feels, at the push itself, the blocks the push
crossed, in the order of its own tick: the block stepped on, then (item) a hopper, (item and orb)
fire, lava, cactus and water, then plates and tripwire; a primed TNT also slides along honey. A
pushed minecart applies its block effects twice like the game's (its own move, then the piston's
pass), both read at its final box instead of the path crossed. A pushed armor stand or mannequin
feels them all at the push (block stepped on, plates, tripwire, cobweb, fire, cactus…), and a pushed
End crystal too, which a cactus makes explode. A push the cap brings to zero moves nothing, but these
block effects (and a stuck arrow's fall test) still run, like the game's. A vex only goes through
blocks during its own tick: a push stops it at a wall; the dragon alone never has physics.

A pushed End crystal sends nothing by itself (the client replays the push): its position leaves with
the next thing it has to send (a burst's velocity, a new beam, its base), and a player who starts
seeing it before that is shown its old place, as in the game. Nothing else moves it: the velocity it
is given is kept, never applied.

On the client side, the replayed piston pushes the local player (its footsteps count the push),
the entities it simulates as bodies (items, orbs, TNT, falling blocks), and every other entity it
shows (mobs, other players, boats, minecarts, armor stands, projectiles) with collisions and the
same cap: the push is added to their interpolation (its target follows where the entity's box
finds room) like the game's prediction, so the next server positions do not pull them back; a
projectile, which moves itself here, also bounces off a slime block. The vehicle the local player
pilots is pushed the same way: its position is read back by its next tick (so the push is kept and
sent with it, as the game's local vehicle sends it), and like a projectile its blocked axes lose
their speed and a slime block launches it. A push the wall stops entirely still sets the ground
flag and the blocked axes' speed, as the game's movement does. Each living entity steps up by its own
attribute (its type's default when the server never sent it), at least one block with a player at the
reins, and honey drags what rests on it even off its centre. Remaining difference:

- player on the server side (its client pushes it and sends back its position, like the game; the
  server does not replay the push for the movement check).

The push of an opening shulker (G4-F08) moves the same entities, with an ordinary movement
(slowdown of the tick applied, no caution at the edge), minecarts included (their own move, block
effects after it; never the one the shulker rides, L10-ENT), and the decorations: what hangs falls
with its item (fixed frame excepted), armor stands and mannequins move with their collisions
(markers and weightless stands have no physics), projectiles, bobbers and End crystals. Same missing
cases (player on the server side, interpolated entities on the client side). The server does not model the scale
attribute of the shulker (size 1 there; the client scales its push). Every armor stand and mannequin
runs its tracking at each tick, still ones included (L10-ENT): a pushed immovable mannequin reaches
the client.

The lid of an opening shulker box pushes the same way, on both sides (`rc_physics::lid`): the zone it
sweeps is a full block high over the ten ticks, twice what its shape gains, and what it finds there
moves by that tick's thickness plus 0.01. Unlike the living shulker's, it places as is what has no
physics (dragon, shulker bullet, weightless stand), and a shulker found there teleports instead of
moving. The rest of what an open box changes (shape, support, redstone, suffocation) is in
`specs/block-entities.md` § 4.2. Not pushed: evoker fangs and a thrown eye of ender.

## G. Vehicles and mob pushes (G4-F08, 02/11/2026)

A mob pushes the minecarts it touches (the minecart's own rule: it moves aside, the mob gets a
quarter; never its own rider), they count for the cramming, and a burning sulfur cube hurts them
(the one it rides included), which destroys one in about 5 ticks. A boat follows its own rule (only
a mob whose feet are not above the boat's bottom pushes it, then the general push between two
entities; a mob that touches a boat no player pilots boards it when a seat is free). The cramming draw uses every
pushed entity, the damage only those that ride nothing, like the game (L10-ENT).

`PortalCooldown`: read back and written for minecarts, primed TNT, falling blocks, mobs,
projectiles, dropped items and experience orbs. Items and orbs carry the game's common entity part
(`fall_distance`, `Fire`, `Air`, `OnGround`, `Invulnerable`, `PortalCooldown`), in its order, in the
save and in `/data` alike (one writer), read back at load, summon and `/data` (one reader); an
`Invulnerable` one only takes the damage of `bypasses_invulnerability` (L10-ENT). Still missing for
them: their UUID (derived from the identifier, never the world's), the optional fields
(`CustomName`, `Tags`, `data`, `Silent`, `NoGravity`, `Glowing`, `TicksFrozen`, `HasVisualFire`,
`invulnerable_time`, the item's `Owner`), the orb's random yaw, and a creative player's damage
through the invulnerability (no source carried down to them).
