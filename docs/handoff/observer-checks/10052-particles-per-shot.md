# How many particles does one shot, and one missile, give birth to?

Priority: P2
Needs: unattended; a day save outdoors on bare dirt; screenshots in slow motion (`sgtm 0.1`).
Spec: #10052, `docs/spec-notes/particles.md` §2 "Blended squares in a stack".

NVForever gives birth to an emitter's rate × the time it runs: 22 squares of dust and 52
flecks for a 10mm pistol round into dirt, 16 squares of fire and about 16 of smoke for a
missile [design]. In the original's frames at normal speed (2026-12, midday) the pistol's
dust is thin separate wisps that hide about 30 % of the ground, with 2 or 3 flecks, and
nothing of the missile is left after about 0.65 s, where ours still shows an orange haze
[observed, one shot of each]. At normal speed the squares cannot be told apart.

Steps, at noon, clear weather, HUD off, the camera still and about 300 units from the
impact, a plain wall or the sky behind it where possible:

1. `sgtm 0.1`, one shot of the 10mm pistol into dirt, a frame as often as possible until the
   dust is gone. Three times.
2. The same with one missile into dirt from about 1500 units.
3. One shot of each at normal speed from the same place, to see whether the slow motion
   itself changes the number.

Report for each: the most flecks, wisps and smoke squares seen at once, the game time after
the impact at which each kind first and last shows, and the frames' paths.
