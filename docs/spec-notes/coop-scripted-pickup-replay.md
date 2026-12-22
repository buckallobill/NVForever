# Script-created pickups in co-op

- [documented] PlaceAtMe creates one stack for an inventory item. New references start with player_drop false (crates/fnv-game/src/functions/objects.rs, PlaceAtMe and crates/fnv-sim/src/world.rs, put_new). A death weapon records dropped_by (drop_death_weapon).
- [documented] At a387cb135d, world_values in engine/nvforever/src/coop/replication.rs sends neither Item nor Exists for an ordinary dynamic pickup. Enabled and Place require a local reference. guest_side only reports references it has.
- [design] Negotiate Pickup revision 1 independently per link. Send component 12 first on the ordered reliable changes stream so creation precedes flags, movement and the sync reply. Its fields are base u32, count i32, cell u32, position and rotation (three finite f32 each), little endian. Keep count and cell in the digest, ignore settling. Without agreement use the previous components and digest.
- [design] Create a plain dynamic item or correct the count of a matching ordinary stack. Skip conflicting IDs, including later changes for those IDs, until a compatible replay. The usual Enabled rule owns deletion. Keep player drops on Item and omit private death weapons.
- [hypothesis] A late guest should see one stack of three and a shared claim should remove it for both players. A two-player run is pending.
