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
Keep only a known death until Life corrects it, so a Look that comes
first cannot dress a looted body again.
If the reliable queue refuses Life, Anim or Look, send the current value
the next time the actor is sampled, even if it missed a tick. Retry a
placed actor's changed placement even when no walker is being sampled.

[design] A placed actor based on a leveled list can receive a reliable
placement before its first pose. When that placement changes in a loaded
cell and the actor has no walker, hand it to the residents as a script move.
An existing walker continues following the pose stream (#10016).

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

## Limb damage on a relayed hit

[design] For a guest's direct hit on an NPC, use the host's posed body data
when available. For an undrawn target, resolve leveled lists and the
Model/Animation template as for the drawn creature. Look up that form's
body data before falling back to the human skeleton. Players use human body data.
Require a matching location and limb condition, use the host's pool and cap
the share by the hit and the weapon's limb multiplier. For a matched shot,
divide health damage by the part's positive damage multiplier before applying
the weapon cap, as in `Damage::through_armour` (`crates/fnv-combat/src/damage.rs`).
For blows and missing or nonpositive multipliers use health damage as received.

[design] If the host has no body record for an NPC, keep the reported
whole pool percentage and require a limb condition. In either case require
a known weapon (or known fists) and keep both the receipt and weapon caps.
A mismatch in a known body record drops the share. Reduce
the share by damage stopped here. Drop raw points and direct limbs on
blasts in all cases. The host calculates blast shares separately.

[design] A leg crippled this way slows the NPC and makes it limp on every
guest's screen whether the host draws it or not
([co-op animation](../design/coop-anim-sync.md)).
[observed: two-player run, 2026-12-31] Before that rule, a leg crippled far from
the host counted there and the NPC did not limp on the guest's screen.

[design] For [direct NPC hits](coop-npc-hits.md) the guest applies DR,
subtracts DT, enforces the damage floor and then applies the part multiplier,
as in `fnv-combat` `damage::hit`. Respect the weapon's armour bypass and
apply named resistance after the floor. Account for DR and DT the round
already applied on the bare stand-in, undoing the DT first. Reverse damage modifiers for the
floor when possible, otherwise estimate it from the amount received.
Armour wear uses the amount before the part multiplier. Melee wears body
armour even when the head supplied localized protection. The host sends
blows without the multiplier. The guest applies its melee setting once,
to health only. A torso share distinguishes location zero from a hit
with no part.

[design] For a blow from another guest use the defending guest's reported
guard, including its facing and the recovery time after a power attack.
A successful block counts once for that guest. Only a blast confirmed by
the host bypasses the guard. Keep recovery while the player lowers the
guard and forget it when the stand-in leaves.

[design] Each receiver scales a direct limb share only by the fraction of
damage left here. On a friendly hit passed through a stand-in the host can
block the blow and the receiving player can absorb more with armour. The
second calculation starts from the damage that survived the first.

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

[design] Who fights a downed player lets go of it, but why it fought (it was provoked, or a
script ordered it) is kept while the player is down (`Provocations::downed`, not saved) and
holds again once the player is up, if the actor is still there and alive: after a revive, and
after a respawn too. A guest who leaves takes it along. StopCombat or an
essential actor's knockout ends it for good, and so does restraining the actor or switching its
combat off, even if that is undone before the revive. The original has no revive.

## A guest's blast and the host's death report

[design] A [blast](coop-blast-shove.md) can push a ragdoll directly on the
firing guest. Count bodies given a nonzero impulse in the same two-second
window as local shots. The host's death report can then push a newly fallen
body without repeating a recent local shove. The window is per body, so two
different hits close together can share it.
