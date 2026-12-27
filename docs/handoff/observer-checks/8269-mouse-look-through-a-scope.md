# Does the mouse turn the view more slowly through a scope?

Priority: P2
Needs: any save with a scoped gun and one with plain iron sights; a way to send a fixed number
of mouse counts (a script or a tool on the machine); screenshots, or `player.GetAngle Z` in the
console. Can run unattended if the counts can be sent.
Spec: #8269; [weapon-scopes.md](../../spec-notes/weapon-scopes.md) §5a

NVForever now [design]: a mouse count turns the view by the same angle zoomed or not. Through a
scope one count then moves the picture several pixels, and slow aiming is jumpy. The settings
Match Hip-Fire Speed (off by default) and Aim Sensitivity (100% by default) change it.

In the original, with the default mouse settings and the acceleration of the system off:

1. Unzoomed, note the player's Z angle, send 200 counts to the right in small steps, note it
   again.
2. The same down the sights of a gun without a scope.
3. The same through a scope, and through one with a stronger zoom.

Report the turn of each in degrees, and each gun's zoom. If the turn is smaller when zoomed, does
it go with the field of view (by its angle, or by the tangent of half of it) or is it one factor?

**Not for an unattended run** (2026-12-26): the capture plugin sends no mouse movement, and the one
script function that does (SUP NVSE's `FakeMouseMovement` [documented: GECK wiki]) may move the
PC's own pointer; its page does not say. A person can do it with a measured stroke of the mouse
along a ruler, three times for each gun.
