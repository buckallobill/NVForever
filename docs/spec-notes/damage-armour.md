# Damage through armour: what the original does to one hit

What the original makes of one landed shot between the weapon's damage and the Health the
target loses: the order of the critical bonus, the ammunition's multiplier, Damage
Threshold, the 20 % floor, Damage Resistance and the body part's multiplier. Measured, not
read from any page; `fnv_combat::damage::hit` implements it. The steps before these (skill,
condition, perks) are combat-rules.md §3.

**How it was measured** [observed 2026-11-21]: the damage parity matrix (issue #3163,
`tools/capture/damage_parity.py`, tools/capture/README.md). The player, at level 50 with
Guns and Energy Weapons 50, Strength and Luck 5, no Bloody Mess, a weapon in full
condition and no spread, fired single shots from 300 units at one freshly placed actor
after another on the Searchlight Airport runway: 10 weapon and ammunition pairs on 14
actor records, 673 hits. Each hit's Health damage, body part and critical flag were read
with JIP LN's GetHitHealthDamage, GetHitLocation and GetHitExtendedFlag, the target's
DamageThreshold and DamageResist with GetActorValue. Difficulty was Normal. The rows stay
private; the figures below are single hits from them. JIP LN was loaded, and the capture
doesn't say which of its game patches were on; the owner's install had no JIP LN settings
file on 2026-10-25 (ai-observer-jip.md §5). They matter for the order of DR and DT
alone (§2), so rows with both are marked **DT first** below.

**The second capture** [observed 2026-12-29, issue #10893]: the player as the target,
level 1, 50,000 Health, on the same runway (WastelandNV 37000, -117160), DR and DT set by
script. With nothing worn, DR 0 or 30: a giant radscorpion's blows, and an NCR trooper
with only a 10mm Pistol or a Laser Rifle. In combat armour: the 10mm Pistol at DR 40, total
DT 5 or 10, the radscorpion at DR 40, DT 5 to 40, and a deathclaw at DR 20, DT 10 or 45,
and DR 70, DT 5 or 10. Health was read before and after each hit. Fallout: New Vegas
1.4.0.525 (Steam), no mods, xNVSE 6.4.8, JIP LN NVSE 57.30, and a small plugin of the
contributor's that only logs the frame rate. JIP LN's `[GamePatches]` were all 0 (`GetOptionalPatch
"bIgnoreDTDRFix"` and `"bProjImpactDmgFix"` read back 0) in every run but three. Those three
(the radscorpion at DR 30, the 10mm Pistol at DR 40, the deathclaw at DR 20 and 70) had no
settings file, so JIP LN's defaults (both read back 1). The scripts and their printed
output are `tools/capture/creature_dt` and its `counts/`, added by pull request #10928.

Names used below, for one projectile:

- `damage`: the weapon's damage after skill and condition, a shotgun's divided by its
  projectile count (combat-rules.md §3). At skill 50: 9mm Pistol 12, Hunting Rifle 39, a
  Hunting Shotgun pellet 7.5, Laser Rifle 16.5, Plasma Rifle 35.25.
- `crit`: the weapon's critical damage (CRDT), on a critical hit.
- `ammo`: the ammunition's Damage Mod effects. 1 in the second capture. `DT`: the target's
  Damage Threshold after the ammunition's DT Mod effects. `DR`: its Damage Resistance as a
  share.

The rule of the game without JIP LN's patches, which NVForever follows:

```
before = damage + crit
dealt  = max(before × ammo × (1 − DR) − DT, 0.2 × before) × part
```

It fits every hit of the second capture with the patches off, on Hard too (all of it × 1.5),
and every row of the first without DR or at the floor. [hypothesis] `ammo` with DR: no
ammunition that changes the damage was fired at a target with DR in the second capture.

With JIP LN's defaults, and in the first capture's rows with both, DT comes off first:
`(before × ammo − DT) × (1 − DR)`, under the same floor. With DR or DT alone the two are the
same.

## 1. The body part's multiplier comes last

A head hit (multiplier 2 on the people in the matrix) deals twice what the same shot deals
on the torso after all of armour [observed]:

| Shot | Target | Torso | Head |
|---|---|---|---|
| 9mm Pistol, 12 | DT 4 | 8 | 16 |
| 9mm Pistol, 12 | DT 11 | 2.4 (the floor) | 4.8 |
| Hunting Rifle, 39 | DT 19, DR 30 | 14 (**DT first**) | 28 (**DT first**) |
| 10mm Pistol, 16.06 (second capture) | DT 5, DR 30 | 6.24 | 12.48 |
| Laser Rifle, 12.65 (second capture) | DT 5, DR 30 | 5.86 | 11.71 |
| Hunting Rifle critical, 39 + 52 | DT 11 | | 160 |

So DT is taken once from the hit as it left the weapon, and the critical bonus is doubled
with the rest. Limb damage leaves the part's multiplier out (combat-rules.md §12), which
fits a multiplier applied to the Health damage at the end.

## 2. The floor

- A hit never deals less than 20 % [observed] of `before`: the damage and its critical
  bonus *without* the ammunition's Damage Mod. .308 Hollow Point (damage × 1.75, DT × 3)
  from the Hunting Rifle on DT 25: 7.8, a fifth of 39, not of 68.25. 12 Gauge (its Buckshot
  Damage Bonus is × 1.2 [observed: FalloutNV.esm AMMO 0x0008ECF5, RCIL 0x0017BA44]) on DT 8
  to 25: 1.5 a pellet, a fifth of 7.5, not of 9. A pellet's critical on DT 18: 3.5, a fifth
  of 7.5 + 10.
- DR does not go under the floor. 9mm on DT 21, DR 30: 2.4, not 1.68. A buckshot critical
  on DT 17, DR 30: DT leaves 21 − 17 = 4, DR would make that 2.8, and the hit dealt 3.5.
  So the floor is compared after DR, not before it. The second capture agrees with the
  patches off: the radscorpion's blow of 60 on DT 200, DR 30 took 12, its critical (120)
  24.
- Above the floor, DR first and then DT [observed 2026-12-29, the second capture; the
  player as the target, DR 20, 30, 40 and 70; hypothesis: any other target, DR and weapon].
  DR is 30 but in the last two rows:

  | Hit | Neither | DT alone | DR alone | Both | Both, JIP LN's defaults |
  |---|---|---|---|---|---|
  | Giant radscorpion's blow, DT 20 | 60 | 40 | 42 | 22 | 28 |
  | its critical, DT 20 | | | | 64 (calculated) | not run |
  | its blow on Hard, DT 20 | 90 | 60 | 63 | 33 | not run |
  | its critical on Hard, DT 20 | 180 | | | 96 | not run |
  | 10mm Pistol, DT 5 | 16.06 | 11.06 | 11.24 | 6.24 | not run |
  | Laser Rifle, DT 5 | 12.65 | 9.65 | 8.86 | 5.86 | not run |
  | 10mm Pistol, DR 40, DT 5 | 16.06 | 11.06 | | 4.64 | 6.64 |
  | 10mm Pistol, DR 40, DT 10 | 16.06 | 6.06 | | 3.21 (the floor) | 3.64 |

  No critical landed at DR 30 and DT 20 on Normal: its 64 is the one on Hard, 96, without
  Hard's × 1.5. DT 5 took 3 off the laser, not 5: its ammunition lowers DT (§5).

  A deathclaw's blow, which took 125 with neither and 250 as a critical, at other values
  of DR:

  | Deathclaw's blow | Both | Both, JIP LN's defaults |
  |---|---|---|
  | DR 20, DT 10 | 90 | 92 |
  | DR 20, DT 45 | 55, a critical 155 | 64 |
  | DR 70, DT 5 | 32.5 | 36 |
  | DR 70, DT 10 | 27.5, a critical 65 | 34.5 |

  The radscorpion's blow at DR 40 took 31 on DT 5 and 21 on DT 15, both DR first, and 12,
  the floor, on DT 25 and 40.

- **DT first** in the first capture [observed 2026-11-21, JIP LN's patches not stated]:
  Hunting Rifle on DT 19, DR 30: (39 − 19) × 0.7 = 14. Anti-Materiel Rifle (82.5) on DT 17,
  DR 30: 45.85. So did batch o44 on the player (combat-rules.md §17), also with JIP LN
  loaded and its patches not stated: the same hit on DT 5, DR 40 took 6.64 and 1.50 of the
  armour's condition there, exactly what the second capture has with JIP LN's defaults.
  [hypothesis] Both ran with those defaults. A rerun with the patches off, or that install's
  settings, would tell.
- [hypothesis] The patch that turns the order round is `bIgnoreDTDRFix`: JIP LN's defaults
  switch on several together, and its settings file describes this one
  (localized-dt-dr.md §3).
- [hypothesis] Not reached by the matrix: a target with no DT and DR above 80 %. The rule
  as written lets 20 % through there.

## 3. The critical bonus

- Added before DT [documented: combat-rules.md §3; observed: Hunting Rifle critical on DT
  5, 91 − 5 = 86].
- The ammunition's Damage Mod multiplies it with the damage [observed]: a Hunting Rifle
  critical on no armour is 91 with .308, 159.25 with Hollow Point (91 × 1.75), 86.45 with
  Armor Piercing (91 × 0.95). Through armour: Hollow Point critical on DT 24, DR 30:
  (159.25 − 72) × 0.7 = 61.075 (**DT first**, §2; ours now takes 39.475).
- Each projectile's critical adds the weapon's whole critical damage [observed]: a Hunting
  Shotgun pellet (7.5, CRDT critical damage 10, 7 projectiles) on DT 5 dealt
  (7.5 + 10) × 1.2 − 5 = 16.

## 4. DR and the weapon's damage type

DR cuts hits from weapons whose damage type (DNAM Resist) is Energy Resistance [observed]:
Laser Rifle on DR 30, no DT: 16.5 → 11.55. Plasma Rifle on DT 24, DR 30 (the Microfusion
Cell takes 2 off DT): (35.25 − 22) × 0.7 = 9.275 (**DT first**, §2; ours now takes the
floor, 7.05). No target in the matrix had any Energy
Resistance, so whether that value cuts the hit as well is still the [hypothesis] of
weapon-data-fields.md §3; NVForever applies both.

## 5. What agreed already, and what is open

- Agreed before any change: the damage of all ten pairs on targets without armour, plain
  DT on creatures and robots, Armor Piercing's DT − 15 and × 0.95, Hollow Point's DT × 3
  above the floor, the Microfusion Cell's DT − 2.
- Open: a placed nightkin reads DR 30 where its record's only source is an ability of 15
  (issue #3219). Melee, unarmed, explosions, sneak attacks, limbs other than the head and
  perks on either side were not in the matrix; `hit` keeps its earlier rules for them.
- Open: explosions on a target with both DR and DT. `blast_hit` takes DT first, and DR cuts
  its floor too [design]. A blast another player's game relays in co-op does the same; a
  relayed shot or blow follows `hit`. Both were checked in NVForever with two games on one PC
  (`tools/capture/coop_dr_dt`), which says nothing about the original's blasts.
- Open: the order for the targets, weapons and DR values the second capture didn't have, and
  the first capture's DR rows with JIP LN's patches known.
- **Uncapped `GetAV` resistance stacking**: `GetAV` reports stacked resistance totals above 85 and 100 without clamping (`drHi=105,dt=100,rr=165,fr=142,el=120,emp=120`) — using `ModAV` on `DamageResist`, `DamageThreshold`, `ElectricResist`, and `EMPResist` (combined with `AddSpell`/`EquipItem` for `DamageResist` and `DamageThreshold`), and `AddSpell` + `EquipItem` (`RadX`, `AntNectar`, `AtomicCocktail`) for `RadResist` (`165`) and `FireResist` (`142`) — confirming combat caps apply during damage calculation rather than clamping the actor value itself [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 10 official base masters, read-only `PrintToConsole` probe `w6d12_40_resistance_stacking_and_caps_dr_dt_rad_fire_poison_emp` (`tools/capture/nvse/catalogs/wave6d12_magic_effects_explosions_proj.json`): `base(end=5,pr=20,rr=8,dr0=0)|cap(drS=75,drHi=105,dt=100,rr=165,fr=142,pr=20,el=120,emp=120)`; no DLL or source consulted].

### Wave 6D-6 `EnergyResist` + `DamageResist` multiplicative stacking [observed]

- [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `ShowOffNVSE Plugin 184` + `JohnnyGuitarNVSE 528`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (strictly read-only `PrintToConsole` probes; zero DLL, PDB, or third-party source consulted; `tools/capture/nvse/catalogs/wave6d6_promote_observed.json`), `w6d6_01_energy_fire_emp_resist_and_dr`]: On Hard difficulty (`0.75x`), a Laser Rifle (`base=22`) hit deals `16.500`, `EnergyResist=50` halves it to `8.250`, `DamageResist=30` scales it to `11.550`, and both together multiply to `5.775 = 16.5 * 0.5 * 0.7`:

```text
PROBE|w6d6_01_energy_fire_emp_resist_and_dr|n=4|base=22.000|h(0,0)=16.500|h(er50,0)=8.250|h(0,dr30)=11.550|h(er50,dr30)=5.775
```

### Pure DR > 80% floor and `GetArmourPenetrated` boundary [observed]

- [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, Hard difficulty (`0.75x`), isolated clean-room staging copy (strictly read-only `PrintToConsole` probes; zero DLL, PDB, or third-party source consulted), `w6d6_02_pure_dr_85_floor_and_armour_penetrated` & `w6d6p2_02_ap_floor_threshold` (`tools/capture/nvse/catalogs/wave6d6_armour_penetrated_floor.json`)]: Pure `DR=85%` (`DT=0`) hits the 20% damage floor (`3.300 = 22 * 0.20 * 0.75`), and `GetArmourPenetrated` returns `1` if and only if post-DT/DR damage exceeds the 20% floor (`DT=17 -> 3.750, ap=1`; `DT=18 -> 3.300, ap=0`; `DR=79% -> 3.465, ap=1`; `DR=81%/85% -> 3.300, ap=0`):

```text
PROBE|w6d6_02_pure_dr_85_floor_and_armour_penetrated|dr85=3.300(ap=0)|dt0=16.500(ap=1)|dt10=9.000(ap=1)|dt22=3.300(ap=0)|dt50=3.300(ap=0)
PROBE|w6d6p2_02_ap_floor_threshold|dt17=3.750(ap=1)|dt18=3.300(ap=0)|dr79=3.465(ap=1)|dr81=3.300(ap=0)
```
