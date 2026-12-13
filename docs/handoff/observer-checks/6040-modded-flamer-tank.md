# Where does a modded Flamer's (or Minigun's) tank sit in third person?

Priority: P3
Needs: a person at the keyboard or screenshots; any save; the Flamer and its Expanded
Fuel Tanks (or the Minigun and one of its mods)
Spec: #6040, [weapon-mods.md](../../spec-notes/weapon-mods.md) §3 "Held in third person"

Ours: a combination's `MWD` model that is a ground object (`…GO.nif`, `…_GO.nif`) is held
as the file without `GO` where one is shipped, so the Flamer with Expanded Fuel Tanks
holds `flamerExpandedTanks.nif`: the gun in the hands, the bigger tank on the back
(`Bip01 Spine2`), as the plain Flamer [hypothesis: the masters' own first-person forms
for these combinations name exactly those files; observed in the data, not on screen].
Before #6040 the ground object was held, the tank fused to the gun, floating beside the
player. A dropped modded weapon still draws the ground object.

1. Third person, Flamer (`player.additem 0000432D 1`) and Expanded Fuel Tanks
   (`player.additem 0010C85F 1`); attach the mod from the Pip-Boy, equip and draw. A
   screenshot from the side and from behind: is the tank on the player's back (as with the
   plain Flamer), or held with the gun in the hands?
2. Holster it: does the tank stay on the back?
3. The same with the Minigun (`0000433F`) and its slot-1 mod (WEAP `WMI1`; the record's
   `MWD1` is `minigunHiSpeedMotorGO.nif`): is the ammunition backpack on the back?
4. Drop the modded Flamer: what lies on the ground (one piece, gun and tank)?
