# Where is an NPC the player follows through a load door 10 s after it went through?

Priority: P2
Needs: a save in the Goodsprings gas station during Ghost Town Gunfight, on Goodsprings'
side, just before Ringo's line saying where he will wait (INFO 0x00105D09); a person
at the keyboard; a video, or a screenshot as the loading screen clears
Spec: #5771, [packages.md](../../spec-notes/packages.md) §8,
[seamless-doors.md](../../design/seamless-doors.md) §4 and §8

That line's result script gives Ringo his RingoTravelPackage [documented: `fnvtool esm
decode`, INFO 0x00105D09]: out of the gas station by its door to a place near the store,
5,267 units by our path [observed: smoke log]. Ours, with the player following 11 s after
Ringo went out [observed 2026-12-06, smoke `seamless-door-npc-schedule` and its run with
the Seamless doors row off]:

- **Loading screens (row off):** Ringo goes into the low process at the door, moved every
  120 s; the player, arriving at the door, finds him 8 units away.
- **Seamless doors on:** Goodsprings is loaded ahead behind the door and Ringo runs on at
  full speed in the high process; the player finds him 3,882 units from the door. He
  reaches his place 15.3 s after he set off.

In the original:

1. Pick the line. Start a stopwatch the moment Ringo goes through the gas station's door.
2. At 10 s, go through the same door.
3. As the loading screen clears, write down where Ringo is: at the door, part of the way to
   the store (roughly where), or at the store. Write down the stopwatch time as you
   pressed E.
4. Reload, then do it again at 30 s and at 60 s.

If he is found near the door at 10 s, staged residents should keep the low process's pace.
If he is found part of the way, at about the distance he would have run, the high process
is right. Either way, record what is seen first; the rule comes after.
