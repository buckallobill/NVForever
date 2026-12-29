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

## Gameplay APIs from 0.2

- [The `explosion` event](explosion-event.md): every explosion, once, on the host.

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

### Player inventory transactions

Use `inventory.count_for(peer, item)` with `game.read` and
`inventory.transact{peer = peer, take = {...}, give = {...}}` with `game.write`.
Both are host-only. Use `"host"` or 0 for the local host, or the authenticated
numeric sender of a co-op request. Resolve item form IDs and compute quantities
on the host. Never accept a player reference, price or recipient from a packet.

Each row can be `{item = id, count = n}` or `{id, n}`. Either array may be
omitted. Supply 1–128 rows total with positive signed 32-bit counts. All debits
must succeed before any credit. The exchange rejects unknown forms, insufficient
stock and overflow without changing any stack. Credits are plain items.
The local host gets `true` on commit or `nil, err` on failure.

Guest operations require API 0.3+, `net.sync` and matching mod packages.
The host reads guest counts from reliable snapshots. These can lag play and
return an error before synchronization. The guest owns its save and rechecks
the entire exchange on its live player inventory. A modified client can lie
about its own inventory and receipts. This is a trusted co-op protocol.

```luau
local ok, err = inventory.transact {
    peer = sender, take = {{caps, price}}, give = {{part, 1}},
}
if ok then
    finish_purchase(sender)
elseif err.code == "pending" then
    pending[err.ticket] = sender
else
    reject_purchase(sender, err.message)
end

-- In a later gameplay tick, poll each pending ticket once.
for ticket, peer in pairs(pending) do
    local done, status = inventory.transaction_status(ticket)
    if done or status.code ~= "pending" then
        pending[ticket] = nil
        if done then finish_purchase(peer) else reject_purchase(peer, status.message) end
    end
end
```

Submit once. Only a successful receipt authorizes a separate service. One
exchange per guest can be in flight. A terminal poll consumes its ticket.
While the guest stays connected, keep polling even after a long delay:
silence neither cancels nor repeats an exchange. After 60 seconds without an
answer another exchange may start. A late answer still counts.
An interruption after commit can lose the receipt. On an unknown outcome,
reconcile before taking further action. Never automatically repeat or refund.
Session IDs reject delayed requests after reconnect and sequence numbers
suppress duplicate delivery. The exchange covers inventory only. Script
effects and later service delivery are separate. Rust uses `inventory::transact`
with `Ok(None)` for local success or `Ok(Some(ticket))` for a pending request,
then `inventory::transaction_status` (`Ok(false)` while pending).

### Vehicle power

With `vehicles.control`, call `vehicles.set_power_limit(handle, fraction)` and
`vehicles.get_power_limit(handle)`. The inclusive range is 0–1, initially 1.
Zero removes forward and reverse propulsion, including AI drive. Steering,
brakes, momentum and vertical lift remain available. A saved vehicle restores
its limit. The setter takes effect when the host commits the callback.

For kinematic rides, `ride.set_power_limit(fraction)` targets the mounted ride.
Pass a second argument, `ride.set_power_limit(fraction, power_key)`, to address
a specific ride from the host. Both `ride.get_ride_state()` and
`vehicles.get_ride_state()` expose `power_key`. Rust uses
`v02::vehicles::{get_ride_power_key, set_ride_power_limit}`. The same
`vehicles.control` permission and host rule apply. Zero cuts propulsion in
both directions. Coasting, steering, handbrake and normal braking still work.
The save and reliable host snapshots retain up to 64 non-default limits.
Set 1 to clear a limit. Treat keys as opaque. A bound mesh uses the defining
mod and persistent object ID, which must match across peers. Unbound meshes
use their asset path and an ordinal for additional copies. They require the
same spawn order across peers and loads. Removing an earlier unbound copy
can change keys.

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

### Parked vehicles in co-op

When the host unloads a persistent vehicle's cell, guests in its worldspace
or interior still see it at rest. A guest joining then gets the same vehicle,
including paint and dents. Its mod can open the shared trunk within reach.
The host checks the guest's last reported location and handles inventory moves.
New seats and driving wait until the host loads the vehicle again. A mod that
explicitly parks an object withdraws it from play until restored.

Use matching builds. Vehicle records with a known space now carry the space
and parking state. Older readers reject these records. Saves are unchanged.

### Placed references

With `game.read`, call
`world.find_refs{base_ids = {base_a, base_b}, center = point, radius = 512, max = 16}`.
Rust uses `v02::spatial_query::find_refs`. Each Luau row contains `ref`, `base`
and `pos`. The query scans up to 65,536 entries from the loaded spatial snapshot.
It skips disabled and dynamic references, filters by 1–64 nonzero bases and
3D distance in game units (0–100,000), then sorts by distance and reference ID.
The result limit defaults to 64 and accepts 1–256.

### Items on the ground

What `content.define_misc`, `define_armor`, `define_ammo` and
`define_consumable` make is drawn, when it is dropped, by its own `model` or,
without one, as the item `clone_from` names. It used to be there without being
seen.

### Adding an item players can pick up

Give the mod `content.define`, `game.read`, `events` and `save`. Ship the model
below or replace `model` with `clone_from` set to an installed misc item's
form ID. Use a distinct base for this one-off pickup.

```luau
local player, pump, placed = 0x14, nil, false

function on_init()
    pump = assert(content.define_misc({
        key = "pump", name = "Coolant Pump", model = "assets/pump.nif",
        weight = 1.25, value = 35,
    }))
    events.subscribe("item-added", player, pump.form_id)
    events.subscribe("tick")
end

function on_event(kind, data)
    if kind == "item-added" then
        storage.set("taken", tostring(data.holder))
        placed = true
    elseif kind == "tick" and not placed then
        if storage.get("taken") then placed = true return end
        local p = actors.get_position(player)
        if not p then return end
        placed = content.spawn_world_ref({
            base = pump.form_id, position = {x = p.x + 64, y = p.y, z = p.z + 32},
        }) `= nil
    end
end
```

This puts the pump near the player. Choose a clear spot in a known cell for
a fixed placement. Leave Activate to the game for the Take prompt, weight,
value, pickup sound, added message and Pip-Boy entry. No overlay is needed.

The loose reference lasts for this session. Save the **pickup**, so an
untaken pump can be placed again on load. Keep the definition key stable
for the inventory copy. `item-added` identifies the holder and base for any
acquisition of that item. `activate` reports an attempt against the live
reference. Neither event guarantees a single shared pickup across co-op peers.

### Weapons

With `content.define`, `content.define_weapon` makes a weapon of the mod's own.
`clone_from` names the game's weapon it works like, and also the one it looks
like: it is held, aimed, holstered, drawn and put away as that weapon, by the
player, by NPCs and by other players' characters, and lies on the ground as it.
A weapon cloned from a rifle is held as a rifle, one cloned from a baton as a
baton.

> **Changed:** weapons defined by a mod used to have no look at all: whoever
> held one stood with bare fists. Mods that drew something in the hand
> themselves to hide that will now show both; use `set_held_shown` (below) or
> give the weapon a `model`. A weapon without `clone_from`, or cloned from
> something that is not a weapon, is still held with bare fists.

`model` takes the place of the cloned weapon's model in the hand, on the hip and
on the ground. The stance and the clips stay those of `clone_from`.

- `assets/....nif`: used as it is. The textures it names must be the game's.
- `assets/....glb` or `.gltf`: exported with "+Y up"; one unit is one game unit
  and the origin is where the hand holds it. Colour, normal map, vertex colours,
  cut-out and blended alpha, glow colour and double-sided parts are kept. Metal
  and roughness only set the shine. Parts skinned to bones are refused,
  animations are left out, and one part has at most 65,535 points.
- `meshes\...`: a model of the game.
- `procedural:...` cannot be held; the weapon looks as `clone_from`.

With `api = "0.4"`, `icon` is the picture in the menus: an `assets/....png` or
`.dds`. Files are read with the same path and size limits as a mod's other
models. One that is missing or broken leaves the look of `clone_from`, with one
line in the log.

A save holding such a weapon loads without the mod; the weapon is then gone from
it. In co-op every player needs the mod to see its model.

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

### Dust and mesh ride wheels (API 0.4)

Declare `vfx.draw` for gameplay dust and `vehicles.control` for ride telemetry.
Luau scripts need the corresponding script permissions too. Call once per
footfall or at a distance interval per moving wheel. For example, in a
gameplay callback after a wheel has travelled 20 game units, use

```luau
local state = vehicles.get_ride_state()
if state and state.speed_kmh > 2 then
    for _, w in ipairs(state.wheels) do
        if w.grounded and w.surface == "sand" then
            vfx.emit_dust {
                pos = w.point, vel = {x=0, y=0, z=22},
                strength = 0.35 + 0.45 * w.slip, color = {r=0.62, g=0.45, b=0.27},
                size = 32, lifetime = 1.3,
            }
        end
    end
end
```

Positions are world game units (Z up), velocity is game units per second,
size is initial diameter in (0, 512], lifetime is seconds in (0, 15], and
strength is opacity in [0, 1]. Use linear RGB, normally 0 to 1. Zero strength
emits nothing. Invalid input returns nil and a host error. Successful calls
are best effort. Distance and particle budgets can suppress rendering.
High uses wind, scene lighting and soft depth intersections on the main
camera. Off and Low use the same call for a simple puff.

Smoke and dust that should hang in the air take optional fields on the same call:
`growth` (0.1 to 16, last diameter over first), `wind` (0 to 2, share of the game's
wind), `rise` and `swirl` (units per second), `drag` (0 to 20 per second, how fast
the puff's own speed is lost) and `camera_fade` (0 to 4096 units, closer to the
camera it thins out). With any of them set, the others default to 2.2, 0.24, 0, 0,
2.3 and 0. Without them the puff is the plain one. `facing_light = true` lights a puff by the
side it turns to the camera (grey against the sun, bright with it); without it the puff is lit
like open ground, the same from every side. Off and Low take growth, wind
and rise into account roughly. High keeps at most 128 puffs in the air for all mods
together, so ask for fewer, larger ones. Rust guests call `v04::dust::emit_puff(spec,
v04::dust::PuffMotion { .. })`.

The local mesh ride reports front then rear. Only read point and surface
while grounded. Surfaces are `road`, `rock`, `dirt` or `sand`. Slip is an
estimated 0 to 1 fraction from sideways motion and rear brake lock.
Dismounting clears the snapshot. For hooves, pass the actual footfall
world position directly to `vfx.emit_dust`. No vehicle permission is needed.

Rust guests enable the `v04` SDK feature. Use
`v04::ride_crash::get_ride_wheels()` (empty off a ride) alongside the existing
ride state and call `v04::dust::emit_dust(v04::DustSpec { pos, vel, strength,
color, size, lifetime, facing_light })` with `types::Vec3` and `v02::Rgb`.

### Per-ride crash tolerance (API 0.4)

With the vehicles.control permission, call Luau `vehicles.set_crash_tolerance(handle, limits)`
or Rust `nvforever_codemod::v04::ride_crash::set_crash_tolerance` with a
`ride_crash::CrashTolerance`. Supply every field. The gameplay call replaces the
limits for one owned vehicle or standalone mesh. Reapply on spawn or a new
streamed handle. Release and unload discard the setting. Only the mesh ride
controller currently ejects riders. Conventional cars keep their seat behavior.
Untuned rides retain the original impact, hop, pitch-slam, flip and combat rules.

| Field | Meaning |
| --- | --- |
| min_impact_speed | Minimum speed into the surface in game units/s, discounted on slopes |
| head_on_angle | Maximum deviation from a square hit, 0–90 degrees |
| max_land_fall_speed | Downward speed in game units/s above which a landing throws the rider, however the bike comes down |
| max_land_pitch, max_land_lean, max_land_yaw | 0–180 degrees. Checked but no longer used: `SetRideHandling`'s `land` sets the angle a landing survives |
| flip_angle | Independent inversion threshold measured from upright, 90–180 degrees |
| min_melee_damage, min_power_damage | Minimum dealt damage for a strong blow or power-scaled damage for a power attack |
| min_blast_damage, max_blast_distance | Minimum damage after falloff and maximum distance in game units to the nearest body part |

Values must be finite and nonnegative. A landing above `max_land_fall_speed`
throws the rider, with `SetRideHandling` or without. At or below it only the angle
that `SetRideHandling` allows counts. A pitch slam or an actor hit
alone cannot throw a tuned rider. A blast that can knock down is judged by the
ride's blast limits alone, without the on-foot knockdown roll. The setter returns true
on success or nil and a host error in Luau. Check for the function before
calling when using an older bundled script host.
