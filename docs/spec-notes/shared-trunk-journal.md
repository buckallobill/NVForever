# Shared trunk transfers

[design] Optional feature 10039 revision 1. The original vehicle channel and tag 24
remain in use. An offer promises no space and moves nothing. The guest holds each
store outside the pack. Only a timely acceptance bearing the host's ticket can
change a trunk. The host records the exact decision in the same step. A repeated
acceptance or a query can read it after the view, peer slot or vehicle is gone.
Only that decision releases the guest's hold or credits a take.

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
