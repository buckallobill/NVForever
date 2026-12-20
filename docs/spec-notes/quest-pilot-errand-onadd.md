# Quest Pilot inventory errands

- [observed in NVForever] In the [#5303 Tops trace](https://github.com/LootJunkieAzza/NVForever/issues/5303),
  Benny's death advanced VMQTops to 43. Searching his body took the Platinum Chip
  without running its OnAdd, leaving VMQTops at 43 at the stage-80 check. The
  errand's raw inventory writes were already in the player-action snapshot by
  the time the runtime could observe additions.
- [design] Quest Pilot Search and held-item Take transfer the available stacks
  and run player OnAdd once per successfully transferred item form, before
  player-action snapshots the inventory. Take of a loose reference uses the
  usual player activation and its existing pickup events.
