# Does Jason Bright reach the rocket pad if the player goes below first?

Priority: P2
Needs: a save just before the exodus with Jason Bright still in `RocketLabTop` and the basement route open, a person at the keyboard
Spec: #8646, [dialogue.md](../../spec-notes/dialogue.md) §5.1 and [packages.md](../../spec-notes/packages.md) §11

In the solo NVForever run reported in #8730, the player stayed upstairs for the
exodus and then went down. Jason Bright reached the pad and finished
`JasonBrightSpeech1` [observed: #8730 solo run on `1730be4f9f`]. If the player goes
down first, Jason Bright is expected to stall while his upstairs cell is unloaded
[hypothesis: No Low Level Processing rule in packages.md §3].

The trigger at the top-floor exit (`REPCONTopIntercomTrigger`, REFR `0x000CD683`,
SCPT `0x000CE1BB`) moves Jason Bright to the basement marker `0x0008D47A`. It moves
other ghouls to `0x000CE1B1`. It moves Chris Haversam to `0x000CE1C5` and disables
that reference [observed: FalloutNV.esm, record and script inspection in packages.md
§11 via fnvtool].

1. In the original game, go through the basement door (`0x000840AC`) ahead of
   Jason Bright and wait at the rocket pad. Record whether the ghouls and Jason Bright
   arrive, whether the speech plays, and what movement or package activity precedes it.
2. Reload and stay in `RocketLabTop` through the exodus before going downstairs.
   Record the same observations and compare the two routes.
