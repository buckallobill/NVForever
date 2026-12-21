# Author an NVForever code mod

Choose the [Script Host](script-host.md) to write Luau/Lua with
a text editor and the shipped tools. Use the [Rust SDK](rust-sdk.md) to build a
WebAssembly component with typed access to API `0.1`, `0.2`, `0.3`, or `0.3.1`,
including the visual tier. API `0.1` is frozen; APIs `0.2`, `0.3` and `0.3.1` are
unstable until a named release freezes them and may change between releases.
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

## Gameplay APIs from 0.2

The [0.2 WIT](../../schemas/codemod/wit-v02/world.wit) also applies to later
versions. Use an updated SDK or script host to access the new calls. Existing
components retain the original `define-npc` import. In Rust source, set
`face_from: None` to keep the existing appearance behavior.

### Ownership and theft

`ownership.get_owner(target)` needs `game.read`. Pass a world FormID or a handle
owned by this mod. With `game.write`, use
`ownership.set_owner(target, {kind = "faction", id = faction_id})`.
Kinds are `none`, `player`, `peer` (0–255), `npc` (NPC base), and `faction`.
Use ID zero for none and player. Clearing a reference's direct owner restores
vanilla cell inheritance. A peer uses player ownership for vanilla party checks.
Placed references save their ownership in the world. Vehicles and persistent
objects save it alongside their data. Other handles retain it for their lifetime.

`crime.report_theft{victim = faction_id, item_name = "Tool", value = 50, pos = point}`
needs `game.write` and returns the number of witnesses. Supply the victim's NPC
base or faction. The optional position and cap value describe the theft in the
karma reason. Vanilla detection checks who sees the player. Crime counts and
faction reactions follow the ordinary theft rules, including possible karma loss
when unseen. No inventory stack is created or reclaimed. The legacy script call
`ReportOwnedTheft` retains its witnessed-only behavior. Rust exposes these calls
in `v02::objects`.

### Vehicle power

With `vehicles.control`, call `vehicles.set_power_limit(handle, fraction)` and
`vehicles.get_power_limit(handle)`. The inclusive range is 0–1, initially 1.
Zero removes forward and reverse propulsion, including AI drive. Steering,
brakes, momentum and vertical lift remain available. A saved vehicle restores
its limit. The setter takes effect when the host commits the callback.

### Co-op writes

Only the host sets ownership, reports theft or changes power. In API 0.3+
with `net.sync`, guests send the requested action and stable object ID through
[the mod channel](api-0.3.md). For example, a guest can call
`coop_net.send_to_host("request-use", persist_id, true)`. The host also needs
`events` and subscribes with `events_v03.subscribe("net-message")`. In that
handler, validate the sender, distance, inventory and permission
to use the object, resolve the host's handle and apply the change once.
A guest cannot grant itself ownership or set an arbitrary limit. Handle tokens
are local. The host replicates changes to placed refs, persistent objects
and vehicles, including to joining peers.

### Placed references

With `game.read`, call
`world.find_refs{base_ids = {base_a, base_b}, center = point, radius = 512, max = 16}`.
Rust uses `v02::spatial_query::find_refs`. Each Luau row contains `ref`, `base`
and `pos`. The query scans up to 65,536 entries from the loaded spatial snapshot.
It skips disabled and dynamic references, filters by 1–64 nonzero bases and
3D distance in game units (0–100,000), then sorts by distance and reference ID.
The result limit defaults to 64 and accepts 1–256.

### NPC appearance

With `content.define`, pass `face_from` to `content.define_npc` with an existing
NPC base FormID. The renderer uses that base's full appearance, including race,
sex, hair, eyes, head parts and FaceGen. It takes precedence over the appearance
from `clone_from`. Inventory, factions and name still come from the new
definition. Use the spawned actor as the dialogue target so the ordinary
dialogue camera tracks its head.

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
