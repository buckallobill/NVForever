# Creatures' hits, guns and armor

How much Health a hit takes from the player at a given DT and DR, and how often creatures strike,
in the original and in NVForever (#10889, #10893), and
what a hit takes off the armor's condition (#6157). What came out is in
[combat-rules.md](../../../docs/spec-notes/combat-rules.md) §10.2; the printed output behind it is
in [counts/](counts/).

| File | What it is |
|---|---|
| `make_scripts.py` | writes the in-game scripts of a job; its header explains every log line |
| `run_original.py` | plays them in a copy of the original |
| `analyze.py` | reads a log and prints the hits beside the rule, and the pace |
| `analyze_wear.py` | reads a log of the `worn` and `wear` jobs and prints the armor's loss per hit beside two rules |
| `jip-all-off.ini` | JIP LN's game patches, all switched off |
| `counts/` | the output for each run: of `analyze_wear.py` for `original-worn-wear-rule`, `-wear2` and `-wear3`, of `analyze.py` for the others |

The scripts use script functions only. They read and patch no game program, nor its memory. The
raw logs hold paths of the PC they were made on and are not here.

## The runs

December 29, 2026, 8:41 to 9:51 PM US Eastern, one Windows 11 PC; those marked so
on the 30th. Place: the Searchlight
Airport runway, WastelandNV 37000, -117160, one creature at a time. The player is level 1, stands still with
nothing worn (except in the `worn` cases) and has 50,000 Health and full poison resistance.

| Output in `counts/` | Program | JIP's patches | Job | Length | Remarks |
|---|---|---|---|---|---|
| `original-full` | original | off | `full`, first version | 7.6 min | worn cases skipped, the spore carrier never struck |
| `original-full-jip-defaults` | original | defaults | `full`, first version | 5.8 min | worn cases skipped |
| `original-extra` | original | off | `extra` | 4.4 min | worn cases void, see "Runs that failed" |
| `original-guns` | original | off | `guns` | 1.0 min | |
| `original-worn` | original | off | `worn` | 1.3 min | |
| `original-wear` | original | off | `wear` | 1.4 min | |
| `original-worn-wear-rule` | | | | | the same two logs, by `analyze_wear.py` |
| `original-wear2` | original | off | `wear2`, first version | 1.4 min | seven cases at other DT than planned, see below |
| `original-wear2-jip-defaults` | original | defaults | `wear2`, first version | 1.4 min | the same |
| `original-wear3` | original | off | `wear3` | 1.7 min | |
| `original-wear3-jip-defaults` | original | defaults | `wear3` | 1.5 min | crashed as its ninth and last case began |
| `original-guns-parts` | original | off | `guns`, four starts | 2.0 min | `run_original.py` at 7bf020cdb, December 30, 12:48 AM, nobody at the PC |
| `original-full-2` | original | off | `full` | 6.8 min | the same script, 12:50 AM; three worn cases and the spore carrier not valid, see below |
| `original-short-jip-defaults` | original | defaults | `short` | 0.9 min | the same script, 12:57 AM |
| `original-full-3` | original | off | `full`, today's | 5.7 min | `run_original.py` at 55d8411cd, December 30, 1:11 AM, nobody at the PC; every case valid |
| `original-extra-2` | original | off | `extra`, today's | 3.5 min | the same script, 1:17 AM; every case valid |
| `nvforever-0.10.2-full`, `-guns`, `-worn` | NVForever 0.10.2 | not applicable | `full`, `guns`, `worn` | 6.2, 0.9, 1.4 min | |
| `nvforever-5fff421f6-full`, `-guns`, `-worn` | our build of main at 5fff421f6 | not applicable | `full`, `guns`, `worn` | 7.0, 0.9, 1.2 min | |
| `nvforever-a5c59519ec-full`, `-guns` | our branch with DR before DT (#10893) at a5c59519ec | not applicable | `full`, `guns` | 7.0, 0.9 min | December 30, 12:14 to 12:22 AM, nobody at the PC |

- **First version**: the scripts of the first two runs were an earlier state of
  `make_scripts.py`. It didn't log the game's clock, waited longer between cases, gave the Hard
  and DR 30 cases two DT steps of four hits, looked for the helmet in the wrong slot and placed the
  spore carrier too far away. The measuring lines were the same.
  The first `wear2` gave the creatures a gun they can't hold, which ended the placing script early: the
  DT steps of its seven creature cases were not those planned. The hits log the DT they met, so they count;
  `wear3` ran the planned ones.
- **`full` and `extra` since then**: every run of them above but `original-full-3` and `original-extra-2` still had three cases in worn armor, which never gave a valid
  result in the original, and only placed the spore carrier near the player, without moving it there. Both are
  changed now, and those two runs are of today's scripts; the other cases are the same. The scripts of `guns`, `short`, `worn`, `wear` and `wear3` are byte for
  byte what `make_scripts.py` writes today.
- **Damage** in the output is the Health a creature's blow took at DT 0 and DR 0 on Normal in the original, no critical:
  the `DT 0` lines of `original-full-3`, all six creatures. For the guns it is not given; their DT 0, DR 0 case shows it.
- **Cases that aren't valid** are marked `NOT VALID` in the output, with the reason: no hit, cut short, a DT step
  without a hit, or worn armor that gave no DT and didn't wear. No value in the notes comes from one, except that the last
  case of `worn` shows this last fault on purpose.
- **Original**: Fallout: New Vegas 1.4.0.525 (Steam), English, no mods, xNVSE 6.4.8, JIP LN NVSE
  57.30, about 99 frames a second. The window was set to 800x600 in
  `FalloutPrefs.ini`; on this PC another program most likely stretched it over the 5120x2160 monitor (seen in
  a later run with the same settings, not checked in these). A small plugin of our own was loaded too,
  which logs the frame rate. The scripts don't use it, and it isn't here.
- **NVForever** ran the same scripts on the same game data with a new settings folder, at about
  165 frames a second, window 1280x720. The `JIP` line of its logs shows stored values only.
- **The PC**: nobody used it during the original's `full`, `guns`, `worn` and `wear` runs, nor during
  `nvforever-5fff421f6-worn`. During
  `original-full-jip-defaults`, `original-extra` and the `full` and `guns` runs of 5fff421f6 there was some keyboard or
  mouse input to the PC, and a video played on another monitor during NVForever's. Whether any
  input reached a game isn't known. There was none during either
  `wear3` run. For `wear2` it wasn't recorded, except that the last 55 seconds of the run with JIP's defaults had none. No hit's Health is out of line.
- **Crashes while closing**: Windows' log shows that the original crashed in `nvse_1_4.dll` as it closed,
  after `full` (all four), `extra` (both), `guns` (in parts too), `short`, `worn` and `wear`. Every log had its `DONE` line before that, so no measurement was cut short.
- **Two hits of `wear3`** show more wear than either rule: 21.0 (patches off) and 11.9 (defaults). In both
  cases the player's Health was already lower at the case's check, by what hits before the first logged frame
  take. The extra wear is what the run's rule gives for those hits.
- **Small losses**: in NVForever's `guns` and `worn` runs the player also lost tiny amounts of Health,
  frame by frame, in the first seconds of the first case: 33.94 in all in `nvforever-5fff421f6-guns`, about 1 in
  the runs of 0.10.2. They blur that case (16.10 to 16.14 in place of 16.06). The cause was not looked into.

| File | SHA-256 |
|---|---|
| FalloutNV.exe 1.4.0.525 | `3a87f92f011e5dc9179ddf733cf08be2b39ea6e5b7a8a9e3a9a72dafcc1b104d` |
| nvse_1_4.dll 6.4.8 | `8070015bd8bda83db203d606bb06f7c86cf04f35edc21cdf18e49ca6628dc66e` |
| jip_nvse.dll 57.30 | `9d2779647ed0ce63043390f47fc978e3234af8e558dc6cb6bcb231478a2d74d4` |
| nvforever.exe 0.10.2 | `459f243d5af326a4337c7968d775ed5d894b0ee23a928c45e1630648b88cdf90` |
| nvforever.exe, our build of 5fff421f6 | `0082b71973e4a54ffc7e99b07db0ceac43c86d8c490cadfabd8f9d4ced0b02bd` |
| nvforever.exe, our build of a5c59519ec | `858bd3251e068a15adde14a484f9d343d08e6ae9609be65dc78f1c1a76bbb03e` |

## Repeating it in the original

1. Make a copy of the game with xNVSE and JIP LN as [casino_luck](../casino_luck/README.md)
   describes (its steps 1 to 4).
2. With Steam running, from the root of this repository:

   ```
   python tools/capture/creature_dt/run_original.py C:\CreatureDT extra guns worn
   python tools/capture/creature_dt/analyze.py C:\CreatureDT\creaturedt-extra.log C:\CreatureDT\creaturedt-guns-1.log C:\CreatureDT\creaturedt-worn.log
   ```

   About 8 minutes. `guns` is played in four parts, so its logs are `creaturedt-guns-1.log` to `-4.log`: name all four. `full` plays all six creatures at six DT values, about 8 minutes more. Leave the PC alone
   meanwhile.
3. With JIP LN's defaults: `run_original.py C:\CreatureDT short --jip-defaults`, about 45 seconds.
4. The armor's wear: `run_original.py C:\CreatureDT wear2 wear3`, then the same with `--jip-defaults`, about
   8 minutes in all; read with `analyze_wear.py`.

The copy's settings must name your graphics card. The script takes the name from your own
`Documents\My Games\FalloutNV\FalloutPrefs.ini`, which it only reads; without one there, start the game
once from Steam or add `--device "<name>"`. It stops if the game opens its launcher all the same, and closes that launcher.

The scripts start a new game, travel to the runway and close the game by themselves. The
window is set to 800x600, as in the first runs; the frame rate can differ on another PC.

**Jobs with armed troopers are played in parts**, a new start of the game after each trooper: `guns` in four,
`wear2` in three, `wear3` in two. In the original's logs from before this change the next case began 58 times after a creature without a crash.
After a trooper with a gun it began 12 times, and 5 times the game crashed first or just then, 1 to 4 seconds after the
last case's end. No first case of a start crashed. That clearing the armed trooper away is the
cause is a [hypothesis]. A part is the same script with fewer cases (`tests/test_creature_dt.py` compares them).

If the game crashes in the middle of a job or part, the script starts that one again, three starts at most, and
keeps the cut-off log.

It says how many cases were valid and names the others. For `worn`, one `NOT VALID` is right: the case that sets
DamageThreshold to 0 on purpose.

`run_original.py` played the five original runs of December 30 in the table, each at the first start. Another
script of ours started the earlier ones.

**What counts as agreement**: at 30 DR and 20 DT the radscorpion takes 22 with
JIP's patches off, and 28 with its defaults. A critical would give 64 and 70 by the rule; none landed in
the original's runs at these values on Normal, only on Hard (96, patches off). The amounts don't vary, so one hit of each is
enough. The pace does vary: compare averages over many gaps, by the game's clock.

## Repeating it in NVForever

```
python tools/capture/creature_dt/make_scripts.py OUT full moveto
nvforever.exe --play --cell 9,-29 --data "<Data>" --mod-layer "OUT\Data" --window windowed --size 1280x720 --fps
```

with `NVFOREVER_HOME=<new empty folder>`, `NVF_REPORTS=0`, `NVF_PLAY_TEST_MUTE=1`,
`NVF_PLAY_TEST_UNATTENDED=1` and `NVF_FPS_LOG=5`. The log is
`<home>\mods\GameRoot\creaturedt.log`.

## Runs that failed

None of these is used.

- First try: xNVSE refused a script, because a variable had the name of a command. Nothing measured.
- A trial: the runway marker exists only once its cell is loaded, so the player never left the start
  house. Nothing measured.
- One run was stopped after 106 seconds: a helper that kept the game behind other windows slowed it
  to 14.5 frames a second.
- One run failed at its second case: a check asked for full Health, and `SetAV` doesn't heal.
- The worn cases of the two `full` runs of the original: the check looked for the helmet in the wrong slot.
- The worn cases of `original-extra` and `original-full-2`: no DT applied, 60 a hit. The script had set DamageThreshold to 0
  with `SetAV` before the armor went on. Those cases are no longer in either job; `worn` does them alone. The last case of `original-worn` repeats this on purpose,
  with the same result.
- The spore carrier in `original-full` and `original-full-2`: it stood 223 and 214 units away and slept on. In the
  runs where it struck it was placed 51 to 60 units away. It is moved to the player now, and the check fails it beyond 190.
- `run_original.py`, first try, 9:34 PM: the game quit before its main menu and opened its launcher, and
  the launcher rewrote the user's own `FalloutPrefs.ini` with the same content. The copy's settings had no
  `sD3DDevice` line, unlike those of the runs above; that this was the cause is a [hypothesis].
- `run_original.py guns`, second try, 9:40 PM, with that line: no launcher, but the original crashed
  (access violation in `FalloutNV.exe`) after 49 seconds, just after the trooper of the fourth and last
  case was placed. Why is not known: the scripts were the same as in `original-guns`. The three cases it finished
  gave the same amounts as there. The copy differed from that run's in window size, autosaves (on here,
  off there), graphics settings and our frame rate plugin; none was tested as the cause. Later `original-wear3-jip-defaults`
  crashed in the same place by Windows' log, also as a trooper with a gun was placed or had just
  started, in the first copy with autosaves off. So the second copy's settings can't be the only cause;
  most such cases ran through. The script now turns autosaves off too.
- `run_original.py guns`, third try, December 30, 12:41 to 12:43 AM, autosaves off, with new starts after a crash: all three
  starts crashed as the case after a trooper began, after two, two and one finished cases. Their amounts were those of
  `original-guns` again. Since then the job is played in parts.
- NVForever, first try from the start house: `MoveToCell` doesn't move the player there. Started
  outdoors instead.
