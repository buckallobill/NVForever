# Does StartCombat reach an actor in another space (Tabitha after the peaceful ending)?

Priority: P2
Needs: a save at Black Mountain just after making peace with Tabitha (Rhonda leading her away, `VFreeformBlackMountain.TabithaLeaving` 1), the key to Tabitha's room on the player (or `unlock` on the door); unattended runs can work, but a person at the keyboard is easier. Take screenshots.
Spec: #6937; docs/spec-notes/actor-behaviour.md §4, "StartCombat target retention"

NVForever now: a script's StartCombat does nothing when the caller and the target are in different spaces (one indoors and the other outdoors, or two different interiors; `awareness::crosses_spaces`) [hypothesis]. The GECK wiki says a caller that cannot see its target searches for it, and that the search aborts when the target is too far away. Here a target behind a load door counts as past that reach at once. Before #6937 the order took effect anyway. BMDJBoothEntryScript (FalloutNV.esm SCPT 0x000EC069, on trigger REFR 0x000EC068 in BlackMountainRadio2) has Tabitha start combat with the player on entry, with no check of the quest. Tabitha was walking after Rhonda outdoors (BlackMountainVillage2, under `BMTabithaLeavesPackage`) when the order made her hostile, and she came back to fight the player [observed: player report R-7H8PVR5G]. In the data, Tabitha is disabled when Rhonda's `BMRhondaLeadTabithaAwayPackage` (0x000E9548) ends at `BMNeilPath1Marker` [documented: its end script, fnvtool script decompile].

In the original:

1. Make peace with Tabitha through Rhonda. Go up to the broadcast building's 2nd floor while Tabitha is still outdoors following Rhonda (console `prid E61A2`, `getpos x`/`getinworldspace`, or `getdisabled` to confirm she is outside and still enabled).
2. Open Tabitha's room and step into the DJ booth trigger. Report Tabitha's `getav aggression`, `isincombat`, `getcombattarget` right away, then 10, 30 and 60 s later. Does she come into the building after the player?
3. Repeat with Tabitha brought into the building first (`prid E61A2`, `moveto player`, before the trigger): does the trigger start the fight then?
4. If she is already disabled when the player gets there, note the game time between the peace line and the disable, so the walk's length can be compared.

Report for each: whether she turns hostile, and whether she reaches the player.
