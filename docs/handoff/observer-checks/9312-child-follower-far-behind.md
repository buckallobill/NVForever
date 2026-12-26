# How fast does a child walk and run, and does a person far behind catch up faster than its run?

Priority: P2
Needs: unattended, the AI observer; a save near a child on a Follow package (Tale of Two
Wastelands: Harden Simms, HardenSimmsRef 0x0A003B45, who follows Maggie on
MegHardenPlayWithMaggie9x7, in force at 15:19 in the report) or any child and an adult given one by AddScriptPackage; for
step 4 a person at the keyboard, or a screenshot as he comes out.
Spec: #9312; docs/spec-notes/actors.md §8.3 and §8.10 (People), docs/design/actor-behaviour.md
§5.1 (Catching up).

**NVForever now.** A child walks at 85.3 and runs at 344 units/s, as an adult does, whatever
its height [design: nothing measured for children]. A follower more than 384 units beyond its
distance runs, and faster the farther it is, up to 1.5 times its run (516 units/s) from 1,408
units on. The 1.5 is measured for creatures only [observed: `creature_flee`, `fpkg_*`,
2026-10-25]; for people it is a hypothesis.

**Steps.**

1. A child at Speed Mult 100 walking a package, then running one (Always Run), on open ground.
2. The same for an adult in clothes, in the same run.
3. DefaultFollowPlayerFar (001554DC) given to each from 2,700 units off, as in `creature_flee`.
4. Harden inside his father's house while Maggie is outside and far off: his speed over the
   first two seconds after he comes through the door.

**Report.** The speeds of each step in units a second, each actor's height (GetScale and the
race's), the clip played; in step 4 also whether he is drawn with all his textures from his
first frame.
