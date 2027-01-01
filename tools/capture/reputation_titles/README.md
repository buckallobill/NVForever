# The original's reputation titles on screen

The title, description and Vault Boy face of each of the 16 pairs of fame and infamy level
(#10912): [reputation.md](../../../docs/spec-notes/reputation.md) §3, the words in
[screen-strings-observed.md](../../../docs/spec-notes/screen-strings-observed.md) "Reputation titles".

`make_job.py <out folder>` writes the capture job `reptitles`. For each pair it sets one of the
two values with `SetReputation`, which opens no box, raises the other with `AddReputationExact`,
photographs the box and presses its Ok; then the other way round. The last box is a loss back to
nothing. The words are read off the pictures by eye; the pictures stay private. The script reads
only the values, the box's icon tile and whether each of the two sounds plays.

Two things to know:
- `CloseAllMenus` hides the box but leaves it first in the queue: every later box is that one
  again. Only the button takes it away.
- The first box of a game opens together with the help page on reputation. The job answers both first.

The original: Steam's 1.4.0.525 with its DLC, xNVSE 6.4.8 and JIP LN NVSE 57.30. Copy the written
`.steps.json` where the capture plugin looks for its jobs ([../README.md](../README.md)), and use
a save you do not keep.
