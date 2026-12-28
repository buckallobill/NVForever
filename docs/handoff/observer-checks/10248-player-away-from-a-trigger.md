# Is the player who went away still inside a trigger in the cases p129a did not try?

Priority: P2

Needs: a save at Nellis before Pearl's talk (Volare! not started), with the Boomers'
artillery firing on the field; for part 2 any save; unattended (console only); no
screenshots.

Spec: #10248, `docs/spec-notes/trigger-occupancy.md` §5.

Ours [observed for ordinary boxes, p129a_leave_of_a_box_in_another_cell_10248; hypothesis
for the rest]: the player inside a trigger whose cell unloads is kept inside and runs
nothing there; back in the trigger's cell, outside the volume a Leave, inside it neither
a Leave nor a new Enter. p129a moved the player by `coc` and MoveTo, for 10 s, between
two boxes of FalloutNV.esm (0x0010A206, 0x00104C16).

In the original, with xNVSE's OnTriggerEnter / OnTriggerLeave handlers noting every event
for the player with its time and place, as p129a did:

1. The Boomers' field (trigger 0x0015A378 of NellisArtilleryActivatorREF 0x000FF806, as
   observer check 137 names it): stand in it under fire with `tgm`, then
   `player.moveto` somewhere far (or `coc` an interior), `setstage VMS15 20`, and
   `player.moveto` back into the field. Does a Leave or an Enter come on the return, and
   do the shells keep falling (count `NellisArtilleryExplosion` for 60 s)? Then the same
   coming back to the Nellis fast-travel marker (outside the field) before
   `setstage VMS15 20`: does the Leave come there?
2. A real load door: from inside box 0x00104C16 in Doc Mitchell's house, go out by the
   front door, wait 10 s, come back in by the door and step beside the box. Report as
   p129a did.
3. A long absence: as 2, but wait outside for three game days (`set timescale to 10000`,
   wait, set it back) before coming back, so the house's cell is purged (`pcb` works
   too). Does the Leave still come on the return, or did it come while away?

Report: each event with its time and the player's place, per case, and the shell count
in 1.
