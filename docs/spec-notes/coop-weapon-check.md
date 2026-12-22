# Co-op weapon checks

What the host's game does when a casino's guard asks the player to hand over weapons, and what
each guest gets of it. No form numbers are listed here: the checks are found in the load
order's scripts at run time (`fnv_game::coop::weapon_checks_of`), by the call that puts the
player's items of a form type into a container (`RemoveAllTypedItems`).

- Only type 40 starts a party. A guest's local script can check several types.
  Without agreement this build skips these hand-overs [observed: `is_typed_weapon_check`,
  `weapon_checks_of` and `Game::coop_check_in` in crates/fnv-game/src/coop.rs].
- Each guest gets its own weapons back on going outdoors after being inside. The
  host leaving does not arm a guest still inside [design].
- A guest coming into a place with a weapon check on its own hands over at the door on the
  host's verdict: the host hears the guest's place change and decides from where its own player
  is or is travelling to [design].
- A guest that joins, or drops and joins again, is checked by the same rule for the place it
  stands in once it has been taken beside the host; the place of its own save before that is
  not counted [design].
- The host's choice carries to its party: the guests in the place when the host answers the
  guard hand over with it, and so does one that comes in while the greeting plays; one that
  comes in later, the host's player still inside and disarmed, hands over at the door on the
  host's verdict. With the host's player inside and not checked (not asked yet, or it has its
  own back), a guest coming in keeps its own until the host answers [design].
- A guest behind a loading screen is in no place for these checks, and a party hand-over that
  reaches a guest already outdoors takes nothing [design].
- A check or give-back a guest's full stream refuses goes again before any later one to that
  guest; a guest that left or started its game again is checked anew [design].
- Ordinary single-player scripts are unchanged [design].
- Weapon checks are optional per host–guest link (feature 5189 revision 1,
  `engine/nvf-coop/features/casino-weapon-check.wire`, [negotiation](../design/coop-net-core.md)).
  Only an agreeing guest joins the party, receives hand-overs and returns (`Effect::Checkpoint`,
  tag 6) or door verdicts (`Effect::DoorCheck`, tag 15), and sends `more_flag::JOINING`.
  The host never relays that bit. Both ends ignore unselected checks [design].
- A missing or different optional revision permits play together. The host skips that guest.
  This build also skips the guest's own scripted weapon hand-over on such a link. A reconnect
  waits for the answer before releasing earlier weapon holds, even indoors. Dead Money's
  separate strip stays under its story's rules [design].

## Whole-inventory strips and saves

- [observed: `strip_containers_of` in crates/fnv-game/src/coop.rs] Dead Money's bunker
  and Hidden Valley use player-to-container `RemoveAllItems`. A checkpoint return also
  uses code -1, distinguished by `back`.
- [observed: pair run p5990-leave, 2026-12-22, build fb6fb410f2] With only the host
  stripped, a guest reached the Villa with its own pistol and slugs, and its game refused
  all six hand-outs of NVDLC01MQ01 stage 5, which need its gear held.
- [design] The host's Dead Money strip takes every agreeing guest in the same interior, and
  one that comes in within 20 seconds, whether or not it shares quest progress. Each guest's
  own game holds its gear. The strip goes out on the ordered stream the hand-outs use, and a
  guest applies it before hand-outs heard in the same frame. A game that already holds its
  gear takes nothing for a second strip. The guest's own copy of the bunker script uses the
  same hold and is not counted as the host's story, or its save would return the gear twice.
- [observed: DeadMoney.esm SCPT 0x01013FB4 and QUST 0x01000FC1] The way out empties the
  container into the player after NVDLC01MQ03 stage 100 has taken the collar. [design] The
  host then tells every agreeing guest, since a host that loaded a save has no record of
  who was stripped. A guest that holds gear loses the collar and gets the gear back. One
  that holds nothing gets nothing.
- [design] Hidden Valley's strip is not told to guests. The player empties that container by
  hand, so no script gives a guest's gear back.
- [observed: DeadMoney.esm SCPT 0x01001D1D] A lost ending puts the player's weapons into the
  bunker's container by type. [design] That does not make the bunker a place with a weapon
  check at its door.
- [design] Neither direction of a mixed link carries either half of a strip. The guest
  keeps its inventory. Without a Dead Money hold it gets no checkpoint gifts or collar.
  Hidden Valley uses no add-on gear gate. Scripted travel, including the summon across
  Ramos's locked door, remains independent of 5189. This build also skips local strip
  transfers and leaves the host's locker contents alone. An older guest still runs
  its own local scripts under its own rules.
- [design] An accepted link without checks returns only weapon holds. Existing story
  holds survive that decision. A handoff or unanswered carried join forces no return.
  A failed join uses the solo rule after claim replay.
- [design, owner 2026-12-09] On a real leave, before autosave, return every hold except
  Dead Money's own strip when the character claimed NVDLC01MQ01 stage 5 and has not
  claimed NVDLC01MQ03 stage 100. On solo load require shared bunker progress and
  those stages done and undone respectively in the restored world. Hidden Valley
  always returns on leave or solo load and cannot itself cause Villa arrival.
- [design] With the strip kept, the collar stays, replay of the bunker stage brings
  the stripped character to the Villa, and its own way out removes the collar and
  restores its items. Otherwise remove the loaned gear before returning inventory.
  See `coop_joint.rs`, `functions/items.rs` and `coop/checkpoint.rs`.
