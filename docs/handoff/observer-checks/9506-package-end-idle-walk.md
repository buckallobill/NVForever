# Does a package's end idle play out before the next package walks the actor away?

Priority: P2
Needs: Tale of Two Wastelands installed, a save at the end of The Waters of Life (MQ05) just before Dad overloads the purifier; a recording. Part 3 needs a job script and the base game only.
Spec: #9506; [idles.md §15.1](../../spec-notes/idles.md); `engine/nvforever/src/end_idles.rs`

NVForever now: a package's end idle that poses the legs plays out before the actor walks when its clip ends in a short loop that holds a pose [design]; the pose is held for up to 15 s, then the actor gets up. Any other end idle, a Must Complete package's too, is broken out of as soon as the next package walks [design: owner 2026-10-31]. That a Must Complete package's plays through [documented: GECK wiki, Category:Packages] waits for part 3 here. Before, Dad's `LooseDadsDeath` was cut 0.57 s in and he fell dead from standing [observed: player report R-NXC7T555's log].

In the original:

1. In the overload scene, sample Dad (`MQDadRef`) every game loop from `MQ05.DeathScene` 1: his position, `GetCurrentAIPackage`, `IsIdlePlaying` and `GetDead`. Does he fall and stay on the floor until the timer kills him (about 15 s), or get up, or walk? Does his package change while the idle plays, or only after it?
2. When he is killed, does his body stay as it lies, or go limp from another pose?
3. In the base game, give an NPC by `AddScriptPackage` a Travel package that has an end idle with leg tracks, followed by a list package some way off: once with Must Complete, once without. Does the idle finish before the NPC sets off, in each case?
4. In 1, hit Dad or start a conversation with him while he lies there, if the game allows it: does he get up?

Report for each: the samples, and for 1 and 2 a short recording.
