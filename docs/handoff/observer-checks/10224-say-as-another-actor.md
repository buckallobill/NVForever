# In whose voice, and from where, is a line an activator says with `Say`'s Actor argument?

Priority: P3
Needs: any interior save, an activator near the player, a probe or the console, sound
recorded, subtitles on; best with Tale of Two Wastelands' Point Lookout as well
Spec: #10224, [dialogue.md](../../spec-notes/dialogue.md) §4

NVForever has an activator speak as the actor base `Say`'s third argument names: the line's
conditions (GetIsID, faction, voice type) and the voice file are that actor's, the sound is at
the caller, and the line's result scripts and SayToDone run on the caller [hypothesis: the
voice, the place and whom the scripts run on]. An NPC's or a creature's Say ignores the
argument.

**Answered** [observed, 2026-12]:
- The caller is an actor: naming another changes nothing, and with no line of its own nothing
  is said (captures p123b_say_as_another_actor_10224 and its second round).
- The caller is an activator, talking or plain: the named actor's line is said and its result
  script runs at once (captures p134_say_from_a_talking_activator_10224, 2 of 2, and
  p135_say_from_two_kinds_of_activator_10224, 6 of 6 over three activators); with nobody
  named, neither (p134).

**Still open:**
1. Whose voice is heard, from where, and which name does the subtitle give? Tale of Two
   Wastelands' hallucination scene was not heard: its quest was probably not running, so
   start it first.
2. On whom does a result script of the line run (one that uses the calling reference)?
3. Name an actor who has no line of the topic, where the activator has one. Is anything said?

Report the line's FormID, the voice heard and the place it came from for each.
