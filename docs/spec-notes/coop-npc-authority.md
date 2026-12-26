# Co-op NPC authority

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

[design] A placed actor that follows an enable parent can have its own flag
off even while the host draws it. Keep the actor's poses when that flag arrives,
including before the parent's update. The guest can then move it from its
holding cell and let the parent decide when it appears. Keep the child's own
flag for the world digest. Deletion and a disable on an actor that controls
its own enable state still block old poses (#10016).

[design] A placed actor based on a leveled list can receive a reliable
placement before its first pose. When that placement changes in a loaded
cell and the actor has no walker, hand it to the residents as a script move.
An existing walker continues following the pose stream (#10016).

[design] Within one exterior worldspace, a guest brings a placed actor without
a walker from an unloaded cell to the host's position only if the grid maps
that position to a loaded cell. It reports the move so the resident system can
take the actor in. An existing walker follows the delayed pose even when the
newest sample has already crossed into a loaded cell.

[design] Outdoors, sharing a worldspace can still put the players many cells
apart. Once the guest has heard nearby host actors for three seconds, it also
checks within 3,000 units of its own feet. A drawn actor missing from that
stream for another three seconds is hidden. The check around the settled host
continues independently. A quiet area alone gives no evidence of a guest-side
copy. See [follow_npcs](../../engine/nvforever/src/coop.rs) (#9773).

[design] A guest's stand-in in the host's world still follows the guest's
own knockdown. The host relays that player's pushes and resting place to
peers that agreed to them. The NPC throw and lying acts stay separate.
See [A player's fall](../design/coop-anim-sync.md#a-players-fall).

[documented in `engine/nvforever/src/coop.rs` and `engine/nvforever/src/coop/replication.rs`]
`NVF_COOP_NPC_TRACE` takes comma-separated hex reference IDs. It also logs the
host's sent pose and the guest's horizontal drift from its newest host sample,
with the sample's age. Each new line is limited to once per second per reference.

[design] When the host runs world logic, guests still update local cell
reset clocks and inventories. Only the host runs the references' reset
scripts, just as it runs their load scripts.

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
