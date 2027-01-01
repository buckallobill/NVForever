# Code Mods API 0.4 authoring guide

## Steering a model part

With `vehicles.control`, read the local driver's signed steering input through
`vehicle-motion.get-steering`. It ranges from −1 to 1, positive to the right,
and returns zero unless the local player drives without an AI override.

```luau
local turn = assert(vehicles.get_steering(cart))
local half = -turn * 0.5
assert(vehicles.set_part_transform(cart, "wheel", {x=0,y=0,z=0},
    {x=0,y=math.sin(half),z=0,w=math.cos(half)}, {x=1,y=1,z=1}))
```

## Shot-only vehicle boxes

With `vehicles.control`, set up to four boxes on a key after defining it.
Each replaces part of the area that bullets can pass through, leaving movement,
melee, prompts and sight queries unchanged. The list replaces all previous boxes
on current and future instances of that definition. Scripted projectiles use
ordinary collision geometry only. Weapon rays ignore extra boxes when the
shooter or ordinary ray target occupies that vehicle. Mounts, transfers and
dismounts affect this exemption in the same physics step.

```luau
assert(vehicles.set_shot_boxes("cart", {
    {center = {x=0,y=-10,z=65}, half_extents = {x=35,y=40,z=12}},
}))
-- Remove the extra coverage.
assert(vehicles.set_shot_boxes("cart", {}))
```

Use game units from the vehicle origin, with X right, Y forward and Z up.
Center components must be within ±1000. Half extents must be positive and
at most 1000. Wasm exposes `vehicle-shot-boxes.set-shot-boxes`.

Code Mods `0.4` (`api = "0.4"`) is a superset of API `0.3.1` (including `0.1`,
`0.2`, `0.3`, and `0.3.1` interfaces) that adds the character motion tier
(WebAssembly-only, see
[code-mods-0.4-animation.md](../design/code-mods-0.4-animation.md)) and new
gameplay/world extensions usable from both Rust/WebAssembly and Luau mods
([code-mods-0.4.md](../design/code-mods-0.4.md)) [design].

`api = "0.4.1"` is the `0.4` contract plus one path form (#8192) [design]: at
any asset path that takes `assets/...` (textures, icons, `.kf` clips, audio,
glTF models), a `game:/...` path instead names a file in the player's own game
data, read from the game archives and loose `Data` files and never copied into
the mod. The same segment and extension rules validate both prefixes, and there
is no new permission. Bone-prop meshes (`anim.attach_prop_to_bone`) stay
package-only (`assets/...`) as in #7980, and so do the asset paths of
`world-builder-v04`, `vfx-render-v04` and `dialogue-v04`, which refuse `game:/`
at every API. An older build refuses a `0.4.1` manifest outright, so a mod using
`game:/` fails at load there rather than mid-play; a `0.4` or older manifest
that passes a `game:/` path is refused at the call.

- **Full `Data/`-relative paths.** A `game:/` path is the whole path under
  `Data/`: `game:/meshes/...`, `game:/textures/...`, `game:/sound/...`. The host
  does not prepend `meshes\` (or any folder) to it.
- **`.nif` scope.** `game:/...nif` loads only in `combat.spawn_projectile`
  today. Content forms (`content`), `vehicles` and `world.destruct` refuse it
  with an error that points to a glTF asset and to #8779, where runtime `.nif`
  loading is tracked; `vfx`, `world-builder`, `ui-menus` and `assets.preload`
  refuse it with an error that lists the extensions they take.
  `world.destruct` meshes are `.glb`/`.gltf` under `assets/` or `game:/`; any
  other path is refused at the call, as the loader could not read it.
  Existing `assets/...nif` and `meshes\...nif` paths are unchanged.
- **A missing game file.** `assets.preload` reports `AssetState::Failed` for it.
  Commands that are queued and drained later (audio, vfx, hud, content,
  dialogue, vehicles, `anim.play`, projectiles, radio, cutscenes, destructibles)
  return a handle at the call and log an engine warning when the file turns out
  to be absent (for example DLC the player does not own); surfacing that to the
  mod is tracked in #8780.

API `0.1` is frozen; APIs `0.2`, `0.3`, `0.3.1`, `0.4`, and `0.4.1` are unstable until a
named release freezes them and may still change between releases. The canonical
WIT contract lives in
[`schemas/codemod/wit-v04/world.wit`](../../schemas/codemod/wit-v04/world.wit)
(mirrored byte-for-byte in
[`crates/nvforever-codemod/wit-v04/world.wit`](../../crates/nvforever-codemod/wit-v04/world.wit)).

## Manifest (`codemod.toml`) & capabilities

Set `api = "0.4"` in `codemod.toml` (or `api = "0.4.1"` to also use `game:/`
asset paths, see above) and request only the permissions your mod
uses. Requesting any `0.4` token in an older manifest (`0.1`–`0.3.1`) fails
load validation; missing a required token fails component preflight and runtime
checks.

### Gameplay & world capabilities (`api = "0.4"`, Wasm & Luau)

| Capability token | WIT interface (`nvforever:api@0.4.0`) | Purpose |
| --- | --- | --- |
| `audio.radio` | `radio-audio` | Zero-ESP Pip-Boy radio stations, DJ queues, and adaptive multi-stem music |
| `combat.vats` | `combat-vats` | Custom VATS weak points on actors, vehicles, and skinned rigs |
| `camera.cinematic` | `camera-cinematic` | Declarative multi-track cutscene sequencer with `Esc` skip and state restore |
| `world.destruct` | `world-destruct` | Destructible props, glTF fracture stages, Rapier debris, collision/navmesh breach |
| `vfx.procedural` | `procedural-gfx` | Dynamic RGBA8 canvas textures (`<= 2048` px) and runtime triangle meshes |
| `net.localhost` | `external-bridge` | Opt-in loopback HTTP/1.1, `ws://`, and UDP telemetry (off by default) |
| `net.http` | `external-bridge` | Opt-in cleartext public HTTP/1.1 and `ws://` to approved `[network].allow_hosts` (off by default) |
| `world.build` *(0.3+)* | `world-builder-v04` | Streaming worldspaces/cells, static chunks, heightfields, lighting volumes, save-only `PlaceKey` |
| `vfx.draw` / `render.material` / `assets.preload` *(0.2+/0.3+/0.3.1+)* | `vfx-render-v04` | Static prop batches, local reflection probes, GPU texture capability queries |
| `anim.rig` / `combat.vats` *(0.3+/0.4)* | `anim-ik-v04` | `NavGraph` rig locomotion and joint-bound physics/VATS hit proxies |
| `dialogue.scene` | `dialogue-v04` | Authored modal dialogue scenes (list/wheel choices, optional voice lip-sync) |
| `game.read` *(0.1+)* | `forms-v04` | Apparel stats of an ARMO form in one call |
| `content.define` *(0.2+)* | `content-v04` | A registered perk's picture, requirements and "only in co-op" |
| `game.write` / `game.read` *(0.1+)* | `coop-revive-v04` | The item a co-op revive uses; who is down |
| `input.bind` *(0.2+)* | `second-action-v04` | A second action on an object, beside its own |
| `game.read` *(0.1+)* | `world-read-v04` | References near a reference; what a script names |
| none | `lang-v04` | The mod's own words in the player's language |
| `content.define` *(0.2+)* | `split-premades-v04` | Premade characters for split screen's player 2 |
| `game.write` *(0.1+)* | `actor-control-v04` | Knock an actor down and hold it down, the player included |
| `ui.overlay` *(0.2+)* | `screen-v04` | The screen's size in logical pixels |
| `game.write` *(0.1+)* | `container-rules` | Set deposit rules for a container owned by the mod |
| `game.read` *(0.1+)* | `water` | Read the swimming surface height at a point |
| `net.sync` *(0.3+)* | `coop-players` | Read the host's friendly fire policy |
| `ui.overlay` *(0.2+)* | `crosshair` | Replace the local activation prompt for one frame |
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

All API `0.1`–`0.3.1` tokens (including `net.sync` and consent-gated
`render.shader`) remain available under `api = "0.4"`.

#### Physical rig command results

[design] Create the rig on the gameplay instance. In either motion callback,
`set-modes`, `set-targets`, `impulse-at`, `set-hit-reactions` and `set-death-hold`
return the following results for an actor in the call.

| Result | What the mod can do |
| --- | --- |
| Success | The command is queued. Losing control or replacing the rig before the step can cancel it. Motors need a powered body and a usable joint. |
| `not-found` | Check `body-states` for the requested indices. A new rig may need a physics step before its bodies are available. A missing index rejects the entire list. |
| `denied` | Stop driving the actor. The message identifies dialogue, unconsciousness, death, scripted animation, missing ownership or co-op host control. Resume after suspension ends or release the handle in gameplay. A held death stays under mod control until handoff. |
| `invalid-arg` | Check the arguments, the current actor batch and the call limits. The 256-command budget includes requests refused by the engine. |

[design] The host drives shared NPCs. A guest can still pose them locally
and drive its own player. For a powered or limp root, motion distance follows
the last physics position. Each mod can keep its four nearest controlled roots
beyond 4,096 units updating every fourth frame. Extra updates require both
the pose claim and the rig handle that set the root mode. Releasing just
the pose claim leaves distance measured at the physics root. If another
handle keeps the rig alive after the driver leaves, the root returns to
kinematic unless a new driver takes over in that step. If no handle is left,
the rig itself goes. Either way a living actor stands up where its body lies.
Returning the root to kinematic restores ordinary distance checks. Suspended
distant roots use no slot. Only loaded actors qualify. No extra cells are loaded.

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
| `forms-v04` | `nvf.forms_v04` | `v04::forms_v04` |
| `content-v04` | `nvf.content_v04` | `v04::content_v04` |
| `coop-revive-v04` | `nvf.coop_revive_v04` | `v04::coop_revive_v04` |
| `second-action-v04` | `nvf.second_action_v04` | `v04::second_action_v04` |
| `world-read-v04` | `nvf.world_read_v04` | `v04::world_read_v04` |
| `lang-v04` | `nvf.lang_v04` | `v04::lang_v04` |
| `split-premades-v04` | `nvf.split_premades_v04` | `v04::split_premades_v04` |
| `actor-control-v04` | `nvf.actor_control_v04` | `v04::actor_control_v04` |
| `screen-v04` | `nvf.screen_v04` | `v04::screen_v04` |
| `container-rules` | `inventory.set_rules` | `v04::container_rules` |
| `water` | `spatial.water_height` | `v04::water` |
| `coop-players` | `coop_net.friendly_fire` | `v04::coop_players` |
| `crosshair` | `nvf.hud_overlay.prompt` | `v04::crosshair` |
| `events-v04` | `nvf.events_v04` | `v04::events_v04` |

API `0.4` adds the `on_event_v04(event)` Luau callback (`CodeModV04::on_event_v04`
in Rust). Motion-tier interfaces (`pose-control`, `movement-control`,
`physical-rig`, `anim-assets`, `motion-kernels`, `anim-events`, `motion-debug`)
are Wasm-only.

## Deposits in a mod's container

With `game.write`, use `inventory.set_rules` (WIT `container-rules.set-rules`)
on a live reference made from your mod's `content.define_world_object` of
kind `"container"`. Defining the base requires `content.define`. Wait until
a new spawn is in the world before setting its rules.

```luau
assert(inventory.set_rules(rack, {
    only = { { item = wrench, most = 2, text = "Both hooks are full." } },
    text = "Only wrenches fit here.",
    quest_text = "Keep this for the quest.",
    max_weight = 12.5,
    weight_text = "The rack cannot hold that much.",
}))
-- Later, remove the restrictions on this reference.
assert(inventory.set_rules(rack, nil))
```

Omit `only` to allow every item or pass an empty list to block all deposits.
List up to 64 different nonzero item IDs. Each optional `most` is an unsigned
32-bit total, including what's already inside. Zero blocks that item. The
weight limit is a finite nonnegative total. Supply `quest_text` to keep quest
items with the player. Items the player couldn't retrieve stay with them.
Messages take one nonblank line of up to 120 characters. Without a matching
message the menu uses `text`, then “That does not go in here.”

Stack and Store All move what fits. The menu checks a confirmed quantity
again and refuses it in full if the rules have changed and it no longer fits.
Withdrawals and scripted transfers are unaffected. Each new call replaces
the previous rules for that reference. A callback can make up to 32 changes,
including replacements and clears. Up to 1,024 references can have rules at
once. Rules are local to this machine and end with the reference, its definition
or the mod. Reapply them after a load or a change of exterior worldspace.

These rules apply to the local menu. A host does not apply them to another
machine's deposit messages. A spawned reference is transient and its contents
are excluded from the ordinary world snapshot. Arrange separate persistence
or return the items before removing it. Rules alone do not provide safe storage.

## Extensions overview

### 1. Zero-ESP radio & adaptive music (`radio-audio`, `audio.radio`)
- Register up to `8` Pip-Boy radio stations per mod (`register-radio-station`,
  `1..=128` `.ogg`/`.wav` tracks per station, optional worldspace transmitter
  position, radius, and static falloff), unregister with
  `unregister-radio-station`, and queue up to `32` DJ lines per station with
  `queue-radio-dj-line`.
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
- The host silently drops mod-supplied `Host`, `Connection`, and
  `Content-Length` headers. It sends the actual body length, including zero
  for empty `POST`, `PUT`, and `PATCH` requests. It refuses `Transfer-Encoding`,
  `TE`, `Upgrade`, `Proxy-Connection`, `Keep-Alive`, and `Trailer`.
- UDP telemetry always maps `localhost` to `127.0.0.1` without DNS.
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

#### Lip files for voiced lines (`dialogue-audio`, `dialogue.write`)

[design] With `dialogue.write`, a decoded package `.ogg` or `.wav` used by
`say_line` or a dialogue reply can have a matching `.lip` beside it. For example,
package `assets/guide.lip` alongside the sound used here.

```luau
dialogue_audio.say_line(actor, "Meet me outside.", "assets/guide.ogg", 1.5)
```

While the line is active, the face samples the 16 phoneme weights at the
voice's playback speed, even in menus that stop the dialogue timer. The mouth
rests outside the file's frames or once the clip ends. Missing, unreadable,
empty or malformed files leave the usual jaw motion in place. The file limit
is 2 MiB and the declared unpacked size limit is 4 MiB.

### 11. Apparel stats (`forms-v04`, `game.read`)
- `apparel(form)` answers for an ARMO form: `damage-threshold`,
  `damage-resistance` (percent), `slots`, `full-condition` (item health in full
  repair) and `bonuses`. The figures are the ones the game uses now, so a change
  that a script made to the form this session shows.
- Each entry of `bonuses` is one actor value that the piece's enchantment holds
  changed while it is worn: `actor-value` (a name that `actors.get-av` takes),
  `magnitude` (negative for a detrimental effect) and `conditional` (the effect
  has conditions and holds only while they pass). An actor value can come more
  than once. Effects that restore, damage or run a script are left out.
- An unknown form answers `not-found`, a form that is no armour `wrong-type`.
- In Luau, `slots` is a list of names such as `"upper-body"`:

```lua
local coat, err = nvf.forms_v04.apparel(forms.by_editor_id("MyCoat"))
if coat then
    for _, bonus in coat.bonuses do
        log.info(bonus.actor_value .. " " .. bonus.magnitude)
    end
end
```

### 12. `forms` and `ui` calls new to Luau
A Luau mod with `api = "0.4"` also has the rest of the `0.1` calls that show a
form or drive a menu. Wasm mods have had them since `0.1`; older `api` values
keep their tables as they were. Like the other functions of these two tables,
they raise an error instead of returning one.

| Luau | Permission | Answer |
| --- | --- | --- |
| `forms.name(id)` | `game.read` | The displayed name, or `nil` |
| `forms.editor_id(id)` | `game.read` | The editor ID, or `nil` |
| `forms.form_type(id)` | `game.read` | The record type, such as `"ARMO"`; raises for an unknown form |
| `ui.show_message_box(text, buttons)` | `ui` | The box's id |
| `ui.set_text(path, value)` | `ui` | |
| `ui.set_float(path, value)` | `ui` | |
| `ui.get_float(path)` | `ui` | The number |

`ui.show_message_box` takes `1..=8` buttons (`<= 256` B each, text `<= 4096` B)
and returns at once. The press comes to `on_event` as `"message-box-answer"`
with `id` and `answer`, the button counted from 0. It goes only to the mod that
opened the box and needs no subscription; subscribing to it is an error. Tile
paths are those of the menu XML, such as `"HUDMainMenu/MyPanel/x"`.


### 13. A perk with a picture, requirements and "only in co-op" (`content-v04`, `content.define`)
- `define-perk-v04(spec, extras)` registers a perk as `content.define-perk` does
  (same key, form id, quota and save behaviour) and adds what a PERK record has
  beside its name: `icon`, a `.dds` from the game's files given as a path under
  `textures\`; `requirements`, up to `8` rows of "the player's permanent actor value
  `actor-value` is at least `at-least`" (the game's actor value codes, `0` to `72`;
  `at-least` from `0` to `1000`), all of which must hold; and `coop-only`, which keeps
  the perk off the level-up list outside a co-op game.
- With `clone-from`, the extras' requirements replace the source perk's (an empty
  list means none), and no `icon` keeps the source's picture.
- Luau: `nvf.content_v04.define_perk({ key = "medic", name = "Medic", min_level = 2,
  icon = "interface\\icons\\...\\medic.dds",
  requirements = { { actor_value = 5, at_least = 6 } }, coop_only = true })`.
- The engine treats the perk as any PERK: the level-up list shows it with its
  requirement line, the Pip-Boy lists it once taken with its picture, and the perk
  functions read it. It has no effects of its own (entry points) yet.

### 14. Co-op revives (`coop-revive-v04`, `game.write` / `game.read`, `events`)
The revive is the engine's: a downed player is revived with a Stimpak, and that works
with no mod at all. A mod can do two things around it.
- `set-revive-item(item)` (`game.write`): this player's revives use `item` instead of
  a Stimpak; `none` takes the claim back. The engine checks it each time it picks an
  item: an ingestible the player carries, else its own choice stands. One claim per
  mod; the last mod in load order with a claim wins; it goes when the mod unloads.
- `downed-peers()` (`game.read`): the co-op players down now (`coop-net` peer ids).
- Events: `subscribe(kind)` (`events`), then your `on-coop-revive-event(e)` export is
  called, as is every other subscribed mod's: `player-downed` and `player-up`
  (`peer-id`), `revive-given` (`target-peer`, `item`: on the reviver's game, once the
  downed player's game took the revive and the item was used), `revived` (`by-peer`: on
  the revived player's game as it gets up). They are not `events-v04` kinds.
- To act on the revived player (for example to cure something), send that player's
  copy of your mod a `coop-net` message from `revive-given`, and have it act only on a
  message from the peer its own `revived` just named.
- Luau: `nvf.coop_revive_v04.set_revive_item(form_id_or_nil)`,
  `nvf.coop_revive_v04.downed_peers()`, `nvf.coop_revive_v04.subscribe("revived")` and a
  global `function on_coop_revive_event(e)` (`e.kind` is `"player_downed"`,
  `"player_up"`, `"revive_given"` or `"revived"`).

### 15. A second action on an object (`second-action-v04`, `input.bind`)
- `set-second-action(target, word, activate-word)`: while `target` is under the
  crosshair the prompt shows the object's own action and a second one, `word`, on the
  Ready Item control as the player bound it. `activate-word`, when given, is what the
  prompt calls the object's own action meanwhile. Activate still does what it did.
- One claim per mod, for one reference: claim the reference under the crosshair from
  `events-v02` `crosshair-target`, and `clear-second-action()` when it no longer
  applies. Words are 1 to 48 bytes on one line.
- A press of Ready Item on the claimed reference calls your optional export
  `on-second-action(target)`; that press does not draw, reload or holster the weapon.
  Nothing is sent while a script holds the player's movement, and where the object has
  no prompt of its own (a hostile actor) the press is the weapon's as ever.
- Luau: `nvf.second_action_v04.set(ref, "Light fire", "Craft")`,
  `nvf.second_action_v04.clear()`, and a global `function on_second_action(target)`.

### 16. Two reads of the world (`world-read-v04`, `game.read`)
- `refs-near(of, radius, form-types, max-count)`: the enabled, not deleted references
  in `of`'s cell within `radius` of it (at most 4096), placed or created, nearest first,
  at most 256. Unlike `spatial-query.refs-in-radius` it also finds references with no
  physics body, such as a placed light. `form-types` are record types (`"LIGH"`,
  `"MSTT"`); empty means any.
- `script-forms(base)`: the forms the base's script names, at most 256; empty when it
  has no script.
- Luau: `nvf.world_read_v04.refs_near(ref, 150, { "LIGH", "MSTT" }, 16)`,
  `nvf.world_read_v04.script_forms(base)`.
- To search by base ID around a point, use `world.find_refs` (0.2+, `game.read`).
  It skips runtime-created references. `refs_near` searches around a reference
  and includes created references. Its centre can be a live spawn's `ref_id`.

### 17. Your mod's words in the player's language (`lang-v04`, no permission)
- Put one file per language in the package: `assets/lang/<id>.toml`, with the ids of
  NVForever's own `lang/` files (`de`, `es`, `fr`, `it`, `ko`, `pt-br`, `ru`, `zh`):
  ```toml
  name = "Deutsch"
  [words]
  "Light fire" = "Feuer anzünden"
  ```
  The English text is the key, so write your mod in English and it shows English
  wherever a line or a language is missing. A file is at most 256 KiB and 4096 lines.
- `translate(text)` gives the line for the chosen language, else `text`.
  `language()` gives the language's id (`"en"` for English).
- The language is the one chosen when the game session starts.
- Luau: `nvf.lang_v04.translate("Light fire")`, `nvf.lang_v04.language()`.

### 18. Premade characters for split screen (`split-premades-v04`, `content.define`)
- `register-premade(spec)`: offer a ready-made character to player 2 of a split-screen
  game, beside the engine's four and player 1's current character. One with the name of
  one of the four (`Ranger`, `Bruiser`, `Talker`, `Scout`, in any case) stands in its place.
- `spec`: `name` (letters, digits, spaces and hyphens, at most 24 bytes: it is part of a
  save's file name), `special` (seven values of 1 to 10 that add up to 40, Strength to
  Luck), `tags` (three different skills by actor value code, not Big Guns),
  `trait-editor-id` (one trait's perk by Editor ID, or none; a perk that is no trait is
  left out). `Current character` is taken.
- At most 8 a session, all mods together; the same name again replaces the first; they go
  with the mod. A ninth is not taken: the call still answers as if it were, and the log
  says so.
- What a premade starts with and where is the engine's and follows the game's own
  opening: level 1, the kit a new character leaves Doc Mitchell's house with for its
  tags, outside that house with the opening done.
- Luau: `nvf.split_premades_v04.register({ name = "Medic", special = { 5, 7, 5, 4, 5,
  8, 6 }, tags = { 41, 43, 45 }, trait = "TriggerDiscipline" })`.

### 19. Laying an actor down (`actor-control-v04`, `game.write`)
- `knock-down(actor, shove)`: knock an actor down as an explosion does, its body thrown
  with `shove` (game units a second, at most 2000 on each axis). The player (`0x14`) too,
  which `physics-movement.set-ragdoll` refuses. It answers false when the actor cannot be
  knocked down now (dead, seated, in a conversation, or made so it never is). The actor
  gets up by itself.
- `set-held-down(actor, held)`: hold a lying actor down, as the game's SetUnconscious
  does, or let it get up. It takes effect within a frame. Held, it stays down until you
  call it with false or your mod unloads, unless another mod holds it too. The game's own
  SetUnconscious is kept apart: it neither ends your hold nor is undone by it, and the
  actor lies while either says so. No save keeps the hold: after a load, hold it again. A
  mod holds at most 32 actors; one more is not held, the call still answers as if it were,
  and the log says so.
- In co-op these calls act on this game only. On a guest, `knock-down` on one of the
  host's NPCs answers true, but the host's state gets it up again a few frames later.
- Luau: `nvf.actor_control_v04.knock_down(0x14, { x = 0, y = -120, z = 60 })`,
  `nvf.actor_control_v04.set_held_down(0x14, true)`.

### 20. The screen's size (`screen-v04`, `ui.overlay`)
- `size()`: the width and height of the screen in logical pixels, or nothing before the
  game has a window. `render-ext`'s lines and circles take their positions as fractions
  of the screen but their widths and radii in logical pixels; with the size you can
  convert between the two, for example to place a dot at a given distance inside a circle.
- Luau: `local s = nvf.screen_v04.size()` then `s.width`, `s.height`.

### Swimming water and friendly fire

With `game.read`, `local z, err = spatial.water_height(point)` reads the swimming
surface at a finite point. Nil without an error means no water. Zero is a valid
height. Compare with ground height because a dry bank may share a water cell.
A callback without access to physics returns `not-loaded`. Retry on a gameplay tick.

With `net.sync`, `local allowed, err = coop_net.friendly_fire()` reads the host's
policy. It returns true outside co-op. While a guest waits for the host's rules
on a new or restarted stream, it returns `nil, err` with code `not-loaded`.
Audio callbacks get `wrong-stage`. Apply a scripted hit to a teammate only
when `allowed == true`.

## Local radio picks

With `audio.radio`, poll your own registered station when you want to react to
a local Pip-Boy selection. A selection leaves one pending pick. Several picks
before a read coalesce. Switching off, automatic playback and track changes
do not create picks. A fresh station returns false.

```luau
local picked, err = nvf.radio_audio.take_tune(station)
if picked then
    log.info("The player selected this station")
end
```

The first successful read consumes the pick. A failed callback restores it.
An uncaught Luau event error logs a warning. The next callback can retry the pick.
[design] Travel queued by the input stage clears pending picks before physics.
When the world builder publishes travel after scripts, it clears picks before
portal and audio callbacks. Loading a save, unregistering and owner retirement
also clear pending picks.
An invalid or foreign handle returns an error. In Rust use `radio_audio::take_tune`.

## Replacing the activation prompt for one frame

In 0.4, `nvf.hud_overlay.prompt(spec)` (`ui.overlay`) returns `true` or
`nil, err`. Call it each tick while the interaction is available.
Request the prompt during gameplay before the UI pass. Audio callbacks
and requests after the HUD collects this frame's prompts return
`wrong-stage`. Renew the request from the next tick if needed.

```luau
nvf.hud_overlay.prompt({
    action = "Take", name = "Coolant Pump", weight = 1.5, value = 7,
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
a prompt without the divider. Set `grey = true` to dim the text.

This only changes what the player sees. Handle input and hold timing separately.
A replacement hides the world prompt, including any secondary action on it.
Use `second_action_v04` to register a real second action. The first mod in load
order wins, with its last request for the frame. Requests expire on the next
frame or unload. The normal HUD and Quick Loot visibility rules still apply.
While any mod holds the prompt with `input.consume_control("prompt")`, no
replacement shows.
The prompt stays hidden while the enemy bar names the current target.
A hidden replacement does not change the crosshair.

## Play a game station at a position

API 0.4 requires `audio.radio`. Use `radio_audio` or the same table under
`nvf.radio_audio`. The existing station registration and music calls still work.

```luau
local stations, err = radio_audio.stations()
if stations then
    for _, station in ipairs(stations) do
        if station.receivable then
            radio_audio.set_source("speaker", {
                station = station.form, pos = {x=80, y=40, z=20},
                volume = 0.6, range = 900,
            })
            break
        end
    end
end
-- In a later callback, read the line before stopping the source.
local line = radio_audio.source_line("speaker")
radio_audio.set_source("speaker", nil)
```

Each list read asks for a fresh snapshot on the next radio update. The first
list can be empty. Entries contain the station base form, name and reception
flag, even when the player keeps unavailable stations listed. Use a game
station from that list. Unknown stations are silent.

Keys are local to the calling instance (1–64 bytes, no control characters).
Set the same key again to move or retune it. Up to eight sources can play
across all mods, with up to 32 changes per callback. Volume is 0–1. Gain
falls linearly to zero at `range` (positive, up to 100000 game units).
Set `listener_inside = true` for flat playback in place of the local
Pip-Boy. The player's tuning is preserved. A guest's mod receiver can follow
a programme shared by the host but cannot ask the host to start one. Mod
receivers give no sound cover while sneaking.

`source_line` returns the last reported line or nil. Pass it as `line` on
another source to join at the same offset. It contains `file`, `flat_file`,
`song` and `into` (seconds, 0–86400). Keep `song` so the listener's music
settings apply. It defaults to false on input. A line outside these limits
is not reported. Both files must be game sound paths under
`sound\` with a WAV, Ogg or MP3 extension. Clear or update a supplied line
when it ends. Omit it to follow the game programme. Sources are local,
expire on travel or unload and are never saved. The host returns `nil, err`
for rejected requests. Malformed Luau arguments can raise a script error.

## Turning a named vehicle part

Use `vehicles.control` on the gameplay tier. Once the vehicle has spawned,
set a local target in radians and a positive rate in radians per second.
The result is the current angle before the new target takes effect, initially
zero. The engine moves the part on playing frames without another script call.

```luau
local angle, err = vehicles.set_pivot_target(vehicle, "hinge", {
    pitch = false, lower = -math.pi, upper = math.pi, rate = 1.5, target = 0.8,
})
```

Use pitch for X rotation or yaw for Z. A span within 0.00001 radians of a
full turn takes the shortest route across the seam. A smaller range outside
that tolerance clamps the target to its stops. Use a nonempty node name of up to
44 bytes without control characters, finite limits within ±1000 radians spanning
at most one turn plus the tolerance, and a rate up to 500.
Each vehicle has up to 16 pivots within its 64 part overrides. Pending writes
count in call order. A pivot request beyond either limit returns an error.
A direct `vehicles.set_part_transform` on that node ends the pivot. As in 0.2,
a direct write to a new node at the part limit succeeds and has no effect.
If a Luau callback raises an uncaught error, or a script function fails or returns
the wrong type, its pending pivot targets are discarded. Targets from earlier
successful callbacks still apply.
Travel resets the driven rotations. In Rust use
`vehicle_pivots::set_pivot_target` and `PivotTarget`.

## Drawing between movement samples

Compiled motion mods can read `motion_types::draw_clock()` in
`on_pose_finalize`. It returns movement steps completed minus one plus the
engine's render fraction. The step count follows the player through seamless
doors, excluding steps taken independently in a staged place.
Playing frames with a pose or movement claim update the clock even when the
actor has no loaded skeleton. Prepare sees the previous measurement. The clock
returns zero before the first measurement and outside the motion tier.

```rust
let t = motion_types::draw_clock();
let fraction = (t - previous_step as f64).clamp(0.0, 1.0) as f32;
let angle = previous_angle + (current_angle - previous_angle) * fraction;
```

This example assumes consecutive steps. Capture and replay preserve the clock
answer when queried. Without a query no clock answer is added to the tape.
