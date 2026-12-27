# Does a cornered NPC still run from a grenade, and does it attack under grenade after grenade?

Priority: P2
Needs: any save with frag grenades (about 20) and god mode; an interior room with a dead
end or a corner, and open ground; one melee and one gun enemy whose combat style does not
have Ignore Threats; video; a person at the keyboard
Spec: #9460, [combat-ai.md](../../design/combat-ai.md) §17.7

NVForever [design, #9460]: a fighter with no reachable place outside the blast ignores the
grenade and fights on. One with a way out runs, for 3 s at most, then fights for 4 s before
it runs from another. The original's rule is not
known [hypothesis: it runs whenever it can, by "will not try to move away from them" on the
Ignore Threats flag, GECK wiki Combat Style].

In the original, for the melee enemy and then the gun enemy:

1. **Cornered.** Stand so that the enemy is in the dead end or corner and you block the way
   out. Throw one grenade at its feet. Does it run (against the wall, or past you), crouch,
   play a reaction, say a line, or go on attacking?
2. **Cornered, again and again.** Throw a grenade at its feet every 2 s, ten times. Does it
   attack between them? Report the longest time without an attack.
3. **In the open.** The same ten grenades on open ground. Does it run from every one, or
   stop running after some? How far does it run, and does it come back before the grenade
   has gone off?

Report the times of its attacks and of each run from the video.
