# New Vegas Drivables pack identity and eligibility

[documented] intotherough's [New Vegas Drivables author guide for 1.0.2, format 1](https://into-the-rough.github.io/new-vegas-drivables/modders.html)
covers “Pack and vehicle identity” under “Your first car”. Its manifest example
specifies `pack.ini` with `[Pack]` fields `iFormatVersion=1`, `sID`, `sName`,
and comma-separated `sRequiredPlugins`, then `[Files]` with `sVehicles`.
Under `config/NewVegasDrivables/addons/<pack>/`, the vehicle INI example
uses `[Vehicle coupe]` and `sForm=YourCars.esp|001234` (a plugin name and
a local hexadecimal FormID). The road-car example uses a CONT base.
“The pack is rejected” calls out missing plugins/files and duplicate vehicle
base ownership. The [published author-guide text](https://github.com/Into-The-Rough/new-vegas-drivables/blob/main/pages/modders.html)
and [command reference notes](https://github.com/Into-The-Rough/new-vegas-drivables/blob/main/pages/command-notes.json)
supply the pack and command documentation. No plugin DLL or C++ source code was consulted.

[observed] In GSProspectorSaloonInterior on 2026-12-04 (FNV 1.4.0.525,
xNVSE 6.4.9, New Vegas Drivables.esm), GetPluginVersion "NewVegasDrivables"
returned 102 (1.0.2). GetCommandOpcode returned 0x4300 (17152) for
IsDrivable, 0x430B (17163) for CanUseVehicle and 0x430C (17164) for
DrvGetVehicleUseFailure. All three used RegisterCommand.
See [drivables102.steps.json](../../tools/capture/jip-probes/drivables102.steps.json).

## Queries

[documented] The guide's “Command reference” describes these queries.

- `ref.IsDrivable` returns 1 for a recognized vehicle or horse, otherwise 0.
- `vehicle.CanUseVehicle <actor>` returns 1 if the actor is eligible to start a fresh ride, otherwise 0.
- `vehicle.DrvGetVehicleUseFailure <actor>` returns 0 on eligibility or the reason code below. Both eligibility queries report the same decision without reserving a ride.

[documented] The guide’s “Vehicle-use failure codes” says
“DrvGetVehicleUseFailure explains the same eligibility check used by CanUseVehicle.”
It gives the following meanings.

| Code | Meaning |
|---|---|
| 0 | Allowed |
| 1 | Invalid or disabled vehicle |
| 2 | Invalid or disabled actor, including the vehicle itself |
| 3 | Actor dead or vehicle wrecked |
| 4 | Vehicle occupied or reserved |
| 5 | Actor already mounted, mounting, or reserved |
| 6 | Race restriction |
| 7 | Vehicle fault |
| 8 | Vehicle locked |
| 9 | Required player key missing |
| 10 | Water restriction |
| 11 | Requires ownership or confirmation of theft |
| 12 | Horse is hostile |
| 13 | Vehicle or driver unready |
| 14 | Unsupported NPC driving setup |
| 15 | No room for another session or access record |

## Phase 1 decisions

- [design] Load pack identity once when constructing a game through the existing
  Data file overlay. An absent add-ons folder leaves the registry empty. Read
  UTF-8 with optional BOM, compare keys and identifiers case-insensitively, and
  accept comma-separated vehicle paths with either separator within the pack.
  Read only vehicle identity (`sForm` and optional `sTemplate`); other keys
  are left to subsequent phases. Registered CREA and NPC_ bases stand for living mounts.
- [design] Process pack folders in case-insensitive name order. A repeated pack
  ID, within-pack vehicle ID, or base FormID rejects the whole later pack, as
  does any bad dependency or definition. A missing required-plugins key is
  treated as an empty dependency list. Mod overlays resolve each referenced file.
- [hypothesis] Simultaneous eligibility failures use the lowest numbered code
  except 0. IsDrivable recognizes a disabled reference but excludes deleted and
  temporary inventory references. Vehicle eligibility also checks enabledness,
  living mount death, and game ownership for the player.
- [design] Keep per-reference status for lock, fault, wreck, driver, passenger,
  reservation, race, player key, water, theft confirmation, horse hostility,
  readiness and NPC driver support. These are session-only inputs for later phases.
  NPC driving requires an explicit support flag. The capacity limits are 64
  occupied/reserved sessions and 1024 access records. Queries never reserve a seat
  or create a Drivables access record.
- [design] Compile source and console queries by extender name. Resolve CTDA
  conditions through the shared extender opcode table. CTDA function indices
  subtract 0x1000 from the observed opcodes (0x3300, 0x330B, and 0x330C).
  A null actor is evaluated by the eligibility commands and returns the
  appropriate invalid-actor result when the vehicle is valid.
