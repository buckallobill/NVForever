# Co-op weapon checks

What the host's game does when a casino's guard asks the player to hand over weapons, and what
each guest gets of it. No form numbers are listed here: the checks are found in the load
order's scripts at run time (`fnv_game::coop::weapon_checks_of`), by the call that puts the
player's items of a form type into a container (`RemoveAllTypedItems`).

- Only type 40 starts a weapon party. A guest's local script can check several types.
  Without agreement this build skips these hand-overs [observed: `is_typed_weapon_check`,
  `weapon_checks_of` and `Game::coop_check_in` in crates/fnv-game/src/coop.rs].
- Each guest gets its own weapons back on going outdoors after being inside. The
  host leaving does not arm a guest still inside [design].
- [design] A respawn to a different place ends existing weapon checks once the
  guest leaves the original interior. A same-place revive keeps them. Two interiors
  of one venue count as different places. Story lockers stay separate.
- [design] A local weapon deposit skips a previous weapon check, even an empty
  one. Other types can go first in a local check. Restored holds have no type
  history and count as checked until checkout.
- [design] Checkout closes the hold even if the inventory rejects a stack. Save
  rejected stacks with their extra data separately and retry once on load.
  They cannot block a fresh check. Log returns only when items move. Quest items
  stay with the guest at check-in. Typed deposits skip whole-gear strip containers.
- [design] At the way out, remove a lent collar once. Limit the save's undo of
  unclaimed grants to what remains before personal stacks return, even without
  a loan.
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
- A guest behind a loading screen is in no place for these checks, and a party weapon check that
  reaches a guest already outdoors takes nothing [design].
- A check or give-back a guest's full stream refuses goes again before any later one to that
  guest; a guest that left or started its game again is checked anew [design].
- Ordinary single-player scripts are unchanged [design].
- Weapon checks are optional per host–guest link (feature 5189 revision 4,
  `engine/nvf-coop/features/casino-weapon-check.wire`, [negotiation](../design/coop-net-core.md)).
  Only an agreeing guest joins the party, receives hand-overs and returns (`Effect::Checkpoint`,
  tag 6) or door verdicts (`Effect::DoorCheck`, tag 21), and sends `more_flag::JOINING`.
  The host never relays that bit. Both ends ignore unselected checks [design].
- A missing or different optional revision permits play together. The host skips that guest.
  This build also skips the guest's own scripted weapon hand-over on such a link. A reconnect
  waits for the answer before releasing earlier weapon holds, even indoors. Dead Money's
  separate strip stays under its story's rules [design].

## Whole-inventory strips and saves

- [design] The named bunker locker is a strip even if a changed script hides
  its destination from the scan. Returning another locker in that plugin
  preserves the receipts for gear still held, so spent ammunition stays spent.
- [design] Full recovery removes both a loaned collar and a later granted
  collar before returning personal items. The scripted exit settles them separately.
- [design] Only a successful live item reward marks a stage as received. Caps
  use the award ledger. A kept bunker strip has individual receipts, so Villa
  arrival pays the missing items even after a partial delivery. Spent ammunition
  with a receipt stays spent.
- **Older saves can repeat a reward.** [observed: `ClaimLedger`, `coop_owe`,
  `coop_pay_owed` and `coop_arrive_in_the_villa` in
  `crates/fnv-game/src/coop_joint.rs`] When a pending claim replays, an old
  save may have no record that the guest received an item and later sold it
  or used it up. If the guest has none left, the replay can mark it as owed.
  The guest gets it again once, when its own world sets the stage or on
  arrival in the Villa with the strip kept. A saved stage receipt or a
  matching entry in the kept bunker's gear can still prevent this. Caps
  are excluded even from an old list of outstanding rewards.
- **A partial delivery can leave items missing.** [observed:
  `take_coop_gift_or_loan` in `crates/fnv-game/src/coop_rewards.rs` and
  `coop_owe` in `crates/fnv-game/src/coop_joint.rs`] Except for the kept
  bunker stage with individual receipts, replay treats the first non-loan
  hand-out received as payment for the entire stage. If the connection
  breaks before the next item arrives, replay skips that item too.

- [observed: DeadMoney.esm SCPT 0x0100C59E, FalloutNV.esm SCPT 0x0015E57A and INFO 0x000E2849,
  fnvtool script decompile, 2026-12-24] Dead Money's bunker and Hidden Valley use
  player-to-container `RemoveAllItems` (`strip_containers_of` finds them). A checkpoint return also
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
- [observed: DeadMoney.esm SCPT 0x01013FB4 and QUST 0x01000FC1, fnvtool script decompile,
  2026-12-24] The way out empties the
  container into the player after NVDLC01MQ03 stage 100 has taken the collar. [design] The
  host then tells every agreeing guest, since a host that loaded a save has no record of
  who was stripped. A guest that holds gear loses the collar and gets the gear back. One
  that holds nothing gets nothing.
- [observed: DeadMoney.esm QUST 0x01000FBF stage 5, fnvtool script decompile, 2026-12-24;
  pair run p5990-leave, 2026-12-22, build
  6456e8f671] The stage also equips the jumpsuit, the collar (NoUnequipFlag 1) and the
  Holorifle on the player. The guest was handed them and wore none. [design] The host tells
  its guests what its scripts put on it and it still wears (`SceneView::worn`, a field the
  message already had and sent empty). A guest equips those of them it took as hand-outs in
  the last 10 game seconds, with the same lock. One it refused or had already is left
  alone. A locked one comes off when the host's script takes the host's off.
- [observed: pair run p5990-off, 2026-12-22, build 6456e8f671] A guest that shares no quest
  progress was stripped too and then refused all six hand-outs, so it stood in the Villa
  with nothing. [design] While the add-on's checkpoint holds its items, such a guest is lent
  the items that add-on's quests hand out. That is the set a sharing guest's gear is taken
  from: every hand-out of the add-on's quests until the way out, not one stage's. Notes,
  cards and every other quest's hand-outs stay refused, and no stage is claimed or marked as
  given. The gear goes, off and unlocked, when the checkpoint gives the guest's items back
  and on a leave, before the save. A sharing guest keeps all but the collar at the way out.
- [observed: reading the code of f33b22d02f] The guest's own save kept the hold and left that
  gear out, so a load inside the add-on (everyone down, or a quickload in the lobby) left it
  stripped and with nothing. [design] While the checkpoint holds its items, its save keeps
  the gear, how it is worn, the lock and the ammo that is left, and marks as lent what it did
  not earn. Used-up ammo stays used. A guest who kept the strip for its own
  way out keeps the collar locked beside a host who never reached the strip.
  Only the current host's trap, bunker or exit progress lets its worn list
  release that lock. A complete list must omit the collar for more than
  three game seconds [design].
- [design] The save also keeps which stage handed out each piece. A host that loads a save and
  plays the stage again gives such a guest nothing twice, its ammo included.
- [design] A guest that is stripped 5 game seconds after the host's story has NVDLC01MQ01 stage
  5 done, and was never handed that gear, is lent it, with the counts of the stage's own
  script: it loaded a save made between the strip and the stage, or its own game had done the
  stage. Not after NVDLC01MQ03 stage 100. The host's story the guest already hears tells it,
  so there is no new message. A guest that joins past the stage with its own items on it was
  never stripped: it keeps them and is lent nothing.
- [observed: DeadMoney.esm SCPT 0x0100C59E, fnvtool script decompile, 2026-12-24] The trap sets
  NVDLC01MQ00 stage 100 before it strips the player. [observed: DeadMoney.esm REFR 0x01013FB3,
  fnvtool world refs, 2026-12-24] The return trigger (SCPT 0x01013FB4) stands in the bunker's
  cell, SLBoSBunkerINT, which is FalloutNV.esm's and not the add-on's own.
  [design] A guest that joins or loads still stripped gets its own back, as at the way
  out, once the host stands outside the add-on's cells and worldspaces and either NVDLC01MQ03
  stage 100 is done, or neither the trap's stage nor NVDLC01MQ01 stage 5 is. The second is not
  for a guest that shared the bunker's stage and not the way out: its own story gives its items
  back, so it stays stripped. The second also needs a full round of the host's story first. Both
  need the guest's load over, the host heard, and 5 seconds without a break. What the host sent
  before it loaded a save does not count. It reads the story and place the host already sends.
- [design] A host that ends or crashes: with nothing shared the guest gets its own back before
  its autosave, with no lent gear and no lock. A guest that was down then is not saved; its
  last save, loaded alone, gives the same back.
- [design] The gear below follows the strip's own rules on leave and load. Any other locked
  hand-out is unlocked and taken off in the guest's own save. If the guest claimed the stage,
  the replay equips it again as its own story does.
- [observed: DeadMoney.esm SCPT 0x01001D1D, fnvtool script decompile, 2026-12-24] A lost ending puts the player's weapons into the
  bunker's container by type. [design] That does not make the bunker a place with a weapon
  check at its door.
- [design] Neither direction of a mixed link carries either half of a strip. The guest
  keeps its inventory. Without a Dead Money hold it gets no checkpoint gifts or collar.
  Hidden Valley uses no add-on gear gate. Scripted travel, including the summon across
  Ramos's locked door, remains independent of 5189. This build also skips local strip
  transfers and leaves the host's locker contents alone. An older guest still runs
  its own local scripts under its own rules.
- [design] A confirmed refusal settles holds as on leave, including story gear
  even without a casino hold. The shared Dead Money exception below still applies.
  A handoff or unanswered carried join forces no return.
  A failed join uses the solo rule after claim replay.
- [design, owner 2026-12-09] On a real leave, before autosave, return every hold except
  Dead Money's own strip when the character claimed NVDLC01MQ01 stage 5 and has not
  claimed NVDLC01MQ03 stage 100. On solo load require shared bunker progress and
  those stages done and undone respectively in the restored world. Hidden Valley
  always returns on a leave, has its own rule on a solo load (below) and cannot itself
  cause Villa arrival.
- [design] With the strip kept, the collar stays, replay of the bunker stage brings
  the stripped character to the Villa, and its own way out removes the collar and
  restores its items. Otherwise remove the loaned gear before returning inventory.
  Once NVDLC01MQ03 stage 100 is claimed or done, a leave or a solo load before the
  return trigger settles the hold as that trigger does: earned gear stays.
  See `coop_joint.rs`, `functions/items.rs` and `coop/checkpoint.rs`.

## Hidden Valley's strip

- [observed: FalloutNV.esm SCPT 0x0015E57A, INFO 0x000E2849, fnvtool script decompile,
  2026-12-24] The bunker's box, or the capture line, takes the player's gear into
  HVStripContainer (0x000E3669).
- [observed: FalloutNV.esm INFO 0x0016329B, SCPT 0x00176982, fnvtool script decompile,
  2026-12-24] Either the line that makes the deal with the Elder or the arrival script after
  the capture enables the footlocker, and the player loots it.
- [observed: all script units of FalloutNV.esm, fnvtool script decompile, 2026-12-24] No script
  gives the gear back: only those four records name the container, and none of them moves
  anything out of it.
- [design, owner 2026-12-11] With shared progression a guest is stripped with the host. The
  strip takes only the agreeing guests in the host's place that share quest progress and do not
  sit out the Brotherhood of Steel questline. The others keep their gear. No gear is handed out
  here, so nothing is lent, unlike in Dead Money, whose strip takes everyone there.
- [observed: FalloutNV.esm SCPT 0x0015E57A, fnvtool script decompile, 2026-12-24] The box takes the gear and moves the player to the floor below in
  one script run. [design] So the party is counted where the host's player stood before the
  frame.
- [design] A host opening a tracked footlocker tells every agreeing guest,
  including one whose local script took the gear after the party window.
  Each guest gets its own back when the host's player opens the footlocker, or when it
  opens the footlocker itself, so a guest whose host never opens it is not stuck. The gear is
  back before the container menu lists the player's items. Opening Dead Money's
  locker does not bypass its story exit or collar removal.
- [design] When a guest takes its place in the host's run, or its stream starts again, the host
  looks at the strip once for it. The host counts as stripped when this run saw the strip, or
  when VMS55 stage 1 or 2 is done and the container holds something. Then the guest gets its own
  back with the host's. Otherwise it comes back at once, so a host that loaded a save from
  before the strip leaves nobody without gear. Dead Money's strip does not go by this rule but
  by the host's story and place (above).
- [design] An empty transfer to Hidden Valley starts no party. The host still
  tracks the footlocker for returns from local guest scripts. Dead Money's
  bunker can strip the party even when the host carries nothing eligible.
- [design] A guest's own copy of the strip script uses the same hold as the host's word, so the
  second of the two takes nothing. It is not counted as the host's story.
- [design, owner 2026-12-09] A solo load of a guest's save keeps the strip only when the
  character shared progress in Still in the Dark (VMS55), its own world is past the strip
  (stage 1 or 2 done), and the footlocker is enabled or stage 10, whose line enables it, is
  still ahead on an unfinished quest. A closed locker cannot wait for a completed
  or failed quest. Otherwise the load gives the gear back. Each strip is decided on its own.
