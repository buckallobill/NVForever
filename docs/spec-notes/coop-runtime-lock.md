# Co-op lock replay

[documented] Script Lock can add a lock. Unlock keeps the record. A door with no lock of
its own reads the lock on its teleport destination, even across cells. See
`crates/fnv-game/src/functions/refs.rs` (lock, unlock) and `crates/fnv-sim/src/world.rs`
(lock, unlock, lock_source, own_lock_of). Terminals use a separate script path.

[documented] The guest compares nearby references with runtime state. The host can
resend a whole reference from placement alone. See `engine/nvforever/src/coop/replication.rs`
(guest_side, host_digest, guest_changes, world_values). The wire already carries presence,
locked state and level in `engine/nvf-coop/src/repl.rs` (Value::Lock).

[design] Also compare a nearby door that reads a runtime lock on its far partner,
even if nobody touched the nearby door. Follow the nearby door's link, which need
not lead back. Compare the near door once and leave the distant cell out of scope.

[design] A full door or container reply includes absence when the host has no lock.
Omission and absence compare equal. A present unlocked lock still counts, including
its level. Keep the ordinary first sweep quiet for an unchanged lockless placement.

[design] On receipt, remove a guest-only lock and any partner lock it exposed.
For a present lock, copy the state and level even if unlocked. A different locked value goes on
the named door. An unlock follows the existing source. Keep the key of the record
being updated. Advance the lock serial only for records that change.
Script commands and solo play keep their usual behaviour.
