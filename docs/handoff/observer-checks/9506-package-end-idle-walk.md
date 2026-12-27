# Does a package's end idle play out before the next package walks the actor away?

Priority: P2
Needs: Tale of Two Wastelands installed, a save at the end of The Waters of Life (MQ05) just before Dad overloads the purifier; a recording.
Spec: #9506; [idles.md §15.1](../../spec-notes/idles.md); `engine/nvforever/src/end_idles.rs`

NVForever now: a package's end idle that poses the legs plays out before the actor walks when its clip ends in a short loop that holds a pose [design]; the pose is held for up to 15 s, then the actor gets up. Any other end idle, a Must Complete package's too, is broken out of as soon as the next package walks [design: owner 2026-10-31]. That a Must Complete package's plays through [documented: GECK wiki, Category:Packages] is not built; what the original does is below. Before, Dad's `LooseDadsDeath` was cut 0.57 s in and he fell dead from standing [observed: player report R-NXC7T555's log].

In the original:

1. In the overload scene, sample Dad (`MQDadRef`) every game loop from `MQ05.DeathScene` 1: his position, `GetCurrentAIPackage`, `IsIdlePlaying` and `GetDead`. Does he fall and stay on the floor until the timer kills him (about 15 s), or get up, or walk? Does his package change while the idle plays, or only after it?
2. When he is killed, does his body stay as it lies, or go limp from another pose?
3. (Answered, below.)
4. In 1, hit Dad or start a conversation with him while he lies there, if the game allows it: does he get up?

Report for each: the samples, and for 1 and 2 a short recording.

## Partial answer, 2026-12-27

[observed: p87a_package_end_idle_then_walk_9506, p87c_next_package_during_the_end_idle_9506,
p87b_dads_death_scene_9506; the readings are in idles.md §15.1]

- **3:** with Must Complete the idle finishes before the actor's own next package walks it off;
  without, it walks at once. A package a script adds cuts the idle either way. Whether the idle
  used has leg tracks was not checked.
- **1:** in one run staged by script Dad stayed in place until the timer. His next package became
  current 13 s into the idle, in the hold, and did not move him. No picture shows him.
- **2 is open:** the staged kill did not kill him, probably because he still counted as essential
  [hypothesis]. It needs the quest played to that point. **4 is open.**
