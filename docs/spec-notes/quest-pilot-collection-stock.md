# Quest Pilot collection stock

- [observed in NVForever] The [#5155 Camp Searchlight trace](https://github.com/LootJunkieAzza/NVForever/issues/5155)
  credited five dogtags to all ten acquisition steps. VMS43's collection
  counter stayed at five. The No, Not Much and Dead Money traces also credited
  the first collected unit again on the next step.
- [design] Collection steps in every run (both single-chain `--only` and
  campaign runs) credit items gained during the chain once per unit. The
  inventory after given-state setup at chain start is already accounted for,
  and picking up items in combat before a collection step can supply unused
  credit. Pilot reconciles that accounting on every frame when it observes a
  lower inventory count.
- [design] Partial collections reduce the current step's remaining count.
  World pickups and the existing scripted fallback request only the remainder.
- [design] At a collection errand's destination, Pilot credits items gained
  during the walk before requesting a transfer. If the transfer is short,
  the fallback grants only the units still missing.
- [design] Corpse and container transfers run item OnAdd before the runtime
  snapshots inventory. Every collection errand (`collection: true`) runs OnAdd
  once per transferred unit so any quest, mod, or DLC counter maintained in an
  item's OnAdd block advances for every unit even when taken as a stack.
  Non-collection transfers use one OnAdd per transfer, matching the inventory
  observer's convention.
