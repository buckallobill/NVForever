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

## Answer, 2026-12-15

[observed: capture jobs `o45w3_placed_light_4884` and `o45w4_light_reload_4884` (batch o45,
#8270), from the outdoor save `nvfgsout` (Goodsprings, in front of the Prospector Saloon,
made for this). `set GameHour to 23`, no weather forced. `player.PlaceAtMe
FireBrightOrange 1` at the player's spot, `player.PlaceAtMe FXFireSmall01 1` 250 units to
the east, then frames from 450 units south of the light, before and after, close up, and
after a console `save` and reload. Mean colour of screen areas, RGB 0-255.]

- **The placed `FireBrightOrange` (a small orange, flickering light) shows no
  pool of light.** The ground and clutter around it read (27, 26, 30) before and (31, 29,
  31) after, a slight warming at most, and the close-up 180 units off shows no orange on
  the ground. The ground around the fire, 250 units off, did not change either: (37, 36,
  42) before and after.
- **The placed `FXFireSmall01` shows its flames** (orange flames, no smoke seen), both at
  once and 70 frames later. It lights the ground around it little or not at all.
- **After a save and reload** the fire is still there and still burning. The light can't
  be told apart, as before.
- Earlier tries from the `nvftest` save crashed the original whenever they went outdoors
  (jobs `o45a`, `o45h`, `o45p`, `o45q`), and the run that placed both and saved left a save
  that crashed on load. From `nvfgsout`, without `set TimeScale to 1`, nothing crashed. A
  separate run setting TimeScale to 1 outdoors (`o45y`) did not crash either: the cause is
  unknown.

So the original differs from ours (#4885): a script-created light base sheds no visible
light there, while a created fire's add-on flames do show. Whether a created light lights
nothing at all, or only too weakly to see with so small a light, is not settled: a larger light
base would tell.
