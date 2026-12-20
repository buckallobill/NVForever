# Can the player get into Vault 11's lower quarters without opening door 0x000E6A7C?

Priority: P3
Needs: a save in Vault11c (Vault 11 Lower Level) with Boone following; a person at the keyboard; screenshots.
Spec: #6806; docs/spec-notes/packages.md §11.3

NVForever now: the in-place door 0x000E6A7C (VDoor01 at (−384, −3584, 5376), lock level 50, no key) is the only thing the navmesh joins between a 282-triangle pocket (the quarters around (−284 to 1600, −3584), with the upper floor by sliding door 0x000EA812) and the rest of Vault11c. With the player in the pocket and that door locked, a follower cannot reach the player and logs "the way is closed by door 0x000E6A7C (locked, level 50)"; once it is unlocked he walks through [observed: smoke `ai-follower-door-player-unlocked`]. Players' reports logged that line while the door was still locked in their game, so they got in some other way [hypothesis: a way the navmesh does not have, a drop, or clipping].

In the original:

1. From the entrance (door 0x000E6A7E), with 0x000E6A7C locked (`000E6A7C.getlocked` = 1), look for a way into the quarters that does not use that door: other doors, a vent, a drop from the floor above, a gap. Screenshot it.
2. If there is one, go in that way with Boone following: does he follow (which way), stop at the locked door, or appear beside the player?
3. Pick the lock, step through, and note whether Boone follows through the door.

Report the way in (with screenshots) and what Boone did.
