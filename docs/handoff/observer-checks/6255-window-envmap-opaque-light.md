# Does an opaque window-flagged surface's reflection dim with the room's light?

Priority: P3
Needs: any save that can reach Primm; a person at the keyboard (interior captures fail in
the capture setup); screenshots at the same spot and hour as NVForever's frame
Spec: #6255 (docs/spec-notes/nif.md §6 "Environment maps on other shapes", Light;
`engine/nvf-assets/src/env_map.rs` `EnvAids::light_for`)

The cashier cage of the Vikki and Vance casino (cell `VikkiAndVance`, 0x000D7845) has a
counter of five `DinerCounterMid01` references (0x000D78A7-0x000D78AB, x 1003, y 3771 to
4283, z 7296) with `DinerCounterCap01`/`Cap02` at the ends [observed: `fnvtool world refs`].
Its model `furniture\dinercounter01.nif` is opaque (no NiAlphaProperty) and its shader sets
both Environment_Mapping (bit 7) and Window_Environment_Mapping (bit 21), cube
`textures\effects\ShinyBright_e.dds`, mask `DinerTable01_m.dds`, scale 1.0 [observed:
`fnvtool nif decode`]. #2462 drew window-flagged reflections unscaled by light, a rule made
for glass panes; on this counter it read as a glow in the dim room (player report, 0.9.2).
Ours since #6255: a window-flagged shape that is not blended is scaled by the scene light
(the cell's ambient plus directional colour), like the env-mapped shapes without the flag;
since #8583 blended glass (the Camp McCarran interrogation window) is scaled by it too
(observer check `8583-blended-window-envmap-light.md`) [hypothesis].

In the original, stand in the casino east of the counter (about x 1260, y 4027) facing west
at its front, and screenshot it; then do the same from the same spot in NVForever (smoke
`window-envmap-opaque-vikki-vance` saves `window_envmap_counter.png`). Report:

- whether the counter front looks brighter than the walls and floor around it, or as dim
  as the room with a few faint streaks;
- whether its streaks stay in place as you step sideways (the reflection) and how bright
  they are next to NVForever's;
- for contrast, the Camp McCarran interrogation window (`CampMCTermInt02`, reference
  000FB2F4) from its dark side: whether its pane's streaks show there at all, and how
  bright next to the room (NVForever scales glass by the cell's light since #8583).
