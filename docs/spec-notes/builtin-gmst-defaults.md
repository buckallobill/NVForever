# Built-in engine-default GMSTs

Some engine game settings (GMSTs) are not authored as `GMST` records in `FalloutNV.esm`
or the base add-ons, yet mods and console commands read or mutate them at run time via
`SetGameSetting` (`setgs`), `con_SetGameSetting`, `SetNumericGameSetting`,
`ModNumericGameSetting`, `GetNumericGameSetting`, and `GetGameSetting`.

## 1. Resolution precedence and prefix decoding

- **Lookup and mutation precedence** `[design]`:
  1. Live session overrides (`fnv_sim::World::setting_changes`), written by console and
     script setters for the current run only (not written to `Snapshot`; carried across
     in-run loads via `take_session`/`put_session`).
  2. Load-order `GMST` records and modular INI overrides (`fnv_sim::FormStore::settings`):
     an ESM/ESP record (or an explicit `FormStore::apply_setting_override` on a known
     built-in default) always takes precedence over a built-in default.
  3. Seeded built-in engine defaults (`fnv_sim::settings::BUILTIN_DEFAULTS` and
     `fnv_sim::settings::builtin_default`), looked up ASCII case-insensitively.
  4. Unknown names are rejected (`SimError::MissingSetting`, `No game setting <name>`, or
     `0` from `SetNumericGameSetting`), so unknown keys are never inserted into
     `FormStore::settings`.
- **Case-insensitive GMST prefix decoding** `[hypothesis]`:
  `fnv_sim::settings::Setting::from_bytes` inspects the Editor ID's first ASCII byte
  case-insensitively (`f`/`F` -> `Float`, `i`/`I` -> `Int`, `s`/`S` -> `Str`), so a plugin
  `GMST` record spelled with an uppercase prefix such as `FCharacterDefaultTurningSpeed`
  decodes as `Setting::Float` rather than `Setting::Raw`.

## 2. Seeded settings

Each seeded default below is absent as a `GMST` record in `FalloutNV.esm` and is
documented with its default value on the GECK wiki
(`https://geckwiki.com/index.php?title=FCombatEnvironmentBloodChance` and
`https://geckwiki.com/index.php?title=Complete_List_of_GameSettings`), or uses
NVForever's `[design]` default where noted. Settings already
shipped in `FalloutNV.esm` (such as `fKnockbackForceMax`) are not seeded here.

| Editor ID | Type | Default | Provenance | Live engine consumer |
|---|---|---|---|---|
| `fCombatEnvironmentBloodChance` | `Float` | `0.75` | `[documented: https://geckwiki.com/index.php?title=FCombatEnvironmentBloodChance, "Default = 0.7500"; docs/spec-notes/impact-decals.md §4a]` | `engine/nvf-play/src/combat.rs` (`World::setting_f32`, fallback already `WORLD_BLOOD_CHANCE = 0.75`) |
| `iDismemberBloodDecalCount` | `Int` | `10` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "iDismemberBloodDecalCount, 10.000000"]` | None yet (script/console store parity) |
| `fGunWobbleChaseDriftTime` | `Float` | `0.75` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fGunWobbleChaseDriftTime, 0.750000"]` | None yet (script/console store parity) |
| `fIronSightsFOVTimeChange` | `Float` | `0.25` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fIronSightsFOVTimeChange, 0.250000"]` | None yet (script/console store parity) |
| `FCharacterDefaultTurningSpeed` | `Float` | `90.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fCharacterDefaultTurningSpeed, 90.000000"; setting name also on https://geckwiki.com/index.php?title=Settings, docs/spec-notes/actors.md §8.9]` | None yet (`actors.md §8.9` keeps `WALK_TURN_RATE`) |
| `iAntiCheatDuration` | `Int` | `60` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "iAntiCheatDuration, 60.000000"]` | None yet (script/console store parity) |
| `fSeenDataUpdateRadius` | `Float` | `1024.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fSeenDataUpdateRadius, 1024.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionJam5` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionJam5, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionJam6` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionJam6, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionJam7` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionJam7, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionJam8` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionJam8, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionJam9` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionJam9, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionJam10` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionJam10, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam1` | `Float` | `1.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam1, 1.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam2` | `Float` | `0.75` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam2, 0.750000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam3` | `Float` | `0.5` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam3, 0.500000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam4` | `Float` | `0.25` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam4, 0.250000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam5` | `Float` | `0.1` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam5, 0.100000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam6` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam6, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam7` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam7, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam8` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam8, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam9` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam9, 0.000000"]` | None yet (script/console store parity) |
| `fWeaponConditionReloadJam10` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fWeaponConditionReloadJam10, 0.000000"]` | None yet (script/console store parity) |
| `iActivatePickLength` | `Int` | `150` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "iActivatePickLength, 150.000000"]` | Matches existing `fnv-ai`/`coop` activation-range default (`150`) |
| `fCombatSearchSightRadius` | `Float` | `1536.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fCombatSearchSightRadius, 1536.000000"]` | None yet (script/console store parity) |
| `fDetectionSneakLightMod` | `Float` | `0.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fDetectionSneakLightMod, 0.000000"]` | `crates/fnv-game/src/detection.rs` (`Settings::default().light_mod`, already `0.0`) |
| `fSneakAlertMod` | `Float` | `0.2` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fSneakAlertMod, 0.200000"]` | `crates/fnv-game/src/detection.rs` (`Settings::default().alert_mod`, already `0.2`) |
| `fSneakLightMoveMult` | `Float` | `0.01` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fSneakLightMoveMult, 0.010000"]` | `crates/fnv-game/src/detection.rs` (`Settings::default().light_move_mult`, already `0.01`) |
| `fSneakLightRunMult` | `Float` | `0.2` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fSneakLightRunMult, 0.200000"]` | `crates/fnv-game/src/detection.rs` (`Settings::default().light_run_mult`, already `0.2`) |
| `fSneakLostMin` | `Float` | `-20.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fSneakLostMin, -20.000000"]` | None yet (script/console store parity) |
| `fSneakSleepBonus` | `Float` | `-0.2` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fSneakSleepBonus, -0.200000"]` | `crates/fnv-game/src/detection.rs` (`Settings::default().sleep_bonus`, already `-0.2`) |
| `fSneakSoundsMult` | `Float` | `1.6` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fSneakSoundsMult, 1.600000"]` | `crates/fnv-game/src/detection.rs` (`Settings::default().sounds_mult`, already `1.6`) |
| `iSoundLevelLoud` | `Int` | `100` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "iSoundLevelLoud, 100.000000"]` | `crates/fnv-game/src/detection.rs` (`Settings::default().sound_loud`, already `100`) |
| `iSoundLevelNormal` | `Int` | `50` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "iSoundLevelNormal, 50.000000"]` | `crates/fnv-game/src/detection.rs` (`Settings::default().sound_normal`, already `50`) |
| `fPlayerPipBoyLightTimer` | `Float` | `1.0` | `[design: matches nvf_play::flashlight::HOLD_SECONDS (1.0s); not seeded at 0.8 from the bulk GECK wiki GMST list so unmodded vanilla hold is unchanged]` | `engine/nvf-play/src/flashlight.rs` (`menu_key` hold threshold via `World::setting_f32`) |
| `iHackingMinWords` | `Int` | `5` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "iHackingMinWords, 5.000000"]` | None yet (script/console store parity) |
| `iHackingMaxWords` | `Int` | `20` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "iHackingMaxWords, 20.000000"]` | None yet (script/console store parity) |
| `sHelp` | `Str` | `"Help"` | `[observed: on-screen text in running FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero GetStringSetting/memory reads]` (Pause menu button label); EditorID mapping `[hypothesis]` | Script/console store parity (e.g., *Modern Help Menu* v1.0.6, Nexus Mods #94135) |
| `sTargetTypeTalk` | `Str` | `"Talk"` | `[observed: on-screen text in running FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero GetStringSetting/memory reads]` (crosshair prompt action word on NPC); EditorID mapping `[hypothesis]` | `engine/nvf-play/src/reticle.rs` (`World::setting_value("sTargetTypeTalk")`, fallback already `"Talk"`; e.g., *Quick Trade ESPless* v2.6, Nexus Mods #83128) |
| `sTargetTypeOpen` | `Str` | `"Open"` | `[observed: on-screen text in running FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero GetStringSetting/memory reads]` (crosshair prompt action word on door); EditorID mapping `[hypothesis]` | None yet (script/console store parity) |
| `sTargetTypeActivate` | `Str` | `"Activate"` | `[observed: on-screen text in running FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero GetStringSetting/memory reads]` (crosshair prompt action word on world object); EditorID mapping `[hypothesis]` | None yet (script/console store parity) |
| `sSneakHidden` | `Str` | `"[HIDDEN]"` | `[observed: on-screen text in running FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero GetStringSetting/memory reads]` (crouch HUD indicator); EditorID mapping `[hypothesis]` | None yet (script/console store parity) |
| `sSneakDetected` | `Str` | `"[DETECTED]"` | `[observed: on-screen text in running FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero GetStringSetting/memory reads]` (crouch HUD indicator when seen); EditorID mapping `[hypothesis]` | None yet (script/console store parity) |
| `fSneakDistanceAttenuationExponent` | `Float` | `2.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`attenuation_exponent`) |
| `fDetectionNightEyeBonus` | `Float` | `3.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`night_eye_bonus`) |
| `fSneakPerceptionSkillMin` | `Float` | `10.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`perception_skill_min`) |
| `fSneakPerceptionSkillMax` | `Float` | `90.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`perception_skill_max`) |
| `fSneakCombatMod` | `Float` | `-0.4` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`combat_mod`) |
| `iSneakLevelBonus` | `Int` | `5` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`level_bonus`) |
| `iSneakStartBonus` | `Int` | `50` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`start_bonus`) |
| `iSneakStartBonusLevelPenatly` | `Int` | `10` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`start_bonus_level_penalty`) |
| `iMediumArmorStealthPenalty` | `Int` | `10` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`medium_armor_penalty`) |
| `iHeavyArmorStealthPenalty` | `Int` | `20` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`heavy_armor_penalty`) |
| `fSneakNoticedMin` | `Float` | `-20.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `detection.rs` (`noticed_min`) |
| `fCombatDetectionLostTime` | `Float` | `15.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `awareness.rs` (`lost`) |
| `fCombatTargetLostRemoveTime` | `Float` | `30.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `awareness.rs` (`forget_target`) |
| `fCombatSearchTargetHiddenRemoveTime` | `Float` | `10.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `awareness.rs` (`search_hidden_remove`) |
| `fCombatSearchTargetHiddenMaxTime` | `Float` | `20.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | `awareness.rs` (`search_hidden_max`) |
| `fDetectionEventExpireTime` | `Float` | `10.0` | [observed: issue #7030 probe w7_s1_01_gmst_defaults ORIG line, GetNumericGameSetting in the running game at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, reporter jojokengly, 2026-12-13; the same numbers are the Rust fallbacks in detection.rs / awareness.rs; the probe is not committed, so not re-runnable here [hypothesis]] | None yet (script/console store parity; awareness.rs notes it is not read) |
| `fHostileActorExteriorDistance` | `Float` | `3000.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fHostileActorExteriorDistance, 3000.000000"; observed: probe w6d10_45 below, hosE=3000]` | `fnv_game::rest::hostile_distance` (Wait / Sleep, fast travel, `GetPCCanFastTravel`, `IsHostilesNearby`; #8957) |
| `fHostileActorInteriorDistance` | `Float` | `2000.0` | `[documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings, "fHostileActorInteriorDistance, 2000.000000"; observed: probe w6d10_45 below, hosI=2000]` | `fnv_game::rest::hostile_distance` (as above) |
| `iKarmaMin` | `Int` | `-1000` | `[observed: 2026-11-25, Fallout: New Vegas 1.4.0.525, GetNumericGameSetting in the running game at GSDocMitchellHouse, probe w6d8p3_31b_karma_gmsts_and_npc_karma, min=-1000 max=1000; absent from FalloutNV.esm, crime-karma.md §2, §4]` | `crates/fnv-game/src/crime.rs` (`Game::change_karma`, #9148) |
| `iKarmaMax` | `Int` | `1000` | `[observed: 2026-11-25, Fallout: New Vegas 1.4.0.525, GetNumericGameSetting in the running game at GSDocMitchellHouse, probe w6d8p3_31b_karma_gmsts_and_npc_karma, min=-1000 max=1000; absent from FalloutNV.esm, crime-karma.md §2, §4]` | `crates/fnv-game/src/crime.rs` (as above) |
| `fDamageWeaponMult` | `Float` | `1.0` | `[documented: GECK wiki Weapon Damage Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `1.0`) |
| `fDamageArmConditionBase` | `Float` | `0.2` | `[documented: GECK wiki Weapon Damage Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `0.2`) |
| `fDamageArmConditionMult` | `Float` | `0.8` | `[documented: GECK wiki Weapon Damage Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `0.8`) |
| `fCombatDamageBonusMeleeSneakingMult` | `Float` | `5.0` | `[documented: GECK wiki Weapon Damage Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `5.0`) |
| `fAVDCritLuckMult` | `Float` | `1.0` | `[documented: GECK wiki Critical Hit Chance Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `1.0`) |
| `fCombatDistance` | `Float` | `107.0` | `[observed fit: docs/spec-notes/combat-rules.md §10, Reach; no documented default, the original's value is not known]` | `fnv_combat::tuning::Rules` (already `107.0`) |
| `fVATSMeleeReachMult` | `Float` | `2.0` | `[documented: GECK wiki VATS Settings; page not reopened]` | `fnv_combat::tuning::Rules` (already `2.0`) |
| `fVATSMeleeMaxDistance` | `Float` | `300.0` | `[documented: GECK wiki VATS Settings; page not reopened]` | `fnv_combat::tuning::Rules` (already `300.0`) |
| `fUnaimedSpreadPenalty` | `Float` | `0.2` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.2`) |
| `fWalkingSpreadPenalty` | `Float` | `0.1` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.1`) |
| `fRunningSpreadPenalty` | `Float` | `0.2` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.2`) |
| `fStandingSpreadPenalty` | `Float` | `0.1` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.1`) |
| `fCrippledArm1HSpreadPenalty` | `Float` | `0.2` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.2`) |
| `fCrippledArm2HSpreadPenalty` | `Float` | `0.4` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.4`) |
| `fCrippledArms1HSpreadPenalty` | `Float` | `0.4` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.4`) |
| `fCrippledArms2HSpreadPenalty` | `Float` | `0.6` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.6`) |
| `fWobbleToSkillConversion` | `Float` | `0.5` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.5`) |
| `fMinGunSpreadValue` | `Float` | `0.01` | `[documented: GECK wiki Gun Spread Formula (New Vegas); page not reopened]` | `fnv_combat::tuning::Rules` (already `0.01`) |
| `fKnockdownDamageMult` | `Float` | `0.3` | `[documented: GECK wiki Explosion Knockdown Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `0.3`) |
| `fKnockdownDamageBase` | `Float` | `0.0` | `[documented: GECK wiki Explosion Knockdown Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `0.0`) |
| `fKnockdownAgilMult` | `Float` | `1.0` | `[documented: GECK wiki Explosion Knockdown Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `1.0`) |
| `fKnockdownAgilBase` | `Float` | `0.0` | `[documented: GECK wiki Explosion Knockdown Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `0.0`) |
| `fKnockdownChance` | `Float` | `0.25` | `[documented: GECK wiki Explosion Knockdown Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `0.25`) |
| `fKnockdownBaseHealthThreshold` | `Float` | `75.0` | `[documented: GECK wiki Explosion Knockdown Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `75.0`) |
| `fKnockbackDamageMult` | `Float` | `10.0` | `[documented: GECK wiki Melee Knockback Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `10.0`) |
| `fKnockbackDamageBase` | `Float` | `50.0` | `[documented: GECK wiki Melee Knockback Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `50.0`) |
| `fKnockbackAgilMult` | `Float` | `-0.008` | `[documented: GECK wiki Melee Knockback Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `-0.008`) |
| `fKnockbackAgilBase` | `Float` | `1.0` | `[documented: GECK wiki Melee Knockback Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `1.0`) |
| `fKnockbackTime` | `Float` | `1.0` | `[documented: GECK wiki Melee Knockback Formula; page not reopened]` | `fnv_combat::tuning::Rules` (already `1.0`) |
| `fGunShellLifetime` | `Float` | `5.0` | `[documented: GECK wiki Gun Shell Settings; page not reopened]` | `fnv_combat::tuning::Rules` (already `5.0`) |
| `fVATSMaxChance` | `Float` | `95.0` | `[documented: GECK wiki VATS Settings; page not reopened]` | `fnv_combat::tuning::Rules` (already `95.0`) |
| `fVATSHitChanceMult` | `Float` | `1.0` | `[documented: GECK wiki VATS Settings; page not reopened]` | `fnv_combat::tuning::Rules` (already `1.0`) |
| `fVATSSkillFactor` | `Float` | `1.0` | `[documented: GECK wiki VATS Settings; page not reopened]` | `fnv_combat::tuning::Rules` (already `1.0`) |
| `iVATSConcentratedFireBonus` | `Int` | `5` | `[documented: GECK wiki VATS Settings; page not reopened]` | `fnv_combat::tuning::Rules` (already `5`) |
| `fVATSMaxEngageDistance` | `Float` | `5000.0` | `[observed 2026-11-08: docs/spec-notes/ext-showoff.md, the GetVATSMaxEngageDistance row]` | `fnv_combat::tuning::Rules` (already `5000.0`) |

Presence in `FalloutNV.esm` was checked via `docs/spec-notes/combat-rules.md` §17
(`[observed, fnvtool esm decode]` for `fWeaponConditionJam1`–`4`) and
`[observed: 2026-12-07, fnvtool esm inventory FalloutNV.esm]`, confirming 4
`fWeaponConditionJam1`..`4` `GMST` records and 0 `fWeaponConditionJam5`..`10` or
`fWeaponConditionReloadJam1`..`10` `GMST` records in `FalloutNV.esm`. The 16 seeded
weapon-jam defaults above were not live-probed in the running original game (`[hypothesis]`
that the runtime matches the GECK wiki table).

Absence of the 11 activation/search/stealth/sound settings from `FalloutNV.esm` was
verified via `[observed: 2026-12-07, fnvtool esm inventory FalloutNV.esm]`, confirming all
11 settings above are absent from `FalloutNV.esm` while the 11 other `fSneak*` `GMST`
records are present. The 11 seeded activation/search/stealth/sound defaults above were not
live-probed in the running original game (`[hypothesis]` that the runtime matches the GECK
wiki table).

Absence from `FalloutNV.esm` was verified via
`[observed: 2026-12-07, fnvtool esm inventory FalloutNV.esm]`, confirming 0
`iHackingMinWords` and 0 `iHackingMaxWords` `GMST` records in `FalloutNV.esm`. The 2
seeded hacking word-count defaults above were not live-probed in the running original game
(`[hypothesis]` that the runtime matches the GECK wiki table).

Absence of the 16 stealth, detection and combat-search defaults of #7030 from
`FalloutNV.esm` is `[hypothesis: reported in #7030]`; I could not run
`fnvtool esm inventory FalloutNV.esm` here to confirm it (no game data on this build
host). The 16 values were read from the running original via the issue's probe
(`GetNumericGameSetting` at GSDocMitchellHouse), not from `FalloutNV.exe` or a memory
dump.

## 3. Vanilla impact

- `fPlayerPipBoyLightTimer` (`1.0`) is read by `engine/nvf-play/src/flashlight.rs`
  (`menu_key` hold threshold via `World::setting_f32`): unmodded vanilla Pip-Boy light hold
  duration stays at the owner's `1.0`s (`nvf_play::flashlight::HOLD_SECONDS`), while any
  plugin, script, or modular INI overriding `fPlayerPipBoyLightTimer` takes effect.
- `fCombatEnvironmentBloodChance` already defaulted to `0.75` (`WORLD_BLOOD_CHANCE`) when
  absent from the load order.
- The 8 stealth and weapon-sound defaults (`fDetectionSneakLightMod`, `fSneakAlertMod`,
  `fSneakLightMoveMult`, `fSneakLightRunMult`, `fSneakSleepBonus`, `fSneakSoundsMult`,
  `iSoundLevelLoud`, `iSoundLevelNormal`) match `crates/fnv-game/src/detection.rs::Settings::default()`,
  and `iActivatePickLength = 150` matches existing `fnv-ai`/`coop` defaults.
- The 16 stealth, detection and combat-search defaults of #7030 (`fSneakDistanceAttenuationExponent`,
  `fDetectionNightEyeBonus`, `fSneakPerceptionSkillMin`/`Max`, `fSneakCombatMod`, `iSneakLevelBonus`,
  `iSneakStartBonus`, `iSneakStartBonusLevelPenatly`, `iMediumArmorStealthPenalty`,
  `iHeavyArmorStealthPenalty`, `fSneakNoticedMin`, `fCombatDetectionLostTime`,
  `fCombatTargetLostRemoveTime`, `fCombatSearchTargetHiddenRemoveTime`/`MaxTime`,
  `fDetectionEventExpireTime`) match the same numbers `crates/fnv-game/src/detection.rs` and
  `awareness.rs` already fall back to, so the engine's detection behaviour is unchanged and only
  the setting store now agrees with it.
- `sTargetTypeTalk` (`"Talk"`) matches NVForever's existing `Action::Talk` prompt label in
  `engine/nvf-play/src/reticle.rs`, so unmodded vanilla Talk prompts are unchanged while
  plugin `GMST` records and runtime `SetStringSetting` overrides continue to win. The other
  five seeded on-screen string defaults (`sHelp`, `sTargetTypeOpen`, `sTargetTypeActivate`,
  `sSneakHidden`, `sSneakDetected`) have no live gameplay/HUD consumer reading them yet.
- The remaining seeded settings in §2 (including `fWeaponConditionJam5`..`10`,
  `fWeaponConditionReloadJam1`..`10`, `fCombatSearchSightRadius`, `fSneakLostMin`,
  `iHackingMinWords`, `iHackingMaxWords`, and the earlier store-parity settings) have no
  live gameplay/HUD consumer reading them yet, and
  unmodded `FormStore::settings` continues to hold only loaded plugin `GMST` records until
  a modular INI explicitly overrides a known built-in default via `apply_setting_override`.
- Unknown setting names continue to fail cleanly (`No game setting <name>` / `0`).

## 4. Combat's settings at run time (#9717)

- Combat keeps its own copy of the settings it reads (`CombatForms::settings`, the numbers
  in `fnv_combat::tuning::Rules`). `engine/nvf-play/src/combat/live_settings.rs` brings that
  copy in step with `World::setting_value` whenever `World::settings_generation` changed, and
  once at the start, so a script's change and a modular INI override reach the next hit,
  spread, knockdown, VATS chance, mine fuse, dismemberment and grenade bounce `[design]`.
  What no setting covers (the tweaks, JIP's setters) stays as it was written.
- With `FalloutNV.esm` and its add-ons loaded, 35 of the 71 settings `Rules` reads refused a
  `SetNumericGameSetting` in NVForever, as no record and no seeded default had them
  `[observed: 2026-12-22, each name set from the console]`. They are seeded in §2 at the
  values `Rules` already used, so nothing changes until a mod sets one.
- None of the 35 is a GMST record of the ten official masters `[observed: 2026-12-23, fnvtool
  esm inventory of each]`. The wiki pages their rows name are the ones NVForever's notes and
  the comments in `tuning.rs` already gave for these values (the owner's export of
  2026-10-09); they were not opened again for this change.
- `fnv_combat::tuning`'s tests fail when a setting is added to `Rules` that is neither a
  master's nor seeded.

## Wave 6D-9 Live Economy & Lockpick GMST Baseline (2026-11-25)

- **Vanilla barter, repair, lockpick & luck GMSTs and `SetNumericGameSetting` round-trip** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`; no DLL, PDB, or third-party source consulted, probe `w6d9_45_barter_repair_lock_speech_gmsts_and_mod_roundtrip`: `PROBE|w6d9_45_barter_repair_lock_speech_gmsts_and_mod_roundtrip|barter(1.55,-0.45,0.45,0.45)|rep(-1.00,4.00,10.00)|lock(0,25,50,75,100)|luck=0.50|rt(1.75->1.55)`]: confirms exact vanilla runtime values `fBarterBuyBase=1.55`, `fBarterBuyMult=-0.45`, `fBarterSellBase=0.45`, `fBarterSellMult=0.45`, `fRepairCostMult=-1.00`, `fRepairSkillBase=4.00`, `fRepairSkillMax=10.00`, `iLockLevelMaxVeryEasy..VeryHard=(0,25,50,75,100)`, `fAVDSkillLuckBonusMult=0.50`, and clean `SetNumericGameSetting` round-trip (`1.75->1.55`).

## Wave 6D-10 Live Clean-Room World, Time, Travel & Lighting GMST Baselines

- Verified live vanilla defaults and `SetNumericGameSetting` round-trip in `GSDocMitchellHouse`: ESM-defined `fSneakLightMult` (`1.40 -> 2.25`), `fSunMinimumGlareScale` (`0.25`), `fSunXExtreme` (`800`), `fExplosionWaterRadiusRatio` (`0.10`), `iXPRewardDiscoverMapMarker` (`10`), and executable-defined `fHostileActorInteriorDistance` (`2000`), `fHostileActorExteriorDistance` (`3000`), `iHoursToRespawnCell` (`72`), `iHoursToRespawnCellCleared` (`-1`), `fFastTravelSpeedMult` (`-1.00`) [observed: Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only console probe `w6d10_45_world_time_travel_lighting_gmsts_and_roundtrip` (`tools/capture/nvse/catalogs/wave6d10_world_weather_water_map.json`): `PROBE|w6d10_45_world_time_travel_lighting_gmsts_and_roundtrip|esm(snk=1.40->2.25,sunG=0.25,sunX=800,expW=0.10,xpM=10)|exe(hosI=2000,hosE=3000,rsp=72,rspC=-1,ftSp=-1.00)`; zero DLL, PDB, or third-party source consulted].

## The other systems' settings at run time (#9723)

- Every system outside combat reads a game setting through `World::setting_f32` or
  `World::setting_value`, so a script's change reaches its next use: barter, repair, karma and
  crime, pickpocketing, falls, the compass, combat music, sneak speed, the Pip-Boy, NPC
  sandboxing and conversations, aim assist, screen blood, the scope and depth of field
  `[design]`. What is kept between reads is read again when `World::settings_generation`
  changed. `FormStore::setting_f32` is the load order's value and misses the change;
  `fnv_game`'s `settings_change_tests` fail where game code reads it.
- With `FalloutNV.esm` and its add-ons loaded, the settings below refused a
  `SetNumericGameSetting` `[observed: 2026-12-22, each name set from the console]`. They are
  seeded at the value the reader already fell back to, so nothing changes until a mod sets one.
  None is a GMST record of the ten official masters `[observed: 2026-12-23, fnvtool esm
  inventory of each]`. The wiki pages are the ones the notes named already gave for these
  values; they were not opened again for this change.
- `fAISocialRadiusToTriggerConversation` used to follow the indoor setting; it is now its own,
  with the same 1000 `[hypothesis: the original's default]`.
- `iKarmaMin` and `iKarmaMax` are not seeded here: they are #9148's.

| Setting | Kind | Default | Source | Note | Read by |
|---|---|---|---|---|---|
| `fMoveNoWeaponMult` | `Float` | `1.1` | `[documented: GECK wiki Movement Settings; page not reopened]` | docs/spec-notes/actors.md §8.10 | `fnv_ai::carry` |
| `fPathingLargeActorRadius` | `Float` | `80.0` | `[hypothesis: #5547 cites the GECK wiki; not checked]` | docs/design/navmesh.md | `fnv_ai::carry` |
| `fAISocialRadiusToTriggerConversation` | `Float` | `1000.0` | `[hypothesis: the indoor setting's value]` | docs/spec-notes/dialogue.md | `fnv_ai::social` |
| `fJumpFallHeightMult` | `Float` | `0.0252` | `[observed fit; the original's value is not known]` | docs/spec-notes/physics.md §6.10 | `nvf_play::falls` |
| `fItemConditionValueExp` | `Float` | `1.5` | `[documented: GECK wiki Item Condition And Value; page not reopened]` | docs/spec-notes/barter-menu.md | `nvf_play::menu::barter` |
| `fRepairMax` | `Float` | `2.0` | `[documented: GECK wiki Item Repair Formula; page not reopened]` | docs/spec-notes/repair.md | `fnv_game::repair` |
| `fRepairMin` | `Float` | `0.5` | `[documented: GECK wiki Item Repair Formula; page not reopened]` | docs/spec-notes/repair.md | `fnv_game::repair` |
| `fRepairScavengeMult` | `Float` | `0.05` | `[documented: GECK wiki Item Repair Formula; page not reopened]` | docs/spec-notes/repair.md | `fnv_game::repair` |
| `fPickPocketTargetSkillBase` | `Float` | `0.0` | `[documented: GECK wiki Pickpocket; page not reopened]` | docs/spec-notes/pickpocket.md | `fnv_game::pickpocket` |
| `fPickPocketAmountBase` | `Float` | `0.0` | `[documented: GECK wiki Pickpocket; page not reopened]` | docs/spec-notes/pickpocket.md | `fnv_game::pickpocket` |
| `fPickPocketMinChance` | `Float` | `5.0` | `[documented: GECK wiki Pickpocket; page not reopened]` | docs/spec-notes/pickpocket.md | `fnv_game::pickpocket` |
| `fAITrespassWarningTimer` | `Float` | `5.0` | `[documented: GECK wiki Guard Package; page not reopened]` | docs/spec-notes/crime-karma.md | `fnv_game::crime` |
| `fKarmaModKillingVeryEvilActor` | `Float` | `2.0` | `[observed 2026-11-25: GetNumericGameSetting in the running game, w6d8p4_31c_karma_gmsts_and_extra_kills]` | docs/spec-notes/crime-karma.md | `fnv_game::crime` |
| `iCoolDownTimerSetting` | `Int` | `3` | `[documented: GECK wiki Category:Crime; Complete List of GameSettings; page not reopened]` | docs/spec-notes/crime-karma.md | `fnv_game::crime` |
| `iMapMarkerRevealDistance` | `Int` | `1000` | `[documented: GECK wiki Complete List of GameSettings; page not reopened]` | docs/spec-notes/hud.md | `nvf_play::pipboy::data` |
| `fSandboxSleepStartMin` | `Float` | `19.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxSleepStartMax` | `Float` | `1.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxSleepDurationMin` | `Float` | `6.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxSleepDurationMax` | `Float` | `10.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxBreakfastMin` | `Float` | `6.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxBreakfastMax` | `Float` | `9.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxLunchMin` | `Float` | `11.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxLunchMax` | `Float` | `14.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxDinnerMin` | `Float` | `17.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxDinnerMax` | `Float` | `20.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxMealDurationMin` | `Float` | `0.5` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
| `fSandboxMealDurationMax` | `Float` | `2.0` | `[documented: GECK wiki Sandbox Package; page not reopened]` | docs/design/actor-behaviour.md | `fnv_ai::sandbox` |
