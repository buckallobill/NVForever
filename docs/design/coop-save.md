# Co-op players in saves (design)

Two ways a save can hold co-op, both NVForever's own design, not a behaviour of the
original (which has one player) [design]:

- **One save for several players** (§1–§4): a save keeps players 2–4 beside the game's
  own player. No mode plays them yet; the game and the engine keep what a save gave
  them and write it into the next save unchanged.
- **Network co-op** (§5): every player keeps its own solo save. A guest in the host's
  world saves its own game with its character as it is now, and the host's story
  reaches it as claimed stages it replays at home (docs/design/coop-shared-progress.md).

The two share the `Character` type and the rule that every co-op part is optional and
absent in a one-player save.

## 1. What is per player, what is shared

**Per player** (each of players 2–4 has its own copy; player 1 keeps the fields it had):

| Part | Player 1 (unchanged) | Players 2–4 (`fnv_game::coop::CoopPlayer`) |
|---|---|---|
| Actor: base form, cell, position, rotation, inventory (equipped items, condition, mods), S.P.E.C.I.A.L. the world holds, scale, equip locks | `sim.refs[0x00000014]` (`fnv_sim::world::RefState`) | `actor` (the same type) |
| Heading and view pitch | the save header's `place` | `heading_deg`, `pitch_deg` |
| Health and every other actor value (base, permanent and temporary modifiers, damage), dead, unconscious, factions, level | `extra[0x00000014]` (`RefExtra`) | `extra` (the same type) |
| Character: name, sex, look, race, level, XP, perks, tag skills and slots, skill points, need stages, misc statistics, kill counts, notes and holotapes, power armour training, Caravan cards | `player` (`PlayerState`) | `character` (`fnv_game::coop::Character`, those fields of `PlayerState`) |
| Magic effects active on the character (aid, abilities, worn enchantments, needs' and radiation effects) | `effects` with target the player | `effects` |
| Engine: first/third person and distance, sneak, always run, flashlight, magazine of the weapon in hand | `EngineSnapshot` | `EngineSnapshot::coop` (`nvf_play::save::CoopEngine`) |

**Shared** (saved once, as before): quests, script variables and instances, the world
(every other reference, globals, cells, form changes), dialogue topics and lines said,
reputation and crimes, factions the player is an enemy of, map markers and fast travel,
challenges, achievements, casino winnings and bans, the controls scripts disabled,
hardcore, the Pip-Boy radio and active quest, weather, time.

## 2. Format

All new fields are optional and absent in a one-player save, so the formats keep their
versions (`fnv.game.state/1`, `nvf.engine.state/1`, `nvf.save.header/1`): an older save
reads as one player, and a one-player save is byte-for-byte what it was.

- **Body, game part**: `GameSnapshot::coop`, a list of `CoopPlayer`, in slot order. Each
  has `slot` (2–4). A list naming a slot outside 2–4 or one slot twice fails the load
  (`fnv_game::coop::checked`).
- **Body, engine part**: `EngineSnapshot::coop`, a list of `CoopEngine` by the same slots.
- **Header**: `SaveHeader::coop`, `{slot, name, level}` per player, for the load list
  (filled from the body's characters when saving).

FormIDs in the new parts are written as everywhere else (`0x%08X` strings), so a save
loaded into another load order remaps them with the rest (`fnv_save::remap_json`); a
co-op player's effects of plugins no longer loaded are dropped
(`GameSnapshot::drop_gone`), and the magazines' weapons are remapped beside player 1's.

## 3. API (fnv-game)

- `Game::coop`: players 2–4 in slot order; `coop_player(slot)`, `set_coop_player(p)`
  (checks the slot), `remove_coop_player(slot)`.
- `CoopPlayer::copy_of_player(&game, slot)`: a player made as a copy of player 1 now (a
  starting point for a joining player, and the tests').
- Test: `coop_players_round_trip_apart_from_the_player` (crates/fnv-game/tests/synthetic.rs).

## 4. Left for the co-op mode

These are for the one-save mode; network co-op (§5) needs none of them.

- References for players 2–4 in the world (so scripts, AI and combat can name them), and
  what `ActiveEffect::target` of a co-op player's effect is then: today it is written as
  it was taken (player 1's ID) and means that character.
- Moving a character between player 1 and a co-op slot (who hosts a loaded save).
- Whether any shared part should be per player after all (reputation, map markers,
  the active quest): an owner decision.

## 5. Network co-op

Each player plays its own game and keeps its own saves; the host's world is the shared
one while a lobby is open (docs/design/coop-shared-progress.md, `nvf_coop`).

| Part | Where it is kept | Code |
|---|---|---|
| A guest's own game as it was when it joined (place, world, quests, time) | in memory while it is a guest | `nvf_play::save::KeepSolo` asks, `SoloBase` holds |
| A guest's save | its own game with the character as it is now: the place, world, quests and time are its own; inventory, values, level, XP and perks are what it has now | `save_now` with `SoloBase`, `GameSnapshot::with_character_of` |
| What the host's story gave or took (its quest items, the perks its scripts gave) | taken off the guest's save, except the unique rewards of the stages it claimed | `fnv_game::coop_story` (`CoopStory::undo_on`) |
| What Doc Mitchell gives, on a guest that joined before he spoke (#10680) | given in the host's world only (`CoopStory`, taken off the guest's save): in its own game he gives it himself; owed again after that save is loaded and joins | `Game::give_opening_kit` (`fnv_game::coop_opening`) |
| The character's stable ID | `PlayerState::character_id`, made at its first join as a guest | `Game::ensure_character_id` |
| Stages it claimed, reputation from its own acts in them | `PlayerState::claims` (`coop_joint::ClaimLedger`), replayed when its own world next loads, then cleared | `Game::replay_claims`, `nvf_play::save::replay_claims` |
| Map markers it found while visiting | its save's found set (the engine part's `map_markers_found`): its own game's, plus the markers it claimed (`ClaimLedger::markers`, taken out of the character as it is written) and every marker this game found by walking near it since its own game was kept (`DataState::found_since_kept`, cleared by `keep_solo`), so one found before the game was flagged a guest (the trip beside the host) is kept too; never the live found set as a whole, nor a marker found in the run before this save was loaded (#6221, #7744) | `nvf_play::save::guest_engine` |
| Which characters were there for each stage the host set | the host's save, `GameSnapshot::coop_presence` (`coop_joint::SessionPresence`) | `Game::coop_joint_stage` |
| Gear checked in at a checkpoint (including the Sierra Madre and Hidden Valley) | the guest's save, `GameSnapshot::coop_checked`, `coop_checkpoint_gear`, `coop_checkpoint_lent`, `coop_checkpoint_handed` | `Game::coop_check_in`, `coop_check_out` |
| Personal gear still owed after checkout | The guest's `GameSnapshot::coop_pending_returns` keeps each rejected stack's FormID, count and inventory extras. The locker is free for a new visit. Loading retries each return and keeps any that still fail. What a locker of a plugin no longer loaded held is owed the same way (`nvf_play::save`, `return_lost_holds`). | `Game::coop_return_stacks`, `Game::coop_restore_checkpoints` |
| Borrowed checkpoint gear | The guest's `GameSnapshot::coop_loan_stacks` lists individual loan quantities by item FormID, including held rewards from unclaimed stages. Checkout matches each loan by quantity. For items without stack counts, older saves use `coop_checkpoint_lent`. | `Game::coop_loan_stacks_in_save`, `Game::coop_finish_check_out` |
| A guest's save request | never a save of the host's kind: at most the host's own autosave comes forward, once per two minutes | `nvf_coop::progress::SaveForward` |

The new fields are optional like §2's: `fnv.game.state/1` stays, empty fields are omitted,
and missing fields load with their defaults (test:
`network_co_ops_save_fields_are_absent_solo_and_round_trip_when_set`, beside §3's).

What a guest loots, buys and wears stays in its own save through the file, after leaving and
joining again and after hosting from it (`nvf_play::save`,
`a_guests_loot_purchases_and_worn_gear_survive_leaving_joining_again_and_hosting`, #9521)
[design].

The map markers' round trip (join, find places beside the host, leave, load the guest's
own save, join again) is `a_guests_map_markers_survive_joining_leaving_and_joining_again`
(`nvf_play::save`) [design].

### What a guest took, when it comes back (#6098) [design, proposed]

A guest's save is its own game, so what it took in the host's world would be there again at its
next visit. With the host's **Shared loot** off (each player loots their own copy,
docs/design/coop-social.md), what a guest took stays taken for that guest:

- [design] Once the guest hears sharing is off, new pickups are private, including
  Take All on menu close. Earlier shared requests settle separately with the host.
- After keeping the solo game, wait for the first setting and any private replay
  before allowing loose pickups or menu takes from sources tracked for this host.
  The player can retry after the wait. Hold receipts from other sources in memory
  within the reference and row limits. On a private start, deduct those takes during
  replay. A shared start or departure discards the pending pickups. Saving before
  the first setting arrives keeps only previously confirmed history.
- A private join hides picked-up placed items. A container in the frozen solo snapshot
  gets ceilings only on the forms taken. For a new roll, keep the last remainder too
  (including empty), even if replication materializes the reference before restore.
  Depositing and taking the same form cannot raise its ceiling.
- Leave uncarried quest gear accessible. Use the authored and current quest flags.
  If a taken quest form is missing from the container, restore one, whether or not
  the container had one of its own: losing it could block a quest.
- An uncarried item that only has a script comes back as one unit, and only to a
  container that had it in the guest's own game or in the new roll. One the guest put
  in and took out again does not come back, so it cannot be sold again and again. A
  placed scripted item stays where it lies while the guest does not carry it.
- A quest flag set only during the visit can vanish with the host's story. Leave
  those loose items out of the record and mark those container forms as protected
  (`null` ceiling), even if carried. A hand-in or storage can thus leave duplicates.
- A respawning container in a resettable cell loses its ceiling on a return after
  `iHoursToRespawnCell` since the take on the host clock. Normal cell resets govern
  actual refill. Taking another item while the cell stays loaded keeps earlier
  limits. An unchanged receipt does not restart the timer. A refill, including a merchant restock or ResetInventory,
  clears only that container's history even on the frame sharing starts or the link ends. If the frozen
  solo game already had the cell unloaded, the first entry keeps recent or undated
  restored contents through a timed reset. Other containers and actors reset as
  usual. A scripted reset still wins. No cell timestamp changes. If the clock is
  late, apply history conservatively at join and date new takes at the first available
  host time, possibly on a later visit. Never replay again when the clock arrives.
- Use `engine.extra.guest_loot` by host key, including a session peer key for address
  joins when available. Keyless visits share `direct`. Old mixed records cannot be
  attributed to individual peers. Campaigns using one key share history. Quest sync
  still requires its proven key. Only a private start replays history. Switching
  sharing off keeps the current copy (coop-social.md). Solo and host play never replay.
- Bound save size and join work to 32 hosts per character, 2,048 references and
  4,096 combined item rows per host. Cap stored stacks at 1,000,000 for arithmetic
  headroom. Skip excess updates, oversized histories and invalid containers.
- Excludes bodies, drops, temporary clones, deposits after the last take, condition
  and mods. Older saves start empty. A build unaware of this optional engine part
  can load the save but loses that history on resave.
