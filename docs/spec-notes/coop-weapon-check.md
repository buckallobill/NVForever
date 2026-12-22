# Co-op weapon checks

What the host's game does when a casino's guard asks the player to hand over weapons, and what
each guest gets of it. No form numbers are listed here: the checks are found in the load
order's scripts at run time (`fnv_game::coop::weapon_checks_of`), by the call that puts the
player's items of a form type into a container (`RemoveAllTypedItems`).

- A check hands over the items of one or more form types; its calls of one type are
  alternatives (a list picked by the player's Sneak) and calls of different types all apply
  [hypothesis: read from the scripts' calls in the load order; no play check of a multi-type
  gate has been made].
- A whole-gear strip (`player.RemoveAllItems <container>`: the Hidden Valley bunker's, as the
  escort's box or the capture line takes the player's gear, and Dead Money's bunker trap) is no
  weapon check. Its party is only the agreeing guests in the host's place that share quest progress with
  the host, counted where the host's player stood before the frame, since the bunker's box takes
  the gear and moves the player to the floor below in one script run [observed: the load
  order's script records; design, owner 2026-12-11: with shared progression a guest is stripped
  with the host]. A guest playing its own story keeps its gear [design].
- Each member gets its own back with the host's: when the strip's container gives the host's
  back (Dead Money's way out), or when the host's player opens the container. Hidden Valley has
  no give-back script: the deal with the Elder enables the footlocker and the player loots it
  [observed: FalloutNV.esm script records]. A player opening a strip container that holds its
  own gets it back there too, so a guest whose host reloaded or never opened it is not stuck
  [design].
- A guest that sits out the strip's questline (Brotherhood of Steel for Hidden Valley, Dead
  Money for its bunker) keeps its gear, and so does one still joining or behind a loading screen:
  the place it was last heard in is not where it stands [design].
- A host's load, a guest's rejoin and a stream that starts again put the strips in step with the
  world the host plays. The host counts as stripped when its run saw the strip, or when the save
  is between the strip and the way out (VMS55 stage 1 or 2 done; NVDLC01MQ01 stage 5 done and
  NVDLC01MQ03 stage 100 not done) and the container holds something. A guest that holds gear then
  gets it back with the host's; with the host not stripped it gets it back at once, so a save from
  before the strip strands nothing [design].
- A check or give-back a guest's full stream refuses goes again before any later one to that
  guest [design].
- Dead Money's own trap and the host's strip use the same per-player hold. When either has
  set up that hold, the other leaves subsequently acquired gear with the guest. A guest's
  scripted return reads only its own hold even if the host's return has already emptied it.
  These rules keep the host's items in the host's container and the guest's items with the
  guest [design].
- A solo load of a guest's save made after Hidden Valley's strip keeps it (it comes back at the
  footlocker) only when the character shared quest progress in Still in the Dark, its own world
  is past the strip (VMS55 stage 1 or 2 done) and can open the footlocker (it is enabled, or
  stage 10, whose line enables it, is still ahead). Otherwise the load gives the gear back
  [design, owner 2026-12-09: strip kept on a solo load only with shared progression at that
  quest state, so nobody is soft-locked].
- A guest's own weapons are kept in the checkpoint container and given back when that guest
  is outdoors again after being inside. The host leaving does not arm a guest still inside.
  If the guest handed over outdoors and has not been inside since, the host's give-back
  returns its weapons [design].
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
- A guest that really leaves a host's game (it leaves the lobby, goes to the main menu, quits,
  loads another save, the host ends the lobby or the link is gone) gets its checked weapons
  and Hidden Valley gear back before its leaving autosave. Dead Money's strip and add-on gear
  stay only if shared progress claimed NVDLC01MQ01 stage 5 and did not claim NVDLC01MQ03
  stage 100. The guest's own story can then return its items at the way out. Otherwise, the
  add-on's gear (the collar and jumpsuit) comes off before the items come back
  [design, owner 2026-12-09].
- A solo load of a guest's save made inside the Sierra Madre keeps the strip and the collar
  (the items come back at the way out, as in the base game) only when the character shared quest
  progress there and its own world is at that state: NVDLC01MQ01 stage 5 done, NVDLC01MQ03
  stage 100 not done. Otherwise its own world has no way out to play, so that load gives
  the items held by that checkpoint back and removes its story gear. A different strip is
  evaluated separately, even when both containers are in add-ons
  [design, owner 2026-12-09: strip kept on a solo load only with shared progression at that quest state, so nobody is soft-locked].
- The run a load starts while its carried join is not answered yet gets nothing back, and the run
  that handed its lobby to it neither; a run whose join failed is treated as a solo load
  [design].
- The host only creates a strip party after a successful inventory transfer, with co-op
  effects enabled, into a container the scripts name as the target of such a call. Those are the
  containers that give a guest its own back when opened. A solo game can return a retained guest hold when its player opens the
  strip container [design].
- A guest behind a loading screen is in no place for these checks. A weapon hand-over
  arriving after the guest went outdoors takes nothing. A restarted guest is checked anew
  [design].
- Weapon checks are optional per host–guest link (feature 5189 revision 1,
  `engine/nvf-coop/features/casino-weapon-check.wire`, [negotiation](../design/coop-net-core.md)).
  Only an agreeing guest joins the party, receives hand-overs and returns (`Effect::Checkpoint`,
  tag 6) or door verdicts (`Effect::DoorCheck`, tag 15), and sends `more_flag::JOINING`.
  The host never relays that bit. Both ends ignore unselected checks [design].
- A missing or different optional revision permits play together. The host skips that guest.
  This build also skips the guest's own scripted weapon hand-over on such a link. A reconnect
  waits for the answer before releasing earlier weapon holds, even indoors [design].
- Both whole-gear strips use the same tag 6. Without agreement the host sends neither
  strip nor return, including on a rejoin or stream reset. An older guest keeps its gear
  as far as the host is concerned. Its own scripts still follow that build's rules [design].
- On an older host this guest keeps its gear unless a local strip runs. Without a Dead
  Money hold the guest declines the checkpoint's collar. Dead Money's trap keeps a
  personal hold for the scripted return and allows the collar while stripped. Hidden
  Valley's hold comes back at the footlocker. Losing agreement releases neither strip
  nor collar. If the local exit is unavailable, leaving and loading solo use the quest
  safeguards above [design].
