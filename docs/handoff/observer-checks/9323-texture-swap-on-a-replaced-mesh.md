# Does a texture swap follow the index onto a replaced outfit mesh, skin included?

Priority: P3
Needs: a body replacer whose RobCo jumpsuit (`armor\robcojumpsuit\outfitf.nif`) has its shapes in
another order than the original's; screenshots; no particular save
Spec: #9323, [texture-swaps.md](../../spec-notes/texture-swaps.md) §2 "A list made for another mesh"

An outfit's texture swap names shapes by name and index. On the original's meshes the index
decides [observed, texture-swaps.md §2]. A player's replaced mesh had a `Skin` shape at one of
the indices, and NVForever painted the forearms with the jumpsuit. Ours since #9323: when an
entry would put clothes on a skin shape of another name, the list goes by name first and clothes
never go on skin [hypothesis: made to look right, not seen in the original].

First, without the original: `fnvtool world alt-textures <Data> FalloutNV.esm`, then the other
masters. `summary.lists_for_another_mesh` should be 0. A record counted there is one of the
game's own that the new rule changes: report its EditorID and entries.

Then, in the original with the replacer installed and no other change:

1. Open the replaced mesh in NifSkope: write down its shapes in the tree's order (depth first,
   from 0), and which have the shader type SHADER_SKIN.
2. Put `OutfitJumpsuitRedRacer` on a female character. Screenshot the forearms, neck and suit
   from the front and the side.
3. The same in NVForever, with the log's `texture swap` line for the mesh.

Report, shape by shape, whether the original gave it the jumpsuit's texture. If it paints the
skin too, it goes by index alone; whether to keep our rule is then the owner's choice.
