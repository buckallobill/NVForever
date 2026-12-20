# Quest Pilot talk after a scripted activation

- [observed in NVForever] The [#5188 Beyond the Beef trace](https://github.com/LootJunkieAzza/NVForever/issues/5188)
  shows Heck's OnActivate handling an attempt to talk during the reunion with
  Ted. The five-second wait expired shortly after the scene ended.
- [design] A scripted talk activation can be retried at one-second intervals
  for up to ten seconds from the first attempt. Pilot waits while the target
  speaks or listens in a scripted exchange or movement is locked.
- [design] Only dialogue at the intended reference completes the step.
  Pilot closes a conversation at another reference when ready to open an
  ordinary or named talk, or when a scripted retry is due. Ordinary successful
  talks still use one activation.
