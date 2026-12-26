# Does a companion's stray shot turn a bystander friendly to the player hostile?

Priority: P2
Needs: a save with Boone (or another gun companion) following, near NCR troopers the
player is liked by or neutral with (Mojave Outpost, Camp McCarran), and an enemy to fight
there (a `PlaceAtMe` of a hostile creature, or a fiend); console `tcai` off
Spec: #6310, `crates/fnv-game/src/provocation.rs` module notes, "The player's teammates'
stray hits"

Ours (since #6310): a hit by the player's teammate on an actor that is not its target is
judged as the player's friendly fire by the victim's reaction to the player, always with
the in-combat allowances: an Ally never turns, a Friend or a Neutral after more than
iFriendHitCombatAllowed hits (4 in FalloutNV.esm) within fFriendHitTimer, and then only on
the companion. A companion also holds fire (and steps aside) when anyone who would not
attack the player stands in its line of fire [design]. Before, one stray hit gave the
bystander a grudge against the companion, which spread to its whole faction [observed:
player report R-ZR7EHJFR, 0.9.2].

In the original, with Boone fighting the spawned enemy while a trooper stands between:

- whether Boone fires through the trooper at all, or waits / moves for a clear shot;
- if a shot hits the trooper: whether the trooper (or the other troopers) turns on Boone,
  on the player, or on nobody, after one hit and after several within a few seconds;
- the same with a Neutral bystander (a Goodsprings settler, a Freeside local) out of
  combat;
- GetFriendHit on the trooper with the companion as argument, if the console shows it.

If the original turns a Neutral at the first stray hit, give Neutral the player's own rule
in `Game::teammate_stray_allowance`; if Boone fires through allies, drop the teammate
branch of `Game::holds_fire_for`.

Tried 2026-12-26 without a result (job p63a_companion_stray_hits_6310, save nvfBoone): Boone,
set on an enemy by `StartCombat`, never fired, and the enemy's losses were the trooper's hits (none with a
settler between them). Keep the bystander still with SetRestrained: the package 0x0012A22B does
not hold it. `GetFriendHit` with an actor as argument did not compile in a script. A person playing with a hired
Boone is the surest way.
