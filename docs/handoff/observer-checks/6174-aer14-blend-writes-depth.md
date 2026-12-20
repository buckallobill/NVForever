# Does the original write depth for a blended shape whose shader asks for it (the AER14 Prototype)?

Priority: P3
Needs: any save; a person at the keyboard or an unattended run with the console; screenshots in first and third person, close up, with the rifle turned so its body overlaps itself.
Spec: #6174; docs/spec-notes/nif.md §6, "Solid shapes that blend"

NVForever now: a lit blended shape (SRC_ALPHA / INV_SRC_ALPHA) whose shader sets `ZBuffer_Write` (BSShaderFlags2 bit 0), that has a plain environment map and a texture nearly all solid writes its depth while it blends, so its near side hides its far side (`nif_spawn::blend_writes_depth`) [hypothesis that the original does the same; its shader asks for it]. The AER14 Prototype (`WeapLaserRifleUnique`, 001479B3; `weapons\2handrifle\laserrifleUnique.nif`, shape `LaserRifle:0`, NiAlphaProperty flags 4333) is such a shape [observed: fnvtool nif decode]. Before #6174 it wrote no depth and drew see-through [observed: player report R-SGWR8VH2].

In the original:

1. `player.additem 001479B3 1`, equip it, draw it. In first person, look so the rifle's body is in view; take a screenshot.
2. Switch to third person, turn the camera so the rifle is seen from the side and from above; take screenshots.
3. Drop it (`player.drop 001479B3 1`) and look at it on the ground from a few sides.

Report: whether the rifle's far side ever shows through its near side, and whether any part of it is see-through at all (its texture's alpha is below 224 of 255 in about 0.7 % of its texels).
