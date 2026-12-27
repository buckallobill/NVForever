# What else ends or holds a package's end idle?

Priority: P3
Needs: for 1 to 3, Tale of Two Wastelands and a save at the end of The Waters of Life (MQ05) just before Dad overloads the purifier; a recording. For 4 and 5, a job script and the base game only.
Spec: #9506; [idles.md §15.1](../../spec-notes/idles.md); `engine/nvforever/src/end_idles.rs`

Answered by p87a_package_end_idle_then_walk_9506 and p87c_next_package_during_the_end_idle_9506: before a package of the actor's own list, a Must Complete package's end idle plays to its end, another's does not hold the actor; a package a script adds stops the idle at once. By p87b_dads_death_scene_9506: Dad stays in place until the timer runs out, about 15 s after his end idle began.

In the original:

1. Does Dad lie on the floor from the end of his idle to the timer? p87b read only his place. A picture answers it.
2. When he is killed, does his body stay as it lies, or go limp from another pose? In p87b's staging the kill did not kill him, probably because he still counted as essential [hypothesis]: this needs the quest played to that point.
3. Hit Dad or start a conversation with him while he lies there, if the game allows it: does he get up?
4. A package without Must Complete whose end idle poses the legs (leg tracks of a higher priority than the walk's), then a list package some way off: does the actor walk at once, and what do its legs show?
5. A package whose end script adds the next one with `AddScriptPackage`, and which has an end idle: does the idle play at all?

NVForever now: 1, he does; 2, the ragdoll starts from the pose he lies in; 3, he gets up [design]; 4, the idle fades out and then the actor walks [design: owner 2026-10-31]; 5, it plays until the new package walks the actor [hypothesis].
