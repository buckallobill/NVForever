# Does the dawn horizon show any sunrise glow before the climate's sunrise begins?

Priority: P3
Needs: a save outdoors near Goodsprings (or the Lake Mead spot of job o35_uw_dawn) in clear
weather (`fw 000FFC88`, NVWastelandClear); unattended; screenshots looking east and west at
the horizon, pitch 0-3°, and 45° up
Spec: #5857, [world.md](../../spec-notes/world.md) §6 "Night key beyond sunrise and sunset"
and "Dawn glow and the climate's sunrise"

NVDefaultClimate's TNAM puts the sunrise at 06:00-08:00 (36, 48 in tens of minutes)
[documented: FalloutNV.esm CLMT decode]. The original's sky 45° up over Lake Mead is
(5, 6, 11) at night, (9, 10, 17) at 05:32 and (66, 60, 77) at 06:02 [observed: o35_uw_dawn];
nothing was taken looking at the horizon, nor between 05:32 and 06:02.

Ours (since #5857): under Physical lighting the twilight glow (a band along the horizon in
the weather's sunrise colours) is held off until 06:00 and comes in with the sun's height,
to about 06:16 (`sky.rs` `dawn_glow_share`; over three game minutes of the clock before
#8403) [hypothesis: no glow before the climate's sunrise];
before, it opened with the sun 6.3° under the horizon, about 05:39, and drew a bright band
along the whole horizon at 05:53 (player report R-R84VRK45). With the display-value sky
(the default) the weather's colours start towards their sunrise key at 05:20
(`NIGHT_KEY_BEYOND`), evenly over the whole dome, with no band of its own [observed in
ours: 45° up over Lake Mead (23, 22, 29) at 05:32 against (12, 13, 19) at 04:32].

In the original, with `set GameHour to 5.5` and the clock running (or `set TimeScale to 1`
for a slow dawn), frames at 05:30, 05:40, 05:50, 05:56, 06:00, 06:03 and 06:10 looking east
(where the sun rises) and west, each at pitch 0-3° and 45° up. Report:

- the mean colour of the sky in a band about 5° above the horizon and of the sky 45° up,
  east and west, at each time;
- whether a brighter or warmer band lies along the horizon before 06:00, and from what time;
- the same at dusk, 20:00 to 20:40 looking west, for comparison (the observed series has the
  sky still lit at 20:06 and night by 20:36).

If a band shows before 06:00, the hold in `dawn_glow_share` should start that much earlier
(as a share of the sunrise's length, like `NIGHT_KEY_BEYOND`); if the sky stays night to
06:00, the hold is right as it stands.

## Answer, 2026-12-15

[observed: capture job `o45x3_dawn_horizon_5857` (batch o45, #8270), outdoor save
`nvfgsout` (Goodsprings, the weather the save had, clear to partly cloudy), `set GameHour`
to each time and 120 frames to settle (the clock runs at TimeScale 30, so each time is
about 1 game minute late). Frames looking east and west at pitch -2° and -45°. Mean RGB of
the sky about 5° over the horizon (screen rows 250-320, sky only looking east) and of the
whole frame at 45° up.]

| Time | East, ~5° over the horizon | East, 45° up | West, 45° up |
|---|---|---|---|
| 04:30 | (31, 33, 46) | (8, 8, 13) | (6, 7, 11) |
| 05:30 | (35, 36, 50) | (9, 10, 16) | (8, 9, 15) |
| 05:40 | (61, 60, 75) | (27, 27, 38) | (25, 24, 35) |
| 05:50 | (87, 82, 97) | (45, 42, 56) | (42, 39, 53) |
| 05:56 | (102, 94, 111) | (55, 50, 65) | (52, 47, 62) |
| 06:00 | (106, 98, 116) | (58, 52, 67) | (54, 49, 64) |
| 06:03 | (119, 108, 129) | (66, 59, 74) | (62, 55, 71) |
| 06:10 | (137, 122, 146) | (73, 64, 79) | (72, 63, 79) |
| 06:30 | (155, 130, 145) | (70, 59, 72) | (70, 59, 73) |

- The sky does **not** stay night until 06:00. It is night to about 05:30 (45° up (9, 10,
  16), as o35_uw_dawn's (9, 10, 17) at 05:32), then the whole dome brightens from about
  05:40, east and west about alike.
- From 05:40 the eastern horizon is brighter than the sky above it, but **cool**:
  lavender-blue, blue the highest channel. There is no warm or orange band before 06:00.
  Red overtakes blue along the eastern horizon only between 06:10 and 06:30.
- Dusk, west: (54, 46, 53) at 45° up at 20:00, (44, 38, 46) at 20:06, (34, 30, 38) at
  20:12, (20, 19, 26) at 20:20, night (6, 7, 11) from 20:30. The horizon band was warm at
  20:00, (51, 41, 36).

For #5857: holding the warm twilight glow until sunrise fits the original. The sky's
general brightening, and a lighter but cool horizon, start about 05:35-05:40, so a
dome that stays night until 06:00 would be too late.
