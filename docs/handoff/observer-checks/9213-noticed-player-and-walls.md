# Does an NPC fight the player, or an enemy behind a wall, from a detection value of -20?

Priority: P1
Needs: a save outdoors in an open flat place and one indoors, unattended with the console and a
sample every game loop
Spec: #9213, #10085, [actor-behaviour.md](../../spec-notes/actor-behaviour.md) §2.3

Known [observed: jobs p162e to p162l, 2026-12-28]: between NPCs in the open, an aggressive NPC
fights a real enemy once its detection value for it is about -20 or higher (a fight at -19, none
at -21), detected or not, cloaked or not, facing it or not. A comrade's call brings others only
once the comrade detects the enemy.

Ours: the same between NPCs, except with something solid between the two, for the player's
teammates [design] and for a neutral that a Very Aggressive actor would attack, which has to be
detected (#10426). A **player** from -20 to 0 is walked at, weapon out, nobody called and no shot
or blow until they are detected (#10426); one who is cloaked, in plain view and not sneaking is fought from -20 (#10085).

In the original, A an Aggressive NPC of a faction that is the target's enemy. Before each trial A
stands idle for 20 s with the target far off, then the target is brought in; five trials each,
20 s:

1. **The player**, neither sneaking nor cloaked, behind A's back at the distances where A's value
   reads -25, -21, -19 and -12.
2. **The player sneaking**, uncloaked, in front of A and behind it, at the same four values.
3. **The player cloaked** (Chameleon 75), standing and sneaking, at -21, -19 and -12, A facing away.
4. **An NPC enemy behind a wall** or closed door indoors, standing still, A's value from -19 to -5.
   The same with the player.
5. **A teammate of the player** as A (following, the player sneaking), an NPC enemy at -19 and -12.
6. **A creature** as A, an NPC enemy at -21 and -19.
7. **After a noise.** An NPC enemy at -25 fires where A hears it and A searches; a comrade B then
   detects and fights that enemy. Does A join at once, or go on searching?
8. **The same with the player** (#10426): A has noticed the player (-19 to -5) and searches; B
   then detects and fights the player 1,000 and 2,500 units from A. Does A join, and how long
   after? Once more with B killed 0.5 s after its fight began.
9. **A neutral.** A Very Aggressive, an animal that is neutral to it standing at values of -19,
   -5 and 10, nobody else about.

In 1 and 2 part is answered [observed: #10426, `p116a`, `p116b`]: one that only notices the
player has them as its combat target, draws and closes in. A gun is not fired until the player has
been detected once [observed: `p210c`, `p210d`, 5 of 5 fights]. **Open**: does it strike with a
melee weapon, and does it run, while `GetDetected player` still reads 0; does it fire once the
player hits it, or a comrade that detects them calls it, or a comrade detects them while it
already fights; does a gunman fire at an **NPC** it has only noticed; does a **turret**, which
cannot come nearer, fire at a cloaked player who stands still in its view and is never detected.

Sample A's `GetDetectionValue`, `GetDetected`, `IsInCombat`, `GetCombatTarget`, `IsWeaponOut` and
position. Report for each trial the value in the last sample before the fight began, the time it
began, and for those without a fight the highest value read.
