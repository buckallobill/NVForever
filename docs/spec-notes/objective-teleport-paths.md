# Objective teleport-link paths

[documented] [GetCurrentQuestObjectiveTeleportLinks](https://geckwiki.com/index.php/GetCurrentQuestObjectiveTeleportLinks)
returns an outer array of paths, each ending with its objective target. The SUP
[Alt interface](https://geckwiki.com/index.php/GetCurrentQuestObjectiveTeleportLinksAlt)
is a flat list of the current compass-marker references.

[observed: baseline 19c0f08a portable source] The current xNVSE handler returns a
flat array of targets and the Alt handler delegates to it. A consumer indexing a
path and then its first reference therefore receives the wrong shape. The existing
door graph already determines a bounded first-door marker with lock preference.

[design] Reuse that placed-door graph to retain each complete bounded route and
append its target. The nested interface returns one path array per shown target;
Alt returns the first marker in each path, or the target in the same place. Read live lock state.

[observed: capture `p55c_objective_links_9868`, the original with the script extender, one run (the
maintainer's, quoted in the pull request of #9868)] The nested list holds the targets of every open
objective of the quest, not only of the current one: two open objectives that both have a target
gave 2, a lower one without a target gave the other's alone, showing them in the other order gave
the same list, and with the lowest completed the rest remained. The order follows the objectives
in the quest's record, not their numbers nor the order they were shown. The wiki page reads
narrower ("Works only on the current objective of the current quest for the player"). This
replaces the earlier first-open-objective-only policy of this note. Test:
`small_libs::objective_links_follow_the_records_order_of_the_objectives`.
Cache the immutable placed-door graph for the Game; no per-callback rebuild is needed.

[observed: historical private repair, separate source] The repair ledger records
four array-subscript failures in an installed Modern Minimap map run, followed by a
held-map run without those script errors after the producer correction. That does
not establish complete map behavior, native implementation parity or a current-main
test result. The installed package version remains unqualified here.

[observed: authored fixture intent, not an execution result] The proposed CPU tests
use owned typed placed-reference metadata and exercise a nested same-place target,
a two-door route ending with its target, flat
Alt markers, no active/completed objective, cycles and unreachable paths. No installed
mod body, mesh, plugin or asset is included. Rendering and complete map acceptance
remain pending separately under the existing objective issue.

## `GetCurrentObjective` baseline & retention

[observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`, `w6d9p2_05_getcurrentobjective_details`: `PROBE|w6d9p2_05_getcurrentobjective_details|orig=00000000,co0=0|coF=10,coS=10|d30=10,all=10,clr=10`; no DLL, PDB, or third-party source consulted] With no active quest initially, `GetCurrentObjective` returns `0` (not `-1`); once an active quest has displayed incomplete objectives (`30` then `10`), it reports `10` and retains that last index even after all objectives are completed or `ClearActiveQuest` is called. [observed: capture `p55e_current_objective_9868`, the original with the script extender, one run (the maintainer's, quoted in the pull request of #9868)] It answers the objective shown most recently, not the lowest index: showing 21, 10, 50 and then 20 gave 21, 10, 50 and 20. Completing or hiding an objective, even with none left open, did not change the answer, nor did making another quest the active one until that quest showed an objective. [hypothesis: #9930] It is the objective first touched most recently, and touching one again, showing it again included, does not count: that fits the first probe (`p55c_objective_links_9868`), where the answer stayed at 50 because a reset step had touched every objective beforehand, 50 last. The `30` then `10` of the capture above does not tell the two rules apart. NVForever keeps the index of the objective whose entry was first created most recently (what "touched" means, display or completion, is not known); an imported save or a test's `Given` picks the lowest displayed open index [hypothesis]. [design: #9930; a save in the original was not probed for it] The value is kept in a save (`GameSnapshot::current_objective`), so a load answers as before it; a save from before it was kept answers the active quest's lowest displayed open objective after the load, as such saves did [hypothesis]. [hypothesis: #9930, not captured] `CompleteAllObjectives` completes objectives never shown or touched before without making one of them the answer: the capture showed only objectives being shown, completed or hidden one by one. Tests: `w6d9_getcurrentobjective_tests`, nvf-play `objective_after_load_tests`.
