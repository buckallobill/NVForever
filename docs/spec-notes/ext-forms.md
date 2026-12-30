# Spec note: extender form functions

Covers the extender's functions for asking what a form is and where it comes from:
validity and kind (IsFormValid, IsReference, GetType, TypeOf), form IDs as text
(GetFormIDString, GetRawFormIDString) and load-order indexes (GetModIndex,
GetSourceModIndex, GetModName, GetFormFromMod).

Written for task D5 of the extender plan ([extender-core-tasks.md](../handoff/extender-core-tasks.md))
from the GECK wiki export. Everything the pages state is tagged `[documented: <page>]`;
what they leave out is **open (to observe)**. Value kinds and conversions in general are
[ext-values.md](ext-values.md)'s.

Behaviour is our own wording of the GECK wiki export (`C:\fnv-private\geckwiki\`,
private); no extender source, no opcode numbers or argument encodings (those come only
from a cited document or from compiling our own test scripts with xNVSE,
[extender-compat.md](../design/extender-compat.md) §4.1).

## 1. Validity and kind

**IsFormValid** `IsFormValid refVar` (FOSE1): 1 when the ref variable holds a reference
or a base form that is loaded; 0 when it holds nothing, or an object not in memory (a
non-persistent reference elsewhere). Meant to guard calls that would crash on a bad ref
[documented: IsFormValid].

**IsReference** `IsReference refVar` (FOSE1): 1 when the variable holds a valid
reference (not a base form). **Always 1 inside a compiler-override block** [documented:
IsReference]. The Function syntax page advises IsFormValid first, then IsReference,
because IsReference on an invalid form may raise an extender error [documented: Function
syntax].

**GetObjectType** (alias **GetType**; FOSE1) `GetType form` or `ref.GetType`: the
form-type code of a base form; given a reference (or called on one), the code of its base
form. An NPC gives 42, armor 24, ammo 41 [documented: GetObjectType, exported in
`FOSE.xml` 2026-10-25]. The page recommends checking IsFormValid and IsReference first,
and `let` over `set` so a bad call reports an error [documented: GetObjectType]. The
catalogue already has it under GetObjectType with GetType as its alias [observed:
`schemas/script/functions.json`]; an earlier version of this note missed the alias. The
codes 0-120 follow the plugin record types (appendix) [documented: Form Type IDs,
pasted by the owner from geckwiki.com, 2026-10-25]. Points the page makes: aid items and magazines are ALCH (47) and skill books
BOOK (25), whatever the Pip-Boy tab; armor addons report ARMO (24), not ARMA (96), and
IsArmorAddon tells them apart; CLOT (26), INGR (29) and TLOD (68) are unused; 200
(actors) and 201 (inventory objects) exist only as filters for reference walking
(GetFirstRef).

**TypeOf** `TypeOf expr` (NVSE): the kind of a value as a string, one of "Number",
"Form", "String", "Array", "Map", "StringMap" [documented: TypeOf]. A form of any type is
"Form"; TypeOf does not tell form types apart (that is GetType's job) [documented:
TypeOf, by its list of results].

[observed: own `native_typeof_missing_26` public-script job, 2026-11-12,
xNVSE 6.4.9] `TypeOf` on an absent string-map key returns `"NULL"`; a present numeric
key returns `"Number"`; directly indexing an absent key fails. All three result
rows completed. The reference process later faulted during automatic shutdown;
this is API evidence, not native-client stability acceptance.

[observed: 2026-11-23, `GSDocMitchellHouse` (`0x00103DF9`), fresh game, Fallout: New
Vegas 1.4.0.525 + xNVSE 6.4.9 with the 10 official base masters, clean-room black-box
script probe `core_04_typeof_missing_map_key` (`TypeOf`, reproducible via `#3678` / PR
`#3679`, `tools/capture/nvse/catalogs/wave4a_extenders.json`: `aM = ar_Construct
"stringmap"; t = TypeOf (aM["missing"]); sz = ar_Size aM`); no DLL or source consulted]
`TypeOf (aM["missing"])` on an empty stringmap returns `"NULL"` without inserting the
missing key (`ar_Size aM` remains `0`: `NULL,0`).

[hypothesis: absent-element handling boundary] Handle only the missing-element
condition in `TypeOf`, without suppressing unrelated expression errors. The authored
regression covers absent/present values, non-insertion, ordinary indexing and invalid
holder/key, host and budget errors. It does not establish complete mod compatibility.

## 2. Form IDs as text

**GetFormIDString** `GetFormIDString refVar` (NVSE): the form ID in hexadecimal; compiles
only with a ref variable, not a form named directly [documented: GetFormIDString].

**GetRawFormIDString** `GetRawFormIDString refVarOrElement` (NVSE): the same, but for any
value, valid form or not; works on a ref variable or an array element; **returns
"00000000" at run time when given a form or reference named directly** [documented:
GetRawFormIDString].

Both pages warn that a form ID depends on the load order, so a stored string can name a
different form after a load [documented: GetFormIDString; GetRawFormIDString]. Padding to
8 digits: the raw function's "00000000" shows it for that function [documented:
GetRawFormIDString]; letter case and padding of GetFormIDString: open.

## 3. Load-order indexes

**GetModIndex** `GetModIndex "File.esp"` (FOSE1): the plugin's index in the load order;
**255 when it is not loaded** (the extender's version) [documented: GetModIndex]. Whether
the name is matched without regard to case, and whether the extension is required: open.

**GetSourceModIndex** `GetSourceModIndex form` or `ref.GetSourceModIndex` (FOSE1): the
load-order index of the plugin the form belongs to [documented: GetSourceModIndex]. For
a form made at run time (a placed or cloned one, whose ID starts with FF): open.

**GetModName** `GetModName index[, keepExt]` (LU, a plugin, not core): the file name at
that index, without the extension unless `keepExt` is 1; index 0 is FalloutNV
[documented: GetModName].

**GetFormFromMod** `GetFormFromMod "File.esp" "hexID"` (alias GFFM; LU, not core): the
form with that ID in that plugin, the ID given **without the mod index** (the first two
hex digits); leading zeros may be dropped. Unlike BuildRef or StringToRef it does not
resolve unloaded non-persistent references [documented: GetFormFromMod]. Its result for
a plugin that is not loaded: returns `0`, and `"0x"`-prefixed, 8-digit, zero-padded, and lowercase hex strings all resolve (`"00000F"`, `"0000000F"`, `"0xF"`, `"104c0c"`) [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 10 official base masters, read-only `PrintToConsole` probe `w6d11_08_form_resolution_gffm_buildref_sourcemod` (`tools/capture/nvse/catalogs/wave6d11_lists_arrays_strings_aux_math.json`): `gffm(pad=1,d8=1,ox=1,lo=1,dm=1,mid=1,mmod=1)`; no DLL or source consulted].

Two spellings outside the page's (#10441, #7592). An add-on's script gives the ID as a
bare number and the plugin without its extension, in one call [hypothesis: Corpse Looting
Restrictions' `CheckContainerOnHover.gek`, reported in #7592 and #7593, not checked: the
mod's version and how the file was read are not known]. NVForever returned nothing for it, so the function was null and
SetGameMainLoopCallback refused it at every look at a body.

- An ID typed without its quotes, digits or a `0x` word alone, is that text: `5805` is
  `"005805"` and `0x5805` is `"0x5805"` [hypothesis: a guess that the add-on's call works
  in the original; #7593 gives the function's local ID as `005805`]. The compiler decides
  it, where the text is still known. A number a script works out or keeps in a variable, a
  fraction and a negative number give 0, as before [design: a wrong form is worse than
  none].
- A name that is no loaded plugin and does not end in `.esm` or `.esp` is tried with
  `.esm`, then `.esp` [hypothesis that the original finds it; the order is design].
- `StringToRef` keeps the full file name: nothing was seen that leaves it out.

The mod index is the top two hex digits of a loaded form's ID [documented:
GetFormFromMod, "without the mod index, i.e. the first two numbers"]. NVForever's load
order already assigns these (fnv-esm); D5 maps these functions onto it.

**GetLoadedTypeArray** `GetLoadedTypeArray type[, modIndex]` (LU): an array of the loaded
forms of one form type code (Appendix) [documented: GetLoadedTypeArray]. What NVForever does:

- [design] Every code in the Appendix is answered, not only inventory items. A base form's
  code is `fnv_script::vm::form_type_code` of its record; `ARMA` and the reference
  signatures are not base forms and list nothing as bases.
- [design] `modIndex` limits the list to forms whose top byte is that index; a missing
  index or `-1` lists every plugin's forms, in the order the loaded data holds them.
- [design] Codes 58-60 (`REFR`, `ACHR`, `ACRE`) and 61-64 (projectile references) list
  placed references: those in loaded cells plus the persistent ones not deleted, sorted
  by FormID with no repeats. An actor's reference is `ACHR` for an `NPC_` base and `ACRE`
  for a `CREA` base.
- Code 57 (`CELL`): GetLoadedType lists cells only as interiors [documented:
  GetLoadedTypeArray]; the original holds an exterior cell only while
  it is loaded [hypothesis]. [design] The list is every interior cell plus the exterior
  cells loaded now. Listing every exterior of every worldspace made a script that erases
  from the front of the array take seconds at each start and load [observed: Script Runner
  timings in the engine's own log, Nuclear Sunset load order].

**GetBaseAVAlt** on a base form needs one reference of that base. [design]
`RefTable::first_of_base` answers from an index built on first use and rebuilt when the
table's size changes; it gives the lowest FormID, the same answer as the walk it replaces.

## 4. Catalogue

| Function | Origin | In the catalogue | Core family |
|---|---|---|---|
| IsFormValid | FOSE1 | yes | values |
| BuildRef | FOSE1 | yes | resolves plugin forms, PlayerRef, and dynamic `0xFF` world references (`BuildRef 255 (GetLocalRefIndex rDyn) == rDyn`) [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730), 10 official base masters, read-only `PrintToConsole` probe `w6d11_08_form_resolution_gffm_buildref_sourcemod` (`tools/capture/nvse/catalogs/wave6d11_lists_arrays_strings_aux_math.json`): `br(c=1,p=1,dm=1,z=1,m=0,dyn=1)`; no DLL or source consulted] |
| IsReference | FOSE1 | yes | values |
| TypeOf | NVSE | yes | values |
| GetObjectType (GetType) | FOSE1 | yes | — |
| GetFormIDString | NVSE | yes | strings |
| GetRawFormIDString | NVSE | yes | — |
| GetModIndex | FOSE1 | yes | — |
| GetSourceModIndex | FOSE1 | yes | — |
| GetModName | LU | yes | — (a plugin's) |
| GetFormFromMod | LU | yes | — (a plugin's) |

[observed: `schemas/script/functions.json`]. GetModName and GetFormFromMod come from the
LU plugin, not the extender core; D5 may build them anyway, but they belong in a plugin
module (C2's split).

## 5. Open (to observe), collected

whether GetType on a placed reference ever reports 58-60 rather than its base form's code; GetFormIDString's case and padding; GetModIndex's
matching rules; GetSourceModIndex for run-time forms; GetFormFromMod for an unloaded
plugin.

## Appendix: form type codes

[documented: Form Type IDs, pasted by the owner from geckwiki.com, 2026-10-25]. Inventory items are 24, 25, 31, 40, 41, 46, 47, 49,
103, 108, 115 and 116.

| Code | Record | Form type |
|---|---|---|
| 0 | `NONE` | none |
| 1 | `TES4` | file header |
| 2 | `GRUP` | group |
| 3 | `GMST` | game setting |
| 4 | `TXST` | texture set |
| 5 | `MICN` | menu icon |
| 6 | `GLOB` | global |
| 7 | `CLAS` | class |
| 8 | `FACT` | faction |
| 9 | `HDPT` | head part |
| 10 | `HAIR` | hair |
| 11 | `EYES` | eyes |
| 12 | `RACE` | race |
| 13 | `SOUN` | sound |
| 14 | `ASPC` | acoustic space |
| 15 | `SKIL` | skill |
| 16 | `MGEF` | base effect |
| 17 | `SCPT` | script |
| 18 | `LTEX` | land texture |
| 19 | `ENCH` | object effect |
| 20 | `SPEL` | actor effect |
| 21 | `ACTI` | activator |
| 22 | `TACT` | talking activator |
| 23 | `TERM` | terminal |
| 24 | `ARMO` | armor (armor addons too) |
| 25 | `BOOK` | book |
| 26 | `CLOT` | clothing (unused) |
| 27 | `CONT` | container |
| 28 | `DOOR` | door |
| 29 | `INGR` | ingredient (unused) |
| 30 | `LIGH` | light |
| 31 | `MISC` | miscellaneous item |
| 32 | `STAT` | static |
| 33 | `SCOL` | static collection |
| 34 | `MSTT` | moveable static |
| 35 | `PWAT` | placeable water |
| 36 | `GRAS` | grass |
| 37 | `TREE` | tree |
| 38 | `FLOR` | flora |
| 39 | `FURN` | furniture |
| 40 | `WEAP` | weapon |
| 41 | `AMMO` | ammo |
| 42 | `NPC_` | NPC |
| 43 | `CREA` | creature |
| 44 | `LVLC` | leveled creature |
| 45 | `LVLN` | leveled character |
| 46 | `KEYM` | key |
| 47 | `ALCH` | ingestible (aid items, magazines) |
| 48 | `IDLM` | idle marker |
| 49 | `NOTE` | note |
| 50 | `COBJ` | constructible object |
| 51 | `PROJ` | projectile |
| 52 | `LVLI` | leveled item |
| 53 | `WTHR` | weather |
| 54 | `CLMT` | climate |
| 55 | `REGN` | region |
| 56 | `NAVI` | navmesh info map |
| 57 | `CELL` | cell |
| 58 | `REFR` | reference |
| 59 | `ACHR` | character reference |
| 60 | `ACRE` | creature reference |
| 61 | `PMIS` | missile projectile |
| 62 | `PGRE` | grenade projectile |
| 63 | `PBEA` | beam projectile |
| 64 | `PFLA` | flame projectile |
| 65 | `WRLD` | worldspace |
| 66 | `LAND` | land |
| 67 | `NAVM` | navmesh |
| 68 | `TLOD` | unknown (unused) |
| 69 | `DIAL` | dialogue topic |
| 70 | `INFO` | dialogue topic info |
| 71 | `QUST` | quest |
| 72 | `IDLE` | idle |
| 73 | `PACK` | package |
| 74 | `CSTY` | combat style |
| 75 | `LSCR` | load screen |
| 76 | `LVSP` | leveled spell |
| 77 | `ANIO` | animated object |
| 78 | `WATR` | water |
| 79 | `EFSH` | effect shader |
| 80 | `TOFT` | offset table |
| 81 | `EXPL` | explosion |
| 82 | `DEBR` | debris |
| 83 | `IMGS` | imagespace |
| 84 | `IMAD` | imagespace adapter |
| 85 | `FLST` | form list |
| 86 | `PERK` | perk |
| 87 | `BPTD` | body part data |
| 88 | `ADDN` | addon node |
| 89 | `AVIF` | actor value info |
| 90 | `RADS` | radiation stage |
| 91 | `CAMS` | camera shot |
| 92 | `CPTH` | camera path |
| 93 | `VTYP` | voice type |
| 94 | `IPCT` | impact data |
| 95 | `IPDS` | impact data set |
| 96 | `ARMA` | armor addon (unused: addons report 24) |
| 97 | `ECZN` | encounter zone |
| 98 | `MESG` | message |
| 99 | `RGDL` | ragdoll |
| 100 | `DOBJ` | default object manager |
| 101 | `LGTM` | lighting template |
| 102 | `MUSC` | music |
| 103 | `IMOD` | weapon mod |
| 104 | `REPU` | reputation |
| 105 | `PCBE` | continuous beam projectile |
| 106 | `RCPE` | recipe |
| 107 | `RCCT` | recipe category |
| 108 | `CHIP` | casino chip |
| 109 | `CSNO` | casino |
| 110 | `LSCT` | load screen type |
| 111 | `MSET` | media set |
| 112 | `ALOC` | media location controller |
| 113 | `CHAL` | challenge |
| 114 | `AMEF` | ammo effect |
| 115 | `CCRD` | caravan card |
| 116 | `CMNY` | caravan money (faction currency too) |
| 117 | `CDCK` | caravan deck |
| 118 | `DEHY` | dehydration stage |
| 119 | `HUNG` | hunger stage |
| 120 | `SLPD` | sleep deprivation stage |
| 200 | — | actor (reference walking only) |
| 201 | — | inventory object (reference walking only) |

## Implementation table (D5)

One row per function the plan lists for this task (docs/handoff/extender-core-tasks.md), taken from the sections above and their pages; "fmt" means a format string with up to 20 values (ext-format.md). Anything not stated by a page is marked open.

| Function | Aliases | Arguments (type, ? = optional) | Returns | Behaviour [documented] | Edge cases [documented unless marked] |
|---|---|---|---|---|---|
| GetObjectType | GetType | form? (or calling reference) | int | form-type code of a base form, or of a reference's base form | codes: appendix; check IsFormValid/IsReference first |
| IsFormValid | — | ref variable | bool | 1 when it holds a loaded reference or base form | 0 when empty or not in memory |
| IsReference | — | ref variable | bool | 1 when it holds a reference (not a base form) | always 1 in a compiler-override block; may error on an invalid form |
| GetFormFromMod | GFFM | plugin name string; hex form ID string (no mod index) | form | the form with that ID in that plugin (LU plugin, not core) | leading zeros optional; does not resolve unloaded non-persistent references; unloaded plugin: open |
| GetModIndex | — | plugin file name string | int | the plugin's load-order index | 255 when not loaded; name matching rules: open |
| GetSourceModIndex | — | form? (or calling reference) | int | load-order index of the plugin the form belongs to | run-time (FF) forms: open |
| TypeOf | — | expression | string | "Number", "Form", "String", "Array", "Map" or "StringMap"; absent string-map key: "NULL" [observed: native_typeof_missing_26] | all forms are "Form"; absent-key limits in §1 |

### Wave 6D-5 observation: `GetType` / `GetObjectType` on `ARMA`

- [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), fresh New Game, Fallout: New Vegas 1.4.0.525 (`040020D0`) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (`5730`) with the 10 official base masters, isolated clean-room staging copy, strictly read-only `PrintToConsole` probe `w6d5p4_gettype_arma` (`tools/capture/nvse/catalogs/wave6d5_gettype_arma.json`); zero DLL, PDB, or third-party source consulted] Both `GetType` and `GetObjectType` on an `ARMA` record (`0x001649DF`) return `24` (`ARMO`), not `96` (with `WEAP = 40`, `NPC_` ref `= 42`, `DOOR` ref `= 28`, null `= 0`): `PROBE|w6d5p4_gettype_arma|arma=24/24|weap=40|doc=42|door=28|null=0`.
