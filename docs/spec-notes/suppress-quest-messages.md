# SuppressQuestMessages

[hypothesis] Suppresses new quest notices created during the remainder of the current frame's script pass and clears when that pass ends. Repeated calls in the same frame leave suppression active rather than toggling it off.

[observed: 2026-12-28, FNV 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30]
Isolated staging with the ten official masters in catalog order. Emit
[the catalog](../../tools/capture/nvse/catalogs/rm_suppress_quest_messages.json) with
`harness.py emit`, enter GSDocMitchellHouse from the main menu and run
the emitted steps with console logging. The console reached `PROBE_DONE`.

```text
PROBE|rm_suppress_quest_messages|calls=0,0,0
```

[observed in original FNV with JIP LN 57.3, 2026-12-30]
Probe `p175` (two launches reading the HUD's own tiles) showed that `SuppressQuestMessages` is not a lasting switch:

- Same script, right after `SuppressQuestMessages`: no banner (4/4); the quest still runs and the objective is set.
- One frame (~16 ms) after the call: banner shown (2/2).
- 1 s after the call: banner shown (2/2).
- ~8 s and ~14 s after the call, with no second call: banner shown (8/8).
- Notice already waiting in the queue when the call comes: banner shown (4/4).
- Location discovered 1.3 to 2.3 s after the call: banner shown (2/2).

[hypothesis] Unmeasured cases:

- Same-frame quest update from another script: suppressed until the frame's script pass ends because the flag is cleared at end of frame.
- Discovery in the same script as the call: left visible (map-marker discovery does not pass through the script quest-notice event path).
- Completed or failed quests in the same frame after the call: suppressed at event-creation time alongside objective notices.
- A call made outside the frame's script run (e.g. a menu or dialogue result script) stays set until the end of the next run, so it can also hide a line made one frame later.
- A quest whose first objective was hidden this way shows no "quest added" line when a later objective appears.
