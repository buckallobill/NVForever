--!strict
-- NVForever Code Mods Luau API Type Declarations (API 0.1 + API 0.2)
-- Point luau-lsp at this file (definitionFiles) for full autocomplete & typechecking.

export type FormId = number
-- Luau sends whole signed 32-bit values as int and other finite numbers as number.
-- Numeric script.call results use int only for a declared int return. Integers through ±2^53 are exact.
export type ScriptValue = nil | number | string | { form: FormId }

export type ParamKind = "int" | "number" | "form" | "ref" | "text" | "actor-value" | "any"

export type ScriptParam = {
    name: string,
    kind: ParamKind,
    optional: boolean?,
}

export type CallContext = {
    calling_ref: FormId?,
    self_ref: FormId?,
    unit: string,
}

export type EventKind =
    | "game-loaded"
    | "new-game"
    | "before-save"
    | "cell-attached"
    | "cell-detached"
    | "load-3d"
    | "unload-3d"
    | "equip"
    | "unequip"
    | "item-added"
    | "item-removed"
    | "hit"
    | "death"
    | "activate"
    | "combat-start"
    | "combat-end"
    | "quest-stage"
    | "menu-open"
    | "menu-close"
    | "message-box-answer"
    | "tick"

export type HookKind =
    | "damage"
    | "hit-chance"
    | "barter-price"
    | "xp-reward"
    | "loot-roll"
    | "fall-damage"

export type InventoryStack = {
    item: FormId,
    count: number,
}

export type ErrorCode =
    | "not-found"
    | "wrong-type"
    | "not-loaded"
    | "invalid-arg"
    | "denied"
    | "wrong-stage"
    | "failed"

export type HostError = {
    code: ErrorCode,
    message: string,
}

export type HandleKind =
    | "light"
    | "beam"
    | "rope"
    | "particle-emitter"
    | "decal"
    | "mesh-instance"
    | "sound"
    | "input-binding"
    | "tether"
    | "runtime-form"
    | "world-reference"
    | "leveled-list-injection"
    | "animation"
    | "attached-prop"
    | "ai-order"
    | "encounter-spawner"
    | "dialogue-tree"
    | "vehicle"
    | "vehicle-joint"

declare class OwnedHandle
end

declare log: {
    trace: (message: string) -> (),
    debug: (message: string) -> (),
    info: (message: string) -> (),
    warn: (message: string) -> (),
    error: (message: string) -> (),
}

declare random: {
    next_u32: () -> number,
    next_f32: () -> number,
}

declare storage: {
    get: (key: string) -> string?,
    set: (key: string, value: string) -> (),
    remove: (key: string) -> (),
}

declare config: {
    get_int: (key: string) -> number?,
    get_float: (key: string) -> number?,
    get_bool: (key: string) -> boolean?,
    get_text: (key: string) -> string?,
}

declare script: {
    register_function: (name: string, params: { ScriptParam }, returns: ParamKind) -> number,
    -- API 0.2 and newer. Calling gameplay functions requires game.write.
    -- Local player: GetDebugModeState (mode 0), IsAiming, GetIsActivationPromptShown,
    -- GetControl (control, optional device), GetKeyName (code), IsControlPressed (0..27).
    -- Actor: GetIsRagdolled, StopIdle. Host only: IsToldToWait, GetCoopLeader.
    -- Weapon: GetAttackDamage and GetWeaponNumProjectiles take { { form = weapon } }.
    call: (name: string, on_ref: FormId?, args: { ScriptValue }?) -> ScriptValue,
}

declare events: {
    subscribe: (kind: EventKind, subject: FormId?, form: FormId?) -> (),
    unsubscribe: (kind: EventKind, subject: FormId?, form: FormId?) -> (),
}

declare hooks: {
    register: (kind: HookKind) -> (),
}

declare ui: {
    show_message: (message: string) -> (),
    --- API 0.4. 1 to 8 buttons. Returns the box's id at once; the press comes to
    --- on_event as "message-box-answer" with that `id` and `answer`, the button counted
    --- from 0. It needs no subscription and no `events` permission.
    show_message_box: (message: string, buttons: { string }) -> number,
    --- API 0.4. A menu tile's trait by its path, such as "HUDMainMenu/Box/text".
    set_text: (path: string, value: string) -> (),
    --- API 0.4.
    set_float: (path: string, value: number) -> (),
    --- API 0.4.
    get_float: (path: string) -> number,
}

declare globals: {
    get: (id: FormId) -> number,
    set: (id: FormId, value: number) -> (),
}

declare quests: {
    stage: (id: FormId) -> number,
    is_stage_done: (id: FormId, stage: number) -> boolean,
    is_running: (id: FormId) -> boolean,
    variable: (id: FormId, name: string) -> ScriptValue,
    set_stage: (id: FormId, stage: number) -> (),
    set_variable: (id: FormId, name: string, value: ScriptValue) -> (),
    start: (id: FormId) -> (),
    stop: (id: FormId) -> (),
}

declare actors: {
    get_position: (actor: FormId) -> (Vec3?, HostError?),
    get_heading: (actor: FormId) -> (number?, HostError?),
    -- game.read (0.3.1+). Before placement this returns nil and a "not-found" error.
    get_equipped_weapon: (actor: FormId) -> (FormId?, HostError?),
    get_av: (id: FormId, av: string) -> number,
    get_base_av: (id: FormId, av: string) -> number,
    is_dead: (id: FormId) -> boolean,
    level: (id: FormId) -> number,
    race: (id: FormId) -> FormId,
    is_female: (id: FormId) -> boolean,
    faction_rank: (id: FormId, faction: FormId) -> number?,
    -- game.read. Your spawn's ref_id reports an empty list until placement.
    equipped: (id: FormId) -> { FormId },
    in_combat: (id: FormId) -> boolean,
    combat_target: (id: FormId) -> FormId?,
    set_av: (id: FormId, av: string, value: number) -> (),
    mod_av: (id: FormId, av: string, delta: number) -> (),
    damage_av: (id: FormId, av: string, value: number) -> (),
    restore_av: (id: FormId, av: string, value: number) -> (),
    -- game.write. Both calls accept your content.spawn_world_ref result's ref_id.
    -- Before placement, up to 64 changes run in order when the actor appears.
    equip: (id: FormId, item: FormId, silent: boolean?) -> (),
    unequip: (id: FormId, item: FormId, silent: boolean?) -> (),
    kill: (id: FormId, killer: FormId?) -> (),
    start_combat: (id: FormId, target: FormId) -> (),
}

-- `refs` (game.read; the moves game.write): the WIT `refs` interface. A reference or
-- actor's base form, place and state; ids `content.spawn_world_ref` gave work too.
declare refs: {
    base: (r: FormId) -> FormId,
    position: (r: FormId) -> Vec3,
    angle: (r: FormId) -> Vec3,
    cell: (r: FormId) -> FormId,
    is_disabled: (r: FormId) -> boolean,
    is_3d_loaded: (r: FormId) -> boolean,
    distance: (a: FormId, b: FormId) -> number,
    move_to: (r: FormId, target: FormId, offset: Vec3?) -> (),
    set_position: (r: FormId, p: Vec3) -> (),
    enable: (r: FormId, fade: boolean?) -> (),
    disable: (r: FormId, fade: boolean?) -> (),
    place_at: (base: FormId, at: FormId, count: number?) -> FormId,
    player: () -> FormId,
}

export type ContainerRules = {
    only: { { item: FormId, most: number?, text: string? } }?,
    text: string?,
    quest_text: string?,
    max_weight: number?,
    weight_text: string?,
}

declare inventory: {
    -- API 0.4, game.write. A live reference to this mod's container. nil clears its rules.
    -- Up to 32 changes per callback, including replacements and clears.
    set_rules: (container: FormId, rules: ContainerRules?) -> (boolean?, HostError?),
    count: (holder: FormId, item: FormId) -> number,
    items: (holder: FormId) -> { InventoryStack },
    add: (holder: FormId, item: FormId, count: number, silent: boolean?) -> (),
    remove: (holder: FormId, item: FormId, count: number, silent: boolean?) -> (),
}

declare forms: {
    resolve: (plugin: string, local_id: number) -> FormId,
    by_editor_id: (name: string) -> FormId?,
    value: (id: FormId) -> { form: FormId },
    --- API 0.3+, game.read.
    weight: (id: FormId) -> number?,
    -- "Quest Item", "Non-Playable", "Power Armor", "Weapon", "Armor"
    keywords_or_flags: (id: FormId) -> { string },
    --- API 0.4. The form's displayed name.
    name: (id: FormId) -> string?,
    --- API 0.4.
    editor_id: (id: FormId) -> string?,
    --- API 0.4. The record's four letters, such as "ARMO". Raises for an unknown form.
    form_type: (id: FormId) -> string,
}

export type BlendMode = "add" | "multiply" | "override"

export type LayerSpec = {
    name: string,
    priority: number?,
    weight: number?,
    mode: BlendMode?,
}

export type Rgb = { r: number, g: number, b: number }
export type Vec3 = { x: number, y: number, z: number }
export type Quat = { x: number, y: number, z: number, w: number }
export type Transform = { translation: Vec3, rotation: Quat?, scale: number? }

export type PrecipitationKind = "none" | "rain" | "snow" | "ash" | "sandstorm" | "rad-storm"

export type PrecipitationSpec = {
    kind: PrecipitationKind,
    density: number?,
    speed: number?,
    tint: Rgb?,
}

export type WeatherLayerPatch = {
    sky_zenith: Rgb?,
    sky_horizon: Rgb?,
    sky_lower: Rgb?,
    sun_color: Rgb?,
    sun_direction: Vec3?,
    ambient_color: Rgb?,
    ambient_intensity: number?,
    directional_color: Rgb?,
    directional_intensity: number?,
    rtgi_tint: Rgb?,
    rtgi_bounce_multiplier: number?,
    fog_start: number?,
    fog_end: number?,
    fog_density: number?,
    fog_color: Rgb?,
    cloud_speed: number?,
    cloud_coverage: number?,
    cloud_opacity: number?,
    cloud_tint: Rgb?,
    wind_vector: Vec3?,
    wind_turbulence: number?,
    precipitation: PrecipitationSpec?,
}

export type WeatherState = {
    current_weather_id: FormId?,
    outgoing_weather_id: FormId?,
    transition: number,
    effective_wind: Vec3,
    effective_fog_start: number,
    effective_fog_end: number,
    effective_fog_density: number,
    effective_cloud_coverage: number,
    effective_precipitation: PrecipitationKind,
    is_interior: boolean,
    is_underwater: boolean,
}

export type BeamAnchor = Vec3 | { world: Vec3 } | { actor: FormId, bone: string }
export type VfxAnchor = Vec3 | { world: Vec3 } | { actor: FormId, bone: string, local_offset: Vec3? }

export type BeamSpec = {
    start: BeamAnchor,
    ["end"]: BeamAnchor,
    width: number,
    color: Rgb?,
    alpha: number?,
    sag: number?,
    segments: number?,
    emissive: boolean?,
}

export type LightKind = "point" | "spot"

export type LightSpec = {
    kind: LightKind?,
    anchor: VfxAnchor?,
    position: Vec3?,
    direction: Vec3?,
    color: Rgb?,
    intensity: number,
    radius: number,
    inner_angle: number?,
    outer_angle: number?,
    cast_shadows: boolean?,
    casts_shadows: boolean?,
    flicker_amplitude: number?,
    flicker_hz: number?,
}

export type ParticleEmitterSpec = {
    anchor: VfxAnchor?,
    position: Vec3?,
    velocity: Vec3?,
    spread_angle: number?,
    rate: number?,
    lifetime: number,
    size_start: number?,
    size_end: number?,
    color_start: Rgb?,
    color_end: Rgb?,
    alpha: number?,
    gravity: number?,
    texture: string?,
    burst_count: number?,
    additive: boolean?,
    emit_radius: number?,
}

export type DecalSpec = {
    position: Vec3,
    normal: Vec3,
    size: number,
    rotation: number?,
    color: Rgb?,
    alpha: number?,
    texture: string,
    lifetime_secs: number?,
}

export type PostProcessPatch = {
    vignette_intensity: number?,
    chromatic_aberration: number?,
    radial_blur_intensity: number?,
    grade_tint: Rgb?,
    saturation: number?,
    contrast: number?,
    night_vision_intensity: number?,
}

export type MeshInstanceSpec = {
    asset: string,
    transform: Transform,
    tint: Rgb?,
    visible: boolean?,
}

export type SoundSource = string | FormId | { asset: string } | { form: FormId } | { vfs_path: string }

export type InitialAudioDecision = {
    send: number?,
    no_reverb: boolean?,
    level_db: number?,
    muffle: number?,
    lowpass_hz: number?,
}

export type PlaySoundOptions = {
    category: string?,
    initial_decision: InitialAudioDecision?,
}

export type RayFilter = "sound" | "sight" | "static-only"
export type RaySegment = { from: Vec3, to: Vec3 }

export type MusicLayerSpec = {
    name: string,
    source: SoundSource,
    priority: number?,
    fade_secs: number?,
    loop_audio: boolean?,
    volume: number?,
}

-- API 0.2 only (nil when manifest declares api = "0.1")
declare mod_scope: {
    clear_layer: (name: string) -> (boolean?, HostError?),
    release_handle: (handle: OwnedHandle) -> (boolean?, HostError?),
    handle: (token: number, kind: HandleKind) -> OwnedHandle,
    token: (handle: OwnedHandle) -> number,
    kind: (handle: OwnedHandle) -> HandleKind,
}

export type SurfaceXY = { x: number, y: number }
export type SurfaceWeatherLayer = {
    wetness: number?,
    rain: number?,
    height_influence: number?,
    diffuse_influence: number?,
    pooling: number?,
    accumulation: number?,
    evaporation: number?,
    absorption: number?,
    drainage: number?,
    snow: number?,
    dust: number?,
    mask_influence: number?,
    mask: string?,
    flood: boolean?,
    wind: SurfaceXY?,
    center: SurfaceXY?,
    radius: number?,
    velocity: SurfaceXY?,
    material: string?,
}
export type SurfaceWeatherSample = {
    wetness: number,
    pool: number,
    rain: number,
    exposure: number,
    mud: number,
    snow: number,
    dust: number,
    runoff: number,
    flood: number,
    track: number,
    wind: SurfaceXY,
}
declare surface_weather: {
    available: () -> boolean,
    set_layer: (name: string, patch: SurfaceWeatherLayer) -> (boolean?, HostError?),
    clear_layer: (name: string) -> (boolean?, HostError?),
    sample: (pos: SurfaceXY) -> (SurfaceWeatherSample?, HostError?),
    impulse: (pos: Vec3, radius: number, strength: number) -> (boolean?, HostError?),
}

declare weather: {
    set_layer: (spec: LayerSpec, patch: WeatherLayerPatch) -> (boolean?, HostError?),
    clear_layer: (name: string) -> (boolean?, HostError?),
    get_state: () -> (WeatherState?, HostError?),
    trigger_lightning: (pos: Vec3, intensity: number, color: Rgb) -> (boolean?, HostError?),
}

declare vfx: {
    draw_beam: (spec: BeamSpec) -> (boolean?, HostError?),
    set_rope: (handle: OwnedHandle?, spec: BeamSpec) -> (OwnedHandle?, HostError?),
    spawn_dynamic_light: (spec: LightSpec) -> (OwnedHandle?, HostError?),
    update_dynamic_light: (handle: OwnedHandle, spec: LightSpec) -> (boolean?, HostError?),
    update_light: (handle: OwnedHandle, spec: LightSpec) -> (boolean?, HostError?),
    spawn_particle_emitter: (spec: ParticleEmitterSpec) -> (OwnedHandle?, HostError?),
    update_particle_emitter: (handle: OwnedHandle, spec: ParticleEmitterSpec) -> (boolean?, HostError?),
    burst_particles: (spec: ParticleEmitterSpec) -> (boolean?, HostError?),
    -- API 0.3.1, vfx.draw. Absolute alpha, scale relative to spawn size, rotation in radians.
    update_decal: (handle: OwnedHandle, patch: { alpha: number?, scale: number?, position: Vec3?, rotation: number? }) -> (boolean?, HostError?),
    spawn_decal: (spec: DecalSpec) -> (OwnedHandle?, HostError?),
    set_post_process_layer: (spec: LayerSpec, patch: PostProcessPatch) -> (boolean?, HostError?),
    clear_post_process_layer: (name: string) -> (boolean?, HostError?),
    spawn_mesh_instance: (spec: MeshInstanceSpec) -> (OwnedHandle?, HostError?),
    update_mesh_instance: (handle: OwnedHandle, transform: Transform, visible: boolean) -> (boolean?, HostError?),
}

type AnimIkOwnedHandle = any

declare audio: {
    play_voice_with_lip: (rig: AnimIkOwnedHandle, spec: { audio: string, lip: string?, jaw: string?, channels: {[string]: string}?, fade_ms: number? }) -> (OwnedHandle?, HostError?),
    play_sound_2d: (source: SoundSource, volume: number?, pitch: number?, opts: PlaySoundOptions?) -> (OwnedHandle?, HostError?),
    play_sound_3d: (source: SoundSource, pos: Vec3, volume: number, pitch: number, min_dist: number, max_dist: number, opts: PlaySoundOptions?) -> (OwnedHandle?, HostError?),
    attach_sound_to_ref: (source: SoundSource, target: FormId, volume: number, pitch: number, min_dist: number, max_dist: number, loop_audio: boolean, opts: PlaySoundOptions?) -> (OwnedHandle?, HostError?),
    update_sound: (handle: OwnedHandle, volume: number, pitch: number, pos: Vec3?) -> (boolean?, HostError?),
    set_music_layer: (spec: MusicLayerSpec) -> (boolean?, HostError?),
    clear_music_layer: (name: string) -> (boolean?, HostError?),
    stop_sound: (handle: OwnedHandle) -> (boolean?, HostError?),
    is_playing: (handle: OwnedHandle) -> boolean,
    stop_sound_fade: (handle: OwnedHandle, fade_ms: number) -> (boolean?, HostError?),
}

export type SwingMode = "spring" | "pendulum"
export type FalloffMode = "linear" | "quadratic"
export type AxisKind = "move-x" | "move-y" | "look-x" | "look-y"
export type EventKindV02 =
    | "weapon-fire"
    | "projectile-hit"
    | "jump"
    | "reload"
    | "footstep"
    | "craft"
    | "lockpick"
    | "hack"
    | "crosshair-target"
    | "weather-tick"
    | "movement-tick"
    | "input-action"
    | "radial-select"
    | "custom-activate"
    | "terminal-choice"
    | "effect-tick"
    | "effect-end"
    -- events, only for the owner of the struck vehicle.
    | "vehicle-hit"
    | "vehicle-impact"
    | "vehicle-ai-arrived"
    | "vehicle-joint-broken"
    | "explosion"

-- events permission. One callback per local authoritative blast, in game units.
-- In co-op only host-simulated detonations count. Replayed effects never count.
export type ExplosionInfo = {
    point: Vec3,
    radius: number,
    damage: number, -- the explosion's own, before distance and armour
    force: number,
    weapon: FormId, -- 0 when there is none
    explosion: FormId,
    shooter: FormId, -- 0 when nobody
    shooter_key: string, -- the shooter for use as a table key
}

export type SweepHit = {
    point: Vec3,
    normal: Vec3,
    distance: number,
    hit_ref: FormId?,
    material: string?,
}

export type LedgeHit = {
    target_point: Vec3,
    surface_normal: Vec3,
    ledge_height: number,
}

export type GroundInfo = {
    grounded: boolean,
    slope_angle_deg: number,
    ground_distance: number,
    surface_material: string?,
    wall_contact_normal: Vec3?,
}

export type CameraLayerPatch = {
    local_offset: Vec3?,
    world_target: Vec3?,
    override_pos: Vec3?,
    look_at: Vec3?,
    lock_player_movement: boolean?,
    fov_offset: number?,
    fov_multiplier: number?,
    roll_deg: number?,
    trauma_shake: number?,
    orbit_distance: number?,
    pitch_min_deg: number?,
    pitch_max_deg: number?,
}

declare physics: {
    get_velocity: (r: FormId) -> (Vec3?, HostError?),
    set_velocity: (r: FormId, vel: Vec3) -> (boolean?, HostError?),
    add_impulse: (r: FormId, impulse: Vec3) -> (boolean?, HostError?),
    set_gravity_scale: (spec: LayerSpec, r: FormId, scale: number) -> (boolean?, HostError?),
    set_air_control: (spec: LayerSpec, scale: number) -> (boolean?, HostError?),
    set_speed_multiplier: (spec: LayerSpec, r: FormId, scale: number) -> (boolean?, HostError?),
    set_friction_scale: (spec: LayerSpec, r: FormId, scale: number) -> (boolean?, HostError?),
    set_air_drag: (spec: LayerSpec, r: FormId, drag: number, glide_lift: number) -> (boolean?, HostError?),
    set_time_scale: (spec: LayerSpec, world_scale: number, player_scale: number) -> (boolean?, HostError?),
    sweep_capsule: (from: Vec3, to: Vec3, radius: number, height: number) -> (SweepHit?, HostError?),
    find_ledge: (origin: Vec3, forward: Vec3, max_height: number, max_reach: number) -> (LedgeHit?, HostError?),
    ground_info: (r: FormId) -> (GroundInfo?, HostError?),
    attach_tether: (r: FormId, anchor_pos: Vec3, rest_length: number, stiffness: number, damping: number, mode: SwingMode?) -> (OwnedHandle?, HostError?),
    update_tether: (handle: OwnedHandle, anchor_pos: Vec3, rest_length: number) -> (boolean?, HostError?),
    detach_tether: (handle: OwnedHandle) -> (boolean?, HostError?),
    apply_radial_impulse: (origin: Vec3, radius: number, force: number, falloff: FalloffMode?, upward_lift: number?, affect_actors: boolean?) -> (number?, HostError?),
    set_ragdoll: (r: FormId, enabled: boolean) -> (boolean?, HostError?),
    grab_ref: (r: FormId, hold_point: Vec3, stiffness: number, damping: number) -> (OwnedHandle?, HostError?),
    update_grab: (handle: OwnedHandle, hold_point: Vec3) -> (boolean?, HostError?),
    release_grab: (handle: OwnedHandle, throw_impulse: Vec3?) -> (boolean?, HostError?),
}

declare input: {
    set_input_consumed: (name: string, consumed: boolean) -> (boolean?, HostError?),
    set_bind_consumed: (name: string, consumed: boolean) -> (boolean?, HostError?),
    -- input.bind: Escape and Esc both name the Escape key.
    -- input.bind. "control:Activate" follows keyboard and mouse remaps. Bind pads separately.
    register_action: (name: string, default_bind: string) -> (OwnedHandle?, HostError?),
    is_pressed: (name: string) -> boolean,
    just_pressed: (name: string) -> boolean,
    just_released: (name: string) -> boolean,
    axis: (kind: AxisKind) -> number,
    -- API 0.3, input.bind.
    -- Whether the controller is the device in use this frame (WIT pad-input.pad-active). "look-x"
    -- and "look-y" differ by device: the right stick, -1..1 with up positive, or the mouse's
    -- motion with down positive. False while the mod has no input (a menu, an unfocused window).
    pad_active: () -> boolean,
    -- Dead-zoned sticks (up positive) and analog triggers (0..1).
    pad_axis: (name: "left-x" | "left-y" | "right-x" | "right-y" | "left-trigger" | "right-trigger") -> number,
    -- input.bind: "prompt" hides this frame's prompt without taking Activate.
    -- "pause" holds the next frame's pause key (Escape or controller Start).
    -- The third press gets through when each gap is at most three real seconds.
    consume_control: (control_name: string) -> (boolean?, HostError?),
    -- With input.bind, call before the trigger press and renew each tick to block ordinary
    -- shots and throws in the next combat update. Earlier shots, melee and VATS are unaffected.
    -- A held trigger can fire on expiry. Equivalent to consume_control("gunfire").
    hold_fire: () -> (boolean?, HostError?),
    -- API 0.4, input.bind. Call each gameplay tick to take only the light decision.
    -- Returns fired, the active binding label and whether to prefix it with "Hold".
    take_light_toggle: () -> (boolean?, (string | HostError)?, boolean?),
    -- api 0.3.1 (`game-controls`): a game control by its INI name ("Activate", "Use"),
    -- through the player's own bindings. All false outside play.
    control_state: (name: string) -> (ControlState?, HostError?),
    set_control_blocked: (name: string, blocked: boolean) -> (boolean?, HostError?),
}

export type ControlState = { pressed: boolean, just_pressed: boolean, just_released: boolean }
export type MeleeStrikeSpec = { damage: number, reach: number?, delay: number? }
export type ViewMotionKey = { time: number, offset: Vec3, turn: Vec3 }
export type ViewMotionSpec = { keys: { ViewMotionKey }, settle: number? }

-- api 0.3.1 (`player-barrier`, `world.build`): upright walls only the player is stopped
-- by (actors, projectiles and rays pass), named by the mod's own keys.
declare player_barrier: {
    set_wall: (key: string, a: Vec3, b: Vec3, bottom: number, top: number) -> (boolean?, HostError?),
    remove_wall: (key: string) -> (boolean?, HostError?),
}

-- api 0.3.1 (`player-weapons`, `game.write`): the player swaps weapons as a hotkey does
-- (the weapon in hand put away, the item brought out).
declare player_weapons: {
    swap_to: (item: FormId) -> (boolean?, HostError?),
}

-- api 0.3.1 (`viewmodel`, `anim.play`): move the first-person weapon and arms through a
-- keyframed motion (offset in game units, view frame x right / y ahead / z up; turn in
-- degrees x pitch / y roll / z yaw), eased from rest through the keys and back to rest.
declare viewmodel: {
    play_motion: (spec: ViewMotionSpec) -> (boolean?, HostError?),
    stop_motions: () -> (boolean?, HostError?),
}

export type BodyVisibility = "inherit" | "hide-third-person" | "hide-all"

export type NodePose = { pos: Vec3, forward: Vec3, right: Vec3, up: Vec3 }
export type AimTarget = { crosshair_ref: FormId, crosshair_dist: number, crosshair_point: Vec3 }
export type PlayerView = {
    crosshair_ref: FormId?, crosshair_dist: number?, crosshair_point: Vec3?,
    eye: Vec3, forward: Vec3, right: Vec3, up: Vec3, fov_deg: number,
    is_aiming: boolean, aim_blend: number, weapon_drawn: boolean,
    weapon_form: number?, weapon_editor_id: string?, has_scope: boolean,
    scope_fov_deg: number?, sighting_node: NodePose?,
}
declare camera: {
    -- API 0.3.1, input.bind. Local right, forward, up. Blend is a weight in [0, 1].
    set_viewmodel_offset_layer: (key: string, spec: { offset: Vec3, rotation_deg: Vec3?, blend: number? }) -> (boolean?, HostError?),
    clear_viewmodel_offset_layer: (key: string) -> (boolean?, HostError?),
    add_camera_trauma: (intensity: number, duration_secs: number) -> (boolean?, HostError?),
    set_time_scale_layer: (key: string, scale: number, blend_secs: number) -> (boolean?, HostError?),
    -- API 0.3.1, game.read. Game coordinates, vertical camera FOV.
    player_view: () -> (PlayerView?, HostError?),
    -- API 0.3, script.functions and game.write. False or nil when the engine or a missing permission says no.
    set_pov: (view: "first" | "third") -> boolean,
    get_pov: () -> ("first" | "third")?,
    set_layer: (spec: LayerSpec, patch: CameraLayerPatch) -> (boolean?, HostError?),
    set_layer_with_body: (spec: LayerSpec, patch: CameraLayerPatch, visibility: BodyVisibility) -> (boolean?, HostError?),
    clear_layer: (name: string) -> (boolean?, HostError?),
}

declare input_camera: typeof(camera)

declare anim: {
    play: (r: FormId, asset_or_kf: string, layer: number?, blend_in: number?, speed: number?, loop_anim: boolean?) -> (OwnedHandle?, HostError?),
    stop: (handle: OwnedHandle, blend_out: number?) -> (boolean?, HostError?),
    attach_prop_to_bone: (r: FormId, bone_name: string, mesh_asset: string, local_transform: Transform, first_person: boolean?) -> (OwnedHandle?, HostError?),
}

declare animations: typeof(anim)
declare pipboy: { capture_input: (captured: boolean) -> (boolean?, HostError?) }
declare spatial: {
    aim_target: () -> (AimTarget?, HostError?),
    actors_in_radius: (pos: Vec3, radius: number, max_count: number?) -> ({ FormId }?, HostError?),
    refs_in_radius: (pos: Vec3, radius: number, form_types: { string }?, max_count: number?) -> ({ FormId }?, HostError?),
    find_navmesh_path: (from: Vec3, to: Vec3) -> ({ Vec3 }?, HostError?),
    sample_terrain_height: (x: number, y: number) -> number?,
    get_biome: (pos: Vec3) -> string?,
    raycast: (from: Vec3, to: Vec3) -> (SweepHit?, HostError?),
    raycast_batch: (rays: { RaySegment }, filter: RayFilter?) -> ({ SweepHit? }?, HostError?),
    -- The height of the surface of the water a point is in or over, nil where there is none
    -- (api 0.4, game.read). Dry ground in a cell that has water gets an answer too: compare it
    -- with the ground. Rays go through water.
    water_height: (pos: Vec3) -> (number?, HostError?),
}

declare events_v02: {
    subscribe: (kind: EventKindV02) -> (boolean?, HostError?),
    unsubscribe: (kind: EventKindV02) -> (boolean?, HostError?),
}

export type Rgba = { r: number, g: number, b: number, a: number? }
export type TextAlign = "left" | "center" | "right"
export type ScreenPoint = { x: number, y: number, depth: number, on_screen: boolean }
export type HudRectSpec = {
    x: number, y: number, w: number, h: number,
    fill: Rgba?, border_width: number?, border_color: Rgba?, z_order: number?, ttl_secs: number?,
}
export type HudBarSpec = {
    x: number, y: number, w: number, h: number, value: number,
    fill: Rgba?, bg: Rgba?, border_color: Rgba?, label: string?, z_order: number?, ttl_secs: number?,
}
export type HudTextSpec = {
    x: number, y: number, text: string, font_size: number?, color: Rgba?,
    align: TextAlign?, shadow: boolean?, z_order: number?, ttl_secs: number?,
}
export type HudIconSpec = {
    asset: string, x: number, y: number, w: number, h: number,
    tint: Rgba?, z_order: number?, ttl_secs: number?,
}
export type RadialEntry = { id: string, label: string, icon: string?, color: Rgba? }
export type RadialMenuSpec = {
    center_x: number?, center_y: number?, inner_radius: number?, outer_radius: number?,
    entries: { RadialEntry }, z_order: number?,
}
export type DamageKind = "ballistic" | "melee" | "explosion" | "projectile" | "fall" | "trap" | "other"
export type PreDamageEvent = {
    attacker: FormId?, target: FormId, base_damage: number, weapon: FormId?,
    damage_kind: DamageKind, is_critical: boolean, is_headshot: boolean, hit_pos: Vec3?,
    -- combat.write, only during on_pre_damage.
    blast_center: Vec3?, source_pos: Vec3?, victim_pos: Vec3?,
}
export type DamageDecision = {
    scale: number?, flat_delta: number?, cancel: boolean?, reflect_to_attacker: number?,
}
export type ProjectileSpec = {
    visual: FormId | string | { asset: string } | { form: FormId },
    origin: Vec3, direction: Vec3, speed: number?, gravity_scale: number?,
    homing_target: FormId?, homing_turn_rate: number?, max_bounces: number?,
    damage: number?, shooter: FormId?, impact_radius: number?, impact_color: Rgba?,
    lifetime_secs: number?,
}

export type HudStroke = { x: number, y: number, color: Rgba, width: number?, z_order: number?, ttl_secs: number? }
export type VanillaHudElement = "crosshair" | "compass" | "hp" | "ap" | "ammo" | "sneak"
export type PromptLine = { key: string?, hold: boolean?, action: string }
export type PromptSpec = {
    action: string, name: string?, key: string?, form: FormId?,
    weight: number?, value: number?, note: string?, grey: boolean?, lines: { PromptLine }?,
}
declare hud_overlay: {
    -- API 0.4, ui.overlay. Call each tick. Keys name your registered actions, nil uses Activate.
    prompt: (spec: PromptSpec) -> (boolean?, HostError?),
    set_vanilla_hud_hidden: (element: VanillaHudElement, hidden: boolean) -> (boolean?, HostError?),
    draw_image: (spec: HudIconSpec) -> (OwnedHandle?, HostError?),
    draw_line: (spec: HudStroke & { x2: number, y2: number }) -> (OwnedHandle?, HostError?),
    draw_circle: (spec: HudStroke & { radius: number }) -> (OwnedHandle?, HostError?),
    world_to_screen: (pos: Vec3) -> ScreenPoint?,
    draw_rect: (spec: HudRectSpec) -> (OwnedHandle?, HostError?),
    update_rect: (handle: OwnedHandle, spec: HudRectSpec) -> (boolean?, HostError?),
    draw_bar: (spec: HudBarSpec) -> (OwnedHandle?, HostError?),
    update_bar: (handle: OwnedHandle, spec: HudBarSpec) -> (boolean?, HostError?),
    draw_text: (spec: HudTextSpec) -> (OwnedHandle?, HostError?),
    update_text: (handle: OwnedHandle, spec: HudTextSpec) -> (boolean?, HostError?),
    draw_icon: (spec: HudIconSpec) -> (OwnedHandle?, HostError?),
    draw_radial_menu: (spec: RadialMenuSpec) -> (OwnedHandle?, HostError?),
    -- Whether the engine's crosshair shows, as last drawn (api 0.4, ui.overlay): false in
    -- menus, down true iron sights or a scope, and when the player has it off. A mod's own
    -- hide_crosshair does not count.
    crosshair: () -> ({ visible: boolean }?, HostError?),
    -- The colour the player has the HUD and the menus in now, 0 to 1 each (api 0.4,
    -- ui.overlay). The player may change it at any time: ask again when drawing.
    color: () -> (Rgb?, HostError?),
    -- Call it each frame the crosshair is to stay off, for a mark of the mod's own; the
    -- prompt stays. The same as input.consume_control("crosshair"), so it needs input.bind.
    hide_crosshair: () -> (boolean?, HostError?),
}

declare combat: {
    subscribe_pre_damage: () -> (boolean?, HostError?),
    unsubscribe_pre_damage: () -> (boolean?, HostError?),
    on_pre_damage: (cb: (event: PreDamageEvent) -> DamageDecision?) -> (boolean?, HostError?),
    spawn_projectile: (spec: ProjectileSpec) -> (OwnedHandle?, HostError?),
    -- api 0.3.1 (`player-melee`): the player strikes once, with no weapon, through the
    -- engine's own swing; every actor struck takes `damage` as a melee blow (a `hit` event).
    melee_strike: (spec: MeleeStrikeSpec) -> (boolean?, HostError?),
}

export type RuntimeFormResult = { handle: OwnedHandle, form_id: FormId }
export type SpawnedRefResult = { handle: OwnedHandle, ref_id: FormId }
export type MoveSpeed = "walk" | "jog" | "run"
export type DialogueCheck =
    | { kind: "skill", av: number, threshold: number }
    | { kind: "special", av: number, threshold: number }
    | { kind: "caps", amount: number }
export type DialogueChoice = { id: string, text: string, check: DialogueCheck?, goodbye: boolean? }
export type DialogueChoiceEvent = { npc: FormId, node_id: string, choice_id: string, check_passed: boolean }
export type DialogueResponse = {
    next_node_id: string?,
    text: string?,
    choices: { DialogueChoice }?,
    close: boolean?,
    audio_asset: string?,
    duration_secs: number?,
}

declare content: {
    define_weapon: (spec: { [string]: any }) -> (RuntimeFormResult?, HostError?),
    define_ammo: (spec: { [string]: any }) -> (RuntimeFormResult?, HostError?),
    define_armor: (spec: { [string]: any }) -> (RuntimeFormResult?, HostError?),
    define_consumable: (spec: { [string]: any }) -> (RuntimeFormResult?, HostError?),
    define_misc: (spec: { [string]: any }) -> (RuntimeFormResult?, HostError?),
    define_perk: (spec: { [string]: any }) -> (RuntimeFormResult?, HostError?),
    define_faction: (spec: { [string]: any }) -> (RuntimeFormResult?, HostError?),
    -- API 0.2+, content.define. face_from selects a loaded NPC base for appearance.
    -- With face_from, only NPC clones apply.
    -- With clone_from: `inventory` comes on top of the cloned actor's items. An item's
    -- `equip`, and `level` and `health`, are checked but not used yet.
    define_npc: (spec: { clone_from: FormId?, face_from: FormId?, [string]: any }) -> (RuntimeFormResult?, HostError?),
    define_world_object: (spec: { [string]: any }) -> (RuntimeFormResult?, HostError?),
    resolve_runtime_form: (key: string) -> FormId?,
    spawn_world_ref: (spec: { base: FormId, cell: FormId?, position: Vec3, rotation: Vec3?, scale: number? }) -> (SpawnedRefResult?, HostError?),
    inject_leveled_item: (list_id: FormId, item: FormId, level: number, count: number) -> (OwnedHandle?, HostError?),
    inject_leveled_actor: (list_id: FormId, actor_base: FormId, level: number, count: number) -> (OwnedHandle?, HostError?),
    patch_form_layer: (form: FormId, spec: LayerSpec, patch: { [string]: any }) -> (boolean?, HostError?),
    clear_form_layer: (name: string) -> (boolean?, HostError?),
}

declare ai_patrols: {
    order_follow: (actor: FormId, target: FormId, distance: number) -> (OwnedHandle?, HostError?),
    order_patrol: (actor: FormId, waypoints: { Vec3 }, loop_route: boolean, speed: MoveSpeed?, wait_secs: number) -> (OwnedHandle?, HostError?),
    order_guard: (actor: FormId, pos: Vec3, radius: number) -> (OwnedHandle?, HostError?),
    order_move_to: (actor: FormId, pos: Vec3, speed: MoveSpeed?) -> (OwnedHandle?, HostError?),
    order_sandbox: (actor: FormId, pos: Vec3, radius: number) -> (OwnedHandle?, HostError?),
    order_attack: (actor: FormId, target: FormId) -> (OwnedHandle?, HostError?),
    set_approach: (actor: FormId, ring: number) -> (boolean?, HostError?),
    clear_orders: (actor: FormId) -> (boolean?, HostError?),
    set_companion: (actor: FormId, enabled: boolean) -> (boolean?, HostError?),
    set_aggression: (spec: LayerSpec, actor: FormId, value: number) -> (boolean?, HostError?),
    set_confidence: (spec: LayerSpec, actor: FormId, value: number) -> (boolean?, HostError?),
    register_encounter_spawner: (spec: { name: string, center: Vec3, radius: number, actor_bases: { FormId }, max_alive: number?, respawn_secs: number? }) -> (OwnedHandle?, HostError?),
}
declare ai: typeof(ai_patrols)

-- dialogue.write: say_line and DialogueResponse audio_asset can have a sibling .lip.
declare dialogue_audio: {
    register_dialogue_root: (target: { actor_ref: FormId? , actor_base: FormId? }, node_id: string, greeting: string, choices: { DialogueChoice }) -> (OwnedHandle?, HostError?),
    open_dialogue: (npc: FormId, node_id: string) -> (boolean?, HostError?),
    register_activator_prompt: (target: { world_ref: FormId?, base_form: FormId? }, prompt_text: string, verb: string) -> (OwnedHandle?, HostError?),
    say_line: (actor: FormId, text: string, audio_asset: string?, duration_secs: number) -> (boolean?, HostError?),
}
declare dialogue: typeof(dialogue_audio)

-- API 0.2, game.read.
declare world: {
    find_refs: (spec: { base_ids: { FormId }, center: Vec3, radius: number, max: number? }) -> ({ { ref: FormId, base: FormId, pos: Vec3 } }?, HostError?),
}

declare quests_world: {
    -- content.define. New active objectives and completions use the game's quest notices.
    -- Stage or text changes alone are silent. Restoring a save does not replay notices.
    register_quest: (spec: { quest_key: string, title: string, description: string?, priority: number?, active: boolean? }) -> (OwnedHandle?, HostError?),
    set_quest_stage: (quest_key: string, stage: number, log_entry: string?) -> (boolean?, HostError?),
    set_quest_objective: (quest_key: string, obj_id: number, text: string, target: any, state: "active" | "completed" | "failed") -> (boolean?, HostError?),
    register_map_marker: (spec: { marker_key: string, worldspace: FormId, position: Vec3, name: string, icon_kind: number?, discovered: boolean?, fast_travel_enabled: boolean? }) -> (OwnedHandle?, HostError?),
}

declare rpg_economy: {
    define_recipe: (spec: { recipe_key: string, name: string, station: "workbench" | "campfire" | "reloading-bench", ingredients: { { item: FormId, count: number } }, output: { item: FormId, count: number }, required_skill: { av: number, level: number }?, required_perk: FormId? }) -> (OwnedHandle?, HostError?),
    register_vendor: (spec: { npc: FormId, stock: { { item: FormId, count: number } }, caps: number?, restock_hours: number? }) -> (OwnedHandle?, HostError?),
    open_barter: (npc: FormId) -> (boolean?, HostError?),
    define_note: (spec: { note_key: string, title: string, text: string?, audio_asset: string? }) -> (OwnedHandle?, HostError?),
    open_terminal: (spec: { page_id: string, title: string, header: string?, body: string?, entries: { { id: string, label: string, locked_label: string?, enabled: boolean? } } }) -> (OwnedHandle?, HostError?),
    close_terminal: (handle: OwnedHandle) -> (boolean?, HostError?),
}

declare status_effects: {
    define_effect: (spec: { effect_key: string, name: string, category: "buff" | "debuff" | "chem" | "disease", icon: string?, tint: number?, modifiers: { { av: number, delta: number } }, tick_interval_secs: number? }) -> (OwnedHandle?, HostError?),
    apply_effect: (actor: FormId, effect_key: string, duration_secs: number, magnitude: number?) -> (boolean?, HostError?),
    clear_effect: (actor: FormId, effect_key: string) -> (boolean?, HostError?),
}

declare vehicles: {
    define_vehicle: (spec: {
        vehicle_key: string,
        name: string,
        asset: string,
        drive_kind: "wheeled" | "bike" | "hover-boat" | "vtol-aircraft",
        mass: number,
        half_extents: Vec3,
        com_offset: Vec3?,
        wheels: { { mount: Vec3, radius: number, travel: number, stiffness: number, damping: number, steerable: boolean, driven: boolean, max_steer_rad: number, grip: number } },
        seats: { { role: "driver" | "passenger" | "gunner", local_pos: Vec3, exit_offset: Vec3 } },
        trunk_capacity: number?,
        tuning: { engine_force: number?, brake_force: number?, max_speed_units: number?, anti_roll: number?, bike_lean_max_rad: number?, hover_height: number?, buoyancy_strength: number?, vtol_lift_force: number?, vtol_torque: number?, linear_drag: number?, angular_drag: number? }?,
    }) -> (boolean?, HostError?),
    spawn_vehicle: (vehicle_key: string, pos: Vec3, rot: { x: number, y: number, z: number, w: number }?) -> (OwnedHandle?, HostError?),
    -- API 0.4, vehicles.control. Pass {} to clear.
    -- Weapon rays only. Scripted projectiles use ordinary collision geometry.
    set_shot_boxes: ((vehicle_key: string, boxes: { { center: Vec3, half_extents: Vec3 } }) -> (boolean?, HostError?))?,
    -- vehicles.control. Power and pass-through writes require host authority.
    set_pass_through: ((handle: OwnedHandle, refs: { FormId }) -> (boolean?, HostError?))?,
    set_power_limit: (handle: OwnedHandle, limit: number) -> (boolean?, HostError?),
    get_power_limit: (handle: OwnedHandle) -> (number?, HostError?),
    set_model_transform: (vehicle_key: string, transform: { scale: number?, forward: ("+x" | "-x" | "+z" | "-z")? }) -> (boolean?, HostError?),
    set_use_prompt: (handle: OwnedHandle, prompt: "default" | "none" | { label: string }) -> (boolean?, HostError?),
    -- API 0.4 only, positive right.
    get_steering: ((handle: OwnedHandle) -> (number?, HostError?))?,
    set_controls: (handle: OwnedHandle, controls: { throttle: number?, steer: number?, brake: number?, handbrake: boolean?, pitch: number?, roll: number?, lift: number? }) -> (boolean?, HostError?),
    apply_force: (handle: OwnedHandle, force: Vec3, local_point: Vec3?) -> (boolean?, HostError?),
    apply_torque: (handle: OwnedHandle, torque: Vec3) -> (boolean?, HostError?),
    set_part_transform: (handle: OwnedHandle, part_name: string, local_pos: Vec3?, local_rot: { x: number, y: number, z: number, w: number }?, local_scale: Vec3?) -> (boolean?, HostError?),
    mount_actor: (handle: OwnedHandle, seat_index: number, actor: FormId) -> (boolean?, HostError?),
    dismount_actor: (handle: OwnedHandle, actor: FormId) -> (boolean?, HostError?),
    open_vehicle_trunk: (handle: OwnedHandle) -> (boolean?, HostError?),
    -- Pass true to include the vehicle and wheel surfaces.
    get_vehicle_state: (handle: OwnedHandle, surfaces: boolean?) -> ({ pos: Vec3, rot: { x: number, y: number, z: number, w: number }, linear_vel: Vec3, angular_vel: Vec3, speed_kmh: number, rpm: number, altitude: number, submerged: number, surface: string?, wheels: { { grounded: boolean, surface: string?, slip: number, travel: number, contact_pos: Vec3, spin_rad: number } } }?, HostError?),
    ai_drive_to: (handle: OwnedHandle, spec: {
        waypoints: { Vec3 },
        max_speed: number?,
        loop_route: boolean?,
        arrival_radius: number?,
        cruise_altitude: number?,
    }) -> (boolean?, HostError?),
    clear_ai_drive: (handle: OwnedHandle) -> (boolean?, HostError?),
    attach_vehicle_joint: (spec: {
        kind: "hitch" | "tow-chain" | "winch",
        vehicle_a: OwnedHandle,
        vehicle_b: OwnedHandle?,
        world_ref: FormId?,
        anchor_a: Vec3?,
        anchor_b: Vec3?,
        rest_length: number?,
        break_force: number?,
        winch_speed: number?,
    }) -> (OwnedHandle?, HostError?),
    detach_vehicle_joint: (handle: OwnedHandle) -> (boolean?, HostError?),
    set_winch_length: (handle: OwnedHandle, rest_length: number) -> (boolean?, HostError?),
}

--- API 0.3 Pillar 1 (net.sync / events): Co-op & Multiplayer Mod Sync ---
declare class NetOwnedHandle end

type ModSyncStatus = "matching" | "missing" | "version-mismatch"
type ReplicatedEntityKind = "weather" | "quest" | "vehicle" | "prop" | "custom"
type EventKindV03 =
    | "net-message"
    | "replicated-state-changed"
    | "replicated-entity-updated"
    | "peer-joined"
    | "peer-left"
    | "portal-traversed"
    | "interop-topic"
    | "ui-menu"
    | "sim-agent-tick"
    | "sim-agent-materialized"
    | "sim-agent-dematerialized"

type PeerInfo = {
    peer_id: number,
    name: string,
    is_host: boolean,
    ping_ms: number,
}

type ModSyncEntry = {
    peer_id: number,
    mod_id: string,
    version: string,
    sha256: string,
    status: ModSyncStatus,
}

type LobbyStatus = {
    connected: boolean,
    is_host: boolean,
    local_peer_id: number,
    peers: { PeerInfo },
    mod_sync: { ModSyncEntry },
}

type ReplicatedEntitySpec = {
    entity_key: string,
    kind: ReplicatedEntityKind,
    pos: Vec3,
    rot: { x: number, y: number, z: number, w: number },
    vel: Vec3?,
    meta: string?,
}

type ReplicatedEntityState = {
    entity_key: string,
    owner_mod: string,
    kind: ReplicatedEntityKind,
    pos: Vec3,
    rot: { x: number, y: number, z: number, w: number },
    vel: Vec3,
    meta: string,
    seq: number,
}

declare coop_net: {
    -- API 0.4, net.sync.
    friendly_fire: (() -> (boolean?, HostError?))?,
    get_lobby_status: () -> LobbyStatus,
    send_to_peer: (peer_id: number, channel: string, payload: string, reliable: boolean) -> (boolean?, HostError?),
    send_to_host: (channel: string, payload: string, reliable: boolean) -> (boolean?, HostError?),
    broadcast: (channel: string, payload: string, reliable: boolean) -> (boolean?, HostError?),
    set_replicated_state: (table_key: string, entry_key: string, value: string) -> (boolean?, HostError?),
    delete_replicated_state: (table_key: string, entry_key: string) -> (boolean?, HostError?),
    get_replicated_state: (table_key: string, entry_key: string) -> string?,
    list_replicated_keys: (table_key: string) -> { string },
    register_replicated_entity: (spec: ReplicatedEntitySpec) -> (NetOwnedHandle?, HostError?),
    update_replicated_entity: (handle: NetOwnedHandle, pos: Vec3, rot: { x: number, y: number, z: number, w: number }, vel: Vec3, meta: string?) -> (boolean?, HostError?),
    remove_replicated_entity: (handle: NetOwnedHandle) -> (boolean?, HostError?),
    get_replicated_entity: (entity_key: string) -> ReplicatedEntityState?,
    list_replicated_entities: () -> { ReplicatedEntityState },
}

declare events_v03: {
    subscribe: (kind: EventKindV03) -> (),
    unsubscribe: (kind: EventKindV03) -> (),
}

--- API 0.3 Pillar 2 (world.build): Zero-ESP Interiors, Door Portals, Navmesh & Terrain Sculpting ---

export type WorldOwnedHandle = typeof(newproxy())
export type TerrainBrushKind = "raise" | "lower" | "flatten" | "smooth"

type SpawnPoint = { pos: Vec3, yaw: number }

type InteriorCellSpec = {
    cell_key: string,
    name: string,
    bounds_min: Vec3,
    bounds_max: Vec3,
    ambient_color: Rgba,
    ambient_intensity: number,
    fog_color: Rgba,
    fog_near: number,
    fog_far: number,
    ambient_audio: string?,
    default_spawn: SpawnPoint,
    shell_asset: string?,
    allow_fast_travel: boolean?,
}

type DoorPortalSpec = {
    portal_key: string,
    src_cell: string?,
    src_pos: Vec3,
    src_radius: number,
    src_ref: number?,
    dst_cell: string?,
    dst_pos: Vec3,
    dst_yaw: number,
    prompt_text: string,
    visual_asset: string?,
}

type NavmeshQuad = { p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3 }

type NavmeshRegionSpec = {
    region_key: string,
    cell: string?,
    bounds_min: Vec3,
    bounds_max: Vec3,
    surfaces: { NavmeshQuad },
}

type TerrainSculptSpec = {
    brush: TerrainBrushKind,
    center: Vec3,
    radius: number,
    delta_height: number,
    falloff: number,
    splat_color: Rgba?,
}

export type AssetTicket = typeof(newproxy())
export type TravelTicket = typeof(newproxy())
export type AssetKind = "static-gltf" | "skinned-gltf" | "pcm-voice" | "lip"
export type FailureReason =
    "invalid-asset"
    | "unsupported-format"
    | "budget"
    | "timeout"
    | "no-support"
    | "no-path"
    | "retired"
    | "internal"

export type AssetRequest = {
    path: string,
    kind: AssetKind,
}

export type AssetState = {
    state: "queued" | "preparing" | "uploading" | "ready" | "cancelled" | "failed",
    reason: FailureReason?,
}

export type AssetBudgetSnapshot = {
    cpu_staging_bytes: number,
    gpu_resident_bytes: number,
    cpu_staging_cap_bytes: number,
    gpu_resident_cap_bytes: number,
    pending_jobs: number,
    pending_job_cap: number,
    cache_hits: number,
    budget_denials: number,
}

export type EnvironmentKind = "interior" | "exterior" | "sheltered-exterior"
export type EnvironmentSpec = {
    kind: EnvironmentKind,
    climate: number?,
}

export type TravelArrival = {
    cell: WorldOwnedHandle,
    feet: Vec3,
    heading_deg: number,
}

export type TravelState = {
    state: "pending" | "committed" | "cancelled" | "superseded" | "failed",
    arrival: TravelArrival?,
    reason: FailureReason?,
}

export type ExtensionEventKind = "travel-finished" | "asset-finished" | "interactable-activated"

declare world_builder: {
    register_interactable: (spec: { key: string, label: string, action: string, world: FormId, interior: FormId?, rig: AnimIkOwnedHandle?, position: Vec3, radius: number }) -> (number?, HostError?),
    unregister_interactable: (handle: number) -> (boolean?, HostError?),
    define_interior_cell: (spec: InteriorCellSpec) -> (WorldOwnedHandle?, HostError?),
    register_door_portal: (spec: DoorPortalSpec) -> (WorldOwnedHandle?, HostError?),
    teleport_to_interior: (cell_key: string, pos: Vec3?, yaw: number?) -> (boolean?, HostError?),
    exit_interior: () -> (boolean?, HostError?),
    bake_navmesh_region: (spec: NavmeshRegionSpec) -> (WorldOwnedHandle?, HostError?),
    clear_navmesh_region: (handle: WorldOwnedHandle) -> (boolean?, HostError?),
    set_terrain_sculpt_layer: (layer: string, spec: TerrainSculptSpec) -> (boolean?, HostError?),
    clear_terrain_sculpt_layer: (layer: string) -> (boolean?, HostError?),
    -- API 0.3.1 extensions
    set_cell_environment: (cell: WorldOwnedHandle, spec: EnvironmentSpec) -> (boolean?, HostError?),
    request_travel: (cell: WorldOwnedHandle, feet: Vec3?, heading_deg: number?) -> (TravelTicket?, HostError?),
    travel_status: (ticket: TravelTicket) -> (TravelState?, HostError?),
    cancel_travel: (ticket: TravelTicket) -> (boolean?, HostError?),
    release_travel: (ticket: TravelTicket) -> (boolean?, HostError?),
}

declare assets: {
    preload: (request: AssetRequest) -> (AssetTicket?, HostError?),
    get_status: (ticket: AssetTicket) -> (AssetState?, HostError?),
    cancel: (ticket: AssetTicket) -> (boolean?, HostError?),
    release: (ticket: AssetTicket) -> (boolean?, HostError?),
    budget_snapshot: () -> (AssetBudgetSnapshot?, HostError?),
}

declare events_v031: {
    subscribe_v031: (kind: ExtensionEventKind) -> (),
    unsubscribe_v031: (kind: ExtensionEventKind) -> (),
}

--- API 0.3 Render FX: render.rtt cameras and render.material overrides; render.shader requires API 0.3.1 and its own grant. ---

export type RenderFxOwnedHandle = typeof(newproxy())

type PostShaderSpec = {
    shader_key: string,
    wgsl_source: string,
    priority: number?,
    params: { number }?,
}

type RenderCameraSpec = {
    camera_key: string,
    pos: Vec3,
    rot: Quat,
    fov_deg: number,
    width: number,
    height: number,
    update_hz: number,
}

type HudRttSpec = {
    x: number,
    y: number,
    w: number,
    h: number,
    border_color: Rgba?,
    border_width: number?,
    z_order: number?,
    label: string?,
}

type MaterialTarget =
    { kind: "world-ref", id: number }
    | { kind: "mesh-handle", handle: OwnedHandle }
    | { kind: "form", id: number }
    | { kind: "global-wetness" }

type MaterialOverrideSpec = {
    target: MaterialTarget,
    roughness_scale: number?,
    metallic_override: number?,
    wetness: number?,
    snow_amount: number?,
    emissive_color: Rgba?,
    emissive_pulse_hz: number?,
    hologram_dissolve: number?,
}

declare render_fx: {
    -- API 0.3.1, render.shader. The host validates the WGSL before registration.
    register_post_shader: (spec: PostShaderSpec) -> (RenderFxOwnedHandle?, HostError?),
    update_post_shader_uniforms: (handle: RenderFxOwnedHandle, params: { number }, enabled: boolean) -> (boolean?, HostError?),
    remove_post_shader: (handle: RenderFxOwnedHandle) -> (boolean?, HostError?),
    create_render_camera: (spec: RenderCameraSpec) -> (RenderFxOwnedHandle?, HostError?),
    update_render_camera: (handle: RenderFxOwnedHandle, pos: Vec3, rot: Quat, fov_deg: number, enabled: boolean) -> (boolean?, HostError?),
    bind_render_camera_to_hud: (cam_handle: RenderFxOwnedHandle, rect: HudRttSpec) -> (RenderFxOwnedHandle?, HostError?),
    -- Prefix a node name with "viewmodel:" for first-person depth, or use the prefix alone for the whole mesh.
    bind_render_camera_to_mesh: (cam_handle: RenderFxOwnedHandle, mesh_handle: OwnedHandle | "pipboy-screen", part_name: string?) -> (boolean?, HostError?),
    -- API 0.3.1, render.rtt and render.shader
    set_camera_post_shader: (camera: RenderFxOwnedHandle, shader: RenderFxOwnedHandle) -> (boolean?, HostError?),
    -- API 0.3.1, render.rtt
    bind_render_camera_to_pipboy: (camera: RenderFxOwnedHandle) -> (boolean?, HostError?),
    unbind_pipboy_camera: () -> (boolean?, HostError?),
    set_suppress_vanilla_scope: (suppress: boolean) -> (boolean?, HostError?),
    destroy_render_camera: (handle: RenderFxOwnedHandle) -> (boolean?, HostError?),
    set_material_override_layer: (layer: string, spec: MaterialOverrideSpec) -> (boolean?, HostError?),
    clear_material_override_layer: (layer: string) -> (boolean?, HostError?),
}

--- API 0.3 Pillar 4 (interop.export / interop.call): Mod-to-Mod Public Interop ---

type ExportedFnInfo = {
    mod_id: string,
    fn_name: string,
    schema_hint: string,
}

type LoadedModInfo = {
    mod_id: string,
    version: string,
    api: string,
}

declare mod_interop: {
    export_function: (fn_name: string, schema_hint: string?) -> (boolean?, HostError?),
    unexport_function: (fn_name: string) -> (boolean?, HostError?),
    publish_topic: (topic: string, payload: string | { number }) -> (number?, HostError?),
    subscribe_topic: (publisher_mod_id: string, topic: string) -> (boolean?, HostError?),
    unsubscribe_topic: (publisher_mod_id: string, topic: string) -> (boolean?, HostError?),
    call_mod: (target_mod_id: string, fn_name: string, payload: string | { number }) -> (string?, HostError?),
    list_mod_exports: (target_mod_id: string?) -> { ExportedFnInfo },
    list_loaded_mods: () -> { LoadedModInfo },
    on_interop_call: (handler: ((caller_mod_id: string, fn_name: string, payload: string) -> (string | { number } | nil, string?))?) -> (),
}

--- API 0.3 Pillar 5 (anim.rig): Skinned glTF Rigs, Procedural IK & Active Ragdolls ---


type SkinnedRigSpec = {
    asset_path: string,
    pos: Vec3,
    rot: Quat?,
    scale: number?,
    initial_clip: string?,
    looping: boolean?,
    speed: number?,
}

type IkSolver = "two-bone" | "fabrik"
type IkLimb = "left-arm" | "right-arm" | "left-leg" | "right-leg" | "head-look" | "custom-chain"
type IkSubject =
    { kind: "actor", id: number }
    | { kind: "rig", handle: AnimIkOwnedHandle }

type IkTargetSpec = {
    subject: IkSubject,
    solver: IkSolver,
    limb: IkLimb,
    chain_bones: { string }?,
    target_pos: Vec3,
    pole_vec: Vec3?,
    weight: number?,
    iterations: number?,
}

type RagdollBoneGroup = "upper-body" | "head" | "left-arm" | "right-arm" | "torso" | "full-body"

type ActiveRagdollSpec = {
    actor: number,
    bone_group: RagdollBoneGroup,
    blend_weight: number,
    stiffness: number,
    damping: number,
    max_angle_deg: number,
}

declare anim_ik: {
    -- API 0.3, anim.rig.
    -- Last propagated actor bone in game space. Poll to renew the sample.
    actor_bone: (actor: FormId, name: string) -> ({ pos: Vec3, rot: Quat }?, HostError?),
    move_rig_to: (rig: AnimIkOwnedHandle, destination: Vec3, speed: number, ground: boolean?) -> (number?, HostError?),
    motion_status: (ticket: number) -> (("moving" | "arrived" | "cancelled" | "blocked" | "no-support")?, HostError?),
    cancel_motion: (ticket: number) -> (boolean?, HostError?),
    set_rig_morph: (rig: AnimIkOwnedHandle, name: string, weight: number) -> (boolean?, HostError?),
    clear_rig_morph: (rig: AnimIkOwnedHandle, name: string) -> (boolean?, HostError?),
    spawn_skinned_rig: (spec: SkinnedRigSpec) -> (AnimIkOwnedHandle?, HostError?),
    set_rig_transform: (handle: AnimIkOwnedHandle, pos: Vec3, rot: Quat, scale: number) -> (boolean?, HostError?),
    play_rig_clip: (handle: AnimIkOwnedHandle, clip_name: string, weight: number, speed: number, looping: boolean, blend_secs: number) -> (boolean?, HostError?),
    stop_rig_clip: (handle: AnimIkOwnedHandle, clip_name: string, blend_out_secs: number) -> (boolean?, HostError?),
    set_rig_joint_override: (handle: AnimIkOwnedHandle, joint_name: string, rot_euler_deg: Vec3, pos_offset: Vec3, weight: number) -> (boolean?, HostError?),
    clear_rig_joint_override: (handle: AnimIkOwnedHandle, joint_name: string) -> (boolean?, HostError?),
    destroy_skinned_rig: (handle: AnimIkOwnedHandle) -> (boolean?, HostError?),
    set_ik_target: (layer: string, spec: IkTargetSpec) -> (boolean?, HostError?),
    clear_ik_target: (layer: string) -> (boolean?, HostError?),
    clear_all_ik_targets: () -> (boolean?, HostError?),
    set_active_ragdoll: (layer: string, spec: ActiveRagdollSpec) -> (boolean?, HostError?),
    impulse_active_ragdoll: (actor: number, bone_group: RagdollBoneGroup, impulse: Vec3, duration_secs: number) -> (boolean?, HostError?),
    clear_active_ragdoll: (layer: string) -> (boolean?, HostError?),
}

--- API 0.3 Pillar 6 (ui.menus): Full Interactive UI Framework ---

type UiMenuOwnedHandle = any
type UiLayoutMode = "flex-column" | "flex-row" | "grid"
type UiMenuEventKind =
    | "clicked"
    | "tab-changed"
    | "slider-changed"
    | "toggle-changed"
    | "text-changed"
    | "text-submitted"
    | "list-selected"
    | "grid-dropped"
    | "panel-closed"

type UiPanelSpec = {
    panel_key: string,
    -- Optional prefixes "layout:carousel|" and "layout:split_work|" select menu layouts.
    title: string?,
    x: number,
    y: number,
    w: number,
    h: number,
    modal: boolean?,
    layout: UiLayoutMode?,
    grid_columns: number?,
    bg_color: Rgba?,
    border_color: Rgba?,
    accent_color: Rgba?,
    visible: boolean?,
}

type UiListItem = {
    id: string,
    label: string,
    sublabel: string?,
    badge: string?,
}

type UiGridSlot = {
    index: number,
    item_id: string,
    label: string?,
    count: number?,
    icon_path: string?,
    tint: Rgba?,
}

type UiWidgetSpec = {
    widget_id: string,
    kind: "label" | "tabs" | "button" | "slider" | "toggle" | "text-input" | "scroll-list" | "inventory-grid" | "preview-3d",
    parent_tab: number?,
    order: number?,
    grid_span: number?,
    text: string?,
    font_size: number?,
    color: Rgba?,
    align: TextAlign?,
    labels: { string }?,
    active_index: number?,
    label: string?,
    enabled: boolean?,
    accent: boolean?,
    min: number?,
    max: number?,
    step: number?,
    value: number?,
    checked: boolean?,
    placeholder: string?,
    max_len: number?,
    items: { UiListItem }?,
    selected_id: string?,
    max_height_px: number?,
    cols: number?,
    rows: number?,
    slots: { UiGridSlot }?,
    -- preview-3d accepts a framing query, e.g. "assets/car.glb?focus_node=hood&distance=2".
    -- Modal live shots require input.bind and vehicles.control. Append "&vehicle=" .. tostring(mod_scope.token(car)).
    -- Without distance or focus_node a live shot fits the whole vehicle in the preview's space; zoom divides that distance.
    -- Non-modal panels ignore the vehicle token and load the model from the base path.
    asset_path: string?,
    width_px: number?,
    height_px: number?,
    yaw_deg: number?,
    pitch_deg: number?,
    zoom: number?,
    auto_spin_deg_per_sec: number?,
    bg_color: Rgba?,
}

type UiWidgetValue =
    | { kind: "text", value: string }
    | { kind: "slider", value: number }
    | { kind: "toggle", value: boolean }
    | { kind: "active-tab", value: number }
    | { kind: "list-selection", value: string? }
    | { kind: "grid-slots", slots: { UiGridSlot } }
    | { kind: "preview-angles", yaw_deg: number, pitch_deg: number, zoom: number }

declare ui_menus: {
    create_panel: (spec: UiPanelSpec) -> (UiMenuOwnedHandle?, HostError?),
    set_panel_visible: (panel: UiMenuOwnedHandle, visible: boolean) -> (boolean?, HostError?),
    upsert_widget: (panel: UiMenuOwnedHandle, widget: UiWidgetSpec) -> (boolean?, HostError?),
    remove_widget: (panel: UiMenuOwnedHandle, widget_id: string) -> (boolean?, HostError?),
    set_widget_value: (panel: UiMenuOwnedHandle, widget_id: string, value: UiWidgetValue) -> (boolean?, HostError?),
    destroy_panel: (panel: UiMenuOwnedHandle) -> (boolean?, HostError?),
}

-- API 0.3 Pillar 8 (world.sim): Off-Screen A-Life Simulation & Spatial Acoustic Reverb Zones
type WorldSimOwnedHandle = { _brand: "WorldSimOwnedHandle" }
type SimAgentKind = "caravan" | "squad" | "creature" | "vehicle" | "economy-node"
type SimAgentState = "virtual-offscreen" | "materialized-online"
type ReverbZoneShape = "box" | "sphere"
type ReverbPreset =
    | "none"
    | "cave"
    | "canyon"
    | "metal-vault"
    | "stone-corridor"
    | "sewer-pipe"
    | "auditorium"
    | "hangar"
    | "underwater"
    | "mountains"
    | "city"
    | "small-room"
    | "large-room"

type SimAgentSpec = {
    agent_key: string,
    kind: SimAgentKind,
    world_id: number?,
    pos: Vec3,
    route: { Vec3 }?,
    speed: number?,
    stream_in_radius: number?,
    stream_out_radius: number?,
    tick_interval_secs: number?,
    faction_id: number?,
    actor_form: number?,
    payload: string?,
}

type SimAgentPatch = {
    pos: Vec3?,
    route: { Vec3 }?,
    speed: number?,
    payload: string?,
}

type SimAgentSnapshot = {
    handle: WorldSimOwnedHandle,
    agent_key: string,
    kind: SimAgentKind,
    state: SimAgentState,
    world_id: number,
    pos: Vec3,
    yaw: number,
    waypoint_index: number,
    materialized_ref: number?,
    payload: string,
}

type ReverbPresetParams = {
    room: number?,
    room_hf: number?,
    room_rolloff: number?,
    decay_time: number?,
    decay_hf_ratio: number?,
    reflections: number?,
    reflections_delay: number?,
    reverb: number?,
    reverb_delay: number?,
    diffusion: number?,
    density: number?,
    hf_reference: number?,
}

type ReverbZoneSpec = {
    world_id: number?,
    cell_id: number?,
    center: Vec3,
    half_extents: Vec3,
    shape: ReverbZoneShape?,
    preset: ReverbPreset | ReverbPresetParams,
    wet_scale: number?,
    occlusion_boost: number?,
    priority: number?,
    fade_distance: number?,
}

type ActiveReverbInfo = {
    mod_id: string,
    layer: string,
    preset: ReverbPreset,
    wet_scale: number,
    occlusion_boost: number,
    blend_factor: number,
}

declare world_sim: {
    register_sim_agent: (spec: SimAgentSpec) -> (WorldSimOwnedHandle?, HostError?),
    update_sim_agent: (handle: WorldSimOwnedHandle, patch: SimAgentPatch) -> (boolean?, HostError?),
    get_sim_agent: (handle: WorldSimOwnedHandle) -> SimAgentSnapshot?,
    list_sim_agents: () -> { SimAgentSnapshot },
    unregister_sim_agent: (handle: WorldSimOwnedHandle) -> (boolean?, HostError?),
    set_reverb_zone: (layer: string, spec: ReverbZoneSpec) -> (boolean?, HostError?),
    clear_reverb_zone: (layer: string) -> (boolean?, HostError?),
    clear_all_reverb_zones: () -> (boolean?, HostError?),
    get_active_reverb_zone: () -> ActiveReverbInfo?,
    set_listener_override: (preset: ReverbPresetParams?, fade_ms: number?) -> (boolean?, HostError?),
    preset_at: (pos: Vec3) -> ReverbPresetParams?,
}

-- API 0.3.1 (audio.control): Live Sound Control, Declarative Rules & Batched Hooks
export type SoundInfo = {
    id: number,
    form: FormId?,
    path: string,
    category: string,
    source: FormId?,
    position: Vec3?,
    looping: boolean,
    reverb_control: number,
    min_distance: number,
    max_distance: number,
    distance_gain: number,
}

export type ListenerInfo = {
    position: Vec3,
    forward: Vec3,
    up: Vec3,
    cell: FormId?,
    interior: boolean,
}

export type AudioDecision = {
    send: number?,
    preset: ReverbPresetParams?,
    no_reverb: boolean?,
    level_db: number?,
    lift: number?,
    muffle: number?,
    lowpass_hz: number?,
}

export type SoundStartItem = {
    info: SoundInfo,
    built_in: AudioDecision,
}

export type CategoryAudioRule = {
    send_scale: number?,
    muffle_scale: number?,
    level_db: number?,
    lowpass_hz: number?,
    no_reverb: boolean?,
}

declare audio_live: {
    set_category_rule: (category: string, rule: CategoryAudioRule) -> (boolean?, HostError?),
    clear_category_rule: (category: string) -> (boolean?, HostError?),
    register_sound_hook: (categories: { string }) -> (boolean?, HostError?),
    active_sounds: () -> { SoundInfo },
    listener: () -> ListenerInfo,
    set_muffle: (id: number, k: number, ease_ms: number?) -> (boolean?, HostError?),
    set_send: (id: number, send: number, ease_ms: number?) -> (boolean?, HostError?),
    set_gain: (id: number, db: number, ease_ms: number?) -> (boolean?, HostError?),
    set_lowpass: (id: number, hz: number, ease_ms: number?) -> (boolean?, HostError?),
    clear: (id: number) -> (boolean?, HostError?),
}

-- ============================================================================
-- Code Mods API 0.4 — Cut 4A (Pillars 1–3: radio-audio, combat-vats,
-- camera-cinematic, world-destruct, events-v04)
-- ============================================================================

export type RadioTrack = {
    id: string,
    asset: string,
    title: string,
    artist: string?,
    duration_secs: number?,
}

export type RadioTransmitter = {
    world_id: number?,
    position: Vec3?,
    radius: number?,
    static_falloff: number?,
}

export type RadioStationSpec = {
    key: string,
    name: string,
    transmitter: RadioTransmitter?,
    tracks: { RadioTrack }?,
    shuffle: boolean?,
    loop_playlist: boolean?,
    initial_enabled: boolean?,
}

export type MusicStem = {
    name: string,
    asset: string,
    weight: number?,
}

export type MusicStemsSpec = {
    key: string,
    stems: { MusicStem }?,
    crossfade_ms: number?,
    volume: number?,
}

export type VatsPartSpec = {
    part_id: string,
    display_name: string,
    bone_or_node: string,
    local_offset: Vec3?,
    hit_radius: number?,
    hit_chance_mod: number?,
    damage_mult: number?,
    max_hp: number?,
    destructible: boolean?,
}

export type CameraKeyframe = {
    time_secs: number?,
    position: Vec3?,
    look_at: Vec3?,
    fov_deg: number?,
    roll_deg: number?,
}

export type CutsceneSpec = {
    key: string,
    duration_secs: number?,
    camera_track: { CameraKeyframe }?,
    letterbox: boolean?,
    actor_cues: { { time_secs: number?, actor: FormId?, move_to: Vec3?, anim_group: string?, look_at: Vec3? } }?,
    subtitles: { { time_secs: number?, duration_secs: number?, speaker: string, text: string, voice_asset: string? } }?,
    body_visibility: ("inherit" | "hide_third_person" | "hide-third-person" | "hide_all" | "hide-all" | "hide")?,
    skippable: boolean?,
    lock_movement: boolean?,
    priority: number?,
}

export type CutsceneState = "playing" | "completed" | "skipped" | "cancelled"

export type FractureStage = {
    hp_threshold: number?,
    replacement_asset: string?,
    sound_asset: string?,
    vfx_id: string?,
}

export type DebrisSpec = {
    chunk_count: number?,
    chunk_asset: string?,
    impulse_scale: number?,
    lifetime_secs: number?,
}

export type DestructibleSpec = {
    max_hp: number?,
    stages: { FractureStage }?,
    debris: DebrisSpec?,
    invalidate_navmesh: boolean?,
    disable_collision_on_breach: boolean?,
}

export type EventV04Kind =
    | "radio-track-finished" | "radio_track_finished"
    | "radio-quest-news" | "radio_quest_news"
    | "vats-part-hit" | "vats_part_hit"
    | "vats-part-destroyed" | "vats_part_destroyed"
    | "cutscene-finished" | "cutscene_finished"
    | "prop-stage-changed" | "prop_stage_changed"
    | "prop-fractured" | "prop_fractured"
    | "net-http-response" | "net_http_response"
    | "net-ws-message" | "net_ws_message"
    | "net-ws-closed" | "net_ws_closed"
    | "dialogue-choice" | "dialogue_choice"
    | "dialogue-closed" | "dialogue_closed"

-- API 0.4, permission audio.radio: the game's own stations, played from a mod's source (a car radio).
declare radio_audio: {
    stations: (() -> ({ { form: FormId, name: string, receivable: boolean } }?, HostError?)),
    set_source: ((key: string, spec: { station: FormId, pos: Vec3, range: number, volume: number, listener_inside: boolean?, line: { file: string, flat_file: string, into: number, song: boolean? }? }?) -> (boolean?, HostError?)),
    source_line: ((key: string) -> ({ file: string, flat_file: string, into: number, song: boolean }?, HostError?)),
    register_radio_station: (spec: RadioStationSpec) -> (number?, HostError?),
    unregister_radio_station: (handle: number) -> (boolean?, HostError?),
    -- audio.radio. True once per pending local Pip-Boy selection. Multiple picks coalesce.
    -- Queued travel clears pending picks before the tick runs.
    take_tune: (handle: number) -> (boolean?, HostError?),
    queue_radio_dj_line: (station: number, asset: string, subtitle: string?, interrupt: boolean?) -> (boolean?, HostError?),
    set_music_stems: (spec: MusicStemsSpec) -> (number?, HostError?),
    update_music_stem_weights: (handle: number, weights: { [string]: number }, crossfade_ms: number?) -> (boolean?, HostError?),
    clear_music_stems: (handle: number, fade_ms: number?) -> (boolean?, HostError?),
}

export type PlaceKey = {
    mod_id: string,
    world_key: string,
    cell_key: string,
    chunk_key: string?,
}

export type WorldspaceSpec = {
    key: string,
    name: string,
    parent_world_key: string?,
    climate: string?,
    default_cell_key: string?,
}

export type CellDefSpec = {
    world_key: string,
    key: string,
    aliases: { string }?,
    name: string,
    grid_x: number?,
    grid_y: number?,
    is_interior: boolean?,
    spawn_pos: Vec3?,
    spawn_yaw_deg: number?,
}

export type StaticChunkSpec = {
    world_key: string,
    cell_key: string,
    chunk_key: string,
    placement_key: string,
    visual_asset: string,
    collision_asset: string?,
    position: Vec3?,
    rotation_deg: Vec3?,
    scale: number?,
    stream_radius: number?,
}

export type HeightfieldSpec = {
    world_key: string,
    cell_key: string,
    chunk_key: string,
    tile_x: number?,
    tile_y: number?,
    cols: number,
    rows: number,
    cell_size: number?,
    origin: Vec3?,
    heights: { number },
    register_collision: boolean?,
}

export type LightingVolumeSpec = {
    key: string,
    shape: ("box" | "sphere" | "sphere_volume")?,
    center: Vec3?,
    half_extents: Vec3?,
    radius: number?,
    priority: number?,
    feather: number?,
    ambient_color: Rgb?,
    ambient_intensity: number?,
    fog_color: Rgb?,
    fog_near: number?,
    fog_far: number?,
    probe_tint: Rgb?,
    probe_intensity: number?,
}

export type BatchInstance = {
    position: Vec3?,
    rotation_deg: Vec3?,
    scale: number?,
}

export type StaticBatchSpec = {
    key: string,
    asset: string,
    instances: { BatchInstance },
    cast_shadows: boolean?,
    max_draw_distance: number?,
}

export type ReflectionProbeSpec = {
    key: string,
    center: Vec3?,
    half_extents: Vec3?,
    priority: number?,
    feather: number?,
    sky_tint: Rgb?,
    ground_tint: Rgb?,
    intensity: number?,
}

export type TextureCaps = {
    bc7: boolean,
    astc: boolean,
    etc2: boolean,
    ktx2: boolean,
    dds: boolean,
    max_texture_dim: number,
}

export type RigProxySpec = {
    part_id: string,
    display_name: string,
    joint: string,
    shape: ("box" | "capsule" | "capsule_shape")?,
    local_offset: Vec3?,
    half_extents: Vec3?,
    radius: number?,
    half_height: number?,
    damage_mult: number?,
    hit_chance_mod: number?,
    max_hp: number?,
    vats_part: boolean?,
}

export type DialogueChoiceSpec = {
    id: string,
    label: string,
    enabled: boolean?,
    closes_scene: boolean?,
}

export type DialogueStageSpec = {
    speaker: string,
    lines: { string }?,
    layout: ("list" | "wheel")?,
    choices: { DialogueChoiceSpec }?,
    voice_asset: string?,
    voice_actor: number?,
    voice_duration_secs: number?,
}

export type DialogueSceneSpec = {
    key: string,
    stage: DialogueStageSpec,
    modal_input: boolean?,
    allow_escape: boolean?,
}

export type BipedSlot =
    "head" | "hair" | "upper-body" | "left-hand" | "right-hand" | "weapon" | "pip-boy"
    | "backpack" | "necklace" | "headband" | "hat" | "eye-glasses" | "nose-ring"
    | "earrings" | "mask" | "choker" | "mouth-object" | "body-addon1" | "body-addon2"
    | "body-addon3"

export type ApparelBonus = {
    actor_value: string,
    magnitude: number,
    conditional: boolean,
}

export type ApparelStats = {
    damage_threshold: number,
    damage_resistance: number,
    slots: { BipedSlot },
    full_condition: number,
    bonuses: { ApparelBonus },
}

declare nvf: {
    hud_overlay: typeof(hud_overlay),
    combat: typeof(combat),
    radio_audio: typeof(radio_audio),

    combat_vats: {
        register_vats_part: (target_kind: "actor_ref" | "actor" | "vehicle" | "rig", target_id: number, spec: VatsPartSpec) -> (number?, HostError?),
        unregister_vats_part: (handle: number) -> (boolean?, HostError?),
        get_vats_part_hp: (handle: number) -> (number?, HostError?),
    },

    camera_cinematic: {
        play_cutscene: (spec: CutsceneSpec) -> (number?, HostError?),
        stop_cutscene: (handle: number) -> (boolean?, HostError?),
        cutscene_status: (handle: number) -> (CutsceneState?, HostError?),
    },

    world_destruct: {
        register_destructible: (target_kind: "world_ref" | "prop_handle" | "prop", target_id: number, spec: DestructibleSpec) -> (number?, HostError?),
        unregister_destructible: (handle: number) -> (boolean?, HostError?),
        fracture_prop: (handle: number, impact_point: Vec3, impulse: Vec3, damage: number) -> (boolean?, HostError?),
        get_destructible_hp: (handle: number) -> (number?, HostError?),
    },

    procedural_gfx: {
        create_dynamic_texture: (width: number, height: number) -> (number?, string?),
        draw_canvas_ops: (tex: number, ops: { any }) -> (boolean?, string?),
        bind_dynamic_texture: (target_kind: "prop_handle" | "prop" | "procedural_mesh" | "mesh" | "hud_element" | "hud", target: number, tex: number) -> (boolean?, string?),
        create_procedural_mesh: (spec: { positions: { Vec3 }, normals: { Vec3 }?, uvs: { { x: number, y: number } }?, indices: { number }, world_pos: Vec3?, double_sided: boolean? }) -> (number?, string?),
        update_procedural_mesh: (mesh: number, spec: { positions: { Vec3 }, normals: { Vec3 }?, uvs: { { x: number, y: number } }?, indices: { number }, world_pos: Vec3?, double_sided: boolean? }) -> (boolean?, string?),
        destroy_dynamic_texture: (tex: number) -> (boolean?, string?),
        destroy_procedural_mesh: (mesh: number) -> (boolean?, string?),
    },

    external_bridge: {
        http_request: (req: { method: string?, url: string, headers: { [string]: string }?, body: string?, timeout_ms: number? }) -> (number?, string?),
        ws_connect: (url: string) -> (number?, string?),
        ws_send: (ws: number, payload: string, is_binary: boolean?) -> (boolean?, string?),
        ws_close: (ws: number) -> (boolean?, string?),
        telemetry_broadcast: (channel: string, payload: string) -> (boolean?, string?),
    },

    world_builder_v04: {
        define_worldspace: (spec: WorldspaceSpec) -> (number?, HostError?),
        define_cell: (spec: CellDefSpec) -> (number?, HostError?),
        register_static_chunk: (spec: StaticChunkSpec) -> (number?, HostError?),
        register_heightfield: (spec: HeightfieldSpec) -> (number?, HostError?),
        register_lighting_volume: (spec: LightingVolumeSpec) -> (number?, HostError?),
        current_place: () -> PlaceKey,
    },

    vfx_render_v04: {
        spawn_static_batch: (spec: StaticBatchSpec) -> (number?, HostError?),
        register_reflection_probe: (spec: ReflectionProbeSpec) -> (number?, HostError?),
        texture_capabilities: () -> TextureCaps,
    },

    anim_ik_v04: {
        move_rig_to_navmesh: (rig: number, goal: Vec3, speed: number, max_replans: number?) -> (boolean?, HostError?),
        stop_rig_locomotion: (rig: number) -> (boolean?, HostError?),
        attach_rig_proxy: (rig: number, spec: RigProxySpec) -> (number?, HostError?),
    },

    dialogue_v04: {
        open_dialogue_scene: (spec: DialogueSceneSpec) -> (number?, HostError?),
        set_dialogue_stage: (scene: number, stage: DialogueStageSpec) -> (boolean?, HostError?),
        close_dialogue_scene: (scene: number) -> (boolean?, HostError?),
    },

    forms_v04: {
        --- Requires `game.read`. The figures as the game uses them now.
        apparel: (id: FormId) -> (ApparelStats?, HostError?),
    },

    -- A co-op revive (the revive itself is the engine's). Its events come to the
    -- global function on_coop_revive_event(e), with e.kind one of "player_downed" /
    -- "player_up" ({ peer_id }), "revive_given" ({ target_peer, item }) and
    -- "revived" ({ by_peer }).
    coop_revive_v04: {
        -- This player's revives use `item` (an ingestible carried) instead of a
        -- Stimpak; nil takes the claim back.
        set_revive_item: (item: number?) -> (boolean?, HostError?),
        downed_peers: () -> { number },
        subscribe: (kind: "player-downed" | "player-up" | "revive-given" | "revived") -> (),
        unsubscribe: (kind: "player-downed" | "player-up" | "revive-given" | "revived") -> (),
    },

    -- A second action beside an object's own activation (input.bind). The press of
    -- Ready Item on the claimed reference calls the global on_second_action(target).
    second_action_v04: {
        set: (target: number, word: string, activate_word: string?) -> (boolean?, HostError?),
        clear: () -> (),
    },

    -- The mod's own words in the player's language: assets/lang/<id>.toml in the
    -- package, [words] "English" = "translation". No permission.
    lang_v04: {
        language: () -> string,
        translate: (text: string) -> string,
    },

    -- A premade character for split screen's player 2 (content.define): seven
    -- S.P.E.C.I.A.L. values, three tagged skills by actor value code, one trait by
    -- the perk's Editor ID (or none).
    split_premades_v04: {
        register: (spec: { name: string, special: { number }, tags: { number }, trait: string? }) -> (boolean?, HostError?),
    },

    -- Laying an actor down, the player (0x14) included (game.write).
    actor_control_v04: {
        -- False when it cannot be knocked down now. shove: game units a second.
        knock_down: (actor: number, shove: { x: number, y: number, z: number }?) -> (boolean?, HostError?),
        -- Held, it stays down until this is called with false, or the mod unloads.
        set_held_down: (actor: number, held: boolean) -> (boolean?, HostError?),
    },

    -- The screen's size in logical pixels, the unit of a stroke's width and a
    -- circle's radius (ui.overlay). nil before there is a window.
    screen_v04: {
        size: () -> { width: number, height: number }?,
    },

    -- Two reads of the world (game.read).
    world_read_v04: {
        -- The enabled references in `of`'s cell within `radius`, nearest first,
        -- whether or not they have a physics body. form_types: {"LIGH", ...}.
        refs_near: (of: number, radius: number, form_types: { string }?, max_count: number?) -> ({ number }?, HostError?),
        -- The forms the base's script names.
        script_forms: (base: number) -> ({ number }?, HostError?),
    },

    content_v04: {
        -- content.define_perk's fields (key, name, description, clone_from, min_level,
        -- ranks, playable) plus a picture, requirements and "only in co-op".
        define_perk: (spec: {
            key: string,
            name: string,
            description: string?,
            clone_from: number?,
            min_level: number?,
            ranks: number?,
            playable: boolean?,
            icon: string?,
            requirements: { { actor_value: number, at_least: number } }?,
            coop_only: boolean?,
        }) -> (RuntimeFormResult?, HostError?),
    },

    events_v04: {
        subscribe: (kind: EventV04Kind) -> (),
        unsubscribe: (kind: EventV04Kind) -> (),
    },
}
