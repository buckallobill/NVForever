# What does a reference's first `GetSecondsPassed` give after its cell loads again?

Priority: P1
Needs: a save next to a door to an interior, unattended; a probe plugin with one activator in
the interior
Spec: #10226, [scripts.md](../../spec-notes/scripts.md) §5, GetSecondsPassed

NVForever starts the script clock of a cell's references again when the cell loads: the first
GameMode run counts the time since the load, a frame or so, not the time the player was away
[observed in part, see the end].

1. The activator's script writes `GetSecondsPassed` of its first five GameMode runs after each
   load to variables, and counts its OnLoad runs.
2. Enter the interior, stay 10 s, leave by the door, wait 60 s of play outside, go in again.
   Read the variables.
3. The same with enough other cells visited in between that the interior is read again and
   OnLoad runs (the capture jobs p101a to p103d show how).
4. The same with `coc` in place of the door, and once more after loading a save made outside.

Report the five values and the OnLoad count of each visit, first visit included.

**Partial answer** (capture p123c_seconds_passed_after_a_load_10226, 2026-12, incomplete)
[observed]: the first `GetSecondsPassed` after coming back was one frame (0.015-0.016 s) after
60 s away, when OnLoad ran again, and after 20 s away, when it did not. Still open: the same
after PurgeCellBuffers, and after loading a save made outside.
