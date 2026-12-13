# Does Recon the Nipton Town Hall tick when Vulpes greets the player, and where does he greet?

Priority: P3
Needs: a save just before Nipton with Keep Your Eyes on the Prize (vMojaveGhost) at stage 10 and Nipton not yet visited, coming in by the south road; unattended runs can work. Take screenshots of the Pip-Boy's quest page.
Spec: #7010; docs/spec-notes/nipton-vulpes-greeting.md

NVForever now: Vulpes's Dialogue package (vNiptonVulpesDialogueForce, PACK 0x0016B119) starts only once the player is within 600 units of XMarker 0x0016B095, 327 units in front of the town hall's objective marker 0x00144B8A, and his greeting line's end script completes vMojaveGhost objective 10 while the stage stays 10 [documented: FalloutNV.esm, VNiptonCodeBox script 0x0016B08D and INFO 0x0014F02C and its siblings; smoke scenario nipton-vulpes-recon-objective]. A player reported that the objective ticks before the town hall, when the Legion talks to them [observed: player report R-JH2MDVCF].

In the original:

1. Load the save and walk north along the south road into Nipton. Every few seconds, read the player's distance to the marker: `player.getdistance 144B8A` (or `getpos x`, `getpos y`).
2. When Vulpes starts talking, note that distance (the last reading before the conversation opened).
3. After the first line, open the Pip-Boy's quest page and report whether "Recon the Nipton Town Hall" is ticked, and `getstage vMojaveGhost` and `getobjectivecompleted vMojaveGhost 10`.
4. On a second load, walk straight up to Vulpes at the meeting point and talk to him first; report the same.

Report: the player's distance to 0x00144B8A when the greeting starts, and whether objective 10 is completed by the greeting in each run.
