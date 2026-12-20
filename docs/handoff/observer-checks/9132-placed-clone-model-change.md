# Does SetModelPath on a placed temporary clone change the reference already placed?

Priority: P3
Needs: any save (Doc Mitchell's house in Goodsprings); xNVSE; a script or console batch
that can run `TempCloneForm`, `SetModelPath`, `PlaceAtMe`; screenshots; unattended
Spec: #9132, [temporary-scene-bases.md](../../spec-notes/temporary-scene-bases.md)
"Model change on a placed clone"

B42 Loot/Interact places one `TempCloneForm` clone again after each `SetModelPathEx`
(#9132). Ours: a reference placed after the change draws the new model, and one placed
before keeps the model it was placed with (`fnv_sim::World::temporary_scene_placement`)
[hypothesis]. Probe w6d5_29 settled only the getter: it reads the new path after the change
[observed].

In the original: clone a static (`TempCloneForm`), `SetModelPath` it to a model A,
`player.PlaceAtMe` it, then `SetModelPath` the clone to a model B that looks different and
`player.PlaceAtMe` it again, a few units apart. Screenshot both references; then leave the
cell and come back (the first reference's 3D is loaded again) and screenshot once more.
Also print `GetModelPath` on both references.

Report which model each reference draws before and after the cell reload, and the two
printed paths.
