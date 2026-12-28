# How does a script's camera shake depend on its values, and how does it end?

Priority: P3

Needs: any save outdoors, first person, xNVSE with JohnnyGuitar and JIP LN; the position
values of `HUDMainMenu` (`x`, `y`) at 20 pictures a second, as
p147_hud_shudder_with_control_10321 read them; the camera's turn for part 2.

Spec: #10355, `docs/spec-notes/ext-jg7.md` ("Camera shake and HUD shudder in the original"
and the SetCameraShake row).

Ours [observed for the HUD at `SetCameraShake 2 3`: a jump of 20.0 HUD units from its rest
in a changing direction, no fall in 2 s; design for the rest]: the HUD jumps 20 units for
any multiplier, every frame, without fading, and is put back at its rest exactly when the
seconds are up; the view turns like an explosion's shake of strength `multiplier` (at most
2), held steady; a second call replaces the first; 0 seconds stops it.

In the original, from a script or the console:

1. The multiplier: `SetCameraShake 0.5 3`, `1 3`, `4 3` and `10 3`. Read the HUD's distance
   from its rest over the whole 3 s each. Does the distance change with the multiplier, and
   does it fall towards the end of the 3 s (or after 2 s)?
2. The view: with the same calls, how far does the camera turn from where it looks (the
   largest angle in the 3 s), and does that change with the multiplier or fall over time?
3. The end: after `SetCameraShake 2 3`, is the HUD exactly back at its rest (`x`, `y` as
   before the call) once the 3 s are over?
4. Two calls: `SetCameraShake 2 3`, then 1 s later `SetCameraShake 0.5 1`. Does the second
   one replace the first (everything still after 2 s), add to it, or leave it as it is? And
   `SetCameraShake 2 0` during a shake: does it stop it?
5. A menu: open the Pip-Boy 1 s into `SetCameraShake 2 3` and close it 5 s later. Does the
   shake go on for the 2 s left, or did it run out while the menu was open?

Report: per case, the HUD's distance and the camera's largest turn by time.
