# Co-op NPC authority

## A guest's companion pack

[design] The guest opens a pack on the host's reply to the wheel. Only that
guest handles the reply. The pack stays in the companion exchange until its
last moves go out, even if the menu closes first. Shared loot still handles
a body opened separately. An appearance update cannot supply missing items
while the guest is counting moves.

[design] Compare the two inventories the menu changed. Send only matching
gains and losses, splitting large counts across messages. The exchange carries
only an item and a count. Leave stacks with damage, modifications or other
unit details with their owner. Wearing an item ends when it moves.

[design] Keep a page the guest's reliable queue could not take. Retry it
before sending another page or opening a pack. Never retry an accepted page
on a timer. A dead actor no longer accepts pack requests.

[design] Lists settle sent pages in order. Match a refusal to the first sent
page containing every refused move. Skip earlier unanswered pages without
undoing them, since replies arrive in order. An unknown leader error with
zero info ends the front sent page and reverses it if no refusal came first
(older hosts). No page number distinguishes identical moves or the same
error on a wheel command.

[design] Hold a reverse move until the earlier answer, letting other items
through. If only reversals remain after close and no pack answer comes for
ten seconds, undo the unsent changes and allow another open. A late refusal
still applies until a new opening list replaces the session.

[design] A new host stream or a departure cancels unsent moves. Before the
guest's leave save, give rollback a frame and allow up to half a second for
answers, leaving the save its own ten seconds. The existing messages cannot
settle a sent move if its answer never arrives.

## Residents

[design] The host simulates residents around each player's position. Each guest's
actor stream covers its interior or nearby exterior in its worldspace, including
brief departure updates for actors previously in range. The host resends the
destination's actor state on arrival and uses the existing pose cadence in
steady play. The smoothed host pose drives the guest's world state and its
drawn copy. Drawing catches up to short jumps over several frames. Without a
pose the guest holds its resident, including during arrival and clock changes.
Once the host's stream settles, the guest hides nearby drawn actors absent
from the host's world, including placed actors. The guest ignores a pose until
it has the actor's Look/Anim (`Slow`); because Look is forced on entry in the
same tick, this only delays the first frame.

[design] Within one exterior worldspace, a guest brings a placed actor without
a walker from an unloaded cell to the host's position only if the grid maps
that position to a loaded cell. It reports the move so the resident system can
take the actor in. An existing walker follows the delayed pose even when the
newest sample has already crossed into a loaded cell.

[documented in `engine/nvforever/src/coop.rs` and `engine/nvforever/src/coop/replication.rs`]
`NVF_COOP_NPC_TRACE` takes comma-separated hex reference IDs. It also logs the
host's sent pose and the guest's horizontal drift from its newest host sample,
with the sample's age. Each new line is limited to once per second per reference.

## Limb damage on a relayed hit

[design] For a guest's direct hit on an NPC, use the host's posed body data
when available. For an undrawn target, look up the creature's body data by
base form first, then use the human skeleton. Players use human body data.
Require a matching location and limb condition, use the host's pool and cap
the share by the hit and the weapon's limb multiplier.

[design] If the host has no body record for an NPC, keep the reported
pool and the share already capped on receipt. The condition must still
be a limb. A mismatch in a known record always drops the share. Reduce
the share by damage stopped here. Drop raw points and direct limbs on
blasts in all cases. The host calculates blast shares separately.

[design] For [direct NPC hits](coop-npc-hits.md) the guest subtracts DT,
applies DR, enforces the damage floor and then applies the part multiplier,
as in `fnv-combat` `damage::hit`. Armour wear uses the amount before that
multiplier. As in `actor_attacks`, melee wears body armour even when the
head supplied localized protection. This assumes matching melee settings
and an identifiable part. A torso share distinguishes a hit at location
zero from a hit with no part.

## Companion defense while a leader is down

[design] In co-op, while the host or a companion's leader is down, the companion
defends the host if still up and every present guest still up. The hostility
check uses each player's own standing. The companion keeps its leader.
[Hostility and party members](../../crates/fnv-game/src/awareness.rs),
[living players](../../crates/fnv-game/src/coop.rs),
[follow target](../../crates/fnv-game/src/coop_companions.rs).

[design] When checking whether an enemy is already fighting the players' side,
teammates and players still up count. A guest must also be present in the world.
A disabled stand-in, such as a guest's stand-in during loading, stops counting
even while the enemy still has it in its combat targets.
[Party membership](../../crates/fnv-game/src/companion_wheel.rs),
[world presence](../../crates/fnv-game/src/game.rs),
[loading case](../../crates/fnv-game/tests/coop_companion_downed_leader.rs).
