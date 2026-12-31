# Co-op NPC authority

## A guest's companion pack

[design] Refuse a gift if another copy in the companion's pack would
hide it from the guest because that copy has details the list omits.

[design] The guest opens a pack on the host's reply to the wheel. Only that
guest handles the reply. The pack stays in the companion exchange until its
last moves go out, even if the menu closes first. Shared loot still handles
a body opened separately. An appearance update cannot supply missing items
while the guest is counting moves.
If the menu cannot open in time, discard its pending opening. Death or
loss of leadership cancels local moves. Sent pages can still be refused.

[design] When the exchange lets go of a companion while its pack is open
(death, loss of leadership, a new host stream), close the menu on the next
frame as Exit does, with any quantity prompt. Settle the moves first, exactly
as if the menu had stayed open. Under the pause menu, wait until it closes.
On loss of leadership, also tell the guest that the companion is not in
their party.

[design] Compare the two inventories the menu changed. Send only matching
gains and losses, splitting large counts across messages. The exchange carries
only an item and a count. Leave stacks with damage, modifications or other
unit details with their owner. Wearing an item ends when it moves.

[design] Exclude temporary clone ids and items outside the host's
inventory guard from pack trades. Skip a transfer that would overflow
its destination. A refused take can reclaim only a count-only unit,
even after the menu closes.

[design] Keep the menu's player-side changes until the exchange reads them.
Using an item or picking up another copy between pages cannot cancel a move.

[design] Keep a page the guest's reliable queue could not take. Retry it
before sending another page or opening a pack. Never retry an accepted page
on a timer. A dead actor no longer accepts pack requests.

[design] Keep at most six unanswered pages for the current pack.
Defer one opening per companion and use the first still eligible.
If the host rate-limits a page, acknowledge only the preceding items.
The reliable stream then delivers the rest in order under the same checks.
Keep directed pack replies in order on each guest's stream. Up to
MAX_UNACKED replies can wait for space. Discard them with that stream.

[design] Copying counts must keep the guest's worn marks for equipment
still on the list. Never add a missing item to recover its worn mark.

[design] Number each opening and each page of moves. The host's answer
repeats the page's number and names the refused moves, with the resulting
list or alone when there is none. It settles only that page: undo the
refused moves and let the rest stand. Ignore an answer whose number is not
waiting, or that refuses a move the page did not have. An answer to a later
page or a general command error settles nothing else. Until its answer
comes, a closed pack's page keeps its units out of both inventories. Both
games need required feature 10346 (see ../design/coop-net-core.md).

[design] The host reviews the companion's equipment after a page changes
its inventory. Only the host runs equipment events for this exchange.

[design] Hold a reverse move until the earlier answer, letting other items
through. If reversals or a full page window block the remaining moves
after close and no pack answer comes for ten seconds, undo the unsent
changes and allow another open. A late answer still applies after a new
opening. Keep up to six older packs with unanswered pages for that.

[design] Quest items and non-playable gear stay with their holder. Check
both the guest's menu and the host's current flags before trading.

[design] Keep the host's quest items and newly unplayable items out of
the opening list so the guest cannot use them while a refusal is pending.

[design] A new host stream or a departure cancels unsent moves. Before the
guest's leave save, give rollback a frame and allow up to half a second for
answers, leaving the save its own ten seconds. The existing messages cannot
settle a sent move if its answer never arrives.

[design] The host checks the actual load before accepting each gift,
including gear that is missing from the guest's list. Refuse the whole
move if it no longer fits. Weightless gifts still fit.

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
