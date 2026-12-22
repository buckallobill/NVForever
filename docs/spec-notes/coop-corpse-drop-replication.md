# Searching a body for a shared weapon

- [documented] The host creates a loose weapon linked to the dead actor. A guest that saw the weapon in hand can remove its own unit at death. See `engine/nvf-play/src/combat.rs` and `World::drop_death_weapon` in `crates/fnv-sim/src/world.rs`.
- [documented] The full menu adds one row per enabled, untaken reference linked to the holder. The row picks up that reference. Ordinary inventory can contain other units of the same type. See `World::dropped_beside` and `engine/nvf-play/src/menu/model.rs` (`add_dropped_beside`, `TakeAll`).
- [design] Item Transfers revision 2 carries the actor reference as a little-endian u32 after ItemData in each reliable Item, zero for no link. Include it in the digest and replace the link on every correction. Both peers must understand the record boundary (see `docs/design/coop-net-core.md`).
- [design] Refresh an open search if a changed reference belongs to that body now or was listed there before. Leave ordinary inventory alone, including on late join. Use the existing loose pickup and host decision.
