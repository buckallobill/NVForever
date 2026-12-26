# Co-op weapon checks

What the host's game does when a casino's guard asks the player to hand over weapons, and what
each guest gets of it. No list of checks is kept here: they are found in the load
order's scripts at run time (`fnv_game::coop::weapon_checks_of`), by the call that puts the
player's items of a form type into a container (`RemoveAllTypedItems`).

- A check hands over the items of one or more form types; its calls of one type are
  alternatives (a list picked by the player's Sneak) and calls of different types all apply
  [hypothesis: read from the scripts' calls in the load order; no play check of a multi-type
  gate has been made].
- Dead Money's bunker trap strips the whole gear with `RemoveAllItems`; that is not a weapon
  check: it makes no party and no hand-over for guests [hypothesis: the same reading of the
  scripts; the strip filter has no test against the data yet].
- A guest's own weapons are kept in the checkpoint container and given back when that guest
  itself is outdoors again, as the original game does for its player; the host leaving does not
  arm a guest still inside. A player that is no guest any more gets everything back [design].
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
- The Ultra-Luxe has two scripts for one locker, 0x0016569C: SCPT 0x00165687 takes every
  weapon, SCPT 0x00165689 keeps those on the exception list the player's Sneak picks. The
  greeter's dialogue offers the keeping one (INFO 0x001602F5) beside the plain one
  (INFO 0x001602F6) when the player has weapons it would keep [observed: FalloutNV.esm SCPT
  calls, INFO results and conditions, read from the records].
- A guest has no dialogue to choose with, so it gets one check per container: the script with
  the most exception lists, the first among equals [design].
- A guest behind a loading screen is in no place for these checks, and a party hand-over that
  reaches a guest already outdoors takes nothing [design].
- A check or give-back a guest's full stream refuses goes again before any later one to that
  guest; a guest that left or started its game again is checked anew [design].
- Single player is unchanged: this runs only with the co-op effects set (the host in a session).
- Deposits carry the party cell and apply only there (optional feature 5189 revision 4,
  `engine/nvf-coop/features/casino-weapon-check.wire`, [negotiation](../design/coop-net-core.md)).
  Only an agreeing guest joins the party, receives hand-overs and returns (`Effect::Checkpoint`,
  tag 6) or door verdicts (`Effect::DoorCheck`, tag 15), and sends `more_flag::JOINING`.
  The host never relays that bit. Both ends ignore unselected checks [design].
- A missing or different optional revision permits play together. The host skips that guest.
  This build also skips the guest's own scripted weapon hand-over on such a link. A reconnect
  waits for the answer before releasing earlier weapon holds, even indoors. Dead Money's
  separate strip stays under its story's rules [design].
