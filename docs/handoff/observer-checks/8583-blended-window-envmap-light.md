# Does a blended window-flagged reflection dim with the room's light?

Priority: P3
Needs: a save that can reach the Camp McCarran terminal building; a person at the keyboard
(interior captures fail in the capture setup); screenshots at the same spot as NVForever's
frame
Spec: #8583 (docs/spec-notes/nif.md §6 "Environment maps on other shapes", Light;
`engine/nvf-assets/src/env_map.rs` `EnvAids::light_for`)

Two blended shapes with Environment_Mapping (bit 7) and Window_Environment_Mapping (bit 21)
were reported glowing in dim interiors [observed: player reports, issue #8583]:

- the beer bottle `clutter\food\beerbottle01.nif` (base 0x00015197 Beer; reference
  0x00108746 in interior cell 0x00106185): one shape, shader flags 0x82200181,
  NiAlphaProperty 4333 (blend), slot 4 `textures\effects\Bronze_e.dds`,
  `environment_map_scale` 0.8, black emissive colour [observed: `fnvtool nif decode`];
- the escalator glass of `CampMCTermInt02`, `nv_mccarran_terminalint02_esc1.nif` and
  `esc2.nif`, shape `Escelator0x:12`: flags 0x82200089, NiAlphaProperty 4333,
  `textures\effects\ShinyBright_e.dds` at 1.0 [observed: `fnvtool nif decode`].

#2462 drew blended window reflections unscaled by light, so a nearly clear pane shows from
both sides; #6255 scaled the opaque window-flagged shapes by the scene light. Ours since
#8583: blended window shapes are scaled by the scene light too (the cell's ambient plus
directional colour, without N·L or point lights), still added over the blend; the
received-light and Fresnel weight of the shapes without the window flag stays off for them
[hypothesis].

In the original:

- in `CampMCTermInt02`, stand at the foot of an escalator and screenshot its glass side
  panel; then the same from the same spot in NVForever. Report whether the panel looks
  brighter than the walls and floor around it (a flat sheet of reflection) or as dim as
  the room with faint streaks;
- in the same cell, the interrogation window (reference 000FB2F4) from its dark side
  (`player.setpos x 112`, `y 1700`, `z 18672`, facing south; smoke
  `glass-mccarran-interrogation` saves `glass_mccarran_north.png`): whether its streaks
  show at all and how bright next to the room's lit surfaces;
- any beer bottle on a shelf in a dim interior (for example the reference 0x00108746):
  whether its bronze sheen is brighter than the shelf under it.

A panel and a bottle as dim as the room agree with ours. A pane on its dark side that shows
no streaks at all would say the original weights glass by the light the surface itself
receives (N·L), not by the cell's light; one as bright as before #8583 in a dark room would
say glass is unscaled after all and the bottle needs another rule.
