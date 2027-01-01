# Reviewing frequently used extender commands

The [registry](../../crates/fnv-game/data/extender_registry.tsv) holds the current
[status and limitations](../design/extender-compat.md#implementation-status)
for each spelling. This note records how to prioritize the next review and where
to find behavior tests for each pass.

## Choosing commands

Join the [October 2026 scan](modlist-function-counts.json) to the registry by
lowercased command name. Keep only `unreviewed` rows. Rank by descending
`plugins`, then descending `calls`, then name. Also check the busiest commands
by `calls` alone. For example, six plugin entries account for 4,949 uses of
`LeveledListAddForm`. Review aliases from the script schema alongside each
command without counting its uses again.

The scan counts references in script source. A plugin in Talon and VNV contributes
to both totals. Frequency gives no measure of execution time or whether a
particular mod works. The scan's historical `built` flag plays no part in review.

The first pass took every unreviewed command used by at least 16 plugin entries
and the 15 with the most source references. Their union covered 36 commands plus
six aliases and 37,564 of the 59,789 then-unreviewed references.

## Behavior checks for the first pass

Run `cargo test --release --locked -p fnv-game -p fnv-script`. The following
test names and files locate the relevant checks. The tests cover specific
behaviors and leave some compatibility questions open.

| Commands | Evidence |
| --- | --- |
| GetGameLoaded, GetGameRestarted, IsModLoaded, GetModIndex | [synthetic.rs](../../crates/fnv-game/tests/synthetic.rs) checks two scripts across a session transfer and present and missing plugin filenames. |
| Call, let, eval, While, Loop, Continue, Break | `call_runs_a_function_script_with_its_parameters` exercises recursion. [compile.rs](../../crates/fnv-script/tests/compile.rs) tests extended conditions, nested loops, iteration and loop exits. |
| SetEventHandler | `event_handlers_are_set_dispatched_filtered_and_removed` and `is_event_handler_first_and_last_match_execution_priority_order` exercise callback delivery and ordering. Check individual event support separately. |
| ListAddForm, ListGetNthForm, ListGetCount | [functions.rs](../../crates/fnv-game/tests/functions.rs) checks insertion, duplicate rejection, count, order and out-of-range reads on an authored list. |
| LeveledListAddForm | `mod_source_additions_reach_level_selection_nested_lists_and_created_inventory` follows an addition into inventory. [Level gating](../spec-notes/ext-lutana.md) differs between item and NPC lists. |
| ar_Size, ar_Null, PrintToConsole, Sv_Destruct | `array_functions`, `eval_truthiness_for_arrays_and_strings`, `printc_and_version_reports` and `sv_compare_returns_minus2_for_destructed_or_uninitialized_string_var` exercise VM results. |
| GetEquippedObject, IsKeyPressed | `get_equipped_object_follows_the_record_and_slot_setters` and `ignore_status_bit_2_matches_bitmask_flags_across_input_queries` cover slot and input changes. |
| EditorIDToFormID, GetObjectType, IsFormValid | `camera_overlay_refs_resolve_and_accept_nif_edits` checks runtime forms. [Combat event tests](../../crates/fnv-game/tests/jip_combat_events.rs) check GetType on a reference. The host accepts a plugin record by signature without the [residency check](../spec-notes/ext-forms.md#1-validity-and-kind) for non-persistent references. |
| SetUIFloat, SetUIFloatAlt, GetUIFloat, SetMCMFloat, SetMCMString | [UI paths and MCM traits](../../crates/fnv-game/tests/ui_functions.rs) and [compiled setters](../../crates/fnv-game/tests/ui_float_user_traits.rs) exercise reads and writes. |
| SetActorAnimationPath | `script_paths_take_folders_and_conditions` checks folders and conditions. The [handler](../../crates/fnv-extender/src/nvse_anim.rs) reads the condition function but skips the preceding polling flag. |
| GetINIFloat, SetINIFloat, GetINIFloatOrDefault_Cached | `ini_sibling_paths_read_owned_files_and_share_session_cache_values` checks a write followed by a cached read and path restrictions. |
| AuxiliaryVariableGetFloat, SetName | [Runtime origin tests](../../crates/fnv-game/tests/runtime_origin.rs) check owner scope. [Save conversion tests](../../crates/fnv-game/tests/fos_convert.rs) check the session name override and restoration. |

### Temporary form lists

Using the [cloned list fixture](../../crates/fnv-game/tests/jip_cloned_list_wildcard.rs)
with a fresh `ref rList` in each query reproduced two distinct limitations in NVForever.

- After `let rList := TempCloneForm OwnedPopulatedList 0`, the source has one
  member. `ListGetNthForm rList 0` returns null and `ListAddForm rList OwnedActorB`
  returns index 0. The clone starts without the source members.
- After `let rList := TempCloneForm OwnedEmptyList 0` and `ListAddForm rList OwnedActorB`,
  `ListGetNthForm rList 0` returns OwnedActorB but `ListGetCount rList` returns 0.

The [list reader](../../crates/fnv-game/src/functions/refs.rs) sees edits keyed by
the clone. The [VM host](../../crates/fnv-game/src/game.rs) checks the authored
record signature before reading members. The [JIP filter fix](../spec-notes/jip-cloned-list-wildcard.md)
only resolves clone types for that filter. Native behavior for the timing of
copied membership still needs verification.

## Second pass

Starting with the 757 unreviewed commands still found in the scan, take all
commands used by at least 11 plugin entries and the 15 with the most remaining
source references. This selected 36 commands plus nine aliases and covered
9,346 of 22,225 remaining references. Three commands had identifiable gaps.

| Command | What to check in a mod |
| --- | --- |
| AddItemAlt | The [handler](../../crates/fnv-extender/src/nvse_jip.rs) adds the requested quantity with percentage condition and can equip the item. It skips the fifth argument, so toggling `noMessage` has no effect. |
| RemoveItemTarget | The same handler moves the items with their condition and mods, and with their owner unless `clearOwnership` is set. It accepts a single item. Check transfers involving lists. |
| ClearFileCacheShowOff / CloseFileSO | The [cache handler](../../crates/fnv-game/src/mod_files.rs) removes matching paths from both INI and JSON caches. Scripts relying on `toClearType` to preserve one cache can lose entries. |

### Behavior checks

| Commands | Evidence |
| --- | --- |
| AddItemAlt, EquipItemAlt, RemoveItemTarget, GetWeight, SetWeight | [Armor tests](../../crates/fnv-game/tests/armo_overrides.rs) check adding, equipping, partial and full transfers, weight consumers and clone isolation. Their transfer assertions cover counts only; `remove_item_target_moves_items_with_their_state` covers condition and owner. |
| ClearFileCacheShowOff | [Small library tests](../../crates/fnv-game/tests/small_libs.rs) check a different path, eviction by alias and a second attempt on the same path. |
| GetWeaponType, IsSpellTargetAlt | [Record queries](../../crates/fnv-game/tests/jip8.rs) check both spellings against a nonzero field. [Ability tests](../../crates/fnv-game/tests/add_spell_base.rs) check the result before and after adding an ability to a shared base. |
| BuildRef, GetFormFromMod, GetSourceModIndex | `buildref_resolves_dynamic_0xff_world_refs`, `getformfrommod_accepts_0x_hex_prefix_without_widening_stringtoref` and [source index checks](../../crates/fnv-game/tests/form_override_queries.rs) cover runtime, plugin and overridden forms. |
| GetBaseObject, GetLoadedTypeArray, GetVariable | [Reference queries](../../crates/fnv-game/tests/lutana3.rs), `loaded_type_array_lists_actor_bases_and_loaded_references` and [script variable tests](../../crates/fnv-game/tests/jip10.rs) check resolved values and filters. |
| AuxiliaryVariableSetFloat, AuxiliaryVariableErase, Ar_Construct, Ar_Find, Print, SetFunctionValue | [Compiler and VM tests](../../crates/fnv-script/tests/compile.rs) cover indexed writes and erasure, array kinds, searches and console output. [Function calls](../../crates/fnv-game/tests/synthetic.rs) check nested return values. |
| CallAfterSeconds, GetPluginVersion, SetOnMenuOpenEventHandler | [Delayed call tests](../../crates/fnv-game/tests/delayed_calls.rs) exercise menu timing, the alias and a version gate. `jip_menu_key_crafting_and_discovery_events_reach_their_handlers` checks event delivery. |
| SetNumericGameSetting, SetValueAlt, Clamp | `game_settings_presets_update_vanilla_gmst_live_and_reject_unknown_safely`, `cold_load_session_preserves_jip_handlers_and_base_field_overrides` and `w6d11_clamp_tests` check writes, session transfer and reversed bounds. |
| SetUIString, SetUIStringEx, SetUIStringAlt, GetMCMFloat, IsControlPressed, MessageExAlt | [UI tests](../../crates/fnv-game/tests/ui_functions.rs) check paths, formatting and trait values. `ignore_status_bit_2_matches_bitmask_flags_across_input_queries` and `headless_corner_queue_counts_expires_and_clears` cover input and the message queue. |
| SetWeatherRGBColor, SetNifBlockFlag | [Weather tests](../../crates/fnv-game/tests/imagespace_weather_fog_gmst.rs) cover JIP's packed color and cloud layers. The separate Fallout 3 signature is outside this review. [Model tests](../../crates/fnv-game/tests/nif_player_models.rs) check flag isolation between views. |
| SetSoundTraitNumeric, SetSoundSourceFile | [Cloned sound tests](../../crates/fnv-game/tests/cloned_sound_traits.rs) check numeric and path overrides. [World sound playback](../../engine/nvf-play/src/world_sounds.rs) consumes those overrides. |

## Third pass

Of the 721 commands still unreviewed in the scan, 25 appeared in at least nine
plugin entries. Adding the 15 with the most remaining references brought the
union to 38 commands and eight aliases, covering 3,885 of 12,879 references.
The registry marks 29 commands implemented and nine partial.

### Compatibility gaps

| Commands | Behavior and evidence |
| --- | --- |
| IsRefInList, ListGetFormIndex | Both use the [list reader](../../crates/fnv-game/src/functions/refs.rs) with the [temporary clone limitation](#temporary-form-lists). On an authored list, [reference lookup tests](../../crates/fnv-game/tests/jip8.rs) distinguish an exact match from a base-form fallback. |
| IsReference | The [VM](../../crates/fnv-script/src/vm.rs) always checks the form signature. The [forms spec](../spec-notes/ext-forms.md#1-validity-and-kind) documents a constant true result in compiler-override blocks. The exception still needs a native comparison. |
| GetWaterImmersionPerc | [Motion tests](../../crates/fnv-game/tests/critical_player_state.rs) cover the two results. The [handler](../../crates/fnv-extender/src/nvse_jip2.rs) answers the share of the actor's height under the surface, measured from the feet; the original's own measure is not observed. |
| SetImageSpaceModTrait | [Script writes](../../crates/fnv-game/tests/functions.rs) reach the override table. The [renderer](../../engine/nvforever/src/imagespace.rs) applies traits 1–63 only to nonanimated modifiers. [Renderer tests](../../engine/nvforever/src/imagespace_live_trait_tests.rs) cover the animated case. |
| GetINIFloatOrCreate_Cached | [Cache tests](../../crates/fnv-game/tests/small_libs.rs) check the first value survives later calls. The [handler](../../crates/fnv-game/src/mod_files.rs) never reads the comment argument. |
| SetActorVoiceType | [Script readback](../../crates/fnv-game/tests/voice_gate.rs) sees the override, and so does [dialogue voice selection](../../crates/fnv-game/src/voice.rs). That a line's files are looked for in that voice alone is a hypothesis. |
| SetBaseKarma | [Actor base tests](../../crates/fnv-game/tests/jip8.rs) check the script getter. [Actor values](../../crates/fnv-game/src/actor_values.rs) and [crime calculations](../../crates/fnv-game/src/crime.rs) read the actor definition directly. |
| ToggleHardcoreTracking | [Player state tests](../../crates/fnv-game/tests/critical_player_state.rs) check the reported flag. Only GetHardcoreTracking reads the flag set by the handler. Needs accumulation does not consult it. |

### Other behavior checks

| Commands | Evidence |
| --- | --- |
| ForEach, Ar_List, Ar_Append, GetMaxOf, Rand, AuxiliaryVariableSetRef | [VM tests](../../crates/fnv-script/tests/compile.rs) exercise loop order, arrays and math. [Console tests](../../crates/fnv-game/tests/improved_console.rs) exercise append. [Armor tests](../../crates/fnv-game/tests/armo_overrides.rs) retrieve a stored clone. |
| MessageBoxEx, PrintDebug, SetOnMenuCloseEventHandler | [Synthetic scripts](../../crates/fnv-game/tests/synthetic.rs) check button text, debug gating and menu event delivery. |
| GetNumericGameSetting, SetGameHour, FileExists | [Game settings](../../crates/fnv-game/tests/imagespace_weather_fog_gmst.rs), [clock jumps](../../crates/fnv-game/tests/game_clock.rs) and [file visibility](../../crates/fnv-game/tests/sup5.rs) cover live changes. |
| GetNumericIniSetting, SetNumericINISetting, IsButtonPressed, EnableControl | [Player state tests](../../crates/fnv-game/tests/critical_player_state.rs) exercise existing and missing keys, button masks and disabling then enabling a control. |
| SetNthPerkEntryValue1, SetNthEffectTraitNumeric | [Perk tests](../../crates/fnv-game/tests/perk_combat.rs) check the active value. [Effect tests](../../crates/fnv-game/tests/jip14.rs) cover added effects and negative values. |
| GetWeaponItemModEffect, GetWeaponItemModValue1, GetEquippedWeaponModFlags, GetRefCount | [JIP tests](../../crates/fnv-game/tests/jip8.rs) cover slot readback, equipped flags and placed reference count. |
| GetBaseHealth, IsPowerArmor, SetBipedModelPathAlt | [Armor tests](../../crates/fnv-game/tests/armo_overrides.rs) check effective fields and a formatted worn-model path. |
| GetEditorID, HasKeyword, SetNifBlockScale, SetNifBlockTranslation | [Overlay references](../../crates/fnv-game/tests/jg_nif.rs), [animation conditions](../../crates/fnv-game/tests/anim_folders.rs) and [model selection](../../crates/fnv-game/tests/nif_player_models.rs) exercise runtime forms, keyword scope and scene edits. |

## Fourth pass

Of the 683 commands still unreviewed in the scan, 11 appeared in at least eight
plugin entries. Take their union with the 33 most frequent remaining commands
by source references, breaking ties by plugin count and then name. The result
was 42 commands and 13 aliases, covering 3,065 of 8,994 references. Of those
commands, 35 have behavior tests supporting the stated implementation and
seven have known limitations.

Across the four passes, 152 commands and 36 aliases account for 53,860 of the
59,789 originally unreviewed references (90.08%). This includes commands with
known gaps. The remaining 641 scanned commands account for 5,929 references.
The denominator excludes 23 commands already classified before the first pass.

### Compatibility gaps

| Commands | Behavior and evidence |
| --- | --- |
| ListRemoveForm, AssignKeyword | [List tests](../../crates/fnv-game/tests/jip8.rs) check removal and misses. [Keyword assignment](../../crates/fnv-extender/src/nvse_jip2.rs) expands only an authored FLST. The [clone limitations](#temporary-form-lists) affect these commands too. |
| StopIdle, IsAnimPlayingEx | [Idle tests](../../crates/fnv-game/tests/idles/stop_idle.rs) cover the actor-wide stop with and without an argument. The [animation query](../../crates/fnv-extender/src/nvse_plugins.rs) excludes the dodge variation and has no handgrip case. |
| SetNifBlockRotation, InsertNode | [Model selection](../../crates/fnv-game/tests/nif_player_models.rs) respects the model argument. The [handler](../../crates/fnv-game/src/nif_blocks.rs) skips the rotation method. Removal updates the [runtime node list](../../crates/fnv-extender/src/nvse_jippp.rs) without detaching the live node. |
| SetBipedModelList | [Record tests](../../crates/fnv-game/tests/lutana2.rs) cover assignment, validation and clearing. The [outfit code](../../engine/nvforever/src/outfits.rs) uses loaded armor addons independently of the BIPL field override. |

### Other behavior checks

| Commands | Evidence |
| --- | --- |
| AuxiliaryVariableGetString, AuxiliaryVariableSetString, AuxiliaryVariableGetSize | [Text input](../../crates/fnv-game/tests/jip12.rs) and [VM tests](../../crates/fnv-script/tests/compile.rs) check owner-scoped strings and list sizes. |
| GetMinOf, SetBit, Ar_BadNumericIndex, Ar_HasKey, Sv_Construct, Sv_Count | [Compiler tests](../../crates/fnv-script/tests/compile.rs) and [VM parity tests](../../crates/fnv-script/tests/w6d_vm_parity.rs) cover numeric results, map lookups and string ranges. |
| SetGameMainLoopCallback, CallAfterFrames, MessageBoxExAlt | [Synthetic scripts](../../crates/fnv-game/tests/synthetic.rs) exercise callbacks across loads, frame delays, menu modes and button responses. |
| SetOnKeyDownEventHandler, SetOnPlayGroupEventHandler, DisableControl, EnableKey, GetControl | [Key events](../../crates/fnv-game/tests/key_button_events.rs), [animation filters](../../crates/fnv-game/tests/jip_animaction_playgroup.rs), [control state](../../crates/fnv-game/tests/critical_player_state.rs) and [binding tests](../../crates/fnv-game/src/w6d13_controls_biped_parity_tests.rs) check registration, filtering and input state. |
| GetGameDaysPassed, GetCrosshairRef, GetUIFloatAlt, GetINIStringOrDefault_Cached | [Clock](../../crates/fnv-game/tests/game_clock.rs), [target changes](../../crates/fnv-game/tests/crosshair_prompt_events.rs), [UI paths](../../crates/fnv-game/tests/ui_functions.rs) and [cached defaults](../../crates/fnv-game/tests/small_libs.rs) check values from scripts. |
| GetBaseForm, LNSetName, MoveToEditorPosition, GetDistance3D, SetWeaponSkill, SetWeaponRequiredSkill | [JIP scripts](../../crates/fnv-game/tests/jip8.rs) check the reference base, name, distance before and after returning to the editor position, and skill getter readback. |
| GetArmorDT, GetArmorClass, ModBaseActorValue, GetHitAttacker, CastImmediate | [Armor overrides](../../crates/fnv-game/tests/armo_overrides.rs), [armor class](../../crates/fnv-game/src/armor_overrides.rs), [actor values](../../crates/fnv-game/tests/jg6.rs), [hit data](../../crates/fnv-game/tests/jip_combat_events.rs) and `castimmediate_spreads_area_effect_to_nearby_actors` cover these results. |
| ModelHasBlock, StopSound, GetSoundTraitNumeric | [Model queries](../../crates/fnv-game/tests/model_has_block.rs), [sound lifetime](../../crates/fnv-extender/src/nvse_sound.rs) and [cloned sounds](../../crates/fnv-game/tests/cloned_sound_traits.rs) check runtime changes. |

## Fifth pass

Of the 641 remaining commands in the scan, 22 appeared in at least seven
plugin entries. Combining them with the top 20 by source references gave
38 commands and 12 aliases. This pass covered 1,351 references, with 33
commands classified as implemented and five as partial.

The five passes cover 190 commands and 48 aliases, accounting for 55,211
of the original 59,789 references (92.34%). This includes partial commands.
The remaining 603 commands in the scan account for 4,578 references.

### Compatibility gaps

| Command | What a mod can observe |
| --- | --- |
| IsInWater | The [motion query](../../crates/fnv-extender/src/nvse_jip2.rs) answers for a swimmer and for feet under the surface. The [motion test](../../crates/fnv-game/tests/critical_player_state.rs) covers both; the original's threshold is not observed. |
| IsAnimPlayingAlt | The [group check](../../crates/fnv-extender/src/nvse_anim.rs) sees one locomotion group and the [player's Pip-Boy sequence](../../crates/fnv-game/tests/first_person_menu_clock.rs). Concurrent groups can be missed. |
| RemoveMeIRAlt | The [inventory handler](../../crates/fnv-extender/src/nvse_jip3.rs) removes a base item count and optionally adds that count to a target. It ignores the ownership argument and loses per-stack data. |
| SetAttackDamage | The [field override](../../crates/fnv-extender/src/nvse.rs) reaches [calculated damage](../../crates/fnv-extender/src/nvse_gaps.rs). The [simulation override path](../../crates/fnv-game/src/armor_overrides.rs) does not update the [loaded base damage](../../crates/fnv-sim/src/forms.rs). |
| SetHair | The [setter](../../crates/fnv-extender/src/nvse_amata.rs) writes the NPC base HNAM override. GetHair reads it back, but the setter does not request a head refresh. |

### Other behavior checks

| Commands | Evidence |
| --- | --- |
| GetParentCell, GetParentWorldspace, GetName, LNGetName, GetKiller | [Reference scripts](../../crates/fnv-game/tests/jip8.rs) check a placed reference, renamed base and scripted death. [Worldspace tests](../../crates/fnv-game/tests/worldspace_climate_imagespace.rs) move the player indoors from an exterior cell. |
| IsSoundPlaying, SetModINISetting, UnequipItemAlt, GetWeaponAmmo, GetWeaponSkill | [JIP scripts](../../crates/fnv-game/tests/jip8.rs) exercise source and frame filtering, numeric and string INI values, equipment changes, ammo and skill fields. They also check quantity transfer, button bits, hair readback and the difference between calculated and loaded damage. |
| GetPerkModifier, IsInAir, IsPlayerSwimming | [Perk tests](../../crates/fnv-game/tests/w6d_jip_lutana_parity.rs) check target conditions. [Motion tests](../../crates/fnv-game/tests/is_in_air.rs) and [player state tests](../../crates/fnv-game/tests/critical_player_state.rs) distinguish actor and player state. |
| GetNthEffectBase, GetNumEffects, AuxiliaryVariableGetRef | [Effect tests](../../crates/fnv-game/tests/jip14.rs) check indexing and clone isolation. [Auxiliary references](../../crates/fnv-game/tests/jip12.rs) exercise stored form values. |
| GetCalculatedWeaponDamage, GetWeaponFlags1, GetWeaponSightFOV | [Damage tests](../../crates/fnv-extender/src/w6d_nvse_gaps_parity_tests.rs), [weapon flags](../../crates/fnv-game/tests/showoff3.rs) and [sight tests](../../crates/fnv-extender/src/nvse.rs) cover calculated values and field overrides. |
| GetEquipmentBipedMask, SetEquipmentBipedMask, DisableKey, TapControl, EnableButton | [Armor tests](../../crates/fnv-game/tests/armo_overrides.rs) exercise class, power armor and playability flags. [Input tests](../../crates/fnv-game/src/script_input.rs) check disabled keys and remapped taps, and [script_input.rs](../../engine/nvf-play/src/script_input.rs) passes the disabled gamepad button mask to `script_closes_pad` in [bindings.rs](../../engine/nvf-play/src/bindings.rs). |
| Floor, Goto, LogicalAnd, fmod | [Compiler tests](../../crates/fnv-script/tests/compile.rs), [VM tests](../../crates/fnv-script/src/vm.rs) and [numeric parity tests](../../crates/fnv-script/tests/w6d_vm_parity.rs) cover rounding, label jumps, unsigned results and signed divisors. |
| MessageEx, ModExtraMiscStat, GetUIString, TogglePipBoyLight, GetPipBoyMode | [Synthetic scripts](../../crates/fnv-game/tests/synthetic.rs) check message formatting and stat updates. [UI tests](../../crates/fnv-game/src/w6d13_ui_hud_parity_tests.rs) and [mode transitions](../../engine/nvf-play/src/pipboy/mode_transition_tests.rs) cover trait types, previous light state and published mode. |

## Sixth pass

The 21 remaining commands used by at least six plugin entries and the top
20 by source references overlapped on four commands. Their union covered
37 commands, nine aliases and 950 references. Of these commands, 34 have
behavior tests supporting the stated implementation and three have limitations.

Through six passes, 227 commands and 57 aliases cover 56,161 of the original
59,789 references (93.93%), including partial implementations. The 566
remaining commands in the scan account for 3,628 references.

### Compatibility gaps

| Command | Evidence |
| --- | --- |
| GetWeaponRefModFlags | [Tests](../../crates/fnv-game/tests/showoff5.rs) read back mod bits on a temporary reference. The [lookup](../../crates/fnv-extender/src/nvse_jip.rs) takes the first group matching the base item and returns zero outside temporary inventory references. |
| GetPlayerCurrentAmmo | The [script query](../../crates/fnv-extender/src/nvse_items.rs) answers the type [combat](../../engine/nvf-play/src/combat.rs) has loaded, the player's selection included, and without it the first carried compatible type. |
| PlayAnimSequence | The [animation handler](../../crates/fnv-game/src/anims.rs) requests an object sequence by name. It ignores the node parameter and cannot play actor KF paths or door sequences. |

### Other behavior checks

| Commands | Evidence |
| --- | --- |
| SetSpeedMult, ActorHasBaseFlag, GetController, GetWeaponReloadAnim, GetWeaponAttackAnimation | [JIP scripts](../../crates/fnv-game/tests/jip8.rs) check actor value readback, flag bounds, controller changes and weapon animation codes. |
| BaseRemoveItem, GetProjectileRefSource, GetHitProjectile, GetSelfAlt | [Base entries](../../crates/fnv-game/tests/lutana3.rs), [live shots](../../crates/fnv-game/tests/jip14.rs) [hit callbacks](../../crates/fnv-game/tests/jip_combat_events.rs) and [event subjects](../../crates/fnv-game/tests/showoff_quest_imod_events.rs) exercise counts and reference identity. |
| GetArmorArmorRating, GetEquippedItemRef, GetEquippedCurrentHealth, GetEquipType | [Armor](../../crates/fnv-game/tests/armo_overrides.rs), [condition](../../crates/fnv-extender/src/w6d_nvse_items_rest_parity_tests.rs) and [equipment](../../crates/fnv-game/tests/jg5.rs) tests check empty slots, the equipped reference owner and base, damaged armor health before and after a scripted change, and item data. |
| IsIdlePlayingEx, GetCreatureType, IsInKillCam, SetHardcoreStageThreshold | [Idles](../../crates/fnv-game/tests/idles.rs), [actor templates](../../crates/fnv-game/tests/actor_base_flags.rs), [camera state](../../crates/fnv-game/tests/is_in_kill_cam.rs) and [need stages](../../crates/fnv-game/tests/aid.rs) cover runtime state changes. |
| RemoveEventHandler, CallWhen, SetOnKeyUpEventHandler, SetOnQuestStageEventHandler, DispatchEvent, DispatchEventAlt, DebugPrint, GetGlobalVariable | [Synthetic scripts](../../crates/fnv-game/tests/synthetic.rs) check handler filters, delayed calls, dispatch arguments, debug output and global reads. |
| SetOnHitEventHandler, GetLeftTrigger, DisableButton | [Callback identity](../../crates/fnv-game/tests/callable_identity.rs), [trigger tests](../../crates/fnv-game/tests/jip_target_and_trigger_events.rs), and [JIP button mask tests](../../crates/fnv-game/tests/jip8.rs) cover registration, published input, and disabled button mask readback (wired into `script_closes_pad` via [script_input.rs](../../engine/nvf-play/src/script_input.rs)). |
| Label, Sv_Replace, IsPluginInstalled, SetFormDescription | [Compiler and VM tests](../../crates/fnv-script/tests/compile.rs) and [formatted descriptions](../../crates/fnv-game/tests/set_class.rs) check control flow, replacement, plugin names and formatting arguments. |
| RefreshItemsList, ReloadEquippedModels | [Menu synchronization](../../engine/nvf-play/src/menu/model/tests.rs) and [equipment reloads](../../crates/fnv-game/tests/unlisted.rs) exercise transient requests and slot masks. |

## Seventh pass

Take the first 22 remaining commands ranked by plugin entries and the first
20 by source references, breaking ties as above. Two appear in both groups.
These 40 commands and nine aliases cover another 821 references. The review
found 29 implemented commands, ten partial implementations and one stub.

Through seven passes, 267 commands and 66 aliases account for 56,982 of
59,789 references (95.31%). This counts reviewed limitations and stubs.
The scan still contains 526 unreviewed commands with 2,807 references.

### Compatibility gaps

| Commands | Evidence |
| --- | --- |
| ClearArmorAltTexture | The [handler](../../crates/fnv-extender/src/nvse_plugins.rs) only tests for a form, a model selector from 1 to 4 and index -1. It can return success without changing any textures. |
| SendStealingAlarm, GetInventoryWeight | The [handlers](../../crates/fnv-extender/src/nvse_gaps.rs) skip alarms in scan mode or for non-player thieves and ignore the playable-only weight filter. [Crime tests](../../crates/fnv-game/tests/itr_crime_events.rs) cover the player alarm. |
| SetWeaponAmmo, GetCurrentAmmo | The [script lookup](../../crates/fnv-extender/src/nvse_items.rs) reads the NAM0 override. For the player's weapon in hand it answers the type [combat](../../engine/nvf-play/src/combat.rs) has loaded; for others the first carried choice or the first listed one. |
| GetAllItemRefs, GetItemRefCurrentHealth, GetCurrentHealth | [Inventory references](../../crates/fnv-extender/src/nvse_amata.rs) group copies by base form. Both health queries can read the first matching group. Only [GetCurrentHealth](../../crates/fnv-game/tests/item_ref_health.rs) reads a placed item's condition. |
| HasScriptCommand | The [opcode search](../../crates/fnv-extender/src/nvse_other.rs) reads the original base script directly, bypassing the runtime script override used by GetScript. |
| ActivateAnim | The [animation handler](../../crates/fnv-extender/src/nvse_anim.rs) rejects a nonempty synchronization sequence. [Path tests](../../crates/fnv-game/tests/anim_folders.rs) cover ordinary activation. |
| SetHairColor | The [setter](../../crates/fnv-extender/src/nvse_amata.rs) writes the three color fields without requesting a head refresh. [Scripts](../../crates/fnv-game/tests/jip8.rs) can read back the packed value. |

### Other behavior checks

| Commands | Evidence |
| --- | --- |
| SetIdleAnimPath, AttachModel, DeactivateAnim | [Idle clones](../../crates/fnv-game/tests/idles.rs), [attachment changes](../../crates/fnv-game/tests/model_has_block.rs) and [sequence tests](../../crates/fnv-game/tests/small_libs.rs) cover path edits, model ownership and playback. |
| Ar_Erase, Ar_Map, Sv_Find | [Compiler tests](../../crates/fnv-script/tests/compile.rs) and [VM parity tests](../../crates/fnv-script/tests/w6d_vm_parity.rs) exercise array and substring operations. |
| GetFilesInFolder, UnloadUIComponent, GetModINISetting | [Data roots](../../crates/fnv-game/tests/get_files_data_roots.rs), [tile removal](../../crates/fnv-game/tests/ui_functions.rs) and [INI round trips](../../crates/fnv-game/tests/jip8.rs) check script-visible results. |
| GetPCUsingScope, GetPCUsingIronSights, SetWeaponSightFOV | [Aim conditions](../../crates/fnv-game/tests/extender_conditions.rs) distinguish scoped and unscoped aim. [Sight tests](../../crates/fnv-extender/src/nvse.rs) check field changes. |
| SetJohnnyOnRenderUpdateEventHandler, SetOnControlDownEventHandler, SetEventHandlerAlt, SetOnProjectileImpactEventHandler | [Mod scripts](../../crates/fnv-game/tests/script_node_mods.rs), [synthetic events](../../crates/fnv-game/tests/synthetic.rs) and [projectile callbacks](../../crates/fnv-game/tests/jip14.rs) exercise registrations and callback context. |
| GetScript, IsScripted, SetVariable, GetFormDescription | [Script tests](../../crates/fnv-game/tests/jip10.rs) cover scripted and plain forms and variable edits. [Description tests](../../crates/fnv-game/tests/set_class.rs) check formatted overrides. |
| GetWeaponRequiredSkill, GetWeaponRequiredStrength, ListClear, Lerp | [JIP tests](../../crates/fnv-game/tests/jip8.rs) check field overrides, list counts and extrapolation. |
| DisableNavMeshAlt, SetPackageTargetReference | [Package tests](../../crates/fnv-game/tests/package_choice.rs) check the navigation switch and the reference resolved by the package system. |
| GetPerkRank, GetObjectEffect, GetBipedModelPath | [Perk ranks](../../crates/fnv-game/tests/lutana3.rs), [object effects](../../crates/fnv-game/tests/abilities.rs) and [armor paths](../../crates/fnv-game/tests/armo_overrides.rs) cover edited records and equipped items. |

## Eighth pass

The first 22 remaining commands by plugin entries and the first 20 by
references overlap on four commands. Their union covers 38 commands and
seven aliases with 639 references. Of those commands, 34 are implemented,
three are partial and one needs more evidence.

Through eight passes, 305 commands and 73 aliases account for 57,621 of
59,789 references (96.37%). The 488 remaining commands in the scan account
for 2,168 references. These totals measure review coverage, including gaps.

### Compatibility gaps and open questions

| Commands | Evidence |
| --- | --- |
| IsEquipped, GetInvRefsForItem | The [inventory handlers](../../crates/fnv-extender/src/nvse_data.rs) identify an item by container and base form. [Equip tests](../../crates/fnv-game/tests/no_unequip.rs) cover state changes. Different stacks of the same item share one result. |
| ForceCrouch | The [stance query](../../crates/fnv-game/src/functions/senses.rs) skips the player before reading the override. [Actor tests](../../crates/fnv-game/tests/nvse_itr1.rs) cover NPCs and creatures. |
| SetMaterialPropertyValue | [Material tests](../../crates/fnv-game/tests/jip9.rs) confirm an immediate change, a queued scene edit and a zero return. The [spec notes](../spec-notes/jip-ui-9.md) flag that return as a hypothesis. Compare a successful nonzero write with the original before relying on its result. |

### Other behavior checks

| Commands | Evidence |
| --- | --- |
| GetActorVelocity, GetNVSEVersionFull, GetItemValue, GetListForms, GetDistance2D, SetNameEx, LogicalOr, GetInventoryObject, GetPressedButtons | [JIP queries](../../crates/fnv-game/tests/jip8.rs) check initial velocity and axis selection, version, record fields, list contents, horizontal distance, formatted names, masks and inventory bounds. |
| GetAshPileSource, GetProjectileRefImpactRef, HasScriptBlock | [Ash piles](../../crates/fnv-game/tests/ash_piles.rs), [projectile impacts](../../crates/fnv-game/tests/jip14.rs) and [script blocks](../../crates/fnv-game/tests/jip10.rs) check reference identity and event presence. |
| SetOnAnimActionEventHandler, SetOnUseAidItemEventHandler, SetWeaponOut | [Combat callbacks](../../crates/fnv-game/tests/jip_combat_events.rs) and [draw events](../../crates/fnv-game/tests/showoff_quest_imod_events.rs) cover filters and changes in weapon state. |
| AuxiliaryVariableGetAsArray, AuxiliaryVariableGetType, Ar_ForEach, TestExpr | [Auxiliary arrays](../../crates/fnv-script/tests/w6d_vm_jip_parity.rs), [type codes](../../crates/fnv-script/tests/compile.rs), [lambda calls](../../crates/fnv-game/tests/synthetic.rs) and [VM evaluation](../../crates/fnv-script/tests/w6d_vm_parity.rs) check the return values and callback effects. |
| ToggleHUDCursor, ToggleVanityWheel, SetDelayElapsed, AuxTimerStart | [Cursor and camera switches](../../crates/fnv-game/tests/jip9.rs), [quest delay](../../crates/fnv-game/tests/synthetic.rs) and [timer tests](../../crates/fnv-game/tests/showoff_aux_timer_frames.rs) cover prior state and timing. |
| SetRepairList, SetArmorArmorRating, SetObjectEffect, GetNumItems | [Armor edits](../../crates/fnv-game/tests/armo_overrides.rs), [enchantments](../../crates/fnv-game/tests/abilities.rs) and [inventory counts](../../crates/fnv-game/src/functions/container_inventory_count_tests.rs) check simulation and script results. |
| GetAmmoEffectTraitNumeric, GetPerkFlag, GetNthEffectTraitNumeric, IsOwned | [Ammo](../../crates/fnv-game/tests/jip7.rs), [perk](../../crates/fnv-game/tests/lutana3.rs), [effect](../../crates/fnv-game/tests/jip14.rs) and [ownership tests](../../crates/fnv-game/tests/crime.rs) cover trait and ownership changes. |
| GetStringGameSetting, GetImageSpaceTrait, SetImageSpaceTrait | [Settings tests](../../crates/fnv-game/tests/imagespace_weather_fog_gmst.rs) check string types, trait indices and overrides. |

## Ninth pass

The first 22 remaining commands by plugin entries and the first 20 by
references had no overlap. They account for 476 references and 11 aliases.
Of 42 commands, 34 are implemented, seven are partial and one needs review.
The nine passes cover 58,097 of 59,789 references (97.17%), including
limitations. The remaining 446 commands account for 1,692 references.

### Compatibility gaps and open questions

| Commands | Evidence |
| --- | --- |
| GetAllItems | The [inventory query](../../crates/fnv-extender/src/nvse_gaps.rs) filters by type only. Scripts cannot exclude non-playable, quest or equipped items with the remaining arguments. |
| GetSelectedItemRef, GetMenuTargetRef | The [menu publisher](../../engine/nvf-play/src/menu.rs) supplies item rows and targets for a subset of menus. [Menu notes](../spec-notes/ext-menus.md) describe missing pages and the shared reference for copies of the same base item. |
| SetFullNameAlt | The [save test](../../crates/fnv-game/tests/fos_convert.rs) shows the override disappears on restore despite [documented persistence](../spec-notes/jip-strings.md). |
| SetJohnnyOnStartQuestEventHandler, SetJohnnyOnStopQuestEventHandler | The [registration code](../../crates/fnv-extender/src/nvse_plugins.rs) skips the flag argument. [Event tests](../../crates/fnv-game/tests/jg8.rs) cover quest and form list filters. |
| SetClimateSunGlareTexture | [Script readback](../../crates/fnv-game/tests/jip8.rs) reflects the edit. The [sky](../../engine/nvforever/src/sky.rs) still reads the [loaded climate texture](../../crates/fnv-world/src/sky.rs). |
| ListRemoveNthForm | The [handler](../../crates/fnv-extender/src/nvse.rs) removes the last entry when the index is omitted or negative. The [original probe](../spec-notes/ext-console-generic.md) established the count change but did not identify the removed entry. |

### Other behavior checks

| Commands | Evidence |
| --- | --- |
| ActorValueToStringC, GetPlayerCurrentAmmoRounds, GetWeaponFlags2, ReleaseKey, Ar_BadStringIndex, SetWeapon1stPersonModel, GetBodyPartData, GetBodyPartName | [JIP queries](../../crates/fnv-game/tests/jip8.rs) check display names, magazine and fallback counts, flags, held keys, empty text, model edits and body data. |
| GetBit, Pow, RefMapArrayGetNext | [VM runs](../../crates/fnv-script/tests/compile.rs) exercise arithmetic and the first key/value pair returned without GetFirst. |
| ToggleBipedSlotVisibility, GetAutoMove, SetControl | [Control tests](../../crates/fnv-game/src/w6d13_controls_biped_parity_tests.rs) and [input bindings](../../crates/fnv-game/src/script_input.rs) cover slot masks, movement and remapping. |
| GetHitHealthDamage, ScriptWait, GetExtraMiscStat | [Synthetic scripts](../../crates/fnv-game/tests/synthetic.rs) check hit context, block resumption and named counters. |
| LeveledListClear, GetActorValueModifier, GetTeammates, AddSpellNS | [Leveled lists](../../crates/fnv-extender/src/nvse_leveled.rs), [actor values](../../crates/fnv-extender/src/w6d_nvse_gaps_parity_tests.rs), [teammates](../../crates/fnv-game/src/w6d_actor_functions_parity_tests.rs) and [spells](../../crates/fnv-game/tests/aid.rs) cover mutations and filtering. |
| GetWeatherRGBColor, GetCrosshairWater, GetNthAmmoEffect, GetNumAmmoEffects | [Weather](../../crates/fnv-game/tests/imagespace_weather_fog_gmst.rs), [water](../../crates/fnv-game/tests/crosshair_water.rs) and [ammo effects](../../crates/fnv-game/tests/jip7.rs) exercise indexed data and live targets. |
| GetNifBlockFlag, GetChildBlocks, GetPickupSound | [Model tests](../../crates/fnv-game/tests/nif_player_models.rs) and [sound edits](../../crates/fnv-game/tests/weapon_sound_overrides.rs) check model views and overrides. |
| EnableNavMeshAlt, MoveToCell, SetLinkedReference | [Navigation switches](../../crates/fnv-game/tests/package_choice.rs), [cell movement](../../crates/fnv-game/tests/jip12.rs) and [follower links](../../crates/fnv-game/tests/followers_and_detecting_actors.rs) cover world changes. |
| SetUIFloatGradual, AddTileFromTemplate, TogglePipBoy | [Transitions](../../crates/fnv-game/tests/ui_more.rs), [templates](../../crates/fnv-game/tests/ui_ysi.rs) and [menu tests](../../crates/fnv-game/tests/pipboy_mode/covered_message_tests.rs) check live UI behavior. |

## Tenth pass

The first 22 remaining commands by plugin entries and the first 20 by
references overlap on 12 commands. The resulting 30 commands and eight
aliases cover 332 references. Of these commands, 25 are implemented and
five are partial.

Through ten passes, 377 commands and 92 aliases account for 58,429 of
59,789 references (97.73%). This includes partial implementations, stubs
and open questions. The 416 remaining commands in the scan account for
1,360 references.

### Compatibility gaps

| Commands | Evidence |
| --- | --- |
| GetHotkeyItem | [Script hotkeys](../../crates/fnv-extender/src/nvse_other.rs) have [readback tests](../../crates/fnv-game/tests/jip9.rs), but the [player hotkey system](../../engine/nvf-play/src/hotkeys.rs) maintains separate assignments. |
| SetReferenceFlag | [Reference tests](../../crates/fnv-game/tests/nvse_stubs_batch2/setpersistent_save.rs) cover flag overrides. [Door activation](../../engine/nvf-play/src/activate.rs) and [actor residency](../../engine/nvforever/src/residents.rs) read original placement flags. |
| DisableTrigger, EnableTrigger | The [script handlers](../../crates/fnv-extender/src/nvse_jip2.rs) change the flag read by IsTriggerDisabled. The [input path](../../engine/nvf-play/src/script_input.rs) does not consult it. [Trigger tests](../../crates/fnv-game/tests/jip_target_and_trigger_events.rs) cover readback and continued events. |
| SetActorGravityMult | The [fall-time calculation](../../crates/fnv-extender/src/nvse_jip11.rs) uses the multiplier when estimating time to ground. [Tests](../../crates/fnv-game/tests/nvse_stubs_batch2.rs) demonstrate a longer estimate at lower gravity. The multiplier does not change actor physics. |

### Other behavior checks

| Commands | Evidence |
| --- | --- |
| Ar_CustomSort, RefMapArraySetFloat, Sv_GetChar, Sv_Insert | [Comparator tests](../../crates/fnv-game/tests/synthetic.rs) check both sort directions. [Reference maps](../../crates/fnv-script/tests/w6d_vm_jip_parity.rs), [character codes](../../crates/fnv-script/tests/w6d_vm_parity.rs) and [string edits](../../crates/fnv-script/tests/compile.rs) check VM results. |
| ToggleItemUnique, GetWeaponItemMod, SetEquipmentSlotsMask, SetObjectHealth | [Repair selection](../../crates/fnv-game/tests/nvse_stubs_batch2.rs), [weapon instances](../../crates/fnv-game/tests/pp.rs) and [armor tests](../../crates/fnv-game/tests/armo_overrides.rs) cover item flags, mod slots, equipment conflicts and condition. |
| GetCalculatedWeaponDPS, GetValueAlt, GetTexturePath, PushObject | [Damage and value tests](../../crates/fnv-extender/src/w6d_nvse_gaps_parity_tests.rs) check record fields. [Script queries](../../crates/fnv-game/tests/jip8.rs) check icon overrides and the push request consumed by the [physics bridge](../../engine/nvf-play/src/script.rs). |
| GetNifBlockTranslation, WorldToScreen | [Model views](../../crates/fnv-game/tests/nif_player_models.rs) and [projection tests](../../crates/fnv-game/tests/jg_nif.rs) check block coordinates and screen projection outputs. |
| IsKeyDisabled, GetRightTrigger, ToggleCraftingMessages | [Key bindings](../../crates/fnv-game/src/w6d13_controls_biped_parity_tests.rs), [trigger values](../../crates/fnv-game/tests/jip_target_and_trigger_events.rs) and [message flags](../../crates/fnv-game/tests/jip6.rs) cover state changes. |
| SetCombatDisabled, SetMapMarkerRep, SetPerkLevel | [Reference state](../../crates/fnv-game/tests/nvse_stubs_batch2/setpersistent_save.rs), [map marker tests](../../crates/fnv-extender/src/w6d10_mapmarker_rep_tests.rs) and [perk requirements](../../crates/fnv-game/tests/lutana3.rs) cover overrides and validation. |
| GetINIString, GetActiveMenuMode, GetGlobalTimeMultiplier | [INI reads](../../crates/fnv-game/tests/get_files_data_roots.rs), [closing menus](../../crates/fnv-game/tests/jip_handler_context.rs) and [time queries](../../crates/fnv-game/tests/jg10/apply_weapon_poison.rs) check script-visible state. |
| GetHitWeapon, SetGlobalValue | [Hit tests](../../crates/fnv-game/tests/jip_combat_events.rs) identify the recorded weapon. [Package tests](../../crates/fnv-game/tests/package_choice.rs) check that a global write changes eligibility. |

## Eleventh pass

The first 22 remaining commands by plugin entries and the first 20 by
references overlap on one command. These 41 commands and four aliases
account for 313 references. Of the commands, 23 are implemented and 18
are partial. Through eleven passes the review covers 58,742 of 59,789
references (98.25%), including limitations. The remaining 375 commands
in the scan account for 1,047 references.

### Compatibility gaps

| Commands | Evidence |
| --- | --- |
| EquipMe, MoveToContainer | [EquipMe](../../crates/fnv-extender/src/nvse_items.rs) acts on a holder and base item. [MoveToContainer](../../crates/fnv-extender/src/nvse_jip3.rs) transfers the base and count without copying stack details or reading clearOwner. |
| GetIsRagdolled | The [query](../../crates/fnv-extender/src/nvse_jip3.rs) treats death and knockout as ragdoll indicators. It cannot distinguish other physics states. |
| HasPerkRank | The [handler](../../crates/fnv-extender/src/nvse_plugins.rs) checks player ranks only. [Perk tests](../../crates/fnv-game/tests/lutana3.rs) show that NPCs can hold their own ranks. |
| SetClimateNightSkyModel | The [override](../../crates/fnv-extender/src/nvse_gaps.rs) reaches the script getter. The [night sky](../../engine/nvforever/src/night_sky.rs) does not consult it. |

### Other behavior checks

| Commands | Evidence |
| --- | --- |
| GetFirstRef, GetNextRef, GetGroundMaterial, GetHitExtendedFlag | [Actor iteration](../../crates/fnv-game/tests/crime.rs), [surface queries](../../crates/fnv-game/tests/jip13.rs) and [hit events](../../crates/fnv-game/tests/synthetic.rs) cover live reference data. |
| SetCursorPos, GetCursorPos, GetFoldersInFolder, GetINISection | [Cursor tests](../../crates/fnv-game/tests/jip9.rs), [directory tests](../../crates/fnv-game/tests/get_files_data_roots.rs) and [INI queries](../../crates/fnv-game/tests/jip8.rs) exercise coordinates, roots and numeric values. |
| GetPerkEntryCount, GetNthPerkEntryType, GetBaseEffectArchetype, GetEffectFlag, IsPlayable | [Perk entries](../../crates/fnv-game/tests/lutana3.rs), [archetypes](../../crates/fnv-extender/src/w6d_nvse_gaps_parity_tests.rs), [effects](../../crates/fnv-game/tests/lutana2.rs) and [item flags](../../crates/fnv-game/tests/showoff3.rs) check record data. |
| Sv_Erase, fatan2, Ar_Filter, RefMapArrayGetFirst, ToNumber, StringToRef, Ar_InsertRange | [VM tests](../../crates/fnv-script/tests/w6d_vm_parity.rs), [compiler runs](../../crates/fnv-script/tests/compile.rs), [array callbacks](../../crates/fnv-game/tests/synthetic.rs) and [map iteration](../../crates/fnv-game/tests/jip8.rs) cover ranges, angles in degrees, conversions and cursor reset. |
| SetProjectileFlag, GetProjectileFlag, GetAmmoSpeed, GetClimateNthWeatherGlobal, GetClimateNumWeatherTypes | [Record tests](../../crates/fnv-game/tests/jip7.rs) check launch traits, cloned forms and climate entries. |
| StewieGetValue, FakeScriptEvent, InitExtraMiscStat, AuxTimerTimeLeft | [Configuration](../../crates/fnv-game/tests/stewie_modular_inis.rs), [script events](../../crates/fnv-game/tests/jip10.rs), [statistics](../../crates/fnv-game/tests/synthetic.rs) and [timers](../../crates/fnv-game/tests/showoff_aux_timer_frames.rs) cover state changes. |
| GetAnimSequenceFrequency, IsAnimSequencePlaying, GetSoundSourceFile, DeactivateAllHighlightsAlt | [Sequence frequency](../../crates/fnv-game/tests/jip14.rs), [playback](../../crates/fnv-game/tests/small_libs.rs), [sounds](../../crates/fnv-game/tests/cloned_sound_traits.rs) and [highlight tests](../../crates/fnv-game/tests/jg10.rs) check queries and removal. |
| GetCurrentWeather, GetFallTimeElapsed, GetImageSpaceModTrait | [Weather state](../../crates/fnv-game/src/weather.rs), [air time](../../crates/fnv-game/tests/jip8.rs) and [image space tests](../../crates/fnv-game/tests/imagespace_weather_fog_gmst.rs) cover runtime data and overrides. |

### Engine and VM limits

The [reference walker](../../crates/fnv-extender/src/nvse_refs.rs) assumes a five-by-five
exterior grid. [Hosted folder listings](../../crates/fnv-game/src/mod_files.rs)
infer directories from files. [Ground queries](../../engine/nvf-play/src/jip_physics.rs)
can lack material data, and [hit events](../../crates/fnv-game/src/combat.rs)
omit dismemberment, limb explosion and weapon breakage flags.

[Perk queries](../../crates/fnv-extender/src/nvse_gaps.rs) group all entry points
under one type. [Nested synthetic events](../../crates/fnv-extender/src/nvse_jip10.rs)
clear the outer simulation flag. The [VM flag query](../../crates/fnv-script/src/vm/jip.rs)
accepts other record types and [projectile launch](../../engine/nvf-play/src/combat/projectile_launch.rs)
skips flag overrides.

[Sequence queries](../../crates/fnv-extender/src/nvse_jip14.rs) lack actor defaults.
The [statistics page](../../engine/nvf-play/src/pipboy/stats/read.rs) lists built-in
stats only. [Body part highlights](../../crates/fnv-extender/src/nvse_jg10.rs)
lack a renderer consumer. The [image space reader](../../crates/fnv-extender/src/nvse_traits.rs)
reads the first key and lacks authored values for traits 65 through 67.

## Twelfth pass

The 22 remaining commands used by the most plugin entries and the 20 with
the most source references were disjoint. The 42 commands and 12 aliases
account for 244 references. Of the commands, 26 are implemented, 15 are
partial and one is a stub. Across both mod lists the review now covers
58,986 of 59,789 references (98.66%). This measures review coverage,
including known gaps. The other 333 commands account for 803 references.

### Compatibility gaps

| Commands | Evidence |
| --- | --- |
| SetRefName | The [handler](../../crates/fnv-extender/src/nvse_gaps.rs) stores a name in a table with no reader. Mods cannot change displayed names this way. |
| GetKeywordForms, GetRefs | The [keyword scan](../../crates/fnv-extender/src/nvse_gaps.rs) misses inherited clone keywords. The [reference scan](../../crates/fnv-extender/src/nvse_refs.rs) assumes a fixed grid and ignores argument six. |
| UnequipMe, DropAlt | [Unequipping](../../crates/fnv-extender/src/nvse_items.rs) loses stack identity. [Dropping](../../crates/fnv-extender/src/nvse_gaps.rs) ignores list expansion and ownership clearing. |
| HasEffectShader, SetWeatherTraitNumeric | The [shader renderer](../../engine/nvforever/src/effect_shaders.rs) draws more sources than the script query counts. The [sky](../../engine/nvforever/src/sky.rs) applies only the fog overrides. |
| SetGlobalVariable, GetActiveQuest | Direct global writes bypass [hour jump handling](../../crates/fnv-game/src/game.rs). [Automatic quest selection](../../engine/nvf-play/src/pipboy/data.rs) can differ from the script selection. |
| SetProjectileRefSource, SetArmorDT, ForceWeaponJamAnim | [Combat](../../engine/nvf-play/src/combat.rs) updates flying shots only, uses static worn armor values and consumes only player jam requests. |
| SetSoundFlag, SetWeaponFlag, SetQuestItem, SetLeveledListFlags | [Sound flag changes](../../crates/fnv-extender/src/nvse_sound.rs) lack an audio consumer. [Drop Weapon](../../engine/nvf-play/src/tweaks.rs) reads static item flags. [Actor lists](../../engine/nvforever/src/zones.rs) receive only the all-levels bit. |

### Behavior checks

| Commands | Evidence |
| --- | --- |
| GetBipedIconPath, GetCellFlag, GetOwner, GetParentCellOwner, GetEquipmentSlotsMask | [Icons](../../crates/fnv-game/tests/jg5.rs), [cell flags](../../crates/fnv-game/tests/lighting_session.rs), [ownership](../../crates/fnv-game/tests/crime.rs) and [slot overrides](../../crates/fnv-game/tests/armo_overrides.rs). |
| GetWeaponNumProjectiles, GetWeaponIsAutomatic, SetPlayerCurrentAmmoRounds, IsQuestItem, GetProjectileRefWeapon, SetWeaponSound | [Inventory and magazine queries](../../crates/fnv-game/tests/jip8.rs), [live projectile tests](../../crates/fnv-game/tests/jip14.rs) and [sound overrides](../../crates/fnv-game/tests/weapon_sound_overrides.rs). |
| PlayAnimationPath, ForcePlayIdle, SetWheelDisabled, TogglePlayerSneaking, ToggleTeammateKillable, AttachAshPileEx | [Animation paths](../../crates/fnv-game/tests/small_libs.rs), [idles](../../crates/fnv-game/tests/idles.rs), [wheel state](../../crates/fnv-game/tests/jip12.rs), [player state](../../crates/fnv-game/tests/jip8.rs), [teammates](../../crates/fnv-game/tests/unconscious.rs) and [ash piles](../../crates/fnv-game/tests/synthetic.rs). |
| ar_Cat, CallWhile, ClearBit, RefMapArrayDestroy, RefMapArrayErase, Ceil, RefToString | [VM operations](../../crates/fnv-script/tests/w6d_vm_parity.rs), [callbacks](../../crates/fnv-game/tests/synthetic.rs), [map mutations](../../crates/fnv-game/tests/jip8.rs) and [conversions](../../crates/fnv-script/tests/w6d_vm_jip_parity.rs). |
| SetOnControlUpEventHandler, SetOnAuxTimerStopHandler | [Control releases](../../engine/nvf-play/src/player_control_event_tests.rs) and [timer events](../../crates/fnv-game/tests/showoff_aux_timer_frames.rs). |

## Thirteenth pass

The top 22 by plugin entries and top 20 by source references overlap on
three commands. The 39 commands and ten aliases cover 177 references.
Of these commands, 29 are implemented, nine are partial and one is
intentional. The review covers 59,163 of 59,789 references (98.95%).
The 294 remaining commands account for 626 references.

### Compatibility gaps

| Commands | Evidence |
| --- | --- |
| ForceStopIdle, IsAttacking | [Idle handling](../../crates/fnv-extender/src/nvse_plugins.rs) leaves pending loads on a view-specific stop. [Attack checks](../../crates/fnv-extender/src/nvse_gaps.rs) cover only three animation actions. |
| GetAddedItemRefShowOff, GetFormRefs | [OnAdd](../../crates/fnv-game/tests/showoff_on_add.rs) can return a temporary reference shared by stacks. The [form query](../../crates/fnv-extender/src/nvse_gaps.rs) ignores IncludeExteriors. |
| ShowQuantityMenu | The [original probe](../spec-notes/jip-world-12.md) returned 1 on open. The [handler](../../crates/fnv-extender/src/nvse_jip12.rs) returns 0 even when the menu opens. |
| GetAnimationAttributes, SetAnimTextKeys | [Sequence metadata](../../crates/fnv-extender/src/nvse_knvse.rs) reports group -1. [Playback](../../engine/nvforever/src/anim_sounds.rs) uses the script's keys in the engine's own movement and weapon clips, not in special idles, furniture and jump clips. |
| GetProjectileTraitNumeric, SetWeaponProjectile | The [VM](../../crates/fnv-script/src/vm/jip.rs) and [generic setter](../../crates/fnv-extender/src/nvse.rs) skip record type checks. [Launch selection](../../crates/fnv-game/tests/jip7.rs) sees a valid override. |
| GetIsLAA | The [64-bit engine](../../crates/fnv-extender/src/nvse_gaps.rs) deliberately reports large-address support. |

### Other behavior checks

[Script queries](../../crates/fnv-game/tests/jip8.rs) cover plugin names,
axes, angle units, reference maps, list removal and actor and item fields.
[UI tests](../../crates/fnv-game/tests/ui_functions.rs) exercise injection and
component lookup. [Crafting](../../crates/fnv-game/tests/jip12.rs),
[magic effects](../../crates/fnv-game/tests/spell_alch_mgef_overrides.rs),
[destruction stages](../../crates/fnv-game/tests/jip6.rs),
[control locks](../../crates/fnv-game/tests/set_class.rs),
[script variables](../../crates/fnv-game/tests/jip10.rs) and
[string settings](../../crates/fnv-game/tests/string_settings.rs) have separate checks.

## Fourteenth pass

The top 22 by plugin entries and top 20 by source references overlap on
13 commands. The 29 commands and nine aliases cover 127 references.
Of the commands, 19 are implemented and ten are partial. The review
covers 59,290 of 59,789 references (99.17%), including known limitations.
The remaining 265 commands account for 499 references.

### Compatibility gaps

| Commands | Evidence |
| --- | --- |
| SetProjectileExplosion, GetAmmoTraitNumeric | [Projectile launch](../../engine/nvf-play/src/combat/projectile_launch.rs) uses the original explosion. The [VM](../../crates/fnv-script/src/vm/jip.rs) reads matching ammo fields without validating record type. |
| GetMaterialPropertyValue | The [scene mirror](../../engine/nvforever/src/nif_mirror.rs) keeps the first material for each name, so duplicate shapes can return the same values. |
| GetRunSpeed, HoldControl | [Run speeds](../../crates/fnv-extender/src/nvse_jg9.rs) require an engine update. [Simulated holds](../../crates/fnv-game/src/script_input.rs) require a keyboard or mouse binding. |
| IsInCombatWith, IsMusicPlaying | The [queries](../../crates/fnv-extender/src/nvse_gaps.rs) infer player combat from pursuit and cannot distinguish paused music. |
| AuxTimerStop | The [timer lookup](../../crates/fnv-extender/src/nvse_jip2.rs) uses the caller or player even when the script specifies another owner. |
| ListAddArray, PickFromList | [List lookup](../../crates/fnv-game/src/functions/refs.rs) omits inherited members of temporary clones. [Inventory selection](../../crates/fnv-extender/src/nvse_gaps.rs) ignores both search range arguments. |

### Other behavior checks

[Map and inventory tests](../../crates/fnv-game/tests/jip8.rs) exercise typed
values, item selection and case-insensitive local data removal.
[Ownership](../../crates/fnv-game/tests/crime.rs), [script variables](../../crates/fnv-game/tests/jip10.rs),
[mouse buttons](../../crates/fnv-game/src/script_input.rs) and
[ammo fields](../../crates/fnv-game/tests/jip7.rs) have direct assertions.
Additional tests cover [string and array operations](../../crates/fnv-script/tests/w6d_vm_parity.rs),
[perk functions](../../crates/fnv-game/tests/lutana3.rs), [recipe outputs](../../crates/fnv-game/tests/lutana.rs),
[climate and image spaces](../../crates/fnv-game/tests/worldspace_climate_imagespace.rs),
[weapon sounds](../../crates/fnv-game/tests/weapon_sound_overrides.rs),
[model scale](../../crates/fnv-game/tests/nif_player_models.rs),
[limb requests](../../crates/fnv-game/tests/jip14.rs) and
[list insertion](../../crates/fnv-extender/src/w6d11_listaddarray_tests.rs).

## Fifteenth pass

The final pass reviewed the remaining 265 unreviewed commands and 56 aliases,
covering the last 499 source references. Of these 265 commands, 198 are
implemented, 65 are partial and two remain in review (`SetAngleEx` and
`RunScript`).

All 793 originally unreviewed scanned commands (59,789 of 59,789 references,
100.00%) are now classified, with zero unreviewed scan rows remaining. Across
the full modlist scan of 816 commands and 59,979 references (including the 23
commands already assessed before these passes), 613 are implemented (49,482
references), 186 are partial (10,294 references), nine are stubs (125
references), seven remain in review (75 references) and one is intentional
(3 references). Outside the modlist scan, 2,352 registry spellings remain
unreviewed.

### Compatibility gaps

| Commands | Evidence |
| --- | --- |
| SetHotkey, ClearHotkey, SaveHotkeys | The [script hotkey table](../../crates/fnv-extender/src/nvse_lu2.rs) and [clear handler](../../crates/fnv-extender/src/nvse_other.rs) are separate from live Pip-Boy hotkey wheel bindings. |
| ListAddList, ListReplaceForm, ListReplaceNthForm | [List helpers](../../crates/fnv-extender/src/nvse_plugins.rs) and [replacement handlers](../../crates/fnv-extender/src/nvse_misc.rs) lose inherited members on untouched temporary list clones. |
| DropMeAlt, RemoveMeIR, EquipItemData, SetEquippedData | [Drop](../../crates/fnv-extender/src/nvse_jip3.rs) ignores `clearOwnership`; [removal transfers](../../crates/fnv-extender/src/nvse_items.rs) drop stack metadata; [equipment helpers](../../crates/fnv-extender/src/nvse_lu3.rs) ignore `noMessage` and have edge-case limits. |
| SetCurrentAmmoRounds, IsAiming, IsBlockingOrAiming | [Magazine updates](../../crates/fnv-extender/src/nvse_gaps.rs) and [aiming queries](../../crates/fnv-extender/src/nvse_plugins.rs) apply only to the player and ignore other actors. |
| HighlightBodyPartAlt, SetNPCHeight, SetBaseForm, SetTerminalUIModel | [Body highlights](../../crates/fnv-extender/src/nvse_jg10.rs), [NPC height](../../crates/fnv-extender/src/nvse_plugins.rs), [base swaps](../../crates/fnv-extender/src/nvse_lu3.rs) and [terminal UI models](../../crates/fnv-extender/src/nvse_ttw.rs) update script state without updating the renderer. |
| SetStickDisabled, ReleaseButton | [Gamepad state](../../crates/fnv-extender/src/nvse_jip2.rs) changes script-visible flags without suppressing or driving real controller actions. |
| SetJohnnyOnSettingsUpdateEventHandler, SetJohnnyOnRadioPostSoundAttachEventHandler, SetOnProcessLevelChangeEventHandler | [JG8 handlers](../../crates/fnv-extender/src/nvse_jg8.rs) register settings and radio callbacks that the engine never fires, and process-level events only report level 0 and 3 transitions. |
| SetNthDefaultForm, SetArmorAudioTemplate, SetImpactDataModel, SetImpactDataSetForm, SetWeaponShellCasingModel, SetWeaponAttackAnimation, SetRecipeSubcategory, SetIdleLoopTimes | Session overrides in [nvse_other](../../crates/fnv-extender/src/nvse_other.rs), [nvse_gaps](../../crates/fnv-extender/src/nvse_gaps.rs), [nvse](../../crates/fnv-extender/src/nvse.rs), [nvse_plugins](../../crates/fnv-extender/src/nvse_plugins.rs) and [nvse_jip8](../../crates/fnv-extender/src/nvse_jip8.rs) update getters while engine consumers keep authored records. |
| GetExplosionFlag, GetExplosionTraitForm, GetExplosionTraitNumeric, GetImpactDataSet | [VM readers](../../crates/fnv-script/src/vm/jip.rs) read matching subrecords without validating the form type. |
| SetAngleEx, RunScript | [Camera heading](../../engine/nvf-play/src/script.rs) leaves player pitch unapplied pending verification; [RunScript](../../crates/fnv-extender/src/nvse_other.rs) non-function behavior remains unverified against the original. |

### Other behavior checks

[Inventory, velocity, menu toggle, map strings and math tests](../../crates/fnv-game/tests/jip8.rs)
and [quest and challenge completion handler tests](../../crates/fnv-game/tests/jg8.rs)
exercise newly added assertions for this pass. Existing suites cover
[explosion overrides](../../crates/fnv-game/tests/explosion_overrides.rs),
[persistence saves](../../crates/fnv-game/tests/nvse_stubs_batch2/setpersistent_save.rs),
[UI injection](../../crates/fnv-game/tests/ui_functions.rs),
[physics and angles](../../crates/fnv-game/tests/jip13.rs),
[projectiles](../../crates/fnv-game/tests/jip14.rs),
[text input and crafting menus](../../crates/fnv-game/tests/jip12.rs),
[fall time and combat queries](../../crates/fnv-game/tests/jip11.rs) and
[input and VM parity](../../crates/fnv-script/tests/w6d_vm_parity.rs).

## Full-registry audit (remaining 2,352 spellings)

After completing 100% of the modlist scan, the remaining 2,352 unscanned
`unreviewed` spellings in `crates/fnv-game/data/extender_registry.tsv` were
grouped by owner into 63 batches and audited directly against their Rust
handlers, engine consumers, tests and spec notes:

- **1,169** `implemented`
- **753** `partial`
- **365** `review`
- **43** `stub`
- **22** `intentional`

After #8563, `ysigettagtrait` joins the reviewed spellings. The test
`ysi_get_tag_trait_resolves_quick_loot_forms_and_receivers` in
`ysi_filename_source.rs` covers the empty-string fallback for missing icons.

### Follow-up review of the 383 uncertain spellings

Of the 383 spellings, 26 moved to `implemented`, 13 to `partial`, nine to
`stub` and two to `intentional`. The other 333 needed more evidence at that point.
These changes describe existing handlers and leave dispatch unchanged.

The first seven were the commands used by the Talon and VNV scan.
`Update3D`, `RefreshCurrentClimate` and `StopSoundAlt` return zero without
performing the requested action. The original sound probe checked playback
only on the same tick. `SetAngleEx` omits player camera pitch,
`SetMaterialPropertyValue` misses separately spawned body meshes, and
`RunScript` bypasses session script overrides. For `ListRemoveNthForm`,
the original probes confirmed that negative indices remove an item but
did not establish which position they select.

### Nuclear Sunset follow-up

Nuclear Sunset 1.0.2.2 profile A contained 252 plugins. The plugin scan
flagged 40 entries from the 333 still under review. A separate search of
783 loose NVSE scripts added 22 candidates. Counts describe source references,
not execution. Three compiled units using extender opcodes lacked source.
The scanner groups aliases under canonical names. For example, Sweet Scarcity
used `SetSeenDataEventHandler` and the scanner counted it under
`SetJohnnySeenDataEventHandler`. The 62 entries include both names.

Four entries moved to `implemented`, six to `partial` and 52 remain in
review. The new tests cover marker names, furniture use, arcsine clamping,
inherited UI coordinates, light offsets and list iteration after edits.
They exercise NVForever. Original-game comparisons rely on existing probes.

After review, six spellings returned to `review`: the four unprobed NX aliases,
`IsAmmoEquipped` and `GetAngularVelocityAlt`. This leaves 54 reclassified and
329 awaiting evidence. The table below records the earlier scan before those
corrections and subsequent changes on main.

The table counts registry spellings separately from the October Talon and
VNV scan. Nuclear Sunset is excluded from those two scan columns.

| Status | Registry spellings | Scanned commands | Source references |
| --- | ---: | ---: | ---: |
| `implemented` | 1,965 | 615 | 49,572 |
| `partial` | 1,040 | 187 | 10,228 |
| `review` | 323 | 1 | 9 |
| `stub` | 199 | 12 | 167 |
| `intentional` | 100 | 1 | 3 |
| `source-text` | 2 | 0 | 0 |
| `unreviewed` | 0 | 0 | 0 |
| **Total** | **3,629** | **816** | **59,979** |
