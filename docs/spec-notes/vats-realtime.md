# Real Time V.A.T.S.

[design] Real Time lets the player move and aim at normal speed. It highlights
one body part near the crosshair and shows the chance to hit. V enters or exits
Real Time. Controller B exits it. Opening it runs the VATS menu script blocks
once without pausing play.
[Design and controls](../design/vats-mode.md#22-real-time-2026-12-10-the-owners-answers-2026-12-11).

[design] Other co-op players are excluded from aim assist. Assisted rounds and
blows use the displayed chance. A gun miss aims wide. A blow with the target
out of reach or blocked falls back to an ordinary swing.
[Targeting](../../engine/nvf-play/src/vats_mode/realtime.rs),
[melee and gunfire](../../engine/nvf-play/src/combat.rs).

[design] A ready gun fires on the press, even on entry or with no target lit.
The weapon keeps its firing interval. A pull during recovery or reload cannot
queue a shot, even with the Semi-Auto Shot Queue enabled. Automatics keep
their spin-up and fire while held. Only rounds fired this frame use its aim.
An assisted burst stops at the round that jams or breaks the gun, and only
assisted rounds that fired spend shot AP.
[Aim and AP accounting](../../engine/nvf-play/src/vats_mode/realtime.rs),
[trigger handling](../../crates/fnv-combat/src/attack.rs),
[burst interruption](../../engine/nvf-play/src/combat.rs).

[design] The attack's AP cost is split among its rounds or blows. While Real Time
is on, AP drains at two points per second and does not regenerate. The style
ends when there is too little AP for another round or blow.
[AP rules](../design/vats-mode.md#22-real-time-2026-12-10-the-owners-answers-2026-12-11),
[AP regeneration](../../engine/nvf-play/src/vats_mode.rs).
