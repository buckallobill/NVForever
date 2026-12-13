# Does a line whose begin script kills its speaker still run its end script?

Priority: P2
Needs: a female character with Black Widow (or `player.addperk BlackWidow`) in the Tops,
VMQTops far enough on that Benny is in his suite (or the console steps below); a person at
the keyboard; a screenshot while the line is shown and one after the fade in.
Spec: issue #7220; docs/spec-notes/dialogue.md (result scripts).

**What NVForever does now.** A conversation whose speaker dies, is disabled or deleted ends:
between lines at once, as before; while a line is being said, that line is said to its end,
its end script runs and the conversation closes after it, offering nothing more
(`Game::update_dialogue`, `Game::finish_line`) [hypothesis, #7220]. Before #7220 the
conversation ended in the frame the speaker died, without the line's end script.

The case that needs it: Benny's seduction scene in his suite. The choice
VDialogueBennyBennyTopic020 says INFO 0x0014785A, whose begin script is
`BennyREF.KillActor` and whose end script is the only place that sets
`vBennySexTimer.bSexSceneDone` 1; the quest's script (SCPT 0x001672AF) takes
MQ08AllBlackedOutISFX off, fades in and gives the controls back only when it is 1
[documented: FalloutNV.esm, the line's result scripts and SCPT vBennySexTimerScript via
fnvtool script decompile]. Without it the screen stays black for good (a player's report,
#7220). Benny's line VDialogueBennyBennyTopic024 (INFO 0x00147851) disables him in its
begin script the same way.

**In the original.**

1. Take the seduction lines with Benny in his suite to the black screen (or, from the
   console: `player.addperk BlackWidow`, `DisablePlayerControls`,
   `imod FadeToBlack2sISFX`, `StartQuest vBennySexTimer`, `set vBennySexTimer.bRunTimer to 1`
   next to Benny).
2. Pick the line that kills him in his sleep. Is its text shown to its end while the screen
   is black? Screenshot it.
3. Does the screen fade in and do the controls come back? Is Benny's body on the bed
   (BennyBedMarkerREF) and his suit (BennySexSuitREF) on the floor? Report
   `GetQuestVariable vBennySexTimer bSexSceneDone` (or `sqv vBennySexTimer`).

The answer says whether the line is said to its end (as NVForever now does) or cut with only
its end script run.
