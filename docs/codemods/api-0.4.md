# Code Mods API 0.4 authoring guide

Code Mods `0.4` (`api = "0.4"`) is a superset of API `0.3.1` (including `0.1`,
`0.2`, `0.3`, and `0.3.1` interfaces) that adds the character motion tier
(WebAssembly-only, see
[code-mods-0.4-animation.md](../design/code-mods-0.4-animation.md)) and new
gameplay/world extensions usable from both Rust/WebAssembly and Luau mods
([code-mods-0.4.md](../design/code-mods-0.4.md)) [design].

API `0.1` is frozen; APIs `0.2`, `0.3`, `0.3.1`, and `0.4` are unstable until a
named release freezes them and may still change between releases. The canonical
WIT contract lives in
[`schemas/codemod/wit-v04/world.wit`](../../schemas/codemod/wit-v04/world.wit)
(mirrored byte-for-byte in
[`crates/nvforever-codemod/wit-v04/world.wit`](../../crates/nvforever-codemod/wit-v04/world.wit)).

## Manifest (`codemod.toml`) & capabilities

Set `api = "0.4"` in `codemod.toml` and request only the permissions your mod
uses. Requesting any `0.4` token in an older manifest (`0.1`–`0.3.1`) fails
load validation; missing a required token fails component preflight and runtime
checks.

### Gameplay & world capabilities (`api = "0.4"`, Wasm & Luau)

| Capability token | WIT interface (`nvforever:api@0.4.0`) | Purpose |
| --- | --- | --- |
| `audio.radio` | `radio-audio` | Zero-ESP Pip-Boy radio stations, local picks for owned stations, DJ queues, and adaptive multi-stem music |
| `ui.menus` *(0.3+)* | `balance-game` | A balance ring the player steers (`ui_menus.balance_start`) |
| `render.material` *(0.3+)* | `surface` | Layers, wiping and marks on a mod's own rigs, meshes and vehicles |
| `net.sync` *(0.3+)* | `coop-players` | Other players' actors and the friendly-fire setting |
| `input.bind` *(0.2+)* | `light-input` | Take the local player's light toggle for one gameplay tick |
| `ui.overlay` *(0.2+)* | `crosshair` | Crosshair visibility, HUD colour and the native activation prompt |
| `game.read` *(0.1+)* | `water` | How high the water stands at a point |
| `game.write` *(0.1+)* | `container-rules` | What the player may put into a mod's own container, and what the menu says when not |
| `content.define` *(0.2+)* | `item-looks` | Menu pictures of the mod's own items; hide or show its weapon's held model |
| `combat.vats` | `combat-vats` | Custom VATS weak points on actors, vehicles, and skinned rigs |
| `camera.cinematic` | `camera-cinematic` | Declarative multi-track cutscene sequencer with `Esc` skip and state restore |
| `world.destruct` | `world-destruct` | Destructible props, glTF fracture stages, Rapier debris, collision/navmesh breach |
| `vfx.procedural` | `procedural-gfx` | Dynamic RGBA8 canvas textures (`<= 2048` px) and runtime triangle meshes |
| `net.localhost` | `external-bridge` | Opt-in loopback HTTP/1.1, `ws://`, and UDP telemetry (off by default) |
| `net.http` | `external-bridge` | Opt-in cleartext public HTTP/1.1 and `ws://` to approved `[network].allow_hosts` (off by default) |
| `world.build` *(0.3+)* | `world-builder-v04` | Streaming worldspaces/cells, static chunks, heightfields, lighting volumes, save-only `PlaceKey` |
| `vfx.draw` / `render.material` / `assets.preload` *(0.2+/0.3+/0.3.1+)* | `vfx-render-v04` | Static prop batches, local reflection probes, GPU texture capability queries |
| `anim.rig` / `combat.vats` *(0.3+/0.4)* | `anim-ik-v04` | `NavGraph` rig locomotion and joint-bound physics/VATS hit proxies |
| `world.walk` | `moving-spaces` | Walk inside an owned rig and, with `net.sync`, draw its walkers (experimental) |
| `dialogue.scene` | `dialogue-v04` | Authored modal dialogue scenes (list/wheel choices, optional voice lip-sync) |
| `events` *(0.1+)* | `events-v04` | Subscribe to `0.4` events (`on-event-v04`) |

### Character motion tier capabilities (`api = "0.4"`, Wasm-only)

See [code-mods-0.4-animation.md](../design/code-mods-0.4-animation.md) for the
motion tier design and budgets.

| Capability token | WIT interface (`nvforever:api@0.4.0`) | Purpose |
| --- | --- | --- |
| `anim.pose` | `pose-control` | Claim actor bone poses for the motion tier |
| `anim.movement` | `movement-control` | Claim actor root motion / capsule displacement |
| `physics.rig` | `physical-rig` | Powered physical rigs on living actors |
| `debug.draw` | `motion-debug` | Motion-tier debug shapes (development only) |
| `anim.assets` | `anim-assets` | Read package animation assets and engine clip data |

Rig commands are taken whatever the actor is doing, one `suspended` by the engine's idle or
on furniture too: with its root body powered or limp the idle ends and it leaves the
furniture, as when knocked out. A command the engine cannot take returns an error: `denied`
for an actor dead, out cold or in a conversation, `not-found` while no rig is built.

All API `0.1`–`0.3.1` tokens (including `net.sync` and consent-gated
`render.shader`) remain available under `api = "0.4"`.

### Luau package

Use a matching engine and `fnvtool` build with Luau API 0.4 support. A build
that requires a compiled component for 0.4 cannot load this example.

[design] Save this as `codemod.toml` beside `main.luau`. The example requests
radio and event access. Keep `script-permissions` in sync with the capabilities
your scripts use and include each one in `permissions`. Leave out `component`
for a Luau package. See [script host permissions](script-host.md#host-bindings-and-permissions).

```toml
id = "example-v04-luau"
name = "Example 0.4 Luau Radio"
version = "0.1.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Example Author"]
license = "MIT"
description = "A Luau radio station with event callbacks"
function-prefix = "ExampleRadio_"
permissions = ["events", "audio.radio"]
script-permissions = ["events", "audio.radio"]
```

### Wasm component

```toml
id = "example-v04-radio"
name = "Example 0.4 Radio"
version = "0.1.0"
api = "0.4"
component = "example_v04_radio.wasm"
authors = ["Author Name"]
license = "MIT OR Apache-2.0"
description = "Minimal API 0.4 code mod"
function-prefix = "ExampleV04_"
permissions = ["events", "audio.radio"]
```

## Language bindings (`0.4` modules & callbacks)

| WIT interface (`0.4.0`) | Luau global (`runtime = "luau"`) | Rust SDK (`nvforever_codemod::v04`) |
| --- | --- | --- |
| `radio-audio` | `nvf.radio_audio` | `v04::radio_audio` |
| `combat-vats` | `nvf.combat_vats` | `v04::combat_vats` |
| `camera-cinematic` | `nvf.camera_cinematic` | `v04::camera_cinematic` |
| `world-destruct` | `nvf.world_destruct` | `v04::world_destruct` |
| `procedural-gfx` | `nvf.procedural_gfx` | `v04::procedural_gfx` |
| `external-bridge` | `nvf.external_bridge` | `v04::external_bridge` |
| `world-builder-v04` | `nvf.world_builder_v04` | `v04::world_builder_v04` |
| `vfx-render-v04` | `nvf.vfx_render_v04` | `v04::vfx_render_v04` |
| `anim-ik-v04` | `nvf.anim_ik_v04` | `v04::anim_ik_v04` |
| `dialogue-v04` | `nvf.dialogue_v04` | `v04::dialogue_v04` |
| `events-v04` | `nvf.events_v04` | `v04::events_v04` |

API `0.4` adds the `on_event_v04(event)` Luau callback (`CodeModV04::on_event_v04`
in Rust). Motion-tier interfaces (`pose-control`, `movement-control`,
`physical-rig`, `anim-assets`, `motion-kernels`, `anim-events`, `motion-debug`)
are Wasm-only.

## Extensions overview

### 1. Zero-ESP radio & adaptive music (`radio-audio`, `audio.radio`)
- Register up to `8` Pip-Boy radio stations per mod (`register-radio-station`,
  `1..=128` `.ogg`/`.wav` tracks per station, optional worldspace transmitter
  position, radius, and static falloff), unregister with
  `unregister-radio-station`, and queue up to `32` DJ lines per station with
  `queue-radio-dj-line`.
- With `audio.radio`, call `nvf.radio_audio.take_tune(handle)` (WIT `take-tune`)
  for your own registered station. It returns `true` once if the local player
  selected its Pip-Boy row, then `false` until the next pick. Picks survive
  paused ticks and coalesce per station. Turning the row off leaves any earlier
  pick pending. Reception, track changes and other players never set the flag.
  Unregistering, retiring the mod or loading a save discards it. The flag is
  never saved or replicated. A stale or foreign handle returns `nil, HostError`
  with code `not-found`. Missing permission returns `nil, HostError` with code
  `denied`.
- Drive phase-locked adaptive music with `set-music-stems` (up to `8` stem
  sets per mod, `1..=8` stems per set), smooth `update-music-stem-weights`
  (`crossfade-ms <= 30_000`), and `clear-music-stems`.
- Zero-ESP stations use isolated UI-only Pip-Boy IDs (`0xFE7F_FE00..0xFE80_0000`)
  and never write synthetic FormIDs into vanilla saves.

### 2. Custom VATS weak points (`combat-vats`, `combat.vats`)
- Attach up to `64` custom weak points per mod to an `actor-ref`, owned
  `vehicle`, or owned `rig` via `register-vats-part` (`hit-radius`
  `0.5..=2000`, `hit-chance-mod` `-100..=100`, `damage-mult` `0..=10`,
  `max-hp` `1..=1_000_000`, optional `destructible`).
- Inspect HP with `get-vats-part-hp` and remove with `unregister-vats-part`.
- Subscribe to `events-v04::vats-part-hit` and `vats-part-destroyed`.

### 3. Cutscene sequencer (`camera-cinematic`, `camera.cinematic`)
- Start declarative cutscenes with `play-cutscene` (up to `8` per mod; up to
  `256` camera keyframes, `256` actor cues, `256` subtitle cues; optional
  letterbox, body visibility, movement lock, priority, and `Esc` skip).
- Query with `cutscene-status`, cancel with `stop-cutscene`, and listen for
  `events-v04::cutscene-finished`. Engine camera, movement locks, and letterbox
  state always restore cleanly on completion, skip, stop, or mod unload.

### 4. Destructible props & debris (`world-destruct`, `world.destruct`)
- Register up to `256` destructibles per mod on a `world-ref` or owned
  `prop-handle` (`MeshInstance`) via `register-destructible`, with up to `8`
  descending HP fracture stages (optional `.glb`/`.gltf` replacement mesh,
  `.ogg`/`.wav` sound, and VFX ID) and optional Rapier debris (`1..=24` chunks
  per prop, `128` active globally).
- Apply impact damage with `fracture-prop`, query HP with
  `get-destructible-hp`, and clean up with `unregister-destructible`.
- On breach (`hp <= 0`), optional `disable-collision-on-breach` removes the
  prop's Rapier collider and `invalidate-navmesh` removes matching runtime
  navmesh regions, emitting `events-v04::prop-stage-changed` and
  `prop-fractured`.

### 5. Procedural textures & meshes (`procedural-gfx`, `vfx.procedural`)
- Allocate up to `32` dynamic RGBA8 textures (`1..=2048` px, counted against
  `CodeModAssetBudget`) with bounded 2D canvas drawing (`<= 512` ops/call,
  `<= 2048` ops/frame, `<= 16 MiB` upload/frame, `<= 4 MiB` raw RGBA8 blit) and
  bind them to HUD images or `.glb` mesh materials with automatic restore on
  destroy or mod unload.
- Build up to `64` runtime triangle meshes per mod (`<= 65_536` vertices,
  `<= 196_608` indices).

### 6. Opt-in external bridge (`external-bridge`, `net.localhost` & `net.http`)
- Both tokens are **strictly off by default** even after the player enables the
  mod. Declare exact `host:port` targets (no wildcards or credentials) in
  `codemod.toml`:

  ```toml
  permissions = ["events", "net.localhost", "net.http"]

  [network]
  allow_hosts = ["127.0.0.1:8080", "api.example.com:80"]
  ```

- **What the player is asked:** In **Settings -> Code Mods**, enabled mods with
  network permissions show a dedicated **`Network access`** row (`Off` by
  default) displaying the exact `[network].allow_hosts` list. Enabling it opens
  a confirmation prompt naming the mod and its host list. Approval is stored in
  `codemods.ini` (`[CodeModNetworkApproved]`) with a signature of `allow_hosts`
  and automatically lapses whenever a mod update changes `allow_hosts`.
- **Cleartext only & limits:** Only `http://` and `ws://` are supported
  (`https://` and `wss://` are refused; traffic over `net.http` is
  unencrypted). Requests never follow 3xx redirects, enforce timeouts
  (`250..=30_000` ms, default `5_000` ms), cap bodies (`1 MiB` request, `4 MiB`
  response, `<= 32` headers, `<= 8` in-flight HTTP, `<= 4` open WebSockets at
  `<= 256 KiB`/msg), and deliver responses via `events-v04`
  (`net-http-response`, `net-ws-message`, `net-ws-closed`).
- **What is blocked:** `net.localhost` allows loopback only (`127.0.0.0/8`,
  `::1`, IPv4-mapped `::ffff:127.0.0.0/104`, plus loopback UDP
  `telemetry-broadcast` at `<= 120` msgs/s, `<= 8192` B). `net.http` allows
  public hosts only and blocks every non-public IP range after DNS resolution:
  - **IPv4:** `0.0.0.0/8` ("this network"; routes to localhost on Linux),
    `127.0.0.0/8` (loopback), `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`
    (RFC 1918 private LAN), `169.254.0.0/16` (link-local / cloud metadata),
    `100.64.0.0/10` (RFC 6598 CGNAT), `192.0.0.0/24` (RFC 6890 IETF protocol
    assignments), `198.18.0.0/15` (RFC 2544 benchmarking), `224.0.0.0/4`
    (multicast), `240.0.0.0/4` (RFC 1112 reserved), and `255.255.255.255`
    (broadcast).
  - **IPv6:** `::1` (loopback), `::` (unspecified), `ff00::/8` (multicast),
    `fc00::/7` (ULA), `fe80::/10` (link-local), `fec0::/10` (deprecated
    site-local), `2001:db8::/32` (documentation), IPv4-mapped `::ffff:0:0/96`
    when the embedded IPv4 is non-public, IPv4-compatible `::/96` when the
    embedded IPv4 is non-public, IPv4-translated `::ffff:0:0:0/96`, 6to4
    `2002::/16`, NAT64 well-known `64:ff9b::/96` and local-use `64:ff9b:1::/48`,
    and Teredo `2001::/32`.

### 7. Streaming worlds & `PlaceKey` saves (`world-builder-v04`, `world.build`)
- Define up to `16` worldspaces (`define-worldspace`), `256` cells
  (`define-cell`, `<= 16` aliases each), `512` static visual/collision chunks
  (`register-static-chunk`), `128` tiled heightfields (`register-heightfield`,
  grid dim `<= 129`, `<= 32 MiB` collision per mod), and `128` blending
  lighting volumes (`register-lighting-volume`).
- Query the player's current location with `current-place()`, which returns a
  versioned `PlaceKey` persisted in NVForever's save (`__nvf_world_v04__` /
  `place_v1`). Co-op `PlaceKey` sync is not part of this API cut.

### 8. Render/VFX extensions (`vfx-render-v04`)
- Spawn up to `128` instanced static prop batches (`spawn-static-batch`,
  `vfx.draw`, up to `2048` instances/batch).
- Register up to `64` local reflection probes (`register-reflection-probe`,
  `render.material`), wired into `reflection_sky`.
- Query live GPU texture format capabilities via `texture-capabilities()`
  (`assets.preload`, `vfx.draw`, or `render.material`); uncompressed RGBA8 KTX2
  and DDS images inside `.glb`/`.gltf` assets decode within
  `CodeModAssetBudget`.

### 9. Rig locomotion & joint hit proxies (`anim-ik-v04`)
- Navigate skinned `.glb` rigs along `NavGraph` with `move-rig-to-navmesh`
  (`max-replans <= 16`) and `stop-rig-locomotion` (`anim.rig`).
- Attach up to `128` box/capsule joint hit proxies per mod (`<= 16` per rig)
  via `attach-rig-proxy` (`anim.rig` or `combat.vats`), wired into combat hits
  and optional VATS targeting (`vats-part = true`).

### 10. Modal dialogue scenes (`dialogue-v04`, `dialogue.scene`)
- Open up to `4` authored dialogue scenes per mod via `open-dialogue-scene`,
  update stages with `set-dialogue-stage` (`<= 16` lines, `<= 12` list or wheel
  choices, optional `0.3.1` voice lip-sync cue), and close with
  `close-dialogue-scene`.
- Subscribe to `events-v04::dialogue-choice` and `dialogue-closed`. Modal input
  leases always release cleanly on close, `Esc`, interrupt, or mod unload.

## Local impacts and surface marks

[design] API 0.4 adds methods to `actors`, `combat` and `vfx`. Positions, normals and
velocities are in game space, with distances in game units and time in seconds. The
observations and visuals stay local. No save record or network message is added.

### Observing an actor (`game.read`)

`actors.effect_profile(ref)` returns the current loaded actor's `child` flag and
`kind` (`human`, `ghoul`, `mutant`, `creature` or `robot`). A missing subject,
unresolved traits, unreadable race flags or unknown creature type can give `nil`.
Treat that as unknown. A creature without a race has no Child race flag. NPCs use
the live race, including overrides, with ghoul races recognized by editor ID.
`fluid` is reserved and currently nil.

Register one gameplay callback per method. A replacement takes over and passing
`nil` unsubscribes. Successful registration returns true. The host batches up to
128 observations per owner between gameplay deliveries, dropping excess records.
These callbacks observe resolved actions and have no damage decision return value.

* `combat.on_impact(cb)` supplies the fields of `PreDamageEvent` plus `damage`
  (dealt), optional `weapon_kind` (numeric weapon animation type), `unarmed`,
  `body_part` (location, negative if unknown), `material` (actor impact material,
  default organic), optional `victim_kind`, `direction` and `bone`, and flags
  `severed` and `exploded`. A missing contact can fall back to the victim position
  and travel from the blast or source. Each newly lost part can produce a record.
  An unmatched part removal has kind `other` and zero damage. Avoid adding up
  these observations as a damage total. No exit, swing or retained-joint data is
  inferred. Co-op coverage is limited to hits resolved here.
* `combat.on_fragment_motion(cb)` reports `actor`, `id`, centre `point`,
  `velocity`, optional `body_part` and `landed` (touching the environment) at
  first observation and after a unit of travel. Key by actor and ID together.
  IDs are local to the simulated piece or separated ragdoll body.
* `combat.on_fragment_contact(cb)` reports the surface `point` and outward
  `normal` with those fields on contact, recontact and after four units of
  contact displacement. A wall can count. At most 128 bodies are sampled per
  observed physics step across mods. Short contacts between samples can be missed.

### Drawing and replacing marks (`vfx.draw`)

`vfx.set_default_impacts_hidden(kind, hidden)` accepts `"blood_spray"`,
`"blood_world"`, `"blood_body"` or `"blood"` for all three. It changes future
built-in effects on known non-child organic subjects. Other owners keep their
own choices. Passing false clears the requested bits for the caller. Unload
clears all its choices. Existing marks, sounds and damage are unaffected.

`vfx.spawn_decal(spec)` accepts the following optional fields on the existing
`DecalSpec`. `vfx.spawn_actor_decal(ref, spec)` supplies `actor` and
`vfx.spawn_material_decal(spec, normal_map, orm, gloss)` supplies the three
material fields. All three return the same kind of owned handle.

* `actor` casts from the supplied position along the inward direction
  (`-normal`) onto visible posed triangles. The mark follows `bone` (name,
  case insensitive, up to 128 bytes) or the closest Bip01 joint. It follows
  that joint through animation and ragdoll. It can slide on a bending surface.
* For a world mark use a surface point and normal from a ray or contact. The
  forward decal projects onto rendered depth along that normal. `thickness`
  controls projection depth (0.05–128, default 4, capped at 4 on actors).
  Setting `gloss` on a world mark selects liquid shading. Depth reconstructs the
  receiving surface, darkening low areas and leaving a thinner film on rises.
  The effect does not simulate flow.
* `age` and `grow_secs` are 0–600, default zero. The side grows linearly to
  `size` over `grow_secs`. Initial age must precede any positive `lifetime_secs`.
  `vfx.update_decal` changes alpha, scale relative to the growing side, rotation
  or position. A new position moves the projector without another surface cast.
* Supply a colour `texture`, optional tangent-space `normal_map` and optional
  linear `orm` (red occlusion, green roughness, blue metallic). `gloss` ranges
  from 0 to 1 and sets the roughness factor to max(0.089, 1 − gloss). PNG and
  DDS paths stay under package `assets/`. Each file is limited to 16 MiB and
  2048 pixels per axis. A package caches 64 images shared with particles.
  Colour and linear reads of one file count separately.

```luau
function on_init()
    assert(combat.on_fragment_contact(function(hit)
        local subject = actors.effect_profile(hit.actor)
        if not subject or subject.child then return end
        vfx.spawn_decal({
            position = hit.point, normal = hit.normal, size = 8,
            texture = "assets/mud.png", gloss = 0.65, thickness = 2,
            grow_secs = 0.4, lifetime_secs = 8,
        })
    end))
end
```

A handle confirms the request was queued. A projection miss, missing joint,
unavailable albedo or full renderer retires an extended request. Missing optional
maps are omitted. Use `mod_scope.release_handle(h)` to end a mark early.
Extended spawns require fewer than 64 owned decals, and the renderer admits 128
code-mod decals overall. Changing location or losing a parent ends the extended
mark. Owner retirement releases remaining marks and subscriptions.

`vfx.burst_particles`, `vfx.spawn_particle_emitter` and
`vfx.update_particle_emitter` use the supplied `texture` on world and bone
billboards. Missing images use the shared puff. Up to 512 textured particles
per owner share the 1024 particle and dust slots.

Rust guests use `events_v04::effect_profile`, `events_v04::observe_effects` and
`CodeModV04::on_effect_events`. The rendering imports are
`vfx_render_v04::spawn_surface_decal` and `set_default_impacts_hidden`.

## Balance ring (`balance-game`, `ui.menus`)

`ui_menus.balance_start(spec)` puts a ring on the screen with a small circle the
player keeps inside it while it is pushed about, with the mouse, the left stick
or the movement keys. The field's radius is `1`; `ring` (`0.05..1`) is the ring,
`ball` (default `0.14`) the circle, `push` and `push_gap` how hard and how often
it is thrown, `hold_secs` the time inside that wins, `out_secs` the time outside
in one go that loses. Tab or the pad's B gives up. The player's movement, view
and attack are held while it runs. It runs on the calling machine only, one at a
time; poll `balance_state()` for `countdown`, `running`, `won` or `lost`, and
call `balance_stop()` when done. See `examples/codemods/balance-ring`.

## Taking the light toggle (`input.bind`) [design]

Call `input.take_light_toggle()` each gameplay tick while your mod handles the
local player's light. In Rust the import is `v04::light_input::take_light_toggle()`.
The mod decides when to call. Skipping a tick immediately leaves that tick's
decision to another caller or to the usual scope night vision or flashlight.

```lua
if controlsLamp and input.take_light_toggle then
    local fired, label, hold = input.take_light_toggle()
    if fired then switchLamp() end
    if type(label) == "string" then
        showHint((hold and "Hold " or "") .. label .. ") Light")
    end
end
```

The first caller in gameplay tick dispatch order gets `true` once. Idle,
repeated and later calls return `false`. The optional label and hold flag are
available even while idle. The default hint is `Hold Tab) Light` or `Hold B) Light`.
A separate Toggle Light binding supplies its own display text with `hold = false`,
including any controller gesture. A keyboard Menu Mode hold still works alongside
a separate key and reports the held binding when it fires. With no binding or no
active input, both hint values can be `nil`. A permission error returns `nil, err`.

Menu Mode taps still open the Pip-Boy. Native drivers keep their headlights.
The call neither consumes the underlying key nor changes the personal light
directly. No claim or input carries over on focus loss, death, unload or a new
session. [documented: `light-input@0.4.0`, `engine/nvf-play/src/flashlight.rs`]

## Holding the shot and the crosshair (`input.bind`, `crosshair`)

For a mod whose player cannot always line a shot up: firing over the back of a mount or out of a
vehicle's window, a two-handed act, a scripted moment. The holds are names of
`consume-control`, like `stance` and `ride`, so they last one frame and a mod that stops,
reloads or fails lets go at once. Call them each frame.

- `consume-control("gunfire")`, in Luau `input.hold_fire()`: no shot or throw starts, so no
  ammo, sound or recoil, also for automatic weapons; what was winding up stays in. The
  trigger itself stands: a button still held fires once the mod lets go (a semi-automatic
  weapon its one shot). Melee and VATS mode's shots are not held. `consume-control("attack")`
  is the other choice: it takes the pull away, and the player has to press again.
- `consume-control("crosshair")`, in Luau `hud_overlay.hide_crosshair()`: the crosshair is off
  for that frame and the prompt under it stays, so a mod can draw a mark of its own there
  with `hud-overlay`.
- `consume-control("sights")`: a gun is not aimed, so no sights or scope come up and the
  view does not zoom; an aim already up goes down, and a toggled one is dropped. A melee
  block is left alone. For a shot the mod holds, so the player is not left looking down
  sights that will not fire.
- `crosshair.visible()`, in Luau `hud_overlay.crosshair().visible` (`ui.overlay`): whether the
  engine's crosshair shows, as last drawn. False in menus, down true iron sights or a scope,
  and when the player has it off; a mod's own hold does not count. Draw a mark in the
  crosshair's place only while it is true.

See `examples/codemods/hold-fire`.

A mod camera that stands for the player's own eye (a layer with a position and `hide-head`)
can see a gun as on foot. While it calls `input.consume_control("first-person-arms")` each
frame (`input.bind`) and a gun is drawn, the first-person arms and gun are drawn at that camera
and the body's own arms and weapon are not, so the hip hold and the sights are the usual ones.
Holstered, with a melee or thrown weapon, and without the call, the view shows the body's arms.
Only this screen's picture changes: other players see the whole body as before.

## Replacing the activation prompt for one frame

In 0.4, `nvf.hud_overlay.prompt(spec)` (`ui.overlay`) returns `true` or
`nil, err`. Call it each tick while the interaction is available.

```luau
nvf.hud_overlay.prompt({
    action = "Take", name = "Coolant Pump", form = pump.form_id,
    note = "Auxiliary unit", lines = {{key = "inspect", hold = true, action = "Inspect"}},
})
```

Only `action` is required (1–64 UTF-8 bytes). `name` allows 0–96 bytes
and `note` up to 64 bytes below the name. Text cannot contain control
characters. `key` names your registered input action. Its current binding
follows the input device, with `?` for an unavailable binding. Omit it to
show Activate. `lines` accepts up to four more rows, each with `action`
under the same limit, optional `key` and optional `hold` (default false).

Supply an item base `form` for the game's WG/VAL figures. These take priority
over optional finite, nonnegative `weight` and `value`. Omit all three for
a prompt without the divider. `grey` defaults to false. When true the prompt
is dimmed and blocks normal activation. The call only presents an interaction.
Handle your own input, including disabled actions and hold timing, and consume
Activate separately if the world should not receive it.

The prompt and picked-object brackets replace the world's display this frame.
The lowest load order wins, with the last call from that instance used.
`input.consume_control("prompt")` still hides the world prompt and leaves this
one visible. Normal HUD restrictions apply, including menus, dialogue, photo
mode, VATS and HUD off. Requests expire each frame and on unload. They are
local to the display and never saved or replicated.

## Added lines on the game's prompt

A mod's own actions can stand in the prompt the game draws under the crosshair, in its font,
size, colour and place:

```
E) Ride
G) Actions
Shedwin
```

No new call: the action word the mod already gives carries them, split by U+2063
(`"\u{2063}"`, M below), three parts for each line: word, keyboard or mouse key, controller
button. The engine shows the key of the device in use and adds the ")".

- A vehicle (`vehicles.set_use_prompt`, label of 1..=160 bytes):
  `verb M name M word M key M pad_key`. An empty name keeps the vehicle's own. A ride mesh
  takes no name part: `verb M word M key M pad_key`.
- An interactable or activator prompt (`world_builder.register_interactable`, `action` of up to
  96 bytes): `verb M word M key M pad_key`.

The lines appear and go with the prompt and stay under "E)" at its left edge. Past two lines the block grows upward from the name, so it stays in the view. With an empty
verb they show alone, the first one where "E)" would be. The mod still reads its own key and
does the action. Engines without this draw the first added action on the "E)" line.

## The player's HUD colour (`crosshair`, `ui.overlay`)

`crosshair.hud-color()`, in Luau `hud_overlay.color()`, gives `{ r, g, b }`, 0 to 1 each: the
colour the player has the HUD and the menus in (the `hud-colour` setting, a custom one too), at
full brightness. A mod's own prompts and signs drawn in it match the game's. The player may
change it at any time, so ask again when drawing instead of keeping the first answer:

```lua
local c = hud_overlay.color() or { r = 1, g = 1, b = 1 }
hud_overlay.update_text(label, { text = "Ride", x = 0.5, y = 0.6, color = { r = c.r, g = c.g, b = c.b, a = 1 } })
```

## Other players (`coop-players`, `net.sync`)

`coop_net.peer_actor(peer_id)` gives the actor standing for another player in
this world, for calls that take a reference (bone positions, ropes, effects).
`coop_net.friendly_fire()` is whether the host lets players hurt each other
(true outside co-op). See `examples/codemods/coop-players`.

On the host, `coop_net.peer_character(peer_id)` returns the guest's saved
character ID as 16 lowercase hex digits, including leading zeros. Keep it as
a string when saving ownership. A lobby number can be reused. The same
character can return in another slot, even with quest sync off.

The result is `nil` on guests, for peer 0, for absent or disconnected peers,
and until the ID arrives. Older guests identify themselves only when they
answer the quest question. While two connected guests report the same ID,
both lookups return `nil`. The ID comes from the guest's save and is no
proof of account identity. This Luau helper requires API 0.4 and `net.sync`.

## How high the water stands (`water`, `game.read`)

`water.surface-at(point)`, in Luau `spatial.water_height(pos)`, gives the height of the surface of
the water a point is in or over: the one the player swims at, for lakes and rivers and for placed
pools. It is `nil` where there is no water. A cell with water has one height for all of its ground,
the dry ground too, so compare it with the ground:

```lua
local top = spatial.water_height(pos)
local hit = spatial.raycast({ x = pos.x, y = pos.y, z = pos.z + 100 }, { x = pos.x, y = pos.y, z = pos.z - 2000 })
local depth = top and hit and math.max(0, top - hit.point.z) or 0
```

Placed water counts from above it down to its own bottom. Rays go through water.

## What goes into a mod's container (`container-rules`, `game.write`)

`container-rules.set-rules(container, rules)`, in Luau `inventory.set_rules(ref, rules)`, says
what the player may put into a container of the mod's own: a reference made from its
`content.define_world_object({ kind = "container" })`. An item that may not go in never leaves
the player: a worn one stays on, no stack asks "how many?" first, and the container menu shows
the mod's line until the next command.

```luau
assert(inventory.set_rules(rack, {
    only = {                                    -- left out: every item may go in
        { item = rifle, most = 4, text = "All four hooks are taken." },
        { item = scope },                       -- any number
    },
    text = "Only rifles go on this rack.",      -- for everything else
    quest_text = "A quest needs that.",         -- given: quest items stay with the player
    max_weight = 60,
    weight_text = "The rack would not hold that.",
}))
inventory.set_rules(rack, nil)                  -- everything goes in again
```

- `most` is how many of the item the container holds in all; 0 refuses it with its own `text`.
  A whole stack gives what still fits, and Store All leaves the rest with the player.
- The newest rules count, also while the menu is open. So a mod can work out what still fits
  from what is inside and set the rules again when that changes.
- Up to 64 items, each once, and texts of one line up to 120 characters. Without a text the
  menu says "That does not go in here."
- Taking things out is never refused. What scripts and mods put in is not looked at.
- Not saved, and gone with the mod: set them again after a load.
- In co-op the rules hold on the machine they were set on, for the player there. Set them in
  every player's game for a container that more than one of them can open.

## Item looks (`item-looks`, `content.define`)

These two calls extend `content.define_weapon`, whose `clone_from` and `model` say how the weapon
is held and drawn. They are an interface of their own because the `weapon-def` record of
API 0.2 is fixed, and no earlier call hides the weapon an actor holds: `body-visibility` hides the
player's whole body, and `put-weapon-away` holsters.

- `set-item-icon(item, icon)` gives an item this mod defined a picture for the
  menus, an `assets/....png` or `.dds` of the mod; `none` takes it away. A perk this
  mod defined shows it in the Pip-Boy and the level-up list. In Luau it is the `icon`
  of `content.define_weapon` and `content.define_perk`.
- `set-held-shown(actor, weapon, shown)` hides or shows the model of a weapon
  this mod defined while `actor` holds it, in the hand and on the hip. In Luau
  `content.set_held_shown(actor, weapon, shown)`. Use it while the mod draws the
  weapon itself, such as a thrown one in the air. The actor keeps its stance.
  - The player (`0x14`) needs only `content.define`; any other actor also needs
    `game.write`.
  - Another weapon the actor takes is never hidden. Hiding ends when the actor
    puts the weapon away for another, and when the mod ends. A weapon may be
    hidden up to 2 seconds before it reaches the hand.
  - It changes only what this machine draws. In co-op each player's own copy of
    the mod hides it there.

What a weapon looks like in the first place is under
[Weapons](README.md#weapons).

## Surfaces (`surface`, `render.material`)

A rig, mesh instance or vehicle of the mod can look other than its model file says:
its named materials get layers (dirt, frost, a second paint), the layers can be wiped
off, and small marks can be put on it. The target of a call is a handle, or the
`persist_id` of a persistent object, drawn or not. Rust guests use
`nvforever_codemod::v04::surface`; Luau has the `surface` table.

```lua
surface.set(handle, { materials = { Body = { layers = {
    { name = "dust", mask = "up", color = {0.5, 0.4, 0.3}, strength = 0.6, wipe = 1 },
    { name = "damp", mask = { height = {0.0, 0.4} }, color = {0.3, 0.3, 0.3}, blend = "multiply" },
} } } })
surface.set(handle, { layers = { damp = 0.2 } })                              -- strengths by name
surface.set(handle, { layers = { dust = { cutoff = 0.3, roughness = 0.9 } } })  -- and cutoff, color, roughness
surface.wipe(handle, { at = hit, radius = 12, layers = {"dust"}, amount = 0.3 }) -- one stroke
surface.wipe(handle, { layers = {"damp"}, amount = 0.3 })                     -- the whole object
local id = surface.add(handle, { sheet = "assets/marks.png", grid = {4, 4}, cell = {2, 1},
    at = hit, normal = normal, size = 8 })
surface.add(handle, { sheet = "textures/signs/sign01.dds", area = {0.1, 0.2, 0.6, 0.9}, background = "dark",
    tint = {0.8, 0.5, 0.1}, painted = true, part = "lid", space = "rest", at = {0.4, 0.7, 1.1}, normal = {1, 0, 0}, size = 0.5 })
surface.set_mark(handle, id, { strength = 0.5 })
surface.remove(handle, "all")                                                 -- or an id, {near, radius} or {part = "lid"}
surface.set(handle, nil)                                                      -- the file's own look
```

- **Layers** lie on each other in order. `mask` is a picture's channel, a height range,
  `"up"`, or nothing for everywhere. `strength` is only where a layer starts: an object that
  already has a layer of that name keeps its own, so a mod can give the same look at every start.
  `layers` beside `materials` changes a layer's strength, cutoff, color and roughness in place. It is cheap
  enough for a fade over many frames, and co-op sends only those values. Cutoff, color and roughness
  come from the look again when the look is given again; put `layers` in the same call to avoid a step.
- **Base.** `base_map` takes the place of the file's own base colour picture, alpha too, on its texture layout.
  With a `color_map` or `base_color` the colour is 2 x base x `color_map` x `base_color`, so a mid-grey base
  shows them as they are.
- **Wiping** takes `amount` off (negative puts it back). With `at` it works in a spot and
  needs a layer with a wipe group (`wipe = 1..4`); layers of one group are wiped together. Without
  `at` it is the whole object. A new full layer over a wiped one: `amount = -1`.
- **Marks** can have relief (`normal_map`, green up as in glTF) and shade, roughness and metal (`orm`), pictures with the same cells
  as `sheet`. A mark put on at a world point keeps the names of the model's nodes it lies on, so
  `surface.remove(handle, { part = "lid" })` takes off all on that node and on the nodes under it. With `at` in rest
  space give the name yourself (`part = "lid"`): when the model has a node of that name the mark goes on it,
  and turns with it.
- **Signs.** `sheet` may also be a `textures/....dds` of the player's own game or of a mod it has loaded; it is
  read there and never copied, and a player without the file sees nothing there (one line in the log).
  `area` is the part of the picture to use, as fractions {left, top, right, bottom}; it keeps its shape and
  `size` is its longer side. `background` says what to leave out: `"alpha"` (the usual), `"dark"`, `"light"` or a
  colour, or `{ of = ..., low = ..., high = ... }` with own limits: at `low` or under it a point is left out, at
  `high` or over it it stays whole. The values are 0 to 1 of the picture as stored: alpha, how light, how dark,
  how far from the colour. `tint` gives it one colour, and
  `brightness` (0 to 4, usually 1) makes a dull picture clearer. All of these work on the mod's own pictures too, without
  `normal_map` and `orm`.
- **Painted marks** (`painted = true`) are part of the paint: vehicle paint's wear, the layers and wiping go over
  them as beside them, and they are the last to go when an object has more than 40 marks. On one part a later picture goes over an
  earlier one, and bullet holes go over both. `remove` with `"all"` or a place takes them
  too: to clear bullet holes only, remove those by id or part. On a look with a
  `base_map`, that picture's alpha says where paint is left (1) and where the mark is missing with it (0).
- **Spaces.** `at` is in game units (`space = "world"`, the default) or in the model file's
  own space in its rest pose (`"rest"`); radius and size go with it. A world point may lie
  up to 7 units off the drawn model. A mark's may lie farther, as a hit on the simple shape round
  a body does: it goes on the first surface facing it within 140 units along its normal, behind the
  point or else in front of it. A point with no such surface is dropped, and the log says how far
  off the nearest is. `add` gives an id before that is known: a mark that `list` still does not show
  some frames later was dropped. What is kept, and what `list` tells, is in rest space.
- **Saves.** The look of a persistent object is saved with it, wiping and marks included, and
  goes when the object goes. While its mod is missing, object and look are kept and not drawn.
  A handle without a `persist_id` has its look for as long as the handle lives.
- **Co-op.** The host's looks are everyone's. A guest may only `wipe`: the host does it, if the
  guest stands by the object, and it comes back to all. Any other write to a host's object is
  `denied` on a guest. For a guest's own copy of a host's object, `surface.mirror(handle, persist_id)`
  makes the handle show it.
- **Limits.** 8 materials, 16 layers each and 64 in all, 4 with tiles and 4 mask pictures per
  material, 40 marks (the oldest goes) per object; 128 objects and 128 writes a frame per mod;
  128 objects in a save. Pictures are `assets/` paths. A spot is as fine as the model's box
  cut into 32 parts each way.

`{ reference = id }` and `{ item = id }` are reserved for placed objects and items and fail.

## Secondary chains

With `api = "0.4"` or newer and the `anim.rig` permission, declare a chain
once on an owned skinned rig. Use the handle returned by
`anim_ik.spawn_skinned_rig` on the gameplay tier. The WIT interface
`nvforever:api/rig-chains@0.4.0` (Rust SDK feature `v04`, module
`nvforever_codemod::v04::rig_chains`) provides
`set-rig-chain`, `drive-rig-chain` and `clear-rig-chain`. In Luau, for example,

```luau
assert(anim_ik.set_rig_chain(rig, {
    id = "tail", bones = {"Pelvis", "Tail", "Tail1", "Tail2", "Tail3"},
    stiffness = 0.55, damping = 7, drag = 2, gravity = 0.3, wind_scale = 1,
}))
-- Optional for one step. The engine already tracks running speed.
assert(anim_ik.drive_rig_chain(rig, "tail", {
    accel = {x = 0, y = 0, z = 1}, wind_scale = 1.2, agitation = 0.2,
}))
-- When retiring this chain
assert(anim_ik.clear_rig_chain(rig, "tail"))
```

Supply 2–8 exact glTF node names in direct parent-to-child order. The first node
is pinned. The others receive local rotations over the current pose. Start at
`Tail` to leave a procedural tail root entirely under mod control. Reusing an ID
replaces its chain. Each rig accepts eight IDs. Destroying the rig clears them.

All declaration fields are required. Stiffness and gravity (fraction of g) range
from 0 to 1, damping from 0 to 15 per second, drag from 0 to 20 per second and
wind scale from 0 to 2. Drive fields are optional. Acceleration uses game world
axes (Z up), ±100 m/s² per component. Agitation ranges from 0 to 1. The last drive
for the next step wins. After that step, acceleration and agitation return to zero
and wind scale returns to the declaration value. Invalid paths, ranges, excess
chains and drives for missing IDs return `nil, error`. The turns are only drawn: other
players, the physics and what the mod reads don't have them.

Wind scale has no effect yet: the air stands still, and the chain only feels the air it
runs through.

## What a rig or vehicle is struck as

A shot, a blow or a blast shows the game's own effect, sound and debris for the
material it meets. A mod's rigs and vehicles have none unless the mod names one, and
are struck as dirt.

```luau
-- A rig, under `anim.rig` (`rig-joints@0.4.0`)
assert(anim_ik.set_rig_hit_material(rig, "organic"))
-- Every vehicle of a key this mod has defined, under `vehicles.control` (`vehicle-motion@0.4.0`)
assert(vehicles.set_hit_material("crawler", "metal"))
```

The names are the game's impact materials: `stone`, `dirt`, `grass`, `glass`, `metal`,
`wood`, `organic`, `cloth`, `water`, `hollow_metal`, `organic_bug` and `organic_glow`.
Any other gives `nil` and an error that lists them. `nil` takes the material away.

- A vehicle of `metal` is struck as glass on its `window_glass`, `headlight_glass`,
  `taillight_glass`, `brakelight_glass` and `reverselight_glass` parts, and as `cloth` (soft, no sparks) on its tyres. Every other
  material holds for the whole vehicle.
- With a material the game leaves no decal of its own on the body: that would hang in
  the air once the body moves. Draw your own marks with the `surface` calls.
- A rig has one material. Weapon fire meets the box round the whole rig, not the shapes
  of `rig_collision.set_rig_colliders`, so a part cannot have another. A blast beside a
  rig shows the ground's.
- The effect starts where the shot met that box, which can be a little off the model.
- In co-op, set it in every player's game, as the rig is spawned or the vehicle defined.
  Whoever shoots sends the others the effect their own game chose.
- The `projectile-hit` event gives a material code for such a body. Code mod 32 is the
  game's collision material nearest to the name.

## What of a vehicle stops a shot

A vehicle's body is one box, `half_extents`, and shots pass whatever of the model stands out
of it, a car's cabin say. A larger body would drive differently. With `vehicles.control` a
mod gives the vehicle boxes for weapon fire alone (`vehicle-shot-boxes@0.4.0`):

```luau
if vehicles.set_shot_boxes then
    assert(vehicles.set_shot_boxes("buggy", {
        { center = { x = 0, y = -14, z = 95 }, half_extents = { x = 50, y = 80, z = 14 } },
    }))
end
```

- Call it after `define_vehicle`, with at most 4 boxes: game units, in the vehicle's own axes
  (x right, y ahead, z up) about its origin. It counts for every vehicle of that key, also
  those already there. `nil` or an empty list takes the boxes away.
- Guns, projectiles, `spawn_projectile` and the fire of others meet them. The hit is one on
  the vehicle, with its hit material, and `vehicle-hit` comes as for the body.
- Nothing else meets them: no body, blow, blast, prompt, camera or line of sight. So an NPC, and
  V.A.T.S., still take somebody behind the cabin to be in the open.
- They shield nobody in the vehicle. A shot that would strike somebody who sits there passes
  them, and so does the fire of who sits there, or fire that starts inside one of them. A
  projectile of `spawn_projectile` is the exception: it stops on them with somebody inside too.
- In co-op, call it in every player's game.

## Limbs lost to a vehicle

Who a vehicle kills stays in one piece. With `vehicles.control` a mod can change that, on
the world host (`vehicle-impacts@0.4.0`):

```luau
if vehicles.set_hit_dismember then
    assert(vehicles.set_hit_dismember(true))
end
```

- A person or creature the hit kills, or a corpse it runs over, can then lose a limb or be
  torn apart. The chance grows with the vehicle's mass and speed and with how light the
  body is, up to 88 %. For a grown person it starts at about 52 km/h with a car of 1,750 kg
  and about 153 km/h with a motorcycle of 200 kg.
- It counts for every vehicle and motorcycle in the game, not only the mod's own, as long
  as one mod has it on. It ends with `false`, or when the mod stops. It is not saved.
- Players never lose limbs this way.
- A co-op guest gets `nil` and an error: the host's game decides what its vehicles do.

## Walking on an owned rig (experimental)

`moving-spaces@0.4.0` requires `world.walk` and `anim.rig` on the gameplay instance. Each peer
controls its own player in one active room. The host approves guest membership.
Use an owned, unit-scale glTF or rigid NIF rig, game-space Z up and local +Y forward.
Check each function on `rig_collision` for availability. These writes return
`true` when staged, or `nil, error`. Read back after commit and a physics frame.

- `enter_space(rig, boxes, feet, yaw)` uses 1..48 local boxes with Vec3
  `center`, positive Vec3 half extents `half` and optional `gate` (0 fixed,
  1..8 switchable). Start inside, within 384 units of your player, on clear
  support. All panels start closed. Local yaw in radians clockwise from +Y.
  Use a dense list. The component limits are ±4096 for local positions and
  0.1–4096 for half extents. The yaw limit is ±100 radians.
- `drive_space(rig, velocity, omega, closed)` updates world units/s, world
  right-handed angular velocity in rad/s and closed-panel bits (gate 1 = bit 0).
  Refresh at least every 250 ms of play. Obstructed panels stay open.
  Velocity components are limited to ±5000, angular velocity to ±10.
- `space_state(rig)` returns nil while absent or pending, or local feet
  `{x,y,z,yaw,grounded,crouched,closed}`. Errors return nil plus the error.
- `leave_space(rig, outside, airborne)` requests a clear local point within
  256 units. Ground exits also require support. A refused exit keeps membership.
  Nil outside is emergency release. Loss of owner, rig or heartbeat also releases.

Release a seat before entering and wait for the room to clear before reseating.
Loss of the root for 0.5 seconds or of drive for 0.75 seconds of play requests
emergency release. Travel and load discard the room. A manual save of this
position is refused while inside or attached to an airborne ride. Autosaves
wait. A guest saving a preserved solo world can still save it.

### Co-op walkers

[documented: `moving-spaces@0.4.0`, `engine/nvf-play/src/codemod_p2d/walkers.rs`]
Add `net.sync` to both permission lists for `rig_collision.draw_walker`.

```lua
local ok, err = rig_collision.draw_walker(rig, peer, ticket, {
    x = x, y = y, z = z, yaw = yaw, crouched = crouched, grounded = grounded
})
-- On departure or before transferring to another rig
local cleared, why = rig_collision.draw_walker(rig, peer, ticket, nil)
```

The host mod decides who may board. Assign a fresh nonzero u32 ticket for
each boarding across all of the mod's rigs, including transfers and re-entry.
Send the peer ID (0 for host, up to 254), ticket, rig identity and validated
local pose alongside the rig snapshot. Never send a machine's handle. Use
finite local feet within ±8192 per axis, clockwise yaw within ±100 radians,
and two booleans. A `space_state` result also fits. Validate pose changes on
the host. This function checks bounds and membership, not paths through walls.

Call on **every machine**, including the host, the walker and observers, for
each admitted peer with each rig pose write. Use that machine's owned rig and
the same snapshot time for both writes. Seed the boarding pose before waiting
for `space_state`. Blend only samples with the same ticket. Only the walker
calls `enter_space` and `drive_space`. Solo play needs no ticket.

The host renews membership independently of pose data. A guest waits up to
0.5 seconds for a matching grant and the old seat to release. Retry entry if
membership is still pending after a packet gap. A missing local write for
0.75 seconds or missing host refresh for 1 second drops the binding. A nil
pose clears only the matching rig, peer and ticket. At most 16 peers can be
tracked per machine. An accepted write means staged, not admitted.

[documented: `engine/nvforever/src/vehicle_passengers.rs`] The observer
samples local feet and yaw on the rig's drawing clock and applies the drawn
root, including bank. Local motion drives the legs, with crouch where the
skeleton has sneaking clips. A live seat takes precedence. Drawing a walker
does not create a seat, grant control or move the physics proxy.

Experimental. Use on loaded ground. Firing, melee, VATS, activation, grabbing
and quick loot are blocked while walking. No interior shooting or use queries,
carrier hull, save restoration or NPC walking. Keep public sessions disabled
until tested.

## A rig only the own player bumps into

`rig_collision.set_rig_colliders` is the world host's. For a rig that each game draws for
itself (an animal, a cart), a guest would walk through it. With `world.collide`, on the host
and on a guest alike (`local-rig-colliders@0.4.0`):

```lua
if type(rig_collision.set_local_rig_colliders) == "function"
    and type(rig_collision.clear_local_rig_colliders) == "function" then
    local ok, err = rig_collision.set_local_rig_colliders(rig, {
        shapes = {{kind="capsule", radius=24, half_height=20, local_offset={x=0,y=0,z=50}}},
    })
    -- When finished with this rig
    rig_collision.clear_local_rig_colliders(rig)
end
```

- Only this machine's own player is stopped as they walk, and the vehicles and ride meshes
  this machine drives itself. Other people, shots, the camera and paths do not meet it, and nothing is sent to
  other players.
- A vehicle that hits the rig hard enough raises one `vehicle-impact` for the vehicle's mod
  with no `hit_ref`. Keeping the throttle down against the rig does not repeat it.
- Only `shapes` is read, 1 to 16 as `set_rig_colliders` takes them. A second call replaces
  the first. A mod has eight such rigs, beside its eight shared ones.
- The shapes follow the rig and go with it. They do not push or carry anybody.
- A player more than a few units inside (getting off, or the rig walked onto them) walks out
  through the whole rig, and is stopped again from outside. Somebody seated on the rig does
  not meet it.

## How a limp body falls

A corpse, somebody knocked out (`physics.set_ragdoll`) and the limp bodies of a
`physical-rig` fall as the original game's do, or, with the player's setting Experimental
ragdolls on, all of them the way described here. A mod may ask for it per actor, whatever
the setting, and its own values then go first
(`limp-bodies@0.4.0`, `physics.write`):

```luau
assert(physics.set_limp_feel(actor, {
    soft = 0.25,    -- 0 to 0.5: the share of a joint's range at each limit where it slows
    pull = 0.2,     -- 0 to 0.33: a pull to the relaxed pose, a share of the limb's weight
    scatter = 1,    -- 0 to 1: a blast or hard hit swings each limb its own way
    relaxed = {     -- optional, radians; joints not named rest mid-range
        { bone = "L Calf", bend = 0.8 },
        { bone = "L Thigh", bend = 0.5, out = 0.2 },
    },
}))
physics.set_limp_feel(actor, nil)   -- as the player's setting has it again
```

- Each part is off when it is 0 or left out, and an actor with every part off falls as the
  player's setting has it. Other actors are never touched.
- The skeleton's own joint limits stay. `soft` only slows a joint on its way to one.
- `soft` and `pull` work once the body is down (or hangs from something): the fall itself is
  the original game's.
- The pull lifts no limb against gravity and fades as the body comes to rest.
- `scatter` makes a throw no bigger. A mod hears of an `explosion` a frame after it threw
  people: a body already flying when `scatter` is set is scattered then.
- It works on any skeleton. `bend` is a knee's or an elbow's bend from straight, or how far
  a limb is forward of hanging, and `out` its angle to the side; the last two need a
  person's legs and trunk. `bone` is the end of the bone's name.
- It is kept whether the actor is limp or not, until `nil`, the mod's end, or 64 later
  actors. Of two mods, the last to ask has the actor. It is not saved: set it again after a
  load.
- In co-op each player's game works out the fall itself. Set it in every player's game;
  the `explosion` event comes on the host only, so tell the others.

## Rigid NIFs as owned rigs

Gameplay API 0.4, `anim.rig`, WIT `rig-joints.spawn-nif-rig`. Check for the
function before calling it on an older installation.

```luau
local rig, err = anim_ik.spawn_nif_rig({
    asset_path = "assets/meshes/example.nif",
    root_node = "Body", joints = {"Arm", "Pin"},
    pos = p, rot = q, scale = 1,
})
if rig then
    anim_ik.set_rig_joint_override(rig, "Arm", {x=0,y=0,z=20}, {x=0,y=0,z=0}, 1)
end
```

Use `meshes/...` for a mounted game NIF (including loose overrides) or
`assets/...` for your package. Use forward slashes, no drive, leading slash
or `..`. Package NIFs look first for same-name DDS files under the package's
`assets/textures/` in lowercase, then use game textures. Nothing is installed.
Supply a game-space position. Rotation defaults to the identity quaternion
and scale to 1. Without `root_node`, keep the file roots. With it, keep only
that node and descendants and reset its local transform to identity. The
optional `joints` array exports exact node names. Omit it for all named nodes,
use an empty array for a fixed model. Ambiguous joint names are rejected.
Unselected ancestors inside the subtree still position their children.

This loads rigid triangles in bind pose. No skin, clip, controller, embedded
light, particle or Havok simulation runs. Joint rotation deltas are XYZ degrees
on the NIF's local axes, with offsets in its parent frame. Use the normal
`set_rig_transform`, joint, tie, attachment, collision and `destroy_skinned_rig`
calls. The mod must replicate poses and create its own local copy on each peer.
No persistent binding is created.

A bad request returns the usual host error. File loading happens after commit.
A handle acknowledges the request. A file, geometry or node selection failure
logs the owner, path and reason and retires the handle. Missing diffuse maps
warn and use the ordinary material fallback. Spawn outside the movement loop.
Shared limits are 16 live rigs per mod, 64 overall. Each NIF must have a valid
Fallout 20.2.0.7 block table (user 11, Bethesda 14–34) and fit 4 MiB, 4096 blocks, 512 scene
objects, depth 64, 128 joints of up to 96 bytes, 192 parts, 120000 vertices,
240000 triangles and 64 texture roles. Private DDS files have a 32 MiB
combined budget per rig, 4096 pixels per side (1024 for cubes).

## Rig cutouts

[documented: `rig-joints` in `schemas/codemod/wit-v04/world.wit`,
`engine/nvforever/src/codemod_anim_ik/cutouts.rs`] Gameplay 0.4 with
`anim.rig` in both lists. Use a local owned rig on each machine.

```luau
type RigCutout = {center: Vec3, half_extents: Vec3}
-- anim_ik.set_rig_cutouts(rig: AnimIkOwnedHandle, joint: string,
--     volumes: {RigCutout}) -> (boolean?, HostError?)
local ok, err = anim_ik.set_rig_cutouts(rig, "Panel", {
    {center={x=0,y=0,z=20}, half_extents={x=10,y=3,z=16}},
})
-- Show the whole cabin in photo mode. Keep the opening for the seated camera.
anim_ik.set_rig_photo_cutouts(rig, "Panel", {})
```

[documented: `engine/nvforever/src/codemod_anim_ik/cutouts.rs`] Both functions
take the same arguments and return the same result. Each replaces only its
own list. Until you call `anim_ik.set_rig_photo_cutouts`, the normal list
applies in every view. Once set, the photo list takes over on the frame
photo mode opens, solo or in co-op. Set it in advance so it works while
scripts are frozen. Closing photo mode immediately restores the latest
normal list, including writes made during co-op photo mode. Pass `{}` to
either function to draw the uncut rig in that view.

[documented: `crates/fnv-codemod/src/phase3e.rs`] Each list accepts up to
four axis-aligned boxes in a dense array. Use finite centers
within ±100000 per axis and half extents from 0.001 to 8192. Include the
joint in the NIF spawn selection. Coordinates use the joint's original local
axes and units (Z up for NIF, Y up for glTF), before the rig's scale and pose.

[documented: `cutouts.rs`, `engine/nvf-play/src/codemod_p3e.rs`] The last
write per list on each rig before a draw wins. Success acknowledges staging. The renderer
clips rigid triangle lists under the joint in bind pose and interpolates
vertex attributes on the edges. The openings move with the parts in colour,
depth and shadow passes. Skinned and morphing primitives are skipped. No
caps are added. Specify collision shapes separately. Weapon target bounds
are unchanged. Unknown joints, unsupported streams or exceeding the budget
(120000 source vertices, 240000 triangles, 120000 new vertices per edit)
log a warning and leave the previous result in place. Submit at spawn when
possible. A later first nonempty edit can reopen the NIF. Both lists share
the original geometry. Switching views reuses the cached meshes. Destroying
the rig releases both lists and the originals. No save or network state is added.

## Rigs drawn between writes, and joints held at a bone

A mod writes its rig once a movement step; the screen draws more often than that,
or less. `rig-joints@0.4.0` has two options for what happens in between, both for
any rig from `anim_ik.spawn_skinned_rig` or `anim_ik.spawn_nif_rig`, under `anim.rig`. Neither changes what
the mod, the physics or other players read.

**`anim_ik.set_rig_drawing(rig, drawing)`** is for the rig's place, its joints and
the IK targets on it:

| `drawing` | Between two writes | While the next write is not there yet |
|---|---|---|
| `"ahead"` (the default) | blended | goes on along the last movement, for at most two steps |
| `"between"` | blended | stays at the newest write, never past it |
| `"written"` | the newest write | the newest write |

Leave `"ahead"` for whatever keeps moving as it did: a vehicle, a mount. Take
`"between"` for a rig that may change its shape at any step, such as a rope: going
on from a sudden change draws a shape the mod never wrote. It costs time instead.
A mod that hears of a frame's steps in the next frame is drawn that many steps
later, at most two, so beside an `"ahead"` rig it trails a little.

**Drawing a replicated rig seat.** The host calls `attachments.attach_actor` as
usual. For each confirmed rider, each guest (observers too) calls
`mounts.set_rider(local_rig, local_actor, {seat_offset = root_offset})` on its
own copy. Use the local player's 20 or the local actor returned by
`coop_net.peer_actor`. This requires `anim.rig`. Leave door travel disabled
unless the mount actually travels through doors. Clear with
`mounts.set_rider(local_rig, local_actor, nil)` on release, space change or
replacement, before declaring another copy. Reconcile again on late join.

The declaration identifies the replica only. The host supplies the joint,
joint-local actor offset and turn. The renderer uses the local drawn joint,
including scale on the joint ancestry, with offsets in game units. Ambiguous
declarations, missing joints and old peers retain the world pose. Only a live
host attachment can hold the rider. Physics, aim and release stay on that
stream. Keep seat joints independent of post-propagation hand ties.

**`anim_ik.tie_rig_joint(rig, joint, tie)`** holds a joint at the bone of a living
actor. The bone is taken as this very frame draws it, with animation, IK, the view's
swing and the first-person arms' own field of view in it. A bone from
`anim_ik.actor_bone` is a frame old by the time a rig written to it is drawn.

**`anim_ik.set_ik_target`** on another player, a companion or an NPC bends the limb from
the pose the body is about to be drawn in, on foot or on a seat, whoever posed it. Clear
the layer and the body is back in that pose in the next frame. A layer that cannot be
applied (no living body here, or not the bones named) says so once in the log.

```luau
assert(anim_ik.set_rig_drawing(rope, "between"))
assert(anim_ik.tie_rig_joint(rope, "Ring0", {
    actor = 0x14, bone = "Bip01 R Hand",
    pos = {x = 6, y = 1.9, z = -3.2},      -- on the hand's own axes, in game units
    follow = {"Ring1", "Ring2", "Ring3"},  -- nearest first
}))
-- When the hand lets go
assert(anim_ik.untie_rig_joint(rope, "Ring0"))
```

- `first_person`: for the player, `true` is their own arms and `false` the whole
  body. Left out, it is whichever of the two is in view. Other actors have one body.
- `rot`: turns the joint with the bone, as the rotation from the joint's axes to the
  bone's. Left out, the joint keeps the turn the mod wrote.
- `weight`: 0 as written, 1 (the default) at the bone. Raise it over a few steps to
  bring a joint to a hand without a jump.
- A joint has one tie. A new one replaces it; destroying the rig drops them all. A
  tie to an actor or a bone that is not there leaves the joint as written.

**How the rest moves along.** The tied joint is shifted from where it was written to
the bone. Each joint in `follow` gets a share of that shift: `1 - way / length`, where
`way` is the distance to it along the listed joints and `length` the distance to the
last one. So the first gets nearly all of it and the **last one listed none**: it is
where the untouched part begins. No gap between two neighbours grows by more than
`shift / length` of itself, so list enough joints for the shifts you expect: 15 units
over a list 150 units long stretch it by a tenth. A joint that hangs from a tied or
following one in the skeleton and is not listed goes along with it whole. Followers
keep their own turn. A joint two ties list gets both shares, so a rope can be held at
both ends. At most 64 joints follow one tie.

Keep writing the rig as before: the tie only closes what is left between the last
write and the frame. The arms are drawn over the world, so a rope behind the hand
does not cover it. See the [held rope example](../../examples/codemods/held-rope/main.luau).

## Seats and mounts: in the air, waiting, fast travel

A player in a vehicle's seat, on a ride or attached to a mount counts as in the air only while
that is: a car or bike by its own wheels, a mount the engine only carries the player on by what
its mod says. Waiting, fast travel, scripts and falls all go by this, so a parked car is on the
ground and a long drive downhill is no fall.

During gameplay tick, `script.call` (`game.write`) also exposes local collision streaming.
`script.call("GetCollisionReady", nil, {x, y, margin})` returns 1 if every cell in the
XY square is installed, 0 otherwise. Margin is the half-width in game units, 0–4096.
Check support separately, since a loaded cell can be empty.
`script.call("RequestCollisionAhead", nil, {dx, dy})` returns 1 for an accepted hint,
0 when unavailable. The last accepted offset across mods (length at most 8192 units
from local feet) adds an anchor for one exterior streaming pass. Loading is asynchronous.

[design] `script.call("SetRideWobble", nil, { from, full })` sets the thresholds for all
ridden bikes on the host, including bikes other players drive. The setting starts off and
lasts across rides until changed, the last writer unloads or the session ends.
Reapply it after loading a save.
Use finite values with `0 < from < full <= 10000` that stay distinct at single precision.
A hit short of a throw starts a wobble at `from` and reaches full strength at `full`.
The speeds are in game units per second, measured into the surface with a slope discount,
or as speed lost to heavy loose objects. Countersteer or ease off to recover.
Passing `{ 0 }` or a zero first value with a second value in range cancels active wobbles.

[design] The sixth value of `SetRideHandling`, `air`, is the share of the engine's own controls and
spin in the air, from 0 (the engine's own) to 1.5. At 1 a held stick turns the bike over at up to
360 degrees a second, and a full flip takes about 1.3 seconds; at 1.5 up to 540, and about 1.
Above 1 only flips turn faster: rolling and turning sideways stay at the engine's own fastest.
How a landing is judged does not change with it.

[design] Two optional gameplay reads use the existing script interface. Both require
API 0.4, `script.functions`, `game.write` and `vehicles.control`. Probe each
with `local ok, version = pcall(script.call, "GetRemotePedals")` and use it only
when ok and version is 1. On older engines keep the prior input path. Pass no
calling reference and one exact positive token from `mod_scope.token(handle)`.
A foreign, stale or wrong-kind handle is an error. A guest or a missing sample
returns nil. The host reads the latest simulation sample without consuming it.

* `script.call("GetRemotePedals", nil, {token})` returns the text
  `throttle|brake|handbrake` for a live car with a confirmed remote driver.
  Throttle is signed, brake is a fraction and handbrake is 0 or 1. Includes timeout braking.
* `script.call("GetRemoteRideStep", nil, {token})` takes a root mesh and returns
  `generation|waiting|kmh|gas|airborne|pitch|bank|powerKey` while a friend drives.
  The flags are 0 or 1. Discard motion history on generation change or a wait
  for road collision. Speed is absolute, gas is 0 to 1, angles are radians.
  The remaining text after the seventh separator is the ride power key, possibly
  empty. A timed-out or held rider supplies zero gas.

A guest can read a received vehicle pivot with the same permissions. Probe
`pcall(script.call, "GetRemotePivot")` for version 1 first. Then
`script.call("GetRemotePivot", nil, {token, "turret"})` returns the displayed
local angle in radians (X pitch or Z yaw, wrapped to ±π). It returns nil on
the host or before the first sample. It never sets a target.

[design] `script.call("GetRideLandingSpeed")` reads how fast the bike the local player is on came
down at its last touchdown, in game units per second: 0 while it is in the air, and the same value
from the touchdown to the next take-off. Read it when `get_ride_state()` goes from `airborne` to not.
It is also set by a landing that throws the rider, whose ride state is gone by then. For a co-op
guest it is taken from the bike as drawn there, so it can be some tens of units off.

[design] What a drop costs the riders is the mod's to decide. Nobody has a fall of their own while
they sit on a vehicle or an animal. On a bike with crash limits a landing that throws the rider
costs health only for the speed along the ground. A thrown body falls from where it came off, so
one thrown over an edge pays the game's fall damage for what it falls from there.

[design] `SetRideHandling` holds for the player's own bike and names no model, so the host cannot
know from it how a friend's bike of another model should handle. A file beside the model with
`.ride.json` after its name (`bike.glb.ride.json`, at most 4,096 bytes) says so, for the bikes other
players drive on the host:

```json
{ "accel": 0.42, "both": [0.8, 975], "single": [0.65, 870], "pitch_rad": 0.17, "delay_s": 0.2 }
```

`accel` and the pairs (sideways g, and the speed from which all of it is there) are those of
`SetRideHandling`. `both` holds on two wheels, `single` with one wheel off the ground and the bike
pitched over by more than `pitch_rad`, once that has lasted `delay_s` seconds. All five are needed.
Without the file, or with a wrong one, such a bike takes the host's own `SetRideHandling` values.

The following two calls describe the current mount and are forgotten on dismount.

| Call | What it says |
| --- | --- |
| `script.call("SetRideAirborne", nil, { 1 })` | The mount is off the ground (a jump); `{ 0 }` when it lands. |
| `script.call("SetRideWaitText", nil, { text })` | What the Wait key answers on this mount, up to 160 characters; `""` for the engine's own "You cannot wait while in a vehicle." |

Waiting is always refused in a seat or on a mount (the Wait Anywhere tweak excepted). Fast travel
from one is allowed on the ground and at no more than a little over a running player's speed.
A car stays where it is when the player fast travels out of it.

## Local sky hour (`local_sky`, `weather.write` + `interop.call`)

`local_sky` pins the rendered outdoor sky to a chosen hour on this machine only.
Nothing is sent in co-op or saved, and `GameHour` / `GameDaysPassed` are never
written. Available in Luau under API `0.3`, `0.3.1`, and `0.4` when both
`weather.write` and `interop.call` are granted.

```luau
if local_sky and local_sky.available() then
    assert(local_sky.set_hour(12, true)) -- noon, hold clock while alone
    -- ...
    assert(local_sky.clear())
end
```

- `local_sky.available() -> boolean`: true when the engine provides the hook.
- `local_sky.set_hour(hour, hold_clock?) -> (boolean?, HostError?)`: `hour` must
  be finite and in `[0, 24)`. Repeat calls are cheap. When `hold_clock` is
  `true`, the game clock pauses while no other co-op player is in play; with
  others in play the shared clock runs on. Waiting, sleeping, and fast travel
  still work normally.
- `local_sky.clear() -> (boolean?, HostError?)`: clears this mod's request. The
  first frame after clear shows the live game hour with no weather fade or roll.
- Outdoors only; requests made indoors apply once outdoors and reapply after
  cell or worldspace changes. The Visual Preset Editor's preview hour wins while
  active, and closing it brings back the mod's hour.
- Owned by the calling mod: cleared on disable, unload, reload, fault, or save
  load. When multiple mods set an hour, the last writer wins; when it clears,
  the previous active request applies.

## Goodbye replies and `.lip` files on mod dialogue

- **Goodbye replies:** picking a `goodbye = true` choice, or pressing `Tab`, `Escape`, or
  pad `B` while the choices include one, now calls `on_dialogue_choice` with that choice's
  `id`. If the reply has non-empty `text` and `duration_secs > 0`, the NPC says it with no
  choices (skippable as usual) and closes when it ends; otherwise, or when no choice is a
  goodbye, the conversation closes at once.
- **Voice `.lip` files:** when a line's `audio_asset` is a package `.ogg` or `.wav` and a
  matching `.lip` sits beside it (at most 2 MiB on disk, 4 MiB unpacked), the actor's mouth
  follows its 16 phoneme channels at the line's elapsed time. Missing or invalid `.lip`
  files fall back to the text/envelope mouth animation.
