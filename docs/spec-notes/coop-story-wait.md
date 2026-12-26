# Co-op: a guest is offered a teleport to a host waiting on them

[documented: crates/fnv-game/src/coop.rs, Game::story_hold] The host's talk with a story NPC is held until every other player is near
(`Game::story_gate`). The host's corner already says whom it waits for. This note covers
what a guest sees. Party mode also holds ordinary NPCs' own greetings.

[design] The following rules and prompt wording are specific to NVForever.

- The host sends the hold alongside its scene (optional feature 6240): the NPC and the ids of the
  players not near it, measured again each send (`Game::story_wait_live`), so a guest that
  came near drops out at once.
- A guest named in it, while playing (no menu, no loading screen), sees a banner in the
  invitation's style: "<HOST> IS WAITING FOR YOU" with "[Hold Y] Teleport to the host" (the
  invitation's accept key, the controller's North button). An invitation on screen goes
  first. The teleport has no decline action and goes when the wait ends or the guest is near.
- The offer is taken by holding that key for 1 s (`STORY_HOLD_SECONDS`) [design]: on a
  controller North is also Jump by default, and a tap must not move the guest.
- Taking it sets the same summon a host script's move gives (`Repl::summon`), taken by
  `coop::leash`, which puts the guest beside the host in its place.
- `STORY_WAIT_LIVE` = 20 s [design]: a hold the host last asked for longer ago is no
  longer offered (the host walked away); an NPC's greet asks every update, so it lasts as
  long as that, however long the host's own banner for the greet shows (`NPC_WAIT_SHOWN`).
- The prompt text and the key layout are [design]: guests get a prompt when the host waits
  for them in dialogue.
- [design] Optional feature 6240 revision 1 uses its own host-only extension alongside
  the unchanged scene. The body contains a nonzero little-endian u32 NPC ID and one
  to five guest ID bytes in 1..=5. Send it while waiting and send one empty body at
  the end. Without agreement, peers can still join and exchange scenes.
- [design] Expire a missing update after 3 s (`STALE`). Taking the offer consumes it
  and suppresses repeats for 3 s of play (`TOOK_HOLD`), refreshed during loading.
  Closing the lobby or restarting the host discards the old trip and wait.
- [design] Wait for the guest's own game to be kept and a host position to arrive.
  A menu, loading screen, open chat or departure prevents acceptance. A visible
  offer keeps Y from opening chat. Enter and keypad Enter also accept on a hold.
  The social test aid's `teleport` step bypasses the hold and yields to invitations.
