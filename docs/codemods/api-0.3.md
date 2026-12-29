# Code Mods API 0.3 authoring guide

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
| `pad-input` | `input.pad_active`, `input.pad_axis` | `v03::pad_input` |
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
  `preview-3d` (isolated `.glb`/`.gltf` turntable viewport, `<= 2`/panel,
  `<= 4` global).
- Modal panels automatically unlock the cursor and isolate gameplay movement,
  look, and controls until closed; interactions emit `events-v03::ui-menu`.
  Actions made with `register-action` are up too while any mod's modal panel is
  open, and a button held as it closes counts from its next press: a key that
  opened a panel does not close it, Escape, the controller's B and the panel's
  own buttons do.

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
- `pad-active()`, in Luau `input.pad_active()`: whether the controller is the
  device in use this frame. A mod's own camera needs it: `input-camera.axis`'s
  `look-x`/`look-y` are the right stick (-1..1, up positive) on a controller and
  the mouse's motion (down positive) otherwise.
- `pad-axis(axis)` (Luau `input.pad_axis(axis)`): `left-x`, `left-y`, `right-x`, `right-y` (-1..1, y up, the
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

## Dialogue actions and exits

> **Warning [design]:** In `dialogue-audio`, `choice.goodbye = true` closes
> the conversation immediately and skips `on_dialogue_choice`. Reserve it
> for exits that have no side effects.

For an action such as accepting a quest, set `goodbye = false` on the choice.
Perform the action in `on_dialogue_choice` and return `{ close = true }`.
If the response includes a timed line, the dialogue closes after the line.
See [the choice handler](../../engine/nvf-play/src/codemod_p2c.rs#L2312-L2364).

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
- **Player view switch (`camera.set_pov` / `camera.get_pov`, Luau 0.3 and 0.3.1):**
  `camera.set_pov("first")` or `camera.set_pov("third")` asks the engine to switch the
  player's view at its next frame, the same request `ToggleFirstPerson` files; any other
  string raises a Luau error. It returns `true` when the request was filed and `false`
  when the host refused it (no game attached, or `script.functions` / `game.write` not
  granted), never an error. `camera.get_pov()` returns `"first"` or `"third"` (as the engine last
  showed it: a request filed this frame reads back from the next), or `nil` when unavailable. A mod that goes third
  person on mount reads `get_pov()` first and restores it on dismount.
- **Quicker next holster (`SetNextHolsterSpeed`, Luau, through `script.call`):**
  `script.call("SetNextHolsterSpeed", nil, { 2 })` plays the local player's next holster
  twice as fast, first and third person, and the weapon counts as holstered that much
  sooner. The speed is held to 0.25 to 4, applies to that one holster only, and is dropped
  if no holster starts within 1 second, so call it just before (or with) the call that puts
  the weapon away. It needs `script.functions` and `game.write`. It raises a Luau error
  when refused or on a build without it: wrap it in `pcall`. Other players see the holster
  at its usual speed [design].
- **Put the weapon away (`HolsterWeapon`, Luau, through `script.call`):**
  `script.call("HolsterWeapon", 0x14, {})` holsters the local player's weapon, on the host
  and on a co-op guest alike. It locks nothing: the player can draw again at once. It needs
  `script.functions` and `game.write`. `DisablePlayerControls` does nothing on a guest, so
  use this instead.
- **Take the weapon out (`SetWeaponOut`, Luau, through `script.call`):**
  `script.call("SetWeaponOut", 0x14, { 1 })` draws the local player's weapon at the next
  frame, on the host and on a co-op guest alike, as if they had pressed Ready Item.
  Anybody but the player is an error. Where the player could not draw, it does nothing and
  the ask is not kept for later: in a menu or a conversation, on furniture, in a vehicle,
  in V.A.T.S., restrained, unconscious or dead, or with the fighting controls off. (On a
  mount a mod attached the player to it draws.) Unlike a script's `SetWeaponOut 1`
  it holds nothing drawn, so the player and `HolsterWeapon` can put the weapon away for
  good; `{ 0 }` is `HolsterWeapon`. Read the outcome with `IsWeaponOut` once the draw has
  played. It needs `script.functions` and `game.write`, and raises a Luau error when refused
  or on a build without it: wrap it in `pcall`.
- **Is the player aiming (`IsAiming`, Luau, through `script.call`):**
  `script.call("IsAiming", nil, {})` returns 1 while this machine's own player aims with a
  gun out, whether aiming is set to hold or to toggle. It answers for the player only;
  another actor is an error. On a co-op guest it answers for the guest.
- **God mode (`GetDebugModeState`, Luau, through `script.call`)**
  `script.call("GetDebugModeState", 0x14, { 0 })` reads this machine's player, including
  on a co-op guest. It returns 1 for on and 0 for off. The reference may also be `nil`.
  Only one numeric argument, mode 0, is accepted. The usual `game.write` gate for
  `script.call` applies. Use `pcall` before a game is attached or on older builds.
  A refused call raises a Luau error. Retry after loading the game.
- **Which guest leads a companion (`GetCoopLeader`, Luau, through `script.call`):**
  `script.call("GetCoopLeader", actor, {})` returns the reference, as a number, of the stand-in
  of the co-op guest that the companion follows. It returns 0 for the host's own companion, for
  anybody who is no companion, and while the guest who leads it is not in the session. Only
  the host's game knows this: on a guest, without an actor or with arguments it is an error, as
  it is on a build without it. Wrap it in `pcall`.
- **Has a companion been told to wait (`IsToldToWait`, Luau, through `script.call`):**
  `script.call("IsToldToWait", actor, {})` returns 1 for an actor that stays behind when the
  player goes through a door, as the game itself decides it, else 0. Only the host's game knows
  this: on a guest, without an actor or with arguments it is an error. Wrap it in `pcall`.
- **Does the player hold Run, Crouch or another game control (`IsControlPressed`, Luau,
  through `script.call`):** `script.call("IsControlPressed", nil, { 9 })` returns 1 while this
  machine's own player holds the control, whatever key, mouse button or controller button
  they bound to it. The numbers are the game's own: 0 forward, 1 back, 2 left, 3 right,
  4 attack, 5 activate, 6 aim, 7 ready item, 8 crouch, 9 run, 12 jump; up to 27. It says what
  is held, not whether the player runs or sneaks, and also counts a control the mod keeps from
  the game with `consume-control`. It reads 0 in a menu, while the player types, where a script
  disabled the control, and where the player bound nothing: **Run has no controller button by
  default**. It takes one number and answers for the player only; anything else is an error. On
  a co-op guest it answers for the guest. A build without it raises a Luau error: wrap it in
  `pcall`.
- **An action on the player's own key (`"control:Activate"`):** `input.register_action` takes
  `control:` and the name of a game control (as `consume-control` names them) in place of a key.
  The action is then on whatever key and mouse button the player has that control on, also after
  they change it. A controller button is still bound by its own name (`PadA`). An older build
  knows no such bind and leaves the action as it was: register a plain key first.
- **What key a control is on (`GetControl`, `GetKeyName`, Luau, through `script.call`):** for a
  mod's own text. `script.call("GetControl", nil, { 5, 0 })` is the key's code, `{ 5, 1 }` the
  mouse button's, -1 for none; `script.call("GetKeyName", nil, { code })` is its name. The
  control numbers are those above. A build without them raises a Luau error: wrap it in `pcall`.
- **Is a use prompt on screen (`GetIsActivationPromptShown`, Luau, through `script.call`):**
  `script.call("GetIsActivationPromptShown", nil, {})` returns 1 while the thing under this
  machine's crosshair shows its prompt and no menu is open. A mod's own prompt counts, also
  the asking mod's: an interactable, a portal. The game's scripts asking the same are told
  of the game's own prompts only. On a co-op guest it answers for
  the guest.
- **Is somebody knocked down (`GetIsRagdolled`, Luau, through `script.call`):**
  `script.call("GetIsRagdolled", actor, {})` returns 1 from the moment `actor` (the player,
  `0x14`, too) is knocked down or out until the get-up is over, and for a dead body.
  `GetKnockedState` reads 0 for somebody `PushActorAway` threw, as in the original. A build
  without it raises a Luau error: wrap it in `pcall`.
- **What a weapon does (`GetAttackDamage`, `GetWeaponNumProjectiles`, Luau, through
  `script.call`):** `script.call("GetAttackDamage", nil, { { form = weapon } })` returns the
  damage in the weapon's record, without skill, condition, ammunition or perks, and 0 for a
  form that is no weapon. It is for the whole shot: its pellets share it, and each one that
  hits is a hit of its own. `GetWeaponNumProjectiles`, called the same way, returns the
  number of pellets in the record. Ammunition and weapon mods can change how many are really
  fired. Neither says what a hit did. A build without them raises a Luau error: wrap it in
  `pcall`.
- **End an idle (`StopIdle`, Luau, through `script.call`):**
  `script.call("StopIdle", actor, {})` ends the special idle `actor` plays (a cower, a
  package's or a script's) at the next frame. The game may start another right after: an
  NPC still fleeing cowers again. It needs `script.functions` and `game.write`. On a co-op
  guest it changes that player's own copy only.
- **Nobody can use or talk to it (`SetInteractionDisabled`, Luau, through `script.call`):**
  `script.call("SetInteractionDisabled", ref, { 1 })` takes the prompt and the name off one
  placed reference, and activating it by hand does nothing; `{ 0 }` gives both back. A
  script's `Activate` still works. `script.call("GetInteractionDisabled", ref, {})` returns 1
  while a script or any mod has it off. Each mod holds its own (at most 1024 references), so
  `{ 0 }` never undoes a script's or another mod's. It ends by itself when the mod is
  unloaded, reloaded or stopped by an error, and with a load; no save keeps it. It counts for
  the player on this machine only: in co-op, call it on each machine. It needs
  `script.functions` and `game.write`, and raises a Luau error when refused or on a build
  without it: wrap it in `pcall`.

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
- While the full Pip-Boy is up, from the start of the raise to the end of the lowering, camera pose and body-visibility layers rest if one of them says where the player's eye is (`override_pos` with `hide-head`, weight 0 is enough): they are kept, have no effect, and are back with the view, the Pip-Boy is viewed from that eye, movement locks stay, and `camera.get_pov` keeps answering the view the player had. Without such a layer nothing changes.

### Attached camera (`api = "0.3.1"`, `input.bind`)

[design] `camera.set_attached_layer(spec, attach, visibility?)` puts the camera on a vehicle, one of its parts, a skinned rig or its bone, an actor, or whatever the local player sits in (`anchor = { seated = true }`, which a co-op guest can use for a host's vehicle). The engine places it once per drawn frame from the pose the anchor is drawn with, so a script does not move it each tick and it cannot step against what it follows. The calls are part of the 0.3.1 `input-camera-ext` interface; there is no new WIT version.

- `offset` and `look_at` are `{x = right, y = forward, z = up}` in the anchor's space, in game units; `yaw_deg` and `pitch_deg` turn the view from the anchor's forward.
- `look = "fixed"` (default), `"free"` (the player looks around within `yaw_limit_deg`, `pitch_up_deg`, `pitch_down_deg`; `recenter_after` seconds without input swings back at `recenter_rate`), or `"player"` (the player's own aim, with its crosshair). `camera.attached_look()` returns free look's yaw and pitch.
- `smoothing` and `height_smoothing` are seconds of trail, `height_lag_max` limits the height trail, `tilt` is how much of the anchor's pitch and roll the camera takes (`0..1`), `collide` pulls it in at walls (on by default).
- It is one more camera layer: `priority` orders it against the others, a layer above it that sets `override_pos` takes the camera, `camera.clear_layer(spec.name)` removes it. `lock_player_movement` is set in the attach table.
- The first-person arms move with it while it is within 100 units of the player's eye, unless they are posed on the seat the player rides. A view that should show no arms uses `hide-all`.
- It rests during a conversation, while another camera (free, scripted, photo, kill cam) has the view, and, with `rests_under_pipboy = true` (off by default), while the full Pip-Boy is up. If the anchor is gone the player's own camera stands.
- As with any camera layer, shots, picking and sound come from the player, not from the camera. With `look = "player"` the crosshair and shots follow the camera's line. With `"free"` the player's pitch reads 0, so a mounted gun that aims by the player's look wants `"player"`.

The offset, `look_at` and the angles you write once a movement tick are drawn in between
the ticks, so a camera you move by script moves evenly. A move of more than 40 units or
20 degrees in one write is a cut.

### Audio Control, Live Acoustics & Raycast-Batch (`api = "0.3.1"`)

- **Extended `audio-3d` (`audio-3d-ext`, `audio.play`):** `is-playing`, `stop-sound-fade` (`0..=5000 ms`), read-only `{ vfs-path }`, and optional `category` / `initial-decision` (`32` new sounds/mod/frame, `128` active cap).
- **Extended `world-sim` (`world-sim-ext`, `world.sim`):** custom 12-field clamped I3DL2 `reverb-preset-params` on zones and `set-listener-override(preset?, fade-ms)` / `preset-at(pos)`. The override ramps the wet scale used by new sounds from `0.0` to `1.0` on activation or preset change, or from the current scale to `0.0` before restoring the prior reverb on clear. The fade runs over `fade-ms` (`0..=5000`). Sounds already playing retain the preset and wet send chosen at start. For sounds that started with a wet decoder, `audio-live.set-send` adjusts the existing send. Sounds started dry remain dry.
- **Batched Raycasts (`spatial-query-ext`, `game.read`):** `raycast-batch(rays, "sound" | "sight" | "static-only")` (up to `64` rays/call; `"sound"` reuses `occlusion::sound_filter()`; `"static-only"` passes loose objects and mods' vehicles with the target boxes round them, on a co-op guest as on the host).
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
  A mesh with a single target and `"nvfHideAtOne": true` in its glTF `extras` is
  not drawn while that weight is exactly 1, for parts a target folds away.
- **Simpler far away** (glTF `extras` of a mesh): `"nvfFar20": [12, null]` names, for each
  primitive in order, an index accessor with fewer triangles over the same vertices, or none.
  It is drawn where every camera sees at most 15 pixels per metre of the model, until one sees
  more than 18. Dents, marks and hits keep the full mesh, and `headlight_glass` always does.
  Without room in the asset budget the full mesh stays.
- **Voice** (`anim.rig` and `audio.play`): `audio.play_voice_with_lip(rig, spec)`
  returns an ordinary sound handle. Set audio to a package WAV/OGG, lip to a
  package LIP and channels to a map of channel names to targets. Set jaw to a
  target for an amplitude-only fallback without a LIP. Optional fade_ms blends
  facial weights at the ends (0–5000 ms). Explicit weights take priority.
