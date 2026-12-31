# What an emittance source lights: the measurement

The numbers behind the driven glow maps (#10359) in
[world.md](../../../docs/spec-notes/world.md) §8 "External emittance".

| File | What it is |
|---|---|
| `measure.py` | the mean color on the lamps and in rings around them, in matching pictures of the original and of NVForever; `--recalculate` works the halo out from the original's lamps without running the game |
| `printed/measure.txt` | what it printed for the numbers in the note |
| `../../../crates/fnv-world/examples/black_emittance_survey.rs` | counts what the rule reaches in the game data |
| `printed/survey.txt` | what that printed for the base game and its DLC |

The pictures are not in the repository.

## The places

Steam's unmodified game (1.4.0.525, English, with its DLC) and NVForever on the same unmodded
data. Eye position and angles in game units and degrees; pitch down is positive, as
`setangle x` takes it.

| Picture | World or cell | x, y, eye z | Pitch, heading | Hour | Weather | Size |
|---|---|---|---|---|---|---|
| `strip_night` | TheStripWorldNew | -600, -7000, 1419 | -10, 343 | 21 | NVTheStripWeather | 3840×2160 |
| `topsw_night` | TheStripWorldNew | -3600, -3000, 2200 | -5, 323 | 21 | NVTheStripWeather | 1920×1080 |
| `gomw_n_night` | GamorrahWorld | 5180, 2800, 2200 | -15, 180 | 21 | NVUrbanClear | 1920×1080 |
| `vlighth` | HooverDamIntPowerPlant01 | 3736, 4200, 11790 | -25, 0 | 12 | indoors | 1920×1080 |

**The original**, 2026-12-28, with xNVSE 6.4.8, JIP LN NVSE 57.30 and a small plugin of our own
that types console commands: `cow` or `coc` to the place, `tgm`, `tcl`, `set gamehour to`,
`set timescale to 1`, `player.setpos` and `player.setangle` (the feet are 118 under the eye),
`tm`, then the game's own screenshot key. `fw NVTheStripWeather` was typed outdoors too. It
seems to have done nothing in Gomorrah's courtyard: the sky there is not the Strip's, and it
matches NVForever's under NVUrbanClear, the courtyard's own weather. The weather was not
logged, so check the color of the sky before comparing.

**NVForever**, with the light glow, the bright pass (`neon-glow`) and Bloom on, and HDR output and
Physical lighting off: `--play --world <world> --pos=<x,y,z> --hour <h>
--weather <weather>` (`--cell` indoors), and `NVF_PLAY_TEST_CONSOLE` with `tcl`, `tfc`, `tm`,
`settfcpos` and `settfcangle` for the eye, `NVF_PLAY_TEST_SHOTS` for the picture 16 seconds in.

## Repeating it

```
python tools/capture/driven_glow/measure.py <folder with the pictures> main <build> --recalculate
cargo run --release -p fnv-world --example black_emittance_survey -- <Data dir> schemas/fnv schemas/nif
```
