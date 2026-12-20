# What does an external ResetQuest do to a Start Game Enabled quest?

Priority: P2

Spec: [#3916](https://github.com/LootJunkieAzza/NVForever/issues/3916), scripts.md §5.

[observed] On 2026-11-30 the [external reset job](../../../tools/capture/jobs/w6d_reset_quest_sge_external.steps.json)
ran from a fresh `coc GSProspectorSaloonInterior` in a separate copy of Fallout: New Vegas
1.4.0.525 with the ten official masters, xNVSE 6.4.9, JIP LN NVSE 57.30 and NVForeverCapture 12.
It read the initial state, started the stopped timer control, then sampled each quest
before the external reset, immediately afterward, and again after two frames.

```text
PROBE|w6d_reset_quest_sge_external|vdeadsea=1,1,1,1|vffgs=1,1,1,1|ctrl_vmq03a=0,1,0,0
```

The two running Start Game Enabled quests stayed running, and `VMQ03aTimer` stopped.
The stopped Start Game Enabled case and the installed MCM case remain [hypothesis].
In a separate staged run, stop a Start Game Enabled base-game quest before the external
reset and read all four states again. For the mod case, record the Start Game Enabled
flags from the installed quest records, repeat the external reset with MCM loaded, and
recheck Pause → Mods visit two on current NVForever main after #4403. Keep the
separate self-reset question in observer check 66.

## Answer, 2026-12-06: the stopped case

[observed: capture o36e_reset_stopped_3916, save nvfstrip, `coc GSProspectorSaloonInterior`]
`StopQuest` on VDeadSea and VFreeformGoodsprings (both Start Game Enabled, running) read 0
at once, 2 and 62 loops later. An external `ResetQuest` on each then read 1 at once and 2,
62 and 362 loops later: **an external reset restarts a stopped Start Game Enabled
quest.** NVForever now does the same (`functions::quest::reset_quest`, scripts.md §5).
Still open: the MCM case.
