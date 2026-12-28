//! The launcher's built-in copy of a fresh install's settings page
//! (`crates/nvf-settings-layout/default-menu.json`, #9903), held to the game's own rows: the
//! registry as a player's start fills it, over a stub load order made here (no game data).
//! When a row's kind, words or default changes, the test says so, and
//! `NVF_WRITE_DEFAULT_MENU=1 cargo test --release --locked -p nvforever --lib default_menu`
//! writes the file again.

use super::*;
use clap::Parser;
use nvf_play::settings_layout::{defaults, menu::{Kind, Menu}, SECTIONS};

const WRITE: &str = "NVF_WRITE_DEFAULT_MENU";

fn sub(sig: &[u8; 4], data: Vec<u8>) -> fnv_esm::raw::Subrecord {
    fnv_esm::raw::Subrecord { sig: *sig, data, extended: false }
}

fn record(sig: &[u8; 4], flags: u32, id: u32, subs: &[fnv_esm::raw::Subrecord]) -> Vec<u8> {
    let body = fnv_esm::raw::write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}

/// One master with its header and the player's base record (as nvf-play's
/// tests/play_schedule.rs makes it).
fn stub_data() -> nvf_play::PlayData {
    let header = record(b"TES4", 1, 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat())]);
    let player = record(b"NPC_", 0, fnv_sim::FormId::PLAYER_BASE.0, &[sub(b"EDID", b"Player\0".to_vec()), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let group = [&b"GRUP"[..], &((24 + player.len()) as u32).to_le_bytes(), b"NPC_", &0i32.to_le_bytes(), &[0; 8], &player].concat();
    let plugin = fnv_esm::Plugin::parse(&[header, group].concat(), "MenuStub.esm".into()).unwrap();
    let plugins = Box::leak(vec![plugin].into_boxed_slice());
    nvf_play::PlayData {
        lo: Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap())),
        schema: Box::leak(Box::new(fnv_esm::Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap())),
        index: Box::leak(Box::default()),
        world: 0,
        interior: None,
        eye: [0.0; 3],
        heading_deg: 0.0,
        pitch_deg: 0.0,
        auto_walk: 0.0,
        start_at_cell_spot: false,
        packages: false,
    }
}

/// The app of a player's start with no arguments (main.rs), as far as the rows on the
/// launcher's tabs read it: the play mode's plugins, the renderer's states as `main` takes
/// them from the arguments, then every row's registration.
fn player_app() -> App {
    // The test's own empty home stands for the game folder: no preset files, no code mods.
    let data = std::env::var("NVFOREVER_HOME").unwrap();
    let args = Args::try_parse_from(crate::with_default_mode(vec!["nvforever".to_string(), "--data".to_string(), data])).unwrap();
    assert_eq!(args.msaa, 4, "the samples below");
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .build()
            .set(bevy::render::RenderPlugin { render_creation: bevy::render::settings::WgpuSettings { backends: None, ..default() }.into(), ..default() })
            .set(WindowPlugin { primary_window: None, exit_condition: bevy::window::ExitCondition::DontExit, close_when_requested: false, ..default() })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<bevy::audio::AudioPlugin>(),
    );
    // As main.rs before the play mode's plugins.
    nvf_play::smooth_terrain::set_setting(args.smooth_terrain.unwrap_or(nvf_play::smooth_terrain::Smoothing::DEFAULT));
    nvf_play::voice::set_dialogue_subtitles(!args.no_dialogue_subtitles);
    nvf_play::voice::set_general_subtitles(!args.no_general_subtitles);
    app.insert_resource(if args.menu_pause == "original" { nvf_play::pause::MenuPause::Original } else { nvf_play::pause::MenuPause::Living });
    app.insert_resource(args.dialogue_look_settings());
    app.insert_resource(nvf_play::dialogue_zoom::ZoomSettings { enabled: !args.no_dialogue_zoom });
    app.insert_resource(nvf_play::dialogue_orbit::OrbitSettings { enabled: args.dialogue_free_camera });
    app.insert_resource(nvf_play::voice::VoiceSettings { play: !args.no_voice, volume: args.voice_volume, ..Default::default() });
    app.insert_resource(nvf_play::sfx::SfxSettings { play: !args.no_sound, reverb: !args.no_reverb, occlusion: args.sound_occlusion, ..Default::default() });
    app.insert_resource(nvf_play::combat::HitMarks { show: args.hit_markers });
    app.insert_resource(nvf_play::music::MusicSettings { play: !args.no_music, volume: args.music_volume });
    let mut sky = SkyState::default();
    sky.shadows = crate::shadow_rate::sun_shadows_start(args.sun_shadows.is_some(), args.play, args.no_sun_shadows) && args.shadow_distance > 0.0;
    sky.grade = !args.no_grade;
    app.insert_resource(sky)
        .insert_resource(crate::shadow_rate::PerformanceShadows::default())
        .insert_resource(DrawDistances::new(&args))
        .insert_resource(GrassConfig { enabled: !args.no_grass, fade_start: 0.0, fade_range: 0.0, light: (1.0, 1.0), generate: Default::default() })
        .insert_resource(Graphics::preset(crate::graphics_preset(&args)))
        .insert_resource(graphics::MsaaSetting(Msaa::Sample4))
        .insert_resource(crate::anti_lag::LatencyReduction { on: args.latency_reduction, by_frame_generation: false })
        .insert_resource(FramePace { sync: DisplaySync::Vsync, cap: args.frame_cap.unwrap_or(0) })
        .insert_resource(crate::frame_gen::FrameGeneration { kind: args.frame_generation.unwrap_or_default() })
        .insert_resource(crate::light_shadows::LightShadows::of(args.light_shadows.unwrap_or(crate::light_shadows::LightShadowMode::Off)))
        .insert_resource(FpsCounter { show: args.fps, ..default() })
        .insert_resource(crate::terrain_wireframe::TerrainWireframe::new(args.terrain_wireframe))
        .init_resource::<window_mode::FullScreenSize>()
        .init_resource::<window_mode::MonitorModes>()
        .init_resource::<window_mode::MonitorChoice>()
        .init_resource::<crate::frame_gen::DlssgFrames>()
        .init_resource::<crate::terrain::TerrainParallaxDepth>()
        .init_resource::<crate::terrain::TerrainParallaxContrast>()
        .init_resource::<crate::medium_air_demand::AirStrengthSetting>()
        .init_resource::<FlashlightLook>();
    let mut body = PlayerBody::default();
    body.first_person_body = args.first_person_body;
    body.weapon_sway = !args.no_weapon_sway;
    body.head_bob = args.head_bob;
    body.weapon_lower = !args.no_weapon_lower;
    body.true_iron_sights = !args.no_true_iron_sights;
    app.insert_resource(body);
    app.insert_resource(args);
    // The rows other plugins of the game register.
    app.add_plugins((crate::hdr::HdrPlugin, crate::tone_presets::TonePresetsPlugin, nvf_play::PlayPlugin(stub_data()), nvf_coop_voice::CoopVoicePlugin));
    nvf_play::split_screen::register_layout(&mut app, "Display");
    crate::coop::net_settings::register(&mut app);
    register(&mut app);
    // With code mods installed (`register`).
    crate::codemod_gltf::budget::register(&mut app);
    shader_budget::register(&mut app);
    motion_budget::register(&mut app);
    app
}

/// The page of a fresh install: the launcher's tabs, without what this PC, the game's files or
/// the player's answer decide (`defaults::LEFT_OUT`, `LISTS_OF_THIS_PC`).
fn fresh_menu() -> Menu {
    let mut app = player_app();
    let world = app.world_mut();
    // No INI: what each row reads before one is applied.
    world.insert_resource(nvf_play::settings::SettingsFile(None));
    nvf_play::settings::apply_stored(world);
    let mut m = nvf_play::settings_menu::menu_of(world, world.resource::<nvf_play::settings::Settings>());
    (m.version, m.layout) = (String::new(), String::new());
    m.tabs.retain(|t| defaults::LAUNCHER_TABS.contains(&t.name.as_str()));
    for c in m.tabs.iter_mut().flat_map(|t| &mut t.categories) {
        for r in &mut c.rows {
            // The rules are the shared table's (`nvf_settings_layout::needs`).
            r.needs.clear();
            r.shown_with = None;
            let left_out = defaults::why_left_out(&r.key).is_some();
            if left_out || defaults::LISTS_OF_THIS_PC.contains(&r.key.as_str()) {
                r.kind = Kind::List { choices: Vec::new() };
            }
            if left_out {
                r.default.clear();
            }
        }
    }
    m
}

/// The file's text: a row a line, so a change of one row is one line's.
fn text_of(m: &Menu) -> String {
    let json = |v: serde_json::Value| v.to_string();
    let tabs: Vec<String> = m
        .tabs
        .iter()
        .map(|t| {
            let categories: Vec<String> = t
                .categories
                .iter()
                .map(|c| {
                    let rows: Vec<String> = c.rows.iter().map(|r| serde_json::to_string(r).unwrap()).collect();
                    format!("{{\"group\":{},\"heading\":{},\"rows\":[\n{}\n]}}", json(c.group.clone().into()), json(c.heading.clone().into()), rows.join(",\n"))
                })
                .collect();
            format!("{{\"name\":{},\"label\":{},\"categories\":[\n{}\n]}}", json(t.name.clone().into()), json(t.label.clone().into()), categories.join(",\n"))
        })
        .collect();
    format!("{{\"version\":\"\",\"layout\":\"\",\"tabs\":[\n{}\n]}}\n", tabs.join(",\n"))
}

/// Run in a process of its own, with a home folder of its own: rows read process-wide states
/// (the subtitles', the smooth terrain's) other tests set.
#[test]
fn the_launchers_default_menu_is_the_games() {
    const CHILD: &str = "NVF_TEST_DEFAULT_MENU_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let home = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["settings::default_menu::the_launchers_default_menu_is_the_games", "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .env("NVFOREVER_HOME", home.path())
            .output()
            .expect("start the test alone");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && text.contains("1 passed"), "{text}\n{}", String::from_utf8_lossy(&output.stderr));
        return;
    }
    let m = fresh_menu();
    // Every row the launcher shows is in it, or left out for a reason.
    for s in SECTIONS.iter().filter(|s| defaults::LAUNCHER_TABS.contains(&s.placement.tab)) {
        for k in s.keys {
            assert!(m.rows().any(|r| r.key == *k) || defaults::why_left_out(k).is_some(), "{k}: neither registered here nor left out");
        }
    }
    for r in m.rows() {
        assert!(r.default.is_empty() == defaults::why_left_out(&r.key).is_some(), "{}: no default and no reason, or both", r.key);
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/nvf-settings-layout/default-menu.json");
    if std::env::var_os(WRITE).is_some() {
        std::fs::write(&path, text_of(&m)).unwrap();
        return;
    }
    let held = Menu::parse(&std::fs::read_to_string(&path).unwrap()).expect("default-menu.json reads");
    for (now, was) in m.rows().zip(held.rows()) {
        assert_eq!(now, was, "{}: crates/nvf-settings-layout/default-menu.json is not the game's: write it again ({WRITE}=1, module notes)", now.key);
    }
    assert!(m == held, "crates/nvf-settings-layout/default-menu.json is not the game's: write it again ({WRITE}=1, module notes)");
}
