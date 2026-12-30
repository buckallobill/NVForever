# Does an additive light beam fade by its vertex alpha when its shader flag is clear?

Priority: P2
Needs: the original without mods or extender plugins, Lonesome Road for the first place; a
person at the keyboard or an unattended job; screenshots. The second place also needs the mod
MAC-10 (Nexus Mods, New Vegas, mod 83815), alone.
Spec: #8837; [nif.md](../../spec-notes/nif.md) §6 "Vertex colours"

NVForever now [hypothesis]: yes. An unlit shape that adds SRC_ALPHA / ONE, has a view-angle
falloff and stores a clean gradient of vertex alphas is drawn by it without Vertex_Alpha (bit 3)
(nvf-assets nif_spawn.rs `additive_beam_fade`).

In the original:

1. Unmodded: any placed light crack of Lonesome Road
   (`meshes\nvdlc04\effects\nvdlc04lightcracks.nif`, flags 0xA2000140, vertex alpha 0 to 0.25),
   and an electric arc (`meshes\effects\ambient\fxelectricarc01.nif`, flags 0x82000140). Say
   whether the crack's light is a faint haze that dies away or a bright sheet with a hard edge,
   and whether the arc's sheet fades at its ends.
2. With MAC-10's `meshes\scol\freesidelightbeam.nif`: a Freeside street lamp at 22:00, from the
   ground beside it. Then the same with the base game's mesh. Say whether the two beams look the
   same.

A hard edge in either means the flag counts, and the rule should go.

Partial answer (1) [observed 2026-12-28]: both fade with the flag clear. Conditions and details:
nif.md §6 "Vertex colours". xNVSE and two plugins were loaded, so "without extender plugins" was
not met. Open: 2, and the plasma weapons (`weapons\2handrifle\plasmarifle.nif`), the missile's
flame (`projectiles\mlprojectile.nif`) and the other shapes of the census.

The light crack's thin beams (`NVDLC04LightCracks:2`, blended SRC_ALPHA / INV_SRC_ALPHA, the same
flags) fade there too, and so do those of `nvdlc04lightcracks02.nif` in NVDLC04RoadHQ [observed
2026-12-30]; nif.md, the same section, "blended light beams". Open: the blended shapes without a
texture (`nvdlc04_silokit-windowfalloff.nif`), which NVForever draws without their vertex alpha.
