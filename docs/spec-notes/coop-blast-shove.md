# A guest's blast on a dead or dying NPC

[design] Carry a projectile's round in the existing hit ammunition field.
The host checks that the weapon fires that round and that its projectile
produces the named explosion. If the round is absent, keep the existing
possible-load check for thrown weapons and older senders. A mismatch gives
no blast effects. An otherwise valid hit with an unresolved weapon keeps
its damage and loses its ammunition effects.

[design] For a kill or a corpse, push only that body once per accepted hit.
Use the nearest ragdoll part, else the actor volume centre or reference
position. Push away from the accepted blast centre, straight up at zero
distance. Use the host's explosion force with linear falloff to zero at
its radius, following `fnv-phys` `World::push_dynamic_but`. No centre means
no corpse shove. The blast centre stays out of the script hit coordinates.
