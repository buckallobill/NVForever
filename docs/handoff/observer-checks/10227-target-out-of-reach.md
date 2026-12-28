# What does a melee creature do when it cannot reach its target?

Priority: P2
Needs: the original with xNVSE, any save with a flat place beside a roof or a rock, unattended
Spec: #10227, [combat-ai.md](../../design/combat-ai.md) §24

Ours [design]: a melee fighter that finds no way to its target twice in a row turns to an
enemy it can reach, first of all one that hit it within 10 s; with none it hides.

1. A gecko and a large creature (one at a time) are set on a target on a roof they have no way
   to, with nobody else near.
2. The same, with a second enemy standing on the ground 200 and 800 units from the creature,
   which does not attack it.
3. The same, with that second enemy hitting the creature.

Five trials each. Report for each GetCombatTarget, GetTargetUnreachable, the distance to both
enemies and whether the creature moves, every 0.5 s for 30 s, and, once the first target is
put back on the ground, how soon the creature goes back to it.
