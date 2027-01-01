# Can the original's lying clutter skeletons be grabbed?

Priority: P3
Needs: a person at the keyboard, the game's window in front (the grab key does not reach it
in the background); video; any save that can reach a clutter skeleton
Spec: #9288, [dead-on-spawn.md](../../spec-notes/dead-on-spawn.md) §5.1

**Answered 2027-01-01** [observed, six scripted launches; the numbers are on the issue]:
walked into, shot and blasted they move, by their groups of joined bones, and they lie where
they were left after a cell change.

Ours: they move so too, but the grab key finds nothing to hold on them. The data marks them
as grabbable (`IsGrabbable` 1).

In the Goodsprings cave (`SLGoodspringsCaveINT`), at 0x00153170 or 0x0017B38F: hold the grab
key on the skull, on the torso and on the pelvis. Does the piece come along? Does the group
it belongs to follow, its joints bending?
