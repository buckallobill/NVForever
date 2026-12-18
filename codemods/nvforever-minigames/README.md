# NVForever Minigames

First-party package proposal for Azza (#6540). Ship this directory under
`codemods/` beside the executable. Settings → Code Mods switches it off for
the next session. Both co-op players need it enabled and the host needs
Extra Co-op Games. Solo play needs no extra setting.

Darts is inspired by Luke2172's Dart Boards Of The Mojave (Nexus 100118)
([original](https://www.nexusmods.com/newvegas/mods/100118)). No Nexus install is required.

Drop the original Blender export at `assets/dartboard.glb`. Registration works
before the export arrives. Align the bull with the reference origin in X/Z,
the playing surface at game-local Y = 1.1, and the double ring at radius 11.5.
Local +Y goes into the wall. The engine handles the translated prompt and play.

All six placements are estimates. Visit each interior and check the
`darts placement` log for backing and throw clearance. Inspect the floor,
camera, furniture and door traffic too. Keep one board per vanilla cell.
