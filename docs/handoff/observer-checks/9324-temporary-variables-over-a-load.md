# Do JIP's temporary (`*`) variables outlast a load within one run of the game?

Priority: P2
Needs: a save that loads, JIP LN NVSE, unattended (two loads in one run, no new save).
Spec: #9324; docs/spec-notes/jip-variable-stores.md §1, docs/spec-notes/ext-save.md §7

NVForever now: they do, until the game is quit [documented: GECK wiki, *Auxiliary Variables*, through a web search's extract], for those set at the main menu before the load; those set during play are lost when a save is loaded, as that starts the program anew. The save-set and save-read runs of 2026-10-26 were two runs of the game, so they do not answer this.

In the original, in one run:

1. Load the save. Set `*` names on the player: `AuxVarSetFlt`, `AuxVarSetStr` and `AuxVarSetRef`, a `RefMapSetFlt` map and a ShowOff auxiliary string map (the `AuxStringMapArray…` functions); and a plain name of each beside it.
2. Read them back, then load the same save again without quitting (console `load <name>`).
3. Read all of them again.
4. If it can be had: a script that runs at the main menu (a quest's MenuMode block at `GetGameRestarted`) sets a `*` name; read it after the first load.

Report each value at 2, 3 and 4. The plain names should be back to what the save holds at 3, which shows that the load took place.
