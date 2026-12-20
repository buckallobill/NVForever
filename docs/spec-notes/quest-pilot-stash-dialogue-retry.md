# Quest Pilot carry-weight dialogue retry

- [observed in NVForever] The [#5357 Happy Trails trace](https://github.com/LootJunkieAzza/NVForever/issues/5357)
  shows Pilot stashing before Jed's departure choice, then replaying a stage-20
  milestone and an earlier branch after the quest had advanced to stage 30.
- [design] If stashing meets the weight condition, Pilot leaves and reopens
  dialogue with the same speaker during the blocked choice. It uses the
  named topic if that topic opened the interrupted conversation.
- [design] Pilot takes the requested named choice if it is already offered.
  Otherwise it uses a bounded search from the currently offered choices
  to restore the parent topic, recomputing after each selection. It avoids
  repeated choices and never rewinds to completed walkthrough steps.
- [design] Reopen through the same talking activator when one carried the
  interrupted conversation. Allow up to five seconds for a scripted reopen.
