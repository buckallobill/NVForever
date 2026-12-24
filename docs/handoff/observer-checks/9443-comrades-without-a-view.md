# When one of a group fights the player, what do comrades do that cannot see the player?

Priority: P2
Needs: a save with a group of three hostile NPCs, once outdoors with a building between and
once in an interior with rooms, daylight or lit, a weapon that kills in one shot, unattended
Spec: #9443, [combat-groups.md](../../spec-notes/combat-groups.md) §5

Known [observed: 2026-12-24, three Powder Gangers in the open, the player sneaking, one run
each]: comrades that detect the player join 1 to 2 s after the first one's fight began; one
killed before that is not followed by the others, one killed after it is.

Ours: comrades with a clear line to the sneaking player follow that rule [design,
`fnv_game::joining`]. Comrades without one are called in the round the fight begins and
search (Alert, `[CAUTION]`), whether or not the first dies at once [design, not checked].

In the original, the player sneaking, the first of the group in sight of the player and the
other two behind a wall, at 500 to 1,500 units:

1. leave the first alive;
2. kill it with one silenced shot about 0.5 s after its fight began;
3. the same about 5 s after;
4. 1 to 3 again in the interior, the two in the next room;
5. in the open, the player standing: kill the first about 0.5 s after its fight began.

**Answered, but for step 4** (indoors, not tried) [observed: capture job
`p53e_comrades_no_view_9443`, 2026-12-24]: with the first alive they join the fight after about
2 s without having seen the player; with it killed before they joined, at 0.7 s and in another
run at 5.9 s, they do not join or search. In the open a standing player gets all three at once.
The numbers: combat-groups.md §5.

Log IsInCombat, GetCombatTarget and GetDetected player of all three and
GetPCDetectionState four times a second for 60 s after, with the sneak word on screen.
Report when each comrade joins or searches, and the word after each kill.
