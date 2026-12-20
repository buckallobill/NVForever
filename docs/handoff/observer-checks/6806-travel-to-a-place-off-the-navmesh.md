# What does an actor do with a Travel package to a place far off the navmesh?

Priority: P3
Needs: a save before Jean-Baptiste's final fight in the Silver Rush (VMS29a not at `finalfightstate` 7), with the player inside FreesideSilverRush; the console; unattended (read positions).
Spec: #6806; docs/spec-notes/packages.md §11.3

NVForever now: Jean-Baptiste (VFSJeanBaptisteCuttingREF, 0x0010D8E5) takes his last package, VFSJeanBaptisteStandInPlacePackage (Travel, Must Reach Location, no conditions), when the quest's packages before it do not apply. It goes to VFSJeanBaptisteMarkerREF (0x0012411E), placed at (0, 0, 0) in FreesideSilverRush, 3,007 units from that cell's navmesh. With no navmesh near the place the package is set aside, he stays where he stands and tries again every game hour [observed: smoke `ai-jean-baptiste-marker-moveto`]. Whether the original's actor stays, walks as near as the navmesh lets it, or goes there in a straight line is not known [hypothesis: it stays, as the package's name says].

In the original:

1. Inside the Silver Rush, `prid 0010D8E5`, then `getpos x`, `getpos y`, `getpos z` and `GetCurrentAIPackage` (JIP `GetCurrentPackage` for the package itself). Is his package VFSJeanBaptisteStandInPlacePackage?
2. Read his position again after one and after three game hours (`set timescale to 600` for a minute, then back to 30). Did he move, and towards where?
3. Optionally, `prid 0010D8E5`, `moveto 0012411E`, then read his position after a few seconds: does he stay at (0, 0, 0), fall, or get moved?

Report the package and the positions at each step.
