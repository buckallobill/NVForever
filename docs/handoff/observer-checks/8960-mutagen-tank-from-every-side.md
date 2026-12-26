# Does the original draw the Marigold Station mutagen tank solid from every side?

Priority: P3
Needs: Tale of Two Wastelands on the original (or Fallout 3 itself, the same mesh and texture); a save at or near Marigold Station; a person at the keyboard; screenshots of the tank from the north, east, south and west.
Spec: #8960; docs/spec-notes/nif.md §6, "Solid shapes that blend"; docs/design/volumetric-medium.md, "Solid cores of blended shapes"

NVForever now: a lit blended shape (SRC_ALPHA / INV_SRC_ALPHA) whose shader sets `ZBuffer_Write`, with no environment map, whose texture has three quarters or more of its texels at 250 of 255 or above (`SolidTexels::Surface` or `Whole`) is drawn a second time as a cut-out at alpha 0.88 that writes depth, at all times, indoors too, so its near side hides its far side and only the texels below 0.88 stay see-through [engineering choice; that the original writes depth there is a hypothesis, its shader asks for it]. The mutagen tank (REFR 0002E2B9, ACTI `MS04MutagenTank` 0002E2B8, `meshes\clutter\questitems\ms04mutagentank01.nif`, one shape `Mutagen01:0`, NiAlphaProperty flags 4333, threshold 0, shader_flags_2 1; `MS04Mutagen01.dds` with 87.9 % of its texels at 250 or above) is such a shape [observed: fnvtool nif decode and the texture's counts, #8960]. Before #8960 it had that core only under the volumetric light, never indoors, and drew like milky glass from the north and solid from the east [observed: player report on 0.10.0, two screenshots].

In the original:

1. Go to Marigold Station's `MarigoldStation02` "Queen Ant's Hatchery" (Fallout3.esm CELL 00031043; in TTW its FormID is under TTW's load order index). In TTW: `coc` to its editor ID if the console finds it, else walk in.
2. Find the tank at about (-2235, -535, -134). Take a screenshot from each of the four sides at about 2 m, and one from above.
3. Note the two gel tubes on top (`MS04MutagenGelGreen` 0002E2C1 / 0002E2BB) in the same screenshots.

Report: whether the tank's metal box ever shows its inner panels or what is behind it from any side, which parts are see-through (only the tubes' glass, or more), and whether the green gel looks the same from every side.
