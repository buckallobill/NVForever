# Riding a code-mod mesh

Run `ToggleModRide` (`tmr`) in the console to enable riding. It starts off.
Aim at a nearby bike and press Activate to mount. Use W/S to accelerate or
brake and A/D to steer, or use the left stick. Press Activate again or turn
the toggle off to dismount and restore the previous camera view.

Spawn a glTF or GLB mesh instance with a node named exactly `rider` at the
player's feet. Use model +X as forward and put the root at ground level.
Leave the root transform to the ride system while mounted. Motion is
kinematic, with one ground ray, no reverse, no suspension and no obstacle
collision response.
