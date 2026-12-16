# Riding a code-mod mesh

Run `ToggleModRide` (`tmr`) in the console to enable riding. It starts off.
Aim at a nearby bike and press Activate to mount. Use W/S to accelerate or
brake and A/D to steer, or use the left stick. Press Activate again or turn
the toggle off to dismount and restore the previous camera view.

## Mesh setup

Use a glTF or GLB mesh instance in metres, with +Y up, +X forward and the
root at ground level. Leave the root transform to the ride system while
mounted. Node names are case-sensitive.

- `rider` marks the seat top and makes the instance rideable.
- Optional `steer` marks the steering head. Align its local +Y with the fork
  axis and parent the moving front assembly under it. The bars turn up to
  25 degrees each way at 6 radians per second relative to the authored pose.
- Optional `grip_l` and `grip_r` mark the rider's left and right grip centres.
  Parent them under `steer` to move with the bars. The player rigs use their
  world positions for hand IK. Targets beyond arm reach clamp to full extension.

- Optional `wheel_f` and `wheel_r` pivot at the axles. Put the front pivot
  under `steer` and each wheel mesh under its pivot. The tyres roll around
  local Z using a 23.2-unit radius. Missing wheels are skipped independently.

## View and motion

Mounting keeps the current perspective. First person places the eye 0.7 m
above `rider` and 8 game units forward, looking 12 degrees down along the
bike’s heading. Look up to 100 degrees to
either side, 60 down or 45 up. The view eases forward after 1.5 seconds
without look input. Tap the normal POV key to switch to a chase
camera 3.5 m back and 1.6 m above the root. It aims 1 m above the seat
and pulls in at walls. The held
weapon stays hidden while riding.

Motion is kinematic at 70 game units per metre. The solid chassis measures
2.3 × 0.8 × 1.1 m and stays in place when parked. The movement sweep extends
from 25 to 77 units above the root. It checks static world geometry and
allows motion out of an initial overlap. A blocked turn
keeps the previous heading. A forward hit stops the bike one unit short,
without sliding or bouncing. A missed ground ray holds the current height.
A hit changes it by at most 25 units per tick. There is no reverse or suspension.

## Console

- `bike mount` enables riding and takes the nearest visible bike within 5 m.
- `bike dismount` leaves the bike parked and riding enabled.
- `bike speed` prints the tuning. `bike speed 500` sets a session limit in
  game units per second. Use `bike speed 700` to restore the default.
- `bike status` reports the mount state, speed, yaw and physics ID. On foot
  it uses the nearest bike in mounting range.

## Manual tests

1. With riding off, walk through the mesh. Enable `tmr`, walk into its side
   and verify it blocks you. Mount and cross level ground, a step and a gap.
   Check for self-blocking, sudden drops and wall penetration. Despawn the
   mesh and check the old position is clear.
2. Hold W and time the last stretch to top speed. Release W, then compare
   with S from the same speed. Try A/D stopped, at walking speed and at speed.
3. Mount with a weapon drawn. Switch POV, dismount with Activate and check
   movement, weapon and original view return. Aim and remount immediately.
   Block the left exit, then both sides, and check right then rear placement.
4. Turn each way in third person. Check both tyres roll forward, the front
   wheel follows the fork, hands track the bars and the rider leans inward.
   Stop while holding steer. Check neutral bars, upright rider and still wheels.
   Repeat on a mesh without wheel nodes.
5. Tap POV several times while turning. Check the smaller first-person roll,
   smooth chase and a clear view when a wall crosses the chase arm.
6. Try all four console commands with two bikes nearby, including `bike speed`
   with no argument and with zero. Check the nearer bike is chosen and its ID
   survives dismount. Turn off `tmr` mounted and check walking and Phase 2D
   vehicle controls still work.
