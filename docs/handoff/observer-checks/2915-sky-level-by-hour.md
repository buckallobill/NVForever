# How bright is the sky at each hour, and does it follow the picture's brightness?

Priority: P2
Needs: unattended; screenshots; Tale of Two Wastelands for the places outside the Mojave
Spec: #2915, [world.md](../../spec-notes/world.md) §6 "Sky level"

Ours scales the sky's display colours, in linear light, by the image space's "LUM Ramp No
Tex", and holds the result to the display range before the grade [hypothesis, fitted at
noon]. Two trials (#2915, comment of 2026-11-17) did not settle it: letting the sky reach
the grade unclipped changed no frame, as nothing in the sky was over 1; scaling the display
value instead brought dawn and night right in two worldspaces and helped the dark-sky ones,
but made the Capital Wasteland's noon too bright and the Mojave's too dark.

Goodsprings by the hour and the exposure test there are recorded (world.md §6, the table after
"Left open"): no slow exposure sets the sky. Left: the four Tale of Two Wastelands places and
the fog test.

In the original, with the clock stopped, the weather forced and settled, HUD off, 1280x720:

- **By the hour**, one spot each, at 05:00, 07:00, 09:00, 12:00, 16:00, 19:00 and 23:00:
  - the Capital Wasteland, open ground near Megaton, `WastelandClear`;
  - Point Lookout, the boardwalk, `DLC04PointLookoutBoardwalkWthr`;
  - Anchorage, open snow, `DLC02AnchWthrClear01`;
  - The Pitt, uptown in the open, the climate's own weather (write its name down).
- **Views** at each: level to the north, level to the south, 45 degrees up to the north, 80
  degrees up. Note the position and both angles, so ours can be drawn from the same camera.
- **Fog**, at Point Lookout, 12:00: a level view with a far treeline against the sky's foot.
  Report the fog's colour on the farthest trees and the sky's right above them. If they are
  the same, the fog takes the sky's factor; ours gives it none.

Report the mean display colour of a cloudless patch at 10, 45 and 80 degrees up per frame,
and keep the frames.
