# How long does a get-up last, and when can the actor act again?

Priority: P2
Needs: base game only; a job script on the airport save, as p98e_idle_length_and_fades_9506's.
Spec: #10179; [idles.md §3](../../spec-notes/idles.md); `engine/nvforever/src/idles.rs` (`lasts_its_fades`), `engine/nvforever/src/player_knockdown.rs`

An idle played by `PlayIdle` on a standing actor holds its first pose while it fades in, plays its clip, and holds its last pose while it fades out. Whether that holds for getting up after a knockdown was the question. (The stimpak of the file's name is settled: idles.md §3, #10288.)

**Partial answer, 2026-12-27** [observed: p117a_npc_get_up_10179, p117b_player_get_up_10179; six trials each, `PushActorAway`]: the get-up idle lasts 2.18 to 2.27 s for a 2.0 s clip, for an NPC and for the player, whichever side they were pushed from. The first pose is not held for long: the body is clearly moving within 0.15 s. The player walks within one or two samples of the idle's end, an NPC about 0.3 s after it.

**Still open:** when an NPC can attack again after it got up.

NVForever now: the player's clip runs from the first moment, laid where the ragdoll lay with no fade-in (unconscious.md §5.4), and the actor is up when the clip ends, about 0.2 s before the original's.
