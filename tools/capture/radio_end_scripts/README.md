# Do the end scripts of a radio station's lines run in the original?

Two tries at #11136, 2026-12-31, on stations other than those of radio.md §5. **Neither answers it.**

| File | What it is |
|---|---|
| `sequence_job.py`, `printed/radiosequence.txt` | the Honest Hearts message station, whose lines count `iradiosequence` up in their end scripts only |
| `end_scripts_job.py`, `printed/radioblack.txt` | Black Mountain's station, which has lines with a flagged end script, a plain one, and begin scripts as a control |

- **The message station:** on the Pip-Boy for about a hundred seconds in all, by itself and
  called by script, `iradiosequence` stayed 0. That fits end scripts that do not run, but
  nothing shows that a line was said: the ITR plugin's GetPlayingRadioTrack, -Text and
  -TrackFileName name songs, and gave nothing for the NCR station either, which is known to
  speak. So `line`, `words` and `file` say nothing about speech.
- **Black Mountain:** each call started something new (`lastsongplayed`, set by begin scripts,
  changed), but always from the station's own greeting, not from the topic given with the call.
  None of the three lines asked for was said, the control's neither. With the station's
  broadcast switched off, no call was taken at all.
- **Next:** the songs of Black Mountain's programme lead to its other lines, so listening to it
  for ten minutes or more should reach one with an end script. A recording of the sound would
  settle the message station.

The original: Steam's 1.4.0.525 with its DLC, xNVSE 6.4.9, JIP LN NVSE 57.30 and ITR. The jobs
start quests: use a save you do not keep.
