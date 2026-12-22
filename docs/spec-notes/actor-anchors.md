# Actor anchors

[design] An attachment owns a temporary seat. The host resolves a reference, a mod-owned rig after joint overrides and IK, or an occupied vehicle slot. The actor's feet follow the transformed offset each frame. The ordinary seat hold suspends player movement. Camera damping acts only on the view.

[design] Commands commit with the mod transaction. Detach, release, loss of the anchor and owner retirement release the seat. The engine probes for walkable dry ground with capsule clearance and reports the actual exit in a queued event. A requested throw uses the game's knockdown and recovery. Co-op sends resolved poses without sharing local handle tokens.
