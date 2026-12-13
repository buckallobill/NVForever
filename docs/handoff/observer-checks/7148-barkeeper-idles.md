# Do two barkeepers lean in step, and does a leaning barkeeper head-track?

Priority: P3
Needs: a save in Freeside outside the Atomic Wrangler between 6:00 and 24:00 (James and
Francine Garret behind the bar); a person at the keyboard; a video of the bar
Spec: #7148, [furniture.md](../../spec-notes/furniture.md) §"Leaving the cell and coming
back", [actors.md](../../spec-notes/actors.md) §12.2 (Frame)

Ours (since #7148): an actor put back on its furniture at once (a cell drawn with it
already on it) starts its loop at its own place, from its reference
(`fnv_actor::furniture::stay_offset`), and one walking onto a BarKeep, whose getting-on
clip is the loop itself, plays that clip from the same place (`loop_start`) [design]; the
head's turn to the side narrows as
the bone above the neck leans past 30°, to none at 70° (`leaning_yaw_limit`) [design].
Before, both Garrets started `SpecialIdle_barkeeper03` from its beginning in the same
frame and looped it in step, and the one leaning down had his head twisted sideways
towards the player [observed: player report R-4SNSC5CU, 0.9.2, head tracking on].

In the original, entering the Atomic Wrangler with both Garrets behind the bar:

- whether the two play the same lean in step on entering, and whether they still do
  after a minute (a later start, another clip or a fidget between loops);
- whether either plays a clip other than the lean while behind the bar, without being
  talked to, in 3 minutes;
- standing 2-3 m to one side of the one leaning down: whether his head turns to the
  player at all, and if so how far, compared with when he stands up.

If they start in step in the original too, keep the offset anyway only if the owner
says so (it is a look choice); if a leaning barkeeper turns his head fully, find what
keeps it from rolling (the turn may be about the world's up, not the spine's).
