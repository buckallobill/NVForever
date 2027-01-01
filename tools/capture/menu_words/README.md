# The words on the original's menus and prompts

The jobs behind "The screens still missing" in
[screen-strings-observed.md](../../../docs/spec-notes/screen-strings-observed.md) (#8362) and the
key hints' place in [wait-menu.md](../../../docs/spec-notes/wait-menu.md) (#11152), run on
2026-12-31. `python make_job.py <folder>` writes them:

| Job | What it opens |
|---|---|
| `menus7` | the wait, sleep, name, container, crafting, barter and repair menus |
| `screens` | hacking, crippled limbs on the Status page, V.A.T.S. |
| `screens2` | the quantity box, an empty effects list, a terminal hacked until it locks |
| `screens3` | the prompt over sixteen objects, the map, Caravan's stakes and deck |
| `screens4` | a Caravan game |

- The words are read off the screenshots, which stay private; nothing is read from the program.
- The clicks are at fixed points of a 1280 x 720 window, and the player has to face east on flat
  ground with nothing in front of them.
- `menus7`'s quantity and crafting steps open nothing; the box comes from `screens2`.
- The original: Steam's 1.4.0.525 with its DLC, xNVSE 6.4.9 and JIP LN NVSE 57.30. The jobs empty
  the player's bags and hurt them: use a save you do not keep. Copy a written `.steps.json` where
  the capture plugin looks for its jobs ([../README.md](../README.md)).
