# Stock benchmark route validation

[design, #4973] The camera keys in
`engine/nvforever/src/benchmark/vanilla.toml` are authored viewpoints. The camera
travels at eye height with cubic easing along each straight segment. Conditions
and the report contract are in [benchmark mode](../design/benchmark-mode.md).

[documented] The existing [camera notes](camera.md) and [world notes](world.md)
describe the game axes, camera conventions, cells and terrain. The existing
`fnvtool` commands read the owning cells, authored placements, landscape height
maxima and nearby navmesh triangles directly from the supplied load order.

[observed] On 2026-11-28, the exterior keys were checked with `fnvtool world cells`
and `fnvtool world heights` on the base game master alone. Each exterior key
lies above the maximum stored terrain height for its cell. Samples spaced across
the segments met the same check. The Mojave route crosses six mapped cells.
`fnvtool nav near` in `GSProspectorSaloonInterior` put all three Saloon keys
roughly 69–75 game units above the neighboring navmesh vertices. This checks the
floor. Screenshots check foreground geometry, which can extend above the terrain
or around the navmesh.

[observed] Static NVForever captures from the stock install were reviewed from the
authored keys. They show the road below Doc Mitchell's hill, the Saloon exterior
and the Goodsprings horizon, the signs at Gomorrah, the Tops and Lucky 38, the
Freeside perimeter, the aisle behind the Saloon bar, and Hoover Dam's wall,
reservoir and canyon. Captures and source data stay outside the repository.

[observed] The TTW routes were authored against the TTW masters using the same
read-only `fnvtool world cells`, `world heights` and `world refs` queries.
The reviewed waypoint captures show Megaton from its crater rim, the Mall
facing the Capitol, and the Capital Wasteland route toward the Super-Duper Mart.
The TTW captures and load order remain external to the source tree.

[observed] The routes added in stock suite version 2 (#5421) were checked the same way on
`FalloutNV.esm` alone. `lake-mead-water`: sampled along its eased segments, it crosses
cells (14, 10), (14, 11), (15, 11), (15, 12) and (15, 13) of `WastelandNV`; their landscape
maxima (2040–2352, `fnvtool world heights`, 2026-12-04) lie under the water height 2600
those cells set (`fnvtool world cells`, 2026-12-02; `SLScavengerPlatform`'s XCLW by
`fnvtool esm decode`), and the eye stays at least 650 units over each maximum and 400 over
the water. `tops-casino` (`fnvtool world refs --cell TOPSCasino`): the first key stands
126 units over the raised entrance floor (a patrol marker at z 8144), the others 176–196
units over the gaming floor (tables at z 8063–8065); the route runs between the two table
columns, then east between the second hall's slot-machine rows, where the nearest object
standing above the floor is a slot stool 48 units from the path (the first draft of the
route passed 7 units from a slot machine there and was moved). `battle-goodsprings` arcs
over 20 s south of the fight, 9700–9750 high (about 1,250 over the ground of cell (-17, 1),
8336–8856 [observed: `fnvtool world heights`]), each key turned to the fight's centre
(-68375, 4800).

[observed: 2026-12-04, `--benchmark-screenshots` at 1280x720 on the dev PC] The last key
of `lake-mead-water` looks over open water with the shores and sky reflected, no shore in
the way; the last key of `tops-casino` stands over the gaming floor facing the stairs,
clear of tables and walls. `battle-goodsprings` first flew `goodsprings-day`'s keys: its
last frame showed no fighter, as the camera looked east while the fight stood north. The
arc above was shot at each key (custom files ending there): fighters in view at all three,
left of centre, centre, and right (some behind the Prospector Saloon's roof at the end).
