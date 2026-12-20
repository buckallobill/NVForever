# Does a light a script places with PlaceAtMe shed its light, and do a placed fire's flames burn?

Priority: P3
Needs: the console; night outside Goodsprings (any save there); screenshots
Spec: #4884, #4885 (docs/design/campfires.md, `engine/nvf-play/src/dropped.rs`
`DroppedLight` and `AddonNode`, `engine/nvforever/src/lights.rs` `dropped_lights`)

Ours since #4885, in single player as in co-op: a reference a script creates from a light
base (`PlaceAtMe` of a LIGH, such as the vanilla flickering `FireBrightOrange` 0x00076D9E)
sheds the light a placed reference of that base sheds (its colour, radius and flicker),
and a created reference's add-on nodes emit their particle effects as a placed reference's
do (the vanilla `FXFireSmall01`, whose flames are its add-on node's, shows its flames).
Before #4885 a created light lit nothing and a created fire showed no flames.
[hypothesis: the original lights created references as it lights placed ones; not
checked in the original]

At night (`set GameHour to 23`) outside Goodsprings, open the console and run
`player.PlaceAtMe FireBrightOrange 1`, then `player.PlaceAtMe FXFireSmall01 1` a few steps
away. Screenshot each before and after, from the same spot. Report:

- whether the ground around the placed light brightens, and whether the light flickers;
- whether the placed `FXFireSmall01` shows flames and smoke, or only its logs or nothing;
- whether both survive a save and reload (and still light/burn after it).

Compare with NVForever's `created-fire-light` smoke scenario at the same place and hour.
