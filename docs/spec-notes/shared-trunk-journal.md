# Shared trunk transfers

[design] Optional feature 10039 revision 1. The original vehicle channel and tag 24
remain in use. An offer promises no space and moves nothing. The guest holds each
store outside the pack. Only a timely acceptance bearing the host's ticket can
change a trunk. The host records the exact decision in the same step. A repeated
acceptance or a query can read it after the view, peer slot or vehicle is gone.
Only that decision releases the guest's hold or credits a take.

[design] The host tells a guest with this feature which units of an open trunk are worn
or modded (tag 26), ahead of the counts they are part of (tag 4). The guest's menu shows
each stack as the host's does, and a take out of a mixed stack names the condition and
mods it is for. The host then gives those or none. A game from before this skips the
tag and the name, and goes on by item and count.

[design] Identify an operation by its original vehicle, guest run nonce and
request number. Keep its mod and persistent object id (definition for old
vehicles). Never resolve an old decision by looking up a new handle. A fresh
run uses a new nonce. Each side preserves old ids in its own save.

[design] The source keeps a claim only while it does not know whether the units
arrived. The other side's word (a store's decision, a take's receipt) ends it, saved
or not: units given back for want of a written save would double everything shared at
the end of a visit. After seven days without word, return the claim to the source
player's pack. Players who lose a game that was not saved lose what was shared since.
A partition or a rollback can leave two copies. A bounded pair of independent
saves cannot distinguish a lost receipt from a lost destination. No expiry
or replay may debit an unrelated item to make up the difference.

[design] A save has the journal in a field of its own, shared_trunks_v1, read apart
from the rest: a damaged or oversized one is dropped and the save loads. It also has a
source's units in the pack until the other side's save is known to hold them, for a
game without the journal or with the vehicle's mod off. A game with both takes exactly
those out again. Where the pack has no room for them the journal alone has them, and a
save is never refused. In a game without the journal both players can then hold units
that did arrive.

[design] A store given up that does not fit back into the pack is kept and tried again;
no late answer takes it on. A host's save without the vehicle is no proof for a store.
A confirmed take is asked about again only after the guest's own save or on a new link.

[design] A partial store records its answer even when its remainder cannot fit.
The guest keeps that remainder until it fits, including after the deadline. A
local refund without a pack copy survives disabling the provider. At capacity
keep an unproved source copy and decline new work if no safe slot remains.

[design] If an invalid pose or the vehicle limit omits a live vehicle, copy its actual
cargo once into the player's pack in the snapshot where space permits, opened or not,
with what a guest without the journal took and never said it had.
Do not reconstruct spent cargo from a decision or look up a restored handle.
A same-definition sibling cannot prove the skipped destination was written.

[design] Ignore repeated top-level journal fields together. A v1 row requires
its projection, omission and confirmation flags and nothing it does not know.

[design] A full journal may give up any row that moved nothing, confirmed or not: no
units depend on it. A guest that never heard such an answer gets a held store back
after the week. A row that moved units goes only once both sides have said they saved
it. That stays true when the link ends. On a new link the guest asks for each decision
again, in case the host went back to an older save, until the host has answered and heard
the receipt. It stops after eight tries for a transfer that was already settled: another
host never has it. It lets go of none for that.

[design] A guest that leaves stops taking answers with its last save: a receipt after it
would end the claim for units that save does not have. The game waits for that very
save. If the load it left for does not start, the trunks go on.

[design] The journal takes no item or owner a code mod made in this run. Their numbers
can name something else in the next one.

[design] A save over the size limit is tried without its thumbnail, then without the
journal. Such a save proves nothing to the other side.

[design] A refused request says so in the trunk's menu, or in the corner once that is
closed. The host's refusal does not tell a full journal from a trunk out of reach, so
the line names both.

[design] The characters split screen makes from the newest save are other characters.
They get neither its open transfers nor the units those put into its saved pack.

[design] Put a skipped trunk's actual cargo into the snapshot before any optional copy,
also when the row of the store has expired. A source's row without a copy in the pack
stays with its vehicle's mod off, and returns its units at the same deadline.
