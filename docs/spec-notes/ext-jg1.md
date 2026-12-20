# JohnnyGuitar NVSE, batch 1 (2026-10-30, #1007)

Record getters and setters of books, factions, creatures, races, weapons' world models,
music types, containers' sounds and lighting templates, in `crates/fnv-game/src/
nvse_jg1.rs`. Sources: the GECK wiki export [documented: the page named]; the probe set
`jg1` (`tools/capture/jip_probes.py`, run in the original from the owner's save; lab
`L5.ext.jg1`) [observed]: all 68 rows match. Each setter step saves the value, sets it,
reads it and puts it back, so the run leaves the save as it found it. Setters change the record for the session,
read by the getters.

[observed] The two legacy JIP getter names below are a separate compatibility addition; their eleven-row control is not part of the original 68-row `jg1` batch.

| Function | NVForever |
|---|---|
| GetBookFlags, SetBookFlags `book [flags]` | DATA flags: 1 scroll, 2 can't be taken [documented]; one byte, `257 -> 1` and `-1 -> 255` [documented: xEdit BOOK DATA; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_book_faction_flags_bitwidth.json`, `w6d3p2_31a_books_factions_races_containers`: `bf=0,1,255\|bs=44,44,44\|ff=256,65792,4.29497e+09\|dog=40/1.00,st=0.0\|sg=-1,0,1\|rc=29/30\|csCl=1`, no DLL or source consulted]; general `.trunc() as i64 as u32` modulo-256 wrapping for fractional or other overflow inputs [hypothesis] |
| GetBookSkill, SetBookSkill `book [code]` | the skill's actor value code: the record keeps its index from Barter, the code is 32 more; -1 for none; the setter takes 32-46 or -1 (whole numbers) and ignores anything else [documented; observed: BookSkillSurvival 44; the guidebook -1, set to 33, 5 refused, -1 back] |
| GetFactionFlags, SetFactionFlags `faction [flags]` | DATA's two flag bytes as one mask, the second from bit 8 (track crime 256, allow sell 512) [documented: the page's table; observed: Lucky38Faction 256]; `SetFactionFlags` preserves `65792` and prints `4.29497e+09` for `-1` via `%g` [observed: `w6d3p2_31a_books_factions_races_containers`: `ff=256,65792,4.29497e+09`]; exact `0xFFFFFFFF` (`u32::MAX`) for `-1` (since `%g` prints 6 significant figures) and general `.trunc() as i64 as u32` wrapping for fractional or other overflow inputs [hypothesis]; caching the full 32-bit override under `DATA/flags32` alongside `DATA/flags1`/`flags2` [design] |
| GetCreatureCombatSkill `creature` | DATA's combat skill [documented; observed: the dog 40] |
| GetBaseScale (GetBasedScale) `[actor]` | a creature's BNAM, an NPC's height (NAM6, 0 reading 1), 0 for anything else [documented: "If called on an NPC, will return their base height"; observed: the dog 0.8, Doc 1, the 10mm pistol 0] |
| Sign `x` | 1, -1, or 0 for 0 [documented: 5 gives 1; observed: -2, 0, 0.5] |
| GetRaceHeadModelPath, GetRaceBodyModelPath `race part female` | the race's head (NAM0) or body (NAM1) part list, male (MNAM) or female (FNAM), the part's INDX then its MODL [documented: the parts' numbers; the layout: xEdit RACE; observed: Caucasian and CaucasianOldAged] |
| GetWeaponWorldModelPath, SetWeaponWorldModelPath `weapon [path]` | the record's MOD4, "" when it has none [observed: the Shishkebab's ShishkebabGO.NIF, "" for the 10mm pistol, the combat knife and the nail board]; `SetWeaponWorldModelPath` returns `1` on a base `WEAP` (`r10`), does not mutate non-`WEAP` (`Stimpak`), and both getter and setter accept `TempCloneForm` weapons with clone isolation (editing a clone does not alter the source weapon) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_set_weapon_world_model_unclone_and_ret.json`: `w6d3p2_23_weapon_world_model_path_and_clone` (`shLen=35,p10Len=0,bad=-1/-1\|ret=1,set=[weapons\w6d3_world.nif],emp=[sEmpty]\|clPre=35,clPost=[weapons\w6d3_clone.nif],origEq=0`) and `w6d3p5_25b_biped_icon_and_weap_clone_exact` (`sh0=[Weapons\1HandMelee\ShishkebabGO.NIF]\|sh1=[Weapons\1HandMelee\ShishkebabGO.NIF]\|cl1=[weapons\w6d3_clone2.nif]`), no DLL or source consulted]; returning `0` on non-`WEAP` forms and `1` on cloned `WEAP` forms are [hypothesis] |
| GetMusicTypePath `music` | FNAM under `Data\Music\` [documented: "Data/Music/Special/Success.mp3"; observed: "Data\Music\special\success.mp3"] |
| GetMusicTypeDB, SetMusicTypeDB `music [dB]` | ANAM, -6 when the record has none [documented: DefaultSuccess -6; observed: DefaultSuccess has no ANAM and reads -6]. The page's argument table lacks the dB its example passes; the catalogue takes it from the generator's `PARAM_FIXES` |
| GetContainerSound, SetContainerSound `container which [sound]` | 0 open (SNAM), 1 close (QNAM), 2 looping (RNAM) [documented: the numbers; the subrecords: xEdit CONT]; the setter takes a sound form only [documented: "Sets a Sound form"], and setting no form leaves the sound as it was [observed: the dresser's open sound set to its close sound, none, and back] |
| GetContainerOpenSound `[container]` (legacy JIP name) | Opening sound (SNAM); optional explicit container takes precedence over the receiver, including explicit null [observed: separate eleven-row control below] |
| GetContainerCloseSound `[container]` (legacy JIP name) | Closing sound (QNAM), through the same container sound reader and session overrides [observed: separate eleven-row control below] |
| GetLightingTemplateTraitNumeric, SetLightingTemplateTraitNumeric `template trait [value]` | traits 1-16: ambient, directional and fog colour RGB, fog near and far, directional XY and Z, directional fade, fog clip distance, fog power (LGTM DATA) [documented: the page's table; observed: HiddenValleyInterior]; 0 for another trait; trait `1` (ambient R) truncates and wraps modulo `256` (`300 -> 44.0`, `25.5 -> 25.0`, `-10 -> 246.0`), matching `SetInteriorLightingTraitNumeric` [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JohnnyGuitarNVSE 528, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d3_set_lighting_template_rgb_wrap.json`, `w6d3p2_27_lighting_template_and_interior_lighting_wrap`: `lt(0=0,17=0,300=44.0,fr=25.0,neg=246.0)\|ic(16=0,neg=246.0,300=44.0)\|ltc=1->0`, no DLL or source consulted]; sibling RGB colour channels (traits `2..=9`, sharing the LGTM `DATA` `u8` RGB schema) apply the same modulo-`256` wrap [hypothesis] |

## Legacy JIP container getters

[observed] Owned public-interface control `native_prep_container_46`, 2026-11-12,
xNVSE 6.4.9/JIP 57.30/JohnnyGuitar 528: an authored CONT with distinct opening and
closing SOUN links returns the corresponding form through GetContainerOpenSound and
GetContainerCloseSound. A placed reference with no explicit argument uses its base.
An explicit container overrides that receiver; explicit null or a wrong-kind form
returns no sound even with a valid receiver. A missing sound, an omitted form without
a receiver and explicit null without a receiver return no sound. Updating the opening
sound with SetContainerSound is visible to the legacy getter. All eleven rows
completed; the native process subsequently faulted during automatic shutdown. This
is behavior evidence, not native client stability acceptance.

[documented] [Container](https://geckwiki.com/index.php?title=Container), the existing
GetContainerSound/SetContainerSound entry above, and the CONT schema describe the
SNAM/QNAM sound slots. [observed] The source-call implementation reuses that reader
and its session overrides; it adds no native bytecode adapter or mod overlays.

[observed] Owned public-command reflection, native API repair jobs 19/19b, 2026-11-12:
both getters have an optional form argument and form result; their reflected opcodes
are 0x2305 and 0x2307. These values are provenance, not installed engine bytecode opcodes.

[observed] In the [maintainer's PR2300 review](https://github.com/LootJunkieAzza/NVForever/pull/2300#issuecomment-6848311718), LootJunkieAzza reports
independent `nvse.log` confirmation of GetContainerOpenSound 0x2305 and
GetContainerCloseSound 0x2307 from two mod-list installs. He identifies them in JIP LN's
block beginning at GetLNVersion 0x2200 and reports one calling unit for each getter in
a 211-plugin mod list. These are his installation observations, separate from the owned
eleven-row control above. He also identifies neighboring native registrations
SetContainerOpenSound 0x2306 and SetContainerCloseSound 0x2308; those setters are outside
the getter-only change and no setter behavior is inferred from registration alone.

## Clamp inverted-bounds ordering

- `Clamp x lo hi` tests `x < lo` first (returning `lo`), then `x > hi` (returning `hi`), so with inverted bounds `lo=10, hi=2`, `Clamp 5 10 2 = 10.0`, `Clamp 1 10 2 = 10.0`, and `Clamp 20 10 2 = 2.0` [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528, 10 official base masters, read-only `PrintToConsole` probe `w6d11_43_min_max_clamp_lerp_and_inverted_bounds` (`tools/capture/nvse/catalogs/wave6d11_lists_arrays_strings_aux_math.json`): `cl(in=5.0,lo=0.0,hi=10.0,eq=3.0,inv=10.0/10.0/2.0)`; no DLL or source consulted].

## Wave 6D-9 Live Observation (2026-11-25)

- **Container respawns, sounds, base items & `Drop` / `DropAlt`** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `JohnnyGuitarNVSE 528`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`; no DLL, PDB, or third-party source consulted, probe `w6d9_34_container_respawns_sounds_baseitems_and_drop`: `PROBE|w6d9_34_container_respawns_sounds_baseitems_and_drop|rsp(1,0->1)|snd(leg=1,set=1,bad=1,rst=1)|base(0->3->0)|drop(g=1,s=2,drpN=-1)`]: confirms `Get/SetContainerRespawns` (`rsp(1,0->1)`), `Get/SetContainerSound` & legacy `OpenSound` reject non-`SOUN` forms (`bad=1`), `BaseAddItem`/`BaseRemoveItem`/`BaseGetItemCount` round-trip `0 -> 3 -> 0`, and `Drop` drops 1 weapon from inventory (`g=1`).
