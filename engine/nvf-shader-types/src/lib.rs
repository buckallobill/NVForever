//! Shared GPU uniform definitions for the renderer.

use bevy::prelude::*;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::render_resource::ShaderType;

pub const MAX_SHOT_RINGS: usize = 8;
pub const TAPS: usize = 17;

/// light_volume_reader.wesl `LightVolumeWindow`, field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, bevy::render::render_resource::ShaderType)]
pub struct LightVolumeWindow {
    /// Per level: xy the camera's position in nodes from the front's lowest node, z the spacing
    /// across, w the spacing up (units).
    pub near: Vec4,
    pub far: Vec4,
    /// x, y: nodes across (near, far); z, w: layers.
    pub size: Vec4,
    /// xyz: the camera (world); w: the bend's radius.
    pub cam: Vec4,
    /// x: the slab floor (Bevy y), y: the guard band (cells), z, w: the levels' presence (0..1).
    pub floor: Vec4,
}

/// volumetric_clouds_lightvol.wesl `LvSlice`: the same field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct LvSliceUniform {
    /// x: the level (0 near, 1 far), y: the layer written, z: the footprint (units), w: 1 to
    /// take the far level beyond the window (when the sweep's snapshot has a far set, `lv.z`).
    pub slot: Vec4,
}

/// volumetric_clouds_march.wesl `CloudVolume`: the same fields in the same order.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType, Reflect)]
pub struct CloudVolumeUniform {
    /// x: the base (Bevy y, the shadows' plane), y: the domain's height (`REFERENCE_HEIGHT`),
    /// z: the source's range (`source_range`), w: the horizon distance (`HORIZON`).
    pub slab: Vec4,
    /// x: the near step's length (`step_near`), y: light taps, z: the debug density
    /// multiplier (1 as designed), w: `LIGHT_THRESHOLD`.
    pub march: Vec4,
    /// x: `LIGHT_REACH`, y: the shell's radius (`shell_radius`), z: `STOP_TRANSMITTANCE`,
    /// w: `RAY_BUDGET` (density evaluations a ray).
    pub reach: Vec4,
    /// x: `G_FORWARD`, y: `G_BACK`, z: `BACK_WEIGHT`, w: `PHASE_CAP`.
    pub phase: Vec4,
    /// xyz: unit direction to the light, w: its strength 0..1.
    pub light_dir: Vec4,
    /// rgb: the direct light (linear sunlight × sky level × `SUN_GAIN`).
    pub light: Vec4,
    /// xy: uv scale (the cover's projection); zw unused.
    pub map: Vec4,
    /// x: `BASE_ROUND` (units), y: `sky_share` of the amount (an unresolved footprint's
    /// cover, `unresolved_sheet`), z: the refined march's coarse spacing (`coarse_spacing`); w unused.
    pub profile: Vec4,
    /// x: 1 when the view shows display values clipped (no Tony inverse), y: 1 to rotate the
    /// dither each frame (a temporal mode), z: the debug view (`CloudView::code`), w:
    /// `STEP_FOOTPRINT`.
    pub flags: Vec4,
    /// z: `NOISE_LO`, w: `NOISE_HI`; x, y unused.
    pub tone: Vec4,
    /// The vigour field's offsets (`vigour_offset` of `CloudCoverOutput::drift`): its first
    /// octave's and its second's.
    pub vigour: Vec4,
    pub vigour2: Vec4,
    /// x: `vigour_cells`, y: `VIGOUR_OCTAVE`, w: `BASE_RISE`.
    pub height: Vec4,
    /// x: the placement's cells a repeat, y: its threshold (volumetric_clouds_model2.rs
    /// `placement_threshold`), z: the domain's height, w: `SHEET`.
    pub field: Vec4,
    /// x: `VIGOUR_LOW`, y: `VIGOUR_HIGH`, z: `VIGOUR_POWER`, w: the weather's amount.
    pub scale: Vec4,
    /// The placement field's offsets per octave (`vigour_offset` of the drift in each
    /// octave's cells).
    pub place0: Vec4,
    pub place1: Vec4,
    /// xy: placement drift.
    pub place2: Vec4,
    /// The offsets' whole cells (`cell_offset`) as the lattice's integer bits: the vigour's two
    /// octaves (x, z each), the placement's first two, its third.
    pub cells_v: UVec4,
    pub cells_p: UVec4,
    pub cells_q: UVec4,
    /// Alternate fair bank placement, one offset per octave. XY are the f32
    /// fraction bits, ZW the wrapping integer cells, both from the same f64 drift.
    pub cross0: UVec4,
    pub cross1: UVec4,
    pub cross2: UVec4,
    /// The weather's type mix (`type_mix`; sheet, cumulus, tower), w 1 when forced.
    pub mix: Vec4,
    /// `TOWER_VIGOUR`, `TOWER_DEPTH`.
    pub tower: Vec4,
    /// x the fair lobes' strength (`PUFF`), y `TOWER_GAIN`; z, w unused.
    pub kind: Vec4,
    /// Per type its knots (`KNOTS_SHEET`, `KNOTS_CUMULUS`, `KNOTS_TOWER`), four and four.
    pub knot_s0: Vec4,
    pub knot_s1: Vec4,
    pub knot_c0: Vec4,
    pub knot_c1: Vec4,
    pub knot_t0: Vec4,
    pub knot_t1: Vec4,
    /// `CAL_COVERS` (the first four, the last four) and `EXTINCTION_TABLE` (likewise).
    pub cal_c0: Vec4,
    pub cal_c1: Vec4,
    pub cal_k0: Vec4,
    pub cal_k1: Vec4,
    /// The drift's phase in the noise textures' repeats: xy the base's, zw the erosion's.
    pub nphase: Vec4,
    /// One over the base's and the erosion's repeats, the carve's and the erosion's strengths.
    pub nscale: Vec4,
    /// The base's side and last level, the erosion's side and last level.
    pub nlevel: Vec4,
    /// `NOISE_LOBE` (x, y).
    pub nlobe: Vec4,
    /// `ERODE_MEANS` (xyz).
    pub nband: Vec4,
    /// `NOISE_ERODE` (x, y).
    pub nerode: Vec4,
    // detail (stage 2h)
    /// z: the wisps' strength (volumetric_clouds_wisp.rs `wisp_block`), w the view's reciprocal trace
    /// tile side (1 for a view without tiles); x, y unused.
    pub dshape: Vec4,
    // light volume (stage 2g)
    /// The light volume's block (#3032 stage 2g): zero from `uniform`, filled in the render
    /// world for the frame's camera (volumetric_clouds_lightvol.rs `lv_fill`).
    pub lv: Vec4,
    pub lv_near: Vec4,
    pub lv_far: Vec4,
    pub lv_size: Vec4,
    pub lv_cam: Vec4,
    // light (stage 2e)
    // volumetric_clouds_light.rs `lighting` packs these.
    /// y: the column depth per unit height share (`table_depth` x density x `MEAN_SHAPE`); z: the ambient's
    /// fall per optical depth (`AMBIENT_FALL`); w: the direct light's weight (the `SUN` aid); x unused.
    pub lmode: Vec4,
    /// rgb: the weighted light from above (linear, bounded); w unused.
    pub lupper: Vec4,
    /// rgb: the weighted ground light; w unused.
    pub llower: Vec4,
    /// x: the second octave's weight (the first's is 1 - x), y: its depth factor, z: its phase's
    /// eccentricity factor, w: the forward lobe's weight aid.
    pub loct: Vec4,
    /// x: the back-scatter floor's length (units) and y its most, both times the aid; z, w: the
    /// light's elevation sines over which a measured depth takes over the light from above.
    pub lfloor: Vec4,
    /// x: the powder darkening's share (the `POWDER` aid times `POWDER_SHARE`, at most 1); y, z, w unused.
    pub lpowder: Vec4,
    /// x: the light's filter cell, a light volume level's spacing (0 here; set in each level's snapshot and
    /// the trace's uniform, volumetric_clouds_lightvol.rs `lv_light_cell`); y, z, w unused.
    pub lcell: Vec4,
    /// Actual diffuse sky at the horizon and at 20 degrees, scaled as the sky dome is.
    /// The w components hold the air strength and the worldspace's ground reference.
    pub air_low: Vec4,
    pub air_high: Vec4,
    /// x: the largest longitudinal stride (REFINED_STRIDE), w: 1 to reuse a neighboring cell's light.
    pub families: Vec4,
}

/// volumetric_clouds.wesl `CloudCompose`: x 1 when the view shows display values clipped (no
/// Tony inverse); y 1 to hold (the proxy drawn, adding nothing, while its pipeline is asked for
/// and the flat layers still show); z 1 when Physical lighting uses linear medium + bicubic far
/// upsample; w unused.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType, Reflect)]
pub struct CloudComposeUniform {
    pub flags: Vec4,
}

/// Uniform uploaded to `@group(2) @binding(0)` of `medium_trace.wesl` (via
/// `cloud_archetype_march.wesl`) under Physical lighting. Layout: 576 bytes (36 × vec4: 14
/// the look's, 22 the lab's).
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct CloudArchetypeUniform {
    pub weights: Vec4,
    pub map_xform: Vec4,
    pub domain: Vec4,
    pub light_dir: Vec4,
    pub sun_color: Vec4,
    pub sky_upper: Vec4,
    pub sky_horizon: Vec4,
    pub ground_bounce: Vec4,
    /// rgb: linear lightning flash radiance from `SkyState::flash` (zero when not flashing);
    /// w: overcast/storm billow contrast gain.
    pub flash: Vec4,
    /// xyz: world-space (Bevy) center of the active lightning strike inside the cloud shell
    /// (Bauer 2019 slide 40); w: inverse falloff radius (`1.0 / LIGHTNING_STRIKE_RADIUS`).
    pub flash_pos: Vec4,
    /// xy: `archetype_wind`, the drift in world units for the noise and the curl;
    /// z: detail mip bias offset (default -1.0); w: low-sun underside grazing gain (`sunset`, default 1.0).
    pub wind: Vec4,
    /// `ShapeParams` for the fair and broken layers: y the threshold `t` on their percentile,
    /// z the window; x (1.0); w body curl-warp floor (`bodywarp`, default 0.25).
    pub shape: Vec4,
    /// xy: the column's top at vigour 0 and 1; zw: the cloud type at vigour 0 and 1.
    pub shape2: Vec4,
    /// The fair and broken layers: x the shape noise's carve, y and z the detail volume's
    /// measured means as wisps and as billows (`CloudArchetypeAssets::detail_means`), w the
    /// stops of the mantle (`mantle_extinction`).
    pub carve: Vec4,
    /// LAB (`cloud_lab`): light model, edge ramp, sun reach, second octave's depth share.
    pub lab0: Vec4,
    /// LAB: detail carve gain, ambient gain, direct gain, height bend gain.
    pub lab1: Vec4,
    /// LAB: back-scatter floor, up/down tap reach, curl displacement gain, sky light floor.
    pub lab2: Vec4,
    /// LAB light 2: the two lobes, the second octave's weight, the cap on a lobe's peak.
    pub lab3: Vec4,
    /// LAB light 2: gains on the zenith, the horizon ring, the ground and the low-sun veil.
    pub lab4: Vec4,
    /// LAB: in-cloud step share, ambient dimming by sun depth, detail carve rescale, cirrus strength.
    pub lab5: Vec4,
    /// LAB: x cirrus mip delta, y cirrus bend gain, z shadow mode (0 legacy 6-tap, 1 blurred shadow
    /// field + 2 local taps, 2 blurred shadow field + 1 local tap), w local billow shadow gain.
    pub lab6: Vec4,
    /// LAB: x 3rd deep diffusion octave attenuation (`att2`), y 3rd octave weight (`w2`),
    /// z crown edge ramp (`edgetop`), w base edge ramp (`edgebot`).
    pub lab7: Vec4,
    /// LAB: x vigour tower exponent (`tower`), y shape-volume vertical stretch (`yshape`),
    /// z phase mode (`phase`: 0 dual HG, 1 Draine + soft g1), w far horizon haze assist (`farhaze`).
    pub lab8: Vec4,
    /// LAB edges (`EdgeLab`): x `feather`, y `vapour`, z `toe`; w unused (0).
    pub lab9: Vec4,
    /// LAB variety: xy unused (0), z `carvevar`, w `shapewarp`.
    pub lab10: Vec4,
    /// LAB variety: x `shapemix`, y `shapescale`; zw unused (0).
    pub lab11: Vec4,
    /// LAB per-cloud range (`EdgeLab`): x `varsoft`; yzw unused (0).
    pub lab12: Vec4,
    /// LAB x `softshade` (`EdgeLab::uniform_soft_shade`), y `fringe`
    /// (`EdgeLab::uniform_fringe`), z `overhaze` (`EdgeLab::uniform_over_haze`, read by
    /// medium_trace.wesl), w `highbreak` (`EdgeLab::uniform_high_break`). The slot keeps the
    /// slots after it in their places.
    pub pad13: Vec4,
    /// LAB per-cloud body (`EdgeLab::uniform_cloud`): x the depth of the thinning (`vardens`),
    /// y `varcarve`, z `varwarp`, w `varmix`.
    pub lab14: Vec4,
    /// LAB day deal (`day_deal_terms`): x the day's deal, y the next day's, z the turn toward it.
    pub lab15: Vec4,
    /// LAB thickness (`EdgeLab::uniform_thin`): x `thinfade`, y `thinstart`; zw 0.
    pub lab16: Vec4,
    /// LAB form (`EdgeLab::uniform_form`): x `varsize`, y `tufts`, z `varflat`, w `fragments`.
    pub lab17: Vec4,
    /// LAB deck (`EdgeLab::uniform_deck`): x `relief`, y `deckshade`, z `storm`, w `lidcap`.
    pub lab18: Vec4,
    /// LAB: x `varheight` (`EdgeLab::uniform_height`); the high layer (`high_layer_terms`):
    /// y its amount (0 off), z its scale, w its wispiness.
    pub lab19: Vec4,
    /// LAB high layer: xy its own drift in world units (`high_drift`), z the shipped cirrus
    /// veil's fade (`high`, less while the layer's amount is small: `high_layer_terms`), xyz all
    /// 0 with the layer off; w `deckfog` (`EdgeLab::uniform_deck_fog`, read by medium_trace.wesl).
    pub lab20: Vec4,
    /// LAB: x the high layer's form centre for the day (`high_day_terms`: 0 cirrocumulus cells
    /// .. 0.5 mixed cells dissolving downwind into fibres .. 1 cirrus fibres; 0 with the layer
    /// off); y `underlight` by the storm weight (`EdgeLab::uniform_under_light`); z the high
    /// layer's second drift phase's fade and w its side (`high_drift`; both 0 away from a wrap
    /// and with the layer off).
    pub lab21: Vec4,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct ShotRingUniform {
    /// Game x/y, surface height, and wrapped shader start time plus one. Empty slots are zero.
    pub point_time: Vec4,
    /// Unit projectile direction projected onto the surface, or the axis of a blast's fallout.
    pub travel: Vec2,
    pub receiver: u32,
    /// 0 for a bullet, 1 for a heavy projectile crossing, 2 for a blast.
    pub kind: u32,
    /// Horizontal spread and vertical strength of a blast, relative to the authored column.
    pub blast_scale: Vec2,
}

#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct WaterParams {
    pub shallow: Vec4,
    pub deep: Vec4,
    pub reflection: Vec4,
    pub sky_upper: Vec4,
    pub sky_horizon: Vec4,
    pub above_fog: Vec4,
    pub under_fog: Vec4,
    pub surface: Vec4,
    pub layers: [Vec4; 3],
    /// Bevy y of the plane the reflection texture shows, and 1 when it is in use.
    pub reflection_plane: Vec4,
    /// Ripple grid: game x, y of its corner, units per cell, height scale (0: none).
    pub ripple: Vec4,
    /// Shore fade: the depth falloff's start and end in units of water crossed, and 1
    /// when the type has one (`fnv_world::sky::Water::edge_falloff`).
    pub edge: Vec4,
    /// Visibility probe: Bevy y of the plane, whether to count it, and the two 16-bit
    /// halves of the probe generation (`crate::reflection`, #1060).
    pub seen_plane: Vec4,
    /// Direction toward the outdoor sun (Bevy axes) and daylight strength.
    pub water_sun: Vec4,
    /// Where the reflection texture holds a point: the clip-from-world matrix the mirror
    /// camera was placed by (the main camera's, without temporal jitter), used for the
    /// lookup in place of the drawing camera's own while `reflection_plane.w` is 1
    /// (`crate::reflection::reflection_lookup`, #5071). Identity while unused.
    pub reflection_clip_from_world: Mat4,
    pub shot_rings: [ShotRingUniform; MAX_SHOT_RINGS],
}

/// medium_trace.wesl `MediumTrace`: the same fields in the same order.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct MediumTraceUniform {
    /// The camera's rotation times the inverse of its unjittered projection.
    pub world_from_clip: Mat4,
    /// xyz: the camera's position, w: the cast ray's spread (`ray_spread`).
    pub origin: Vec4,
    /// x, y: the buffer's size; z: the frame number modulo 64; w: `RAY_END`.
    pub grid: Vec4,
    /// The default mode's cast pattern: x the phase (the cycle of `corner`, advanced on each
    /// whole reconstruction), y the start offsets (`RayOffsets::code`), z the tile side (1, 2 or
    /// 3, `TILE_SIDE`); w is the height of the water plane above a mirror eye, zero for the main view.
    pub tiles: Vec4,
}

/// medium_resolve.wesl `MediumResolve`: the same fields in the same order.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct MediumResolveUniform {
    /// As `MediumTraceUniform::world_from_clip`, this frame.
    pub world_from_clip: Mat4,
    /// Last frame's unjittered projection times the inverse of last frame's camera rotation: a
    /// point relative to last frame's camera into last frame's clip space.
    pub prev_clip_from_rel: Mat4,
    /// Last frame's `MediumTraceUniform::world_from_clip`: the history's own rays, to carry its
    /// distance into this frame's camera.
    pub prev_world_from_clip: Mat4,
    /// xyz: this frame's camera position minus last frame's; w: 1 while the history holds (no
    /// cut), else 0.
    pub delta: Vec4,
    /// x, y: the buffer's size; z: the phase; w: the fresh share's floor.
    pub grid: Vec4,
    /// x: the debug view's code (`DebugView::code`); y, z: `MOTION_FROM`, `MOTION_FULL`;
    /// w: the moving share (`NVF_PLAY_DEBUG_MEDIUM_FRESH_MOVING`).
    pub params: Vec4,
    /// x: the clamp's code (`HistoryClamp::code`); y: the variance clip's k; z: the history filter; w unused.
    pub clamp_mode: Vec4,
    /// x: the tile side (1, 2 or 3, as `MediumTraceUniform::tiles` z); y: the distance view's
    /// white (the source's range, `SourceFrame::distance_scale`); z, w unused.
    pub pattern: Vec4,
}

/// Uniform uploaded for both the compute pass (`physical_aerial_lut.wesl`) and fragment/cloud
/// readers (`physical_aerial.wesl`, `medium_trace.wesl`). Layout: 304 bytes (std140). Filled from
/// the air's description (`medium::PhysicalAir::uniform`).
#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct PhysicalAerialUniform {
    pub world_from_clip: Mat4,
    pub unjittered_clip_from_world: Mat4,
    pub sun_dir: Vec4,
    /// x: the march's farthest distance (game units); y: km per game unit
    /// (`effective_km_per_unit`); z: physical weight [0, 1]; w: weather fog alpha. The LUT
    /// shader uses y both for each step's optical length and for the sampled position along the
    /// ray (`mid_km`, hence the altitude and density profile), holding y at least `1e-7`.
    pub params: Vec4,
    pub weather_fog: Vec4,
    pub weather_range: Vec4,
    /// x: overcast [0, 1], y: rain/precip [0, 1], z: mist extinction (km^-1), w: mist scale height (km).
    pub mist: Vec4,
    /// A visual preset's sky terms (`tone_presets.rs`): x its lighting `sky` multiplier for the
    /// time of day outdoors, y its atmosphere `sky_saturation` (both 1 unchanged); z the twilight
    /// gate's lower edge for the half of the day (sky.rs `SkyState::twilight_gate_low`, #8403;
    /// not a preset term, carried in a spare component); w unused. The LUT shader grades the
    /// air's light by x and y as sky.rs grades the fog colour it replaces
    /// (`apply_sky_color_preset`); the transmittance is left as it is.
    pub preset: Vec4,
    // The air's description (physical_aerial/medium.rs `PhysicalAir`, #6469), appended so the
    // fields above keep their offsets (distant_lights.wesl reads them).
    /// rgb: the clouds' haze colour (cloud_archetypes.rs `archetype_sky_horizon`, before the
    /// preset's grade), w: the sunbeams' Henyey-Greenstein g.
    pub air_haze: Vec4,
    /// The aerial table's Mie terms: x scattering per km, y extinction per km, z the
    /// Cornette-Shanks g, w the direct sun's share.
    pub air_mie: Vec4,
    /// The sunbeams below the cloud deck: x extinction per game unit, y scale height (game
    /// units), z optical depth cap, w phase cap.
    pub air_beam: Vec4,
    /// rgb: the beams' light when w is 1; w 0: the clouds' own sun colour (`vc_arch.sun_color`).
    pub air_sun: Vec4,
    /// The aerial table's far air floor: x 1 gathers the low air along a rising ray, 0 takes the
    /// end's height alone (the floor before it, `NVF_PLAY_DEBUG_LOW_AIR=0`); y, z, w unused.
    pub air_floor: Vec4,
}

#[derive(Component, ExtractComponent, Clone, Copy, ShaderType)]
#[extract_app(bevy::render::RenderApp)]
pub struct UnderwaterCaustics {
    pub world_from_view: Mat4,
    // Perspective x/y scales, near plane, time.
    pub projection: Vec4,
    pub viewport: Vec4,
    pub sun: Vec4,
    // Surface height, minimum cell x/y, cell size.
    pub water: Vec4,
    // Effective camera fog near, far and alpha; written by underwater_fog in PostUpdate.
    pub fog: Vec4,
    // Matching-height, loaded water planes, one bit per cell (row-major).
    pub wet: UVec4,
    // xy: the NDC shift the view's jitter gave the depth this frame (`jitter_ndc`); zero
    // without jitter. Written in the render world by `follow_jitter`.
    pub jitter: Vec4,
}

/// Heat haze on a camera, kept up to date by `follow_weather` (heat_haze.wesl `Haze`, the
/// same fields in the same order).
#[derive(Component, ExtractComponent, Clone, Copy, Default, ShaderType)]
#[extract_app(bevy::render::RenderApp)]
pub struct HeatHaze {
    /// x: strength (0..1; 0: the pass does not run), y: the most a pixel moves at strength 1
    /// per line of the picture (`AMPLITUDE_AT_1080` / 1080 × the debug scale), z: the
    /// projection's near plane, w: 1 to draw the mask (debug view), 0 the picture.
    pub params: Vec4,
    /// x, y: the projection's x and y scale; z: distance beyond which the depth is the sky
    /// dome's; w: `HORIZONTAL_SHARE`.
    pub proj: Vec4,
    /// xyz: the world's up in view space; w unused.
    pub up: Vec4,
    /// x: `FAR_START`, y: `FAR_FULL`, z: `SKY_SHARE`, w: the nearest distance a
    /// displaced read may show (`FAR_START`).
    pub far: Vec4,
    /// Degrees: `UP_FULL_DEG`, `UP_ZERO_DEG`, `DOWN_FULL_DEG`, `DOWN_ZERO_DEG`.
    pub elevation: Vec4,
    /// The two noise layers' cells across and down per picture height (xy, zw).
    pub scales: Vec4,
    /// The two noise layers' offsets in cells (xy, zw), within one period.
    pub scroll: Vec4,
}

/// The `GrassParams` uniform of grass.wesl.
#[derive(Clone, Copy, Debug, Default, ShaderType, Reflect)]
pub struct GrassParams {
    /// xyz: wind direction (Bevy world space, horizontal, unit); w: how far a vertex with
    /// sway weight 1 moves (game units).
    pub wind: Vec4,
    /// x: wave angular speed (rad/s); y: distance at which the grass starts to go; z:
    /// distance over which it goes (game units); w: the shape's tuft height before the plant's
    /// scale (game units), for the canopy's root shading (grass.wesl `NVF_CANOPY`).
    pub motion: Vec4,
    /// x: factor on the ambient light; y: factor on every other light (the sun).
    pub light: Vec4,
    /// Parameters before the most recent change; used only on that rendered frame.
    pub previous_wind: Vec4,
    pub previous_motion: Vec4,
    /// x: rendered frame of the change (FrameCount increments in Last).
    pub change_frame: UVec4,
    /// x: the shape's reach from its foot across (game units, before the plant's scale, at
    /// least 4), for the instanced path's tuft normals (grass.wesl `GRASS_TUFT_NORMALS`);
    /// yzw unused.
    pub shape: Vec4,
}

/// Sun shafts on a camera, kept up to date by `follow_sun`.
#[derive(Component, ExtractComponent, Clone, Copy, Default, ShaderType)]
#[extract_app(bevy::render::RenderApp)]
pub struct LightShafts {
    /// x, y: the sun on the screen (uv, may lie outside 0..1), z: strength (0: none this
    /// frame), w: the picture's width / height.
    pub sun: Vec4,
    /// rgb: tint (display values), w: length (share of the way to the sun).
    pub tint: Vec4,
    /// x: source radius, y: distance (game units) beyond which the depth is the sky dome's,
    /// z: the projection's near plane, w unused.
    pub source: Vec4,
}

/// The `TreeWind` uniform of tree.wesl.
#[derive(Clone, Copy, Debug, Default, ShaderType, Reflect)]
pub struct WindParams {
    /// xyz: wind direction (Bevy world space, horizontal, unit); w: strength 0-1.
    pub wind: Vec4,
    /// x: unused (time comes from the view globals); y: rock angular speed; z: rustle
    /// angular speed (rad/s); w: tree height in the mesh's own units.
    pub motion: Vec4,
    /// Wind before the most recent change, used only on that rendered frame.
    pub previous_wind: Vec4,
    /// x: rendered frame of the change (FrameCount increments in Last).
    pub change_frame: UVec4,
    /// Leaf cards: the crown sphere in the mesh's own units (centre xyz, radius w), where
    /// the sun's shadow on the cards is taken (tree.wesl `NVF_CROWN_SHADOW`); zero on
    /// bark and billboards.
    pub crown: Vec4,
}

/// medium_air_grid.wesl `AirLightVolume` (binding 8), field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct AirLightVolume {
    /// x the strength, y and z the low-sun band, w 1 for the volume alone.
    pub cloud: Vec4,
    /// The surfaces' window.
    pub window: LightVolumeWindow,
}

/// One local point or spot light in `medium_air_local.wesl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct AirLocalLight {
    /// xyz: world position; w: 1 / range^2.
    pub pos_inv_r2: Vec4,
    /// rgb: Physical linear HDR radiance; w: range (world units).
    pub color_range: Vec4,
    /// xyz: unit forward direction for spot lights; w: cos(outer_angle), or -2.0 for point lights.
    pub dir_outer: Vec4,
    /// x: cos(inner_angle) for spot lights; yzw: unused.
    pub spot: Vec4,
}

#[derive(ShaderType, Clone, Copy, Debug, Default)]
pub struct CloudIblUniform {
    pub sun_color: Vec4,
    pub sun_dir: Vec4,
    pub cam_mip: Vec4,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct SsgiUniform {
    pub params: Vec4,
    pub proj: Vec4,
    pub render_scale: Vec4,
    pub flags: Vec4,
}

#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
pub struct SsssUniform {
    pub params: Vec4,
    pub rect: Vec4,
    pub kernel: [Vec4; TAPS],
}

/// [design] terrain_capture.wesl `SurfaceCapture`.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType, Reflect)]
pub struct SurfaceCaptureUniform {
    /// Linear material colour; alpha the material's opacity.
    pub colour: Vec4,
    /// The texture coordinate transform's x axis (xy) and y axis (zw).
    pub uv_axes: Vec4,
    /// xy the transform's translation; z 1 with a diffuse texture; w 1 for a layer.
    pub uv_offset_flags: Vec4,
    /// [design] #2551: x the world units per texture repeat of an anti-tiled source
    /// (`NifSurface::terrain_repeat`), 0 when the source reads its texture plainly; y, z, w
    /// unused.
    pub anti_tiling: Vec4,
}

/// What the GPU gets (`taa.wesl` `Taa`).
#[derive(Clone, Copy, Default, ShaderType)]
pub struct TaaUniform {
    pub reproject: Mat4,
    /// x near, y camera-locked distance, z reset, w unused.
    pub params: Vec4,
    /// x still blend, y moving blend, z fast (pixels), w unused.
    pub blend: Vec4,
}

/// The numbers of `vats_mask.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub struct MaskUniform {
    /// The fill's colour and how much of it covers the part.
    pub fill: Vec4,
    /// The outline's colour.
    pub line: Vec4,
    /// A pixel of the mask as a part of it (x, y), the outline's width and the lines'
    /// period, both in pixels.
    pub shape: Vec4,
    /// What is left of the fill on a line's faint half, above what the mask is the
    /// part's, and how much of the fill and the outline is drawn now (the pulse).
    pub more: Vec4,
}
