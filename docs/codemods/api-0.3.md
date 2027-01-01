# Code Mods API 0.3 authoring guide

## Vehicle setup and ground contact

These calls use `vehicles.control` and are inherited from 0.2. Define the key first.
Set the model convention before spawning. Scale is game units per model unit
(0.001 to 1000). Forward accepts `+x`, `-x`, `+z` or `-z` in the Y-up model.
When only one field is set, the renderer estimates the other from `wheel_fl`
and `wheel_rl`, falling back to scale 1 and `-z`. Without a call the original
placement stays in effect. Physics mounts and seat coordinates stay in game units.

```luau
assert(vehicles.set_model_transform("cart", { scale = 70, forward = "+x" }))
local cart = assert(vehicles.spawn_vehicle("cart", pos, rot))
assert(vehicles.set_use_prompt(cart, { label = "Board" }))
assert(vehicles.set_use_prompt(cart, "none"))
assert(vehicles.set_use_prompt(cart, "default"))
```

A label replaces the action word only. Use 1 to 160 UTF-8 bytes without control
characters or all-blank text. Hiding the prompt leaves Activate alone. Default
restores the nearest free seat or trunk action.

The host can scale propulsion, including VTOL lift, from 0 to 1 without changing
steering or braking.
Only the host can replace the list of up to 64 references ignored by this
vehicle's chassis and wheel rays. Both settings last for the current handle.
Reads return committed values, so read back changes in a later callback.
If the callback's command queue is full, the model, prompt, power and
pass-through setters return an error and leave earlier requests in place.

```luau
assert(vehicles.set_power_limit(cart, 0.4))
assert(vehicles.set_pass_through(cart, { gateRef }))
-- In a later callback, restore full power and ordinary collisions.
local previous = assert(vehicles.get_power_limit(cart))
assert(vehicles.set_power_limit(cart, 1))
assert(vehicles.set_pass_through(cart, {}))
```

`vehicles.get_vehicle_state(cart, true)` adds `surface` to the vehicle and each
wheel in definition order. Only the boolean `true` requests the surface
query. If that query fails, the call returns `nil` and the error.
The values are `road`, `dirt`, `rock` and `sand`. Only grounded wheels
vote. The first wheel breaks ties. On open ground a wheel reads the landscape
texture under it. Other materials and no contact give `road`. Wasm callers can
read the pair with `get-vehicle-surfaces` alongside the unchanged state record.

```luau
local state = assert(vehicles.get_vehicle_state(cart, true))
for i, wheel in ipairs(state.wheels) do
    if wheel.grounded then print(i, wheel.surface, state.surface) end
end
```

## Shots on an owned vehicle

Subscribe with `events` (inherited from 0.2). The live vehicle's owner receives
the shot without needing `combat.write`. This notification cannot change damage.
The existing `vehicle-impact` event continues to describe physical collisions.

```luau
function on_init()
    assert(events_v02.subscribe("vehicle-hit"))
end

function on_event_v02(kind, hit)
    if kind == "vehicle-hit" and hit.vehicle == mod_scope.token(cart) then
        print(hit.kind, hit.damage, hit.shooter, hit.weapon, hit.projectile)
        print(hit.point.x, hit.point.y, hit.point.z, hit.normal.z)
    end
end
```

`cart` is the handle your mod spawned. The point and normal are in world space.
`kind` is `"hitscan"` or `"projectile"`. Unavailable form IDs are zero.
A harmless weapon hit still reports contact with zero damage.
A scripted projectile reports only its first vehicle contact. Subscribing
after that contact does not produce an event on a later bounce. Use
`events_v02.unsubscribe("vehicle-hit")` to stop. Wasm uses
`set-vehicle-hit-subscription` and the optional `on-vehicle-hit` export, whose
record carries a `hitscan` boolean. Ordinary gunfire from a co-op guest does
not generate a vehicle-hit callback on either peer. Remote flight replay
only draws effects.

Code Mods `0.3` (`api = "0.3"`) extends NVForever's sandboxed WebAssembly
Component Model platform (`0.1` + `0.2`) across eight pillars. API `0.1` is
frozen; APIs `0.2` and `0.3` are unstable until a named release freezes them and
may still change between releases. Retaining binary and behavioral compatibility
with `0.1` and `0.2` packages is a design goal [design, #6723]. Full
compatibility requires broader runtime validation.
The canonical WIT contract lives in
[`schemas/codemod/wit-v03/world.wit`](../../schemas/codemod/wit-v03/world.wit)
(mirrored byte-for-byte in
[`crates/nvforever-codemod/wit-v03/world.wit`](../../crates/nvforever-codemod/wit-v03/world.wit));
the architecture specification is in
[`docs/design/code-mods-0.3.md`](../design/code-mods-0.3.md).

## Luau numeric keys and script values

All 32-bit form IDs work as numeric keys, including IDs with the high bit set.
For example, `local seen = { [0xFF000001] = true }` makes `seen[0xFF000001]` true.
When Luau encodes a numeric `ScriptValue`, whole numbers from −2,147,483,648
through 2,147,483,647 use `int`. Other finite numbers use `number` (f64).
For numeric results returned to Luau by `script.call`, a registered `int`
return type selects `int`. All other numeric results use `number`, even 1.
Every integer from −2^53 through 2^53 is exact. Beyond that range, consecutive
integers can share a key. Use strings for larger identifiers. Signed 32-bit
fields still require values in range.

## Manifest (`codemod.toml`) & capabilities

Set `api = "0.3"` or `api = "0.3.1"` in `codemod.toml` and request the capability
tokens your mod uses. The 0.3.0 WIT ABI is shared by both manifest versions.
The shader members require API 0.3.1.

| Capability token | WIT interface (`nvforever:api@0.3.0`) | Purpose |
| --- | --- | --- |
| `net.sync` | `coop-net` | Co-op messaging, host-authoritative KV state, replicated entities |
| `world.build` | `world-builder` | Zero-ESP interior cells, door portals, runtime navmesh, terrain sculpts |
| `render.rtt` | `render-fx` camera members | RTT cameras and HUD/mesh image bindings |
| `render.material` | `render-fx` material members | PBR material layers |
| `render.shader` *(0.3.1)* | `render-fx` post-shader members | Bounded fullscreen post-processing |
| `interop.export` | `mod-interop` | Export RPC functions and publish pub-sub topics |
| `interop.call` | `mod-interop` | Call other mods' exported functions and subscribe to topics |
| `anim.rig` | `anim-ik` | Skinned glTF 2.0 rigs, 2-bone/FABRIK IK, active ragdoll blends |
| `ui.menus` | `ui-menus` | Retained interactive Bevy UI panels, controls, grids, 3D previews |
| `world.sim` | `world-sim` | Off-screen A-Life simulation agents and spatial I3DL2 reverb zones |
| `events` *(0.1+)* | `events-v03` | Subscribe to `0.3` events (`on-event-v03`) |
| `input.bind` *(0.2+)* | `pad-input` | Trigger pressure, both sticks, every stick reading of the frame |
| `physics.write` *(0.2+)* | `player-facing` | Hold the player's heading while a mod moves the player |
| `visual.bones` *(0.1+)* | `visual-share` | Hand the visual tick what gameplay decided |

API 0.3 and 0.3.1 manifests support semantic-versioned `[dependencies]` (resolved
via Kahn topological sort with lexicographical `mod_id` tie-breaking):

```toml
id = "example-overlay"
name = "Example Overlay"
version = "0.1.0"
api = "0.3"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Author Name"]
license = "MIT OR Apache-2.0"
description = "Minimal API 0.3 code mod"
function-prefix = "ExampleOverlay_"
permissions = ["events", "ui.menus"]
script-permissions = ["events", "ui.menus"]
[dependencies]
core-lib = "^1.0"
optional-fx = { version = ">=0.2, <1.0", optional = true }
```

Validate dependency graphs offline with `fnvtool codemod check-graph`.

## Language bindings (`0.3` modules & callbacks)

| WIT interface (`0.3.0`) | Luau global (`runtime = "luau"`) | Rust SDK (`nvforever_codemod::v03`) |
| --- | --- | --- |
| `coop-net` | `coop_net` | `v03::coop_net` |
| `world-builder` | `world_builder` | `v03::world_builder` |
| `render-fx` | `render_fx` | `v03::render_fx` |
| `mod-interop` | `mod_interop` | `v03::mod_interop` |
| `anim-ik` | `anim_ik` | `v03::anim_ik` |
| `ui-menus` | `ui_menus` | `v03::ui_menus` |
| `world-sim` | `world_sim` | `v03::world_sim` |
| `events-v03` | `events_v03` | `v03::events_v03` |
| `pad-input` | not yet (needs a Luau host rebuild) | `v03::pad_input` |
| `player-facing` | not yet (needs a Luau host rebuild) | `v03::player_facing` |
| `visual-share` | not yet (needs a Luau host rebuild) | `v03::visual_share` |

API `0.3` adds two guest exports:
- **Events (`events-v03`):** `on_event_v03(kind, data)` in Luau and
  `CodeModV03::on_event_v03` in Rust.
- **Interop RPC (`mod-interop`):** `on_interop_call(caller_mod_id, fn_name, payload)`
  in Luau and `CodeModV03::on_interop_call` in Rust.

## The eight API 0.3 pillars

### 1. Co-op & multiplayer mod sync (`coop-net`, `net.sync`)

A network operation requires an approved `net.sync` grant and an installed
co-op bridge. Without the grant, mutations return `denied`. With the grant but
without the bridge, mutations return `failed` with a backend diagnostic.
Lobby and replication queries return their disconnected or empty values in
either case. Network event subscriptions and delivery also require `events`.

- Inspect peers and deterministic SHA-256 package digests via
  `get-lobby-status()`.
- **Experimental local poses** (`net.sync`): `coop_net.get_peer_poses()` returns
  a dense array of `{peer_id, is_host, feet={x,y,z}, yaw_rad, actor_ref?}`.
  Rust calls `v03::coop_net::get_peer_poses()`. This read-only snapshot uses
  interpolated feet in game units and heading in radians. Join with the lobby
  by peer ID for names. IDs are scoped to the session. The list excludes self,
  loading or lost peers and other places. It is empty offline.
  If no mod is reading poses yet, the first call returns an empty list.
  Once that callback succeeds, collection starts on the next connected
  update. Other mods can read the latest shared snapshot immediately.
  Collection stops when the last reader unloads.
  On the host, use the matching guest's `actor_ref` for its local stand-in.
  If the stand-in is missing, the pose still has feet and heading. Skip actor
  operations when `actor_ref` is nil. Guests see nil for every remote player,
  including the host (peer 0). Use `0x14` for the local player on either side.
  Never send a local FormID as a peer ID.
  This hook adds no network messages. Luau returns `nil, HostError` when the
  grant is missing (`denied`) or the bridge is unavailable (`failed`).
- Send bounded binary payloads via `send-to-peer`, `send-to-host`, and
  `broadcast` (`<= 8192` B reliable, `<= 1200` B unreliable, per-mod rate limit
  `<= 64` msgs/s and `<= 65_536` B/s).
- Mutate host-authoritative replicated KV tables (`set-replicated-state`,
  `delete-replicated-state`, `get-replicated-state`, `list-replicated-keys`) and
  replicated entities (`register-replicated-entity`, `update-replicated-entity`,
  `remove-replicated-entity`, `get-replicated-entity`,
  `list-replicated-entities`). Non-host mutation attempts return `denied`.
- Subscribe via `events-v03` to `net-message`, `replicated-state-changed`,
  `replicated-entity-updated`, `peer-joined`, and `peer-left`.

### 2. World builder (`world-builder`, `world.build`)
- **Zero-ESP interior cells:** `define-interior-cell` (`<= 16`/mod) creates a
  synthetic interior cell with lighting, fog, optional `.glb`/`.gltf` shell,
  optional `.wav`/`.ogg` ambient audio, and safe exterior return on mod retire.
- **Door portals:** `register-door-portal` (`<= 64`/mod) adds interactive
  `[E]` portals emitting `events-v03::portal-traversed`; `teleport-to-interior`
  and `exit-interior` support scripted transitions.
- **Shell and door scale [design]:** Export `define_interior_cell`'s
  `shell_asset` and `register_door_portal`'s `visual_asset` at **70 game units
  per metre**. The shell uses `Transform::IDENTITY`. The portal applies only
  translation to `src_pos`. Both keep unit scale. For metre-sized source
  geometry, apply the factor of 70 in Blender before exporting. Only a
  separate `vfx.spawn_mesh_instance` can supply `transform.scale = 70.0`
  instead. See [Blender scale settings](blender-glb-workflow.md#scale--axis-conventions).
- **Runtime navmesh baking:** `bake-navmesh-region` / `clear-navmesh-region`
  (`<= 16`/mod, `<= 4096` tris/region) combines explicit `navmesh-quad`
  surfaces with walkable `.glb` triangles.
- **Layered terrain sculpting:** `set-terrain-sculpt-layer` /
  `clear-terrain-sculpt-layer` (`<= 32` layers/mod; `raise`, `lower`,
  `flatten`, `smooth`) folds deterministically and auto-reverts on clear or
  mod retire.

### 3. Render FX

[design, #7469] Post-process shaders require API 0.3.1 and independent
consent for `render.shader`. Older manifests reject that permission. The WIT ABI
remains 0.3.0. The engine audits both depth variants and compiles WGSL
emitted from validated Naga IR. See [Depth Visor](../../examples/codemods/depth-visor/)
and the [Render FX design](../design/code-mods-0.3.md) for the budgets and
[owner decision](https://github.com/LootJunkieAzza/NVForever/pull/7284#issuecomment-7629697594).

- **Secondary RTT cameras (`render.rtt`):** `create-render-camera` (`64..=512` px, `1..=60` Hz,
  `<= 4`/mod, `<= 6` global), `update-render-camera`,
  `bind-render-camera-to-hud`, `bind-render-camera-to-mesh`, and
  `destroy-render-camera`.
- **Experimental orthographic cameras** (`render.rtt`): call
  `render_fx.set_render_camera_orthographic(camera, {width=1600, height=1600, near=0, far=250})`
  on a camera you own. The Rust equivalent takes an optional
  `v03::OrthographicLens`. Dimensions are full game-space lengths, independent of
  pixel resolution. Near and far are distances forward from the camera. Width,
  height and far are finite in [1, 1000000]. Near is finite in [0, far - 1].
  Pass nil (Rust None) to resume perspective at the most recent FOV.
  Transform updates preserve the chosen lens. Orthographic views keep their
  own depth interval and disable distance fog across the entire view. A negative HUD
  z_order at bind time on an orthographic camera places it behind ordinary
  Code Mod overlays. Existing perspective bindings retain their stacking order.
  For a camera post shader (`render.shader`, API 0.3.1), `mod_view_ray(uv)`
  points forward at every pixel. When depth is available (`mod_camera.up.w`
  is 1), `mod_depth(uv)` returns linear reverse depth from 1 at the near plane
  to 0 at the far plane, without the perspective sky cutoff.
  See [Survey View](../../examples/codemods/survey-view/) for both calls.
- **Layered PBR material overrides (`render.material`):** `set-material-override-layer` /
  `clear-material-override-layer` (`<= 32` layers/mod) targeting `world-ref`,
  `mesh-handle`, `form`, or `global-wetness`, always folding from the unpatched
  baseline snapshot.

### 4. Mod-to-mod interop (`mod-interop`, `interop.export` & `interop.call`)
- Export functions with `export-function(fn-name, schema-hint)` (`<= 32`/mod)
  and remove with `unexport-function`.
- Discover mods and exports via `list-loaded-mods()` and `list-mod-exports(...)`.
- Invoke cross-language synchronous RPC (`Rust <-> Luau`) with
  `call-mod(target-mod-id, fn-name, payload)` (`<= 8192` B, max depth `8`,
  self/mutual cycles rejected, fuel carved from caller to callee).
- Publish/subscribe on topics with `publish-topic`, `subscribe-topic`, and
  `unsubscribe-topic`, delivered as `events-v03::interop-topic`.

### 5. Skinned glTF rigs, procedural IK & active ragdolls (`anim-ik`, `anim.rig`)
- Spawn and animate skinned `.glb`/`.gltf` rigs via `spawn-skinned-rig`
  (`<= 16`/mod, `<= 64` global), `set-rig-transform`, `play-rig-clip` (up to 4
  simultaneous blend layers), `stop-rig-clip`, `set-rig-joint-override`,
  `clear-rig-joint-override`, and `destroy-skinned-rig`.
- Drive analytical 2-bone or iterative FABRIK IK via `set-ik-target`,
  `clear-ik-target`, and `clear-all-ik-targets` on either an `actor(u32)` or a
  `rig(owned-handle)`.
- Blend physics spring-damper deflections via `set-active-ragdoll`,
  `impulse-active-ragdoll`, and `clear-active-ragdoll` across `upper-body`,
  `head`, `left-arm`, `right-arm`, `torso`, or `full-body`.

### 6. Interactive UI menus (`ui-menus`, `ui.menus`)
- Build retained Bevy UI panels with `create-panel` (`<= 8`/mod, `<= 16` global),
  `set-panel-visible`, `upsert-widget` (`<= 128` widgets/panel), `remove-widget`,
  `set-widget-value`, and `destroy-panel`.
- Widget kinds: `label`, `tabs`, `button`, `slider`, `toggle`, `text-input`,
  `scroll-list`, `inventory-grid` (drag-and-drop & gamepad move), and
  `preview-3d` (`<= 2`/panel, `<= 4` global). By default the preview shows
  an isolated `.glb` or `.gltf` model on a turntable.
- Start the title with `layout:carousel|` or `layout:split_work|` and then
  the caption. Both use a column and hide the main HUD and reticle while
  visible and modal. Up/Down moves focus, including out of a text field.
  In a carousel, Left/Right (or A/D outside text entry) selects a list
  item or uses the corresponding `nav_prev`/`nav_next` button if present.
  Sliders and grids keep their arrows. Split work puts previews on the
  right. Up/Down browses a focused list and leaves it at either end.
- Append up to 512 bytes after `?` in the asset path, for example
  `assets/car.glb?focus_node=hood&distance=1.5&fov_deg=40`.
  `distance` (0.05–50 m) overrides orbit zoom. `fov_deg` sets the vertical
  angle (10–120°, default 38°). Use `first_person=1&eye_node=seat` for
  a fixed eye. Node names accept 1–64 ASCII letters, digits, dots, dashes
  or underscores. A missing focus falls back to the bounds centre and a
  missing eye to orbit. `focus_offset` and `eye_offset` add local `x,y,z`
  metres to the respective named point (each component within ±100).
- On a modal panel, add `vehicle=` and the decimal token of your own
  spawned vehicle (`mod_scope.token(handle)` in Luau). Upsert requires
  `input.bind` and `vehicles.control` in addition to `ui.menus`.
  While playing, the first visible shot with a vehicle root and transform
  uses the game camera, hides the player body and holds movement. Releasing
  that vehicle lets the next available shot take over. While the player is
  dead or knocked down the shot is dropped. The base path must
  still be valid. A non-modal panel loads that path as an isolated model
  without looking up the vehicle. Hosts predating framing reject queries.
  Retry with a plain path there.
- [design] A live shot is centred in the space the menu leaves for it: right
  of the list in split work, else the preview's own box. Without `distance`
  and `focus_node` the camera stands just far enough for the whole vehicle
  to fit that space in width and height, with a tenth to spare, on any
  window shape. `zoom` divides that distance, so a zoom above 1 may cut the
  vehicle off. With `distance`, fitting is up to the mod. The horizon stays
  level, so a view from over about 60° above or below can leave a narrow
  column at the side of the screen.
- [design] For isolated `preview-3d` models, use 1 model unit per metre
  without `vehicle=` and 70 model units per metre with `vehicle=`. Supply
  `distance`, `focus_offset` and `eye_offset` in metres in both cases.
  The host converts these values before scaling the model to fit the preview.
- Modal panels automatically unlock the cursor and isolate gameplay movement,
  look, and controls until closed; interactions emit `events-v03::ui-menu`.

### 7. Live mod DevTools & hot-reload (`dev-tools`)
- Start NVForever with `--codemod-dev` (or `NVF_CODEMOD_DEV=1`) to enable the
  zero-dependency recursive file watcher (`40 ms` poll, `50 ms` debounce,
  `max_depth = 4`, `max_entries = 256`), storage-preserving `<100 ms`
  topological hot-reload, and the sandboxed Luau REPL.
- With developer mode enabled, use `--codemod-dev-open`
  (`NVF_CODEMOD_DEV_OPEN=1`) and `NVF_CODEMOD_DEV_GIZMOS=all` for automated captures.
- Press **`F8`** in-game to toggle the 5-tab `Code Mod DevTools` panel
  (`Profiler`, `Registries`, `REPL`, `Gizmos`, `Logs`). Any control
  bound to `F8` in Controls takes precedence.
- Pressing `Escape` closes DevTools before opening the Pause menu.
- **Changes made outside the game** (a mod switched on or off, updated or newly
  installed in the home's `codemods/` folder): press **Refresh code mods** in the
  panel, or your refresh key (none until you set one; not `F8`, and ignored
  while you type in the console or a text field). A refresh restarts all code
  mods: saved storage is kept, but what they made while running (quests,
  markers, orders) goes. It never asks for permissions again.
- The launcher's Code Mods page has "Developer mode" (Play then passes
  `--codemod-dev`) and "Developer options…" (the refresh key, "Reload when files
  change"). Starting with `--codemod-dev` by hand skips the launcher's pop-up.

### 8. Off-screen world simulation & spatial reverb (`world-sim`, `world.sim`)
- Step off-screen A-Life agents along waypoint routes with `register-sim-agent`
  (`<= 64`/mod, `<= 256` global), `update-sim-agent`, `get-sim-agent`,
  `list-sim-agents`, and `unregister-sim-agent`.
- Streaming hysteresis (`stream-out-radius >= stream-in-radius + 128.0`) emits
  `sim-agent-materialized`, `sim-agent-dematerialized`, and `sim-agent-tick`
  via `events-v03`.
- Layer box or sphere I3DL2 acoustic reverb and occlusion zones with
  `set-reverb-zone` (`<= 32`/mod, `<= 64` global; 13 presets),
  `clear-reverb-zone`, `clear-all-reverb-zones`, and `get-active-reverb-zone`.

### 9. Controller input (`pad-input`, `input.bind`)
- `pad-active()`: whether the controller is the device in use this frame.
- `pad-axis(axis)`: `left-x`, `left-y`, `right-x`, `right-y` (-1..1, y up, the
  game's dead zones), `left-trigger`, `right-trigger` (0..1). Like
  `input-camera.axis`, they are read only while the controller is in use.
- `stick-samples(stick)`: every raw reading of that stick since the last frame,
  oldest first, with no dead zone and y up; at most 32 (the newest kept), and
  empty when the stick did not move. The pad is read every 8 ms on Windows, so
  a flick that goes out and springs back between two frames still shows; a
  trick or gesture reader should look at these, not only at the frame's axis.
  One reading is kept per axis change: a poll that moved both axes gives two.
- All zero / empty while mod input is not allowed (a menu, an unfocused
  window) or the keyboard is in use [design, #8003].
- `input-camera.register-action` bind names for the controller (0.2 and 0.3, no
  WIT change): `PadA`/`PadB`/`PadX`/`PadY`, the bumpers `PadLB`/`PadRB` (also
  `PadL1`/`PadR1`), the triggers `PadLT`/`PadRT` (`PadL2`/`PadR2`), the D-pad
  `PadDpadUp`/`Down`/`Left`/`Right`, the stick clicks `PadL3`/`PadR3`
  (`PadLeftThumb`/`PadRightThumb`), `PadStart` and `PadBack` (`PadSelect`).
  Case, `-`, `_` and spaces are ignored. `PadLeftTrigger`/`PadRightTrigger` keep
  their old meaning: the bumpers.

- With `input.bind`, use `control:Activate` or `control:TogglePOV` to follow the
  player's key and mouse button, including later remaps. Names match
  `consume-control`. An unbound control stays up. A player's override for the
  mod action takes priority. Register a plain key first for older hosts that
  ignore the control name, and give a controller button its own action.

  ```luau
  input.register_action("use", "KeyE")
  input.register_action("use", "control:Activate")
  input.register_action("use_pad", "PadA")
  ```

### 10. The player's heading (`player-facing`, `physics.write`)
For a mod that moves the player itself (a board, a rail, a scripted dash) with
`physics-movement.set-velocity`: the look input turns the player otherwise.
- `hold-facing(yaw-rad)`: for the next frame the player faces `yaw-rad` (compass
  radians: 0 north, pi/2 east), set after the look input and before physics; the
  camera behind the player follows. Call it every frame to hold the heading; when
  the calls stop, the look input turns the player again. Non-finite values are
  refused.
- `release-facing()`: let go at once of this mod's own hold (another mod's stays).
- `put-weapon-away()`: holster the player's weapon as the Holster Weapon key does
  (the holster clip plays); nothing when it is away. To keep it away, consume
  `Attack` and `ReadyItem` each frame (`input-camera.consume-control`).

### 11. Gameplay to the visual tick (`visual-share`, `visual.bones`)
A mod's gameplay and visual instances share no memory: `init` runs on each, and the
visual tick may call no gameplay API. This hands the visual tick what gameplay
decided this frame (a pose's inputs, say), as bytes the mod encodes itself.
- `publish(data)`: gameplay tier only; at most 4096 bytes, replacing the last
  (empty is allowed). Refused on the visual tier and in hooks.
- `latest()`: either tier; the bytes gameplay last published, none before the first
  (and none again after a reload). The gameplay tick runs before the frame's visual
  tick, so the visual tick reads this frame's bytes.
- `init` runs on both instances: call gameplay APIs there only when they succeed
  (the visual instance's calls return `wrong-stage`).

## Equipping a spawned actor

[design] With `content.define` and `game.write`, you can dress an actor in the
callback that spawns it. A host transaction rollback discards the queued requests.
The Luau host logs errors in `on_event` and `on_event_v02` and returns normally,
so earlier requests can still commit. To cancel the spawn if an equipment call
raises an error, release its handle before propagating the error. Here `npcBase`
carries both items.

```luau
local actor = assert(content.spawn_world_ref({
    base = npcBase, position = { x = 0, y = 0, z = 0 },
    rotation = { x = 0, y = 0, z = 0 }, scale = 1,
}))
local ok, reason = pcall(function()
    actors.unequip(actor.ref_id, oldHat, true)
    actors.equip(actor.ref_id, newHat, true)
end)
if not ok then
    assert(mod_scope.release_handle(actor.handle))
    error(tostring(reason))
end
```

[design] You can queue up to 64 changes per pending spawn. The next call
raises a Luau error, as does a call when the callback's 4,096-action queue
is full. Releasing the spawn before placement drops its queue. If placement
fails, the engine discards the queue silently. After placement it runs the
equipment commands in order and warns only on errors they return. For example,
trying to equip an item the actor lacks can do nothing without a warning.

[design] Before placement, `actors.equipped` returns an empty list. In API 0.3.1
and later, `actors.get_equipped_weapon` reports `NotFound`. With `game.read`, you
can check both in the same callback as the example above.

```luau
local worn = actors.equipped(actor.ref_id) -- empty list
local weapon, err = actors.get_equipped_weapon(actor.ref_id) -- nil, err.code == "not-found"
```

[design] After placement the same ID addresses the live actor, as it does for
`refs.position` and `inventory.count`. Only the spawning mod can use its alias
for equipment. Ordinary actor IDs still take effect immediately.

## Dialogue actions and exits

> **Warning [design]:** In `dialogue-audio`, `choice.goodbye = true` closes
> the conversation immediately and skips `on_dialogue_choice`. Reserve it
> for exits that have no side effects.

For an action such as accepting a quest, set `goodbye = false` on the choice.
Perform the action in `on_dialogue_choice` and return `{ close = true }`.
If the response includes a timed line, the dialogue closes after the line.
See [the choice handler](../../engine/nvf-codemods/src/codemod_p2c.rs#L2312-L2364).

## Holding the activation prompt and pause key

[design] Give the Luau mod `input.bind` and `events` in both `permissions` and
`script-permissions`. Register the action and subscribe once in `on_init`.
`"Esc"` also works. In gameplay, `Escape` follows the pause key, including
controller Start. A separate `PadStart` action can see the same press.
Here `menu_open` is the mod's own flag, set when it opens its menu.

```luau
function on_init()
    input.register_action("dismiss", "Escape")
    events.subscribe("tick")
end

function on_event(kind, data)
    if kind ~= "tick" then return end
    if menu_open and input.just_pressed("dismiss") then menu_open = false end
    if menu_open then
        input.consume_control("prompt")
        input.consume_control("pause")
    end
end
```

`prompt` hides the game's activation prompt for this draw. Activate still works.
It also hides a replacement prompt that another mod requests with API 0.4.
`pause` applies to the next frame's pause key in gameplay, so closing the mod's
menu does not also pause. Renew each request only while needed. The third pause
press gets through if each gap is at most three real seconds. Leaving gameplay
or unloading the owner releases these requests.

`prompt` and `pause` belong to `input.consume_control`. API 0.3.1 also offers
`input.set_control_blocked` for persistent blocks on INI controls. Blocking
`"Menu Mode"` affects the Pip-Boy and leaves the pause key alone.

## Gameplay functions through `script.call`

These calls use `game.write` even for reads. Pass `nil` or the player
reference (`0x14`) for local queries. A co-op guest reads their own player.
Use `pcall` on older hosts, before a game is attached or when a call might
be refused. Flags return the number 1 or 0, both truthy in Luau.

The host provides `IsToldToWait` and `GetCoopLeader` as fallbacks. If a mod
registers either name, calls to that name use the mod's function.

| Example | Result |
| --- | --- |
| `script.call("GetDebugModeState", nil, {0})` | Local god mode. Only mode 0 is accepted. |
| `script.call("GetIsRagdolled", actor, {})` | 1 during a knockdown or knockout, through the end of get-up, and for a dead actor. |
| `script.call("IsToldToWait", actor, {})` | On the host, 1 if the actor has been told to stay behind. Guests get an error. |
| `script.call("GetCoopLeader", actor, {})` | On the host, the numeric reference of the guest leading this companion. Returns 0 for no current guest leader, including after disconnect. Guests get an error. |
| `script.call("GetControl", nil, {5, 0})` | Activate's key code. Use 1 for the mouse button, or omit the second argument for the key. An unbound input returns −1. |
| `script.call("GetKeyName", nil, {code})` | The game's label for a key or mouse code. Skip this call when the binding is −1. |
| `script.call("IsControlPressed", nil, {9})` | 1 while Run is held on the selected device. Returns 0 in menus, while typing, without focus or when disabled. A mod consuming a control can still read it. |
| `script.call("GetAttackDamage", nil, {{form = weapon}})` | Base damage for the whole shot, shared across pellets, before skill, condition, ammo or perks. |
| `script.call("GetWeaponNumProjectiles", nil, {{form = weapon}})` | Base projectile count. Ammo and weapon mods can change the number fired. |
| `script.call("GetIsActivationPromptShown", nil, {})` | 1 outside menus when the target qualifies for a prompt, including mod interactables and portals. Quick Loot can replace the prompt and HUD settings can hide it while this still returns 1. Game scripts use the native target. |
| `script.call("IsAiming", nil, {})` | Reads the shared aim/block flag. Held or toggled gun aim returns 1. Holding Block with fists or a melee weapon ready also returns 1, even with no sights up. |
| `script.call("StopIdle", actor, {})` | Cancels this actor's pending special idles, including earlier script and activation picks. The animation driver stops the current idle on its next pass and can start a later request in that same pass. On a guest this affects only the local copy. |

Control numbers run from 0 to 27. Movement uses 0–3, attack 4, activate 5,
aim 6, ready item 7, crouch 8, run 9 and jump 12. Check the binding before
showing a hint, for example when Activate has only a mouse button.

```luau
local code = script.call("GetControl", nil, {5})
if code == -1 then code = script.call("GetControl", nil, {5, 1}) end
local label = if code == -1 then nil else script.call("GetKeyName", nil, {code})
```

## Quest notices

With `content.define`, the first active objective of a new quest shows its
title and objective in the usual quest area. For a registered quest, use
the same objective ID when the player completes it.

```luau
quests_world.set_quest_objective("repair", 10, "Find a bolt", target, "active")
-- When the player finds it
quests_world.set_quest_objective("repair", 10, "Find a bolt", target, "completed")
```

The target still guides the player through the normal quest markers. Updating
only the text, target or journal stage is silent. Add the next objective in
the same frame to keep the quest open. When all objectives have ended, the
quest fails if all failed and completes otherwise. Loading a save does not
repeat notices. The game's quest message setting applies.

## Live session & input ergonomics

- **In-game live enable/disable (`sync_live_session`):** toggling a code mod on
  or off in Settings while a game is running immediately tears down the prior
  session (releasing cameras, layers, HUD panels, audio, and handles while
  preserving saved storage) and starts the updated session without requiring a
  save reload [design, #6714].
- **Vehicle & override-camera movement axes (`snapshot_dynamic_input`):**
  dynamic-input `move-x` and `move-y` axes read raw `ControlInput` keyboard and
  left-stick movement directly, so seated vehicle and override-camera mods
  continue receiving player movement input even while on-foot `MoveIntent` is
  zeroed [design, #6715].

## Clean-room & packaging rules

- Ship only original code and original/appropriately licensed assets
  (such as `.glb` models created from scratch — see
  [Blender `.glb` workflow](blender-glb-workflow.md)).
- Never redistribute vanilla game archives, plugins, meshes, textures, or audio
  (`.esm`, `.esp`, `.bsa`, `.nif`, `.dds`, `.wav`, `.ogg` extracted from a game
  install).

## API 0.3.1 scene extensions

[design] Select `api = "0.3.1"`. The [WIT contract](../../schemas/codemod/wit-v031/world.wit) and Rust SDK `v031` module expose the same operations. In Luau:

- With `assets.preload`, call `assets.preload` before travel. Poll `assets.get_status`, cancel obsolete requests with `assets.cancel` and drop finished tickets with `assets.release`. Inspect limits with `assets.budget_snapshot()`. Choose Legacy glTF import under Code Mods for base-colour-only models without mipmaps.
- With `world.build`, use `world_builder.set_cell_environment` and `world_builder.request_travel`. Wait for `travel_status` to report arrival before starting a scene. Use `cancel_travel` or `release_travel` on the same table.
- With `input.bind`, `camera.set_layer_with_body` can hide the player body or both body and arms. With `events`, subscribe through `events_v031.subscribe_v031` and receive `on_event_v031(kind, data)`.

### Audio Control, Live Acoustics & Raycast-Batch (`api = "0.3.1"`)

- **Extended `audio-3d` (`audio-3d-ext`, `audio.play`):** `is-playing`, `stop-sound-fade` (`0..=5000 ms`), read-only `{ vfs-path }`, and optional `category` / `initial-decision` (`32` new sounds/mod/frame, `128` active cap).
- **Extended `world-sim` (`world-sim-ext`, `world.sim`):** custom 12-field clamped I3DL2 `reverb-preset-params` on zones and `set-listener-override(preset?, fade-ms)` / `preset-at(pos)`. The override ramps the wet scale used by new sounds from `0.0` to `1.0` on activation or preset change, or from the current scale to `0.0` before restoring the prior reverb on clear. The fade runs over `fade-ms` (`0..=5000`). Sounds already playing retain the preset and wet send chosen at start. For sounds that started with a wet decoder, `audio-live.set-send` adjusts the existing send. Sounds started dry remain dry.
- **Batched Raycasts (`spatial-query-ext`, `game.read`):** `raycast-batch(rays, "sound" | "sight" | "static-only")` (up to `64` rays/call; `"sound"` reuses `occlusion::sound_filter()`).
- **Game controls (`game-controls`, `input.bind`):** `state(name)` reads a game control by its INI name (`"Activate"`, `"Use"`, `"Ready Item"`, case ignored) through the player's own keyboard, mouse and pad bindings: `pressed`, `just-pressed` and `just-released` this frame, all false outside play. An unknown name is `invalid-argument` (#8650). Luau: `input.control_state(name)`. `set-blocked(name, blocked)` (gameplay tier) holds a control shut until the mod lets it go or ends: it never reads as pressed for the game, and `state` reads it unpressed too. Blocking `"Menu Mode"` also shuts the Pip-Boy's glance, gesture and touch ways in, as a script's Pip-Boy lock does (#8669). Luau: `input.set_control_blocked("Menu Mode", true)`.
- **Player melee strike (`player-melee`, `combat.write`):** `strike({damage, reach?})` makes the player strike once with no weapon, at the next combat step, through the engine's own swing (the fan of rays from the eye along the view and the reach across the ground). Every actor struck takes `damage` (0 to 10000) as a melee blow from the player, sends a `hit` event and shows the Fists' impact. `reach` (1 to 1000 units from the body) defaults to the Fists' reach. `delay` (0 to 2 s) holds the blow back, so it lands at the peak of a `viewmodel` motion (#8654). At most 4 strikes per mod per step (#8651), and at most 16 of a mod's waiting on their `delay`. Luau: `combat.melee_strike{damage = 40, delay = 0.15}`.
- **First-person motions (`viewmodel`, `anim.play`):** `play-motion({keys, settle})` moves the first-person weapon and arms together through 1 to 16 keys (`time` in seconds, increasing, at most 5; `offset` in game units in the view's frame, x right, y ahead, z up, at most 64 long; `turn` in degrees, x muzzle up, y roll with the right side down, z to the left, each within ±90). The motion starts at rest, eases (smoothstep) from key to key and is back at rest `settle` seconds (0 to 2) after the last key. It is added after the arms' own sway, lowering and sprint poses. Up to 4 of a mod's motions play at once and add up. `stop-motions()` eases them back to rest; they end when the mod stops. First person only (#8654). Luau: `viewmodel.play_motion{keys = {...}, settle = 0.25}`.
- **Attackers that spread (`ai-pursuit`, `ai.control`):** `set-approach(actor, ring)` changes how an actor under a code mod attack order (`ai-patrols.order-attack`) closes in. With `ring` above 0, while farther than twice `ring` from its target, it heads for its own place on a ring of that radius round the target. The places are spaced evenly among all the actors closing on the same target this way, in the order of their bearings, so a group that came in one way fans out and closes from all sides. Nearer, it goes straight in. A ring place off the navmesh: straight in. `ring` 0 clears it; at most 1000 units; it goes with the actor's orders and with your mod (#8668). Luau: `ai.set_approach(actor, 110)`.
- **Walls only the player is stopped by (`player-barrier`, `world.build`):** `set-wall(key, a, b, bottom, top)` makes an upright wall from `a` to `b` (their x and y, at most 2000 units apart) between two heights. It stops the player's movement only, through the clip that keeps the player out of actors; no collider is made, so actors, projectiles and rays pass. A wall stands in the interior cell or the worldspace the player is in when it is set, and nowhere else: set it after the player has arrived. The mod names walls by its own keys (1 to 64 characters), and setting a key again moves its wall. `remove-wall(key)` takes one away. At most 256 per mod; they go when the mod ends (#8670). Luau: `player_barrier.set_wall("window-1", a, b, -64, 360)`.
- **Weapon swaps (`player-weapons`, `game.write`):** `swap-to(item)` has the player put the weapon in hand away and bring `item` out, through the hotkeys' own swap. The new weapon waits for the holster, then comes out drawn if the old one was out. Hotkey slots are not changed. Of several in one frame your last counts. An item the player does not carry is refused there, with the hotkeys' refusal sound (#8671). A swap asked for while the player drinks at a water source is dropped, as a hotkey is. Luau: `player_weapons.swap_to(weapon)`.
- **Live Audio Control (`audio-live`, `audio.control`):** declarative native category rules (`set-category-rule`, `clear-category-rule` -> `bool`), batched `register-sound-hook` + `on-sounds-start`, per-sound eased modulation (`set-muffle`, `set-send`, `set-gain`, `set-lowpass`, `clear`), and `on-audio-tick` / `on-sounds-stop` inside a `2 ms` per-mod cooperative epoch budget in `AudioDecideSet`.
- **Reference Showcase:** [`examples/codemods/dynamic-acoustics-helmet/`](../../examples/codemods/dynamic-acoustics-helmet/).

### Interactions, rig motion and facial animation

[design] For API 0.3.1 the following calls run on the gameplay tier.

- **Activate** (`world.build`): `world_builder.register_interactable(spec)` takes a unique
  key, action, label, exterior world ID or interior ID (set world to 0 indoors),
  position and pick radius (0.1–96 game units). With an owned rig and `anim.rig`,
  position is a world-axis offset from the moving root. Native targets and doors
  take priority. Subscribe to `interactable-activated` with `events` to receive handle,
  key, player and position. Remove with `unregister_interactable(handle)`. Up to
  128 registrations per owner.
  [design] For a zero-ESP interior, use `world = 0, interior = 0` and the key
  `"@cell/bunker/switch"` for a prompt named `switch` in your cell with
  `cell_key = "bunker"`. The last slash separates the prompt name. The full
  key is returned in the event. The engine matches only the registering owner's
  live cell, even when you register before the cell definition is committed.
  Ordinary interior FormIDs and exterior registrations are unchanged.
- **Motion** (`anim.rig`): `anim_ik.move_rig_to(rig, destination, speed, ground)`
  takes game units per second; pass false for direct motion or true for ground
  checks (18 up, 32 down). `motion_status(ticket)` returns moving, arrived,
  blocked, no-support or cancelled. Use `cancel_motion(ticket)` to stop. Replacing
  a motion or setting a transform cancels the previous ticket. The oldest finished
  ticket expires at the 128-ticket owner limit. Tickets are not save identifiers.
- **Expressions** (`anim.rig`): after the rig loads, use
  `anim_ik.set_rig_morph(rig, target, weight)` with 0–1 weights. Name targets by
  mesh/target, unique short name, or zero-based indices for unnamed parts.
  `clear_rig_morph(rig, target)` restores the underlying voice, clip or default.
  Up to 64 targets per primitive; STEP and LINEAR clip weights are supported.
- **Voice** (`anim.rig` and `audio.play`): `audio.play_voice_with_lip(rig, spec)`
  returns an ordinary sound handle. Set audio to a package WAV/OGG, lip to a
  package LIP and channels to a map of channel names to targets. Set jaw to a
  target for an amplitude-only fallback without a LIP. Optional fade_ms blends
  facial weights at the ends (0–5000 ms). Explicit weights take priority.

### Loaded references and actor bones

With `game.read` (0.2+), call
`local rows, err = world.find_refs{base_ids = {base}, center = point, radius = 512, max = 16}`.
Supply 1–64 nonzero base IDs. The live search scans up to 65,536 entries before
filtering, first NPCs by reference ID and then loaded cells in cell order.
Repeated entries count toward the limit. Results skip disabled and runtime-created
references and list each match once, with `ref`, `base` and `pos` ordered by
distance then reference ID. Radius is 0–100,000 game units.
The default limit is 64 rows, with 1–256 allowed. No matches gives an empty list.
Use the gameplay tick for a live search. A callback without the world or physics
returns `not-loaded`. Audio, motion and visual callbacks return `wrong-stage`.

With `anim.rig` (0.3+), use `local pose, err = anim_ik.actor_bone(actor, "Hand")`
each gameplay frame. The first request schedules a sample after transforms propagate.
A missing body or bone gives nil. If present, `pose.pos` and `pose.rot` give the
bone's position and orientation in game space. Requests expire each frame.
Each mod can request 16 distinct samples per frame, up to 128 across mods.
An uncaught event error logs a warning and discards that callback's pending
samples. Later callbacks can request them again.

## Pre-damage positions

The inherited API 0.2 combat callback requires `combat.write`. During the callback,
`blast_center` is the detonation point when known. `source_pos` and `victim_pos`
are optional world positions of the attacker and target. Each can be absent.
The existing `hit_pos` field keeps its meaning. For one notification per blast,
including misses, use the [explosion event](explosion-event.md).

```luau
combat.on_pre_damage(function(hit)
    if hit.blast_center and hit.victim_pos then
        log.info("Height above blast " .. (hit.victim_pos.z - hit.blast_center.z))
    end
    return nil
end)
```

Compiled mods call `combat_pipeline::get_damage_origins()` inside
`on_pre_damage`. It returns `None` outside the callback. The original event
record and damage decision are unchanged.
