# Quest Pilot scene waits

- [observed in NVForever] The Securitron upgrade demonstration can outlast a 20-second
  wait and the subsequent milestone observation window. See the timing
  trace in [issue #5280](https://github.com/LootJunkieAzza/NVForever/issues/5280).
- [design] Explicit seconds waits use the pilot's existing 220-second scene
  limit, below the per-step watchdog. A NaN duration finishes immediately,
  matching the headless runner's zero-frame wait. Positive infinity uses the
  scene limit and negative infinity finishes immediately. Seconds waits use
  the pilot's real-time clock at accelerated game speeds, and frame-based
  waits retain their 20-second limit.
