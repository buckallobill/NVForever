# Vehicle contacts with actors

[hypothesis] These are design choices for code mods, based on inelastic momentum
exchange. They make no claim about original game vehicle behaviour.

[documented] The contact inputs come from the chassis manifolds, actor volumes and
motorcycle box sweep in `crates/fnv-phys/src/vehicles.rs`. The normal points from the
actor back to the vehicle. With velocities in m/s, closing speed is the dot product
of actor minus vehicle velocity with this unit normal. Ignore separation and a
stationary vehicle. Apply the inelastic fraction of closing velocity along the
normal only. The mass fraction is actor mass divided by total mass.

[hypothesis] Use the vehicle's normal kinetic energy in the actor frame for the
event. For severity multiply by 80 kg divided by actor mass. Low contacts move
the actor horizontally without a combat hit. Medium contacts use damage and
knockdown. High contacts use at least the current health plus one after difficulty
scaling, subject to combat immunities and scripted decisions. Launch follows the
vehicle's horizontal direction, with an upward component. Dismemberment is off.

[design] One contact is one hit. An actor who was hurt and stays against the
vehicle (carried on the hood) is not hit again until the two have been apart for
0.75 s. A shove that does no damage only holds off the next one for 0.45 s.

[documented] The damage path is `engine/nvf-play/src/combat.rs` (apply_hit and
remote_hits) and `crates/fnv-game/src/combat.rs` (hit and kill). Attribute a hit
only to the driver. In co-op, the host resolves contacts. A remote player's own
game applies the ordinary relayed hit once. The vehicle channel in
`engine/nvf-play/src/coop_vehicles.rs` carries only the initial motion. The
existing actor and resting corpse snapshots remain authoritative for final poses.

[documented] The events-v02 subscription `vehicle-actor-hit` in
`schemas/codemod/wit-v02/world.wit` delivers the owner's vehicle token (zero
for the built-in motorcycle), actor reference, game-space point, closing speed
in m/s, energy in joules, damage and outcome (shove, knockdown or lethal).
For remote players, damage is the amount relayed before their own mitigation
and outcome is the host's requested reaction.
