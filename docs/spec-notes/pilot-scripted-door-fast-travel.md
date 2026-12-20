# Quest Pilot fast travel and scripted load doors

- [observed in NVForever] A cut before an outdoor scripted door set the walk-wide cut flag, and crossing an indoor scripted door kept the old follower without re-evaluating fast travel. [Issue #5251](https://github.com/LootJunkieAzza/NVForever/issues/5251)
- [design] A scripted load door bounds the fast-travel cut to the approach side. An indoor barrier defers the cut.
- [design] Crossing a scripted load door releases the cut flag and replans from the destination, so later outdoor legs can qualify for fast travel. Ordinary load-door crossings retain the existing cut state.
- [design] Remember a scripted load-door activation through the simulation-to-engine travel delay. Release the cut on observed arrival and replan even if the script sent the player somewhere other than the planned leg.
- [design] While a scripted door attempt is pending, completed engine travel
  releases the approach cut and drops the old follower even for a short arrival
  within the same navigation space.
