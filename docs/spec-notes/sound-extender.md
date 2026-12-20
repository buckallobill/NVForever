# SoundExtender (`Data/NVSE/Plugins/SoundExtender/*.json`, `*.txt`, `*INTERIOR` Weapon Sounds)

NVForever natively loads SoundExtender JSON per-form collision sound configs
(`crates/fnv-game/src/sound_extender.rs`), resolves dedicated `<base_edid>INTERIOR`
weapon firing sounds (`engine/nvf-play/src/combat.rs`), and consumes per-form collision
overrides in dynamic loose-body physics knocks (`engine/nvf-play/src/world_sounds.rs`),
without requiring a native DLL plugin.

**Provenance.** All `[documented]` SoundExtender configuration schema quotes in §1–§2
are verbatim from the public Nexus Mods mod description page for **Sound Extender** (mod
78637, `https://www.nexusmods.com/newvegas/mods/78637`, **version 1.0**, uploaded 13
October 2022, **Created by / Uploaded by `lStewieAl`**). The `<edid>INTERIOR` / `<edid>Interior` naming
convention in §4 is `[observed: 2026-12-07, fnvtool esm inventory]` on `JSRS.esp`
(**JSRS Sound Mod 2.0**, v2.21, Nexus mod 81585), `HitExplosives.esp` (**Hit -
Explosives**, v1.03, Nexus mod 89503), and `FalloutNV.esm`. Neither SoundExtender's compiled DLL binary
nor its separate source download was opened, disassembled, or consulted. NVForever's own
discovery, validation, matching/fallback, and consumer wiring choices across §1–§4 are
tagged `[design]`; uncaptured native plugin runtime details (such as collision conflict
rules in §3 and exact native DLL slot/case rules in §4) remain `[hypothesis]`.

## 1. File discovery and vanilla-unchanged fast path

- `[documented: Nexus Mods "Sound Extender" (mod 78637, v1.0, by lStewieAl), Description -> FEATURES -> Per-form collision sounds]`
  Custom per-form collision sound JSON files live in `Data\NVSE\Plugins\SoundExtender`:
  > "To use this feature, simply create a JSON file with a name of your choice, place it in
  > the folder `Data\NVSE\Plugins\SoundExtender`, and type away!"
- `[design]` / `[hypothesis]` NVForever discovers direct `*.json` (`[documented: Nexus
  Mods "Sound Extender" mod 78637 v1.0, "a JSON file with a name of your choice"]`) and
  `*.txt` (`[hypothesis: community mods also ship SoundExtender JSON configs with a .txt
  extension, e.g. NovaArizona.txt]`) children under `nvse\plugins\soundextender\`
  (case-insensitive directory and extension match, ignoring subdirectories and unrelated
  extensions or mod-manager marker files `[design]`) through the engine VFS
  (`fnv_vfs::Vfs`, covering layered mod roots, loose files, and archives), with a
  `fnv_game::mod_files` fallback when no `GameData` VFS resource is mounted.
- `[design]` Higher-precedence VFS / mod layers override lower-precedence files with the
  same case-insensitive filename. Distinct files are applied in deterministic ascending
  case-insensitive filename order (tie-breaking on exact filename).
- `[design]` When `Data\NVSE\Plugins\SoundExtender\` is absent or yields zero valid rules
  and the active `LoadOrder` contains zero live `<base>INTERIOR` `SOUN` pairs,
  `SoundExtenderTable::is_empty()` is `true`, no `SOUN` EditorID index is built, no
  startup banner is logged, `SoundExtenderTable::resolve()` returns `None` immediately, and
  `SoundExtenderTable::resolve_interior()` returns the input `SOUN` immediately with zero
  hash lookups — leaving unmodded vanilla behavior 100% unchanged.

## 2. JSON format and validation

- `[documented: Nexus Mods "Sound Extender" (mod 78637, v1.0, by lStewieAl), Description -> FEATURES -> Per-form collision sounds]`
  Per-form collision sound replacement and `{mod, form, sound}` JSON syntax, verbatim from
  the mod description:
  > "The vanilla game restricts collision sounds to one of a small handful of predefined
  > material types, and unfortunately has no way of defining new ones. Instead, this mod
  > allows you to define collision sounds on a per-form basis via a JSON file with the
  > following syntax:
  > ```json
  > [
  > {
  > "mod":"FalloutNV.esm",
  > "form":"4353",
  > "sound":"UIMenuCancel"
  > }
  > ]
  > ```
  > In this example, the object with formID `4353` (in this case `WeapSniperRifle`) would
  > have its collision sounds replaced with those defined in the form with editorID
  > `UIMenuCancel`."
  - `"mod"`: plugin filename containing the target form (`"FalloutNV.esm"` in the example).
  - `"form"`: target form ID string (`"4353"` for `WeapSniperRifle` in the example).
    `[hypothesis]` Parsed as a hexadecimal local FormID (`1..=8` ASCII hex digits, optional
    `0x`/`0X` prefix): `"4353"` matches `WeapSniperRifle` (`0x00004353` in `FalloutNV.esm`),
    though the Nexus Mods description page does not state hexadecimal explicitly.
  - `"sound"`: EditorID of the replacement sound form (`"UIMenuCancel"`, a `SOUN` record).
- `[design]` An optional leading UTF-8 BOM (`U+FEFF`) is stripped. Unreadable files,
  non-UTF-8 files, malformed JSON, and JSON documents whose root is not an array fail
  closed (`files_malformed` incremented, `tracing::warn!` emitted) without panicking and
  without preventing valid sibling files from loading.
- `[design]` Array elements that are not JSON objects, lack any of `"mod"`, `"form"`, or
  `"sound"` as non-empty trimmed strings, or contain invalid hex (`0`, non-hex characters,
  signs, or > 8 hex digits after an optional `0x`/`0X` prefix) are skipped safely
  (`skipped_malformed`). Any extra unrecognized keys on an entry object are ignored rather
  than stored unwired.
- `[design]` `"mod"` is matched case-insensitively against active `LoadOrder` plugins;
  missing plugins are skipped (`skipped_missing_plugin`). `"form"` maps its lower 24 bits
  into the named plugin's active load-order slot (tolerating 8-digit author load-order
  prefixes) and falls back to `LoadOrder::to_global` for master-indexed overrides,
  rejecting unknown or deleted records (`skipped_unknown_form`).
- `[design]` `"sound"` is resolved case-insensitively against winning live (non-deleted)
  `SOUN` records in the active `LoadOrder`, rejecting missing names, deleted `SOUN`
  records, and non-`SOUN` forms (`skipped_unknown_sound`).

## 3. Precedence and live consumer

- `[hypothesis]` When multiple valid entries (within one file or across sorted `*.json` /
  `*.txt` files) target the same resolved base form, the later entry overwrites the earlier one.
  Exact native DLL conflict-resolution order across files has not been captured.
- `[design]` `nvf_play::world_sounds::init` builds `SoundExtenderTable` once at startup
  and stores it on `WorldSounds`.
- `[hypothesis]` In `nvf_play::world_sounds::knocks`, each dynamic physics body (placed
  clutter in `PhysState::placed_dynamic` and dropped dynamic items in `PhysState::created`)
  resolves its base `FormId` via `SimState::base_of(id)` and checks
  `SoundExtenderTable::resolve(base)` before falling back to Havok-material `phy_sound`.
  When an override matches, it plays that `SOUN` for both light (`KNOCK_LIGHT`) and hard
  (`KNOCK_HARD`) knocks even if the body's Havok collision material has no default `PHY*`
  sound. Whether the native DLL distinguishes hard vs. light velocity thresholds or scales
  volume for overridden forms has not been captured.

## 4. Dedicated interior weapon firing sounds (`*INTERIOR`)

- `[observed: 2026-12-07, fnvtool esm inventory]` Inspecting weapon audio mod plugins
  shows paired `SOUN` records whose EditorID appends `INTERIOR` or mixed-case `Interior`
  to a weapon's exterior firing sound EditorID across 2D, 3D, and distant slots
  (whether Sound Extender is the plugin that dispatches these `*INTERIOR` pairs at
  runtime is `[hypothesis]`):
  - **JSRS Sound Mod 2.0** v2.21 (Nexus mod 81585, `JSRS.esp`): 685 `SOUN` records, 335
    ending in `INTERIOR` (0 mixed-case `Interior`), all 335 paired with a matching
    same-plugin base `SOUN` EditorID (for example `JSRS2wpnBrowningHPFire2DINTERIOR`,
    `JSRS2wpnBrowningHPFire3DINTERIOR`, `JSRS2wpnBrowningHPFire3DDISTINTERIOR`).
  - **Hit - Explosives** v1.03 (Nexus mod 89503, `HitExplosives.esp`): 42 `SOUN` records,
    4 ending in mixed-case `Interior` (0 uppercase `INTERIOR`), all 4 paired with a
    matching same-plugin base `SOUN` EditorID (for example `WPNBazookaFire2DInterior`).
  - Official masters: `FalloutNV.esm` (3,190 `SOUN`), `DeadMoney.esm` (129),
    `HonestHearts.esm` (62), `OldWorldBlues.esm` (163), `LonesomeRoad.esm` (111), and
    `GunRunnersArsenal.esm` (21) — 0 `SOUN` records ending in `INTERIOR` or `Interior`
    across all six masters.
  - Neither SoundExtender's compiled DLL binary nor its source was consulted. Exact
    native DLL matching rules (such as case sensitivity and which slots are checked) have
    not been captured in the original game (`[hypothesis]`).
- `[design]` `SoundExtenderTable` pairs every winning live (non-deleted) `SOUN` record
  whose trimmed EditorID ends with `"INTERIOR"` (case-insensitive ASCII suffix check over
  raw UTF-8 bytes, matching both `*INTERIOR` and `*Interior` mod conventions) with the
  winning live `SOUN` record matching the stripped base EditorID, falling back to the
  unmodified base `SOUN` when no live pair exists. When no live `SOUN` EditorID ends with
  `"INTERIOR"` (unmodded vanilla `FalloutNV.esm` and the five official DLC masters listed
  above have zero), a zero-allocation pre-scan short-circuits without building a `SOUN`
  EditorID
  index.
- `[design]` In `nvf_play::combat::fire` (player shots: Shoot 2D/3D `own` and Shoot 3D
  Looping `shoot_loop`) and `nvf_play::combat::actor_attacks` (NPC/scripted shots:
  `own`, `near`, `dist`), when `Location::interior.is_some()`, each firing `SOUN` is
  mapped through `SoundExtenderTable::resolve_interior`. Outdoors (`interior.is_none()`),
  the base `SOUN` plays unchanged.

## 5. Out of scope / not built

- Per-material bullet casing collision sounds (`PHYCasingPistol` / `Rifle` / `Shotgun`
  material suffix expansion) are a separate Sound Extender plugin feature not yet wired
  here.
- `"SoundExtender"` is intentionally left unregistered in `fnv_script::vm::jip::PLUGINS`
  until the full plugin contract is qualified.
