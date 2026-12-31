# Which of the two moves when a creature is put on the player's spot, and does a load move the player?

Priority: P3
Needs: a save outdoors on open flat ground with nobody near, unattended with the console and a
sample every game loop
Spec: #10150, [physics.md](../../spec-notes/physics.md) §6.8 (trial E of the capture
`pc_actor_push`, which was never run, asks the same with an NPC and `SetPos`)

Ours [design: `nvf_play::blocking`, `PUSH_OUT`]: a player whose body overlaps an actor's is moved
out of it at 80 units a second, at once and without a key held, until the two only touch; the
actor stays. A creature that walks pushes the standing player ahead of it as well. Neither is
measured in the original.

In the original, god mode on, the AI on. Three trials each with a small and a large creature that
is not the player's enemy (`player.placeatme <CREA>`), and one each with the AI off (`tai`):

1. **Placing.** Note the player's position, place the creature, hold nothing for 10 s. Does the
   player move, does the creature, how far, how fast, and when does it stop?
2. **The save and the load.** The same, with a save 0.2 s after the placing (still overlapping)
   and another after 10 s. Load each and hold nothing for 10 s.

Sample the position of the player and the creature. Report for each trial both positions before the
placing, at the save, in the first sample after the load, and 10 s later. What matters for #10150 is
whether the first sample after the load is the position **at the save**.
