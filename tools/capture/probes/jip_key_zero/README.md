# NVForever #9404 — JIP key zero
2026-12-26. Original Fallout New Vegas (runtime 040020D0), Steam under Proton 11.0, xNVSE 6.4.8 and JIP LN 57.30. Isolated game directory and prefix. Only FalloutNV.esm in the gameplay run.

[observed] SetOnKeyDownEventHandler and SetOnKeyUpEventHandler registered with 0 did not receive any of the tested nonzero keyboard events. This supports exact matching for the PR. It does not distinguish an ignored registration from an exact match on a never-emitted code.

First run (menu.log): both edges registered in order 0, 36, 37 with identically numbered callback names. J and K each generated their matching pair only.

Second run (gameplay.log): place the supplied gr_key9404.txt in Data/NVSE/Plugins/Scripts and the .gek files in Data/NVSE/user_defined_functions in an isolated copy. Start the game and use coc GSDocMitchellHouse from the menu. With the console closed and the HUD active, X11 key input via xdotool sent J K L H L K J. The log excerpt covers only that sequence. The numbers in callback names are labels, not the filters. See the registration file.

- J (36) and K (37) each fired twice down and twice up.
- L (38) fired twice down and twice up using the first run's zero callbacks (Down0/Up0), demonstrating those functions work.
- The new zero callbacks (Down38/Up38), registered last, never fired. H had no dedicated handler.
- All 12 expected lines matched in order. No claim about controller events, omitted filters or synthetic key code 0.
