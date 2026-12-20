# Quest Pilot prompts through the Companion Wheel

- [observed in NVForever] The [#5186 Companion Cass trace](https://github.com/LootJunkieAzza/NVForever/issues/5186)
  shows SayInfo activating Cass and opening menu 1075. The wheel timed out
  before a conversation started, and the requested line timed out afterward.
- [design] Pilot's ordinary Talk activation and SayInfo's prompt use the same
  Companion Wheel handling. When activation opens the wheel, Pilot selects
  Talk and then lets the usual dialogue logic proceed. An NPC activation
  that directly opens a conversation keeps that conversation.
