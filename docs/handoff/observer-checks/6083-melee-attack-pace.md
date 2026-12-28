# How often does a melee super mutant, deathclaw, gecko or molerat start an attack?

Priority: P2
Needs: the observer's capture plugin (GetAnimAction at 30 samples a second, as observer
check 244's radscorpion run); a god-mode player standing still; unattended
Spec: #6083, [combat-ai.md](../../design/combat-ai.md) §15.1,
[combat-rules.md](../../spec-notes/combat-rules.md) §10

Ours (since #6083): after a run of blows (one blow, or a combo of up to 3) a melee
fighter recovers for its combat style's Hold Timer before its next decision, then rolls
its attack chance as before [design]. So a super mutant with a Super Sledge
(CSSupermutantMelee) starts a new run 2.2-2.4 s after its last blow (its swing played out,
then the hold) instead of every 1.2 s; a deathclaw (CSDeathclaw), a gecko (CSNVGecko) and
a molerat (CSMolerat) likewise after their own clips and holds. The mutant's and the
deathclaw's attack rolls cannot fail; the gecko holds the shortest of the four, and the
molerat can hold the longest and fails its roll the most often [observed: FalloutNV.esm,
`fnvtool esm decode`]. Before, every melee fighter in reach decided every 1.2 s, and a
style whose roll cannot fail never held [observed: player
report R-6U2SY7BV, 0.9.1: a super mutant's 14 swings 1.14-1.35 s apart]. Observer check
244 measured radscorpions only: attack starts a median 2.0 s apart (least 1.28), the
attack action followed by GetAnimAction 4 for 0.44-1.10 s and a pause of 0.1-2.1 s that
we did not build [observed: capture run15b_b2, 2026-11-15].

In the original, against the standing player, about 20 s each, one at a time, record
the start time of each GetAnimAction 2 (attack) and how long actions 2 and 4 last:

1. a melee super mutant (`VSpawnTier4SupermutantMelee50` or any with a Super Sledge or
   a sledgehammer);
2. a deathclaw (`VSpawnTier4DeathclawMed50` or any);
3. a gecko (`VCrTier1GeckoSmall`);
4. a molerat (`VSpawnTier1MoleRatMed75` or any).

Report the gaps between attack starts (median and least), whether blows ever follow
each other without the action 4 pause (combos), and whether the pause after action 4
varies with the creature (the style's Hold Timer would make the deathclaw's and the
gecko's short, the molerat's long). If the original paces by the clip and a fixed pause
instead, change `owes_recovery` / `hold_seconds` in `engine/nvforever/src/npc_combat.rs`.

## Answers

**Answered in part [observed: campaign `o38_melee_pace`, 2026-12-11, save nvftest near
Goodsprings, god-mode player standing still, each creature placed 300 units off, about 24 s].**

- **Super mutant** (`VSpawnTier4SupermutantMelee50`, sledgehammer): 8 blows, starts a median
  1.87 s apart, least 1.17. Action 2 for 0.74 s, action 4 for 0.83 s, then usually a pause of
  0.25-0.37 s (once 1.29 s, once none).
- **Deathclaw** (`VSpawnTier4DeathclawMed50`): a median 1.30 s, least 0.80; the next attack at
  once or after 0.02-0.25 s.
- **Gecko** (`VCrTier1GeckoSmall`): 3 attacks only; pauses of 0.2 and 2.0 s.
- **Molerat** (`VSpawnTier1MoleRatMed75`): never attacked; not answered here.
- No attack followed another without action 4 between them: no combos seen.

**Again, longer [observed: campaign `creature_blows`, 2026-12-24, #9452]:** three fights of
60 s for each of nine creatures, in [combat-rules.md](../../spec-notes/combat-rules.md) §10.2.
There a super mutant with a super sledge struck every 2.24 s in the median (1.64-6.81), a
deathclaw every 1.63, a gecko 2.56, a mole rat 3.39.

**Still open:** what sets the length of the pauses, and whether the two mutants differ by
their weapons.
