# Does Harland walk to the rocket through the locked storage room door?

Priority: P3
Needs: a save in Come Fly With Me (VMS01) in RocketLabBasement before Harland is freed, with the storage room door still locked; the console; unattended (read positions and the lock).
Spec: #6806; docs/spec-notes/packages.md §11.3

NVForever now: HarlandREF (0x00080770) is in the room behind `REPCONStorageRoomDoor` (0x0007F39A, opens in place, lock level 25, key 0x00094BD1), the one way out of it. He never carries the key; Davison gives it to the player. When VMS01 variable 25 (`nightkinquest`) is 3, `REPCONHarlandRocketWalkPackageDUPLICATE000` sends him to `REPCONRocketHatch`; while the door is locked and the player is there his walk cannot be planned and he stays in his room, the walk set aside; with the player away he gets through (packages.md §8.1, #10201) [observed: `fnvtool nav path --from HarlandREF --to REPCONRocketHatch`, found only with `--keys 0x00094BD1`]. Unlocked by a pick or the key, he walks.

In the original:

1. With the door locked (`0007F39A.getlocked` = 1) and Harland in his room, `set VMS01.nightkinquest to 3`, `prid 00080770`, `evaluatepackage`.
2. After 30 seconds and after two game hours, read Harland's position (`getpos x/y/z`, `getparentcell`) and the door's lock (`0007F39A.getlocked`) and open state (`0007F39A.getopenstate`).
3. Does he stay in the room, open the locked door, or get through it some other way (a script, a teleport)?

Report the positions, the door's lock and open state at each step.
