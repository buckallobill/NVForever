# Quest Pilot Goodbye greetings

- [owner statement 2026-10-10, uncaptured] In the original game, a GREETING
  line marked Goodbye is spoken to the player without opening a conversation
  when the player initiates the greeting. See [Dialogue §5](dialogue.md#5-conversations-cratedialogue).
- [observed in NVForever] The pilot trace in
  [issue #5342](https://github.com/LootJunkieAzza/NVForever/issues/5342)
  validates the world greeting and absence of a dialogue menu in NVForever.
- [design] The pilot completes a talk step and records its label as soon as
  activation reports a greeting, or a named opening succeeds without a
  conversation. Normal conversations still complete the step when their menu
  opens.
