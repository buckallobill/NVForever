# A guest's blast on a dead or dying NPC

[design] Carry a projectile's round in the existing hit ammunition field.
The host checks that the weapon fires that round and that its projectile
produces the named explosion. A destruction stage keeps the attacker's
credit and weapon but has no round of its own. A missing round still
uses the possible-load check for thrown weapons and older senders.
A mismatch gives no blast effects. The round on a blast is only for
validation. Direct hits keep their existing ammunition handling.

[design] On actor hits the host ignores a guest blast's direct limb hit,
location, critical and sneak flags. Even a refused blast bypasses melee
blocking and cannot break a guard.

[design] For an actor blast, measure the guest's reach and the blast
centre's distance to the ragdoll part nearest the centre. Use that part
for the tighter hit point limit too. Without a ragdoll, check against
the actor's reference as before.

[design] For a kill or a corpse, push only that body once per accepted hit.
Check reach to the nearest ragdoll part, else the actor volume centre or
reference position. The ragdoll then takes the blast on every part within
the radius, by that part's own distance (`fnv-phys`
`PhysWorld::blast_ragdoll`), as `World::push_dynamic_but` pushes it for a
blast of the host's own. It also gets a blast's time to come to rest, not
the short one of a corpse a single hit roused. No centre means
no corpse shove. The blast centre stays out of the script hit coordinates.

[design] Ordinary blasts still wake bodies and interrupt settling at
zero force or exactly at the radius. The firing guest's reporting pass
skips zero force, nonpositive radius, non-finite inputs and bodies at
the radius. It records only nonzero impulses. A finite negative force
still pulls locally. The host only issues outward shoves for remote
blast kills.
