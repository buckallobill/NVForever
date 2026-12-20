# Quest Pilot slow in-place doors

- [observed in NVForever] Quest Pilot ran door recovery while a gate was still opening. [Issue #5302](https://github.com/LootJunkieAzza/NVForever/issues/5302)
- [design] An opening animation can extend the wait while it progresses. Begin recovery after eight seconds without progress, with an absolute 60-second limit.
- [design] A pending simulation open request suppresses direct activation even without a registered animation. With no animation progress, the pending request reaches recovery after eight seconds. An open or disabled door advances the path.
- [design] Starting switch recovery resets the animation wait as well as the attempt timer, so a nearby switch can finish requesting the open before recovery runs again.
