# Gunfire on code mod vehicles

- [design] API 0.2 adds an optional vehicle shot callback under `events`. It reports the live vehicle token, point, normal, damage, weapon, projectile, shooter and shot kind. It grants no damage override. The existing event variant stays unchanged.
- [design] Body and query references resolve to the same vehicle. Delivery checks the live owner and subscription. A scripted projectile counts its first vehicle contact even without listeners. It uses ordinary geometry and a separate torso sweep. Missing form IDs use zero.
- [design] API 0.4 adds up to four local boxes per owned definition under `vehicles.control`. Center components are within ±1000 game units and half extents are positive up to 1000. Only weapon rays consider the boxes. An empty list removes them.

[design] Intersect the ray with each box in chassis coordinates. Keep the nearest entry within reach, giving an ordinary hit priority at equal distance. Ignore a vehicle's boxes when the ray starts inside one or the shooter or ordinary target is seated there. Do not add a rigid body, sweep obstacle or general scene query target.
