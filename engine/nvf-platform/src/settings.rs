//! Settings file policy shared by the host and the platform integrations.
pub mod motion_budget;
pub mod shader_budget;
use crate::upscaler::{UpscaleQuality, Upscaler};

/// `[Settings] <key>` of the INI this run reads (`SettingsFile::for_run`), for what has to
/// be known when the app is built, before the INI is applied (`apply_stored`, PostStartup):
/// the CPU placement (`cpu_placement.rs`), the frame split's GPU timestamps
/// (`perf_overlay::split`). None without the INI or the key.
pub fn stored_at_start(key: &str) -> Option<String> {
    fnv_install::ini_get(&settings_text_at_start()?, nvf_play::settings::SECTION, key)
}

/// The text of the INI this run reads (`SettingsFile::for_run`), as [`stored_at_start`] reads
/// it: for the upscaler's rows, read before the renderer exists (`UpscalerIni`). None without
/// the INI.
pub fn settings_text_at_start() -> Option<String> {
    std::fs::read_to_string(settings_path_at_start()?).ok()
}

fn settings_path_at_start() -> Option<std::path::PathBuf> {
    // Unattended: a test aid drives this run (as nvf_play's test_aid::Unattended); a benchmark
    // reading the stored rows is not, though its driver sets a measuring aid in it.
    let unattended = !BENCHMARK_READS_INI.load(std::sync::atomic::Ordering::Relaxed) && std::env::vars_os().any(|(k, _)| k.to_str().is_some_and(nvf_play::drives_run));
    nvf_play::settings::SettingsFile::for_run(unattended).0
}

/// A command-line or resumed session connects before the lobby rows load at PostStartup.
pub fn username_at_start() -> String {
    use nvf_play::lobby_settings::{file_for, LobbySettings, ROWS};
    let Some(path) = settings_path_at_start() else { return String::new() };
    let file = std::fs::read_to_string(file_for(&path)).unwrap_or_default();
    let legacy = std::fs::read_to_string(path).unwrap_or_default();
    LobbySettings::parse_in(ROWS, &file, &legacy).0.own_choice("username")
}

/// Set for a benchmark run with `--benchmark-settings stored` ([`read_ini_in_benchmark`]): its
/// start reads the INI of the player's home (or `NVFOREVER_HOME`'s) as a `--play` run does.
static BENCHMARK_READS_INI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// From now on [`settings_text_at_start`] reads the INI in this benchmark run: `main` calls it
/// before the renderer's start-time rows are decided (`authored_after_ini`, the upscaler),
/// after the CPU placement, which keeps the command line's in a benchmark.
pub fn read_ini_in_benchmark() {
    BENCHMARK_READS_INI.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The rows of the settings page's Graphics and Display tabs a benchmark run with
/// `--benchmark-settings stored` does not read, and why (docs/design/benchmark-mode.md,
/// "Stored settings"). Every other row of those two tabs it registers and reads.
pub const BENCHMARK_ABSENT: &[(&str, &str)] = &[
    ("quality", "it reads the rows it covers and sets none at the start; its Steam Deck first start writes the INI"),
    (crate::quality_governor::KEY, "a benchmark measures fixed settings, which the governor would lower while it measures"),
    (TEXTURE_STREAMING_KEY, "a benchmark measures fixed settings, and streaming changes the textures loaded while it measures"),
    ("monitor", "the window is the benchmark's own (--size)"),
    (nvf_play::settings_layout::gpu::KEY, "not a row there: the start reads the saved GPU itself (gpu_choice.rs), as a play run does"),
    ("resolution", "the window is the benchmark's own (--size)"),
    ("borderless", "the window is the benchmark's own (--size)"),
    ("split-layout", "the window is the benchmark's own (--size)"),
    ("field-of-view", "a benchmark keeps the command line's (--fov)"),
    ("viewmodel-field-of-view", "a benchmark draws no weapon in the hands"),
    ("hdr-output", "the window's output is the benchmark's own"),
    ("display-sync", "every benchmark presents its frames uncapped"),
    ("frame-cap", "every benchmark presents its frames uncapped"),
    ("physics-rate", "the play mode's physics, which a benchmark does not run"),
    (FRAME_GENERATION_KEY, "every benchmark draws without generated frames"),
    (FRAMES_KEY, "every benchmark draws without generated frames"),
    ("language", "the game's interface, which a benchmark does not draw"),
    ("menu-font", "the game's interface, which a benchmark does not draw"),
    ("box-background", "the game's interface, which a benchmark does not draw"),
    ("dialogue-subtitles", "the game's interface, which a benchmark does not draw"),
    ("general-subtitles", "the game's interface, which a benchmark does not draw"),
    ("dialogue-goodbye-hint", "the game's interface, which a benchmark does not draw"),
    ("UsePipBoy", "the game's interface, which a benchmark does not draw"),
    ("quantity-select-short-keys", "the game's interface, which a benchmark does not draw"),
    ("restart-prompt", "the game's interface, which a benchmark does not draw"),
    ("subtitle-position", "the game's interface, which a benchmark does not draw"),
    ("settings-view", "the pause menu's settings page, which a benchmark does not draw"),
    ("sneak-gauges", "the game's interface, which a benchmark does not draw"),
    ("caravan-tips", "the game's interface, which a benchmark does not draw"),
    ("dynamic-crosshair", "the game's interface, which a benchmark does not draw"),
    ("crosshair-style", "the game's interface, which a benchmark does not draw"),
    ("crosshair-size", "the game's interface, which a benchmark does not draw"),
    ("crosshair-thickness", "the game's interface, which a benchmark does not draw"),
    ("crosshair-gap", "the game's interface, which a benchmark does not draw"),
    ("crosshair-colour", "the game's interface, which a benchmark does not draw"),
    ("crosshair-own-opacity", "the game's interface, which a benchmark does not draw"),
    ("crosshair-opacity", "the game's interface, which a benchmark does not draw"),
    ("crosshair-first-person", "the game's interface, which a benchmark does not draw"),
    ("crosshair-third-person", "the game's interface, which a benchmark does not draw"),
    ("crosshair-aim-first-person", "the game's interface, which a benchmark does not draw"),
    ("crosshair-aim-third-person", "the game's interface, which a benchmark does not draw"),
    ("crosshair-scoped", "the game's interface, which a benchmark does not draw"),
    ("crosshair-no-gun", "the game's interface, which a benchmark does not draw"),
    ("crosshair-spread-shows", "the game's interface, which a benchmark does not draw"),
    ("crosshair-spread-limit", "the game's interface, which a benchmark does not draw"),
    ("crosshair-spread-speed", "the game's interface, which a benchmark does not draw"),
    ("crosshair-spread-scale", "the game's interface, which a benchmark does not draw"),
    ("crosshair-shotguns", "the game's interface, which a benchmark does not draw"),
    ("crosshair-shotgun-style", "the game's interface, which a benchmark does not draw"),
    ("crosshair-outline", "the game's interface, which a benchmark does not draw"),
    ("crosshair-aim-no-sights", "the game's interface, which a benchmark does not draw"),
    ("location-load-screens", "the game's interface, which a benchmark does not draw"),
    ("native-mcm", "the game's interface, which a benchmark does not draw"),
    ("ui-scale", "the game's interface, which a benchmark does not draw"),
    ("menu-scale", "the game's interface, which a benchmark does not draw"),
    ("hud-colour", "the game's interface, which a benchmark does not draw"),
    ("hud-red", "the game's interface, which a benchmark does not draw"),
    ("hud-green", "the game's interface, which a benchmark does not draw"),
    ("hud-blue", "the game's interface, which a benchmark does not draw"),
    ("pipboy-colour", "the game's interface, which a benchmark does not draw"),
    ("pipboy-red", "the game's interface, which a benchmark does not draw"),
    ("pipboy-green", "the game's interface, which a benchmark does not draw"),
    ("pipboy-blue", "the game's interface, which a benchmark does not draw"),
    ("fps-counter", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-fps", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-graph", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-split", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-cpu", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-gpu", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-vram", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-ram", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-loaded", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-upscaling", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-version", "a benchmark draws its own performance overlay, whatever this row says"),
    ("fps-counter-low", "a benchmark draws its own performance overlay, whatever this row says"),
];

/// The rows of another tab a benchmark with stored settings reads all the same: how its
/// frames reach the window, on Debug since #9746. Android has no such row
/// ([`DEFERRED_PRESENT_KEY`]).
#[cfg(not(target_os = "android"))]
const BENCHMARK_ELSEWHERE: &[&str] = &[DEFERRED_PRESENT_KEY];
#[cfg(target_os = "android")]
const BENCHMARK_ELSEWHERE: &[&str] = &[];

/// Whether a benchmark run with stored settings reads the row `key` (any case): a row the
/// settings page shows on its Graphics or Display tab (`nvf_play::settings_layout::SECTIONS`)
/// and not one of [`BENCHMARK_ABSENT`], or one of [`BENCHMARK_ELSEWHERE`].
pub fn benchmark_reads(key: &str) -> bool {
    let tab = nvf_play::settings_layout::SECTIONS.iter().find(|s| s.keys.iter().any(|k| k.eq_ignore_ascii_case(key))).map(|s| s.placement.tab);
    BENCHMARK_ELSEWHERE.iter().any(|k| k.eq_ignore_ascii_case(key)) || matches!(tab, Some("Graphics" | "Display")) && !BENCHMARK_ABSENT.iter().any(|(k, _)| k.eq_ignore_ascii_case(key))
}

/// How many of the rows a benchmark run reads ([`benchmark_rows_only`]'s lines) `text` holds:
/// 0 for no file (empty text), an empty one, or one without them, as a fresh install's.
pub fn benchmark_rows_stored(text: &str) -> usize {
    fnv_install::ini_pairs(&benchmark_rows_only(text), nvf_play::settings::SECTION).len()
}

/// The INI's text as a benchmark run reads it (an INI migration, run before the rows read
/// it): `[Settings]`'s lines of the rows it reads ([`benchmark_reads`]) and of the Upscaler
/// row's older key, in the file's order; nothing else, so no other row registered in the
/// run (the player reports' own, HDR output) takes a stored value.
pub fn benchmark_rows_only(text: &str) -> String {
    use std::fmt::Write as _;
    let section = nvf_play::settings::SECTION;
    fnv_install::ini_pairs(text, section).into_iter().filter(|(k, _)| k.eq_ignore_ascii_case(LEGACY_KEY) || benchmark_reads(k)).fold(format!("[{section}]\n"), |mut out, (k, v)| {
        let _ = writeln!(out, "{k}={v}");
        out
    })
}

/// The settings switches this run's command line gave (`nvf_play::settings::GivenSwitches`):
/// the `--name` of each argument, without the `--size` a run taking over a load is given
/// (the window's size then, handoff.rs). They win over the INI in a test run: a timed,
/// measured or pictured run, whose results must be those of its switches (#1382).
pub fn given_switches(win: bool, line: &[String]) -> nvf_play::settings::GivenSwitches {
    let handoff = line.iter().any(|a| a == "--handoff" || a.starts_with("--handoff="));
    let given = line
        .iter()
        .filter(|a| a.starts_with("--"))
        .map(|a| a.split('=').next().unwrap_or(a).to_string())
        .filter(|a| !(handoff && a == "--size"))
        .collect();
    nvf_play::settings::GivenSwitches { given, win }
}

pub const FRAME_GENERATION_KEY: &str = "frame-generation";
pub const FRAMES_KEY: &str = "frame-generation-frames";
pub const LEGACY_KEY: &str = "fsr-upscaling";
pub const DEFERRED_PRESENT_KEY: &str = "deferred-present";
pub const TEXTURE_STREAMING_KEY: &str = "texture-streaming";

/// The Terrain parallax row's availability in the game, by the run's Authored materials
/// state (`session`, nvf_assets `authored::enabled`, fixed at the start), not the row's
/// saved value (`row`, which the launcher's NEEDS rule follows for the next start): free
/// while the run has authored materials, even with the row turned off for the next start
/// (the height maps stay loaded); greyed with a restart note while the row is on but the run
/// started without them; the NEEDS words while both are off [design, #3322 review]. Not
/// greyed by Terrain anti-tiling: the march runs under it, over its taps (#7343; #5135
/// greyed it while no march ran there).
pub fn parallax_status(session: bool, row: bool) -> Option<&'static str> {
    match (session, row) {
        (true, _) => None,
        (false, true) => Some(PARALLAX_RESTART),
        (false, false) => Some(PARALLAX_NEEDS),
    }
}

/// The Terrain parallax depth row's availability in the game: greyed as Terrain parallax is
/// greyed for the run's Authored materials ([`parallax_status`]'s words), then while that row
/// is off (`parallax`), in the shared rules' order: nothing it sets is drawn then [design,
/// #7342]. The Terrain parallax contrast row's too, for the same reason [design, #7403]. Not
/// by Terrain anti-tiling, under which the march draws too (#7343).
pub fn parallax_depth_status(session: bool, authored: bool, parallax: bool) -> Option<&'static str> {
    match parallax_status(session, authored) {
        Some(why) => Some(why),
        None => (!parallax).then_some(PARALLAX_DEPTH_NEEDS),
    }
}

/// The Eye adaptation row's availability in the game: free with the light glow on (`glow`)
/// or under this run's Physical lighting (`physical`, nvf_assets `authored::physical_pbr`,
/// fixed at the start, as the camera's HDR and auto exposure follow it), else the shared
/// NEEDS words [design, #5135].
pub fn eye_status(glow: bool, physical: bool) -> Option<&'static str> {
    (!glow && !physical).then_some(EYE_NEEDS)
}

/// The Cloud height row's availability in the game (#4727 part B; cloud_height.rs): it moves
/// only the archetype clouds, drawn while Volumetric clouds is on (`clouds`) under this run's
/// Physical lighting (`physical_run`), so it is greyed otherwise. A run that has Physical
/// lighting draws them whatever its row says now (Physical lighting is fixed at the start, with
/// or without a material pack since #8060), so it is free then, as the Terrain parallax row
/// follows the run's Authored materials. A run without it: by the shared rules' words
/// (nvf-settings-layout `NEEDS`) while Physical lighting's row is off, and as waiting for a
/// restart while the row is on. Nothing here asks for a material pack (#8060 undid #7711's rule).
///
/// Smoke `cloud-height-steps` (first run 14 Dec 2026, under #7711's pack rule): a run with
/// Physical lighting but no pack greyed this row, so the pause menu dropped each choice; the
/// row now follows the run's Physical lighting.
pub fn cloud_height_status(clouds: bool, physical_row: bool, physical_run: bool) -> Option<&'static str> {
    if !clouds {
        return Some(CLOUD_HEIGHT_NEEDS_CLOUDS);
    }
    if physical_run {
        return None;
    }
    Some(if physical_row { CLOUD_HEIGHT_RESTART } else { CLOUD_HEIGHT_NEEDS_PHYSICAL })
}

/// The field of view's degrees for a slider part, whole.
pub fn fov_degrees(v: f32) -> f32 {
    slider_degrees(v, FOV_MIN, FOV_MAX)
}

/// The slider part for `deg` degrees, as `Slider::fit` keeps parts.
pub fn fov_part(deg: f32) -> f32 {
    degrees_part(deg, FOV_MIN, FOV_MAX)
}

/// The viewmodel field of view's degrees for a slider part, whole.
pub fn viewmodel_fov_degrees(v: f32) -> f32 {
    slider_degrees(v, VIEWMODEL_FOV_MIN, VIEWMODEL_FOV_MAX)
}

/// The slider part for a viewmodel field of view of `deg` degrees, as `Slider::fit` keeps parts.
pub fn viewmodel_fov_part(deg: f32) -> f32 {
    degrees_part(deg, VIEWMODEL_FOV_MIN, VIEWMODEL_FOV_MAX)
}

/// The slider part for `deg` degrees of `min` to `max`, as `Slider::fit` keeps parts.
pub fn degrees_part(deg: f32, min: f32, max: f32) -> f32 {
    ((deg - min) / (max - min) * 1000.0).round().clamp(0.0, 1000.0) / 1000.0
}

/// Whole degrees from `min` to `max` for a slider part.
pub fn slider_degrees(v: f32, min: f32, max: f32) -> f32 {
    (min + v.clamp(0.0, 1.0) * (max - min)).round()
}

/// `v` to the thousandth, as the INI keeps a slider (`nvf_play::settings::Slider::fit`), so
/// a value read back from the INI equals the getter's and is no change at the start.
pub fn to_thousandth(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// `v` on a slider's step of `1 / per`: the INI keeps a slider to the thousandth, so 1/16
/// comes back as 0.063; this puts it back on the step (10 degrees across, not 10.08).
pub fn to_step(v: f32, per: f32) -> f32 {
    (v * per).round() / per
}

/// The Upscaler row's choice of this name (any case).
pub fn upscaler_named(name: &str) -> Option<Upscaler> {
    UPSCALERS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name.trim())).map(|(_, u)| *u)
}

/// The quality of this name (any case).
pub fn quality_named(name: &str) -> Option<UpscaleQuality> {
    UpscaleQuality::ALL.into_iter().find(|q| q.name().eq_ignore_ascii_case(name.trim()))
}
pub const PARALLAX_RESTART: &str = "After a restart (Authored Materials)";
pub const PARALLAX_NEEDS: &str = "Needs Authored Materials.";
pub const PARALLAX_DEPTH_NEEDS: &str = "Needs Terrain Parallax.";
pub const EYE_NEEDS: &str = "Needs Light Glow (HDR).";
pub const CLOUD_HEIGHT_RESTART: &str = "After a restart (Physical Lighting)";
pub const CLOUD_HEIGHT_NEEDS_CLOUDS: &str = "Needs Volumetric Clouds.";
pub const CLOUD_HEIGHT_NEEDS_PHYSICAL: &str = "Needs Physical Lighting.";
pub const FOV_MIN: f32 = 50.0;
pub const FOV_MAX: f32 = 110.0;
pub const VIEWMODEL_FOV_MIN: f32 = 30.0;
pub const VIEWMODEL_FOV_MAX: f32 = 90.0;
pub const UPSCALERS: [(&str, Upscaler); 6] = [("Off", Upscaler::Off), ("FSR 3.1", Upscaler::Fsr), ("DLSS", Upscaler::Dlss), ("SGSR 2", Upscaler::Sgsr2), ("Bilinear", Upscaler::Bilinear), ("MetalFX", Upscaler::MetalFx)];
