# Quest Pilot in-place doors

- [observed in NVForever] An NPC or a script can open an in-place door before the pilot
  reaches it. Activating it during that swing reverses the door. See the
  [reproduction in issue #5267](https://github.com/LootJunkieAzza/NVForever/issues/5267).
- [design] Wait when the door animation is opening or the simulation has
  already requested opening. Advance the path when the door reaches Open.
  If the door is still opening or the animation never registers, enter
  recovery after the existing eight-second timeout without activating the
  door itself. A closed or closing door can be activated on first approach
  when the simulation has no outstanding open request.
