# From how far, and through what, does a Dialogue package at the player open its talk?

Priority: P2
Needs: a save on Come Fly With Me (VMS01, stage 15) with Chris Haversam (0x000840C8) not met, base game; unattended for 1 and 2, a person at the keyboard for 3.
Spec: #10301; [packages.md](../../spec-notes/packages.md) §3 (Dialogue packages)

Known: with the player put at the arrival point of `RocketLabTop`, he talks from 371 units away behind a wall, without a walk, within his package's target distance [observed: p146_chris_after_both_intercoms_10301].

NVForever now: within the target distance but with something solid between, he walks up and greets once the line is clear [owner statement 2026-10-23]; farther away he walks up to within the distance [documented: GECK wiki, Dialogue Package].

1. The same start with Chris moved to 700, 1,000 and 1,600 units from the player, in the same cell. Does he walk up? How far is he, and is there a clear line, when the dialogue opens?
2. Davison (REPCONDavisonDialogPackage) with his door closed, and Harland (REPCONHarlandDialogPackage) with a wall between, the player inside the trigger location. Does either open the dialogue?
3. By hand, through both intercoms and the unlocked door: does he start talking as the player comes in, and does he ever come out through the door before that?

Report package, procedure, distance and line of sight every 0.25 s until the dialogue opens, and the line said.
