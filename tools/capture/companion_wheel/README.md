# The companion wheel's buttons in the original

What the wheel itself changes when a button is pressed, and what it leaves to the companion's
line (#11078): [companion-wheel.md](../../../docs/spec-notes/companion-wheel.md) §3 to §5.

| File | What it is |
|---|---|
| `make_job.py` | writes the two capture jobs, `cwheel` and `creopen`; `--read` prints a finished run |
| `printed/cwheel.txt` | Veronica, Arcade and Cass: every switching button pressed 4 to 6 times, 2026-12-31 |
| `printed/creopen.txt` | Arcade: the wheel closed after each press and opened again, with his package, 2026-12-31 |

Columns: `menu` is `MenuMode 1075`; the next six are the companion's own script variables; `icon`
is the button's `user11` (1 is the other icon); then the words in the bar.

The original: Steam's 1.4.0.525 with its DLC, xNVSE 6.4.8 and JIP LN NVSE 57.30, from a save
outdoors with nobody hired. Copy the written `.steps.json` files where the capture plugin looks
for its jobs ([../README.md](../README.md)). The jobs change the companions: use a save you do
not keep.

Veronica's wheel did not open again after her first button (`menu` is 0 from
`veronica.near_far.open` on, and nothing changes), so her other three buttons are not measured.
Cass and Arcade answer those.
