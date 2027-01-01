# NVForever Code Mods 0.4 — Architecture & Gameplay / World Extensions

Status: **unstable (`api = "0.4"`, ZeroVer 0.x line) [design].** Code Mods `0.4`
extends the API `0.3.1` superset alongside the character motion tier
([code-mods-0.4-animation.md](code-mods-0.4-animation.md)).

Tags follow the charter: **[documented]** and **[observed]** cite their source;
**[design]** marks NVForever's own engineering choices, limits, and fallbacks.

## 1. Overview, Versioning & Runtime Policy [design]

- **ZeroVer 0.4 Superset of 0.3.1:** `schemas/codemod/wit-v04/world.wit`
  (`nvforever:api@0.4.0`, mirrored byte-for-byte in
  `crates/nvforever-codemod/wit-v04/world.wit`) includes
  `nvforever:api/code-mod-host-v031@0.3.1` and `code-mod-v031@0.3.1` via checked
  copies under `wit-v04/deps/api-0.3.1` (and `deps/api-0.3.0`, including
  `coop-net` / `net.sync`). `api = "0.1"` remains frozen; `0.2`, `0.3`,
  `0.3.1`, and `0.4` remain unstable until frozen by a named release.
- **Language Support (Luau + Wasm):** All gameplay-tier `0.4` interfaces are
  available to both Rust/WebAssembly components and Luau (`runtime = "luau"`)
  mods. Motion-tier tokens (`anim.pose`, `anim.movement`, `physics.rig`,
  `debug.draw`, `anim.assets`) remain WebAssembly-only per
  [code-mods-0.4-animation.md](code-mods-0.4-animation.md). No JS host exists.
- **Strict §6 Load-Fail & Runtime Gating:** Every `0.4` capability token is
  registered in `crates/fnv-codemod/src/capabilities.rs` with
  `min_api: ApiVersion::V04`. Older manifests (`0.1`–`0.3.1`) requesting a `0.4`
  token fail validation at load time, missing manifest permissions reject
  component imports at preflight, and every host call re-checks API version,
  capability approval, gameplay tier, and `!in_hook && !in_shutdown`.
- **Post-Process Shaders Unchanged:** `render.shader` stays identical to
  `0.3.1` (#7469) with separate consent and Naga-validated WGSL limits; `0.4`
  adds no new WGSL or `Shader::from_wgsl` path.
- **Vanilla-Unchanged Default:** When no `0.4` code mod registers stations,
  weak points, cutscenes, or destructibles, vanilla radio, VATS, camera, and
  prop physics run unchanged.

## 2. Pillar 1 (`audio.radio`): Zero-ESP Radio Stations & Adaptive Music [design]

### Capability, Handles & Limits
- **Permission token:** `audio.radio` (`api = "0.4"`).
  - Approval label: `"Adds Pip-Boy radio stations and adaptive music"`.
  - Unlocks `nvforever:api/radio-audio@0.4.0`.
- **Owned handle kinds (`OwnedHandleRegistry`, `CleanupDomain::Audio`):**
  - `HandleKind::RadioStation` (`MAX_RADIO_STATIONS_PER_MOD = 8`)
  - `HandleKind::MusicStems` (`MAX_MUSIC_STEMS_PER_MOD = 8`)
- **Validation & resource caps (`crates/fnv-codemod/src/phase4b.rs`,
  `engine/nvf-codemods/src/codemod_p4b.rs`):**
  - Tracks per station: `1..=MAX_RADIO_TRACKS` (`128`); track duration in
    `(0, 7200]` s when specified.
  - Transmitter: finite `position`, `radius` in `(0, 1_000_000]`,
    `static_falloff` in `0..=1`.
  - DJ commentary queue: `MAX_DJ_QUEUE_PER_STATION = 32` pending lines per
    station (oldest dropped if full; `interrupt: true` preempts active playback).
  - Adaptive music stems: `1..=MAX_MUSIC_STEMS` (`8`) uniquely named stems per
    set, stem weight in `0..=1`, volume in `0..=2`, `crossfade_ms <= 30_000`,
    `fade_ms <= 30_000`.
  - Labels: `<= MAX_LABEL_BYTES` (`128` B); subtitles: `<= MAX_SUBTITLE_BYTES`
    (`512` B); asset paths: `<= MAX_ASSET_PATH_BYTES` (`256` B), confined via
    `AnchoredDir` to the mod package (`.ogg` / `.wav`, max
    `MAX_PHASE4B_ASSET_BYTES = 16 MiB`).

### Synthetic Pip-Boy Station ID Isolation (`engine/nvf-play/src/radio.rs`)
- Zero-ESP code-mod stations have no plugin record and no placed reference in
  `SimState::world`. To display them cleanly in Pip-Boy `DATA -> Radio`,
  `Radio::allocate_codemod_station_id` maps each live 64-bit `HandleToken`
  bijectively into a dedicated engine-local UI-only window:
  **`CODEMOD_RADIO_SYNTH_START..CODEMOD_RADIO_SYNTH_END`
  (`0xFE7F_FE00..0xFE80_0000`, 512 slots)**, enforced at compile time to sit
  strictly below `LAMBDA_BASE` (`0xFE80_0000`) and `FormId::FIRST_DYNAMIC`
  (`0xFF00_0000`, created `PlaceAtMe` / co-op stand-in references), above
  `0xFE7F_F000` (`CODEMOD_SCULPT_COLLIDER_FORM_END`) and the `0.4` collider
  sub-windows, and disjoint from plugin indices `0x00..=0xFD` and internal
  receiver keys (`PIPBOY` / `PIPBOY_STATIC` / `TABLE`).
- **Hard isolation invariants:**
  1. `radio::enabled` checks `is_codemod_radio_synth_id(station_ref)` first and
     immediately returns `false` without querying `sim.world.is_enabled`.
  2. Tuning a code-mod station in Pip-Boy `DATA -> Radio` updates only
     `Radio::tuned_codemod_station` and sets `Game::radio.pipboy.on = false`,
     leaving `PipBoyRadio.station` untouched; `radio::play` also rejects or
     clears any synthetic ID in `pip.tune` / `pip.station`.
  3. `RECEIVED_SAVE_HOOK` filters out `is_codemod_radio_synth_id` on save,
     load, and FormID remap so synthetic IDs never leak into vanilla save data.
  4. Retiring or unregistering a station prunes its bijective mapping and
     despawns its live Bevy audio entity automatically.

### WIT Surface (`radio-audio`)
- `register-radio-station(spec) -> result<u64, error>`
- `unregister-radio-station(handle) -> result<bool, error>`
- `queue-radio-dj-line(station, asset, subtitle, interrupt) -> result<_, error>`
- `set-music-stems(spec) -> result<u64, error>`
- `update-music-stem-weights(handle, weights, crossfade-ms) -> result<_, error>`
- `clear-music-stems(handle, fade-ms) -> result<bool, error>`

## 3. Pillar 2A (`combat.vats`): Custom VATS Weak Points [design]

### Capability, Handles & Limits
- **Permission token:** `combat.vats` (`api = "0.4"`).
  - Approval label: `"Adds custom VATS weakpoints"`.
  - Unlocks `nvforever:api/combat-vats@0.4.0`.
- **Owned handle kind:** `HandleKind::VatsPart` (`CleanupDomain::Combat`,
  `MAX_VATS_PARTS_PER_MOD = 64`).
- **Validation bounds:**
  - `target`: `actor-ref(ref-id)`, `vehicle(u64)` (owned `HandleKind::Vehicle`),
    or `rig(u64)` (owned `HandleKind::SkinnedRig`).
  - `hit_radius`: `0.5..=2000.0`; `hit_chance_mod`: `-100.0..=100.0`;
    `damage_mult`: `0.0..=10.0`; `max_hp`: `1.0..=1_000_000.0`; finite
    `local_offset`.

### VATS Plumbing & Weak-Point Rules (`vats_mode.rs`, `combat.rs`)
- Every custom weak point carries its exact handle token in
  `custom_weakpoint: Option<u64>` across `ClassicPart`, `PreviewPart`, queued
  `Spot`, and `Combat::active_vats_weakpoint`. Vanilla body parts always have
  `custom_weakpoint: None`.
- **No name hijacking:** Hit resolution looks up custom weak points strictly by
  their handle token (`resolve_codemod_vats_hit_by_token`), so a custom weak
  point named `"Head"` can never intercept a vanilla `"Head"` VATS shot.
- **Hit chance & condition:** Custom weak-point hit chance starts from the
  target's base VATS chance plus `hit_chance_mod`, clamped to `0.0..=95.0`.
  Condition displays `hp / max_hp.max(1.0)` clamped to `0.0..=1.0`.
- **Damage & destruction:** Hits scale incoming damage by `damage_mult`,
  subtract from weak-point HP, emit `events-v04::vats-part-hit`, and (when
  `destructible` and HP reaches `0`) mark the part destroyed and emit
  `events-v04::vats-part-destroyed`.
- **WIT surface (`combat-vats`):** `register-vats-part`,
  `unregister-vats-part`, `get-vats-part-hp`.

## 4. Pillar 2B (`camera.cinematic`): Cutscene Sequencer [design]

### Capability, Handles & Limits
- **Permission token:** `camera.cinematic` (`api = "0.4"`).
  - Approval label: `"Plays scripted camera cutscenes"`.
  - Unlocks `nvforever:api/camera-cinematic@0.4.0`.
- **Owned handle kind:** `HandleKind::Cutscene` (`CleanupDomain::Input`,
  `MAX_CUTSCENES_PER_MOD = 8`).
- **Validation bounds:**
  - `duration_secs` in `0.05..=3600.0`.
  - `camera_track`: `1..=MAX_CAMERA_KEYFRAMES` (`256`) keyframes with
    monotonically non-decreasing `time_secs` in `0..=duration_secs`,
    `fov_deg` in `15.0..=140.0`, `roll_deg` in `-180.0..=180.0`, finite
    `position` and `look_at`.
  - `actor_cues`: `<= MAX_ACTOR_CUES` (`256`); `subtitles`:
    `<= MAX_SUBTITLE_CUES` (`256`), each with `duration_secs` in `(0, 120]`
    and optional `AnchoredDir`-confined `.ogg`/`.wav` `voice_asset`.
- **State restoration & priority:** Higher `priority` cutscenes win when
  multiple are active. Pressing `Esc` skips a `skippable` cutscene (transition
  to `CutsceneState::Skipped`). Completion, `Esc` skip, `stop-cutscene`, or
  owner retirement (`OwnerRetired`) all release movement locks, letterbox,
  camera override, and body-visibility override cleanly and emit
  `events-v04::cutscene-finished`.
- **WIT surface (`camera-cinematic`):** `play-cutscene`, `stop-cutscene`,
  `cutscene-status`.

## 5. Pillar 3 (`world.destruct`): Destructible Props & Debris [design]

### Capability, Handles & Limits
- **Permission token:** `world.destruct` (`api = "0.4"`).
  - Approval label: `"Makes props destructible with physics debris"`.
  - Unlocks `nvforever:api/world-destruct@0.4.0`.
- **Owned handle kind:** `HandleKind::Destructible` (`CleanupDomain::Physics`,
  `MAX_DESTRUCTIBLES_PER_MOD = 256`).
- **Targets & quotas:**
  - `target`: `world-ref(ref-id)` or `prop-handle(u64)` (owned
    `HandleKind::MeshInstance`).
  - `max_hp` in `1.0..=1_000_000.0`; `fracture-prop` damage in
    `0.0..=1_000_000.0`.
  - `stages`: `<= MAX_FRACTURE_STAGES` (`8`) stages with strictly descending
    `hp_threshold` in `[0, max_hp)`, optional `.glb`/`.gltf`
    `replacement_asset` (under `assets/`, or `game:/` at `0.4.1`), optional
    `.ogg`/`.wav` `sound_asset`, and optional `vfx_id`.
  - Debris quotas: `1..=MAX_DEBRIS_CHUNKS_PER_PROP` (`24`) chunks per prop,
    `MAX_ACTIVE_DEBRIS_GLOBAL = 128` active chunks globally, `impulse_scale` in
    `0.0..=100.0`, `lifetime_secs` in `0.25..=60.0`.
- **Visual, physics & navmesh consumer (`engine/nvforever/src/codemod_destruct.rs`):**
  - Stage replacement spawns an `AnchoredDir`-confined glTF mesh at the
    target's live Bevy `Transform` and hides original target visuals, restoring
    them cleanly on unregister or `OwnerRetired`.
  - Debris chunks spawn real dynamic Rapier bodies in `PhysState` and despawn
    on lifetime expiry or owner retirement.
  - Unbreached `prop-handle` targets allocate distinct static Rapier collider
    IDs starting at `DESTRUCT_PROP_COLLIDER_BASE = 0x7E80_0000`. On breach
    (`hp <= 0`), `disable-collision-on-breach` removes the target's Rapier
    collider (`PhysWorld::remove_ref`) and `invalidate-navmesh` removes
    matching runtime navmesh regions (`NavGraph::remove_runtime_region`, match
    margin `64.0` units), emitting `events-v04::prop-stage-changed` /
    `prop-fractured`.
- **WIT surface (`world-destruct`):** `register-destructible`,
  `unregister-destructible`, `fracture-prop`, `get-destructible-hp`.

## 6. Pillar 4 (`vfx.procedural`): Dynamic Textures & Procedural Meshes [design]

### Capability, Handles & Limits
- **Permission token:** `vfx.procedural` (`api = "0.4"`).
  - Approval label: `"Creates procedural textures and runtime triangle meshes"`.
  - Unlocks `nvforever:api/procedural-gfx@0.4.0`.
- **Owned handle kinds (`OwnedHandleRegistry`, `CleanupDomain::Render`):**
  - `HandleKind::DynamicTexture` (`MAX_DYNAMIC_TEXTURES_PER_MOD = 32`)
  - `HandleKind::ProceduralMesh` (`MAX_PROCEDURAL_MESHES_PER_MOD = 64`)
- **Canvas & geometry bounds (`crates/fnv-codemod/src/phase4c_procedural.rs`):**
  - Dynamic RGBA8 texture dimensions: `1..=MAX_DYNAMIC_TEXTURE_DIM` (`2048` px),
    counted against `CodeModAssetBudget` (`codemod-asset-budget` /
    `codemod-gltf-max-texture-mb`).
  - 2D canvas drawing: `<= MAX_CANVAS_OPS_PER_CALL` (`512`) ops per call,
    `<= MAX_CANVAS_OPS_PER_FRAME_PER_MOD` (`2048`) ops/frame/mod,
    `<= MAX_CANVAS_UPLOAD_BYTES_PER_FRAME_PER_MOD` (`16 MiB`) uploaded/frame/mod,
    `<= MAX_BLIT_PIXELS_BYTES` (`4 MiB`) per raw RGBA8 blit, bitmap text
    `<= MAX_BITMAP_TEXT_LEN` (`256`) chars at scale `1..=8`, stroke thickness
    `<= 64` px.
  - Procedural triangle meshes: `<= MAX_PROCEDURAL_VERTICES` (`65_536`)
    vertices, `<= MAX_PROCEDURAL_INDICES` (`196_608`) indices, with finite
    bounds-checked attributes.
  - Target bindings (HUD images, `.glb` mesh materials) snapshot and restore
    original materials/images cleanly on unbind, destroy, or `OwnerRetired`.

## 7. Pillar 5 (`net.localhost`, `net.http`): Opt-In External Bridge [design]

*Maintainer decision (2026-12-15, #8110): `net.http` is allowed behind its
capability token plus per-mod `allow_hosts` approval in `codemods.ini` that
lapses whenever `allow_hosts` changes.*

### Threat Model, Consent Flow & Preflight (§6)
- **Off by default — two-layer opt-in:** Declaring `net.localhost` or `net.http`
  and enabling a mod in Settings -> Code Mods does **not** grant network access.
  Every mod must list exact `host:port` endpoints under `[network].allow_hosts`
  in `codemod.toml` (wildcards, credentials, whitespace, and control characters
  are rejected). In **Settings -> Code Mods**, enabled network mods display a
  separate **`Network access`** row (`Off by default. Allowed hosts: ...`).
  Turning it on opens a confirmation modal listing the exact `Network hosts`
  string.
- **Tamper-evident approval signature (`codemods.ini`):** Confirmed approvals
  are saved under `[CodeModNetworkApproved]` in `codemods.ini` keyed by a
  canonical signature of the mod's `[network].allow_hosts` list. If a mod
  update adds, removes, or alters any entry in `allow_hosts`, the signature no
  longer matches and network access automatically reverts to **Off** until the
  player explicitly approves the updated host list.
- **Cleartext-only transport notice:** The built-in worker supports plain
  `http://` and `ws://` only (`https://` and `wss://` are rejected). Anything a
  mod transmits over `net.http` to a public host travels unencrypted over the
  network; mods must never send secrets or credentials over it.
- **Strict preflight & per-target token separation:**
  - `telemetry-broadcast` (loopback UDP) requires `net.localhost` at load time
    and at runtime.
  - HTTP and WebSocket functions (`http-request`, `ws-connect`, `ws-send`,
    `ws-close`) require **at least one** of `net.localhost` or `net.http` at
    load-time preflight (§6: importing `external-bridge` with neither fails the
    load).
  - At runtime, `net.localhost` permits loopback targets only (rejects LAN and
    public hosts), and `net.http` permits public hosts only (rejects loopback
    and all non-public ranges). A mod that needs both must declare both tokens.

### Limits, Timeouts, Redirects & SSRF / DNS-Rebinding Guards
- **Worker & payload limits (`crates/fnv-codemod/src/phase4c_bridge.rs`):**
  - HTTP/1.1: URL `<= 2048` B, `<= 32` headers (names `<= 128` B ASCII token,
    values `<= 4096` B with CR/LF/NUL rejected), request body `<= 1 MiB`,
    response body `<= 4 MiB`, timeout clamped `250..=30_000` ms (default
    `5_000` ms), `MAX_INFLIGHT_HTTP_PER_MOD = 8`. **Automatic 3xx redirects are
    never followed** (the 3xx response is returned directly to the mod).
  - The host silently drops mod-supplied `Host`, `Connection`, and
    `Content-Length` headers. It sends the actual body length, including zero
    for empty `POST`, `PUT`, and `PATCH` requests. It refuses `Transfer-Encoding`,
    `TE`, `Upgrade`, `Proxy-Connection`, `Keep-Alive`, and `Trailer`.
  - UDP telemetry always maps `localhost` to `127.0.0.1` without DNS.
  - WebSockets (`HandleKind::WebSocket`, `CleanupDomain::Gameplay`):
    `MAX_OPEN_WS_PER_MOD = 4`, `MAX_WS_MESSAGE_BYTES = 256 KiB`,
    `MAX_WS_OUTBOUND_QUEUE = 64`.
  - Loopback UDP telemetry (`net.localhost` only): channel `<= 64` B, payload
    `<= 8192` B, `MAX_TELEMETRY_PER_SEC_PER_MOD = 120`.
- **Every resolved IP checked before connecting:** DNS resolution runs on the
  background worker and validates **every** returned `SocketAddr` before
  opening the TCP socket, preventing DNS-rebinding TOCTOU.
- **Blocked IP ranges under `net.http` (`is_non_public_ip`):**
  - **IPv4:** `0.0.0.0/8` ("this network"; routes to localhost on Linux),
    `127.0.0.0/8` (loopback), `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`
    (RFC 1918 private LAN), `169.254.0.0/16` (link-local / cloud metadata),
    `100.64.0.0/10` (RFC 6598 CGNAT), `192.0.0.0/24` (IETF protocol
    assignments), `198.18.0.0/15` (benchmarking), `224.0.0.0/4` (multicast),
    `240.0.0.0/4` (reserved), and `255.255.255.255` (broadcast).
  - **IPv6:** `::1` (loopback), `::` (unspecified), `ff00::/8` (multicast),
    `fc00::/7` (ULA), `fe80::/10` (link-local), `fec0::/10` (deprecated
    site-local), `2001:db8::/32` (documentation), IPv4-mapped `::ffff:0:0/96`
    when the embedded IPv4 is non-public, IPv4-compatible `::/96` when the
    embedded IPv4 is non-public, IPv4-translated `::ffff:0:0:0/96`, 6to4
    `2002::/16`, NAT64 well-known `64:ff9b::/96` and local-use `64:ff9b:1::/48`,
    and Teredo `2001::/32`.

## 8. Pillar 6 (`world-builder-v04`, `world.build`): Streaming Worlds & `PlaceKey` Saves [design]

### Capability, Handles & Limits
- **Permission token:** `world.build` (`api = "0.4"`). Unlocks
  `nvforever:api/world-builder-v04@0.4.0`.
- **Owned handle kinds (`OwnedHandleRegistry`, `CleanupDomain::WorldBuilder`):**
  - `HandleKind::Worldspace` (`MAX_WORLDSPACES_PER_MOD = 16`)
  - `HandleKind::WorldCell` (`MAX_CELLS_PER_MOD = 256`, `<= 16` aliases/cell)
  - `HandleKind::StaticChunk` (`MAX_STATIC_CHUNKS_PER_MOD = 512`)
  - `HandleKind::Heightfield` (`MAX_HEIGHTFIELDS_PER_MOD = 128`, grid dim
    `<= 129`, `<= 16_641` samples, `MAX_HEIGHTFIELD_COLLISION_BYTES_PER_MOD = 32 MiB`)
  - `HandleKind::LightingVolume` (`MAX_LIGHTING_VOLUMES_PER_MOD = 128`)
- **Collision-free synthetic Rapier collider windows (`engine/nvforever/src/codemod_world_builder.rs`):**
  - Static chunk colliders: `V04_CHUNK_COLLIDER_BASE = 0xFE7F_F000` (2,048 slots: `0xFE7F_F000..0xFE7F_F800`)
  - Heightfield colliders: `V04_HEIGHTFIELD_COLLIDER_BASE = 0xFE7F_F800` (1,024 slots: `0xFE7F_F800..0xFE7F_FC00`)
  - Strictly above `0.3` sculpt colliders (`0xFE7F_E000..0xFE7F_F000`), below
    `RIG_PROXY_COLLIDER_BASE` (`0xFE7F_FC00..0xFE7F_FE00`) and
    `CODEMOD_RADIO_SYNTH_START` (`0xFE7F_FE00..0xFE80_0000`), and strictly below
    `LAMBDA_BASE` (`0xFE80_0000`).
- **Save-only `PlaceKey` persistence (no co-op sync in 0.4):**
  - `PlaceKey` (`PLACE_KEY_WIRE_VERSION = 1`: `mod_id`, `world_key`,
    `cell_key`, optional `chunk_key`) is read via `current-place()` and
    persisted strictly in NVForever's own save under the reserved
    `CodeModSaveState` record `__nvf_world_v04__` / `place_v1`.
  - Co-op `PlaceKey` replication is **not** part of this feature; if added in
    the future it will require its own negotiated `features/*.wire` entry in
    `nvf-coop`.
- **WIT surface (`world-builder-v04`):** `define-worldspace`, `define-cell`,
  `register-static-chunk`, `register-heightfield`, `register-lighting-volume`,
  `current-place`.

## 9. Pillar 7 (`vfx-render-v04`): Prop Batches, Reflection Probes & Texture Caps [design]

- **Permission tokens:**
  - `spawn-static-batch`: `vfx.draw` (`HandleKind::StaticBatch`,
    `CleanupDomain::Render`, `MAX_STATIC_BATCHES_PER_MOD = 128`,
    `MAX_STATIC_BATCH_INSTANCES = 2048`).
  - `register-reflection-probe`: `render.material`
    (`HandleKind::ReflectionProbe`, `CleanupDomain::Render`,
    `MAX_REFLECTION_PROBES_PER_MOD = 64`), wired into `reflection_sky`.
  - `texture-capabilities`: allowed with any of `assets.preload`, `vfx.draw`,
    or `render.material`; reports live GPU format support (`bc7`, `astc`,
    `etc2`, `ktx2`, `dds`, `max-texture-dim`).
- **glTF texture & DevTools extensions:** `codemod_gltf` adds bounded decoding
  for uncompressed RGBA8 KTX2 (`R8G8B8A8_UNORM` / `R8G8B8A8_SRGB`, rejecting
  supercompressed BasisU cleanly) and DDS images within `CodeModAssetBudget`;
  `texture-capabilities().ktx2` reports `false` when BasisU GPU transcoding is
  not present so mods never misdetect compressed KTX2 support. DevTools hot
  reload integrates cleanly with `0.4` resources.

## 10. Pillar 8 (`anim-ik-v04`): Rig NavGraph Locomotion & Joint Hit Proxies [design]

- **Permission tokens:**
  - `move-rig-to-navmesh`, `stop-rig-locomotion`: `anim.rig`. Drives skinned
    `.glb` rigs along generation-tagged `NavGraph` paths with bounded replans
    (`MAX_RIG_REPLANS = 16`).
  - `attach-rig-proxy`: `anim.rig` or `combat.vats` (`HandleKind::RigHitProxy`,
    `CleanupDomain::Animation`, `MAX_RIG_PROXIES_PER_MOD = 128`,
    `MAX_RIG_PROXIES_PER_RIG = 16`). Attaches box/capsule hit proxies to rig
    joints using synthetic Rapier collider IDs in
    `RIG_PROXY_COLLIDER_BASE = 0xFE7F_FC00..0xFE7F_FE00` (512 slots), wired
    into combat hit detection and (when `vats-part: true`) VATS weak-point
    targeting.

## 11. Pillar 9 (`dialogue.scene` / `dialogue-v04`): Modal Dialogue Scenes [design]

- **Permission token:** `dialogue.scene` (`api = "0.4"`).
  - Approval label: `"Opens custom modal dialogue scenes and choice wheels"`.
  - Unlocks `nvforever:api/dialogue-v04@0.4.0`.
- **Owned handle kind:** `HandleKind::DialogueScene` (`CleanupDomain::Dialogue`,
  `MAX_DIALOGUE_SCENES_PER_MOD = 4`).
- **Validation & UI bounds:** `<= MAX_DIALOGUE_LINES` (`16`) lines per stage
  (`<= 1024` B each), `<= MAX_DIALOGUE_CHOICES` (`12`) choices per stage
  (`<= 256` B label each), `list-layout` or `wheel-layout`, optional `0.3.1`
  voice asset (`AnchoredDir`-confined `.ogg`/`.wav`) + actor lip-sync cue.
- **Modal lease cleanup:** Opening a scene with `modal-input: true` acquires a
  modal input lease; closing via choice selection, `close-dialogue-scene`,
  `Esc` (when `allow-escape: true`), interruption, or `OwnerRetired` always
  releases the lease cleanly and emits `events-v04::dialogue-closed`.
- **WIT surface (`dialogue-v04`):** `open-dialogue-scene`,
  `set-dialogue-stage`, `close-dialogue-scene`.

## 11a. `content-v04`: what a registered perk still lacked (#6540) [design]

- **Permission token:** `content.define`, the 0.2 token; no new permission.
  Unlocks `nvforever:api/content-v04@0.4.0`.
- **WIT surface:** `define-perk-v04(spec: perk-def, extras: perk-extras)`. It takes
  0.2's `perk-def` unchanged and runs 0.2's `define-perk` path (stage, quota of 256
  runtime forms, `(mod id, key)` identity, `runtime_forms_v1`), so a mod may move from
  one call to the other without its perk changing id.
- **Why a second function:** 0.2 is released, and a WIT record cannot grow a field
  without breaking compiled guests.
- **`perk-extras`:** `icon` (a relative `.dds` path under the game's `textures\`
  folder, at most 260 bytes, no drive and no `..`: a mod ships no picture this way, it
  names one the game's files or a texture mod provide), `requirements` (at most 8,
  each "permanent actor value `actor-value` ≥ `at-least`", written into the game's data
  as the masters write a perk requirement, GetPermanentActorValue ≥ n on the subject),
  `coop-only`.
- **Engine:** `engine/nvf-codemods/src/codemod_p2c.rs` `runtime_perk_def` builds the
  game's `PerkDef`; `GameData::perk_coop_only` is the mark the level-up list
  (`PerkSheet::of_player`) and the perk lists (ITR's GetAllPerks) read. With no mod
  using it nothing changes: the mark lives in the runtime overlay behind its flag.
- **Not here yet:** effects (entry points), and ids that agree between co-op players
  (#6540). Text in the chosen language is `lang-v04` (§11d).

## 11b. `coop-revive-v04`: what a co-op revive tells a mod, and the item it uses (#9740) [design]

Owner ruling 2026-12-23: the co-op perks Healing Hands and Quack Surgeon leave the
engine for the one code mod in the official source, and co-op does not rely on them.
The engine keeps its two perk records until that mod can be installed (#9750).
The engine's revive is a plain Stimpak revive. This section is what that mod needs
from the engine to do what the two perks say. Built as designed below (#9740); the
mod itself is not written yet.

**The revive today** (`engine/nvforever/src/coop.rs`, `coop/revive.rs`,
`engine/nvf-play/src/coop_mates.rs`):

1. While another player is down, the reviver's game picks what a revive would use
   (`ReviveKit`: a carried Stimpak) and the crosshair names it.
2. Activate on the body sends the revive; the host checks it (the player down, the
   reviver at the body) and the downed player's game takes it and gets the player up.
3. That game answers; on "getting up" the reviver's game uses the item and says so.

The message has a `perks` byte, always 0 today: neither perk does anything in the
engine as it is on main.

**What the perks need**

| Perk | Needs | Whose game |
|---|---|---|
| Quack Surgeon: a drink in place of a Stimpak | to choose the item of step 1 | the reviver's |
| Healing Hands: the revived player's rads go to 0 | to know a revive took, on both sides, and to act on the revived player | the reviver's knows the perk, the revived player's has the rads |

**API** (0.4 line; no new permission; one new optional export):

- `interface coop-revive-v04`: `set-revive-item` is gated by `game.write` (it changes
  which item a revive uses up), `downed-peers` by `game.read`:
  - `set-revive-item(item: option<form-id>) -> result<_, error>`: this player's next
    revives use `item` instead of the engine's choice; `none` takes the claim back.
    One claim per mod, the last mod in load order with a claim wins, and the claim goes
    when its mod is retired. The engine checks it where it picks the item, each time: the
    item must be an ingestible (ALCH) the player carries, else the engine's own choice
    (a Stimpak, or nothing) stands. The crosshair names whatever was picked.
  - `downed-peers() -> list<u32>`: the co-op players who are down now (`coop-net`'s
    peer ids), so a mod started in the middle of a session is not blind.
- Four events, under `events`, through the interface's own `subscribe(kind)` and an
  optional export `on-coop-revive-event(e)`:
  - `player-downed { peer-id }` and `player-up { peer-id }`: another player went down
    or got up (as this game sees it).
  - `revive-given { target-peer, item }`: on the reviver's game, when the downed
    player's game answered "getting up" and the item was used.
  - `revived { by-peer }`: on the revived player's game, as it gets up.
- **Why not `events-v04`:** a case added to the `event-v04` variant changes the type of
  `on-event-v04`, and every 0.4 mod compiled before it then fails to load ("expected
  variant of 16 cases, found 12"; the first build of this did exactly that to the
  test mods). A new optional export breaks nothing: a mod without it is not called.
- **Why a claim and not a hook:** the only hook export is 0.1's `on-hook`, whose list
  of hooks is frozen with 0.1. A claim costs nothing per frame (the pick runs every
  frame while a player is down, `coop_mates::revive_kit`), and the engine keeps the
  last word on what is a valid item.

**How the mod uses it**

- *Quack Surgeon:* on `player-downed` (and while `downed-peers` is not empty, on
  its own tick, cheaply), if the player has the perk, find the carried drink of least
  worth (`inventory`, `forms`) and `set-revive-item` it; with no drink or no perk,
  `set-revive-item(none)`.
- *Healing Hands:* on `revive-given`, if the player has the perk, send the target
  a `coop-net` message. The target's copy of the mod acts on it only if it comes from
  the peer its own `revived` named, within a few seconds of it, and then sets the
  player's rads to 0 (`actors`). A message with no matching revive does nothing, so a
  player cannot clear another's rads at will. Both players need the mod; with one
  side missing it, the revive is the plain one.

**Engine side**

- Dispatch only to mods that subscribed, and read the claim only where the item is
  picked: with no mod using it, the revive, the messages between games and frame time
  are as they are now.
- The `perks` byte of the revive message stays on the wire, always 0, so the co-op
  version does not change.
- Bridges beside the subsystem: `engine/nvforever/src/coop/` for the events,
  `engine/nvf-play/src/coop_mates.rs` for the claim; the claim is cleared on save
  load, restart and when the session ends.

**Ruled 2026-12-23 (owner):** the revived player's game takes an effect another
player's mod asks for right after a revive by that player, and `game.write` gates the
item claim.

**Where it is:** the claim and the list of downed players live in the registry bridge
(`engine/nvf-codemods/src/codemod_p2c.rs` `revive_item_claim`, `set_coop_downed_peers`; a
`Phase2cCommand::SetReviveItem`, so a claim is retired with its mod);
`coop_mates::revive_item_with_claim` is the one place the claim is read;
`engine/nvforever/src/coop/codemod_revive.rs` sends the events
(`Host::dispatch_coop_revive_event`). No mod owns one: every mod subscribed to its kind
gets it.

## 11c. What lighting campfires needs as a mod (#9732) [design]

Lighting a cold campfire (docs/design/campfires.md; `crates/fnv-game/src/campfire.rs`,
`engine/nvf-play/src/campfire.rs`) is NVForever's own and moves into the "NVForever
Extras" mod (owner rulings 2026-12-22 and 2026-12-23). The feature is small: under the
crosshair, a campfire with no fire at it gets a second action, and that action places a
fire and a light.

**What a mod can do today**

| The feature needs | API today |
|---|---|
| the reference under the crosshair | `events-v02` `crosshair-target` |
| its base, the base's Editor ID and type | `refs.base`, `forms.editor-id`, `forms.form-type` |
| to place the fire and the light so they are saved | `refs.place-at` (a real PlaceAtMe) |
| its own switch | `config` |

**What it cannot do today** (each checked in the code)

1. **A second action beside the original one.** `dialogue-audio.register-activator-prompt`
   replaces the object's activation (`activate.rs` returns before the normal path), so it
   would take the recipe menu away. The engine's own prompt with two actions
   (`reticle.rs` `Prompt::second`) is only reachable from `campfire.rs`.
2. **Whether a fire already burns there.** The rule reads every enabled reference in the
   campfire's cell within 150 units. `spatial-query.refs-in-radius` only knows references
   with a physics body (`codemod_p2b.rs` `collect_loaded_candidates`): a placed light has
   none, so the 44 campfires the game ships lit would look cold to a mod.
3. **Whether a base is a campfire.** The rule is "an activator whose script names the
   recipe category `CampfireRecipes`", so that another plugin's campfires count. A mod
   cannot read what a script names; it could only list the five base game Editor IDs.

**Proposed API** (0.4 line, existing permissions, one new optional export)

- `interface second-action-v04`, gated by `input.bind`:
  - `set-second-action(target: ref-id, word: string, activate-word: option<string>)`:
    while `target` is under the crosshair the prompt shows the original action (its word
    replaced by `activate-word` when given) and a second one, `word`, on the Ready Item
    control as the player bound it. One claim per mod, for one reference; a new call
    replaces it; the last mod in load order wins a contested reference; it goes with its
    mod.
  - `clear-second-action()`.
  - optional export `on-second-action(target: ref-id)`: Ready Item was pressed on the
    claimed reference. That frame the press does not draw, reload or holster the weapon,
    and nothing is sent while a script holds the player's movement, as for Activate.
- `interface world-read-v04`, gated by `game.read`:
  - `refs-near(of: ref-id, radius: f32, form-types: list<string>, max-count: u32) ->
    list<ref-id>`: the enabled, not deleted references in `of`'s cell within `radius` of
    it, placed or created, with or without a physics body, nearest first (radius at most
    4096, at most 256 results).
  - `script-forms(base: form-id) -> list<form-id>`: the forms the base's script names
    (its SCRO list), at most 256; empty with no script.

With these the mod does the whole rule itself: campfire = `CampfireRecipes` among
`script-forms(base)`; burning = a LIGH, or an MSTT whose `forms.model-path` contains
"fire", among `refs-near(campfire, 150, ["LIGH", "MSTT"], …)`; lighting = two
`refs.place-at`.

**What stays in the engine:** the prompt with two actions as a drawing (`reticle.rs`),
and drawing what a script creates (lights that shed light, flames from add-on nodes),
which is not behind the switch and is a fix towards the original (campfires.md, "The
switch").

**What goes:** `fnv-game`'s `campfire.rs`, `nvf-play`'s `campfire.rs`, the
`light-campfires` row and `Game::light_campfires`. Fires lit before the move are created
references in the save and stay.

**Ruled 2026-12-23 (owner):** `input.bind` gates the second action, and it sits on
Ready Item only.

**Built** (the API; the mod's campfire code and taking the engine's out follow):
`crates/fnv-game/src/world_read.rs` (the two reads, on the live game: async host
functions like 0.1's `forms` and `refs`); the claim in the registry bridge
(`Phase2cCommand::SetSecondAction`, `Phase2cBridge::second_action_for`, retired with
its mod); `engine/nvf-play/src/codemod_second_action.rs` takes the press and calls the
mod (`Host::dispatch_second_action`); `reticle.rs` `Prompt::with_mod_second` shows it.
Where the engine's own second action stands (a cold campfire with the `light-campfires`
row on) it keeps the prompt and the press, so the two never show at once.

## 11d. `lang-v04`: a mod's own words in the chosen language (#6540) [design]

- **Why:** the perks and the campfire words NVForever moved into a mod were shown in the
  chosen language as the engine's own (`fnv_util::words::tr`, `lang/*.toml`).
  A mod had no such thing, so moving them would have made them English only.
- **Files:** `assets/lang/<id>.toml` in the package, in the form of NVForever's own
  `lang/` files (`[words]`, `"English" = "translation"`). Under `assets/` because that
  folder is already packaged (`fnvtool codemod package`, the catalog generator) and
  read confined to the package (`Package::read_asset`); nothing in the tools changes.
- **API:** `language() -> string` and `translate(text) -> string`. No permission: a mod
  reads only its own package. Ungated in the capability tables (`V04_UNGATED`).
- **Host:** `Host::set_language` (nvf-codemods gives `fnv_util::words::language()` when it
  makes the host); the words are read once per mod at load (`crate::lang`,
  `Package::lang_words`) and kept with its config state. English reads no file.
- **Limits:** 256 KiB a file, 4096 lines, 2048 bytes a side; a file that is not a words
  table is logged and not read.
- **Not done:** the language is taken when the session starts; a change in the settings
  reaches a mod at the next game start.

## 11e. `split-premades-v04`: split screen's premade characters as data (#9735) [design]

- **What was content:** the four characters (names, S.P.E.C.I.A.L., tags, trait) in
  `crates/fnv-game/src/split_premade.rs`. They are to become a mod's (owner rulings
  2026-12-22 and 2026-12-23). Until that mod can be installed the engine keeps its four
  and offers the registered ones beside them (`split_premade::offered`): one with the
  name of one of the four stands in its place, so the mod that registers the four
  offers none twice.
- **What stays the engine's:** building player 2's saves from player 1's newest save
  (`engine/nvforever/src/split.rs`), the start kit and Doc Mitchell's opening done. These
  follow the game's own opening and its data, and no code-mod API writes a save.
- **API:** `register-premade(spec)` under `content.define`. The host checks the shape,
  and `fnv_game::split_premade::well_formed` what it is worth as a character (a name a
  save may carry, three different skills, a S.P.E.C.I.A.L. that adds up).
- **Path:** `Phase2cCommand::RegisterPremade` → the registry bridge (at most 8, the same
  name again replaces the first, retired with its mod) → `Game::split_premades` on the
  next sync → `split.rs` `premade_saves`.
- **With no mod registering any:** player 2's load list is as it was, the four and
  "Current character" (a copy of player 1's).

## 11f. `actor-control-v04`: knocking an actor down and holding it (#7405) [design]

- **Why:** the drinking contest's loser passes out: the player is laid down where it
  stands and held there until the contest is over. A mod had `physics-movement.
  set-ragdoll`, which refuses the player (`PhysState::codemod_set_ragdoll`).
- **API** (`game.write`): `knock-down(actor, shove) -> bool` and `set-held-down(actor,
  held)`. Both are what the engine's contest calls: `Game::knock_down` (an explosion's
  knockdown, so every rule of `can_knock_down` holds, god mode's tweak included) and a
  hold that reads as SetUnconscious's flag does (`RefExtra::set_unconscious`). They reach the live game: async
  host functions, like 0.1's `actors`.
- **Ended with the mod:** the registry bridge keeps who holds whom
  (`Phase2cCommand::SetHeldDown`, at most 32 a mod) and sets it on its next sync
  (`Game::set_codemod_hold`), so a call that traps holds no one and a mod ends only its
  own hold. The hold is a flag of its own (`RefExtra::codemod_held`), not written to
  saves, beside `RefExtra::unconscious`: the drinking contest, a co-op host's state or a
  resurrection change that one meanwhile, and nothing has to be put back at the end.
- **Not here:** seating an actor on a given chair (arm wrestling) and created references
  under a key every co-op machine agrees on (both contests in co-op).

## 11g. `screen-v04`: the screen's size (#7405) [design]

- **Why:** `render-ext.draw-circle` places its centre as a fraction of the screen and
  takes its radius in logical pixels, and no call told a mod how many pixels the screen
  has. The drinking contest draws a ball inside a ring: the ball's distance from the
  centre is a share of the ring's radius, so it needs both units.
- **API** (`ui.overlay`): `size() -> option<screen-size { width, height }>`, logical
  pixels. The engine's HUD system publishes the window's size to the HUD bridge each frame
  (`Phase2b1Bridge::publish_screen_size`); a read only, nothing to undo, and
  nothing is published while no mod is loaded (the system returns before it).

## 12. `0.4` Gameplay Events (`events-v04`) & Luau Host [design]

Gated by `events` (`api = "0.4"`). Mods subscribe/unsubscribe via
`subscribe-v04` / `unsubscribe-v04` and receive deliveries on `on-event-v04`:
- `radio-track-finished`, `radio-quest-news`
- `vats-part-hit`, `vats-part-destroyed`
- `cutscene-finished`
- `prop-stage-changed`, `prop-fractured`
- `net-http-response`, `net-ws-message`, `net-ws-closed`
- `dialogue-choice`, `dialogue-closed`

The bundled Luau script host (`crates/fnv-codemod/assets/luau_host.wasm`)
implements all `0.1`–`0.3.1` modules (including `coop_net`) plus all non-motion
`0.4` modules (`radio_audio`, `combat_vats`, `camera_cinematic`,
`world_destruct`, `procedural_gfx`, `external_bridge`, `world_builder_v04`,
`vfx_render_v04`, `anim_ik_v04`, `dialogue_v04`, `forms_v04`, `content_v04`,
`coop_revive_v04`, `second_action_v04`, `world_read_v04`, `lang_v04`,
`split_premades_v04`, `actor_control_v04`, `screen_v04`, `events_v04`). The following
0.4 interfaces extend existing Luau tables.

- `light-input` (`input.bind`) exposes `input.take_light_toggle`.
- `container-rules` (`game.write`) exposes `inventory.set_rules`.
- `water` (`game.read`) exposes `spatial.water_height`.
- `coop-players` (`net.sync`) exposes `coop_net.friendly_fire`.
- `crosshair` (`ui.overlay`) exposes `hud_overlay.crosshair`, `hud_overlay.color` and
  `hud_overlay.prompt`.

Motion-tier interfaces remain Wasm-only.
