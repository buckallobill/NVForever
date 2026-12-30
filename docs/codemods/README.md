# Author an NVForever code mod

Choose the [Script Host](script-host.md) to write Luau/Lua with
a text editor and the shipped tools. Use the [Rust SDK](rust-sdk.md) to build a
WebAssembly component with typed access to API `0.1`, `0.2`, `0.3`, or `0.3.1`,
including the visual tier. API `0.1` is frozen; APIs `0.2`, `0.3` and `0.3.1` are
unstable until a named release freezes them and may change between releases.
See [Surface weather](surface-weather.md) for the opt-in Luau extension for
rain, puddles, snow, dust, moving fronts and local samples.
See the [API 0.3 authoring guide](api-0.3.md) for
the eight `0.3` pillars (co-op sync, world builder, render FX, mod interop,
skinned rigs/IK, interactive UI menus, opt-in Code Mod DevTools, and off-screen world
simulation).

Each code mod has a `codemod.toml` with a unique ID, API version (`"0.1"`,
`"0.2"`, `"0.3"`, or `"0.3.1"`), permissions, and function prefix. A package contains either
a `.wasm` component or the Luau sources listed in the manifest (with
`script-permissions` declaring its needed capability tokens for load/check
admission against `permissions`, plus per-call enforcement at runtime). Install
it in the NVForever home's `codemods/<id>/` folder, or package it for Mod
Organizer 2 under `NVForever/CodeMods/<id>/` in the mod's Data tree. New mods
start disabled. Enable the mod in NVForever and review its permission prompt
(toggles while in-game apply live without a save reload).

### NPC appearance

With API 0.2 or later and `content.define`, a runtime NPC can use one base
for its gameplay template and another for its appearance.

```luau
local scout = assert(content.define_npc({
    key = "scout", name = "Scout", clone_from = template_id, face_from = donor_id,
}))
```

Use a loaded NPC base FormID for `face_from`. The donor supplies the visual
template, race and sex for new spawns. Existing residents keep their appearance.
The definition supplies the new ID, name and factions. A matching NPC clone
supplies the starting inventory and overrides `inventory`. Without a matching
clone the definition supplies the inventory. With `face_from`, every supplied
count must be between 1 and 2,147,483,647, even if a clone overrides it.
Omit `face_from` for normal clone appearance. An unavailable or non-NPC
donor falls back to a matching NPC clone. Zero is invalid.
Rust guests can use `content::define_npc_with_face` with `NpcFaceDef` or keep
using `define_npc` and the original `NpcDef`.

## API 0.1

- Guests can log, read deterministic game time, and use a per-mod random stream.
- Gameplay permissions cover game reads and writes, events, function
  registration, save storage, settings, and UI. Request only the permissions
  used by your mod.
- The six gameplay hooks are damage, hit chance, barter price, XP reward, loot
  roll, and fall damage.
- Rust guests can use the visual tier for bone overrides, NIF extra data, and
  static-world queries. The Lua host exposes gameplay callbacks.
- Guests receive bounded memory and execution budgets. They have no game
  filesystem or network access.

The [design specification](../design/code-mods.md) describes the package, API,
and execution model. The [WIT schema](../../schemas/codemod/wit/world.wit)
defines the component interface. The SDK and WIT are MIT OR Apache-2.0.
The `LICENSE` and `LEGAL.md` linking-exception text awaits owner approval
under [§17 item 1](../design/code-mods.md#17-owner-decisions-items-1-7-ruled-2026-11-02-item-8-ruled-2026-12-10).

The character motion tier (API 0.4: pose and movement claims, physical rigs on living
actors, motion kernels) is designed in [code-mods-0.4-animation](../design/code-mods-0.4-animation.md);
its smoke example is [motion-lean](../../examples/codemods/motion-lean/README.md).

### Dust puffs (API 0.4)

With `vfx.draw`, call `vfx.emit_dust` in a gameplay callback at a footfall
or after travelling a short distance. It returns `true` on success or
`nil, err` on host rejection. Malformed Luau arguments can raise a script error.

```luau
vfx.emit_dust {
    pos = point, vel = {x=0, y=0, z=22}, color = {r=0.62, g=0.45, b=0.27},
    strength = 0.5, size = 32, lifetime = 1.3,
    growth = 4, wind = 0.5, rise = 8, drag = 2, swirl = 12, camera_fade = 120,
    facing_light = true,
}
```

Use game units and seconds. Strength is 0–1 (zero emits nothing), size is
positive up to 512 and lifetime is positive up to 15. Omit the last two lines
for a plain puff. Motion options are final size multiplier (0.1–16), wind share
(0–2), rise speed (−1000–1000), drag per second (0–20), swirl speed (0–1000)
and near-camera fade distance (0–4096), respectively. With any motion option,
omitted values default to 2.2, 0.24, 0, 2.3, 0 and 0. Zero drag keeps initial
velocity. Facing light uses the camera-facing normal instead of the ground
normal. Puffs are local and transient. Each takes three of 384 dust slots
within the existing particle budget. Distant and excess puffs are skipped.
Travel and seamless door crossings clear active and queued puffs.
