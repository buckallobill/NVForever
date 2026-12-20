# What colour is the blood a shot leaves on walls and floors?

Priority: P2
Needs: any save in Goodsprings at noon; a person at the keyboard; close screenshots
Spec: #5447 (docs/spec-notes/impact-decals.md §2, `engine/nvforever/src/decals.rs` `decal_tint`)

The blood behind a shot human uses `BloodSpoutRedData` (IPCT 0x0002ED48): texture set
`DecalBloodSplatter01` (`Decals\FXBloodSplatterDecals01.dds`, grey 38 to 74 where opaque,
median 49), DODT colour (170, 0, 4), shininess 300 [observed: the masters and the texture].
Ants and bugs use the same texture with near-white colours (255, 245, 176; 241, 255, 193).
A plain multiply of texture and colour gives a near-black red, and grey for the insects.
Ours since #6939: the texture is read as shading up to its brightest opaque grey (74), which
shows the DODT colour itself; the median texel shows the human blood at about (118, 0, 3) in
sRGB before lighting (#5447 had the median show (170, 0, 4), reported too bright) [design].

In the original, shoot Easy Pete (or any human) on the Prospector Saloon's porch so the
blood lands on the wall and floor behind him, and screenshot it close (within 150 units)
from two angles. Do the same with a giant ant (ant blood). Report:

- the blood's colour on the wall and floor: bright red, dark red or near black, and the
  ant blood's colour;
- whether its look changes with the camera angle (a shine that moves with the view).
