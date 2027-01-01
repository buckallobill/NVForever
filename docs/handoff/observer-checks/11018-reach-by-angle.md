# How far does the crosshair reach at each angle, for one and the same thing?

Priority: P2

Needs: any save outdoors on level ground; xNVSE for `GetCrosshairRef`; unattended.

Spec: #11018, [physics.md](../../spec-notes/physics.md) §6.3 "activation reach",
`engine/nvf-play/src/activate/pick.rs` (`REACH`)

NVForever takes the nearest usable thing within 150 units of the eye along the view, at every
angle [hypothesis]. The original reached farther looking down at 45° [observed: 2026-12-31,
#11018; the eye moved out along a 45° line to the thing in steps of 10, eye to the thing's
origin]:

| Thing | Last with its prompt | First without |
|---|---|---|
| bear trap, dry land | 196 | 206 |
| bear trap, 19 units under water | 176 | 186 |
| bottle, dry land | 166 | 176 |
| bottle, 23 units under water | 166 | 176 |

At 30° down a fence was in reach to 139 to 142 along a plain ray from the eye, or 122 to 126
with a sphere of 16 [observed: `mv_values`, physics.md §6.3]. Rules these leave open, all
[hypothesis]:

- a limit on the level distance (about 121 at 30°, 117 to 138 at 45°);
- a limit measured from the player and not from the eye, or from an eye behind the player;
- a sphere of `fActivatePickSphereRadius` swept along the view, which meets a thing before the
  view line's own point on it: more for a flat thing met at a slant than for an upright face;
- a limit to the first point of the thing's shape, and not to its origin: the trap and the
  bottle differ by 20 to 30 units at the same angle.

In the original, with one small thing (a bottle) fixed in the air by script, so that the angle
alone changes, and again with a flat upright face (a door or a container's side):

1. Level, 15°, 30°, 45°, 60° and 75° down, and 15°, 30° and 45° up: move the eye out along the
   line to the thing in steps of 2 units, from 100 until `GetCrosshairRef` no longer names it.
   Write down the last distance with it and the first without, the camera's own position and
   the feet's.
2. The same at 45° down and level in third person, if the camera's place changes the distance.
3. At level and 45° down, aim past the bottle's side by 5, 10, 15 and 20 units at 100 units:
   how wide a miss still names it?
