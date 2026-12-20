# Quest Pilot AddItem remainder

- [observed in NVForever] The pilot took one dogtag in the world and its
  fallback added all 15 requested items, leaving one extra. See
  [issue #5278](https://github.com/LootJunkieAzza/NVForever/issues/5278).
- [design] Measure the fallback count against the inventory before the
  step plus the requested count. Add the positive shortfall, and skip
  the fallback if that target has already been met.
