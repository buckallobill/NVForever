# Does the original draw a posed skinned clutter object lying with its bones?

Priority: P3
Needs: no particular save; `coc` to a cell with a gory corpse part; screenshots
Spec: #8961, [dead-on-spawn.md](../../spec-notes/dead-on-spawn.md) §5.5

`meshes\clutter\skeleton\gorycorpseparts.nif` is one skinned shape on the model's root,
bound to two bone nodes (`Spine01`, `Spine02`) that each carry a body; its file pose
stands it upright [observed: `fnvtool nif decode`]. A reference of it with an
`XRGD` "Ragdoll Bones" stores the bodies lying on their side (Fallout3.esm 0x000C1968 in
Seward Square) [observed: `fnvtool world posed-clutter`]. Ours since #8961: the skin
is drawn from the posed bones, so the torso lies where its collision lies [design].

1. **A gory torso.** FalloutNV.esm has 5 `gorycorpseparts.nif` and 7
   `gorycorpseparts02.nif` references [observed: `fnvtool world posed-clutter`]. At one of them, before
   touching it, screenshot it from the side and from above. Is it lying on the ground,
   upright, or somewhere else? Does it move when first touched (a sign the drawing and
   the collision disagreed)?
2. **A soft toy or mop.** Same for a posed teddy bear or flat mop, if one is near.

Record what is seen without reading a rule into it; compare afterwards with NVForever at
the same spot (its log line `clutter pose: 0x… : N skinned shape(s) drawn from the posed
bones`).
