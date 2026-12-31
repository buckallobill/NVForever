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

[design] Outdoors, sharing a worldspace can still put the players many cells
apart. Once the guest has heard nearby host actors for three seconds, it also
checks within 3,000 units of its own feet. A living actor drawn here but missing
from that stream for another three seconds is hidden. An undrawn corpse can
have no walker to send, so this check leaves the dead alone. The check around
the settled host still includes the dead, even where the two areas overlap.
A quiet area alone gives no evidence of a guest-side copy (#9773).

[design] Near the edge of the host's drawn cells the host also simulates
undrawn cells within the guest's hide radius. Silence does not override a
private actor, a companion the guest leads, a local clone or an enable parent.
A fresh, live pose can undo the guest's hide. A reliable enable can do so
without a pose for a placed actor. For a hidden created actor, the guest
waits for a Look on this stream that names the same base. Another world's
actor can have the same number. A hit alone cannot identify it either.
A disable, deletion or stream restart cancels the waiting enable.
Showing the actor refreshes its enable children too.

[design] Disconnect clears the old lobby's replication state even if the
stream restarted and no new NPC tracks have arrived.

[design] After a reliable stream restart, discard old tracks and both
absence waits. The host radius needs three seconds in the same place on
the current stream, even if the host never moved. The guest radius needs
nearby samples in the current space again. Only then can a missing actor's
three seconds begin. The restart does not delay placement of fresh poses.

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
