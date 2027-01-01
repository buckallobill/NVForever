//! Command-line grammar and values, independent of engine initialization.
use clap::Parser;
use std::path::PathBuf;

pub const MASTERS: [&str; 10] = [
    "FalloutNV.esm",
    "DeadMoney.esm",
    "HonestHearts.esm",
    "OldWorldBlues.esm",
    "LonesomeRoad.esm",
    "GunRunnersArsenal.esm",
    "ClassicPack.esm",
    "MercenaryPack.esm",
    "TribalPack.esm",
    "CaravanPack.esm",
];

/// NVForever: Fallout: New Vegas on your own game data.
///
/// With no argument that chooses a world or a mode it opens on the main menu (as
/// `--play --menu`). The free-camera explorer needs `--explore`, or `--cell`, `--pos` or
/// another world argument without `--play`. Without the schema options the schemas are
/// read from `schemas/` beside the program when it is there (the release archive).
#[derive(Parser, Clone)]
#[command(name = "nvforever", version, group(clap::ArgGroup::new("pilot_mode").args(["pilot", "pilot_batch", "pilot_follow"])))]
// What --benchmark-out goes with: a benchmark or a settings sweep.
#[command(group(clap::ArgGroup::new("benchmark_runs").args(["benchmark", "benchmark_sweep"]).multiple(true)))]
pub struct Args {
    /// On Windows, use the parent terminal or open a console for this game run.
    #[cfg(windows)]
    #[arg(long)]
    pub console: bool,
    /// Carries the Android launcher's renderer defaults across an in-app restart.
    #[cfg(any(target_os = "android", test, feature = "test-support"))]
    #[arg(id = "android_player_start", long = "android-player-start", hide = true)]
    pub _android_player_start: bool,
    /// The game's folder or its Data folder (read-only). Defaults to $NVFOREVER_DATA, else
    /// the folder stored in NVForever.ini, else it is asked for (setup.rs). After start-up
    /// it is always the Data folder.
    #[arg(long, env = "NVFOREVER_DATA")]
    pub data: Option<PathBuf>,
    /// Plugins in load order (default: those turned on in NVForever's own plugins.txt in
    /// its home; with --data, the base game and the DLC masters present).
    #[arg(long, num_args = 1.., default_values_t = MASTERS.map(String::from))]
    pub plugins: Vec<String>,
    /// A Mod Organizer 2 instance folder: its profile's mods are merged over Data and its
    /// plugins load, with MO2 closed (issue #1526).
    #[arg(long, value_name = "INSTANCE")]
    pub mo2: Option<PathBuf>,
    /// With `--mo2`, the profile in that instance (default: the instance's selected_profile).
    /// Without `--mo2`, the launcher profile under `<home>/profiles/<name>` (maintainer decision on #7235).
    #[arg(long, value_name = "NAME")]
    pub profile: Option<String>,
    /// An enabled mod folder, lowest priority first. Repeat for each folder. The launcher
    /// passes these. The game does not read `mod-order.txt`. With neither this nor
    /// `--no-mod-layers`, every mod folder is a layer in name order, and folder on/off is
    /// not applied.
    #[arg(long = "mod-layer")]
    pub mod_layers: Vec<PathBuf>,
    /// Layer none of the launcher's mod folders (used when the launcher has all folders off).
    #[arg(long)]
    pub no_mod_layers: bool,
    /// Disable all code mods for this run.
    #[arg(long)]
    pub no_codemods: bool,
    /// Load an extra code-mod folder and allow reloading that folder from the console.
    #[arg(long, value_name = "FOLDER")]
    pub codemod: Option<PathBuf>,
    /// Enable Code Mods 0.3 live dev mode (file-watcher hot-reload & sandboxed REPL).
    #[arg(long)]
    pub codemod_dev: bool,
    /// Open Code Mod DevTools on boot when developer mode is enabled (test aid).
    #[arg(long)]
    pub codemod_dev_open: bool,
    /// Record schema directory.
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv"))]
    pub esm_schema: PathBuf,
    /// NIF schema directory.
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/nif"))]
    pub nif_schema: PathBuf,
    /// Worldspace Editor ID or FormID.
    #[arg(long, default_value = "WastelandNV")]
    pub world: String,
    /// Start in this exterior cell: Editor ID (e.g. Goodsprings) or "x,y".
    #[arg(long, default_value = "Goodsprings", allow_hyphen_values = true)]
    pub cell: String,
    /// Start at this game position "x,y,z" instead of above the cell's centre.
    #[arg(long, allow_hyphen_values = true)]
    pub pos: Option<String>,
    /// Compass heading in degrees (0 north, 90 east).
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    pub heading: f32,
    /// Pitch in degrees (negative looks down).
    #[arg(long, default_value_t = -10.0, allow_hyphen_values = true)]
    pub pitch: f32,
    /// Cells loaded around the camera's cell in each direction (2: the 5 x 5 cells of
    /// the game's uGridsToLoad=5, its default and the owner's INI value).
    #[arg(long, default_value_t = 2)]
    pub radius: i32,
    /// Time of day in hours (0-24). Direct starts default to noon.
    #[arg(long)]
    pub hour: Option<f32>,
    /// Weather Editor ID or load-order FormID, kept for the whole run (default: the
    /// weather system's rolls, docs/spec-notes/world.md §6; the parity lab's frames pin it).
    #[arg(long)]
    pub weather: Option<String>,
    /// During play, fade to this weather Editor ID, hold it briefly, then fade back to --weather
    /// (a developer aid, dev_aids.rs: a release build does not know the option).
    #[cfg(any(test, feature = "test-support", debug_assertions, feature = "dev-aids"))]
    #[arg(long, requires_all = ["play", "weather"], conflicts_with = "still_sky")]
    pub preview_weather: Option<String>,
    /// Seed of the weather rolls (default: a fixed one, so every run rolls the same).
    #[arg(long)]
    pub weather_seed: Option<u64>,
    /// A loaded game's weather: shown at the start and kept while the weather system
    /// lists it (not a pin, unlike --weather).
    #[arg(skip)]
    pub start_weather: Option<String>,
    /// A loaded game's GameDaysPassed, for the sky alone ([`start_days`]).
    #[arg(skip)]
    pub sky_day: Option<f32>,
    /// Override the weather's fog distances: "near,far" in game units.
    #[arg(long)]
    pub fog: Option<String>,
    /// Distant object LOD blocks out to this distance in game units (the game's
    /// fBlockLoadDistance; default the owner's INI value) [hypothesis: lod.rs]; the
    /// terrain reaches at least as far. 0 drops only the object blocks: --no-lod turns
    /// off all distant LOD (terrain, water, objects and trees).
    #[arg(long, default_value_t = 125_000.0)]
    pub lod_distance: f32,
    /// Distant terrain LOD chunks (and the distant water on them) out to this distance in
    /// game units, or to --lod-distance when that is larger (default calibrated at one
    /// pose above Goodsprings, #3055) [observed + hypothesis: lod.rs].
    #[arg(long, default_value_t = 250_000.0)]
    pub lod_terrain_distance: f32,
    /// Finest terrain LOD (level 4) within this distance (fBlockLoadDistanceLow).
    #[arg(long, default_value_t = 50_000.0)]
    pub lod_near_distance: f32,
    /// Coarser terrain LOD splits while the camera is nearer than this x its side
    /// (fSplitDistanceMult).
    #[arg(long, default_value_t = 1.5)]
    pub lod_split: f32,
    /// Distant trees drawn as billboards out to this distance (fTreeLoadDistance), at most
    /// --lod-distance: the Tree distance slider's start (a kept or moved slider wins); 0:
    /// none, whatever the slider.
    #[arg(long, default_value_t = 40_000.0)]
    pub tree_distance: f32,
    /// Do not draw distant LOD.
    #[arg(long)]
    pub no_lod: bool,
    /// Draw every room of an interior: no room and portal culling (rooms.rs).
    #[arg(long)]
    pub no_room_culling: bool,
    /// Occlusion planes hide nothing (rooms.rs, occlusion.rs).
    #[arg(long)]
    pub no_occlusion_planes: bool,
    /// Use the occlusion planes of exterior cells too (off by default: some poke out of
    /// their walls and would hide what is seen over them; occlusion.rs).
    #[arg(long)]
    pub occlusion_planes_outdoors: bool,
    /// Seconds a streamed cell takes to fade in or out against the distant LOD; 0 swaps
    /// at once (fade.rs).
    #[arg(long, default_value_t = 1.0)]
    pub cell_fade: f32,
    /// Do not generate distant terrain from the landscape records; draw only the game's
    /// LOD chunks (docs/design/generated-lod.md).
    #[arg(long)]
    pub no_lodgen: bool,
    /// Generate distant terrain even where a mod ships its own; by default the mod's is
    /// drawn there (docs/design/generated-lod.md).
    #[arg(long)]
    pub lodgen_over_mods: bool,
    /// Generated terrain replaces the game's level-4 LOD within this many 4-cell chunks.
    #[arg(long, default_value_t = 4)]
    pub lodgen_radius: i32,
    /// Generated terrain: diffuse texels per chunk side (power of two; normals get half).
    #[arg(long, default_value_t = 1024)]
    pub lodgen_res: usize,
    /// Generated terrain: mesh vertex step in landscape grid vertices (1, 2, 4, 8, 16 or 32).
    #[arg(long, default_value_t = 2)]
    pub lodgen_step: usize,
    /// Game days passed at the start of a new game, whole days (default: the GameDaysPassed
    /// global). A loaded save keeps its own game day; only the sky of a save made before
    /// saves held the day starts on this, until it follows the game.
    #[arg(long)]
    pub day: Option<f32>,
    /// Do not apply the image-space grade (the worldspace's image space and the weather's
    /// adapters, an interior cell's own image space), for comparisons.
    #[arg(long)]
    pub no_grade: bool,
    /// Put an image space modifier on the screen, by Editor ID or 0xFormID, for looking
    /// at one outside the scripts that play it: an animated one plays again and again, a
    /// second apart; with `@<seconds>` it is held at that time after its start
    /// (docs/spec-notes/image-modifiers.md §6). Repeatable.
    #[arg(long, value_name = "MODIFIER[@SECONDS]")]
    pub imod: Vec<String>,
    /// Play this image space modifier (Editor ID or 0xFormID) when the player dies, on
    /// top of the death camera's own blur (`death_cam.rs`).
    #[arg(long, value_name = "MODIFIER")]
    pub death_imod: Option<String>,
    /// The sun casts shadows; with --play it does unless --no-sun-shadows is given (owner
    /// 2026-10-26, once the first-person flicker was fixed; off from 2026-10-13 for their
    /// frame cost and that flicker). Runs without --play (screenshots, the parity lab)
    /// keep them off: the original game casts no sun shadows from the world
    /// (docs/spec-notes/world.md §6, "Sun path and shadows").
    /// `--sun-shadows=performance` chooses the cheaper mode (shadow_rate.rs); a bare
    /// `--sun-shadows` or `=quality` the default one.
    #[arg(long, value_enum, num_args = 0..=1, default_missing_value = "quality", require_equals = true)]
    pub sun_shadows: Option<SunShadowMode>,
    /// With --play: the sun casts no shadows (the settings page turns them on and off too).
    #[arg(long, conflicts_with = "sun_shadows")]
    pub no_sun_shadows: bool,
    /// Sun shadows reach this far from the camera (game units), with --sun-shadows or when
    /// turned on from the settings page; 0 keeps them off.
    #[arg(long, default_value_t = 8_000.0_f32)]
    pub shadow_distance: f32,
    /// Test aid: beyond 1,000 units of the camera a placed object casts no shadow when its
    /// bounding radius is under this part of its distance (its angular size in radians;
    /// shadow_thin.rs); 0, the default, lets everything cast as far as the shadows reach.
    #[arg(long, default_value_t = 0.0_f32)]
    pub shadow_thin: f32,
    /// ALC shadows (All Lights Cast): placed lights (lamps, fires, spot lights), muzzle
    /// flashes and explosions cast shadows within the shadow distance
    /// (light_shadows.rs): `--light-shadows=performance` draws their maps less often, a
    /// bare `--light-shadows` or `=quality` the default one, `=off` none (the default).
    /// Once any setting is saved, NVForever.ini's ALC shadows row wins over this flag.
    #[arg(long, value_enum, num_args = 0..=1, default_missing_value = "quality", require_equals = true)]
    pub light_shadows: Option<LightShadowMode>,
    /// Samples per pixel for anti-aliasing: 1 (off), 2, 4 or 8. The cut-out edges of
    /// alpha-tested shapes (plants, fences, hair, grass) are smoothed with it too, like
    /// the game's transparency multisampling; with 1 they are tested per pixel.
    #[arg(long, default_value_t = 4)]
    #[cfg_attr(any(target_os = "android", test, feature = "test-support"), arg(default_value_if("android_player_start", "true", "1")))]
    pub msaa: u32,
    /// Do not grow grass on the landscape (docs/spec-notes/grass.md).
    #[arg(long)]
    pub no_grass: bool,
    /// Grass is drawn in full up to this distance in game units (the game's
    /// fGrassStartFadeDistance; default the owner's INI value).
    #[arg(long, default_value_t = 7000.0)]
    pub grass_distance: f32,
    /// Grass goes over this distance beyond --grass-distance (the game's fGrassFadeRange).
    #[arg(long, default_value_t = 1000.0)]
    pub grass_fade_range: f32,
    /// Multiplier on every grass type's density (1: as the records say).
    #[arg(long, default_value_t = 1.0)]
    pub grass_density: f32,
    /// Factors on the ambient light and on the sun's light for grass, "ambient,sun"
    /// (docs/spec-notes/grass.md §5).
    #[arg(long, default_value = "1.3,0.25")]
    pub grass_light: String,
    /// Edge of the squares that each get one candidate plant per grass type, in game units
    /// (the game's iMinGrassSize; larger: sparser grass).
    #[arg(long, default_value_t = 80.0)]
    pub grass_min_size: f32,
    /// World units per terrain texture repeat (the game's is 256 [observed;
    /// docs/spec-notes/world.md §3 "Texture repeat"]).
    #[arg(long, default_value_t = 256.0)]
    pub terrain_tile: f32,
    /// Draw and collide the landscape on its stored triangles, not smoothed (#2149,
    /// `nvf_play::smooth_terrain`; the settings page's Smooth terrain row); the same as
    /// `--smooth-terrain off`, and wins over it.
    #[arg(long)]
    pub no_smooth_terrain: bool,
    /// How the landscape is smoothed: `off`, `2x2`, `4x4` (the default) or `4x4-near` (4 x 4
    /// near the camera, 2 x 2 further; #2676, `nvf_play::smooth_terrain`). Once any setting is
    /// saved, NVForever.ini's Smooth terrain row wins over this flag, as for every row.
    #[arg(long, value_name = "off|2x2|4x4|4x4-near", value_parser = parse_smoothing)]
    pub smooth_terrain: Option<Smoothing>,
    /// Do not draw models whose path contains any of these texts (diagnostics).
    #[arg(long, value_delimiter = ',')]
    pub hide: Vec<String>,
    /// Render, save a PNG here once the cells around the start are loaded, and exit.
    #[arg(long)]
    pub screenshot: Option<PathBuf>,
    /// Window size "WxH" (also the screenshot size).
    #[arg(long, default_value = "1280x800")]
    pub size: String,
    /// The window: `windowed` (of --size) or `borderless` (borderless full screen on the
    /// display chosen in Display settings, the primary display until one is chosen). With
    /// --play the settings page's Display group switches it too.
    #[arg(long, value_enum, default_value_t = WindowChoice::Windowed)]
    #[cfg_attr(any(target_os = "android", test, feature = "test-support"), arg(default_value_if("android_player_start", "true", "borderless")))]
    pub window: WindowChoice,
    /// The game's field-of-view setting in degrees (fDefaultFOV, default 75): the horizontal
    /// angle at 4:3; other aspects keep its vertical angle, so 16:9 is wider (75 → 91.3°
    /// horizontal) [hypothesis; docs/spec-notes/camera.md].
    #[arg(long, default_value_t = 75.0)]
    pub fov: f32,
    /// The field of view the first-person arms and weapon are drawn with, degrees as --fov
    /// counts them (fDefault1stPersonFOV, default 55; `player_body::FIRST_PERSON_FOV`):
    /// smaller draws them bigger and closer, larger smaller and further off. The world's
    /// view stays as --fov sets it.
    #[arg(long, default_value_t = 55.0_f32)]
    pub viewmodel_fov: f32,
    /// Added to the z of --pos (e.g. the eye height above a captured player position).
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    pub eye_height: f32,
    /// With --screenshot: seconds to wait after the start's cells are loaded (shaders
    /// compile meanwhile; longer to catch something moving, e.g. an --npc-travel NPC).
    #[arg(long, default_value_t = 4.0, requires = "screenshot")]
    pub screenshot_delay: f32,
    /// With --screenshot: also write the lab's frame document (fnv.frame/1) here.
    #[arg(long, requires = "screenshot")]
    pub frame_json: Option<PathBuf>,
    /// Multiplier on every light's brightness (LIGH colour × fade; 1 = as stored).
    #[arg(long, default_value_t = 1.0)]
    pub light_scale: f32,
    /// Test aid: fly forward at this speed (game units per second).
    #[arg(long, default_value_t = 0.0)]
    pub auto_fly: f32,
    /// Test aid: game time passes at this many game hours per real second (0: it stands
    /// still). Logs a "time-lapse" sample of the sun and light colours at every whole hour.
    #[arg(long, default_value_t = 0.0)]
    pub time_scale: f32,
    /// Test aid with --time-scale: also save a screenshot in this folder at every whole hour.
    #[arg(long, requires = "time_scale")]
    pub timelapse: Option<PathBuf>,
    /// Test aid with --timelapse: game minutes between saved frames (60: one per hour; a
    /// few minutes give frames for a video).
    #[arg(long, default_value_t = 60.0, requires = "timelapse")]
    pub timelapse_step: f32,
    /// Test aid: exit with success after this many seconds (smoke tests).
    #[arg(long)]
    pub run_seconds: Option<f32>,
    /// Do not draw the text overlay (implied by --frame-json, and by --play unless
    /// --overlay is given).
    #[arg(long)]
    pub no_overlay: bool,
    /// Where the game's threads run on a processor whose L3 cache is split into domains
    /// of different sizes (dual-CCD X3D Ryzens): `auto` puts them on the largest L3,
    /// `off` leaves them on every processor (cpu_placement.rs). Wins over NVForever.ini's
    /// `[Settings] cpu-cache-placement` for this run; without either, `auto`.
    #[arg(long, value_enum)]
    pub cpu_cache_placement: Option<CpuPlacement>,
    /// Show the frame rate counter, the performance overlay (perf_overlay/; a switch on the
    /// settings page too, its rows as the settings give them). Once any setting is saved, NVForever.ini's Frame rate counter
    /// switch wins over this flag, as for every switch.
    #[arg(long)]
    pub fps: bool,
    /// Latency reduction: AMD Anti-Lag or NVIDIA low latency through Vulkan, whichever the
    /// GPU's driver has, the driver keeping the CPU from preparing frames ahead of the GPU
    /// (anti_lag.rs, nv_low_latency.rs). Once any setting is saved,
    /// NVForever.ini's Latency reduction switch wins over this flag, as for every switch.
    #[arg(long)]
    pub latency_reduction: bool,
    /// Frame generation: `fsr` (the default with no value) for FSR 3.1's, a frame made between
    /// each two real frames from optical flow and the motion the upscaler gets (frame_gen.rs; needs
    /// --upscaler fsr or dlss, any mode, and vsync), or `dlss` for NVIDIA's DLSS Frame Generation
    /// through Streamline (dlss/frame_gen.rs; needs DLSS's frame generation files, an upscaler and
    /// vsync off), or `off`. Turns latency reduction on with it. Once any setting is saved,
    /// NVForever.ini's Frame generation row wins over this flag, as for every row.
    #[arg(long, num_args = 0..=1, default_missing_value = "fsr", value_parser = parse_frame_generation)]
    pub frame_generation: Option<FrameGenKind>,
    /// With --play: draw the text overlay (the developer's position, loading counts and
    /// key help), which the game leaves off (owner, list 5 item 68); the settings page's
    /// Developer group turns it on and off too.
    #[arg(long, conflicts_with = "no_overlay")]
    pub overlay: bool,
    /// The look: `vanilla` (the picture the parity and picture checks compare) or
    /// `enhanced` (ambient occlusion, finer and longer sun shadows, bloom, sharpening,
    /// 16x anisotropic filtering, sun shafts, screen-space water reflections; each also on
    /// the settings page, which also offers FXAA, SMAA or temporal anti-aliasing instead of --msaa;
    /// docs/design/graphics-enhanced.md). Default: vanilla (`graphics::PLAY_DEFAULT`); test
    /// runs (--screenshot, --timelapse, --frame-json, --run-seconds) always default to it.
    #[arg(long, value_enum)]
    pub graphics: Option<Preset>,
    /// FSR 3.1 upscaling (frame generation: --frame-generation). Replaces other anti-aliasing while on.
    /// Saved Graphics settings take precedence in normal play, as for other switches. The older
    /// form of `--upscaler fsr --upscaler-quality <mode>` (`off`: no upscaler); given with
    /// --upscaler, both must say the same. Off when neither is given.
    #[arg(long, value_enum)]
    pub fsr: Option<FsrMode>,
    /// The upscaler: off, fsr (FSR 3.1), sgsr2 (SGSR 2), dlss (NVIDIA DLSS through Streamline, with
    /// NVIDIA's files in the dlss folder beside the program; upscaler.rs, dlss/), bilinear (the
    /// scene drawn smaller and stretched, any GPU; upscaler/scale.rs) or metalfx, at
    /// --upscaler-quality. Saved Graphics settings take precedence in normal play, as for other
    /// switches. Streamline is loaded when the start chooses DLSS or the files are in the dlss
    /// folder; then every switch takes effect at once.
    #[arg(long, value_enum)]
    pub upscaler: Option<Upscaler>,
    /// The quality of --upscaler fsr or dlss (default: quality). Native AA reconstructs at
    /// full resolution (DLSS: DLAA).
    #[arg(long, value_enum)]
    pub upscaler_quality: Option<UpscaleQuality>,
    /// The DLSS model: default (NVIDIA's pick for each mode) or NVIDIA's preset k, l, m or j
    /// (upscaler.rs `DlssModel`, docs/dlss.md). Used while DLSS draws. Saved Graphics settings
    /// take precedence in normal play, as for other switches. Default: default.
    #[arg(long, value_enum)]
    pub dlss_model: Option<DlssModel>,
    /// Instead of --graphics: exactly these improvements on, by the settings page's keys
    /// (ambient-occlusion, fine-shadows, bloom, sharpen, anisotropic, light-shafts,
    /// water-reflections, water-effects, terrain-height-blend, terrain-anti-tiling, terrain-parallax, cloud-shadows, terrain-shadows, heat-haze, desert-haze, volumetric-clouds, volumetric-light, interior-beams, aerial-perspective, night-sky-detail, distant-lights, physical-pbr,
    /// subsurface-scattering, ssgi, screen-space-reflections, rt-bounce-light, rt-bounce-light-outdoors, rt-lamp-shadows, and mesh-terrain-blend, which no look turns on) and choices (fxaa, smaa or taa instead of --msaa;
    /// shadow-filter-hardware or shadow-filter-temporal; full-detail-7x7 or full-detail-9x9;
    /// distant-objects-8 or distant-objects-12; volumetric-clouds-performance or
    /// volumetric-clouds-high instead of volumetric-clouds, which is Normal; authored-reflections-scene,
    /// the Reflections on authored materials row's Scene, instead of its Sky and room; rt-bounce-look-softer or
    /// rt-bounce-look-pronounced instead of the bounce light's Faithful look), for comparing them one at a time.
    /// The switches on in vanilla are left on unless named off: no-glow, no-eye-adaptation,
    /// no-neon-glow, no-water-mirror, no-authored-materials, no-authored-reflections. The bounce
    /// light's outdoor part is off unless named (rt-bounce-light-outdoors, with rt-bounce-light);
    /// no-rt-bounce-light-outdoors is still taken and changes nothing.
    #[arg(long, value_delimiter = ',', conflicts_with = "graphics")]
    pub graphics_only: Option<Vec<String>>,
    /// Ambient occlusion on at this level whatever the look (--graphics, --graphics-only)
    /// says: `performance` (one slice direction a pixel instead of two, ssao.rs `AoLevel`) or
    /// `quality` (also a bare `--ambient-occlusion`). The settings page's Ambient occlusion row
    /// chooses Off, Performance or Quality too.
    #[arg(long, value_enum, num_args = 0..=1, default_missing_value = "quality", require_equals = true)]
    pub ambient_occlusion: Option<AoLevel>,
    /// Test aid: log the mean and the slowest frame time every this many seconds (real
    /// time), for measuring what a graphics switch costs; the picture is then not held to
    /// the display's refresh (no vsync).
    #[arg(long)]
    pub log_frame_times: Option<f32>,
    /// Test aid with --log-frame-times: frames a second at most for this run (0: none), the
    /// settings page's Frame rate limit, which --log-frame-times otherwise leaves off with
    /// the page's row (frame_pace.rs). For checking a cap on purpose, e.g. DLSS Frame
    /// Generation's Reflex limit (#2731, #2732: set before the window's swapchain exists).
    #[arg(long, requires = "log_frame_times")]
    pub frame_cap: Option<u32>,
    /// Test aid with --log-frame-times: after each logged period switch to the next of
    /// these sets of improvements, in a loop, starting with the first: `;`-separated,
    /// each `vanilla`, `enhanced` or keys as for --graphics-only; `no-sun-shadows` among
    /// a set's keys switches the sun's shadows off for it (e.g. `vanilla;no-sun-shadows`);
    /// `shadow-distance=<units>`, `cascades=<n>` (n cascades spaced as before #2843, not the
    /// modes' layouts) and `shadow-thin=<ratio>` change them.
    #[arg(long, requires = "log_frame_times", allow_hyphen_values = true)]
    pub graphics_cycle: Option<String>,
    /// Run a benchmark suite, a named stock scene, or a camera-path TOML/JSON file; `custom`
    /// runs every scene file in <engine home>/benchmark-scenes, and a scene of that folder
    /// runs alone by its id.
    #[arg(long, value_name = "SUITE|SCENE|FILE", conflicts_with_all = [
        "play", "explore", "screenshot", "timelapse", "frame_json", "run_seconds", "auto_fly",
        "graphics_cycle", "log_frame_times", "graphics_only", "frame_generation", "npc_packages",
        "npc_travel", "npc_sit", "follow_npc", "no_actors", "cell", "world", "pos", "heading",
        "pitch", "eye_height", "hour", "weather", "weather_seed", "day", "time_scale",
    ])]
    pub benchmark: Option<String>,
    /// Benchmark these graphics presets in order, separated by commas.
    #[arg(long, value_enum, value_delimiter = ',', requires = "benchmark", conflicts_with = "graphics")]
    pub benchmark_presets: Vec<Preset>,
    /// Benchmark with placed actors and their NPC packages active.
    #[arg(long, requires = "benchmark")]
    pub benchmark_actors: bool,
    /// Write benchmark reports (or a settings sweep's) to this new directory.
    #[arg(long, requires = "benchmark_runs")]
    pub benchmark_out: Option<PathBuf>,
    /// Save one screenshot per scene and preset after the measured path.
    #[arg(long, requires = "benchmark")]
    pub benchmark_screenshots: bool,
    /// fresh (default): one engine process per scene. shared: one per preset, which runs
    /// the preset's world routes in order behind a black cover between scenes (torture
    /// scenes and --benchmark-actors keep one process per scene).
    #[arg(long, value_enum, requires = "benchmark")]
    pub benchmark_process: Option<Process>,
    /// After the run, send the result to NVForever's report server (#5090): written first to
    /// the reports folder in the engine home, sent once. Needs reports turned on (Settings >
    /// Gameplay > Bug Reports); without them nothing is written or sent.
    #[arg(long, requires = "benchmark")]
    pub benchmark_upload: bool,
    /// flags (default): the look is the presets' and the command line's alone. stored: the
    /// Graphics and Display rows of NVForever.ini apply over them as in the game (the file is
    /// only read, and switches given here still win); the report lists the rows.
    #[arg(long, value_enum, requires = "benchmark")]
    pub benchmark_settings: Option<SettingsSource>,
    /// on (default): every scene process draws the performance overlay's frame rate row and
    /// frame-time graph from its first frame, whatever --fps and the settings say. off: drawn
    /// without it, for measuring what it costs; the report records which, and a comparison
    /// refuses to mix the two.
    #[arg(long, value_enum, requires = "benchmark")]
    pub benchmark_overlay: Option<Overlay>,
    /// Apply the game folder's quality preset (low.ini to VeryHigh.ini; steam-deck: High's
    /// without sun shadows or smooth terrain) over each look in every scene process, as the
    /// settings' Quality row sets it (no INI is read or written); a switch given here for a
    /// row the preset sets keeps its value. Not with --benchmark-settings stored or torture
    /// scenes; the report records the preset and its rows. The look's anti-aliasing stays (a
    /// Deck's first start also takes SMAA, which no switch here sets; --msaa sets multisampling).
    #[arg(long, value_enum, requires = "benchmark")]
    pub benchmark_quality: Option<QualityArg>,
    /// A settings sweep: a baseline, then each Graphics row (and Display's upscaling and
    /// anti-aliasing rows) changed alone. short (the default): the list and slider ends at
    /// one scene, measured, writing sweep.json and sweep.md (a stated ceiling of ten minutes);
    /// long: every choice, restart rows in processes of their own, planned only so far
    /// (--benchmark-sweep-plan).
    /// It refuses what --benchmark refuses (its engine process is a benchmark job).
    #[arg(long, value_enum, num_args = 0..=1, default_missing_value = "short", value_name = "short|long", conflicts_with_all = [
        "play", "explore", "screenshot", "timelapse", "frame_json", "run_seconds", "auto_fly",
        "graphics_cycle", "log_frame_times", "graphics_only", "frame_generation", "npc_packages",
        "npc_travel", "npc_sit", "follow_npc", "no_actors", "cell", "world", "pos", "heading",
        "pitch", "eye_height", "hour", "weather", "weather_seed", "day", "time_scale", "benchmark_compare",
    ])]
    pub benchmark_sweep: Option<SweepMode>,
    /// With --benchmark-sweep: print the sweep's plan (the variants in order, the rows left
    /// out and why, the number of measurements) and exit without measuring.
    #[arg(long, requires = "benchmark_sweep")]
    pub benchmark_sweep_plan: bool,
    /// With --benchmark-sweep: the rows' values the variants change from. defaults (the
    /// default): a fresh install's, comparable across machines; stored: NVForever.ini's
    /// Graphics and Display rows (only read), as --benchmark-settings stored reads them.
    #[arg(long, value_enum, requires = "benchmark_sweep")]
    pub benchmark_sweep_baseline: Option<SweepBaseline>,
    /// With --benchmark-sweep: only these rows (settings keys, comma-separated), each with the
    /// rows it needs; the others are listed as left out. For a quick check (the smoke test).
    #[arg(long, value_delimiter = ',', value_name = "KEY,...", requires = "benchmark_sweep")]
    pub benchmark_sweep_rows: Vec<String>,
    /// Compare two JSON benchmark reports without starting the renderer.
    #[arg(long, value_names = ["BEFORE", "AFTER"], num_args = 2, conflicts_with = "benchmark")]
    pub benchmark_compare: Vec<PathBuf>,
    #[arg(long, hide = true, requires = "benchmark")]
    pub benchmark_job: bool,
    /// Play: the camera is the player, walking with collision, activating with E
    /// (Layer 4, nvf-play) instead of the free-fly camera.
    #[arg(long)]
    pub play: bool,
    /// With --play: the physics rate for this run, over the settings page's Physics rate:
    /// fixed steps a second, a whole number from 60 to 160, or `fps` for Match FPS: the
    /// game's frame rate, up to what the display's pace allows (`display`, its old name, is
    /// read as it too; nvf_play::phys_rate). For quick tests; not kept.
    #[arg(long, value_name = "HZ|fps", value_parser = parse_rate)]
    pub physics_hz: Option<RateChoice>,
    /// The free-camera explorer (a developer's view, no player) even when no other
    /// argument chooses a world; with no such argument the game opens on its main menu.
    #[arg(long, conflicts_with = "play")]
    pub explore: bool,
    /// Do not draw NPCs (workstream 5, docs/design/static-actors.md).
    #[arg(long)]
    pub no_actors: bool,
    /// Test aid: open every door that opens in place as soon as it is drawn (doors.rs).
    #[arg(long)]
    pub open_doors: bool,
    /// Draw NPCs with the race's base face (no FaceGen morphs or face textures).
    #[arg(long)]
    pub no_facegen: bool,
    /// Tint NPCs' skin and shape their faces from their own FaceGen values alone, without
    /// adding their race's, for comparisons (docs/spec-notes/actors.md §4.2, §4.3).
    #[arg(long)]
    pub no_race_facegen: bool,
    /// Test aid: draw the actors that are not enabled at the start of a game (they are
    /// spawned hidden until a script enables them; docs/spec-notes/actors.md §11), e.g.
    /// to look at Joe Cobb in the saloon.
    #[arg(long)]
    pub show_disabled_actors: bool,
    /// How NPCs are posed: the skeleton's idle clip in a loop (the default), or the
    /// frozen bind pose (docs/spec-notes/actors.md §7).
    #[arg(long, value_enum, default_value_t = ActorPose::Idle)]
    pub actor_pose: ActorPose,
    /// Test aid with --actor-pose idle: hold every NPC at this clip time (seconds); with
    /// --actor-walk-test, at this time of the walk script (run from its start, repeatable).
    #[arg(long)]
    pub actor_pose_time: Option<f32>,
    /// Test aid: NPCs walk a fixed script along their forward axis at this speed (units
    /// per second): out, stop, turn, back, and a backward leg (docs/spec-notes/actors.md
    /// §8.4). Needs --actor-pose idle.
    #[arg(long)]
    pub actor_walk_test: Option<f32>,
    /// How NPCs' weapons are shown: holstered (the default), drawn, or not at all
    /// (docs/spec-notes/actors.md §9). Needs --actor-pose idle.
    #[arg(long, value_enum, default_value_t = WeaponMode::Holstered)]
    pub actor_weapons: WeaponMode,
    /// Test aid: armed NPCs draw and holster their weapon, each state held this many
    /// seconds (docs/spec-notes/actors.md §9.4).
    #[arg(long)]
    pub actor_weapon_test: Option<f32>,
    /// Test aid: standing NPCs within this distance of the camera (game units) turn on
    /// the spot to face it, playing their turn clips (docs/spec-notes/actors.md §8.9).
    /// Needs --actor-pose idle; not for --npc-travel travellers.
    #[arg(long, conflicts_with = "actor_walk_test")]
    pub actor_turn_test: Option<f32>,
    /// With --actor-walk-test: only NPCs within this distance of the start position
    /// (game units; 0 = all).
    #[arg(long, default_value_t = 0.0, requires = "actor_walk_test")]
    pub actor_walk_test_radius: f32,
    /// Test aid with --play: walk forward at this speed (game units per second).
    #[arg(long, default_value_t = 0.0, requires = "play")]
    pub auto_walk: f32,
    /// An NPC walks to a target over the navmesh: "ACTOR=TARGET", each a placed
    /// reference (Editor ID or FormID) or the target as "x,y,z" (repeatable;
    /// docs/design/navmesh.md §5); "ACTOR@x,y,z=TARGET" sets the actor off from x,y,z
    /// in its own space.
    #[arg(long)]
    pub npc_travel: Vec<String>,
    /// The --npc-travel paths may go over the navmesh's ledge links: the NPC drops off
    /// or jumps up the ledge (docs/spec-notes/actor-jumps.md).
    #[arg(long, requires = "npc_travel")]
    pub npc_ledges: bool,
    /// With --play: the quest pilot (pilot.rs, issue #2365) plays this headless
    /// walkthrough chain (`fnv.script.actions/1`) with the player character, then exits.
    /// Given several times: the chains are played one after the other in the one game.
    #[arg(long, requires = "play")]
    pub pilot: Vec<PathBuf>,
    /// Play independent chains from the same save in one process (JSON manifest).
    #[arg(long, requires = "play", conflicts_with_all = [
        "load", "new_game", "menu", "handoff", "run_seconds",
        "pilot_expect", "pilot_campaign", "pilot_given", "pilot_minutes", "pilot_from", "pilot_out"
    ])]
    pub pilot_batch: Option<PathBuf>,
    /// The headless trace of the chain at the same place in the list (`fnvtool script
    /// run --actions`): the pilot's labelled reads are compared with it.
    #[arg(long, requires = "pilot")]
    pub pilot_expect: Vec<PathBuf>,
    /// The pilot's chains go on from the game's own state (use with --new-game): their
    /// given states are checked as preconditions, not set.
    #[arg(long, requires = "pilot")]
    pub pilot_campaign: bool,
    /// With --pilot-campaign: each chain's given state is set as the headless run sets
    /// it, instead of being checked (a chain no campaign has reached yet).
    #[arg(long, requires = "pilot_campaign")]
    pub pilot_given: bool,
    /// The pilot's player can be hurt and runs out of ammunition (god mode is on for
    /// the pilot otherwise).
    #[arg(long, requires = "pilot_mode")]
    pub pilot_no_god: bool,
    /// Differences from the headless runs known not to be bugs (a JSON list of
    /// `{chain, label, reason}`): reported apart, not as divergences.
    #[arg(long, requires = "pilot_mode")]
    pub pilot_known: Option<PathBuf>,
    /// The game's state goes through a save and a load before each milestone is read.
    #[arg(long, requires = "pilot_mode")]
    pub pilot_save_load: bool,
    /// End the run and write the report after this many minutes on the pilot clock.
    /// This is real time by default and fixed-step time with `--pilot-speed`.
    #[arg(long)]
    pub pilot_minutes: Option<f64>,
    /// The first chain begins at this step (0-based), from the game's state as loaded: a
    /// stall replayed from a save near it (with --load).
    #[arg(long, requires = "pilot")]
    pub pilot_from: Option<usize>,
    /// Where the pilot writes its report (`fnv.pilot.report/1`).
    #[arg(long)]
    pub pilot_out: Option<PathBuf>,
    /// Shorten spoken responses to 50 ms under the silent quest pilot.
    #[arg(long, requires_all = ["pilot_mode", "no_voice"])]
    pub pilot_fast_voice: bool,
    /// Draw at most 15 frames per second between loading covers. Simulation stays active.
    #[arg(long, requires = "pilot_mode", conflicts_with_all = ["screenshot", "timelapse", "frame_json"])]
    pub pilot_low_render: bool,
    /// Run bounded 60 Hz simulation ticks at the requested pilot speed (1 to 12).
    #[arg(long, requires = "pilot_mode", value_parser = parse_speed)]
    pub pilot_speed: Option<f64>,
    /// With --play and --join: the quest pilot follows the co-op host's player instead of
    /// playing a chain (pilot.rs, co-op follower): through doors, fighting what attacks it,
    /// and records where it falls behind. It ends when the host leaves. Both games log
    /// their quests' states (`coop-story:`) for `tools/smoke/pilot/coop_pair.py` to compare.
    #[arg(long, requires = "join", conflicts_with = "pilot")]
    pub pilot_follow: bool,
    /// Walking speed of --npc-travel NPCs, game units per second.
    #[arg(long, default_value_t = 85.3_f32)]
    pub npc_speed: f32,
    /// An NPC walks to a piece of furniture and uses it: "ACTOR=FURNITURE[:SECONDS]",
    /// the actor a placed reference (Editor ID or FormID), the furniture a reference
    /// FormID; with SECONDS it gets up again after that long on it (repeatable;
    /// docs/spec-notes/furniture.md).
    #[arg(long)]
    pub npc_sit: Vec<String>,
    /// The free camera follows the first --npc-travel or --npc-sit NPC, else the first
    /// --npc-packages NPC (through doors too).
    #[arg(long, conflicts_with = "play")]
    pub follow_npc: bool,
    /// With --play: the sky keeps the hour of --hour instead of following the game's
    /// clock (GameHour, which runs at the TimeScale global, 30).
    #[arg(long, requires = "play")]
    pub still_sky: bool,
    /// NPCs that live by their AI packages: placed actors (Editor ID or FormID, comma
    /// separated or repeated), or `all` for every actor and creature of the cells
    /// loaded around the camera, choose their package by the hour and walk to where it
    /// sends them (docs/design/actor-behaviour.md §5.4). Their clock starts at --hour
    /// and runs at --time-scale, or at --npc-timescale when the sky stands still. With
    /// --play the choice uses the game's own state (quests, scripts), and `all` is the
    /// default (see --no-npc-packages).
    #[arg(long, value_delimiter = ',')]
    pub npc_packages: Vec<String>,
    /// With --play: NPCs do not live by their AI packages; they stand where they are
    /// placed, as without --play.
    #[arg(long, requires = "play", conflicts_with = "npc_packages")]
    pub no_npc_packages: bool,
    /// Game seconds per second for --npc-packages when --time-scale is 0 (the game's
    /// TimeScale is 30).
    #[arg(long, default_value_t = 30.0, requires = "npc_packages")]
    pub npc_timescale: f32,
    /// NPCs and creatures may stand and walk inside each other (by default two that
    /// overlap are moved apart; fnv_ai::apart).
    #[arg(long)]
    pub actors_pass_through: bool,
    /// Draw the navmesh near the camera and the travellers' paths.
    #[arg(long)]
    pub show_navmesh: bool,
    /// Draw the loaded landscape's triangle edges over it (terrain_wireframe.rs; the
    /// settings page's Debug row Terrain wireframe).
    #[arg(long)]
    pub terrain_wireframe: bool,
    /// With --play: draw the developer markers of shots: a cross at each impact and a
    /// line from the muzzle along each hitscan shot (settings page: Developer).
    #[arg(long)]
    pub hit_markers: bool,
    /// With --play: god mode, the player takes no damage from hits and cannot be killed
    /// by them (settings page: Developer).
    #[arg(long)]
    pub god: bool,
    /// With --play: start a new game: in Doc Mitchell's house at the opening's start
    /// marker, with the opening quest VCG00 started (docs/design/layer5-play.md); --cell,
    /// --pos and --heading are ignored.
    #[arg(long, requires = "play")]
    pub new_game: bool,
    /// With --play: load a save (a name in NVForever's saves folder, or a path to a
    /// .nvfsave): start at its place and put its state back (nvf_play::save,
    /// docs/design/save-load.md); --cell, --pos, --heading, --pitch, --hour, --day, --weather
    /// and --world are taken from the save.
    #[arg(long, requires = "play", conflicts_with = "new_game")]
    pub load: Option<String>,
    /// With --play: open on the main menu (nvf_play::main_menu): Continue, New Game, Load
    /// Game, Settings, Quit over the plugins' loading screens. The game behind it is a new
    /// game, held until New Game.
    #[arg(long, requires = "play", conflicts_with_all = ["new_game", "load"])]
    pub menu: bool,
    /// With --menu: why the run before could not restore the save it was given, for the
    /// message box (a run that fails so starts this one, handoff.rs).
    #[arg(long, requires = "menu")]
    pub load_refused: Option<String>,
    /// Open the window with its outer top-left corner here on the desktop, "X,Y" in
    /// pixels (a new run taking over a load keeps the old window's place, handoff.rs).
    #[arg(long, value_parser = |s: &str| parse_at(s).ok_or("expected X,Y"))]
    pub window_at: Option<[i32; 2]>,
    /// With --play: host a network Co-op lobby on this UDP port.
    #[arg(long, requires = "play", conflicts_with_all = ["join", "split", "split_p2"], value_parser = clap::value_parser!(u16).range(1..))]
    pub host: Option<u16>,
    /// With --play: join a Co-op lobby by code or address.
    #[arg(long, requires = "play", conflicts_with_all = ["split", "split_p2"])]
    pub join: Option<String>,
    /// Split screen (split.rs): once in the world, host a lobby for this PC only, take the
    /// top half of the screen and start player 2's game on the bottom half. A load restarts
    /// it with the same (handoff). Needs the Co-op switch, which this turns on for the run.
    #[arg(long, requires = "play", conflicts_with = "split_p2")]
    pub split: bool,
    /// Split screen: this game is player 2's, started by player 1's (`--split`); the
    /// session folder in player 1's home.
    #[arg(long, requires = "play")]
    pub split_p2: Option<std::path::PathBuf>,
    /// Maximise the window once it is shown.
    #[arg(long)]
    pub window_maximized: bool,
    /// With --play: a run taking over from one that loads a save or goes back to the main
    /// menu (handoff.rs): the window stays hidden until its loading screen is up, then
    /// this file is written for the old run to end.
    #[arg(long, requires = "play", hide = true)]
    pub handoff: Option<PathBuf>,
    /// With --handoff: the old run's window, `<windowed|borderless|exclusive>,X,Y,WxH`,
    /// the area it covers on the desktop in physical pixels (its display's in full
    /// screen), for the cover over the change of program and this run's window's place
    /// before the cover goes (handoff.rs, #8040).
    #[arg(long, requires = "handoff", hide = true, value_parser = |s: &str| parse_window(s).ok_or("expected <windowed|borderless|exclusive>,X,Y,WxH"))]
    pub handoff_window: Option<String>,
    /// With --play: the step adaptive quality held in the run before a load (1 or 2), for
    /// this run's governor to start at (quality_governor.rs, handoff.rs; #8572).
    #[arg(long, requires = "play", hide = true, value_parser = clap::value_parser!(u8).range(0..=2))]
    pub adaptive_quality_step: Option<u8>,
    /// With --play: the console toggles in force in the run before, by their console words
    /// (`tgm,tcl`), switched again once the save is restored or a new game begins (nvf-play's
    /// console_carry.rs, handoff.rs).
    #[arg(long, requires = "play", hide = true)]
    pub console_toggles: Option<String>,
    /// With --play: close message boxes that ask nothing (an OK button only, such as the
    /// add-on packs' start-up boxes) as soon as a script shows them; boxes with a choice
    /// stay open. For testing; the box's text is still logged.
    #[arg(long, requires = "play")]
    pub no_messages: bool,
    /// With --play: do not play dialogue voice (lines still last as long as their sound;
    /// the log still names each file).
    #[arg(long)]
    pub no_voice: bool,
    /// With --play: no talk subtitles: the dialogue menu leaves out the response being
    /// said (the settings page's row `dialogue-subtitles`, #7519).
    #[arg(long)]
    pub no_dialogue_subtitles: bool,
    /// With --play: no overheard subtitles: lines said outside the player's conversation
    /// are heard, not drawn (the row `general-subtitles`, on by default, #7519, #7527).
    #[arg(long)]
    pub no_general_subtitles: bool,
    /// With --play: do not play sound effects (weapons, impacts, explosions, placed
    /// sounds and the cells' background loops).
    #[arg(long)]
    pub no_sound: bool,
    /// With --play: play world sounds dry, without the acoustic space's reverb (the
    /// settings page's Sound tab switch `reverb`, kept in the INI, wins).
    #[arg(long)]
    pub no_reverb: bool,
    /// With --play: muffle placed sounds behind walls, floors and closed doors (the
    /// settings page's Sound tab switch `sound-occlusion`, kept in the INI, wins).
    #[arg(long)]
    pub sound_occlusion: bool,
    /// With --play: dialogue voice volume, 1 = as recorded.
    #[arg(long, default_value_t = 1.0)]
    pub voice_volume: f32,
    /// With --play: do not play music (the log still names what would play).
    #[arg(long)]
    pub no_music: bool,
    /// With --play: music volume, 1 = as recorded less the records' decibels.
    #[arg(long, default_value_t = 1.0)]
    pub music_volume: f32,
    /// With --play: do not move a speaker's face from the line's `.lip` file
    /// (docs/spec-notes/lipsync.md).
    #[arg(long)]
    pub no_lip: bool,
    /// With --play: none of the engine's own blinking or eye movement on faces, between
    /// lines and during them (docs/spec-notes/lipsync.md §5.3).
    #[arg(long)]
    pub no_face_idle: bool,
    /// With --play: what an open menu holds (the dialogue screen, inventory, container,
    /// message boxes and the menus scripts open). "living": game logic only (scripts'
    /// game time, the game clock, physics, travelling NPCs, the player's movement), while
    /// animations, wind, water and sky go on. "original": the picture stands still too.
    /// The Esc pause menu always holds everything. --dialogue-pause is the old name.
    /// docs/design/dialogue.md, Pausing.
    #[arg(long, alias = "dialogue-pause", default_value = "living", value_parser = ["living", "original"], requires = "play")]
    pub menu_pause: String,
    /// In first person draw the player's own body too (seen looking down), not the arms
    /// alone as the original does; a switch of the settings page (player_body.rs).
    #[arg(long, requires = "play")]
    pub first_person_body: bool,
    /// Weapon Inertia: the first-person arms and weapon lag behind turns and steps, bob,
    /// breathe and recoil (view_sway.rs); on by default (the owner, 2026-11-30: the bob
    /// where the clips leave the arms still, #4682 and #4940, is this row's); given, a test
    /// run keeps it on over a saved choice (nvf_play::settings); a switch of the settings
    /// page.
    #[arg(long, requires = "play", conflicts_with = "no_weapon_sway")]
    pub weapon_sway: bool,
    /// Weapon Inertia off: the first-person arms and weapon do not lag, dip or breathe; they
    /// only bob with the footsteps (view_sway.rs); a switch of the settings page.
    #[arg(long, requires = "play")]
    pub no_weapon_sway: bool,
    /// Camera Motion: in first person the view bobs with each step, breathes and jolts when
    /// hit (head_bob.rs); off unless given; a switch of the settings page.
    #[arg(long, requires = "play", conflicts_with = "no_head_bob")]
    pub head_bob: bool,
    /// No head bob in first person: the camera stays still while walking and running
    /// (head_bob.rs), the default; a switch of the settings page.
    #[arg(long, requires = "play")]
    pub no_head_bob: bool,
    /// Third-person body motion: in third person the body leans into its movement, trails
    /// it, turns its hips into a diagonal run and sways on quick turns, the camera trails a
    /// rise or a fall, bobs with the steps and sits lower indoors, and the head follows the
    /// view (third_motion.rs); off unless given (owner 2026-12-07, #6536); a switch of the settings
    /// page.
    #[arg(long, requires = "play", conflicts_with = "no_third_person_motion")]
    pub third_person_motion: bool,
    /// No third-person body motion: the body plays its clips alone and the camera follows
    /// the head (third_motion.rs), the default; a switch of the settings page.
    #[arg(long, requires = "play")]
    pub no_third_person_motion: bool,
    /// No advanced movement: none of the settings page's Advanced movement switches acts
    /// (inertia, eased crouch, smooth weapon animations, head bob, the breath, landing weight,
    /// hit jolt; nvf_play::inertia::MovementInertia::advanced), as in the original; the main
    /// switch of that section. Weapon Inertia and Advanced Recoil have their own
    /// (`--no-weapon-sway`, `--no-advanced-recoil`).
    #[arg(long, requires = "play")]
    pub no_advanced_movement: bool,
    /// Movement Inertia: speeding up, gliding to a stop, an eased crouch, landings that dip
    /// (nvf_play::inertia); off unless given; a switch of the settings page.
    #[arg(long, requires = "play", conflicts_with = "no_movement_inertia")]
    pub movement_inertia: bool,
    /// No movement inertia: full speed at once and an instant stop (nvf_play::inertia), the
    /// default; a switch of the settings page.
    #[arg(long, requires = "play")]
    pub no_movement_inertia: bool,
    /// Weapon Handling: drawing, putting away and aiming take longer by the weapon's weight
    /// and the attributes (nvf_play::inertia); off unless given; a switch of the settings page.
    #[arg(long, requires = "play", conflicts_with = "no_weapon_handling")]
    pub weapon_handling: bool,
    /// No Weapon Handling: drawing, putting away and aiming keep the game's own timing,
    /// whatever the weapon weighs (nvf_play::inertia), the default; a switch of the settings
    /// page.
    #[arg(long, requires = "play")]
    pub no_weapon_handling: bool,
    /// Animation Smoothing: the first-person clips ease in and settle softly
    /// (nvf_play::inertia); off unless given; a switch of the settings page.
    #[arg(long, requires = "play", conflicts_with = "no_animation_smoothing")]
    pub animation_smoothing: bool,
    /// No Animation Smoothing: the original's clips (nvf_play::inertia), the default; a
    /// switch of the settings page.
    #[arg(long, requires = "play")]
    pub no_animation_smoothing: bool,
    /// Camera Recoil: each shot kicks the view up and aside (nvf_play::inertia); off unless
    /// given; a switch of the settings page.
    #[arg(long, requires = "play", conflicts_with = "no_camera_recoil")]
    pub camera_recoil: bool,
    /// No Camera Recoil: a shot leaves the aim where it was, as in the original
    /// (nvf_play::inertia), the default; a switch of the settings page.
    #[arg(long, requires = "play")]
    pub no_camera_recoil: bool,
    /// No Advanced Recoil: with Camera Recoil on, the whole kick of a shot comes at once and
    /// stays (nvf_play::inertia); a switch of the settings page (on by default).
    #[arg(long, requires = "play")]
    pub no_advanced_recoil: bool,
    /// Sprint: the Sprint control (a key the player binds; none by default) runs faster for AP
    /// (nvf_play::stance); off unless given; a switch of the settings page.
    #[arg(long, requires = "play", conflicts_with = "no_sprint")]
    pub sprint: bool,
    /// No Sprint: the Sprint control does nothing (nvf_play::stance), the default; a switch of
    /// the settings page.
    #[arg(long, requires = "play")]
    pub no_sprint: bool,
    /// Keep the first-person weapon up against walls and friendly actors close ahead
    /// (weapon_lower.rs); a switch of the settings page.
    #[arg(long, requires = "play")]
    pub no_weapon_lower: bool,
    /// Aim down the sights as the original does: the gun is not lined up with the eye
    /// (iron_sights.rs); a switch of the settings page.
    #[arg(long, requires = "play")]
    pub no_true_iron_sights: bool,
    /// Do not turn actors' heads to the player and to NPCs near them (head_look.rs,
    /// docs/spec-notes/actors.md §12).
    #[arg(long)]
    pub no_head_tracking: bool,
    /// Do not put actors' feet on the ground under them (slopes, steps): the legs play
    /// the animation as it is (foot_ik.rs, docs/spec-notes/actors.md §13).
    #[arg(long)]
    pub no_foot_ik: bool,
    /// NPC diagonal movement: an NPC going at an angle while it faces its target turns its
    /// legs toward where it goes, the upper body staying on the target (npc_diagonal.rs);
    /// off unless given (owner 2026-12-08, #6536); a switch of the settings page.
    #[arg(long, conflicts_with = "no_npc_diagonal_movement")]
    pub npc_diagonal_movement: bool,
    /// No NPC diagonal movement (npc_diagonal.rs), the default; a switch of the settings
    /// page.
    #[arg(long)]
    pub no_npc_diagonal_movement: bool,
    /// Test aid without --play: the free camera stands in for the player, so actors near
    /// it look at it.
    #[arg(long, conflicts_with_all = ["play", "no_head_tracking"])]
    pub head_track_camera: bool,
    /// Test aid: every actor near the camera is told to look at this game position
    /// "x,y,z", the way a conversation or a script forces a head's target.
    #[arg(long, allow_hyphen_values = true, conflicts_with = "no_head_tracking")]
    pub head_track_point: Option<String>,
    /// With --play: in a conversation, do not turn the actor to the player nor the
    /// player's view to the actor (docs/design/dialogue-play.md §8).
    #[arg(long)]
    pub no_dialogue_look: bool,
    /// With --play: in a conversation, bring the view back onto the actor each time the
    /// choices appear (without the dialogue zoom, which keeps the view on the speaker).
    /// Off by default (owner decision 2026-10-10): only the opening turn happens and the
    /// view is the player's own for the rest of the conversation.
    #[arg(long)]
    pub dialogue_recentre: bool,
    /// Accepted for older command lines; not coming back is the default now.
    #[arg(long, hide = true)]
    pub no_dialogue_recentre: bool,
    /// With --play: in a conversation, do not narrow the view onto the speaker nor blur
    /// what is behind them (docs/design/dialogue-play.md §8.8).
    #[arg(long)]
    pub no_dialogue_zoom: bool,
    /// With --play: in a conversation's close-up the player may circle the speaker and pull
    /// back (the right mouse button with the mouse and the wheel, the right stick, Page Up /
    /// Page Down); the camera comes back onto the close-up when it ends. Off by default
    /// (#6623, docs/design/dialogue-play.md §8.9).
    #[arg(long)]
    pub dialogue_free_camera: bool,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SunShadowMode {
    Performance,
    Quality,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightShadowMode {
    Off,
    Performance,
    Quality,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Smoothing {
    /// The stored triangles.
    Off,
    /// 2 × 2 squares per landscape square, everywhere.
    Sub2,
    /// 4 × 4 everywhere (the default).
    Sub4,
    /// The 4 × 4 surface, drawn 4 × 4 near the camera and 2 × 2 further (`DistanceRule`).
    Near,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowChoice {
    /// A window of --size with a frame.
    #[default]
    Windowed,
    /// Borderless full screen on the display chosen in the Display group's "Monitor" row
    /// (its own resolution; --size is not used then, screenshots too are the display's size).
    Borderless,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum CpuPlacement {
    /// Put the game on the largest L3 domain when the rules allow (module notes).
    Auto,
    /// Leave the process on every logical processor.
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FrameGenKind {
    #[default]
    Off,
    Fsr,
    Dlss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Preset {
    /// The picture the parity and picture checks compare: nothing of this module.
    Vanilla,
    /// Every improvement of this module on.
    Enhanced,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum FsrMode {
    #[default]
    Off,
    NativeAa,
    Quality,
    Balanced,
    Performance,
    UltraPerformance,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, clap::ValueEnum)]
pub enum Upscaler {
    #[default]
    Off,
    Fsr,
    Dlss,
    Sgsr2,
    Bilinear,
    #[value(name = "metalfx")]
    MetalFx,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, clap::ValueEnum)]
pub enum UpscaleQuality {
    NativeAa,
    #[default]
    Quality,
    Balanced,
    Performance,
    UltraPerformance,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, clap::ValueEnum)]
pub enum DlssModel {
    #[default]
    Default,
    K,
    L,
    M,
    J,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AoLevel {
    Performance,
    #[default]
    Quality,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Process {
    #[default]
    Fresh,
    Shared,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsSource {
    /// The preset and the command line alone, with the benchmark's own choices per scene.
    #[default]
    Flags,
    /// The Graphics and Display rows of the player's `NVForever.ini` over the preset, as the
    /// game applies them; the file is only read (settings.rs `register_for_benchmark`).
    Stored,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overlay {
    /// The frame rate row and the frame-time graph in every scene process, from its first
    /// frame, whatever `--fps` and the settings say [design: #5086].
    #[default]
    On,
    /// Drawn without it: the same build's A/B for what the overlay costs.
    Off,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityArg {
    Low,
    Medium,
    High,
    #[value(alias = "veryhigh")]
    VeryHigh,
    /// High's file without sun shadows or smooth terrain (quality.rs `STEAM_DECK`).
    SteamDeck,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SweepMode {
    /// One scene; each switch flipped, each list's first and last other choice, each
    /// slider's ends; the rows that need a restart are listed, not measured.
    #[default]
    Short,
    /// Four scenes, two passes; every other choice of every list, five points across each
    /// slider, and the rows that need a restart in processes of their own.
    Long,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SweepBaseline {
    /// A fresh install's: the preset and the command line, no INI read; comparable across
    /// machines (#5197's tables).
    #[default]
    Defaults,
    /// The Graphics and Display rows of the player's `NVForever.ini`, only read, as
    /// `--benchmark-settings stored` reads them: the player's own question.
    Stored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateChoice {
    Fixed(u32),
    /// Match FPS: the frame rate the game holds, up to what the display's pace allows
    /// (`FpsFollow`).
    Fps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum ActorPose {
    /// The skeleton's bind pose, frozen (`--actor-pose bind`).
    Bind,
    /// The skeleton's locomotion clips (`locomotion.rs`): the idle in a loop while an
    /// actor stands; the default since 2026-10-09 (owner decision,
    /// docs/design/static-actors.md).
    #[default]
    Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum WeaponMode {
    /// Not drawn.
    None,
    /// Holstered (at the pelvis or on the back, actors.md §9.2).
    #[default]
    Holstered,
    /// In the hand, at the ready (the stance's aim clip).
    Drawn,
}

fn parse_rate(t: &str) -> Result<RateChoice, String> {
    let value = t.trim().to_ascii_lowercase();
    if matches!(value.as_str(), "fps" | "match fps" | "display" | "match display") {
        return Ok(RateChoice::Fps);
    }
    value.strip_suffix("hz").map_or(value.as_str(), str::trim_end)
        .parse::<u32>().ok().filter(|hz| (60..=160).contains(hz)).map(RateChoice::Fixed)
        .ok_or_else(|| format!("{t:?}: a whole number of steps a second from 60 to 160, or fps"))
}

pub const MAX_SPEED: u32 = 12;

fn parse_speed(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|speed| (1.0..=f64::from(MAX_SPEED)).contains(speed))
        .ok_or_else(|| format!("pilot speed must be a number from 1 to {MAX_SPEED}"))
}

fn parse_frame_generation(value: &str) -> Result<FrameGenKind, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "fsr" | "fsr 3.1" | "true" | "on" | "1" | "yes" | "fsr 3" | "fsr3" => Ok(FrameGenKind::Fsr),
        "dlss" => Ok(FrameGenKind::Dlss),
        "off" | "false" | "0" | "no" => Ok(FrameGenKind::Off),
        _ => Err(format!("{value:?} is none of fsr, dlss, off")),
    }
}

fn parse_smoothing(value: &str) -> Result<Smoothing, String> {
    match value.trim().to_ascii_lowercase().replace('×', "x").as_str() {
        "off" | "0" | "false" | "no" => Ok(Smoothing::Off),
        "2x2" | "2 x 2" => Ok(Smoothing::Sub2),
        "4x4" | "4 x 4" | "1" | "true" | "on" | "yes" => Ok(Smoothing::Sub4),
        "4x4-near" | "4 x 4 near" => Ok(Smoothing::Near),
        _ => Err(format!("{value:?} is none of off, 2x2, 4x4, 4x4-near")),
    }
}

fn parse_at(s: &str) -> Option<[i32; 2]> {
    let (x, y) = s.split_once(',')?;
    Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
}

fn parse_window(s: &str) -> Option<String> {
    let mut parts = s.splitn(4, ',');
    let mode = parts.next()?.trim();
    parts.next()?.trim().parse::<i32>().ok()?;
    parts.next()?.trim().parse::<i32>().ok()?;
    let (w, h) = parts.next()?.trim().split_once(['x', 'X'])?;
    (matches!(mode, "windowed" | "borderless" | "exclusive")
        && w.trim().parse::<u32>().ok()? > 0 && h.trim().parse::<u32>().ok()? > 0)
        .then(|| s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_engine_options_without_initializing_the_host() {
        let args = Args::try_parse_from([
            "nvforever", "--window-at=-1910,40", "--physics-hz", "120 Hz",
            "--smooth-terrain", "4x4-near", "--frame-generation",
        ]).unwrap();
        assert_eq!(args.window_at, Some([-1910, 40]));
        assert_eq!(args.physics_hz, Some(RateChoice::Fixed(120)));
        assert_eq!(args.smooth_terrain, Some(Smoothing::Near));
        assert_eq!(args.frame_generation, Some(FrameGenKind::Fsr));
        assert!(Args::try_parse_from(["nvforever", "--physics-hz", "161"]).is_err());
    }

    #[test]
    fn speed_accepts_only_the_bounded_finite_range() {
        for value in ["1", "2.5", "4.0", "6", "8", "12"] {
            assert!(parse_speed(value).is_ok());
        }
        for value in ["0", "12.01", "NaN", "inf", "garbage"] {
            assert!(parse_speed(value).is_err());
        }
    }
}
