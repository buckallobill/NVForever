# Quest Pilot dead-end dialogue

- [observed in NVForever] A pilot-opened menu with only Goodbye choices kept GameMode scripts paused while the pilot waited for a world-space line. [Issue #5235](https://github.com/LootJunkieAzza/NVForever/issues/5235)
- [design] Track the conversation opened by the step. When its speaker is idle and both the target-topic search and exploration are exhausted, end that conversation without selecting an unrelated Goodbye and continue the existing wait.
- [design] Preserve a reachable topic, a line already in progress, and any replacement conversation.
- [design] An activation that wakes the speaker owns only the conversation recorded when that wake request actually opens dialogue. A script-opened menu with the same speaker can intervene without being treated as the pilot’s conversation.
- [design] Capture the dialogue's serial when the conversation is created.
  Both wake and synchronous activation use that result. A speech-only
  Goodbye greeting owns no dialogue even if its Begin Result Script
  opens a conversation with the same speaker.
