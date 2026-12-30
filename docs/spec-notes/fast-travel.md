# Spec note: fast travel from the Pip-Boy's world map

**The words** (#2984, #7613): the question is the original's, "Do you want to travel to
<place>?" over Yes and No [observed: screen-strings-observed.md, o40n_travel_out.041],
unless a plugin sets `sTravelQuestion`. The refusal from a place that forbids travel is
the original's, "You cannot fast travel from this location." [observed:
screen-strings-observed.md, o40k_travel.050]; the original shows it as a HUD notice, where
NVForever shows a box with OK. The other refusals are NVForever's own sentences [design]
where no plugin sets their settings (`pipboy::data::travel`); `sNoFastTravelScriptBlock`
is FalloutNV.esm's.

Tags as in `nif.md`: `[documented]` cites a page or file, `[observed]` says what was
looked at, `[hypothesis]` is a reading that nothing has confirmed yet. `[design]` marks
what is NVForever's own. Implementation: `engine/nvf-play/src/pipboy/data/travel.rs`
(the rules, the box's model, the trip) and `pipboy/data.rs` (the click on the map — or
the controller's A on a marker — and the box drawn over it). The Pip-Boy itself:
`pipboy.md` §5.3.

## 1. Sources

- **The owner's screenshot** (2026-10-17, kept privately) of the original's World Map
  in Freeside with the question box up: a black box with a thin border in the middle of
  the Pip-Boy's screen, "Do you want to travel to Goodsprings?" centred at its top,
  "Yes" in a bordered box above "No", both centred.
- **The GECK wiki** (the owner's export, `functions.xml`, `Misc.xml`): the pages
  EnableFastTravel, GetPCCanFastTravel, GetMapMarkerTravel, SetOnFastTravelEventHandler,
  the Reference page's "Map Marker" section, and the list of game settings.
- **xEdit's record definitions** as `schemas/fnv/world.json` records them: CELL `DATA`,
  WRLD `DATA`, REFR `FNAM` flags.
- **The game's interface files** in `Fallout - Misc.bsa`: `menus\message_menu.xml` and
  `menus\main\map_menu.xml`. Described in plain words; nothing of them is shipped.
- **The plugins** (FalloutNV.esm and the DLC masters), read with `fnvtool` and a
  throw-away reader of the records' flags (kept privately).

## 2. When the player may travel

**Which markers** [documented: GECK wiki, Reference, Map Marker]: a map marker's "Can
Travel To" flag (`FNAM` bit 1 [documented: xEdit]) lets the player travel there at once;
without it the player "must discover it before fast travel is allowed". ShowMap's
canTravel and ShowAllMapMarkers' canTravel make markers travel targets too [documented:
GECK wiki ShowMap, ShowAllMapMarkers; `fnv_game::functions::player`]. The interface
file keeps a flag per marker, "True if this marker can be used for fast-traveling"
[documented: map_menu.xml, `MapMarkerTemplate` `user0`]. A click on a known marker that
is not a travel target is answered with the setting `sNoFastTravelUndiscovered`
[hypothesis: by its name].

The World Map includes markers from every worldspace sharing its map root: follow
`WNAM` while `PNAM` Use Map Data (bit 2) is set [documented: xEdit WRLD,
`schemas/fnv/world.json`]. Each uses its own `ONAM` and bounds before projection on
the root's `ICON` / `MNAM`; the root's own offsets apply too [observed: run08 captures
of MapMenu traits, 2026-11-07; formula in `pipboy.md` §5.3]. Discovery within `XRDS`
requires the player to be in the marker's own worldspace. The Local Map and compass
keep that worldspace's markers [design: `engine/nvf-play/src/pipboy/data.rs`].
Travel uses the marker or linked arrival reference's destination worldspace, including
another member of the map family; the clock rule below is unchanged
[design: `engine/nvf-play/src/pipboy/data/travel.rs::go`].

**From where.** The game settings name the refusals [documented: GECK wiki, game
settings list]: `sNoFastTravelScriptBlock`, `sNoFastTravelCell`, `sNoFastTravelInAir`,
`sNoFastTravelCombat`, `sNoFastTravelHostileActorsNear`, `sNoFastTravelOverencumbered`,
`sNoFastTravelAlarm`, `sNoFastTravelUndiscovered`, and `sFastTravelNoTravelHealthDamage`.
Only `sNoFastTravelScriptBlock` has a record in FalloutNV.esm ("Fast travel is currently
unavailable from this location.") [observed]; the others' texts live in the program and
are not read (its code section is encrypted). NVForever uses a plugin's text when one
sets it and its own wording otherwise [design]. What each one means, and the order they
are tried in, are NVForever's reading [hypothesis unless marked]:

1. **A script forbade it**: `EnableFastTravel 0` until `EnableFastTravel 1`, unless its
   keep flag was set [documented: GECK wiki EnableFastTravel; `fnv_game` keeps the flags]:
   - a script's MoveTo of the player lifts it, whatever the keep flag: short (600
     units inside the loaded cells) or far, into and out of interiors, within one
     worldspace or into another [observed: base game, captures
     p154_fast_travel_ban_10423 and p154b_fast_travel_ban_moveto_10423, #10423]. The
     raft back from the Fort is such a move: its script (SCPT 001672C8) moves the
     player between markers 00129539 and 00139B67, both in WastelandNV [observed:
     FalloutNV.esm, read by the observer session];
   - waiting, a walk of about 8,000 units across exterior cells, SetPos, and the
     console's coc and cow (also from an interior to outdoors) do not lift it [observed:
     the same captures];
   - going through a door from an interior out to an exterior lifts it unless the keep
     flag is set [documented: the catalogue notes of EnableFastTravel; keepOnCellChange];
     untested in the original, where doors autosave, so NVForever keeps that rule as
     written.
   Text `sNoFastTravelScriptBlock`.
2. **The place forbids it**: the worldspace's `DATA` flag "Can't Fast Travel" (bit 1) or
   the cell. Text `sNoFastTravelCell`. In FalloutNV.esm the worldspace flag is set on
   GamorrahWorld, TheFortWorld and Lucky38World; Dead Money sets it on its eight Sierra
   Madre worldspaces [observed].
   - **An interior forbids it**: after `EnableFastTravel 1` too, a player "inside an
     interior cell" is "still … not permitted to fast travel" [documented: GECK wiki
     EnableFastTravel]; the eligibility check includes "restrictions on interior
     departures" [documented: GECK wiki GetPCCanFastTravelWithMessage]. A player reports
     the same of the original (#3434).
   - **CELL `DATA` bit 2** is named two ways. "Invert Fast Travel Behavior" [documented:
     GECK wiki GetCellFlag and SetCellFlag, whose example sets it on the interior
     Gomorrah00; fopdoc's Fallout 3 and New Vegas CELL pages; xEdit 4.1.5's FNV
     definitions]; "Can't Travel From Here", "check to disable fast travel from this
     cell" [documented: GECK wiki Common Data, the editor's checkbox; xEdit 4.1.6 and
     `schemas/fnv/world.json`]. For Skyrim the same bit is *not* Can't Travel From Here,
     interiors only [documented: UESP, Skyrim's CELL page; another game]. NVForever takes
     it as the inversion: set, an interior allows travel and an exterior forbids it
     [observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + ShowOffNVSE
     Plugin 184 + JIP LN NVSE 57.30 (5730), 2026-11-25, `GSDocMitchellHouse`
     (`0x00103DF9`), 10 official base masters, read-only console probe
     `w6d10_38_enable_fast_travel_keep_and_pccanfasttravel`
     (`tools/capture/nvse/catalogs/wave6d10_world_weather_water_map.json`):
     `PROBE|w6d10_38_enable_fast_travel_keep_and_pccanfasttravel|init(can=0,ovr=0,b2=0,b7=0)|eft(keep=1,aft0=1,en=0)|cell(b2=1,b2Ban=0,b7=0,b27=1)`;
     zero DLL, PDB, or third-party source consulted — setting bit 2 enables interior fast
     travel (`b2=1`), `EnableFastTravel 0` still blocks it (`b2Ban=0`), and bit 7 ("Behave
     Like Exterior") neither enables interior fast travel alone (`b7=0`) nor re-inverts
     bit 2 (`b27=1`); over-encumbrance refusal while bit 2=1 and `WRLD` bit 1 flags
     likewise confirmed in `w6d10_39_fast_travel_encumbrance_and_worldspace_cant_ft`:
     `PROBE|w6d10_39_fast_travel_encumbrance_and_worldspace_cant_ft|enc(ok=1,over=0,back=1)|ft=0|wrldFt(wnv=0->1,gom=1,fort=1,l38=1)`]. No record settles it: none of the ten masters'
     CELL records, 516 of interiors and 44,076 of exteriors, sets it [observed: a
     throw-away reader of every CELL `DATA`, 2026-11-23], so no interior of the game
     allows travel by the data. Every map marker, and the reference each links to for the
     arrival, is in a worldspace [observed: the same reader, the base game and the four
     story DLCs].
   - An interior that behaves like an exterior (bit 7, "a 'fake exterior', with no
     landscape but sky and weather" [documented: GECK wiki Cell Lighting]) does **not**
     count as an exterior here: it neither enables interior fast travel alone (`b7=0`)
     nor re-inverts bit 2 (`b27=1`) [observed:
     `w6d10_38_enable_fast_travel_keep_and_pccanfasttravel` above]; the only one is Dead
     Money's test cell NVDLC01stealthTest [observed].
   - A worldspace's flag forbids travel in all its cells, whatever the cell flag
     [hypothesis]. Both are read as SetCellFlag and SetWorldspaceFlag left them [design].
   - The rule is `fnv_game::fast_travel::place_forbids`, which the map and
     GetPCCanFastTravel share. The player's travel tweaks Fast Travel From Anywhere, No
     Fast Travel, in the Air, Near Enemies and Encumbered change both answers, and
     `Game::fast_travel`'s, by one rule, `fnv_game::fast_travel::Tweakable::apply`
     (docs/design/tweaks.md, #9232). No Travel on a Crippled Leg and Costs a Bottle
     change the map's answer only [design: they are refusals of the player's own trip
     at the map, a crippled leg and a bottle the map takes; GetPCCanFastTravel answers
     the game's own rule plus the tweaks that lift or block that rule, and a mod that
     asks it before its own travel need not carry a bottle].
3. **In the air**: the player's collision body is not on the ground (falling,
   jumping). Text `sNoFastTravelInAir`.
4. **In combat**: a hostile actor near has detected the player — the music's battle
   test (`crate::music`, `MusicCues::combat`) [hypothesis: the player's own combat state
   is not modelled apart from it]. Text `sNoFastTravelCombat`.
5. **Enemies near**: a living hostile actor (`fnv_game::rest::hostile_to_player`)
   within `fHostileActorExteriorDistance` / `fHostileActorInteriorDistance` (3000 / 2000
   unless a plugin sets them, #8957) — the Wait menu's test and its distances
   (wait-menu.md §9) [hypothesis: the same settings serve both]. Text `sNoFastTravelHostileActorsNear`.
6. **Over-encumbered** [documented: GECK wiki EnableFastTravel, "if they are
   over-encumbered … they will still be not permitted to fast travel"]: the carried
   weight over the limit, outside god mode (as `crate::player::encumbered_walks`). Text
   `sNoFastTravelOverencumbered`. The perk entry "Has Fast Travel Always" (Long Haul)
   lifts this [documented: GECK wiki perk entry points]: the map lets an over-encumbered
   player travel with it (`nvf_play::pipboy::data::travel`, "fast travel: over-encumbered,
   but Has Fast Travel Always (Long Haul) lets the player travel").

The script extenders' GetPCCanFastTravel makes the same checks but the marker's
(`Game::can_fast_travel`, `crates/fnv-extender/src/nvse_showoff5.rs`).

Not built: the alarm refusal (`sNoFastTravelAlarm`: no alarm state is modelled) and the
health refusal (`sFastTravelNoTravelHealthDamage`: what it checks is not known).

## 3. The question box

The interface file of the message box says it draws "on top of the Pipboy"
[documented: message_menu.xml, a comment on its list's clipping], so the question is a
message box over the Pip-Boy's screen. On the screenshot it stands in the middle of the
screen, a black box with a thin line all round, the question centred at the top and
the two answers centred under it, the chosen one ("Yes") in a box [observed]. The text
is the setting `sTravelQuestion` [documented: the settings list; the text is not in the
plugins], which reads "Do you want to travel to Goodsprings?" for Goodsprings
[observed: screenshot]; the answers "Yes" and "No" [observed].

NVForever [design unless marked]: the box is drawn into the DATA page over the map, in
the Pip-Boy's amber, by the screenshot's look: 520 wide, centred on the map window,
the text in font 2 and the answers under it, the chosen one framed as the message box
frames its button (`message-menu.md` §2: the line at brightness 200, the fill at 40
opacity). Each answer's row is its text and 20, the text at the row's bottom, as the message box's buttons (`message-menu.md` §2) [design: the rows were 16 more than the text with the text halfway, which set the word high in its frame (a screenshot from play, 2026-11-07)]. It opens on Yes [observed: the screenshot]. Up and Down (W and S) move the
choice, Enter, Space or E take it, Y and N answer directly; the pointer chooses the
answer it is on and a click takes it. While it is up the map does not pan or follow the
pointer. A refusal is the same box with its text and an "OK" [hypothesis: the original
answers a click with a box; not seen].

## 4. The trip

**The destination** [documented: GECK wiki SetOnFastTravelEventHandler: the reference
the player is sent to "may or may not be an actual Map Marker", the real marker being
linked to it]: a map marker's linked reference (`XLKR`) is where the player arrives.
182 of the 189 named map markers in FalloutNV.esm have one [observed]; Goodsprings'
marker 0x000CDF51 links 0x001658B7, an `XMarkerHeading` named
`GoodspringsArrivalMarker` [observed]. Without one the player arrives at the marker
itself [hypothesis]. A link a script set with JIP's SetLinkedReference counts first, as
GetLinkedRef reads it [design: #7058]. The player is put on the ground by the arrival rule every travel
uses (`crate::phys`, simulation.md §7), facing the destination's heading.

**The loading.** The trip goes as every door's does: the Pip-Boy is put away and a
`TravelRequest` brings the loading screen up (`crate::loading`) [design: the same
path for doors, scripts and the console].

**The clock** [observed in the original, 2026-12-30: the measurements below, #10673]: the
game time the player would take to run the straight line from where they stand to the arrival
spot (not to the map marker) at the game's TimeScale (30 when the plugins lack it):
hours = distance / speed × TimeScale / 3600. Under one hour the time counts as it is; from
one hour on only the whole hours count, never rounded up. The speed is the player's own run:

- `fMoveBaseSpeed` (77) × `fMoveRunMult` (4) = 308 units a second with a weapon out;
- × `fMoveNoWeaponMult` (1.1) = 338.8 with the weapon holstered or none;
- × Speed Mult / 100;
- × (1 − the body armour's penalty − `fMove2HBigPenalty` with a two-handed weapon out): the
  two are added;
- × `fMoveOneCrippledLegSpeedMult` or `fMoveTwoCrippledLegsSpeedMult`.

The carried weight does not change it. The original takes a new Speed Mult or a changed
setting into account only after the next change of equipment; NVForever takes it at once, as
for the player's own run (actors.md §8.10, The player) [design]. Goodsprings to Primm is
1 hour, to Novac 2. NVForever: `fnv_game::Game::travel_speed`, `travel_hours`. The hours
pass for the player's effects and needs (`fnv_game::Game::pass_hours`) and, a whole
hour at a time, for the people (`wait::HourPassed`, as after a wait) [design].

**The measurements** [observed: the original game with its own data, 2026-12-30, capture jobs
r1 to r43 and t10673d: one trip each through the real map from the same save in Goodsprings,
alone, the clock read on the click on Yes and 60 frames after the arrival. The last four rows:
Tale of Two Wastelands 3.4, 2026-12-29, captures `p193c`, `p193b`, `p194a` and
`p195a_ttw_bigtown_*_trip_9505`, to Big Town (0x0032F3)]. About 0.004 of an hour of each time
is play before and after the trip, at TimeScale 30.

| To | Distance (units) | TimeScale | Hours passed | distance / 338.8 × TimeScale / 3600 |
|---|---|---|---|---|
| Goodsprings | 686 | 30 | 0.021 | 0.017 |
| Devil's Gullet | 13,642 | 30 | 0.339 | 0.336 |
| Great Khan Encampment | 22,962 | 30 | 0.569 | 0.565 |
| NCR Correctional Facility | 42,198 | 30 | 1.00 | 1.04 |
| Quarry Junction | 45,295 | 10 | 0.373 | 0.371 |
| Quarry Junction | 45,295 | 30, 35, 37 | 1.00 each | 1.11, 1.30, 1.37 |
| Primm | 57,308 | 30 | 1.00 | 1.41 |
| Primm | 57,308 | 60 | 2.01 | 2.82 |
| Vault 22 | 103,804 | 30, 35 | 2.00 each | 2.55, 2.98 |
| Vault 22 | 103,804 | 37 | 3.00 | 3.15 |
| Vault 22 | 103,804 | 150 | 12.02 | 12.77 |
| Cottonwood Cove | 157,465 | 30 | 3.00 | 3.87 |
| Nellis Array | 186,446 | 30 | 4.00 | 4.59 |
| Big Town, to the marker | 6,186 | 30 | 0.17 | 0.15 |
| Big Town, to the marker | 30,310 | 30 | 0.76 | 0.75 |
| Big Town, to the marker | 98,839 | 30 | 2.00 | 2.43 |
| Big Town, to the marker | 98,839 | 150 | 12.01 | 12.16 |

What the speed is made of: always the trip to Great Khan Encampment at TimeScale 30, the
0.004 taken off. "Then equipped" is a weapon or armour put on after the change:

| Changed | Units a second | The rule |
|---|---|---|
| nothing; the weight carried 2,193; Speed Mult 200 alone; `fMoveRunMult` 6 or `fMoveBaseSpeed` 100 alone | 338 to 339 | 338.8 |
| a 10mm pistol drawn | 308 | 308 |
| the same, `fMoveBaseSpeed` 100 | 400 | 400 |
| the same, Speed Mult 150 | 462 | 462 |
| the same, `fMoveRunMult` 6 | 462 | 462 |
| `fMoveBaseSpeed` 100, then equipped, holstered | 440 | 440 |
| `fMoveNoWeaponMult` 1.5, then equipped, holstered | 462 | 462 |
| metal armour (heavy), holstered | 288 | 288.0 |
| one leg crippled, both, holstered | 288, 254 | 288.0, 254.1 |
| a service rifle drawn, a minigun drawn | 277 | 277.2 |
| metal armour and a service rifle drawn | 231 | 231.0 (multiplied: 235.6) |

A teammate does not change it: the same trip with one took 0.565 h, as alone, also when the
teammate had Speed Mult 50; it stood beside the player on arrival [observed: jobs f1, f2, a
person made by PlaceAtMe and SetPlayerTeammate].

Over-encumbered (693 carried, god mode off) a click on the marker led to no trip [observed: job
f3; §2].

Not measured: medium armour, a perk's run speed.

**Followers** [documented: GECK wiki, "Changing cells will teleport the teammate to the
player"]: the teammates following the player come along, put beside them
(`fnv_game::Game::bring_teammates`, as through a load door).

**The people at the destination** [observed, owner, issue #1208]: they are already where
their package has them on arrival (Boone at the dinosaur, fast travelling to Novac at
5am), not walking there. The residents near the destination that the player did not see
in the last game hour are put at their package's place behind the loading screen; those
the player saw stay put (docs/spec-notes/packages.md §8).

**People far away do not walk for the hours of a trip** [observed: the same captures;
issue #9505]: three super mutants (0x0A02DB95, 0x0A0C34D4, 0x0A0C34D3), 6,900 to 8,900 units
from the arrival point and with their travel package 0x0A07E6C9 running, stood at the first
reading after the loading screen 261, 82 and 144 units from where they were before it, at
the same three places after 0.17, 0.76, 2.00 and 12.01 hours. From then on they walked, at
about 95 units a second. What moves them the short way is not known. With the player 98,839
units away and no trip, they did not move at all when GameHour was set from 8 to 18
(`p185d_ttw_bigtown_hour_set_9505`), nor over the same ten hours at TimeScale 3600
(`p185e_ttw_bigtown_time_run_9505`).

## 5. Checking it

Pip-Boy test aid steps (`NVF_PLAY_TEST_PIPBOY`): `travel=<marker FormID>` does what a
click on that marker of the World Map does; `key=use` takes the chosen answer, `key=down`
moves to No. The log says "fast travel: …" for the question, the refusal (with its
reason) and the trip ("fast travel: to … at …, N.NN hours on the clock"). Smoke
scenarios `fast-travel-*` in `tools/smoke/scenarios/`.

## 6. Open

What CELL `DATA` bit 2 does (check
285); the box's exact size and fonts (the screenshot is the only picture); the
refusals' texts; random encounters on the way (none in New Vegas that we know of).
