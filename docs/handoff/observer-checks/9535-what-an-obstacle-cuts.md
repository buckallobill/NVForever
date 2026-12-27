# What of an Obstacle cuts the navmesh: its bounds or its collision, and does a wreck still cut?

Priority: P2
Needs: the base game and a job script, unattended. Step 4 needs Tale of Two Wastelands and a save on Liberty Prime's march (MQ11).
Spec: #9535; [navmesh.md §4c](../../spec-notes/navmesh.md); `crates/fnv-nav/src/obstacles.rs` (`fit_obstacles`)

**Partly answered** (2026-12-26, captures p85a_obstacle_cut_9535 and p85b_obstacle_wreck_9535) [observed]: steps 1 and 2, and of step 3 the whole and the disabled one; the results are in navmesh.md §4c. The original cuts less than the object bounds and less than a box round the collision, and walks towards a place on cut ground. Open: the wreck of step 3 (the NPC walked straight past, but the last hit had moved it: log its position before and after), and step 4.

NVForever now: an obstacle that comes and goes cuts the triangles under each solid part of its model with less than 128 units of room under it, never wider than its object bounds [design; for this vertibird its hull, 218 units to each side, which fits the 250 to 300 units people keep]. It cuts while it is enabled, destroyed or not. A Travel package whose own place an obstacle closes in brings the actor to the nearest open ground within 512 units, where it stands with the package not done until the way opens [design].

In the original, with the vertibird base 0x000AC3AE of FalloutNV.esm (Obstacle flag; bounds 626 units to each side, collision to 408; four destruction stages), placed on open, flat navmesh:

1. Send an NPC by a Travel package along a line past the vertibird that runs under a rotor tip, 500 units to the side of its middle: sample `GetPos` every game loop. Does it walk straight on (cut by the collision) or go round the tip (cut by the bounds)?
2. Send it to a marker under the middle: how near does it stop, does the package end, and what does `GetCurrentAIPackage` say then?
3. Send it to a point straight behind the vertibird while it is whole, after its Destroy stage (`GetDestructionStage`) and after it is disabled: does it go round in each case?
4. On the march, from stage 22 on: how far from his marker does Liberty Prime stop to shoot the third vertibird (Fallout3.esm local 0x088AF0), and by which side does he pass the one at the bridge's end (local 0x079FD1)?

A vertibird placed by `PlaceAtMe` may not cut at all where one that was placed and disabled does; if so, say it, and use a placed one that a script enables.
