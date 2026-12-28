# Does a creature flagged "Can't Open Doors" open a shut hinged door?

Priority: P2
Needs: a save outdoors near a hinged gate or an unlocked hinged door, unattended or a person
at the keyboard, xNVSE with JIP LN for the samples; for step 4 Tale of Two Wastelands.
Spec: #10153; docs/spec-notes/packages.md §7.1.

**What NVForever does now.** Such a creature (brahmin, geckos, night stalkers, ...) uses no
load door, never opens a shut door that opens in place, and finds no way through one; it
passes one that stands open [design]. Before #10153 it opened hinged doors as anyone does,
and the behemoth of TTW's Evergreen Mills let itself out of its cage.

**In the original.**
1. Shut an unlocked hinged gate that is the only way between two places (the chain-link gate
   by Novac's motel, if it has a shut state). Put a flagged creature on one side
   (`PlaceAtMe` a gecko) and set it on the player, who stands on the other side. Does it open
   the gate, stop at it, go another way, or stay where it is? Sample its position and the
   gate's `GetOpenState` for 30 s.
2. The same with a creature without the flag (check `GetActorBaseFlagsHigh`), for comparison.
3. The gate open: does the flagged one walk through?
4. TTW, Evergreen Mills: stand in sight of the cage for 60 s and do nothing. Does the behemoth
   stay inside, and does it walk up to the gate? Then shoot the generator: who opens the gate,
   and how long after?

Report: for each, whether the gate opened and through whom, and where the creature stood.
