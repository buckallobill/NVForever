# JIP keyboard event filters (#9403, #9404)

[design] Match the first argument of `keydown` and `keyup` exactly. An explicit
filter of 0 therefore rejects nonzero key codes. Other event filters are unchanged.

Ported from [Forever-Sunset c9d232c85](https://github.com/FadedLight/Forever-Sunset/commit/c9d232c854cc7f402e9e86c4edefc9142bb8a0c1).

## Original-game check

[observed: 2026-12-26, Fallout: New Vegas 1.4.0.525 (040020D0), Steam under
Proton 11.0, xNVSE 6.4.8, JIP LN 57.30, console output captured with `con_SCOF`,
committed probe `tools/capture/probes/jip_key_zero/` (`gr_key9404.txt`,
`kDown0.gek`–`kDown38.gek`, `kUp0.gek`–`kUp38.gek`) and printed outputs
`menu.log` and `gameplay.log`]
An explicit 0 did not act as a wildcard for either `SetOnKeyDownEventHandler`
or `SetOnKeyUpEventHandler`. Each registration used a separate function that
printed its own label and the key code it received.

1. At the main menu, register filters 0, 36 and 37 in that order for each
   event. J and K each triggered only their matching down and up handlers.
2. In a second run with only FalloutNV.esm, register 36, 37, 38 and 0 in
   that order for each event. Assign the first run's zero callbacks to 38
   and fresh callbacks to 0. Enter `GSDocMitchellHouse` with `coc`, close
   the console and send J K L H L K J with xdotool while the HUD is active.

| Gameplay filter | Down calls | Up calls |
| --- | ---: | ---: |
| 0 | 0 | 0 |
| 36 (J) | 2 | 2 |
| 37 (K) | 2 | 2 |
| 38 (L) | 2 | 2 |

Printed output (`tools/capture/probes/jip_key_zero/gameplay.log`):

```text
K9404 Down36 received 36
K9404 Up36 received 36
K9404 Down37 received 37
K9404 Up37 received 37
K9404 Down0 received 38
K9404 Up0 received 38
K9404 Down0 received 38
K9404 Up0 received 38
K9404 Down37 received 37
K9404 Up37 received 37
K9404 Down36 received 36
K9404 Up36 received 36
```

All 12 calls arrived in order. H had no matching filter and produced no calls.
The callbacks previously assigned to 0 fired for L, confirming they worked.

The test cannot distinguish an ignored registration from an exact match on
a code the keyboard never emits. It did not cover omitted filters, synthetic
events with code 0 or controller input.
