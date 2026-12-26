# Does a script Dialogue package that was talked begin again after a door?

Priority: P2
Needs: a save with ED-E as companion whose logs have not played (or any companion); unattended, by script.
Spec: #10009; docs/spec-notes/packages.md §3 (Dialogue packages)

A script package that is done stays the actor's current one for about 14.4 s (0.12 game hours) in our reading. ED-E's log is such a package (`EDEDialoguePackage02` 0x0015882D, given by AddScriptPackage).

NVForever now: the package stays done when the actor is taken through a door inside that time, and goes when the time is over; the talk is not had again [hypothesis]. Before #10009 each door began it afresh.

In the original, with the package given to the companion by script and the talk had:

1. Sample GetCurrentAIPackage, GetCurrentAIProcedure and GetTalkedToPC of the companion every 0.25 s from the end of the talk. How long does the package stay current?
2. The same, going through a load door within 3 s of the talk's end, the companion following. Is the package still current on the other side? Does the talk start again?
3. The same with a MoveTo of the companion instead of the door.
4. Give it again and skip the line with a click as it starts. Is the talk had again later, and did the line's end script (if it has one) run?

Report the samples, and the number of times the talk was heard.
