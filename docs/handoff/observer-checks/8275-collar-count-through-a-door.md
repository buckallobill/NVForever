# Does Dead Money's collar go on beeping after a door taken inside a speaker's range?

Priority: P1
Needs: Dead Money with the collar on (`set NVDLC01Collars to 1` and the quest
`NVDLC01BombCollarQuest` running, god mode), a radio or speaker within its range (512 or
768 units) of a door with a loading screen
Spec: #8275, [radio.md](../../spec-notes/radio.md) §12

Ours: the speaker's script stops with its cell, so the quest's `iNumRadii` keeps counting
the player and the collar beeps on in the next cell, with nothing near [observed in ours for
a MoveTo]. If the original clears the count, this is the "too wide" range of the report.

1. Stand in range so that `bInRadius` of the reference and `iNumRadii` of the quest read 1.
   Go through the door. Read both at once and again after 1, 3 and 10 seconds. Does the
   collar beep on, and does it go off?
2. Go back through the door, to a spot out of range. Read both again.
3. The same with a MoveTo to another cell in place of the door.
4. Outdoors in the Villa: does anything differ when the door leads outside?
5. Is the reference persistent or not? If the cell has one of each, do both.
