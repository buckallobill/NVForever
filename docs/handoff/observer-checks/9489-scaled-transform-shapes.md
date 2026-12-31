# Does a scale of 1/7 in a transform shape's matrix shrink the collision under it?

Priority: P2
Needs: unattended. Step 3: Tale of Two Wastelands. Step 4: any save with Dead Money loaded.
Spec: #9489; [collision.md](../../spec-notes/collision.md) §3 (Transform matrices)

**Steps 1 and 2 are answered** [observed: xNVSE capture 2026-12-30, jobs
p215_higgs_fences_9489 and p215c_higgs_fences_map_9489]: no. The fences xx00C9BB and
xx00C9BC in `NVDLC03Higgs` hold a player coming from the west 99.5 and about 99 units from
their line, and not with the fences disabled: the second box is there, unscaled. Stops along
xx00C9BB from the west: 25.5 units off at 300 south of its middle, 104.1 at 200 south, 99.5
at the middle, 92.5 at 300 north. That is a box at 183.99°, not at the 190° the matrix
holds (89.4, 97.8, 114.1, 138.7).

NVForever now: the scale is dropped, and the 3×3 is turned into a quaternion with the scale
still in it, then normalised. This fits all 80 stops to 0.41 units (about 45 of them,
at a thin unseen wall behind the fence, show only that no box is there; the box's height was
not measured); that the original does
it for other matrices is [hypothesis].

Open:

3. `TranquilityLane`, no quest needed: put the player at (1850, 3425, -1890) and (1900, 3525,
   -1890). Do the feet come to rest near z -1911, in the air, or on the ground near -1985?
   On the ground is what steps 1 and 2 lead to expect. Then walk east from (1865, 3492) for
   3 s: is the player held? The lane's swings (`TranqPlaygroundSwings`), which the player
   also meets there, were not measured either.
4. A matrix with a trace above 0. `nvdlc01_smrestaurant_galwall03.nif` holds a turn of 90°
   and has its collision only as a wall 11 units thick, 256 to 320 units above its origin.
   No plugin places it: place a static with that model by a test plugin on level ground,
   turned by 0°, and drop the player from 380 units above its origin at (-100, -121) and
   at (40, -42) from it. Caught at about 320 at the first and not at the second: the
   stored 90° counts (the visible wall is there). The other way round: the 28° of the
   quaternion.

Report the feet every 0.25 s for each step.
