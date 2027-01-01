# Co-op far-hit geometry

[design] A host-simulated far fight has no collision contact for the hit. The
host uses the latest eligible guest sample's feet as the point and the unit
vector from the attacker's feet to that point as the incoming direction. The
existing co-op hit message carries geometry as a pair. Where there is no unit
direction, such as when the feet coincide, the message omits the pair.

[design] A sample marked as loading is out of play for far targeting. The
guest becomes eligible again when it has a stand-in and sends a non-loading
sample, provided it is connected and up. The host acts on the latest sample it
has received: a hit sent before the loading sample arrived is not taken back.

[design] The host judges a far fight in the world that is played
(`SimState::world`, swapped in with `script::with_world`), as script runs do.
Between script runs the game holds a stand-in world that knows only what the
plugins place: an actor a script made is missing from it, and one a script
enabled is still disabled there, so neither would start a fight with a guest.
What an `ITR:OnPreStartCombat` handler changes in the world is kept.

[design] The receiving game supplies the geometry to the existing hit record and records
the point for Get3DDistanceFromHitToNiNode before applying a remote player hit.
A remote player hit without geometry clears the point of the hit before it.
Both drawn NPC attacks and relayed hits on the player skip the NPC ragdoll push.
The debug diagnostic reports relayed player hits.
