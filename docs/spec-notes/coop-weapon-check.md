# Co-op weapon checks

What the host's game does when a casino's guard asks the player to hand over weapons, and what
each guest gets of it. No form numbers are listed here: the checks are found in the load
order's scripts at run time (`fnv_game::coop::weapon_checks_of`), by the call that puts the
player's items of a form type into a container (`RemoveAllTypedItems`).

- [design] Only weapon type 40 starts a party or a door check. A local script can
  deposit several types. A typed call cannot put a guest's items in a known
  whole-gear strip container, which is outside the casino return path.
- [design] This revision skips guest transfers to and from known whole-gear
  lockers. Ordinary containers still use the normal transfer.
- A guest's own weapons are kept in the checkpoint container and given back when that guest
  itself is outdoors again, as the original game does for its player; the host leaving does not
  arm a guest still inside. A player that is no guest any more gets everything back [design].
- [design] A respawn to a different place ends existing weapon checks once the
  guest leaves the original interior. A same-place revive keeps them. Two interiors
  of one venue count as different places. Story lockers stay separate.
- [design] A local weapon deposit skips a previous weapon check, even an empty
  one. Other types can go first in a local check. Restored holds have no type
  history and count as checked until checkout.
- [design] Checkout closes the hold even if the inventory rejects a stack. Save
  rejected stacks with their extra data separately and retry once on load.
  They cannot block a fresh check. Log returns only when items move. Quest items
  stay with the guest at check-in.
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
- [design] Ordinary solo transfers still run. A former guest can recover personal holds and pending returns.
- Weapon checks are optional per host–guest link (feature 5189 revision 1,
  `engine/nvf-coop/features/casino-weapon-check.wire`, [negotiation](../design/coop-net-core.md)).
  Only an agreeing guest joins the party, receives hand-overs and returns (`Effect::Checkpoint`,
  tag 6) or door verdicts (`Effect::DoorCheck`, tag 15), and sends `more_flag::JOINING`.
  The host never relays that bit. Both ends ignore unselected checks [design].
- A missing or different optional revision permits play together. The host skips that guest.
  This build also skips the guest's own scripted weapon hand-over on such a link. A reconnect
  waits for the answer before releasing earlier weapon holds, even indoors. A guest on this build
  skips known story lockers regardless of negotiation [design].
