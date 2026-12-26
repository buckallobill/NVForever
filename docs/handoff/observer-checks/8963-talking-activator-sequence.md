# How does a talking activator play the `Talking` sequence of its own model while it speaks?

Priority: P3

Needs: Tale of Two Wastelands (Fallout 3's Oasis and MQ09 are its records); a save near
the Oasis's grove and one in the Enclave control room with President Eden; screenshots or
a short video while each speaks.

Spec: #8963, `docs/spec-notes/lipsync.md` §6.2 (and §6.1, observer-checks.md 59, for the
creatures' rule it follows).

Ours [design, engine choice]: while a line is said by the talking activator (or through
it), its model's `Talking` sequence is posed at the line's loudness, read from the
line's `.lip` (the largest mouth-shape weight now, 0 to 1 of the sequence); a line
without a `.lip` holds the middle. Harold's breathing `Forward` goes on beneath, and his
head goes back to its rest pose between lines. Eden's monitor's emittance and texture
scale follow the same level.

In the original:

1. Talk to Harold. While he says a long line, watch his face: does the head move with
   the words (stopping in pauses), or move at an even pace (a loop) whatever the words?
   Does the breathing go on while he talks? Does the head move during a line without
   words (a pause line) or a line of his that has no `.lip`?
2. In the control room, while President Eden speaks: does the monitor pulse with the
   words, or at an even pace, or not at all? Between his lines, is it at its brightest,
   its darkest, or in between?

Report: for each, "with the words", "even pace" or "still", and what each looks like
between lines (a screenshot of each between lines and in the middle of a line).
