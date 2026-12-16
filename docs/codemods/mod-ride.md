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

## View and motion

Mounting keeps the current perspective. First person places the eye 0.7 m
above `rider` and 8 game units forward, looking 12 degrees down along the
bike’s heading. Look up to 100 degrees to
either side, 60 down or 45 up. The view eases forward after 1.5 seconds
without look input. Third person uses the normal follow camera. The held
weapon stays hidden while riding.

Motion is kinematic at 70 game units per metre. A 2.3 m by 0.8 m box extends
from 25 to 77 units above the root. It checks static world geometry and
allows motion out of an initial overlap. A blocked turn
keeps the previous heading. A forward hit stops the bike one unit short,
without sliding or bouncing. One ground ray follows the road. There is no
reverse, suspension or parked collider.
