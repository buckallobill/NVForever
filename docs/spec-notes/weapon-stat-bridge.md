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
flag sets.

Not in this sync:

- On Hit, sight field of view, scope, models, sounds, mods: they reach the engine by readers
  of their own (weapon-mods.md, weapon-scopes.md, weapon-sound-bridge.md).
- Weapon type, grip, attack and reload animation: the poses and clips come from the actor
  records' weapons; changing combat's half alone would part the two.
- Which weapon an NPC picks from its inventory: still by the record's damage.
- Rumble, and the item's value and weight.
