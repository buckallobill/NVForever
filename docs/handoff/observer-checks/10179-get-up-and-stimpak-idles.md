# How long does a get-up last, and when does a stimpak heal within its idle?

Priority: P2
Needs: base game only; a job script on the airport save, as p98e_idle_length_and_fades_9506's.
Spec: #10179; [idles.md §3](../../spec-notes/idles.md); `engine/nvforever/src/idles.rs` (`lasts_its_fades`), `engine/nvforever/src/player_knockdown.rs`, `engine/nvforever/src/npc_stimpaks.rs`

An idle played by `PlayIdle` on a standing actor holds its first pose while it fades in, plays its clip, and holds its last pose while it fades out. Whether that holds for these two was not measured. Both change how a fight plays, so NVForever has left them as they were.

In the original, with samples every few frames and three trials each:

1. **An NPC gets up.** Knock one down (`PushActorAway` or a fatigue knockout) and sample its knocked state (`GetKnockedState`), `IsIdlePlaying`, its position and the angles of a few bones from before it rises until it stands. When does the get-up clip start, how long does it run against its file's length, and is the first pose held or does the body go straight from the ragdoll's pose into the movement?
2. **When can it act again?** The first moment it walks or attacks, against the end of the clip.
3. **The player gets up**, the same samples: how long until control comes back? Both sides, face up and face down.
4. **An NPC's stimpak.** Hurt an NPC that carries one in a fight, and sample its health and `IsIdlePlaying`: how long after the idle begins does the health rise, at once or over time, and how long does the idle last against its clip?
5. The same with the NPC walking: is it any different?

NVForever now: 1 to 3, the clip runs from the first moment and fades in over the ragdoll's pose, and the actor is up when the clip ends; 4, the health rises at half of the clip [hypothesis], and the NPC is done with the stimpak when the clip ends.
