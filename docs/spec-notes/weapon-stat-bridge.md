# Weapon stats set by scripts (`SetAttackDamage`, `SetWeapon…` -> combat)

## 1. The gap (#2272)

The extenders' weapon setters change a WEAP field for the session, and the getter of the
same name reads the new value [documented: each function's GECK wiki page]. In NVForever
combat kept the record's figures: after `SetAttackDamage 200` on the 10mm pistol
`GetAttackDamage` gave 200 and the next hit did the damage of an unchanged pistol
[observed: NVForever, Goodsprings general store, no spread]. That the original's fights use
the changed base form is what the functions are for [hypothesis: not captured for this
note; `GetCalculatedWeaponDamage` follows the setters there, weapon-data-fields.md].

## 2. The sync

[design] `nvf_play::combat::script_weapon_stats` lays the changes over the one table combat,
the NPCs' fights and the Pip-Boy's weapon card read, `CombatForms::weapons`:

- It runs before `PlaySet::Activation` (attacks) and after `PlaySet::Scripts` before
  `PlaySet::Ui` (menus), and does nothing while `Game::weapon_stat_revision` and
  `Game::clones_revision` stand still. A script that sets the value a field already has
  moves neither.
- Each sync starts from the unscripted stats, so nothing adds up. Different fields of one
  weapon combine, and the last value set to one field stands, whichever mod set it.
- A `TempCloneForm` copy has no record. It gets its original's stats, its original's
  changes and its own, in that order, as the getters read it.
- Code Mods' runtime changes to the same weapon stay underneath: they are built on the
  record (`CombatForms::original_weapon`), and the script changes are laid on again after.
- The weapon in use follows (`Cycle::restat`): the magazine's size, the rounds a shot,
  automatic fire, the recharge and the attack speed, for the player and for NPCs. Rounds
  past a smaller magazine go back to what is carried. A larger magazine fills at the next
  reload. A weapon that no longer takes the loaded ammunition is loaded anew.
- Changes last as long as the getters keep them (the session). A new game has the
  records' stats.

A value outside its field's range is brought into it. An actor value code that does not
exist, or a form that is no ammunition, projectile or effect, changes nothing.

## 3. The fields

Attack damage, clip, health, ammunition; critical damage, multiplier, effect and flags;
ammunition a shot, attack and animation multipliers, shots a second, fire rate, semi-automatic delays,
jam and reload times, spread, ranges, reach, aim arc, projectile and count, regeneration
rate, limb damage, VATS chance and action points (counted only with their "Override" flag,
as in the record), skill, resistance, skill and Strength requirements, impulses, both
flag sets; the weapon type, the attack and reload animation and the clip mod's reload (§4).

Not in this sync:

- On Hit, sight field of view, scope, models, sounds, mods: they reach the engine by readers
  of their own (weapon-mods.md, weapon-scopes.md, weapon-sound-bridge.md).
- Rumble, and the item's value and weight.

Which weapon an NPC picks from its inventory is handled separately in the simulation: it now
reads `SetAttackDamage` overrides via `World::effective_weapon_damage` [design], preserving
projectile/explosion choice damage and per-field clone inheritance [hypothesis: the original's
NPCs choose by the changed base-form value].

## 4. The type, the grip and the animations

`SetWeaponType`, `SetWeaponHandGrip`, `SetWeaponAttackAnimation`, `SetWeaponReloadAnim` and
`SetWeaponModReloadAnim` choose the clips a weapon is held, fired and reloaded with. Before
this, a 10mm pistol set to type 5 read back 5 and still fired with `1hpattackright.kf`
[observed: NVForever, Goodsprings general store].

- **The numbers.** Attack animation and grip are taken as their getters answer them: the
  place in `GetWeaponAttackAnimation`'s list (0 the default, 1 `Attack3`, 9 `AttackRight`),
  and 0 for the default grip, 1-6 for HandGrip1-6 [observed: the numbers in mods' own
  scripts, read 2026-12-28 as text, from the `nvse/plugins/scripts` files or the plugin's
  script source (`SCTX`). Attack animation: 1 and 6 in Unofficial Patch NVSE Plus 1.5.3
  (plugin), 9 in Nail Gun Semi Auto 1.0.0 (`gr_NailGunFixer.txt`), 14 and 16 in New Vegas
  Animation Overhaul - Throwverhaul 1.1.0 (`gr_GrenadeThrow.txt`). Grip: 0 in Throwverhaul
  1.1.0 (`gr_Dynamite.txt`)]. That the original takes them as the getters' numbers is not
  captured [hypothesis]. The record's own codes (from 26 and from 230) are taken too [design]. The type
  is 0-13 and the reload 0-22, as in the record. A number that names nothing leaves the
  record's value.
- **Two tables.** Combat's weapon has the type, the attack and the reload; the stance, the
  draw and aim clips and the grip come from the actor records' weapons. `weapon_anims`
  (nvforever) brings those in step on the same revisions, a frame later at most [design].
- **Copies.** A `TempCloneForm` copy gets its original's actor record, so it is held and
  drawn as its original is, and then its own changes.
- **A weapon in the hand** is taken up again when its type changes, the player's also when
  its grip does, through the queue `ReloadEquippedModels` fills [design]: an NPC puts it in
  its holster and draws it. A gun's shot and reload times are looked up again from the new
  clips. A gun turned into a melee weapon, or the other way round, is loaded anew.
- **A stance the pack or the game has no clips for** plays none, as a record with that type
  would.

## Runtime ammunition lists

- [design] Before resolving scripted weapon fields, project each edited FLST and
  temporary FLST copy into combat using the same ordered members the script
  getters read. The winning records and scripts supply the identities and order.
  Combat still filters out members without AMMO records. An absent list without
  a record or clone supplies no choices.
- [design] Track mutable access to saved additions and session replacements,
  including restore, alongside clone changes. A mutable borrow can invalidate
  the cache even if a command makes no edit. Restore the previous combat entries
  before each rebuild and drop temporary entries on session replacement.
  Unedited lists keep their record values.
- [design] Recheck the held weapon after either table changes. Keep a valid
  loaded round and use the existing equip path when it becomes invalid.
  [hypothesis] The original game's precise reload timing after a scripted list
  removal is unverified.
