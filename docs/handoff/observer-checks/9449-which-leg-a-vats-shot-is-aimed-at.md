# Which of a creature's legs does a V.A.T.S. shot at "the legs" go to?

Priority: P3
Needs: any outdoor save with a gun and some Action Points; screenshots or video, unattended if
the pointer can be placed by script
Spec: #9449, [combat-data.md](../../spec-notes/combat-data.md) §1.5,
[vats-mode.md](../../design/vats-mode.md) §17.5

V.A.T.S. has one box for all the legs of a side (a giant radscorpion has four), with one
chance [observed: capture `o50e_vats_parts_9449`]. Ours aims at the part under the crosshair,
else at the one aimed at before while it is in sight, else at the nearest in sight, and shows
that part's chance [design].

With a giant radscorpion, its AI off, seen from the side at about 400 units:

1. Queue one attack on the near legs and play it with a slow, visible projectile (a plasma
   pistol, say), from the first-person view if possible. Which leg does it fly to? Repeat five
   times.
2. The same with the pointer first on the front leg, then on the hindmost, as the box is picked.
   Does the leg follow the pointer?
3. The same with a rock or post hiding the leg found in step 1. Is another leg taken, or does the
   chance fall to 0?
4. Two attacks queued on the box: the same leg twice?

Report the leg for each shot, and the box's chance beside the distance and the view.
