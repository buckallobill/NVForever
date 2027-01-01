# How far a radio station's conversation gets in the original

What a `StartRadioConversation` does with nobody listening, on the Pip-Boy, beside a radio in the
world, and with the station disabled in a line (#10955):
[radio.md](../../../docs/spec-notes/radio.md) §5.

| File | What it is |
|---|---|
| `make_job.py` | writes the five capture jobs; `--read` prints a finished run |
| `printed/radiotalk.txt` | the NCR Emergency Radio (one line a call): which calls start a line, 2026-12-31 |
| `printed/radioends.txt` | the same station: whether a line heard to its end runs its end script, 2026-12-31 |
| `printed/radionear.txt` | Hanlon's station (eight lines, each said once), in its own cell: its speaker gone, then back, 2026-12-31 |
| `printed/radiotuned.txt` | the same lines with only the Pip-Boy tuned to them, far away, 2026-12-31 |
| `printed/radioleft.txt` | the same lines heard beside the speaker for the first 16 s, then the player gone to Goodsprings, 2026-12-31 |

How to read them:
- The NCR lines' begin scripts set one of the quest's variables from 1 to 2 or draw new
  `ilastgeneral` numbers: a change is a line that started. Their end scripts set `ftimer` to 0,
  which the call itself does too: no reading shows a reset later than the call, or the quest's own
  after ten seconds.
- For Hanlon, `last_line` turns 1 with the begin script of the eighth line: the conversation got
  to its end. `ended` would count up from 5 with the end script of each line before it, and never
  did. `playing` is `IsRadioPlaying`; the station's own static counts as playing.
- `hour` is the game's clock: 0.01 is 1.2 s at the usual timescale of 30. A reading is 80 frames,
  not a fixed time, and the number in a case's label is not seconds. `radiotuned` was run before
  the clock was added.
- The original pauses for several seconds between two lines, so the whole speech takes far longer
  than its sound files: watch for at least two minutes before calling a conversation stopped.
- In `radiotuned` the first call was not over when the second was made, so it shows only that a
  conversation on the Pip-Boy gets to its end.

The original: Steam's 1.4.0.525 with its DLC, xNVSE 6.4.9 and JIP LN NVSE 57.30. The jobs start
quests and end with Hanlon's death: use a save you do not keep. Copy the written `.steps.json`
where the capture plugin looks for its jobs ([../README.md](../README.md)).
