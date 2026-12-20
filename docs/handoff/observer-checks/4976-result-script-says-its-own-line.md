# What does the original do with a conversation line whose result script SayTo's that same line?

Priority: P3
Needs: either Tale of Two Wastelands installed on the original with a save before the Into
the Pitt bridge ambush (`DLC01PittWorld`, cell -2,-3), or a small test plugin (below);
unattended is enough with the plugin, the text and events logs or a video for the order
Spec: #4976, [dialogue.md](../../spec-notes/dialogue.md) §5.1 ("A result script that
repeats its own line")

Ours [hypothesis]: a `SayTo` from an NPC conversation line's begin or end result script,
naming that line's own speaker, listener and topic, is not said: the conversation's line
is the one playing (or just finished). The rest of the result script runs at its usual
time, and the SayTo still ends: the speaker's SayToDone blocks for that topic run in the
next frame, as for a SayTo that found no line to say. The case that raised it: the Pitt
bridge ambush's last line, `ThePitt.esm:002E3D`, whose end result script `SayTo`s the same
actor and topic; NVForever said it twice before the rule (#4976).

## Steps

- **With TTW:** go through Wernher's bridge ambush and note how many times the raider
  leader's closing line (`002E3D`) is heard, and the order of the line, its result script's
  effects (the ambush flag, Wernher's package) and the first shot.
- **With a test plugin:** an NPC conversation of two lines (A speaks, B answers), B's
  line with an end result script `SayTo <A's listener> <B's topic>` on B's speaker, and on
  B's speaker a script with `Begin SayToDone <that topic>` that sets a global. Run the
  conversation (`StartConversation`), then report:
  1. how many times B's line is heard;
  2. whether the global is set, and when: as B's line ends, a frame later, after a
     second playing of the line, or never;
  3. the same with the `SayTo` in B's begin result script instead: is B's line cut and
     started again, or heard once?
