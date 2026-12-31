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
the actor's reliable Anim supplies a space. The host sends Look and Anim on
entry. If a pose arrives first, the guest waits for another pose.

[design] A placed actor that follows an enable parent can have its own flag
off even while the host draws it. Keep the actor's poses when that flag arrives,
including before the parent's update. The guest can then move it from its
holding cell and let the parent decide when it appears. Keep the child's own
flag for the world digest. Deletion and a disable on an actor that controls
its own enable state still block old poses (#10016).

[design] Use the same enable chain as the simulation, including session edits,
own-flag overrides and the fallback for missing or circular links. On actor
entry, include the placed reference that controls its flag even if both
stored placements are outside the guest's area. Keep sending flag changes
while the guest has a recent pose, including when the actor disappears on
the same tick the guest crosses a cell border. Both games must know the
parent link. The update carries the flag alone.
The guest rechecks an off flag when the chain changes. The host keeps
watching the actor and its source across area changes for the ten seconds
of pose history. A new player in that slot starts with no history.

[design] A host load invalidates old actor state at the load notice. A pose
can arrive after the welcome and before the reliable stream restarts.
After any stream restart, wait for fresh Anim just as on first entry.
If the reliable queue refuses Life, Anim or Look, send the current value
the next time the actor is sampled, even if it missed a tick. Retry a
placed actor's changed placement even when no walker is being sampled.

[design] A placed actor based on a leveled list can receive a reliable
placement before its first pose. When that placement changes in a loaded
cell and the actor has no walker, hand it to the residents as a script move.
An existing walker continues following the pose stream (#10016).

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

## A guest's blast and the host's death report

[design] A [blast](coop-blast-shove.md) can push a ragdoll directly on the
firing guest. Count bodies given a nonzero impulse in the same two-second
window as local shots. The host's death report can then push a newly fallen
body without repeating a recent local shove. The window is per body, so two
different hits close together can share it.
