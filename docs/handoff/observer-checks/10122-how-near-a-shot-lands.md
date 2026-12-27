# How near an unaware enemy must a shot land to start a fight?

Priority: P2
Needs: the original with xNVSE, any save with an open flat place, unattended
Spec: #10122, [alert.md](../../design/alert.md) §2

A shot landing 150 units to one side of an unaware hostile put it in Combat with the shooter
in 26 of 26 trials where its sound reached, and shots that flew on past did not [observed
2026-12-26: `p60b_gunfire_at_range_out_9445` and `_in`, `p60e_far_hits_and_wide_shots_9445`].
Ours does so within 256 units of its feet or chest, in its view, for an enemy by its records
[design: `fnv_game::awareness::SHOT_LANDS_BESIDE`]; everyone else searches as before.

1. The player sneaks 2,000 units behind a hostile that faces away, with a silenced weapon
   without spread, and fires one shot into the ground beside it: 150, 250, 400, 600 and 1,000
   units to one side, five trials each, the hostile put back in between.
2. The same at the distance that still worked, with the landing behind a wall from it.
3. At 150 units, with a cloaked player (Stealth Boy), and with the shooter's target a neutral
   NPC and a companion.

Report for each trial IsInCombat, GetCombatTarget and GetDetectionValue for 3 s after the
shot, and where the shot landed.
