# What does the Goodsprings Source trough look like with and without its water?

Priority: P3
Needs: unattended; screenshots; console `disable` and `enable` on one reference
Spec: #1787, [world.md](../../spec-notes/world.md) §6 "Placed water"

The trough's water (REFR 0x000E38C7) is bluer and lighter in ours than in the original,
while the Ultra-Luxe fountain, drawn by the same rule, matches. In the original's frames the
floor shows faintly through a dark olive middle, with a pale grey-violet band at the walls
[observed: captures `gs_source`, `o35_trough`]. To fit how the water changes the floor's
colour, the floor's own colour is needed, and how deep it lies.

In the original, `NVWastelandClear`, 12:00, clock stopped, HUD off, the camera not moved
between the frames of a pair:

- **Pairs with the water on and off** (`disable`, then `enable`, on the water's reference
  only): straight down on the middle; the `gs_source` view; 60 degrees down along the long
  side with a wall in the picture. Note position and angles.
- **By depth**: a pale object lying on the trough's floor, with the water on and off, and the
  distance from the surface to the floor (the object's Z against the water's).
- **By light**: the straight-down pair again at 08:00, 18:00 and 23:00. A body lit by the sun
  gets dark with it; a filter over the floor keeps its share.
- The same straight-down pair at the Ultra-Luxe fountain (REFR 0x00165AD0) at 12:00, as the
  control that any new rule still has to fit.

Report the mean display colour of one patch in the middle and one within 5 units of a wall,
on and off, for each pair, and keep the frames.
