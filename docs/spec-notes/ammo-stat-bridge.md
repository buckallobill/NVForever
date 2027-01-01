# Session ammunition in combat

[design] Script setters update Game::ammo_traits, but shot chains and both
spent-item consumers read CombatForms::ammo. Refresh that table before attacks
and menus. Use winning records and clone snapshots for names (FULL, ONAM,
QNAM), flags, value, weight, clip rounds, projectile, count, casing and RCIL
membership. Skip missing bases and unrelated forms. Restore the underlying
Code Mod or authored entry when the session changes.

[documented: schemas/fnv/objects.json, AMMO DATA and DAT2; spent-ammo-items.md]
Bits 0 and 1 denote resistance bypass and non-playability. Recovery uses
percentage points (0 to 100).

[design] Resolve AMEF traits once in session_effects. Launch still resolves
projectile overrides for clone identity. DATA/speed (trait 0) remains getter-only
for shots until vanilla ammo speed is bridged.

[design] Updating clip_rounds exposes the value on AmmoStats. It does not
change the weapon magazine or introduce a new reload rule. The HUD uses
the abbreviation and the wheel and Pip-Boy prefer the short name.

[hypothesis] Probes cover the setters and getters. We have not yet captured
live shots or spent-item outcomes after these edits in the original game.

[design] As with weapons, clamp scripted projectile counts to 0..=255 only
when projecting into combat to bound work per shot. Script getters retain
the full count.

[design] Base AMMO effect lists and SetAmmoName field overrides survive a
load. SetName and LNSetName overrides clear like those on other forms
(see item-fields.md "Loads" and ext-save.md section 7).
Temporary clones and cloned effect references also clear. Starting a fresh
game removes the previous script layer.

[design] Apply only fields with active script edits over runtime patches.
Casing and percentage are independent, as are playability and other flags.
Materialize ammo before resolving weapon references in each sync pass so
a weapon can select a newly cloned round in the same update.
