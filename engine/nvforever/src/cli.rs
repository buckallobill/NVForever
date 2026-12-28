//! Host bindings for the engine-independent clap parser.
use super::*;
use clap::{ArgMatches, Command, CommandFactory, FromArgMatches};

#[derive(Clone, Resource, Deref, DerefMut)]
pub(crate) struct Args {
    #[deref]
    raw: nvf_cli::Args,
    pub(crate) sun_shadows: Option<shadow_rate::SunShadowMode>,
    pub(crate) light_shadows: Option<light_shadows::LightShadowMode>,
    pub(crate) smooth_terrain: Option<nvf_play::smooth_terrain::Smoothing>,
    pub(crate) window: window_mode::WindowChoice,
    pub(crate) cpu_cache_placement: Option<cpu_placement::Mode>,
    pub(crate) frame_generation: Option<frame_gen::FrameGenKind>,
    pub(crate) graphics: Option<graphics::Preset>,
    pub(crate) fsr: Option<graphics::FsrMode>,
    pub(crate) upscaler: Option<upscaler::Upscaler>,
    pub(crate) upscaler_quality: Option<upscaler::UpscaleQuality>,
    pub(crate) dlss_model: Option<upscaler::DlssModel>,
    pub(crate) ambient_occlusion: Option<ssao::AoLevel>,
    pub(crate) benchmark_presets: Vec<graphics::Preset>,
    pub(crate) benchmark_process: Option<benchmark::Process>,
    pub(crate) benchmark_settings: Option<benchmark::SettingsSource>,
    pub(crate) benchmark_overlay: Option<benchmark::Overlay>,
    pub(crate) benchmark_quality: Option<benchmark::QualityArg>,
    pub(crate) benchmark_sweep: Option<benchmark::SweepMode>,
    pub(crate) benchmark_sweep_baseline: Option<benchmark::SweepBaseline>,
    pub(crate) physics_hz: Option<nvf_play::phys_rate::RateChoice>,
    pub(crate) actor_pose: actors::ActorPose,
    pub(crate) actor_weapons: weapons::WeaponMode,
    pub(crate) window_at: Option<IVec2>,
    pub(crate) handoff_window: Option<handoff::OldWindow>,
}

trait EngineValue {
    type Output;
    fn engine(self) -> Self::Output;
}

macro_rules! bridge {
    ($src:ident => $dst:path { $($variant:ident),+ }) => {
        impl EngineValue for nvf_cli::$src {
            type Output = $dst;
            fn engine(self) -> Self::Output {
                match self { $(Self::$variant => Self::Output::$variant),+ }
            }
        }
    };
}

bridge!(SunShadowMode => shadow_rate::SunShadowMode { Performance, Quality });
bridge!(LightShadowMode => light_shadows::LightShadowMode { Off, Performance, Quality });
bridge!(Smoothing => nvf_play::smooth_terrain::Smoothing { Off, Sub2, Sub4, Near });
bridge!(WindowChoice => window_mode::WindowChoice { Windowed, Borderless });
bridge!(CpuPlacement => cpu_placement::Mode { Auto, Off });
bridge!(FrameGenKind => frame_gen::FrameGenKind { Off, Fsr, Dlss });
bridge!(Preset => graphics::Preset { Vanilla, Enhanced });
bridge!(FsrMode => graphics::FsrMode { Off, NativeAa, Quality, Balanced, Performance, UltraPerformance });
bridge!(Upscaler => upscaler::Upscaler { Off, Fsr, Dlss, Sgsr2, Bilinear, MetalFx });
bridge!(UpscaleQuality => upscaler::UpscaleQuality { NativeAa, Quality, Balanced, Performance, UltraPerformance });
bridge!(DlssModel => upscaler::DlssModel { Default, K, L, M, J });
bridge!(AoLevel => ssao::AoLevel { Performance, Quality });
bridge!(Process => benchmark::Process { Fresh, Shared });
bridge!(SettingsSource => benchmark::SettingsSource { Flags, Stored });
bridge!(Overlay => benchmark::Overlay { On, Off });
bridge!(QualityArg => benchmark::QualityArg { Low, Medium, High, VeryHigh, SteamDeck });
bridge!(SweepMode => benchmark::SweepMode { Short, Long });
bridge!(SweepBaseline => benchmark::SweepBaseline { Defaults, Stored });
bridge!(ActorPose => actors::ActorPose { Bind, Idle });
bridge!(WeaponMode => weapons::WeaponMode { None, Holstered, Drawn });

impl From<nvf_cli::Args> for Args {
    fn from(raw: nvf_cli::Args) -> Self {
        Self {
            sun_shadows: raw.sun_shadows.map(EngineValue::engine),
            light_shadows: raw.light_shadows.map(EngineValue::engine),
            smooth_terrain: raw.smooth_terrain.map(EngineValue::engine),
            window: raw.window.engine(),
            cpu_cache_placement: raw.cpu_cache_placement.map(EngineValue::engine),
            frame_generation: raw.frame_generation.map(EngineValue::engine),
            graphics: raw.graphics.map(EngineValue::engine),
            fsr: raw.fsr.map(EngineValue::engine),
            upscaler: raw.upscaler.map(EngineValue::engine),
            upscaler_quality: raw.upscaler_quality.map(EngineValue::engine),
            dlss_model: raw.dlss_model.map(EngineValue::engine),
            ambient_occlusion: raw.ambient_occlusion.map(EngineValue::engine),
            benchmark_presets: raw.benchmark_presets.iter().copied().map(EngineValue::engine).collect(),
            benchmark_process: raw.benchmark_process.map(EngineValue::engine),
            benchmark_settings: raw.benchmark_settings.map(EngineValue::engine),
            benchmark_overlay: raw.benchmark_overlay.map(EngineValue::engine),
            benchmark_quality: raw.benchmark_quality.map(EngineValue::engine),
            benchmark_sweep: raw.benchmark_sweep.map(EngineValue::engine),
            benchmark_sweep_baseline: raw.benchmark_sweep_baseline.map(EngineValue::engine),
            physics_hz: raw.physics_hz.map(|rate| match rate {
                nvf_cli::RateChoice::Fixed(hz) => nvf_play::phys_rate::RateChoice::Fixed(hz),
                nvf_cli::RateChoice::Fps => nvf_play::phys_rate::RateChoice::Fps,
            }),
            actor_pose: raw.actor_pose.engine(),
            actor_weapons: raw.actor_weapons.engine(),
            window_at: raw.window_at.map(IVec2::from_array),
            handoff_window: raw.handoff_window.as_deref().map(|s| handoff::OldWindow::parse(s).expect("validated handoff window")),
            raw,
        }
    }
}

impl Parser for Args {}

impl CommandFactory for Args {
    fn command() -> Command { nvf_cli::Args::command() }
    fn command_for_update() -> Command { nvf_cli::Args::command_for_update() }
}

impl FromArgMatches for Args {
    fn from_arg_matches(matches: &ArgMatches) -> Result<Self, clap::Error> {
        nvf_cli::Args::from_arg_matches(matches).map(Self::from)
    }

    fn from_arg_matches_mut(matches: &mut ArgMatches) -> Result<Self, clap::Error> {
        nvf_cli::Args::from_arg_matches_mut(matches).map(Self::from)
    }

    fn update_from_arg_matches(&mut self, matches: &ArgMatches) -> Result<(), clap::Error> {
        let mut raw = self.raw.clone();
        raw.update_from_arg_matches(matches)?;
        *self = raw.into();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_defaults_track_engine_constants() {
        let args = Args::parse_from(["nvforever"]);
        assert_eq!(args.shadow_distance, sky::DEFAULT_SHADOW_DISTANCE);
        assert_eq!(args.shadow_thin, shadow_thin::DEFAULT_RATIO);
        assert_eq!(args.viewmodel_fov, player_body::FIRST_PERSON_FOV);
        assert_eq!(args.npc_speed, nav::WALK_SPEED);
    }

    #[test]
    fn cli_aliases_match_engine_settings() {
        for value in ["off", "on", "2×2", "4 x 4 near", "4x4-near", "no", "unknown"] {
            let args = Args::try_parse_from(["nvforever", "--smooth-terrain", value]);
            assert_eq!(args.ok().and_then(|a| a.smooth_terrain), nvf_play::smooth_terrain::Smoothing::parse(value));
        }
        for value in ["yes", "0", "FSR 3.1", "fsr3", "dlss", "unknown"] {
            let args = Args::try_parse_from(["nvforever", "--frame-generation", value]);
            assert_eq!(args.ok().and_then(|a| a.frame_generation), frame_gen::FrameGenKind::parse(value));
        }
        for value in ["59", "60", "120 Hz", "160", "161", "match display", "FPS"] {
            let args = Args::try_parse_from(["nvforever", "--physics-hz", value]);
            assert_eq!(args.ok().and_then(|a| a.physics_hz), nvf_play::phys_rate::parse_arg(value).ok());
        }
    }
}
