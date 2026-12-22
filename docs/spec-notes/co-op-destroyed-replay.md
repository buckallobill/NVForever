# Destroyed references when a guest joins or returns

[documented] At a387cb135d, `engine/nvforever/src/coop/replication.rs` (destroyed_changes and host_side) sends repairs only for flags known to that guest's shadow. A new stream starts with an empty shadow. The guest keeps its live game across a host load (`engine/nvforever/src/coop.rs`, host_event). A destroyed door loses both prompt and activation (`crates/fnv-game/src/game.rs`, activation_refused, and `engine/nvf-play/src/activate.rs`, lines 670 and 1186).

[design] Keep the old flags while waiting. Peers that agree on the optional destroyed list send the entire sorted set on the host's ordered stream at join, restart, sync request and whenever it changes. A page contains kind 0x19, the number of preceding IDs (little-endian u32), a final byte (0 or 1) and up to 248 little-endian u32 reference IDs. Only a final page at offset zero may have no IDs. Offset zero starts over. Later offsets must match the number staged so far. IDs must increase across the list.

[design] A refused page waits for queue space. A different set starts again at zero. Reset discards staged work, leaving live flags alone. Apply a complete list in one guest update once the solo game is kept and the script game exists. Clear only flags absent from it. An older peer still uses individual Destroyed changes. Silence on that stream cannot prove a repair.
