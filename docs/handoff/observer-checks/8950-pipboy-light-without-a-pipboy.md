# What the Pip-Boy light does while the Pip-Boy controls are locked

Priority: P3
Needs: a save from later in the game, at night or in a dark room; the console.
Spec: #8950; `docs/spec-notes/controls.md` §5.3; `engine/nvf-play/src/flashlight.rs`.

Answered by p86a_pipboy_light_without_a_pipboy_8950 and
p86b_pipboy_light_without_a_pipboy_8950: with the Pip-Boy control group off, holding the
Pip-Boy key does not switch the light on; with it free the key works whether or not a
Pip-Boy is worn or carried. Two cases with the group off are open, where NVForever lets the
light be switched [hypothesis].

In the original:

1. Switch the light on, then run `DisablePlayerControls 0 1`, and hold the Pip-Boy key for
   two seconds. Does the light go off?
2. With the light off and the same lock, run `TogglePipBoyLight 1`. Does it come on?

Report yes or no for each. `EnablePlayerControls` gives the controls back.
