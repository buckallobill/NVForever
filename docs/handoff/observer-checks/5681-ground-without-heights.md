# Where is the ground in a cell whose LAND has no heights?

Priority: P2
Needs: unattended is enough (console `setpos`, `getpos z`, screenshots); no particular save
Spec: #5681, [world.md](../../spec-notes/world.md) §3 "A LAND without VHGT"

407 of FalloutNV.esm's LANDs have no heights (`VHGT`), mostly in the small worldspaces
(Freeside, Gomorrah, Boulder City, GreenhouseWorld01) [observed: `fnvtool esm survey`].
Ours since #5681: such a LAND is flat at its worldspace's default land height (`DNAM`),
its normals straight up [hypothesis].

1. In GreenhouseWorld01, stand inside a Sharecropper Farms greenhouse over the cell
   (-1, -2) (e.g. `player.setpos x -700`, `player.setpos y -8100` there). Note the
   player's z and whether textured ground is drawn under the racks. Ours: z 1000, the
   default land height.
2. In FreesideWorld, stand at the edge of a cell without heights (e.g. (-5, -3)). Note
   the ground's z and its look.

Report the z values and a screenshot of each spot.

## Answer, 2026-12-06 (partial: heights only)

[observed: capture o36a_ground_5681, unattended, save nvfstrip] FreesideWorld (−5, −3): the
player dropped from z 3000 at the cell's centre (−18432, −10240) and 60 units inside its
east and north edges came to rest at z 1003.8 each time. GreenhouseWorld01: `cow
GreenhouseWorld01 −1 −2` put the player at (−647, −6011, 1003.4); drops from z 3000 at
(−700, −8100), (−2048, −6144) and (−3500, −4500) landed on the greenhouse's structures
(z 1205, 2628, 2625). Both worlds' default land height (DNAM) is 1000, so the ground is
there, as NVForever has it. Still open: whether textured ground is drawn (the
screenshots were black: the window was not in front). Needs a run with the window in
front.

## Second try, 2026-12-09 (screenshots failed again)

[observed: capture o37e_ground_shots_5681, save nvfstrip] The heights came out the same:
GreenhouseWorld01 arrival z 1003.3, FreesideWorld (−5, −3) at the centre and 60 units inside the
east edge z 1003.8. All eight screenshots (level and looking down, at each spot) failed with
"StretchBlt failed", although a helper kept the game window in front for the whole run. The
textured-ground part needs a person at the keyboard or another way of taking the picture
(a desktop recording).
