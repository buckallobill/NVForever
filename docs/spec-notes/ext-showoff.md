# ShowOff events, explosion damage, aux timer stops and the jam animation

Plain-language notes for `crates/fnv-extender/src/nvse_showoff.rs`. Sources: the GECK wiki
pages of each function [documented] and the showoff1 probe set run in the original game on
2026-10-27 [observed] (`tools/capture/jip_probes.py`; goldens stay private). The ShowOff event
pages are absent from the wiki dump. For events tested by showoff1, both the
zero-argument and two-reference handlers ran. Later probes are cited separately.

## 1. ShowOff:OnAdd and GetAddedItemRefShowOff

- The event fires when an item reaches a container. With a stimpak AddItem'd to the player,
  a two-argument handler got the item's base form (type 47) first and the player second; a
  handler taking no arguments ran as well [observed].
- Inside the handler, the calling reference (`GetSelfAlt` / `ThisAlt`) is the physical
  world item reference when the item was picked up directly from the game world, and `0`
  (null) when added via `AddItem` or an inventory transfer [documented: GECK wiki
  [ShowOff:OnAdd](https://geckwiki.com/index.php?title=ShowOff:OnAdd), "May be null if a
  world item wasn't picked up directly from the environment"; no ShowOff DLL or source
  consulted].
- Inside the handler, `GetAddedItemRefShowOff` gives a reference whose base is the stimpak
  [observed: IsReference 1, base type 47]; the page says a world item reference or an
  inventory reference [documented: ShowOff:OnAdd, "Contains either a world item ref or an
  InventoryRef"]. NVForever gives the picked-up world reference on direct world pickup
  (`Game::run_default_activation` `Outcome::PickedUp`) and an inventory reference to the
  item in the container otherwise. Outside a handler it gives none.
- NVForever fires it wherever its script OnAdd block would run for an item reaching a
  container (AddItem and its variants, RemoveAllItems into a container, picking up).

## 2. ShowOff:OnExplosionHit and the explosion's damage

- The event fires when an explosion's blast reaches an actor, before the damage lands.
  - Earlier capture (`showoff1`): a MineFragExplosion (`FalloutNV.esm` `0x0007078B`)
    placed at the player gave a two-argument handler the player first and none second
    [observed: showoff1].
  - Clean-room probe `[observed 2026-11-24: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 +
    ShowOffNVSE 184 + JIP LN 57.30, 10 official base masters, GSDocMitchellHouse
    (0x00103DF9), isolated staging copy, committed probe w6t2_01_showoff_on_explosion_hit
    (tools/capture/nvse/catalogs/wave6c_showoff_on_explosion_hit.json):
    Player.PlaceAtMe 0x0007078B 1 ->
    PROBE|w6t2_01_showoff_on_explosion_hit|reg=1,n=1,selfIsP=0,tSelf=81,tBase=81,base=0007078B,hitIsP=1,src=00000014,dmg=100.0;
    no DLL or source consulted]`: the calling reference (`GetSelfAlt`) is the live
    explosion reference (type 81 `EXPL`, `GetBaseObject` = `0x0007078B`, not the hit
    actor), argument 1 is the hit actor (`Player`), and argument 2 is the source actor
    (`Player` `0x00000014` when placed on the player; `0` when there is no source actor
    [observed: showoff1]).
- `GetExplosionHitDamage` read 100 inside the handler; after `SetExplosionHitDamage 5` the
  player lost 5 Health [observed]. Both are unusable outside the event [documented].
  Inside a `ShowOff:OnExplosionHit` handler, `GetExplosionHitDamage` reads pre-armor damage
  (`100.0` even with `DT = 50`, where the player loses `75.0` Health, and
  `SetExplosionHitDamage 30` yields `9.0` Health loss after armor DT), with `rad=192.0`
  and `srcP=0`, while outside the handler `GetExplosionHitDamage` returns **`-1.0`**
  [observed: 2026-11-24, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184,
  `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters,
  `tools/capture/nvse/catalogs/wave6d1_get_explosion_hit_damage_outside.json` probe
  `w6d1_18_on_explosion_hit_armor_dt`:
  `PROBE|w6d1_18_on_explosion_hit_armor_dt|dt50(dmg=100.0,loss=75.0)|set30(dmg=100.0,loss=9.0)|rad=192.0,srcP=0,out=-1.0`;
  no binary, DLL, PDB, or third-party source consulted]. Outside the handler, NVForever
  ignores `SetExplosionHitDamage` [documented: unusable outside the event; design: no-op].
- NVForever asks for the damage in the engine's blast loop (`Game::explosion_hit_with_context`,
  passing the live `expl_ref` as calling reference and `cause.map(|c| c.actor).or(source)` as
  the source actor argument, including the caller ref forwarded by `PlaceAtMe` via
  `CombatRequest::Explode { source }` without fabricating a weapon `Cause`), before armour is
  taken off, and deals what the handlers leave, matching the observed pre-armor DT behavior.

## 2a. ShowOff:OnProjectileImpact, ShowOff:OnPreProjectileExplode and ShowOff:OnExplosionHitAnyRef

Forced Entry (a Nuclear Sunset mod) registers all three in its game-mode quest; its gun
and explosive lock damage runs from them. NVForever accepted the registrations but
dispatched none of the three, so a lock shot or blown up kept its health (the reason for
this section).

- **`ShowOff:OnProjectileImpact`** [documented: GECK wiki ShowOff:OnProjectileImpact,
  ShowOff 1.50]: runs whenever a projectile hits something, the terrain included. The
  calling reference (`GetSelf`/`GetSelfAlt`) is the projectile; the arguments are the
  projectile's owner, its source weapon (base form) and the reference it hit (the same as
  `GetProjectileRefImpactRef`, which may be invalid). Filters go by argument index
  (`1::SunnyREF 3::Player`). Handlers set with `SetEventHandlerAlt` are flushed on load.
  - NVForever runs it from `Game::projectile_impact`, right after JIP's
    projectile-impact event, while the shot's reference is still there (its damage readable
    with `GetProjectileRefDamage`) [hypothesis: JIP's before ShowOff's]. The impacted
    reference is `0` for the terrain or anything not placed.
- **`ShowOff:OnProjectileCreate`** and **`ShowOff:OnProjectileDestroy`** [documented: GECK
  wiki, their pages, ShowOff 1.50]: run when a projectile is created and when it is about
  to be destroyed. The calling reference is the projectile; the arguments are its source
  actor and its source weapon (base form). Filters: `0::` the projectile's type, `1::` (or
  `"first"::`) the owner. Flushed on load.
  - NVForever runs the first from `Game::projectile_fired`, for each projectile of a shot,
    after `ShowOff:OnFireWeapon` [hypothesis: the order], and the second from
    `Game::projectile_gone` and `retire_deleted_projectile` while the shot's getters still
    read (#10037).
  - `PlaceAtMe` also runs `OnProjectileCreate` without an owner [documented: GECK
    wiki ShowOff:OnProjectileCreate]. NVForever raises it once per placed `PROJ`
    reference with owner and weapon both `0` [design]. `MarkForDelete` raises
    `OnProjectileDestroy` with the same arguments before deleting a live non-shot
    `PROJ` reference [design]. `Disable` is reversible. Creation through
    `PlaceAtReticle` remains unprobed and does not raise the event.
- **`ShowOff:OnPreProjectileExplode`** [documented: GECK wiki
  ShowOff:OnPreProjectileExplode, ShowOff 1.70]: runs when a projectile is about to
  explode. The calling reference is the projectile; the arguments are its owner and
  `bIsDetonationNotPrevented` (`0` once an earlier handler prevented it). A handler's
  `SetFunctionValue 0` prevents the explosion, one handler being enough. Filters:
  `0::` the projectile's type (e.g. `0::GrenadeFragProjectile`), `2::` the flag, and
  `"priority"::`. The page says a prevented grenade is held a frame and asked again, and a
  prevented lobbed projectile (e.g. a 40mm grenade) is cleaned up.
  - NVForever asks it (`Game::pre_projectile_explode`, the shared cancellable
    `dispatch_pre_event`) for a shot that goes off in flight, before its reference goes,
    for a shot set off by `DetonatePlacedExplosives`, and for a placed charge set off the
    same way (a projectile at rest in the original [hypothesis]). A prevented blast is
    dropped; the shot has already stopped, so it is not held to be asked again [design].
    A prevented placed charge stays where it is [design]. An impact grenade's step can
    report its Hit before its Explode; the Hit hands the shot's reference to the pending
    hit, so the event uses the reference the shot had before that step [design].
- **`IsWeaponRanged` on an item reference.** Forced Entry's projectile roll calls
  `rWeaponInvRef.IsWeaponRanged` on `Player.GetEquippedItemRef 5`. NVForever read a calling
  reference only as an actor (its equipped weapon), so an inventory reference read 0 and
  the roll gave no damage. It now reads an
  item reference, given or calling, as its base weapon, as `GetDamage` and
  `GetWeaponType` do [design].
- **`ShowOff:OnExplosionHitAnyRef`** [documented: GECK wiki ShowOff:OnExplosionHitAnyRef,
  ShowOff 1.80]: runs whenever an explosion hits any reference, before the damage is
  applied. The calling reference (`GetSelf`/`ThisAlt`) is the explosion; the arguments are
  the reference hit and the source actor. `GetExplosionHitDamage` /
  `SetExplosionHitDamage` work inside it, and a changed damage carries on to later
  handlers. The page documents no filters.
  - NVForever runs it for each actor the blast reaches, after `ShowOff:OnExplosionHit` and
    with that event's damage [hypothesis: the order], and, only when a handler is
    registered, for every other reference whose collision overlaps the blast's sphere
    (`refs_near` in `engine/nvf-play/src/combat.rs`, as destructibles are found), with the
    blast's damage at that distance. A destructible takes the damage the handlers leave.
    The emitting destructible and the explosion's own reference are left out [design].

## 3. SetOnAuxTimerStopHandler

- `SetOnAuxTimerStopHandler 1/0 handler timerName [owner]` adds or removes a handler for an
  aux timer of an owner, the player when none is given; the handler gets the timer's name
  and its owner [documented].
- It runs when the timer runs out: a 0.1 second timer had run out within 30 frames, its time
  left read -1 (gone) and the handler had run once, with the player as owner [observed]. It
  runs again on `AuxTimerStop name 1` [observed]; AuxTimerStop fires the event only when its
  fireEvent argument is non-0 [documented].
- Registration and removal via `SetOnAuxTimerStopHandler` take effect on the next frame
  (stopping in the same frame as registration does not fire; stopping on the next frame
  fires; stopping in the same frame as removal still fires), and both Start and Stop
  handlers execute with null calling reference (`GetSelfAlt == 0`) [observed: 2026-11-24,
  Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, `GSDocMitchellHouse`
  (`0x00103DF9`), 10 official base masters,
  `tools/capture/nvse/catalogs/wave6d1_aux_timer_stop_deferred_and_self.json` probes
  `w6d1p3_27_aux_timer_stop` (`same=0,noev=0,next=1,remSame=1|nm=[sNm],ownP=1,s0=1,sP=0`)
  and `w6d1p3_28_aux_timer_start_and_clear` (`st(n=1,nm=[sNm],s0=1,sP=0)`); no binary,
  DLL, PDB, or third-party source consulted]. Update handlers likewise pass `None` as the
  calling reference [hypothesis].
- NVForever checks the running timers each frame and erases and reports the ones whose time
  is up. Before this, a timer whose time was up stayed with 0 seconds left.

## 4. ForceWeaponJamAnim

- It returned 0 with the 10mm pistol away and 1 with it drawn [observed: showoff1].
  `IsAnimPlayingEx 4` (reload) never read 1 over the 60 frames after [observed: showoff1],
  so the jam is not a reload as that function counts them.
- A weapon without a jam animation gives 0 [documented: GECK wiki
  [ForceWeaponJamAnim](https://geckwiki.com/index.php?title=ForceWeaponJamAnim), the .357
  Magnum Revolver cannot jam], and calling it interrupts the actor's current hand action
  (such as canceling an active reload and replacing it with the jam animation)
  [documented: ForceWeaponJamAnim].
- Live probes `[observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE Plugin
  184, 2026-11-23/24, GSDocMitchellHouse (0x00103DF9), 10 official base masters, clean-room
  script probes w1_3632_onfireweapon_and_forcejam, so_34_force_weapon_jam_revolver, and
  w4d_08_forcejam_melee_god_nonactor (tools/capture/nvse/catalogs/wave4d_extenders.json,
  #3679); no DLL or source consulted]` confirmed:
  - Drawn 10mm pistol (`Weap10mmPistol` `0x0000434F`, `jam_time = 1.4`) returns **`1`**
    both normally and under `ToggleGodMode` (`w4d_08_forcejam_melee_god_nonactor`:
    `tgm10mm(ret=1,act=9)`); immediately afterward, `GetAnimAction` reads **`9`** (not
    `13`), `IsAnimPlayingEx 4` remains **`0`**, and calling `ForceWeaponJamAnim` again
    while already jamming returns **`1`** (`w1_3632_onfireweapon_and_forcejam`:
    `Player.ForceWeaponJamAnim` with holstered/drawn 10mm, Baseball Bat `0x0000421C`, and
    unarmed fists; `ForceJamAnim` is the wiki-documented alias [documented: GECK wiki
    ForceWeaponJamAnim]).
  - Drawn `.357 Magnum Revolver` (`WeapNV357Revolver` `0x0008F216`, `jam_time = 0.0`,
    `so_34_force_weapon_jam_revolver`: `AddItem` + `EquipItem` + draw `.357` vs `10mm`),
    holstered 10mm pistol, drawn Baseball Bat (melee, `w4d_08_forcejam_melee_god_nonactor`:
    `melee(ret=0,act=0)`), drawn Fists (unarmed), and non-actor static references (door
    `0x103E61`, `w4d_08_forcejam_melee_god_nonactor`: `door=0`) return **`0`**.
- NVForever checks that the actor is alive, has its weapon drawn, and has an equipped gun
  (`DNAM/animation_type` in `3..=9`) with finite `DNAM/jam_time > 0` (`GetWeaponAnimJamTime`;
  honoring session overrides and `TempCloneForm` clones) [observed: FalloutNV.esm WEAP
  DNAM `Weap10mmPistol` `jam_time = 1.4` vs `WeapNV357Revolver` `jam_time = 0.0`;
  hypothesis: using `animation_type` `3..=9` + `DNAM/jam_time > 0` as the rules-side
  availability gate without probing BSA `.kf` presence].
- On success, `ForceWeaponJamAnim` / `ForceJamAnim` queues the actor (deduplicated per
  frame, capped at 64 entries for headless runs [design]) for `nvf_play::combat::fire`
  (`Game::take_force_jam_requests`). For the player, `nvf_play::combat::fire` interrupts
  any active reload or attack phase via `Cycle::jam` and increments `WeaponAnim::jams`
  (which `nvforever::player_body` plays on the reload layer, interrupting any active reload
  clip) while reporting `AnimAction::Jam` (code `9` for `GetAnimAction`, `IsAnimPlayingEx 4`
  remains `0`, `GetSequenceAnimGroup 4` reads `200` `JamA`, and JIP's
  `SetOnReloadWeaponEventHandler` fires on jam entry [observed 2026-11-24: Fallout: New
  Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528 + ShowOffNVSE 184,
  10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room
  staging copy, committed probe `w6t2_14_jip_on_reload_and_seq_anim_group`
  (`tools/capture/nvse/catalogs/wave6c_jip_on_reload_and_seq_group.json`):
  `PROBE|w6t2_14_jip_on_reload_and_seq_anim_group|fj=1,relHit=1,s0=0,s4(pre=24,t0=200,t1=200,cb=200)`;
  no DLL or source consulted]; generalizing `Phase::Jammed -> AnimAction::Jam` (`9` instead
  of `13`) to natural vanilla weapon-condition jams is [hypothesis]).
  `ForceWeaponJamAnim` also enters `AnimAction::Jam` synchronously so immediate script
  queries (`t0=200`) and the `SetOnReloadWeaponEventHandler` callback (`cb=200`) see the
  jam state without double-firing when `nvf-play` syncs `AnimAction::Jam` [design].
  Repeated calls while `Cycle::jammed` is already true return `1` without restarting the
  active jam timer [design]. NPC jam animation playback remains [not built] (`nvf-play`
  models `Cycle` for the player only). No ShowOff DLL or source code was consulted.

## 5. The 2026-10-30 batch (#1010, `nvse_showoff2.rs`)

Checked in the original game with the probe set `showoff2` (`tools/capture/jip_probes.py`,
lab `L5.ext.showoff2`): 49 of 50 rows match.

| Function | NVForever |
|---|---|
| GetEquippedWeapon | the equipped weapon's base, Fists (000001F4) when none [documented] |
| IsEquippedWeaponMelee, IsEquippedWeaponRanged, IsWeaponMelee `[weapon]` | melee is a weapon type (DNAM animation type) of 2 or below [documented: "type is <= 2"]; with no weapon, melee 1 and ranged 0 [documented] |
| GetItemCanHaveHealth `[item]` | a weapon or armor [documented] |
| IsLimbCrippled `[limb] [threshold]`, GetCrippledLimbsAsBitMask `[threshold]`, GetNumCrippledLimbs `[threshold]` | a limb's condition at or below the threshold (0); limbs head 0 … brain 6, bits head 1 … brain 64; -1 or none any limb, while out-of-range limb indices including `7` and `-2` return `0` [documented; observed: DamageAV 200 on the left leg gives 16, 1, 1; 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE Plugin 184 + JIP LN NVSE 57.30 (5730), 10 official base masters, read-only `PrintToConsole` probe `w6d12_39_showoff_limb_crippled_bitmask_count_and_thresholds` (`tools/capture/nvse/catalogs/wave6d12_magic_effects_explosions_proj.json`): `init(m=0,c=0,any=0)\|bits(1,2,4,8,16,32,64)\|hd(i0=1,any=1,o7=0,m2=0,dmg=100)\|thr(t24=0,t25=1,t26=1,m50=3,c50=2)`; no DLL or source consulted] |
| GetActorValueDamage (GetAVDamage) `av` | the damage, no more than the value had [observed: DamageAV 200 on a limb of 100 reads 100] |
| GetActorValueName (GetAVName) `code` | the script name: 1 Confidence, 25 PerceptionCondition, 76 DamageThreshold, no spaces [observed]. The game compiles the code only in parentheses, as the page's example has it |
| GetAmmoName `[type] [ammo]`, SetAmmoName `name [type] [ammo]` | 0 FULL, 1 ONAM (the short name), 2 QNAM (the abbreviation) [documented: the page; xEdit AMMO]; a name the record lacks reads "<no name>" [observed: 10mm's abbreviation] |
| GetIngestibleConsumeSound `[aid]`, SetIngestibleConsumeSound `sound [aid]` | ENIT's consume sound [observed: the stimpak's 000296B9]; the setter requires a `SOUN` sound form and `ALCH` target, returning `1` when updated and `0` unchanged for non-`SOUN`, null, or non-`ALCH` inputs [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE Plugin 184 + JIP LN NVSE 57.30 (5730), 10 official base masters, read-only `PrintToConsole` probe `w6d12_07_addiction_chance_effect_and_consume_sound_edges` (`tools/capture/nvse/catalogs/wave6d12_magic_effects_explosions_proj.json`): `ch(o=0.10,c0=0.10,c1=0.50,c2=-0.50,c3=50.00,o1=0.10,bad=0.00)|eff(o=00033066,c0=00033066,c1=00033067,bad=00000000,nul=00000000,o1=00033066)|snd(o=000211D0,c0=000211D0,s1=1:0000012C,bad=0:0000012C,nul=0:0000012C,nonA=0,o1=000211D0)`; no DLL or source consulted]; routed through `Game::ingestible_def` with `TempCloneForm` `ALCH` support [design] |
| GetCreatureFootWeight, GetCreatureTurningSpeed `[creature]` | WNAM, TNAM; -1 for no creature [documented; observed: the dog 1 and 90, Doc -1] |
| SetCreatureFootWeight, SetCreatureTurningSpeed, SetCreatureBaseScale, SetCreatureReach `value [creature]` | WNAM, TNAM, BNAM, RNAM for the session; refused below 0; 1 when set [documented; observed: turning speed 45 read back, -1 refused] |
| GetCellEncounterZone (GetCellZone) `cell` | the cell's zone [documented; observed: Doc's house none] |
| GetZoneRespawns `zone` | not "Never Resets", reading saved `SetZoneRespawns` and session `SetZoneFlag` overrides through `Game::zone` [documented; observed: Vault 11 0, Hoover Dam 1; observed: 2026-11-24, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json` probe `w6d1_39_showoff_levelup_early_exit_and_spell_usage`: `zone(0,1,0)` confirming live `SetZoneFlag`/`SetZoneRespawns` toggle readback; no DLL, PDB, or third-party source consulted] |
| IsBaseForm `form`, IsReferenceCloned, IsActorAlt `[form]` | `IsBaseForm` returns `1` for authored base forms (`WEAP`, `NPC_`, `CELL`, `WRLD`, `QUST`, `FACT`, `FLST`) and `TempCloneForm` `0xFF` base forms, and `0` for `Player`, `DocMitchellRef`, and doors [observed: 2026-11-24, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d1_is_base_form_tempclone.json` probe `w6d1_35_showoff_is_base_form_and_fade_state`: `base(w=1,cl=1,n=1,ce=1,wr=1,qu=1,fa=1,fl=1,doc=0,pc=0,dr=0)`; no DLL, PDB, or third-party source consulted]; `0xFF` `PlaceAtMe` placed references and temporary inventory references are also rejected [documented: IsBaseForm, a valid base form; design: check `world.placed`, `temp_item`, and `clones`]; `IsReferenceCloned` is a reference made in play (`0xFF`); `IsActorAlt` is an NPC or creature [documented] |
| ModNumericGameSetting `setting by` | the setting changed by the amount; 0 for no such setting [documented; observed: fMoveRunMult 4 + 1 = 5] |
| GetShowOffDebugMode, SetShowOffDebugMode | the switch kept; nothing more is printed |

The one row that differs is not ShowOff's: a `string_var` given to SetAmmoName's name
reached it as the variable's name, "sText", in the game [observed: showoff2
ammoname.restore], as SetUIStringAlt's `%z` did in gaps1. The game's runtime compiler
seems to pass a string variable's name where a parameter takes literal text [hypothesis];
NVForever passes the value. A third case: SetWeaponWorldModelPath given a `string_var` set
the path to the variable's name, "sSave" [observed: jg1, before the step was changed to a
literal].

## 6. The 2026-11-06 batch (#1010, `nvse_showoff3.rs`)

From the pages [documented], then checked in the original on 2026-11-08 with the
`showoff3` probe set (`tools/capture/jip_probes.py`, the airport save; lab scenario
L5.ext.showoff3), settled values tagged [observed: showoff3 <row>]; the census drops from
111 ShowOff functions to 73. Tests: `crates/fnv-game/tests/showoff3.rs` on a synthetic
plugin. None of the remaining ShowOff functions is called by the owner's two mod lists
(`docs/handoff/modlist-function-counts.json`: RemoveAllItemsShowOff once, the rest never),
so the batch was chosen by how well the pages describe a function and whether NVForever
has the system it reads.

Headless on FalloutNV.esm (`fnvtool script run`, new game, 2026-11-06) [observed]: the
player starts with the slots 64 + 8 taken (the Pip-Boy, non-playable) and no playable item
(GetEquippedItems 0 entries, with mask 64 one); with the 10mm pistol equipped the mask is
104 and GetBaseEquippedWeight 3; GetCalculatedMaxCarryWeight 200; TopicInfoGetResponseStrings
on 000E8911 gives the three texts the page's example lists, the first one word for word.

| Function (aliases) | NVForever |
|---|---|
| GetEquippedItems, GetEquippedItemRefs `[mask]` | the equipped items, bases or inventory references, each once. No mask: every playable item in a slot; slot bits 0–19 (GetEquippedObject's slots): the items in those slots, playable or not [documented: the pages' examples]. The mask's further filters are on a template the export lacks; bit 20 alone or with the weapon bit picks nothing [observed: showoff3 so3.items.bit20, .bit20.weapon]; items without a slot (ammo) do not count [observed: 2026-11-24, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json` probe `w6d1p3_30_unequip_items_trigger`: `eq(1,0,m5=1,m20=0,bm=104,wr=1,ir=1)\|un0(0,1)\|un1(0,1)`; no DLL, PDB, or third-party source consulted]. Listed by their lowest slot: the Vault 21 jumpsuit (upper body), the Pip-Boy glove (left hand), the Pip-Boy [observed: showoff3 so3.items.allslots]. The other equipped rows differ from the headless run by what the save wears only (the jumpsuit; no weapon in either) [observed: so3.items.*, bitmask, broken, weight.*] |
| GetEquippedItemsAsBitMask (GetOccupiedEquipSlots) | the slots taken, non-playable items too [documented]: a weapon slot 5, armour its BMDT biped flags |
| GetNumBrokenEquippedItems (GetNumBrokenEq) `[healthPerc] [mask]` | weapons and armour at or below the health percentage, 0 by default [documented] |
| GetBaseEquippedWeight, GetCalculatedEquippedWeight `[minWeight] [mask]` | the base weights; the weights after Modify Light Items, Adjust Heavy Weapon Weight, the weapon's Decrease Weight mods, and the carrier's weightless tweaks (`WeightRules::effective_unit`, the inventory's own rules) [documented; design: docs/design/tweaks.md]. `minWeight` is inclusive (`>=`) and compares against the calculated (Pack Rat-reduced) weight [observed: 2026-11-24, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json` probe `w6d1_31_showoff_equipped_weight_minweight`: `w=1.00\|base(0=1.00,eq=1.00,gt=0.00)\|calc(pre=1.00,0=0.50,half=0.50,mid=0.00,full=0.00)`; no DLL, PDB, or third-party source consulted] |
| GetCalculatedMaxCarryWeight | Carry Weight with the Get Max Carry Weight perks [documented] |
| UnequipItems `[mask] [noEquip] [hideMessage] [triggerOnUnequip]` | UnequipItem on each picked item [documented]; `OnActorUnequip` fires for both `triggerOnUnequip = 0` and `1` [observed: 2026-11-24, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json` probe `w6d1p3_30_unequip_items_trigger`: `un0(0,1)\|un1(0,1)`; no DLL, PDB, or third-party source consulted] |
| GetEquippedWeaponRef, GetEquippedItemRefForItem `itemOrList` | the weapon, or the item or the first worn item of a form list, as an inventory reference; 0 with none [documented] |
| SetRandomizerSeed (SetSeed) `[seed]`, SetSeedUsingForm (SetFormSeed) `[form]`, GetRandomizerSeed (GetSeed), RandSeeded (GenerateSeededRandomNumber) `min max`, GetRandomPercentSeeded, AdvanceSeed `n` | one seed per calling plugin; the default 5489; -1 with no seed; min..=max both included, -1 for min above max; 1–100; AdvanceSeed 0 with no seed [documented]. The draws are MT19937's (5489 is its published default seed; checked against ISO C++ [rand.predef]'s 10000th output), scaled onto the range as min + floor(x × (max - min + 1) / 2^32), a draw whose product's low 32 bits fall under 2^32 mod (max - min + 1) thrown away for the next (0-1000000000 skips the third output for 5489) [observed: so3.seed.range.wide]: seed 5489 draws 82 14 91 84 13 from 1-100, seed 20 59 89 90 96 90 [observed: showoff3 so3.seed.default, .20.twice, .20.nextframe, .advance, .range.wide, .range.bits]. The same seed repeats its sequence, in one frame and the next [observed: so3.seed.20.twice, .20.nextframe]; SetRandomizerSeed 0 or none is 5489, and a default seed made by a first draw counts as set (AdvanceSeed 1) [observed: so3.seed.0, .noarg, .advance.afterdefault]. Seeds and bounds above 2^31 - 1 are held to it: 4294967295 reads 2147483647 and draws as that seed [observed: so3.seed.big, .range.uint]. SetSeedUsingForm takes only its argument: called on a reference with none it sets 5489 [observed: so3.seed.form.ref, .form.caps 15]. A fractional bound does not compile, in NVForever's runtime compile too (ext-syntax.md §11), and min above max is not probed (the page says the game crashes) [observed: so3.seed.range.fraction] |
| ApplyEasingAlt (EaseAlt) `input code mode` | ApplyEasing's curves by code, 0 sine … 9 bounce [documented; observed: showoff3 so3.ease.0 … .9]; -1 for another code [documented] or a mode other than 0-2 [observed: so3.ease.badmode]; an input outside 0-1 is eased as it is, 1.5 by quad-in 2.25 [observed: so3.ease.outside]. A fractional code (`ApplyEasingAlt 0.5 1.5 0`) does not compile, in NVForever's runtime compile too [observed: so3.ease.badcode; ext-syntax.md §11] |
| GetPosArray | X, Y, Z [documented] |
| IsOutsideMainThread | 0: every script runs on the main thread here |
| ConditionPrint | 1, and a console line naming the reference in NVForever's own words [documented] |
| IsAnimPlayingExCond `category [subType]` | IsAnimPlayingEx [documented] |
| IsJumping | IsInAir: the page marks it broken, it "functions equivalently to IsInAir" [documented]. `rP.IsJumping` did not compile in the original's runtime compiler [observed: showoff3 so3.jumping]: not registered under that name or no calling reference, the one row cannot tell. NVForever keeps compiling it [decision: #2037, the owner's 2026-11-10 ruling to refuse what the original refuses needs a rule the data gives; ext-syntax.md §11] |
| GetNumActorsInRangeFromRef `maxDistance [flags]` | the loaded actors within the distance (3-D, same space); 1 no dead, 2 no Invisibility or Chameleon above 0, 4 only actors in combat the caller detects [documented]. The caller does not count itself [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23/24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only `PrintToConsole` probes; zero writes to game install or Saves), `so_14_actors_in_range_excludes_self` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679, calling `Player.GetNumActorsInRangeFromRef` at radius `1.0`, `5000.0` flag `0`, and `5000.0` flag `1`): `PROBE\|so_14_actors_in_range_excludes_self\|0,1,1`, and `w6t2_08_showoff_equipped_weight_and_ally_temp` (`tools/capture/nvse/catalogs/wave6_t2_observed_matches.json`): `PROBE\|w6t2_08_showoff_equipped_weight_and_ally_temp\|wt(0.0,0.0,0.0,c=0.0)\|rng(10=0,2k=1)\|fac(0,0,0,0)`; zero DLL, PDB, or third-party source consulted] |
| SetIsPCAMurderer `0/1` | the flag IsPCAMurderer reads [documented] |
| GetPCHasSleepWaitOverride, SetPCHasSleepWaitOverride `0/1` | EnableFastTravel's can-wait flag, which the wait menu checks [documented: EnableFastTravel "can modify this canSleepWait override flag"] |
| GetChallengeProgress `challenge` | the progress the challenge system keeps: a non-recurring challenge done stays at its threshold, a recurring one counts again from 0 [documented] |
| GetCalculatedSkillPoints, GetCalculatedPerkPoints `[levelOverride]` (…EarnedPerLevel) | the points of the next level (`level + 1`), or of this one while the level-up menu is open: levelup.md's skill rate with Adjust Gained Skill Points; 1 at a level iLevelsPerPerk divides, else 0 [documented: "can only return 1 or 0"]. A nonzero `levelOverride` likewise evaluates `levelOverride + 1` while the level-up menu is closed: `GetCalculatedPerkPoints 1/2/3/4` returns `1/0/1/0` [observed: Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, 10 official base masters, `b3_so_05_calc_skill_perk_points_and_ini` in Doc Mitchell's house, no DLL or source consulted] |
| SetAllyTemp (SetAllyShowOff), SetEnemyTemp (SetEnemyShowOff) `f1 f2 [flag12 flag21]` | SetAlly's and SetEnemy's reactions, not saved [documented]; they override saved SetAlly / SetEnemy reactions until SetAlly or SetEnemy is called on the pair [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probes `w4c_a05b_faction_combat_reaction` and `w4c_a05c_temp_reaction_flags` (`tools/capture/nvse/catalogs/wave4c_extenders.json`, #3679, toggling `SetEnemyTemp`/`SetAllyTemp` vs `SetEnemy`/`SetAlly` on factions `0x1B2A4` and `0x104C6E` and polling `GetFactionCombatReaction`): `PROBE\|w4c_a05b_faction_combat_reaction\|c0=3,enT=0,alT=3,enP=1,alT_over_enP=3,alP=2,enT_over_alP=0` and `PROBE\|w4c_a05c_temp_reaction_flags\|c0=0,en00=1,al00=2,en11=0,al11=3`, and `w6d1_32_showoff_ally_enemy_temp_precedence` (`tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json`): `init=0,al=2,enT=1,alOver=3,en=1,alT=2,rest=0`; no DLL, PDB, or third-party source consulted] |
| AuxTimerTimeToCountdown `name [owner]` | the time AuxTimerStart gave, -1 when the timer is not running [documented], the name in any case [observed: showoff3 so3.aux.countdown]. The owner argument is a base form: a reference named there stands for its base, so a reference's running timer reads -1 that way and its time when called on the reference [observed: so3.aux.countdown] |
| SetOnAuxTimerStartHandler (SetOnTimerStartHandler), SetOnAuxTimerUpdateHandler (SetOnTimerUpdateHandler) `1/0 handler name [owner]` | the start handlers get the name and the owner on each AuxTimerStart; the update ones, each frame, the name, the owner and the time since the last update (1 for a timer without flag 4), only for timers started with flag 256 [documented; observed: showoff3 so3.aux.update.counts, .frames, a frames timer's time 1]. A handler set or removed takes effect at the next frame: a start in the step that set it runs nothing, a restart a frame later runs it at once, and a restart in the step that removed it still runs it [observed: so3.aux.start.reg, .restart, .remove, .after]. Aux timers started without flag `4` (`flags & 4 == 0`) count frames (`1` per `Game::expire_aux_timers` tick, independent of frame `dt`, freezing while paused and resuming cleanly) while timers with flag `4` (`flags & 4 != 0`, default `7`) count game seconds [documented: GECK Wiki `AuxTimerStart`, ShowOff 1.55, <https://geckwiki.com/index.php?title=AuxTimerStart>, flag bit `4` "Count in Seconds": with it set the timer counts seconds, with it clear it counts frames; design: NVForever's own monotonic `Jip2State::aux_timer_frames` counter, one count per `Game::expire_aux_timers` tick, and NaN countdown taken as 0 so no timer is immortal]; menu-mode pause flags remain [not built: the menu-mode flags]. Permanent aux timers (plain private `"name"` and `_`-prefixed public `"_name"`) persist across `.nvfsave` save/load in `GameSnapshot::aux_timers`, while `*`-prefixed temporary timers (`"*name"`, `"*_name"`) are not saved [documented: GECK Wiki `AuxTimerStart` (ShowOff 1.55, <https://geckwiki.com/index.php?title=AuxTimerStart>) and `Auxiliary Variables` (<https://geckwiki.com/index.php?title=Auxiliary_Variables>), where `*`-prefixed temporary timers do not save with the game and flag bit 3 (`8`) controls auto-removal on load and MainMenu; no ShowOff DLL or source consulted]; [design: `Game::saved_aux_timers` records live remaining time/frames, original countdown, flags, paused state, and originating plugin at `snapshot()`, omitting expired timers (`left <= 0`), and `Game::restore_aux_timers` clears all in-memory timers unconditionally on load and re-anchors restored timers to `Game::time` or `Jip2State::aux_timer_frames` while keeping `#[serde(default)]` backwards compatibility with older `.nvfsave` files; not built: temporary timer session-carry across loads and flag-8 auto-remove-on-load/MainMenu handling] |
| GetRadiationExtraData, SetRadiationExtraData `rads` | XRAD; round-trips on a placed reference (`0.000 -> 12.500`, setter returning `1`) [observed: 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184 + JIP LN 57.30 with the 10 official base masters, clean-room script probe `so_16_radiation_extradata_roundtrip` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3678 / PR #3679), calling `GetRadiationExtraData`, `SetRadiationExtraData 12.5`, `GetRadiationExtraData`, and restoring on `0x00104C0F`: `0.000,1,12.500`; no DLL or source consulted]; a set level reaches all radiation consumers (`Game::radiation_markers_in`, using `SetRadius` if set; a reference with no positive XRDS radius gives nothing) [documented]; carried across same-run loads in `Game::Session` and not saved [hypothesis; not built: saving] |
| ModNumericINISetting `setting by` | GetNumericINISetting plus the amount, set back; 0 for no such setting [documented] |
| TopicInfoGetResponseStrings `info` | the response texts in order [documented; observed: showoff3 so3.responses.caravan, three of 144, 120 and 90 characters]; no array (ar_Size -1) for a form that is not a line [observed: so3.responses.stimpak] |

### Top-15 Real-Mod Review Live Observations (`ShowSkillMenu`, `SetOnTimerUpdateHandler`, 2026-12-28)

- **`ShowSkillMenu` zero points & menu-already-open behavior** [observed 2026-12-28, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `JohnnyGuitarNVSE 5.28 (528)` + `ShowOffNVSE 1.84 (184)` + `SUP NVSE 8.55 (855)` + `ClimateControl 1.0`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (`harness.py emit`), catalog `tools/capture/nvse/catalogs/review_grad_top15_real_mods_20261228.json`; no DLL, PDB, or third-party source consulted, probe `t15_11_showskillmenu_and_clickmenutile`: `PROBE|t15_11_showskillmenu_and_clickmenutile|sm(z0=0/m=0,z1=1/m=1027,busy=1,aft=0)|clk(miss=0,hud=0,non=0,tgt=1)`]: `ShowSkillMenu 0 0` returned `0` and kept `GetActiveMenuMode == 0`; `ShowSkillMenu 0 1` returned `1` and opened `LevelUpMenu` (`1027`); calling `ShowSkillMenu 3 1` while `LevelUpMenu` was already open returned `1` (`busy=1`).
- **`ShowSkillMenu` zero points & `LevelUpMenu`-already-open re-open** [observed 2026-12-28, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE 1.84 (184)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (`harness.py emit`), catalog `tools/capture/nvse/catalogs/fix_show_skill_menu_20261228.json`; no DLL, PDB, or third-party source consulted, probe `fix_so_01_showskillmenu`: `PROBE|fix_so_01_showskillmenu|z0=0(m=0)|open=1(m=1027,p=0)|b3=1(m=1027,p=3)|b0=0(m=0,p=-1)|aft=0`]: `ShowSkillMenu 0 0` returns `0` (and closes `LevelUpMenu` if already open), `ShowSkillMenu 0 1` opens `LevelUpMenu` (`1027`) with `0` points returning `1`, and `ShowSkillMenu 3 1` while `LevelUpMenu` is already open updates points to `3` and returns `1`. NVForever (`crates/fnv-extender/src/nvse_showoff5.rs` and `engine/nvf-play/src/levelup.rs`) tracks `script_opened` on `LevelUpAsk` (cleared when `menus::LEVEL_UP` closes) so `ShowSkillMenu`/`ShowPerkMenu` only reopen or close a script-opened `LevelUpMenu` and refuse with `0` without mutating `open_as` or closing while a real player level-up or any other menu is open [design].
- **`SetOnTimerUpdateHandler` alias probe** [observed 2026-12-28, same session/catalog, probe `t15_10_setontimerupdatehandler`: `PROBE|t15_10_setontimerupdatehandler|reg=0,unreg=0|c1=0,c2=0|snul=-1,own=-1,dt=-1.0000`]: calling `SetOnTimerUpdateHandler 1/0 rCb "*t15_upd_timer" rP` returned `0` for both `set=1` and `set=0`. Because `t15_10` passed flags `260` (`256 + 4`) to `AuxTimerStart` with both bit 1 (menu mode) and bit 2 (game mode) off, the timer could not tick or invoke the update callback (earlier `showoff3` probes used flags `263`/`259` and did run), so only the `0` registration/unregistration return was established here.
- **`SetOnTimerUpdateHandler` / `SetOnAuxTimerUpdateHandler` return value & firing** [observed 2026-12-28, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE 1.84 (184)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (`harness.py emit`), catalog `tools/capture/nvse/catalogs/fix_timer_update_handler_20261228.json`; no DLL, PDB, or third-party source consulted, probe `fix_so_02_timer_update`: `PROBE|fix_so_02_timer_update|reg(a=0,b=0,c=0,d=0,e=0,bad=0)|unreg(a=0,b=0,c=0,d=0,e=0)|cnt(a=50,b=50,c=50,d=50,e=50)`]: both `SetOnTimerUpdateHandler` and `SetOnAuxTimerUpdateHandler` return `0` on registration and unregistration and fire across calling-ref, explicit-owner, and default-owner forms when started with GameMode flag bit `2` (`263 = 256|7`); `SetOnTimerUpdateHandler` was also directly probed with a null handler (`bad=0`) and returned `0` (in NVForever, `SetOnAuxTimerUpdateHandler` shares the same `nvse_showoff3.rs` dispatch path).

Left unbuilt (73), with the reason:

- No page, or an empty one, in the export: the seven Matrix functions, SayTo_GetTopic,
  SayTo_GetTopicInfo; GetActorFadeState, GetCalculatedActorSpread and IsFormLoading
  (pages marked Incomplete, with no summary).
- They write files or caches (ReadFromJSON, WriteToJSON, CreateFolder, DumpFormList,
  HasINISetting_Cached, ReloadIniCache, SaveCachedIniFile): left for a file batch that
  decides where NVForever may write (never the game folder; install-layout.md).
- A system NVForever lacks or does not expose to scripts: DisableAlt, EnableAlt and
  SetEnableParent (enable parents are fixed from the records), the level-up menu's pages
  and points (Get/SetLevelUpMenuCurrentPage, GetLevelUpMenuPoints,
  SetLevelUpMenuCanExitEarly, ShowPerkMenu, ShowSkillMenu), ShowPauseMenu, live
  explosions and projectiles (Get/SetExplosionRefRadius/Source, GetProjectileRefIsStuck,
  SpawnTracingProjectile, SetForceDrawHitscanProjectiles,
  SetProjectileTracerChanceOverride), the hotkey icons (Get/SetItemHotkeyIconPath), the
  Improved Detection entry point (IsActorInvisibleToPlayer,
  HighlightAdditionalReferenceAlt), combat allies (GetNumCombatActorsFromActor), the
  response-text setters (TopicInfoSetResponseStrings, TopicInfoSetNthResponseString: the
  dialogue reads the records directly), ForceHitStaggerReaction, ForceRecoilAnim,
  FreezeAmmoRegen, the corner-message queue's handler and ClearCinematicTextQueue,
  ToggleQuestMessages, PatchFreezeTime, ResetInteriorAlt, SetOwnershipTemp, the
  pickpocket switch (Get/SetPlayerCanPickpocketEquippedItems), ClearShowoffSavedData
  (the aux timers are not kept per plugin).
- Pages too thin to build from: GetPCHasScriptedFastTravelOverride (which flag is the
  override), GetPCCanFastTravel, KillAllHostiles ("within range" unstated),
  GetCalculatedItemValue, GetCalculatedAPCost, GetVATSMaxEngageDistance, ToANSIChar
  (keyboard layouts), GetHitLocationLingering, PlayerHasNightVisionActive,
  PlayerIsDrinkingPlacedWater, GetIsActivationPromptShown, IsPlayerLookingAround,
  GetSpellUsageNumEx, GetVATSTargetable, PlaceAtReticleAlt, RefillPlayerAmmo (deprecated
  for ITR's RefillAmmo), RemoveAllItemsShowOff (its page says its flags are buggy).

## 8. Batch 5, the last 37 (2026-11-08, #1010, `nvse_showoff5.rs`)

From the pages [documented], then probe set `showoff5` (`tools/capture/jip_probes.py`, lab
`L5.ext.showoff5`) run in the original on 2026-11-08 (save nvfairport, the player at the
airport test ground, Doc Mitchell in his house) [observed]. With it the census has no
ShowOff function left. GetHitLocationLingering on the unhurt player crashed the original
[observed 2026-11-08]; the row is left out of the set. Tests: `crates/fnv-game/tests/showoff5.rs`.

| Function (aliases) | NVForever |
|---|---|
| GetLevelUpMenuCurrentPage (GetLevelUpMenuPage) | -1 closed, 0 skills, 1 perks: the page the engine's menu reports each frame (`nvse_showoff5::LevelUpAsk`, `nvf_play::levelup::script_asks`) [documented] |
| SetLevelUpMenuCurrentPage (SetLevelUpMenuPage) `page` | 1 as Continue (which closes the menu when no perk is due), 0 as Back, 2 closes it, each whatever points are left; 0 when closed or already there [documented]. Closing keeps what was allotted [hypothesis] |
| GetLevelUpMenuPoints `[checkPerks] [checkAssigned]` | the skill points or perks to allot, or allotted; -1 closed [documented]. The page and points read at once after ShowSkillMenu, in the same script: ShowSkillMenu 3 then page 0, points 3, allotted 0, perks 0 [observed 2026-11-08: levelup.skillmenu]. After `ShowPerkMenu 2`, `GetLevelUpMenuPoints 1 0` and `1 1` both read `0` immediately same-frame, then `SetLevelUpMenuCurrentPage 2` returns `1` and `GetLevelUpMenuPoints 1 0` reads `-1` [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184 with the 10 official base masters, clean-room script probe `so_26_levelup_perk_menu_points`: `1,0,0,1,-1`; no DLL or source consulted]. SetLevelUpMenuCurrentPage 2 returned 1 and the menu read closed (-1) the next step [observed: levelup.after]; NVForever's engine closes it (`nvf_play::levelup`), the headless query tool has no level-up menu to close, so the lab row stays 0 there |
| SetLevelUpMenuCanExitEarly `1/0` | Continue and Done work with points left; 0 does not undo it [documented] |
| ShowPerkMenu `[numPerks] [title]` | the menu on its perks page alone, Back hidden, no level gained; by default the level's perk (1 at a perk level, else 0, browsing); 0 with no perk to take [documented]. Returns `1` for `ShowPerkMenu 0` and `ShowPerkMenu 2`, and when a script-opened `SkillMenu` / `LevelUpMenu` (`menus::LEVEL_UP`, 1027) is already open [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23/24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `so_36_show_perk_menu_while_open` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679: `ShowSkillMenu 3`, `ShowPerkMenu 1`, `SetLevelUpMenuCurrentPage 2` -> `1,1,1`) and `w4d_38_showoff_perk_stagger_fade` (`tools/capture/nvse/catalogs/wave4d_extenders.json`, #3679: `perk(1,1)` for `ShowPerkMenu 0`, `ShowPerkMenu 2`); no DLL or source consulted]; returns `0` without mutating `open_as` or replacing `Game::menu` while a genuine player level-up (`script_opened == false`) or any other menu (Container, Pip-Boy, Barter, etc.) is open so a script cannot clobber a real level-up or drop an active menu's `MenuClosed` / JIP `menuclose` event [hypothesis: genuine level-up and non-`LevelUpMenu` menus unprobed; design: protect real player level-ups and preserve open-menu close lifecycle] |
| ShowSkillMenu (ShowSkillsMenu) `[numSkills] [showDespiteNoPoints] [title]` | the skills page as the last page, the level's points by default; 0 with no points and showDespiteNoPoints 0 [documented] |
| ShowPauseMenu `[mode]` | the engine opens the pause menu on each call: 1 its load page, 3 its settings; 2 (save) and 4 (help) its main page, NVForever's pause menu having neither [documented: the modes; hypothesis: the fallback] |
| Get/SetExplosionRefRadius, Get/SetExplosionRefSource | the blast's live reference, placed by the engine for its frame (`Game::explosion_placed`) [documented]; of an explosion a script placed, the reference PlaceAtMe returned (`Game::placed_explosion_goes_off`) [hypothesis, #9550, observer check 9550-placed-explosion-reference]; GetExplosionRefRadius -1 on a reference that is no explosion [observed 2026-11-08: explosion.none, the player]. The engine works out who the blast reaches in the frame it places it, so a change reaches later reads only [not built: no script runs in between] |
| GetProjectileRefIsStuck | a shot that hit something and stays (`ProjState`) [hypothesis: the isStuck flag] |
| SpawnTracingProjectile | 0 [not built: the engine has no request to fire a bare projectile; follow-up] |
| SetForceDrawHitscanProjectiles `[forceDraw]`, SetProjectileTracerChanceOverride `[chance]` | whether before / the override before; the engine draws hitscan shots, never or always rolls tracers by them (`nvf_play::combat::shot_switches`) [documented] |
| GetPCHasScriptedFastTravelOverride, GetPCCanFastTravel | `GetPCHasScriptedFastTravelOverride` tracks `EnableFastTravel 0/1` (`0` default -> `1` after `EnableFastTravel 0` -> `0` after `EnableFastTravel 1`, `GetPCCanFastTravel == 0` in interior) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23/24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probes `so_17_fast_travel_override_and_can` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679, polling before `EnableFastTravel 0`, after `EnableFastTravel 0`, and after `EnableFastTravel 1`): `PROBE\|so_17_fast_travel_override_and_can\|0,0,1,0,0` and `w6d1_37_showoff_vats_fast_travel_and_switches` (`tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json`): `ft(0,1,0,can=0)\|sw(0,1)\|hs(0,0,1)\|tr(-1,-1,1,0)\|m(1,0)`; no DLL, PDB, or third-party source consulted]; `GetPCCanFastTravel` performs the Pip-Boy's checks but the marker's: the bar, an interior or the world's flag (fast-travel.md §2; lifted by the player's Fast Travel From Anywhere, the map's other travel tweaks not built here), in the air, in combat, hostiles within fHostileActor…Distance, over-encumbered without Long Haul [documented: "the same check"; hypothesis: combat as the player's combat state] |
| IsActorInvisibleToPlayer, HighlightAdditionalReferenceAlt `[check] [flash]` | Invisibility or Chameleon above 0 and no Improved Detection [documented]; the highlight list is kept, the engine's VATS highlight does not draw it yet [not built: follow-up] |
| GetNumCombatActorsFromActor `[maxDistance] [flags]` | the caller's combat targets (2) and allies (1), 0 meaning 3; 4 no invisible ones, 8 only detected ones [documented]; an ally fights one of the caller's targets and would not attack the caller [hypothesis] |
| ForceHitStaggerReaction (ForceHitReaction), ForceRecoilAnim | stagger: 1 when the actor has a hit location (and, when asked, no Ignore Crippled Limbs) [documented; observed: 0 on unhurt Player and Doc Mitchell in `w4d_38_showoff_perk_stagger_fade` (`stag(0,0)`)]; recoil: 1 for a living actor unarmed or with a melee weapon equipped (`Baseball Bat`, `DNAM/animation_type == 2`), and 0 with a ranged gun equipped (`10mm Pistol`, `DNAM/animation_type == 3`) [documented: ForceRecoilAnim, "typically only works for melee/unarmed weapons"; observed 2026-11-08: recoil.player 1; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23/24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `so_33_force_recoil_unarmed_vs_gun` (unarmed `1`, holstered 10mm Pistol `0`, ForceHitReaction `0` -> `1,0,0`) and `w4d_38_showoff_perk_stagger_fade` (`tools/capture/nvse/catalogs/wave4d_extenders.json`, #3679): `stag(0,0)\|rec(1,1,0)` (stagger on Player/Doc Mitchell; recoil unarmed, Baseball Bat, 10mm Pistol); no DLL or source consulted]; `Combat Knife` (`DNAM/animation_type == 1`) returns `1` while `Frag Grenade` (`DNAM/animation_type == 10`), a door, and a dead actor return `0` [observed: 2026-11-24, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json` probe `w6d1_38_showoff_recoil_stagger_invis_combat_actors`: `rec(kf=1,gr=0,dr=0,dead=0)`; no DLL, PDB, or third-party source consulted]; remaining unprobed weapon animation types (`4..=9`) classified by `DNAM/animation_type <= 2` [hypothesis]; the engine does not play the animations [not built, as ForceWeaponJamAnim §4] |
| KillAllHostiles `[killer]` | KillActor on each loaded actor hostile to the player [documented; hypothesis: "within range" is the loaded area] |
| GetCalculatedItemValue `[barter]` | the value at the item's condition (fItemConditionValue…, as the barter menu) plus attached weapon mods' IMOD values, which condition does not lower (`FormStore::mods_value`) [observed: o26_value, weapon-mods.md §6]; honours `SetItemValue` overrides; with the flag while bartering, multiplies by the active trade's `SetBarterPriceMult` override or live `BarterView` buy/sell multiplier [hypothesis], the discount of ShowBarterMenu counted [hypothesis: observer check 9879-barter-multiplier-with-a-discount], falling back to the Barter skill GMST formula headless; -1 for no item [documented]; Calculate Buy Price perks outside a live `BarterView` not counted [hypothesis]. An item with a health is at full condition when it has none of its own and the formula holds there too, rounded to the nearest whole number: a fresh 10mm pistol (Value 750) 749 [observed 2026-11-08: itemvalue.pistol "749 749"; 750 · 0.0316 · 10^1.5 = 749.46] and a Varmint Rifle (Value 75) 75 at full condition / 49 at 75 % [observed: o26_value, weapon-mods.md §6; 74.946 → 75, 48.679 → 49] |
| GetCalculatedAPCost (GetCalculatedWeaponAttackAPCost) `attack [weapon]` | 0 the weapon's override or its animation type's fActionPointsAttack… setting [documented]: the 10mm pistol 17, its override [observed 2026-11-08: ap.pistol]; Fists 22, fActionPointsAttackUnarmed, their override AP 18 not used [observed: ap.fists]; other unarmed weapons use their own override AP for attack `0` with `0` for attacks `1`/`2` (`Power Fist` 28/0/0, `Brass Knuckles` `0x4324` 18/0/0), and melee weapons use their own AP for attack `0` with `0` for attack `1` (`Combat Knife` 17/0, `Baseball Bat` 25/0, `Sledgehammer` 38/0) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23/24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probes `so_20_calculated_ap_cost_melee_unarmed` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679): `PROBE\|so_20_calculated_ap_cost_melee_unarmed\|18,0,17,0,38,0,22` and `w6d1_36_showoff_calc_ap_cost_and_item_value` (`tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json`): `pf=28/0/0\|kn=18/0/0\|kf=17/0\|bt=25/0\|val(full=749,dmg50=370,bad=-1)`; no DLL, PDB, or third-party source consulted]. 1 and 2 give 0 for the pistol and for Fists [observed: "17 0 0", "22 0 0"; the page's uppercut and cross settings not read], a melee weapon's 1 its VATS attack's AP [documented, not observed]; applies `Action Point Cost` (EP 40) perks on positive AP costs and returns the unrounded float [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE Plugin 184`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `w6d6_20_calc_ap_cost_with_perks` (`tools/capture/nvse/catalogs/wave6d6_calc_ap_cost_perks.json`): `PROBE\|w6d6_20_calc_ap_cost_with_perks\|10(0,mw,mwfs,mwtd)=17.00,15.30,12.24,18.36\|pl(0,ps)=30.00,24.00\|gr(0,lc)=24.00,16.80`; zero DLL, PDB, or third-party source consulted]; clamps negative post-perk results at `0.0` [design] |
| GetVATSMaxEngageDistance, GetVATSTargetable | fVATSMaxEngageDistance [documented], 5000 when no plugin sets it [observed 2026-11-08: vats.engage, base game and DLCs]; enabled and present, a living actor or a reference VATS may mark (`Game::vats_targetable`) [documented]. The player is targetable [observed: vats.target.player 1]; Doc Mitchell, in his house while the player stood at the airport, was not [observed: vats.target.doc 0; hypothesis: an actor out of the loaded cells is not] |
| ToANSIChar | `Scancode:int [ignoreShift:bool]` queries the host-injected OS keyboard-layout channel (`ScriptInput::key_layout`, `nvf_play::os_key_layout`) [design]. Headless runs (no channel installed), out-of-range scancodes (`0` or `>= 256`), dead keys, control characters, and unsupported platforms return `""` [decision: owner's 2026-11-08 rule and 2026-12-07 #6412 ruling; no fixed US-QWERTY fallback]. Windows captures the UI thread ID during `ScriptInputPlugin::build` (`capture_main_thread`) and queries `GetKeyboardLayout(window_thread_id)` (falling back to `0`) + `GetAsyncKeyState` for live Shift/Ctrl/Alt across Bevy worker threads (`GetKeyState` for `VK_CAPITAL` toggle) + `MapVirtualKeyExW(MAPVK_VSC_TO_VK_EX)` + non-destructive `ToUnicodeEx(..., 0x4)` [documented: Microsoft Learn ToUnicodeEx / MapVirtualKeyExW / GetAsyncKeyState; design: extended DIK `0x80+` -> `0xE000` mask, dead-key/control rejection]; macOS queries Carbon `TISCopyCurrentKeyboardLayoutInputSource` + `UCKeyTranslate` (`kUCKeyActionDisplay`, `kUCKeyTranslateNoDeadKeysMask`) [documented: Apple Text Input Source Services / Unicode Utilities; design]; Linux and Android return `""` pending an OS layout backend [design]. On the owner's machine scan code 16 gave "q" and 2 gave "1" [observed 2026-11-08: ansi.16, ansi.2; machine-dependent, the lab rows stay apart] |
| GetHitLocationLingering | GetHitLocation's last hit, which NVForever keeps already [documented] |
| PlayerHasNightVisionActive | through a scope with "Scope has NightVision" at night, 20:00 to 6:00 [documented; hypothesis: the hours] |
| PlayerIsDrinkingPlacedWater | within a second of a drink from placed water [documented; hypothesis: the length] |
| GetIsActivationPromptShown, IsPlayerLookingAround | a reference under the crosshair within reach and no menu; the player's rotation changed since the last frame and looking not disabled [documented; hypothesis: what counts] |
| GetSpellUsageNumEx `ingestible` | the usage monitor's count times its magnitude while it lasts; 0 after, as GetSpellUsageNum [documented; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184 with the 10 official base masters, clean-room script probe `so_35_spell_usage_num_ex` (Jet `0x15164`, usage monitor magnitude 30): `0` before use, `30` after 1 use (`0,30`); no DLL or source consulted; hypothesis: NVForever's monitor forgets the count after expiry] |
| PlaceAtReticleAlt `form [count] [min] [max] [health]` | placed where the crosshair points, at least min and at most max along it, at the health given [documented; hypothesis: how the distances bound the point] |
| RefillPlayerAmmo `count`, RemoveAllItemsShowOff `[flags] [type] [target] [exceptions]` | ITR's RefillAmmo on the player [documented: deprecated for it]; RemoveAllTypedItems with flags 1 keep owners, 2 no messages, 4 the player's quest items, 8 non-playable biped items too (`functions::items::remove_all`) [documented] |

Follow-ups for the engine: a bare-projectile request (SpawnTracingProjectile), the VATS
highlight list, the stagger and recoil animations on request, a Linux/Android OS keyboard-layout
backend for ToANSIChar (Windows and macOS query the live OS layout via `ScriptInput::key_layout`),
and reading back a live explosion's radius and source when a script can run between placing it
and its damage.
## 7. Batch 4 (2026-11-08, #1010, `nvse_showoff4.rs` and `mod_files.rs`)

The owner lifted the 2026-11-06 pause on 2026-11-08 ("finish every unbuilt extender
function"). From the pages alone [documented], not probed yet: probe set `showoff4`
(`tools/capture/jip_probes.py`, lab `L5.ext.showoff4`) is written, not run. The census
drops from 71 ShowOff functions to 37 (602 to 568 in all). Tests:
`crates/fnv-game/tests/showoff4.rs` on a synthetic plugin. The export now has pages for
the seven Matrix functions, SayTo_GetTopic(Info) and HasINISetting_Cached (§6 said none:
their titles have a space where the name has an underscore).

| Function (aliases) | NVForever |
|---|---|
| Matrix_IsMatrix (Mat_IsMat) `array` | a list of numbers (one row) or a list of lists of numbers, all of one length; empty, mixed or ragged arrays are none [documented: the page's seven examples]. Only list arrays count (stringmaps and numeric maps return 0) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probe `so_01_mat_is_stringmap` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679, testing `ar_List 1 2 3`, stringmap, and numeric map): `PROBE\|so_01_mat_is_stringmap\|1,0,0`; no DLL or source consulted] |
| Matrix_ApplyOperationWithMatrix (Mat_ApplyOpWithMat) `A op B` | `+ - / %` element by element (`%` the Schur product), `*` the matrix product when A's columns are B's rows; anything else no array [documented: the table and examples, e.g. (3 4; 5 6)·(7 8; 9 10) = (57 64; 89 100), 1×3 · 1×3 undefined] |
| Matrix_ApplyOperationWithScalar (Mat_ApplyOpWithScal) `A op s` | `+ - * /` on each element, `%` no array [documented]; division by 0 returns a same-length array of floating-point infinities (`inf`) rather than `ar_Null` [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23/24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probes `so_02_mat_scalar_div0` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679): `PROBE\|so_02_mat_scalar_div0\|2,inf`, `w4c_b6_08_matrix_div0_and_1d_trans` (`tools/capture/nvse/catalogs/wave4c_extenders.json`, #3679): `PROBE\|w4c_b6_08_matrix_div0_and_1d_trans\|transN=3(t0=Array)\|div0N=3\|modN=-1`, and `w6t2_32_showoff_matrix_edges_and_get_weapon_mod_flags` (`tools/capture/nvse/catalogs/wave6_t2_observed_matches.json`): `PROBE\|w6t2_32_showoff_matrix_edges_and_get_weapon_mod_flags\|tr(sz=3,sub=1)\|div0=3\|q(sz=4,w=0.00,z=1.00)\|imod(4.00,0.40)\|pm=100.0`; zero DLL, PDB, or third-party source consulted]. The catalogue row was named "Matrix" (the template's name has a space); fixed in `script_functions.py` NAME_FIXES |
| Matrix_Transpose (Mat_T), Matrix_Dump (Mat_Dump) | the transpose [documented]; the dump prints a heading and each row with four decimals to the console, the heading in NVForever's own words |
| Quaternion_GetMatrix (Quat_GetMat) `[w x y z]`, Matrix3x3_GetQuaternion (Mat_GetQuat) | the layout [w, x, y, z] [documented]. Quat_GetMat does not normalise and gives the transpose of the usual right-handed matrix, in single precision: diagonal 2(w²+a²)−1, (2 0 0 0) gives 7 7 7 [observed 2026-11-08: quat.unnormal]; (0.7071 0 0 0.7071) gives m[0][0] −5.96046e-08, m[0][1] 1, m[1][0] −1, m[2][2] 1 [observed: quat.z90], and the x and y 90° rotations transpose alike (`m_x[1][2]=1, m_x[2][1]=-1, m_y[0][2]=-1, m_y[2][0]=1`) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probe `so_03_quat_getmat_xy_transpose` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679): `PROBE\|so_03_quat_getmat_xy_transpose\|1.0000,-1.0000,-1.0000,1.0000`; no DLL or source consulted]. Mat_GetQuat reads the usual right-handed form, by the largest of trace and diagonal with w not negative [observed: quat.back, quat.back.270 equal; observed 2026-11-24: `w6t2_32_showoff_matrix_edges_and_get_weapon_mod_flags` (`wave6_t2_observed_matches.json`): `diag(-1,-1,1)` -> `q(sz=4,w=0.00,z=1.00)`], so the two are not inverses |
| Results' shape | a 1-D row stays 1-D under scalar operations, element-wise matrix operations (`add`, Schur `%`), and `1x3 * 3x1`, and transposes to a column of one-element lists (and empty/ragged arrays give `Matrix_IsMatrix == 0`; `Quaternion_GetMatrix [0,0,0,0]` has `-1.0` diagonal; `Matrix3x3_GetQuaternion` returns `w >= 0` on 90-deg Z and 180-deg X/Y rotations) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23/24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probes `so_04_mat_transpose_1d_shape` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679): `PROBE\|so_04_mat_transpose_1d_shape\|3,1,3,Number`, `w4c_b6_08_matrix_div0_and_1d_trans` (`tools/capture/nvse/catalogs/wave4c_extenders.json`, #3679): `PROBE\|w4c_b6_08_matrix_div0_and_1d_trans\|transN=3(t0=Array)\|div0N=3\|modN=-1`, `w6d1p2_33_matrix_and_quat_edges` (`tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json`: `is=0,0\|1d(add=Number:6,sch=Number:9,mul=1:Number)\|q0=3:-1.0\|qid=4`), and `w6d1p3_34_ext_cell_and_quat_neg` (`rz=(0.707,0.000,0.000,0.707)\|rx=(0.00,1.00,0.00,0.00)\|ry=(0.00,0.00,1.00,0.00)`), `w6t2_32_showoff_matrix_edges_and_get_weapon_mod_flags` (`wave6_t2_observed_matches.json`): `tr(sz=3,sub=1)`; no DLL, PDB, or third-party source consulted] |
| SayTo_GetTopic, SayTo_GetTopicInfo | the topic and response of the actor's running SayTo line (`Game::speech`), none without one [documented] |
| Get/SetItemHotkeyIconPath `item [onlyOverride]`, `item path` | the override, else GetTexturePath's icon; onlyOverride 1 the override or ""; "" resets [documented: GetItemHotkeyIconPath, SetItemHotkeyIconPath]. Wired into the engine's hotkey pictures (`Game::item_hotkey_icon_path`, `nvf_play::hotkeys::icon_override`, `weapon_wheel::draw`, `pipboy::hotkey_panel`) for both assigned slots (excluding Ammo Swap slot 2) and the Pip-Boy hotkey panel's pointed-at centre icon; override paths are normalised to lowercase backslashes relative to `textures\` (stripping any leading separator or `data\textures\` / `textures\` prefix, ignoring whitespace-only values) before `interface::Pictures` lookup [design]. Unmodded vanilla icon resolution is unchanged when no override is set |
| Get/SetPlayerCanPickpocketEquippedItems (Get/SetPCCanStealEqItems) | off by default; on, the pickpocket menu lists the victim's equipped items, never a child's (`Game::pickpocket_worn`, `nvf_play::menu::model::Steal::worn`) [documented] |
| ClearCinematicTextQueue (ClearQuestMessageQueue) | the quest lines waiting are dropped, as KillQuestUpdates [documented: "Clears the quest message queue"; hypothesis: the line on screen finishes] |
| ToggleQuestMessages `[bOn]` | 0 hides every quest line (`UiRequests::quest_messages_off`, read by `nvf_play::script`), 1 shows them; 1 when that changed, 0 when unchanged; -1 or nothing reads 1 while they are on and 0 while off [documented; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-23/24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, read-only `PrintToConsole` probes `so_07_toggle_quest_messages` (`tools/capture/nvse/catalogs/wave4a_extenders.json`, #3679, calling `ToggleQuestMessages`, `-1`, `0`, `0`, no-arg, `1`, no-arg): `PROBE\|so_07_toggle_quest_messages\|1,1,1,0,0,1,1` and `w6d1_34_showoff_toggle_quest_msg_and_reset_int` (`tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json`): `tqm=1,1,1,0,0,1\|ri=1,0\|fa=0,0,1\|ic(defLen=60,o0=[],ov=[interface\icons\w6d1.dds],clr=[])`; no DLL, PDB, or third-party source consulted] |
| SetShowOffOnCornerMessageEventHandler (SetOnCornerMessageEventHandler) `1/0 handler [flag]` | each corner message queued (ShowMessage, MessageEx…) reaches the handlers with its text, icon type 0, icon path, sound path and seconds, an empty string as "<void>" [documented; observed: o49e, 2026-12-22]; run in the frame the message is queued, MessageExAlt's too, and not for quest notices [observed: o49b, o49e, #9310; ours: inside the queueing call]; ours always pass "<void>" for the sound [design], where the original passes one for an item's notice [observed: o49e]; the lines `nvf-play`'s systems push straight into the corner (a challenge, a critical hit, a note) too, once each, not a repeat the corner leaves out [design, #9041]; a handler's SetUIString on the shown message's icon (`HUDMainMenu/Messages/*:2` `filename`) holds until the next message in ours [design, #9217]; in the original the message's own icon replaces it when the message comes on (hud.md §14.11) [observed: o49g, 2026-12-22; observer check 9217-corner-message-icon-tile] |
| FreezeAmmoRegen `[toggle]` | whether it was frozen; while frozen no regenerating weapon gains rounds (`fnv_combat::attack::Cycle::regen_frozen`) [documented] |
| PatchFreezeTime | nothing to do: NVForever never stops loading cells while FreezeTime holds the clock [documented: the patch's only effect] |
| ResetInteriorAlt (IWantThisRoomCleanRightNow) `cell` | ResetInterior that also brings back dead actors flagged to respawn (`FormChanges::expired_cells_full`, `crate::respawn`) [documented]; returns `1` for an interior cell and `0` for an exterior `CELL` (`0x000DDF1C`), non-cell `WEAP`/`ALCH`, or null form [observed: 2026-11-24, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, `GSDocMitchellHouse` (`0x00103DF9`) / `GSMapMarker` (`0x000CDF51`), 10 official base masters, `tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json` probes `w6d1_34_showoff_toggle_quest_msg_and_reset_int` (`ri=1,0`) and `w6d1p3_34_ext_cell_and_quat_neg` (`ext(t=0,isInt=0,ri=0)`); 2026-12-28, Fallout: New Vegas 1.4.0.525 (`040020D0`) + xNVSE 6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528 + ShowOffNVSE 184, `tools/capture/nvse/catalogs/review_grad_jg_jip_showoff_20261228.json`, `rg26_06_showoff_reset_fade_vats`: `ri=0,1,0,0`; no DLL, PDB, or third-party source consulted]; next-load respawn revival remains [documented], and interior acceptance for alias `IWantThisRoomCleanRightNow` is inferred from the shared handler |
| SetOwnershipTemp `[newOwner] [cell]` | SetOwnership or SetCellOwnership for the session: a save writes the owner from before (`Game::snapshot`); SetOwnership / SetCellOwnership afterwards is saved as usual [documented] |
| ClearShowoffSavedData `0 auxTimers` | 1 the calling mod's private permanent aux timers, 2 every public permanent one, gone without their stop event [documented]. "*" starts a temporary timer's name and "_" a public one's [hypothesis: the aux variables' naming; the timers' own page is not in the export] |
| DisableAlt (SnigOff), EnableAlt (SnigOn) `[fade]` | Disable and Enable that also work on a reference with an enable parent: from then on its own flag counts (`World::keep_own_enable`) [documented: "Ignores Disable's limitation"; hypothesis: until SetEnableParent] |
| SetEnableParent (SetParentRef) `[newParent]` | the reference's enable parent for the session, none removing it; GetParentRef and the enable state follow (`World::set_enable_parent`) [documented]; not saved [hypothesis] |
| HasINISetting_Cached (HasINISettingC), ReloadIniCache, SaveCachedIniFile (SaveCachedIni) `[iniPath]` | the cache of `Data\Config` INI files (`mod_files.rs`): whether a key is cached; read again (0 for a missing file); written back into the file in NVForever's layer, keys in place, new ones added to their section in lower case [documented; hypothesis: the format kept] |
| The INI path of every `[iniPath]` function | under `Data\Config`; `..` parts are worked out, so `..\MCM\Translations\X.ini` is `Data\MCM\Translations\X.ini` [observed: MCM Extender's gr_MCMExtender.txt reads its menus' translations so, and its INIs sit there]; a path that would leave Data is not read (charter; the rule in full: local-ini-sibling-paths.md) |
| ReadFromJSON `path [pointer] [mode] [useCache]`, WriteToJSON `value path [pointer] [mode] [useCache] [saveFile] [compact]` | files under the game's folder through NVForever's layer (`GameRoot`, never the game folder), decoded as UTF-8 with any UTF-8 BOM stripped and `Data\...` paths also resolving through NVForever's layer/VFS [design]; objects are string maps, arrays lists, forms "@Plugin.esm:FormID" [documented]; all three parser modes (`0` JSON, `1` JAXN, `2` TaoConfig) read standard JSON, while JAXN comments/trailing commas succeed only in mode `1` and TaoConfig `key = value` succeeds only in mode `2` [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE 184, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, `w4d_38_showoff_perk_stagger_fade` (`tools/capture/nvse/catalogs/wave4d_extenders.json`, #3679): `json(42,42,42,0/1,0/1)` (standard JSON across modes 0/1/2, JAXN in modes 0/1, TaoConfig in modes 0/2); no DLL or source consulted]. Mode `1` supports `//` line comments, `/* ... */` block comments (rejecting unterminated `/*` [design]), and trailing commas before `}` or `]` (rejecting leading/double commas [design]) for both `ReadFromJSON` and `WriteToJSON` (saving standard JSON without preserving comments [design]), while other unprobed JAXN extensions (unquoted keys, single-quoted strings, hex integers) remain [not built]. Mode `2` supports standard JSON and TaoConfig key/value syntax (implicit top-level objects, `=`/`:`, unquoted `[A-Za-z0-9_.-]+` and quoted keys, nested `{}`/`[]`, optional/trailing commas, and `//`/`#`/`/* ... */` comments [hypothesis]; unterminated `/*` rejected [design]; advanced TaoConfig features such as `@include`, `+` append, and raw strings remain [not built]) for both `ReadFromJSON` and `WriteToJSON` (saving standard JSON without preserving comments [design]); unsupported non-0/1/2 modes fall back to strict standard JSON [design]. Writing a single-level pointer (e.g., `"/k"`) on a missing file or `null` root creates a root `{}` object (and empty root pointer `""` creates/replaces the file), whereas a pointer with missing intermediate segments (e.g., `"/a/b/c"`) fails (returns `0`) without auto-creating missing intermediate objects [hypothesis]; malformed non-JSON files starting from null [hypothesis]. `useCache` gates reading/writing `ModFiles::showoff_json` (cached parsed documents are keyed by normalized path so `useCache = 1` reuses the cached document across modes while `useCache = 0` parses fresh under the requested mode; uncached saved writes drop any stale cached entry) and escaping paths are refused even when `saveFile` is 0 [design]. ReadFromJSON on a missing file gives no value, the call fails [observed 2026-11-08: readjson.missing, TestExpr 0]; a file that is not JSON likewise, a pointer to nothing 0 [hypothesis]; WriteToJSON's failures 0 [hypothesis] |
| CreateFolder (CreateDirectory) `path`, DumpFormList (FListDump) `list [file] [append]` | the folder made in NVForever's layer; the list's forms to the console or appended to a file there [documented], the lines in NVForever's own words |
| GetActorFadeState | 0 for a loaded actor not fading [observed: Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, 10 official base masters, `b3_so_01_lvlup_closed_and_status_flags`: `Player.GetActorFadeState` and `rDoc.GetActorFadeState` both returned `0.0` in Doc Mitchell's house, no DLL or source consulted]; −1 for an unloaded actor [observed 2026-11-08: `showoff4.fadestate.doc`, Doc Mitchell in his unloaded house while the player stood at the airport test ground]; NVForever reports `0` for the player or a present actor in a loaded cell and `−1` otherwise [hypothesis: unloaded/non-actor is the reason for `−1`, and other fade states are unknown because NVForever does not fade actors through this state] |
| GetCalculatedActorSpread | live actor weapon spread from the Gun Spread Formula, stance, crippled arms, and spread perks (`Game::calculated_actor_spread`) — `SetNoGunWobble 1` does **not** zero `GetCalculatedActorSpread`; 1H guns (anim `3`, `4`) add `+0.2` right / `0` left / `+0.4` both; 2H ranged weapons (anim `5`, `6`, `8`) add `+0.4` single arm / `+0.6` both arms; unarmed/melee/placed-mine/thrown (anim `0`, `1`, `10`, `11`) add `0` [documented: Gun Spread Formula; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + ShowOffNVSE 184, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (read-only `PrintToConsole` probe; zero writes to game install or Saves), `w4c_a06b_spread_settled` (`wave4c_extenders.json`, #3679), settled 6-type `w4d_09_spread_all_anim_types` (`wave4d_extenders.json`, #3802 / PR #3803): `PROBE\|w4d_09_spread_all_anim_types\|t3(0.1434,0.2359,0.1434,0.3284)\|t4(0.1388,0.2313,0.1388,0.3238)\|t5(0.1688,0.3538,0.3538,0.4463)\|t6(0.1434,0.3284,0.3284,0.4209)\|t8(0.1804,0.3654,0.3654,0.4579)\|t10(0.4504,0.4459,0.4504,0.4459)\|t3nw(0.1434,0.1434)`, and `w6d1_40_showoff_spread_anim_1_7_11_and_misc_states` (`tools/capture/nvse/catalogs/wave6d1_showoff_xnvse_events_observed.json`): `t0(1.0000,1.0000)\|t1(1.0000,1.0000)\|t11(1.0000,1.0000)`; zero DLL, PDB, or third-party source consulted; hypothesis: unprobed anim types and remaining scope/GMST details in `docs/spec-notes/nvse-stubs-persistent-fall-spread-unique.md`] |
| IsFormLoading | 0 [decision: the page is marked Incomplete with no summary, arguments or result; nothing to build from] |

Follow-ups: the three Incomplete pages need their text.

Left for batch 5 (37), with what each needs: the level-up menu's pages and points
(Get/SetLevelUpMenuCurrentPage, GetLevelUpMenuPoints, SetLevelUpMenuCanExitEarly,
ShowPerkMenu, ShowSkillMenu: the engine's menu owns its pages; a game↔engine channel is
needed), ShowPauseMenu, live explosions and projectiles (Get/SetExplosionRefRadius/Source,
GetProjectileRefIsStuck, SpawnTracingProjectile, SetForceDrawHitscanProjectiles,
SetProjectileTracerChanceOverride), the fast-travel checks (GetPCCanFastTravel,
GetPCHasScriptedFastTravelOverride), Improved Detection (IsActorInvisibleToPlayer,
HighlightAdditionalReferenceAlt), GetNumCombatActorsFromActor, ForceHitStaggerReaction,
ForceRecoilAnim, KillAllHostiles, GetCalculatedItemValue, GetCalculatedAPCost,
GetVATSMaxEngageDistance, GetVATSTargetable, ToANSIChar, GetHitLocationLingering,
PlayerHasNightVisionActive, PlayerIsDrinkingPlacedWater, GetIsActivationPromptShown,
IsPlayerLookingAround, GetSpellUsageNumEx, PlaceAtReticleAlt, RefillPlayerAmmo,
RemoveAllItemsShowOff.

## 9. `ShowOff:OnPOVChange` and preactivation events

- **`ShowOff:OnPOVChange`** [documented: GECK wiki,
  [ShowOff:OnPOVChange](https://geckwiki.com/index.php?title=ShowOff%3AOnPOVChange);
  observed 2026-11-24: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 +
  ShowOffNVSE Plugin 184, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`),
  isolated clean-room staging copy, committed probe
  `w6t2p2_03_showoff_on_pov_change_toggle`
  (`tools/capture/nvse/catalogs/wave6c_showoff_on_pov_change_thisalt.json`):
  `PROBE|w6t2p2_03_showoff_on_pov_change_toggle|init=1|to3p(n=1,arg=0,inCb=1,aft=0,s0=0,sP=1)|to1p(n=2,arg=1,inCb=1,aft=1)`;
  no DLL or source consulted]: fires when the player's camera perspective switches
  between first-person and third-person, with calling reference `Player` (`0x00000014`,
  `GetSelfAlt == Player`, `0::Player` filterable) and one integer argument (`1` =
  first-person, `0` = third-person). NVForever dispatches it from
  `Game::set_first_person` (fed every frame by `nvf_play::control::tell_scripts`) only
  when `senses.first_person` actually changes; on 1P -> 3P (`0`) it fires before
  clearing `senses.first_person` so `IsPC1stPerson` still reads `1` inside the callback
  and `0` afterward, while on 3P -> 1P (`1`) `IsPC1stPerson` reads `1` inside and after.
  Save restore syncs `senses.first_person` directly to the restored camera POV without
  emitting a spurious transition [design]. Free when no handler is registered.
- **`ShowOff:OnPreScriptedActivate`**, **`ShowOff:OnPreActivateInventoryItem`**, and
  **`ShowOff:OnPreActivateInventoryItemAlt`**: see
  [preactivation-events.md](preactivation-events.md). No extender DLL or source code
  was consulted.

## 10. `ShowOff:OnCompleteObjective`, `ShowOff:OnDisplayObjective` and `ShowOff:OnWeaponUnholster`

- **`ShowOff:OnDisplayObjective`** [documented: GECK wiki,
  [Category:Event Handlers (ShowOff NVSE)](https://geckwiki.com/index.php?title=Category:Event_Handlers_%28ShowOff_NVSE%29),
  `ShowOff:OnDisplayObjective`; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 +
  ShowOffNVSE Plugin 184, 2026-11-23, GSDocMitchellHouse (`0x00103DF9`), 10 official base
  masters, clean-room script probes `w1_3656_objectives_unholster_imod` (`StartQuest
  0x000E282D`, `SetObjectiveDisplayed 20 1`/`20 1`/`20 0`/`20 1`/`999 1` + `CompleteQuest`
  + `SetObjectiveDisplayed 60 1`) and `b3_so_ex_06_on_display_complete_objective`
  (`SetObjectiveDisplayed 0x00104C1C 10 1` -> `reg=1,hit=1,dispInside=0`) in #3679; no DLL
  or source consulted]: fires PRE-update when a quest objective transitions from hidden to
  displayed, with calling reference `None` (`00000000`) and two arguments `(quest,
  objective_index)` (`"first"` / `1::` filters the quest form; `"second"` / `2::` filters
  the integer objective index). Inside the callback, `GetObjectiveDisplayed` still reads
  `0` (PRE-update), and reads `1` after the call. Hiding (`0`), repeating display on an
  already-displayed objective (`1 -> 1`), undefined objective index (`999`), and
  completed/failed quests do not fire.
- **`ShowOff:OnCompleteObjective`** [documented: GECK wiki,
  [Category:Event Handlers (ShowOff NVSE)](https://geckwiki.com/index.php?title=Category:Event_Handlers_%28ShowOff_NVSE%29),
  `ShowOff:OnCompleteObjective`; observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 +
  ShowOffNVSE Plugin 184, 2026-11-23, GSDocMitchellHouse (`0x00103DF9`), 10 official base
  masters, clean-room script probe `w1_3656_objectives_unholster_imod` in #3679
  (`StartQuest 0x000E282D`, `SetObjectiveCompleted` `20 1`/`20 1`/`20 0`/hidden `30 1`,
  `SetObjectiveDisplayed 50 1` + `5 1` + `CompleteAllObjectives` firing `50` then `5`,
  `CompleteQuest` + `SetObjectiveCompleted 60 1`); no DLL or source consulted]: fires
  PRE-update when a **currently displayed** quest objective transitions from incomplete to
  completed, with calling reference `None` (`00000000`) and two arguments `(quest,
  objective_index)`. Inside the callback, `GetObjectiveCompleted` still reads `0`
  (PRE-update), and reads `1` after the call. Completing a hidden (undisplayed) objective,
  repeating completion (`1 -> 1`), un-completing (`1 -> 0`), undefined objective indices,
  and completed quests do not fire. `CompleteAllObjectives` iterates objectives in
  **`QOBJ` record order** (e.g., `50` then `5`, not ascending index order) and fires
  `ShowOff:OnCompleteObjective` only for currently displayed incomplete objectives.
- **`ShowOff:OnWeaponUnholster`** [documented: GECK wiki,
  [ShowOff:OnWeaponUnholster](https://geckwiki.com/index.php?title=ShowOff%3AOnWeaponUnholster);
  observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE Plugin 184,
  2026-11-23, GSDocMitchellHouse (`0x00103DF9`), 10 official base masters, clean-room
  script probe `w1_3656_objectives_unholster_imod` in #3679 (`Player.SetWeaponOut 0` /
  `Player.SetWeaponOut 1` with `Weap10mmPistol` `0x0000434F` -> `self=0x14, arg1=0x434F,
  IsWeaponOut=0`; `UnequipItem` + unarmed `Player.SetWeaponOut 1` -> `self=0x14, arg1=0,
  IsWeaponOut=0`); no DLL or source consulted]: added in ShowOff NVSE 1.80; fires at
  weapon draw START PRE-update so `IsWeaponOut` still reads `0` inside the callback.
  Calling reference (`GetSelf` / `GetSelfAlt` / `0::`) is the actor and the single
  argument (`"first"` / `1::`) is the actor's equipped or engine-held `WEAP` base form
  (e.g. `0x434F` for 10mm Pistol), or null form `0` when unarmed (NOT `Fists`
  `0x000001F4`). NVForever dispatches it at draw start in `Game::set_anim_state` (on
  `AnimAction::Equip` while holstered) and scripted `SetWeaponOut 1` (`nvse_hud.rs`),
  deduplicated via `ShowOffState::unholster_pending` so interleaved per-frame
  `set_weapon_out(actor, false)` calls during the draw and draw completion
  (`Game::set_weapon_out(actor, true)` / `hud_tick`) do not double-fire, while genuine
  draw cancellations (`AnimAction::Unequip`, `Equip` ending on an earlier frame without
  completing, `HolsterWeapon`, `SetWeaponOut 0`, or `forget_anim_state`) clear the latch;
  when an actor transitions directly to `weapon_out = true` without a prior `Equip`
  action, `set_weapon_out` / `hud_tick` still dispatches PRE-update while `IsWeaponOut`
  reads `0` [design]. Save restore writes `extra` directly without firing a spurious
  unholster event [design].
- **`ShowOff:OnWeaponHolster`** [documented: GECK wiki,
  [ShowOff:OnWeaponHolster](https://geckwiki.com/index.php?title=ShowOff%3AOnWeaponHolster),
  ShowOff 1.80]: runs whenever a weapon is holstered; the calling reference is the actor
  and the single argument the weapon. NVForever runs it as IsWeaponOut goes from 1 to 0
  (`Game::set_weapon_out`, `hud_tick` for `SetWeaponOut 0`, `HolsterWeapon`), which is
  when the put-away begins on a drawn body, with IsWeaponOut still 1 inside [hypothesis:
  from the unholster event's timing], and not for a dead actor [design] (#10037).
- [design] All these events short-circuit on `Game::handled(...)` before allocating
  argument vectors or resolving weapon forms, leaving unmodded vanilla gameplay
  unchanged with zero allocations. No ShowOff NVSE DLL, PDB, or C++ source code was
  consulted.

## 11. `ShowOff:OnFireWeapon`

- **`ShowOff:OnFireWeapon`** [documented: GECK wiki Category:Event Handlers (ShowOff NVSE),
  [SetEventHandlerAlt](https://geckwiki.com/index.php?title=SetEventHandlerAlt); observed:
  Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE Plugin 184, 2026-11-23,
  GSDocMitchellHouse (`0x00103DF9`), 10 official base masters, clean-room script probe
  `w1_3632_onfireweapon_and_forcejam` in #3679 (`SetEventHandlerAlt
  "ShowOff:OnFireWeapon"` with `begin Function { ref rWeap }`, `Player.FireWeapon` with
  `Weap10mmPistol` `0x0000434F` and 7-pellet Caravan Shotgun `0x000CD53A`); no DLL or
  source consulted]: dispatched when an actor fires a ranged weapon, with the firing actor
  reference as the calling reference (`0::` filter, `GetSelf`/`GetSelfAlt`, observed for
  `Player 0x14`; NPC-actor dispatch [documented: GECK wiki; hypothesis: unprobed in
  committed #3679 catalog]) and the `WEAP` base form as the single argument (`1::` /
  `"first"::` filter, `Begin Function { ref rWeapon }`, observed `0x434F` 10mm pistol and
  `0xCD53A` Caravan Shotgun).
- Dispatched from `Game::weapon_fired` (player shots) and `Game::projectile_fired`
  (NPC shots and scripted `FireWeapon` shots), deduplicated per `(frame, actor, weapon)`
  so `weapon_fired` followed by `projectile_fired` or a multi-pellet shotgun burst fires
  once per shot [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE Plugin
  184, 2026-11-23, GSDocMitchellHouse (`0x00103DF9`), 10 official base masters, probe
  `w1_3632_onfireweapon_and_forcejam` in #3679: `Player.FireWeapon` on the 7-pellet
  Caravan Shotgun `0x000CD53A` fires `ShowOff:OnFireWeapon` once, not 7 times].
- Is not suppressed by player god mode (`ToggleGodMode`), unlike JIP's
  `SetOnFireWeaponEventHandler` whose god-mode omission suppresses player firing
  [observed: 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas
  1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 + ShowOffNVSE 184 with the 10 official base
  masters, isolated clean-room staging copy (read-only `PrintToConsole` probe; zero writes
  to game install or Saves), committed probe `w6t2p3_04_fire_god_melee`
  (`tools/capture/nvse/catalogs/wave6_t2_observed_matches.json`):
  `PROBE|w6t2p3_04_fire_god_melee|norm(so=1,jp=1)|god(so=1,jp=0)|melee(so=1,jp=1)`; zero
  DLL, PDB, or third-party source consulted]. Excludes non-actors (e.g., trap activators)
  and melee weapons (`DNAM/animation_type` `0..=2`) during normal combat [hypothesis:
  non-actor exclusion unprobed; note scripted `Player.FireWeapon` on a melee weapon fired
  both handlers in `w6t2p3_04_fire_god_melee`].
- Free when no `ShowOff:OnFireWeapon` handler is registered (unmodded vanilla weapon
  firing is unchanged). No ShowOff DLL or source code was consulted.

## 12. `ListAddArray` and `ListAddList` append sentinel (`-2`)

- Both `ListAddArray` and `ListAddList` accept index `-2` to append elements at the end of the target FormList (returning `1`), while rejecting `-1` and indices past the end (`999`) with `0` [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE Plugin 184 + JIP LN NVSE 57.30 (5730), 10 official base masters, read-only `PrintToConsole` probe `w6d11_05_listaddarray_and_listaddlist_showoff` (`tools/capture/nvse/catalogs/wave6d11_lists_arrays_strings_aux_math.json`): `arr(a0=1:n2,mix=1:n4,emp=1,big=0)|neg(m2=1:n6,m1=0:n6,bad=1)|lst(l0=1:n8,m2=1:n10,big=0)`; no DLL or source consulted].

### `GetEquippedItems` high-bit mask (`w6d7p2_32`)
- **Nonzero high-bit mask returns empty list** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE Plugin 184`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, committed probe `w6d7p2_32_showoff_equipped_items_fixed` in `tools/capture/nvse/catalogs/wave6d7_showoff_equipped_mask.json`]: `GetEquippedItems (1 << 20)` returns `0` entries (`hi20=0`), while omitted/`0` returns all playable equipped items (`all=2`) (`PROBE|w6d7p2_32_showoff_equipped_items_fixed|eqItems(all=2,up=1,wp=1,hi20=0)|refs(w=1,l=1)|brk(t0=0,t50=2,t100=2)|ex=0`).

### Wave 6D-7 Live Observation (2026-11-25)
- **`GetEquippedObject` 0..19 parity with `GetOccupiedEquipSlots` and OOB observation** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE Plugin 184`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, catalog `tools/capture/nvse/catalogs/wave6d7_actors_avs_aid_slots_observed.json`, probe `w6d7p2_30_get_equipped_object_settled`]: slots `0..=19` match `GetOccupiedEquipSlots` bit-for-bit (`mask=20078|slotBits=20078|cnt=9|m(s1=1,s2=1,s5=1,s11=1)|oob(neg=00025B83,20=00025B83)`). Note: original FNV returned `00025B83` (Pip-Boy) for OOB slots `-1` and `20`, while NVForever keeps safe `0` for out-of-range slots.

## Wave 6D-8 Live Observations (2026-11-25)

- **ShowOff `GetNumActorsInRangeFromRef` bitmask flags `0/1/2/4`** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `ShowOffNVSE Plugin 184` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8p2_23_num_combat_and_range_active`: `PROBE|w6d8p2_23_num_combat_and_range_active|inC=1 r0=4 r1=3 r2=4 r4=1 c0=0 c1=0 c2=0 c4=0`]: inside `GSDocMitchellHouse` with 4 actors in range (including Doc Mitchell, the player, and 1 active combatant), flags `0` (all), `1` (exclude player), `2` (include dead), and `4` (in-combat only) returned `r0=4 r1=3 r2=4 r4=1`.
- **ShowOff `SetOwnershipTemp` REF-to-base normalization and cell mode** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `ShowOffNVSE Plugin 184` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8p2_36_setownershiptemp_fixed`: `PROBE|w6d8p2_36_setownershiptemp_fixed|ret1=1 eqB1=1 isB1=1 ret2=1 eqF2=1 retC=1 co1=1 pco1=1 isCO1=1 coEnd=1`]: passing an actor REF to `SetOwnershipTemp` normalizes to its base `NPC_` (`ret1=1 eqB1=1 isB1=1`), faction ownership succeeds (`ret2=1 eqF2=1`), and cell-mode `SetOwnershipTemp` sets cell ownership visible via `GetOwnerOfCell`, `GetParentCellOwner`, and `IsCellOwner` (`retC=1 co1=1 pco1=1 isCO1=1 coEnd=1`).

## Wave 6D-9 Live Observations (2026-11-25)

- **Container transfers (`DuplicateAllItems`, `RemoveAllTypedItems`, `RemoveAllItemsShowOff`, `RemoveAllItems`, `ResetInventory`)** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `ShowOffNVSE Plugin 184`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`; no DLL, PDB, or third-party source consulted, probe `w6d9_33_container_removeall_duplicateall_showoff_and_reset`: `PROBE|w6d9_33_container_removeall_duplicateall_showoff_and_reset|dup(s=4,d=4)|t0=4|t40(dG=0,sG=2)|so(r=1,dS=0,sS=6)|rmAll(s=0,d=4)|rst=0`]: confirms `RemoveAllTypedItems` with `typeCode=0` is a no-op (`t0=4`) while `40` transfers weapons (`t40(dG=0,sG=2)`), `RemoveAllItemsShowOff` returns `1` and transfers type `47` ingestibles (`so(r=1,dS=0,sS=6)`), `RemoveAllItems` empties the source, and `ResetInventory` resets the container.
  - `DuplicateAllItems` [observed]: the probe measured four items in each container after the copy. [hypothesis] Copies retain ownership and condition, include quest and non-playable items, clear equipped state and fire `OnAdd` once per distinct base item. The probe measured counts only.
- **`GetItemCanHaveHealth` & `AddItem` vs `AddItemOwnership` vs `AddItemHealthPercent`** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE Plugin 184`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`; no DLL, PDB, or third-party source consulted, probe `w6d9_40_item_health_base_object_and_additemhealthpercent`: `PROBE|w6d9_40_item_health_base_object_and_additemhealthpercent|bh(80->120)|can(11000)|add(79.92,0.999)|own=80.00|hp50(40.00,0.50,80.0)->60=60.00|hp150=79.92`]: confirms `GetItemCanHaveHealth` returns `1` for WEAP/ARMO and `0` for ALCH/MISC/KEYM (`can(11000)`), `AddItem` adds at `99.9%` (`79.92` of `80`), `AddItemOwnership` adds at `100%` (`80.00`), `AddItemHealthPercent 0.5` adds at `40.00` (`0.50`), and `AddItemHealthPercent 1.5` caps at `79.92` (`99.9%`).
- **`Get/SetRepairList` & `GetCalculatedItemValue` condition curve** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `ShowOffNVSE Plugin 184`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`; no DLL, PDB, or third-party source consulted, probe `w6d9_42_repair_list_get_set_and_calc_item_value_cond`: `PROBE|w6d9_42_repair_list_get_set_and_calc_item_value_cond|rl(0=1,sw=1,bad=1,rst=1)|val(100=748,50=265,25=94,0=0,s1k0=0)`]: confirms `SetRepairList` swaps valid `FLST` lists and rejects non-`FLST` forms (`bad=1`), and confirms `GetCalculatedItemValue` follows `base * cond^1.5` (`748, 265, 94, 0` on 750-cap Weap10mmPistol).

## 12. `ShowOff:OnShowCornerMessage`

- **`ShowOff:OnShowCornerMessage`** [hypothesis: two mods' scripts in the Forever-Sunset
  author's Nuclear Sunset list register it with `SetEventHandlerAlt`, 2026-12-13; exact
  mod versions, files, and reader tool not recorded here; we have not read a page for it,
  and no capture of the original was made]: a handler gets, in this order, the message's
  text, its icon path, its sound path and its seconds [hypothesis: the parameters Smooth
  Notifications' handler declares].
- Sent for every corner message, NVForever's own too (challenges, "Game saved"), inside the
  queueing call (§7), its text with the codes replaced (ext-format.md §6) [design, #11134].
  A message without an icon gives the default one's
  path, the sound path is empty [hypothesis, both].
- Such a mod draws the messages itself and moves the original's `HUDMainMenu/Messages` off the
  screen once, when the game loads [hypothesis: the same script], so its `x` and `y` are written
  only when their values change (`ui_hud::write`), as `Info`'s and `ReticleCenter`'s.
- The mod moves its box half a row for each new message [hypothesis: the same mod's shift
  function]: its pictures and texts copy the box's `x` and `y` inside a box with `locus` on,
  so on screen the box's place counts twice. That is the layout's rule, not an error.

## 13. ShowOff:OnPlayerJump

[observed] 2026-12-27, Fallout: New Vegas 1.4.0.525 (`040020D0`), xNVSE 6.4.9,
ShowOffNVSE 184, JohnnyGuitarNVSE 528, JIP LN NVSE 57.30 (`5730`), 10 official
base masters, Goodsprings. Isolated staging copy, console-only `PrintToConsole`
probe. No DLL, PDB or third-party source consulted.

Both `SetEventHandler` and `SetEventHandlerAlt` returned 1. Each grounded
`Player.Jump` fired once (count 1, then 2), with Player (`00000014`) as
`GetSelfAlt` and no arguments (extra ref and float parameters read
zero). An airborne retry (`IsInAir == 1`), `rNpc.Jump` on a spawned actor
(`0x104C7F`) and a 120-unit `Player.SetPos Z` lift followed by a fall and
landing produced no additional calls.

Probe `jump_final` in `tools/capture/nvse/catalogs/issue10261_showoff_player_jump.json`.
For the recorded run, stage this probe alone in an isolated copy. Set the loop
interval to 1, center on Goodsprings and wait 60 ticks after enabling controls.
Inside the loop's `wt > 0` branch, call the compiled `nvseprobe_jump_sample.gek`
when `*np_ph == 2` before decrementing the wait counter. Console output:

```text
PROBE|jump_ready|r0=1 r1r=1 r1n=1 r2=1 rold=1 air=0 z=8283.41
PROBE|after_jump1|air=0 z=8283.41 c0=0 c1r=0 c1n=0 c2=0 cold=0
PROBE|jump_h0|c=1 self=00000014 isP=1 inAir=0 z=8283.43
PROBE|jump_h1ref|c=1 self=00000014 isP=1 a1=00000000 a1IsP=0
PROBE|jump_h1num|c=1 self=00000014 a1=0
PROBE|jump_h2|c=1 self=00000014 a1=00000000 a2=00000000
PROBE|jump_old|c=1 self=00000014 isP=1
PROBE|jump_midair|air=1 z=8304.86 maxZ=8301.26 c0=1 c1r=1 c1n=1 c2=1 cold=1
PROBE|after_midair_jump|air=1 c0=1
PROBE|after_land|air=0 z=8288.54 c0=1
PROBE|after_npc_jump|c0=1
PROBE|after_fall|air=0 z=8284.34 c0=1
PROBE|jump_h0|c=2 self=00000014 isP=1 inAir=0 z=8284.34
PROBE|jump_h1ref|c=2 self=00000014 isP=1 a1=00000000 a1IsP=0
PROBE|jump_h1num|c=2 self=00000014 a1=0
PROBE|jump_h2|c=2 self=00000014 a1=00000000 a2=00000000
PROBE|jump_old|c=2 self=00000014 isP=1
PROBE|jump_final|air=1 maxZ=8301.26 z=8323.64 c0=2 c1r=2 c1n=2 c2=2 cold=2
```

## 14. Player statistics, skill books and the quest journal

[documented: GECK wiki event pages linked below, public behavior documentation
only, no extender source or binaries consulted] Register with SetEventHandler or
SetEventHandlerAlt.

- [ShowOff:OnPCMiscStatChange](https://geckwiki.com/index.php?title=ShowOff%3AOnPCMiscStatChange)
  `begin Function { int iStatCode, int iModVal, int iNewVal }`
  (1.50) runs on the player after a vanilla counter changes. Integer arguments
  are the stat code, signed change and new value, in order. Extra stats are separate.
  [design] Compare integer totals before and after, including discovered markers,
  so fractional progress only reports a change when the whole counter changes.
- [ShowOff:OnReadBook](https://geckwiki.com/index.php?title=ShowOff%3AOnReadBook)
  `begin Function { rBaseBook }`
  (1.60) runs on the player after reading and before the UI notice. Its sole
  argument is the base book. [design] Use the successful skill-book read in
  skill-books.md. Picking up a book or viewing BookMenu alone does not read it.
- [ShowOff:OnQuestAdded](https://geckwiki.com/index.php?title=ShowOff%3AOnQuestAdded)
  `begin Function { ref rQuest }`
  (1.50) supplies the quest when it first appears in the journal or the added
  notice appears. [design] No caller (None, 0). Use the journal rule in
  quest-messages.md section 5, a named quest with a displayed or completed
  objective. Remember insertion before calling handlers, even without listeners.
  Older saves with a visible entry already count as listed. Earlier hidden
  entries cannot be inferred when the save lacks insertion history.

## 15. `ShowOff:OnLockpickMenuClose`

[observed] 2026-12-27, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9,
ShowOffNVSE 184, JIP LN NVSE 57.30, JohnnyGuitarNVSE 528, lStewieAl's Tweaks 1005,
10 official base masters (listed in the catalog), starting in
`GSProspectorSaloonInterior` in an isolated copy. No install or save writes.
No DLL, PDB or third-party source consulted.

Both `SetEventHandlerAlt` (h1i) and `SetEventHandler` (hold) registered.
The one-integer handler saw the floor safe as `GetSelfAlt` (zero on practice
Exit) with `GetActiveMenuMode` still 1014. JIP reported menu 1014 closing.

- Manual pick: `OnLockpickSuccess`, then code 0 (unlocked).
- Force success (3/3 in v8 B/E and v10): code 1 (locked), `OnLockpickSuccess`,
  code 0 (unlocked).
- Force failure (2/2 in v8 C and v11): code 1 (locked), `OnLockBroken`, then
  menu close with `GetLocked` 2. No second ShowOff event.
- Exit: code 3 with pins remaining, at zero pins or on practice Exit.
- Scripted `CloseActiveMenu`: zero ShowOff calls (v8 D, c1i stayed at 4 as
  cmc rose from 3 to 4). Code 2 was never observed.

For #9045 the xNVSE handlers received the safe as their first argument.
`OnLockpickBroken` saw one pin before removal. At zero pins the menu stayed
open with no ShowOff call until Exit. Failed forcing in v11 left the pin
intact and cpbrk at zero. The success lines show event order. Only the
subsequent h1i sampled the unlocked state in those captures.

Replay probe `lockpick_close_watch` in
`tools/capture/nvse/catalogs/issue10340_showoff_lockpick_menu_close.json`.
Stage it alone with its helpers and use `script_lines` as `gr_nvseprobe.txt`
in place of the generated startup script. Enter the cell and wait for ready.
The observer uses temporary counters and read-only `PrintToConsole` output.
It samples menu and pin changes and adds a lock read inside the success
handler. Supply the fixtures and inputs manually in fresh isolated sessions:

1. Activate floor safe 0010873F with pins available. Choose Exit (button 10).
   Reopen and use `CloseActiveMenu` separately.
2. Try Force Lock (button 9) on level 1 at skill 115 and level 100 at skill
   100. Repeat with one pin. Record both outcomes.
3. Open `ShowLockPickMenu 1` and choose Exit.
4. Pick a level 1 lock manually with A. On level 100 with one pin, hold A
   off angle until it breaks. Wait for the zero-pin sample before Exit.

The original runner used `WriteStringToFile` to write `nvseprobe_out.log`.
These verbatim excerpts are grouped by capture file (v7, v8, v9, v10, v11,
v15, v16, whose run header says v17). Counters include warmups and reset
between runs. The replay replaces runner checkpoints with state samples.

```text
PROBE|ready|r0=1 r1i=1 r2i=1 rold=1 rmc=0 rbrk=1 rsuc=1 safe=0010873F locked=1 pins=20 lockpick=115 soVer=184
PROBE|h1i|c=1 self=0010873F a1=3 safeLocked=1 mm=1014
PROBE|hold|c=1 self=0010873F isSafe=1 safeLocked=1 mm=1014
PROBE|onmenuclose|c=1 menu=1014 safeLocked=1 mm=0

PROBE|ready|r1i=1 r2i=1 rmc=0 rbrk=1 rsuc=1 safe=0010873F pins=30 lockpick=115 soVer=184
PROBE|caseA_click_exit|mm=1014 locked=1
PROBE|h1i|c=1 self=0010873F isSafe=1 a1=3 safeLocked=1 mm=1014
PROBE|onmenuclose|c=1 menu=1014 safeLocked=1 mm=0
PROBE|caseA_done|mm=0 locked=1 c1i=1 cmc=1
PROBE|caseB_click_force|mm=1014 locked=1 lockLvl=1 skill=115
PROBE|h1i|c=2 self=0010873F isSafe=1 a1=1 safeLocked=1 mm=1014
PROBE|onlockpicksuccess|c=1 a1=0010873F mm=1014
PROBE|h1i|c=3 self=0010873F isSafe=1 a1=0 safeLocked=0 mm=1014
PROBE|onmenuclose|c=2 menu=1014 safeLocked=0 mm=0
PROBE|caseB_done|mm=1008 locked=0 c1i=3 cmc=2 cbrk=0 csuc=1
PROBE|caseC_click_force|mm=1014 locked=1 lockLvl=100 skill=100
PROBE|h1i|c=4 self=0010873F isSafe=1 a1=1 safeLocked=1 mm=1014
PROBE|onlockbroken|c=1 a1=0010873F mm=1014
PROBE|onmenuclose|c=3 menu=1014 safeLocked=2 mm=0
PROBE|caseC_done|mm=0 locked=2 c1i=4 cmc=3 cbrk=1 csuc=1
PROBE|caseD_closeactive|mm=1014 locked=1
PROBE|onmenuclose|c=4 menu=1014 safeLocked=1 mm=1014
PROBE|caseD_done|mm=0 locked=1 c1i=4 cmc=4
PROBE|caseE_click_force|mm=1014 locked=1 lockLvl=1 skill=115
PROBE|h1i|c=5 self=0010873F isSafe=1 a1=1 safeLocked=1 mm=1014
PROBE|onlockpicksuccess|c=2 a1=0010873F mm=1014
PROBE|h1i|c=6 self=0010873F isSafe=1 a1=0 safeLocked=0 mm=1014
PROBE|onmenuclose|c=5 menu=1014 safeLocked=0 mm=0
PROBE|caseE_done|mm=1008 locked=0 c1i=6 cmc=5 cbrk=1 csuc=2

PROBE|case3_open_practice|mm=0
PROBE|case3_before_exit|mm=1014
PROBE|h1i|c=1 self=00000000 isSafe=0 a1=3 safeLocked=1 pins=21 mm=1014
PROBE|onmenuclose|c=8 menu=1014 safeLocked=1 pins=21 mm=0
PROBE|case3_done|mm=0 c1i=1 cmc=8

PROBE|case3_force_lastpin|mm=1014 locked=1 pins=1
PROBE|h1i|c=1 self=0010873F isSafe=1 a1=1 safeLocked=1 pins=1 mm=1014
PROBE|onlockpicksuccess|c=1 a1=0010873F mm=1014
PROBE|h1i|c=2 self=0010873F isSafe=1 a1=0 safeLocked=0 pins=1 mm=1014
PROBE|onmenuclose|c=8 menu=1014 safeLocked=0 pins=1 mm=0
PROBE|case3_done|mm=1008 locked=0 pins=1 c1i=2 cbrk=0 cpbrk=0 cmc=8

PROBE|ready|r1i=1 rmc=0 rbrk=1 rpbrk=1 rsuc=1 safe=0010873F soVer=184
PROBE|case3_force_lastpin|ftry=0 mm=1014 locked=1 pins=1
PROBE|h1i|c=1 self=0010873F isSafe=1 a1=1 safeLocked=1 pins=1 mm=1014
PROBE|onlockbroken|c=1 a1=0010873F pins=1 mm=1014
PROBE|onmenuclose|c=8 menu=1014 safeLocked=2 pins=1 mm=0
PROBE|case3_res|ftry=0 mm=0 locked=2 pins=1 c1i=1 cbrk=1 cpbrk=0 cmc=8

PROBE|HOLD_A|tag=case2_1 mm=1014 locked=1 pins=25
PROBE|onlockpicksuccess|c=1 a1=0010873F mm=1014
PROBE|h1i|c=1 self=0010873F isSafe=1 a1=0 safeLocked=0 pins=25 mm=1014
PROBE|onmenuclose|c=4 menu=1014 safeLocked=0 pins=25 mm=0
PROBE|case2_res|try=1 mm=1008 locked=0 pins=25 c1i=1 cpbrk=1 csuc=1 cmc=4

PROBE|ready|r1i=1 rmc=0 rpbrk=1 safe=0010873F soVer=184
PROBE|onmenuclose|c=1 menu=1014 safeLocked=1 pins=5 mm=1014
PROBE|HOLD_A|tag=lastpin mm=1014 locked=1 pins=1
PROBE|onlockpickbroken|c=1 a1=0010873F pins=1 mm=1014
PROBE|lastpin_before_exit|mm=1014 locked=1 pins=0 c1i=0 cpbrk=1 cmc=1
PROBE|h1i|c=1 self=0010873F isSafe=1 a1=3 safeLocked=1 pins=0 mm=1014
PROBE|onmenuclose|c=2 menu=1014 safeLocked=1 pins=0 mm=0
PROBE|lastpin_after_exit|mm=0 locked=1 pins=0 c1i=1 cpbrk=1 cmc=2
```

[design] Emit at accepted Force input (also with the spare-lock tweak), successful
opening and explicit Exit. Use the session target, never the object's identity.
Practice uses a null caller throughout (only Exit probed). Generic teardown and
unlocks outside the menu do not synthesize a ShowOff action.

## Review Graduation Batch (2026-12-28)

Clean-room black-box observation in Fallout: New Vegas 1.4.0.525 (`040020D0`) + xNVSE
6.4.9 + JIP LN 57.30 + JohnnyGuitarNVSE 528 + ShowOffNVSE 184, `GSDocMitchellHouse`
(`0x00103DF9`), 10 official base masters, isolated staging copy (`harness.py emit` on
`tools/capture/nvse/catalogs/review_grad_jg_jip_showoff_20261228.json`, probe
`rg26_06_showoff_reset_fade_vats`; zero DLL, PDB, or third-party source
consulted):

```text
PROBE|rg26_06_showoff_reset_fade_vats|ri=0,1,0,0|fd=0,-1,-1|vt=1,0,0
PROBE|rg26_06b_showoff_sayto_status_clear|st=1,1|cmb=0|st3=0,0,0|clr2=1,0,0|clr1=1,0
```

- **`ResetInteriorAlt` / `IWantThisRoomCleanRightNow`**: exterior `CELL` (`0x000DDF1C`)
  returns `0`, interior `CELL` (`0x000B9352`) returns `1`, and non-`CELL` (`0x00015169`)
  returns `0` (`ri=0,1,0,0`), confirming exterior-cell refusal [observed]; next-load
  respawn revival remains [documented], and interior acceptance for alias
  `IWantThisRoomCleanRightNow` is inferred from the shared handler.
- **`GetActorFadeState`**: loaded actor (`DocMitchellRef` `0x00104C0F`) returns `0`,
  unloaded actor (`Trudy` `0x00104C6D`) returns `-1`, and non-actor reference (`0x00103E61`)
  returns `-1` (`fd=0,-1,-1`) [observed]; non-zero fade states remain unbuilt in NVForever.
- **`GetVATSTargetable`**: loaded living actor returns `1`, unloaded actor returns `0`,
  and non-actor door reference without destruction data returns `0` (`vt=1,0,0`)
  [observed]; engage range and LOS remain unchecked in NVForever.
- **`SayTo_GetTopic` / `SayTo_GetTopicInfo`**, **`GetNumCombatActorsFromActor`**,
  **`IsPlayerLookingAround`**, **`PlayerIsDrinkingPlacedWater`**, and
  **`PlayerHasNightVisionActive`**: all return `0` in their silent / out-of-combat /
  stationary / not-drinking / unscoped-daytime baselines (`st=1,1|cmb=0|st3=0,0,0`)
  [observed]; active-speech, combat-ally, turn-threshold, drink-window, and night-window
  edge cases remain [hypothesis].
- **`ClearShowOffSavedData`** (kept in `review`): after calling `AuxTimerStart` for
  `"*rg26_tmp"`, `"_rg26_pub"`, and `"rg26_prv"` on `Player` and then calling
  `ClearShowOffSavedData 0 2` followed by `ClearShowOffSavedData 0 1`, post-call
  `AuxTimerTimeLeft > 0` read `clr2=1,0,0` (only `"*rg26_tmp"` active) and `clr1=1,0`
  (pre-call existence of the persistent timers was not printed and `"rg26_prv"` was not
  restarted before mode `1`, so timer deletion is not yet independently proven; row stays
  in `review` pending a follow-up probe with pre-call checks).
- **Wave 4 Live Observation (`ClearFileCacheShowOff` / `CloseFileSO` `toClearType`, 2026-12-29)** [documented: GECK wiki `ClearFileCacheShowOff` (`toClearType = 0` targets cached INI files under `Data\Config\` / INI base; `toClearType = 1` targets cached JSON files relative to the game root folder, where the exe is); observed 2026-12-29, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `JohnnyGuitarNVSE 5.28 (528)` + `ShowOffNVSE 1.84 (184)`, 10 official base masters, isolated clean-room staging, standalone probe `tools/capture/probes/closefileso_clear_type/closefileso_clear_type_probe.gek` and companion harness-safe `ClearFileCacheShowOff`-only catalog `tools/capture/nvse/catalogs/w4_closefileso_clear_type_20261229.json`; no DLL, PDB, or third-party source consulted]: `toClearType = 0` evicts only the INI cache (`rI0=1`, `vI0=0`, `rJ0=0`, `vJ0=88`), `toClearType = 1` evicts only the JSON cache (`rI1=0`, `vI1=77`, `rJ1=1`, `vJ1=22`), and `toClearType = 2` evicts neither (`rI2=0`, `vI2=77`, `rJ2=0`, `vJ2=88`); the `CloseFileSO` alias behaves identically (`rCI1=0`, `rCJ1=1`, `rCJ2=0`), and the read-only catalog probe matches (`rI1=0`, `vI1=77`, `rJ1=1`, `rI2=0`, `rJ2=0`, `rI0=1`, `vI0=0`, `rJ0=0`, `rJ1b=1`).
  `PROBE|w4_closefileso_t12|rI1=0|vI1=77|rJ1=1|vJ1=22|rI2=0|vI2=77|rJ2=0|vJ2=88`
  `PROBE|w4_closefileso_t0|rI0=1|vI0=0|rJ0=0|vJ0=88|rCI1=0|rCJ1=1|rCJ2=0`
  `PROBE|w4_closefileso_clear_type|rI1=0|vI1=77|rJ1=1|rI2=0|rJ2=0|rI0=1|vI0=0|rJ0=0|rJ1b=1`

## Wave 2 Top-20 Real-Mod Review Live Observations (2026-12-29)

- **`ClickMenuTile` hidden target, `Menu#<id>` prefix, and button click** [observed 2026-12-29, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN 57.30` + `JohnnyGuitar 528` + `ShowOffNVSE 184`, 10 official base masters, isolated staging in `GSDocMitchellHouse` (`0x00103DF9`), catalog `tools/capture/nvse/catalogs/review_grad_top20_wave2_20261229.json`; no DLL or source consulted]: in menu `1027`, clicking a hidden target button (`visible=0`) returned `1`, `Menu#1027/...` returned `0`, clicking a nonexistent child suffix returned `0`, and clicking the continue button returned `1` while same-frame `GetActiveMenuMode` remained `1027` (`PROBE|w2_02_clickmenutile|open=1,m0=1027|mid=0|hid=1|ch=0|cont=1,m1=1027,m2=0`).
- **`SetEnableParent` parent binding, `0` non-clearing, and arity** [observed 2026-12-29, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN 57.30` + `JohnnyGuitar 528` + `ShowOffNVSE 184`, 10 official base masters, isolated staging in `GSDocMitchellHouse` (`0x00103DF9`), catalog `tools/capture/nvse/catalogs/review_grad_top20_wave2_20261229.json`; no DLL or source consulted]: setting an enable parent on a placed reference returned `0` and updated `GetParentRef`, but same-frame `Disable 0` on the parent left child `GetDisabled` at `0`; passing `0` (`rNull`) returned `0` without clearing `GetParentRef` (`pr0=0`, discrepancy previously observed in NVForever's `nvse_showoff4.rs` which cleared on `0`, resolved below), self-parent left `GetParentRef` non-zero, and a 2-argument call failed to compile (`oppC=0`) (`PROBE|w2_15_setenableparent|set=0,pr=1|prop=0->0|clr=0,pr0=0,dClr=0|self=0,prS=0|oppC=0`).

## Live Observation: `SetEnableParent` / `SetParentRef` (2026-12-29)

- **`SetEnableParent` / `SetParentRef` null non-clearing, omitted clear, self-parent, and multi-tick propagation** [observed 2026-12-29, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN 57.30` + `ShowOffNVSE 184`, 10 official base masters, isolated interior staging cell, catalog `tools/capture/nvse/catalogs/fix_set_enable_parent_null_and_propagation_20261229.json`; no DLL or source consulted]: disabling/enabling the parent kept the child's prior `GetDisabled` state on the same frame (`d0=0`, `e0=1`) and updated on subsequent ticks (`d1=1`, `e1=0`; exact tick latency within the wait window is not pinned to a single tick); passing explicit null `0` keeps the existing parent (`keep(z=1)`), passing self binds `GetParentRef` to self (`sEq=1`), omitting the argument compiles and clears `GetParentRef` to `0` (`omit(c=1,clr=1)`), and alias `SetParentRef` compiles and binds `GetParentRef` (`al=1`): `PROBE|fix_sep_01_setenableparent|dis(p=1,d0=0,d1=1)|en(e0=1,e1=0)|keep(z=1,self=0,sEq=1)|omit(c=1,clr=1)|al=1`. NVForever (`crates/fnv-extender/src/nvse_showoff4.rs`) is scoped here to argument handling: clearing only on omitted arg, preserving the existing parent on explicit null `0` or non-reference forms, and safely cycle-guarding self-parenting in `World::enabled_inner`. `[known difference]`: NVForever currently propagates parent `Disable`/`Enable` state synchronously rather than deferring to subsequent ticks (deferred multi-tick propagation in `fnv-sim` is a separate follow-up; persistence and opposite-state/pop-in preservation remain unverified).
