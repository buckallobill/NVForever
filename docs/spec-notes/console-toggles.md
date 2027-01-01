# How long a console toggle lasts

What the original does with the console's toggles over a load, a save and a restart.
What NVForever does with it: [console design](../design/console.md), "World and render
toggles".

## Measured

Fallout: New Vegas 1.4.0.525 (Steam, unmodified), 2026-12-30, all jobs run again on
2026-12-31 with the same result, with xNVSE 6.4.8. Loaded: FalloutNV.esm, the four pre-order
packs, GunRunnersArsenal, HonestHearts, LonesomeRoad, OldWorldBlues and DeadMoney; JIP LN NVSE
57.30 for the main menu run only. The save stands on the Tops Casino's main floor at 12:32 PM;
the pictures were taken outdoors at Goodsprings at 12:00.

Each toggle was typed once, then again after the event; a toggle prints its new state, so
printing the same words both times means that the event had put it back. The script and its
printed output: [tools/capture/console_toggles](../../tools/capture/console_toggles/README.md).

| Toggle | After loading a save in the same run | After save, quit, start and load |
|---|---|---|
| `tgm`, `tdm`, `tcl`, `tai`, `tcai`, `tdetect`, `tg`, `ts`, `tws`, `tt`, `tlik`, `temo`, `twf`, `ToggleFootIK`, `tfow` | still switched [observed] | back to normal [observed] |
| `tm` | menus still hidden [observed, by picture] | shown again [observed, by picture] |
| `ToggleLODLand` | the far mountain and the water tower still gone [observed, by picture] | back [observed, by picture] |
| `tlv` | not known: its words are the same both times, and a view without leafy trees shows no difference [observed] | not known |
| `ToggleNavmesh` | the game closes when it is typed [observed, twice] | |
| `tscr` | not measured | not measured |

- **Through the main menu**: `tgm`, `tcl`, `tai` and `tg`, typed before quitting to the main menu
  and loading the save from there, were still switched [observed]; the others [hypothesis].
- God mode was checked by Health too: `player.damageav health 10` left it at 200 after the load
  in the same run, and took 190 to 180 after the restart [observed].
- Neither FALLOUT.INI nor FalloutPrefs.ini changed [observed]. So a toggle belongs to the running
  program: not to the save, and not to a settings file.
- With both on, `tgm` turns off god mode and demigod mode, and says so [observed]. That line is
  how `tdm` was read, since `tgm` was always typed before it.

[hypothesis] `tlv` lasts as the others do.
