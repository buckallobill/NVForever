# Quest Pilot multi-response INFO completion

- [observed in NVForever] Quest Pilot completed a multi-response INFO on its first response and read a story global before the INFO’s end result script set it. [Issue #5253](https://github.com/LootJunkieAzza/NVForever/issues/5253)
- [design] A multi-response INFO satisfies `say_info` after the engine finishes the line and runs its end result script. A line cut short without running its result does not count.
- [design] Keep the existing start-based check for single-response INFOs and remember completed multi-response INFOs from earlier steps in the campaign.
- [design] Hear the requested conversation line through its remaining responses.
  Let active world speech finish. When a conversation pauses that speech, leave
  through the normal dialogue exit path and retain the bounded say_info fallback.
