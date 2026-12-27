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

[design] A refusal undoes that set's refused moves once, including after
close. A new host stream or a departure cancels unsent menu moves. A new
opening needs a fresh list. The existing messages cannot settle moves already
sent if the link ends before their answers arrive.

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
