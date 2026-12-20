# Quest Pilot off-navmesh placement

- [observed in NVForever] The [#5252 traces](https://github.com/LootJunkieAzza/NVForever/issues/5252)
  show repeated placement at the same coordinates on raised geometry in Red
  Rock Canyon and Securitron Vault. A downward ray from above the requested
  navmesh point found the raised support.
- [design] Pilot verifies the resulting feet position after the normal ground
  placement. A valid snap continues the walk. A placement that stays off the
  mesh falls through to pathfinding from the actual feet and suppresses another
  snap near the same failed landing on that walk.
- [design] A rejected landing is stored per walk independently of scripted
  travel. Scripted door arrival detection retains its own wait and replanning.
