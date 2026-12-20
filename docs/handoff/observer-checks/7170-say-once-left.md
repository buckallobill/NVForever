# Is a Say Once greeting spent when the player leaves before answering its choices?

Priority: P2
Needs: a save in Goodsprings with Ghost Town Gunfight (VMS16) at stage 60 (Ringo told the
town is ready); a person at the keyboard; a screenshot of each topic list.
Spec: issue #7170; docs/spec-notes/dialogue.md (Say Once).

**What NVForever does now.** A Say Once line is remembered as said when it is spoken
(`Game::mark_said`), so leaving the conversation (Tab) under its choices spends it: the
next talk gives the speaker's next greeting, and the left line's choices are not offered
again unless another line offers them [hypothesis: as the wiki's "said only once"].
Only when the world ends a co-op conversation (this player down, a loading screen, the
player and the speaker apart, combat) is a Say Once line whose choices were not answered
kept unspent (`Game::keep_unanswered_line`) [design, #7170].

Sunny Smiles' greeting at stage 65 (INFO 0x00105CC5, VFreeformGoodsprings, Say Once) is
the one line that offers VFreeformGoodspringsGSSunnySmilesTopic008, whose answer
(INFO 0x00105D09) sets stage 70 [documented: FalloutNV.esm via fnvtool dialogue lines].
In NVForever, leaving under it leaves the quest at 65: her next greeting is 0x00106570 (no
choices) and the topic list offers only her freeform topics [observed: fnvtool script run,
the ghost-town-gunfight walkthrough to stage 65, then talk, leave, talk].

**In the original.**

1. Load the save. Tell Ringo the town is ready (his "ready" line, INFO 0x00105CC2, sets
   stage 65 and sends Sunny to the gas station with her Dialogue package).
2. Let Sunny greet the player. As soon as her choices show, press Tab to leave.
3. Talk to Sunny again. Report her greeting and the topics offered: is "VFreeformGoodsprings
   GSSunnySmilesTopic008" (the "let's go" answer) among them?
4. If not: does anything else bring it back (waiting an hour, leaving the cell, a save and
   load)?

The answer says whether the rule above should also hold for a conversation the player
leaves, in single player.
