# How does a hostile find a player who walks or runs with a Stealth Boy on, and from how near?

Priority: P2
Needs: a save outdoors in daylight with one hostile NPC and nobody else about (one Powder
Ganger, as in the capture of 2026-12-24), a Stealth Boy, unattended
Spec: #9149, [actor-behaviour.md](../../spec-notes/actor-behaviour.md) §2.3

Known [observed: capture of 2026-12-24, one hostile, about 7 s a trial]: with a Stealth Boy
on, a player standing still was never detected and GetPCDetectionState stayed hidden, down
to about 170 units; sneaking the same, down to about 100. One running sideways at 600 units
was detected at once and out to about 1,200, and no fight began in the 4 s it was tried.

Ours [design, `Game::knows_of`]: a hostile that knows nothing of the player yet starts
neither a search nor a fight over what it perceives of a cloaked one by steps and its own
skill alone, at any distance, for as long as the cloak lasts. A shot, a hit, or a comrade's
call ends that. The detection value is the formula's.

In the original, reading GetDetected, GetDetectionValue, IsInCombat, GetCombatTarget and
GetPCDetectionState four times a second, not sneaking, the Stealth Boy put on out of the
hostile's sight:

1. **Walk** (not run) sideways at 1,200, 600, 300 and 150 units, 10 s each.
2. **Run** sideways at 600 and 300 units for 20 s each: does a fight begin at all, and after
   how long?
3. **Stand still** at 100 and 50 units, then touching the hostile, 10 s each.
4. The hostile already fighting the player, or searching for it: put the Stealth Boy on in
   its sight, stand still at 600 units for 40 s.
5. Fire one shot past it at 600 units, standing still, with the Stealth Boy on.

**Answered, but for step 1** [observed: capture job `p53d_stealthboy_walk_9149`, 2026-12-24]:
no fight began in any trial, running, standing close, in touch or after a shot, and a fight that
was on ended 1 to 2 s after the Stealth Boy; the table is in
[detection.md](../../design/detection.md) §9. The walk moved at running speed, so step 1 is open.

Report for each trial the distance, the first sample with GetDetected 1, the first with
IsInCombat 1 and the values of GetPCDetectionState in between.
