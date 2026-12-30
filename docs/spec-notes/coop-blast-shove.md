# A guest's blast on a dead or dying NPC

[design] Carry a projectile's round in the existing hit ammunition field.
The host checks that the weapon fires that round and that its projectile
produces the named explosion. A destruction stage keeps the attacker's
credit and weapon but has no round of its own. A missing round still
uses the possible-load check for thrown weapons and older senders.
A mismatch gives no blast effects. An otherwise valid hit with an
unresolved weapon keeps its damage and loses its ammunition effects.

[design] On actor hits the host ignores a guest blast's direct limb hit,
location, critical and sneak flags. Even a refused blast bypasses melee
blocking and cannot break a guard.

[design] For a kill or a corpse, push only that body once per accepted hit.
Use the nearest ragdoll part, else the actor volume centre or reference
position. Push away from the accepted blast centre, straight up at zero
distance. Use the host's explosion force with linear falloff to zero at
its radius, following `fnv-phys` `World::push_dynamic_but`. No centre means
no corpse shove. The blast centre stays out of the script hit coordinates.

[design] Local physics skips zero force, nonpositive radius, non-finite
inputs and bodies at the radius. A finite negative force still pulls
locally. The host only issues outward shoves for remote blast kills.
