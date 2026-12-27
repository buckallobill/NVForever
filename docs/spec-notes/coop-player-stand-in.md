# How another player's stand-in is drawn (co-op, #6391)

The original game has no co-op, so the rules here are NVForever's own. Code:
`engine/nvforever/src/coop/player_clock.rs` and `coop.rs` (`Peer::heard`, `drawn_at`,
`carried_on`, `motion`, `in_air`), `engine/nvforever/src/actor_jumps.rs` (`off_ground`).

- **When a state counts from.** [design] A player's states go out 20 times a second at
  most and come unevenly. Each carries its number, so its time here is that of the one
  before it plus the rounds between them; the clock follows the times they come at slowly
  (a tenth of a state's lateness, at most a fifth of a round). The round is learned, as a
  game sends at its first frame after a send interval. After half a second without a state,
  or with a number out of order, the clock starts again.
  The times are the game's clock's: slowed (VATS), the round is shorter by as much; stopped
  (a menu, a loading screen), states count from when they come and nothing is learned. A
  step longer than the player's pace makes in a round is a hitch of that player's game, not
  a late state, and takes the time it needed.
- **Where a player is hit.** [design] On the host, from its newest state on for the time
  since that state came, at most 0.15 s; not since the time it counts from.
- **How far behind.** [design] 0.1 s behind its newest state, more (to 0.25 s) while the
  link makes it wait longer for the next one, reached at a fifth faster or slower than the
  player moves.
- **A late state.** [design] A moving player goes on as it went for 0.1 s, then is held. One
  who stopped just then is seen to step back by up to that way.
- **Walking or standing.** [design] Over the last 0.2 s drawn: it starts at 20 units/s and
  stops under 10. The slowest walk of an unhurt player is crouched and backwards, about 40
  units/s, from the speeds in physics.md §6.3 [hypothesis: that the sneaking and backwards
  shares multiply]; the limit of 45 used before left it without legs.
- **In the air.** [design] A player's game tells it by the rule NPCs' bodies follow
  (actor-jumps.md §5): off the ground and rising faster than 50 units/s, or more than 24
  units above the ground, or already falling; never while swimming. The others play the jump
  only between two states that both say so, and the body waits another 0.15 s as every
  actor's does.
