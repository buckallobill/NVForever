use super::*;
use crate::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use crate::owned_handles::{HandleKind, HandleToken};
use crate::phase2b::BodyVisibility;
use crate::phase4b::{
    self, ActorCue, CameraKeyframe, CutsceneSpec, CutsceneState, DebrisSpec, DestructTarget,
    DestructibleSpec, EventV04, EventV04Kind, FractureStage, MusicStem, MusicStemsSpec,
    Phase4bCommand, Phase4bHost, RadioStationSpec, RadioTrack, RadioTransmitter,
    RecordingPhase4bHost, SubtitleCue, VatsPartSpec, VatsTarget,
};

fn test_owner(mod_id: &str) -> OwnerScope {
    OwnerScope::new(
        SessionEpoch(1),
        mod_id,
        InstanceGeneration(1),
        TierKind::Gameplay,
    )
}

#[test]
fn v04_luau_allows_non_motion_and_rejects_motion_tokens() {
    let ok_manifest = r#"
id = "test-v04-radio"
name = "V04 Radio Luau"
version = "1.0.0"
authors = ["NVForever"]
license = "MIT"
description = "Cut 4A test"
function-prefix = "t4a"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
permissions = ["audio.radio", "combat.vats", "camera.cinematic", "world.destruct", "assets.preload", "audio.control", "events"]
"#;
    let parsed = Manifest::parse(ok_manifest).expect("non-motion 0.4 Luau manifest should parse");
    assert_eq!(parsed.api_version().unwrap(), ApiVersion::V04);

    let bad_manifest = r#"
id = "test-v04-motion-luau"
name = "V04 Motion Luau"
version = "1.0.0"
authors = ["NVForever"]
license = "MIT"
description = "Cut 4A test"
function-prefix = "t4a"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
permissions = ["anim.pose"]
"#;
    let err = Manifest::parse(bad_manifest).unwrap_err().to_string();
    assert!(
        err.contains("requires runtime = \"wasm\""),
        "unexpected error: {err}"
    );
}

#[test]
fn luau_take_tune_checks_permission_and_station_ownership() {
    let dir = tempfile::tempdir().unwrap();
    let world = super::gameplay_tests::WorldFixture::new();
    let mut game = world.game();
    let mut host = super::tests::host();
    host.disable_audio_epoch_limit();
    struct Radio {
        recorder: RecordingPhase4bHost,
        picked: AtomicBool,
    }
    impl Phase4bHost for Radio {
        fn execute(&self, command: Phase4bCommand) -> Result<(), String> {
            self.recorder.execute(command)
        }

        fn take_tune(&self, _: &OwnerScope, _: HandleToken) -> bool {
            self.picked.swap(false, Ordering::Relaxed)
        }

        fn restore_tune(&self, _: &OwnerScope, _: HandleToken) {
            self.picked.store(true, Ordering::Relaxed);
        }
    }
    let radio_host = Arc::new(Radio {
        recorder: RecordingPhase4bHost::default(),
        picked: AtomicBool::new(false),
    });
    host.set_phase4b_host(radio_host.clone()).unwrap();
    let mut load = |id: &str, permissions: &str, body: &str| {
        let root = dir.path().join(id);
        std::fs::create_dir(&root).unwrap();
        std::fs::write(
            root.join("codemod.toml"),
            format!(
                r#"
id = "{id}"
name = "{id}"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Radio selection"
function-prefix = "{id}_"
permissions = [{permissions}]
script-permissions = [{permissions}]
"#
            ),
        )
        .unwrap();
        std::fs::write(
            root.join("main.luau"),
            format!("function on_init()\n{body}\nend\n"),
        )
        .unwrap();
        let package = Package::open(&root).unwrap();
        host.load_package_in_game(&package, dir.path(), None, &mut game)
            .unwrap();
    };
    let radio = r#""audio.radio""#;
    load(
        "tuner",
        r#""audio.radio", "events", "save", "script.functions", "audio.control""#,
        r#"
        local r = nvf.radio_audio
        local function station(key)
            return assert(r.register_radio_station({
                key = key, name = key,
                tracks = {{id = "one", asset = "audio/one.wav", title = "One"}}
            }))
        end
        local h = station("first")
        local pick, err = r.take_tune(h)
        assert(pick == false and err == nil)
        assert(r.unregister_radio_station(h))
        pick, err = r.take_tune(h)
        assert(pick == nil and err.code == "not-found")
        local second = station("second")
        assert(script.register_function("tuner_Read", {}, "int"))
        function on_call()
            assert(r.take_tune(second))
            return "not an integer"
        end
        local retry = false
        function on_sounds_stop(ids)
            retry = ids[1] == 2
            if retry then
                storage.set("before_error", tostring(r.take_tune(second)))
                error("retry in the tick")
            end
            storage.set("stop", tostring(r.take_tune(second)))
        end
        function on_audio_tick()
            if not retry then error("unrelated tick failure") end
            storage.set("retry", tostring(r.take_tune(second)))
        end
        events.subscribe("tick")
        local first = true
        function on_event()
            local picked = r.take_tune(second)
            if first then
                first = false
                error("retry the pick")
            end
            storage.set("picked", tostring(picked))
        end
    "#,
    );
    let handle = radio_host
        .recorder
        .commands()
        .into_iter()
        .find_map(|cmd| match cmd {
            Phase4bCommand::RegisterRadioStation { token, spec, .. } if spec.key == "second" => {
                Some(token.get())
            }
            _ => None,
        })
        .unwrap();
    for (id, permissions, code) in [("foreign", radio, "not-found"), ("denied", "", "denied")] {
        load(
            id,
            permissions,
            &format!(
                r#"
            local pick, err = nvf.radio_audio.take_tune({handle})
            assert(pick == nil and err.code == "{code}")
        "#
            ),
        );
    }
    radio_host.picked.store(true, Ordering::Relaxed);
    host.gameplay_stage(&mut game, Some(0.016));
    assert!(host.gameplay_active("tuner"));
    assert!(radio_host.picked.load(Ordering::Relaxed));
    for expected in ["true", "false"] {
        host.gameplay_stage(&mut game, Some(0.016));
        assert_eq!(
            host.snapshot()["tuner"].storage["picked"],
            expected.as_bytes()
        );
    }

    let ctx = Ctx {
        unit: "radio".into(), opcode: 0, on: None, self_ref: None, action_ref: None,
        quest: None, inst: None, in_condition: false,
    };
    radio_host.picked.store(true, Ordering::Relaxed);
    let err = host.call_function(&mut game, "tuner_Read", &ctx, Vec::new()).unwrap_err();
    assert_eq!(err.code, ErrorCode::WrongType);
    assert!(radio_host.picked.load(Ordering::Relaxed));

    // A successful stop callback followed by a failed tick, then the reverse.
    for (id, key) in [(1, "stop"), (2, "retry")] {
        radio_host.picked.store(true, Ordering::Relaxed);
        let _ = host.run_audio_decide(0.016, Vec::new(), vec![id]);
        assert_eq!(host.snapshot()["tuner"].storage[key], b"true");
        assert!(!radio_host.picked.load(Ordering::Relaxed));
    }
    assert_eq!(host.snapshot()["tuner"].storage["before_error"], b"true");
}

#[test]
fn luau_keeps_the_manifest_version_and_receives_v04_events_on_patch_releases() {
    for api in ["0.4", "0.4.1"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("codemod.toml"),
            format!(
                r#"id = "patch-events"
name = "Patch events"
version = "1.0.0"
api = "{api}"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Version compatibility"
function-prefix = "PatchEvents_"
permissions = ["events", "save"]
"#
            ),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("main.luau"),
            r#"
            function on_init()
                nvf.events_v04.subscribe("cutscene_finished")
            end
            function on_event_v04(event)
                storage.set(event.kind, event.state)
            end
            "#,
        )
        .unwrap();
        let package = Package::open(dir.path()).unwrap();
        let world = super::gameplay_tests::WorldFixture::new();
        let mut game = world.game();
        let mut host = super::tests::host();
        host.load_package_in_game(&package, dir.path(), None, &mut game)
            .unwrap();
        let data = host.mods[0].gameplay.as_mut().unwrap().store.data_mut();
        assert_eq!(codemod::Host::api_version(data), api);
        host.dispatch_event_v04(
            EventV04::CutsceneFinished {
                owner_mod_id: package.manifest.id.clone(),
                cutscene: HandleToken::new(1).unwrap(),
                key: "intro".into(),
                state: CutsceneState::Completed,
            },
            Some(&mut game),
        );
        assert_eq!(
            host.snapshot()["patch-events"].storage["cutscene_finished"],
            b"completed"
        );
    }
}

#[test]
fn luau_041_can_poll_a_station_with_a_game_track() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "patchradio"
name = "Patch Radio"
version = "1.0.0"
api = "0.4.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Radio selection"
function-prefix = "Patch_"
permissions = ["audio.radio"]
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("main.luau"),
        r#"
        function on_init()
            local r = nvf.radio_audio
            local h = assert(r.register_radio_station({
                key = "patch", name = "Patch",
                tracks = {{id = "one", asset = "game:/sound/songs/t.ogg", title = "One"}}
            }))
            assert(r.take_tune(h) == false)
        end
    "#,
    )
    .unwrap();
    let package = Package::open(dir.path()).unwrap();
    let world = super::gameplay_tests::WorldFixture::new();
    let mut game = world.game();
    let mut host = super::tests::host();
    host.set_phase4b_host(Arc::new(RecordingPhase4bHost::default())).unwrap();
    host.load_package_in_game(&package, dir.path(), None, &mut game).unwrap();
}

#[test]
fn validate_radio_station_and_stems_bounds() {
    let valid_station = RadioStationSpec {
        key: "mojave_indie".into(),
        name: "Mojave Indie Radio".into(),
        transmitter: Some(RadioTransmitter {
            world_id: 0x000DA726,
            position: [100.0, 200.0, 50.0],
            radius: 15000.0,
            static_falloff: 0.35,
        }),
        tracks: vec![RadioTrack {
            id: "track_01".into(),
            asset: "audio/song1.ogg".into(),
            title: "Wasteland Blues".into(),
            artist: Some("The Drifters".into()),
            duration_secs: Some(185.0),
        }],
        shuffle: true,
        loop_playlist: true,
        initial_enabled: true,
    };
    phase4b::validate_radio_station(&valid_station).unwrap();

    let mut bad_path = valid_station.clone();
    bad_path.tracks[0].asset = "../escape.ogg".into();
    assert!(phase4b::validate_radio_station(&bad_path).is_err());

    let mut bad_ext = valid_station;
    bad_ext.tracks[0].asset = "audio/song1.mp3".into();
    assert!(phase4b::validate_radio_station(&bad_ext).is_err());

    let valid_stems = MusicStemsSpec {
        key: "boss_theme".into(),
        stems: vec![
            MusicStem {
                name: "ambient".into(),
                asset: "audio/ambient.ogg".into(),
                weight: 1.0,
            },
            MusicStem {
                name: "combat".into(),
                asset: "audio/combat.ogg".into(),
                weight: 0.0,
            },
        ],
        crossfade_ms: 1200,
        volume: 0.9,
    };
    phase4b::validate_music_stems(&valid_stems).unwrap();

    let mut dup_stems = valid_stems;
    dup_stems.stems[1].name = "ambient".into();
    assert!(phase4b::validate_music_stems(&dup_stems).is_err());
}

#[test]
fn validate_vats_cutscene_and_destructible_bounds() {
    let valid_vats = VatsPartSpec {
        part_id: "left_tire".into(),
        display_name: "Left Front Tire".into(),
        bone_or_node: "Wheel_FL".into(),
        local_offset: [0.0, 0.0, 12.0],
        hit_radius: 28.0,
        hit_chance_mod: -10.0,
        damage_mult: 1.5,
        max_hp: 120.0,
        destructible: true,
    };
    phase4b::validate_vats_part(&valid_vats).unwrap();

    let mut nan_vats = valid_vats;
    nan_vats.hit_radius = f32::NAN;
    assert!(phase4b::validate_vats_part(&nan_vats).is_err());

    let valid_cutscene = CutsceneSpec {
        key: "intro_pan".into(),
        duration_secs: 6.0,
        camera_track: vec![
            CameraKeyframe {
                time_secs: 0.0,
                position: [0.0, 0.0, 100.0],
                look_at: [100.0, 0.0, 100.0],
                fov_deg: 65.0,
                roll_deg: 0.0,
            },
            CameraKeyframe {
                time_secs: 6.0,
                position: [50.0, 50.0, 110.0],
                look_at: [100.0, 0.0, 100.0],
                fov_deg: 55.0,
                roll_deg: 2.0,
            },
        ],
        actor_cues: vec![ActorCue {
            time_secs: 1.0,
            actor: 0x14,
            move_to: Some([10.0, 20.0, 0.0]),
            anim_group: Some("Idle".into()),
            look_at: None,
        }],
        subtitles: vec![SubtitleCue {
            time_secs: 0.5,
            duration_secs: 3.0,
            speaker: "Ned Merrill".into(),
            text: "Welcome back to Dustyhollow.".into(),
            voice_asset: Some("voice/doc.wav".into()),
        }],
        letterbox: true,
        body_visibility: BodyVisibility::HideAll,
        skippable: true,
        lock_movement: true,
        priority: 100,
    };
    phase4b::validate_cutscene(&valid_cutscene).unwrap();

    let mut non_monotonic = valid_cutscene;
    non_monotonic.camera_track[1].time_secs = 0.0;
    non_monotonic.camera_track[0].time_secs = 2.0;
    assert!(phase4b::validate_cutscene(&non_monotonic).is_err());

    let valid_destruct = DestructibleSpec {
        max_hp: 200.0,
        stages: vec![
            FractureStage {
                hp_threshold: 100.0,
                replacement_asset: Some("assets/meshes/barricade_cracked.glb".into()),
                sound_asset: Some("audio/wood_crack.wav".into()),
                vfx_id: Some("dust_puff".into()),
            },
            FractureStage {
                hp_threshold: 0.0,
                replacement_asset: Some("assets/meshes/barricade_ruined.glb".into()),
                sound_asset: Some("audio/wood_break.wav".into()),
                vfx_id: Some("splinters".into()),
            },
        ],
        debris: Some(DebrisSpec {
            chunk_count: 8,
            chunk_asset: Some("assets/meshes/plank_chunk.glb".into()),
            impulse_scale: 1.2,
            lifetime_secs: 10.0,
        }),
        invalidate_navmesh: true,
        disable_collision_on_breach: true,
    };
    phase4b::validate_destructible(&valid_destruct).unwrap();

    let mut unsorted_stages = valid_destruct;
    unsorted_stages.stages.reverse();
    assert!(phase4b::validate_destructible(&unsorted_stages).is_err());
}

#[test]
fn recording_phase4b_host_tracks_state_and_events() {
    let rec = RecordingPhase4bHost::default();
    let owner = test_owner("mod.alpha");
    let tok_vats = HandleToken::new(10).unwrap();
    let tok_cut = HandleToken::new(11).unwrap();
    let tok_dest = HandleToken::new(12).unwrap();

    rec.execute(Phase4bCommand::RegisterVatsPart {
        owner: owner.clone(),
        token: tok_vats,
        target: VatsTarget::ActorRef(0x14),
        spec: VatsPartSpec {
            part_id: "core".into(),
            display_name: "Reactor Core".into(),
            bone_or_node: "Bip01 Spine2".into(),
            local_offset: [0.0; 3],
            hit_radius: 15.0,
            hit_chance_mod: 0.0,
            damage_mult: 2.0,
            max_hp: 150.0,
            destructible: true,
        },
    })
    .unwrap();
    assert_eq!(rec.get_vats_part_hp(&owner, tok_vats), Some(150.0));

    rec.execute(Phase4bCommand::PlayCutscene {
        owner: owner.clone(),
        token: tok_cut,
        spec: CutsceneSpec {
            key: "boss_intro".into(),
            duration_secs: 3.0,
            camera_track: vec![CameraKeyframe {
                time_secs: 0.0,
                position: [0.0; 3],
                look_at: [1.0, 0.0, 0.0],
                fov_deg: 70.0,
                roll_deg: 0.0,
            }],
            actor_cues: vec![],
            subtitles: vec![],
            letterbox: true,
            body_visibility: BodyVisibility::HideAll,
            skippable: true,
            lock_movement: true,
            priority: 50,
        },
    })
    .unwrap();
    assert_eq!(rec.cutscene_status(&owner, tok_cut), Some(CutsceneState::Playing));

    rec.execute(Phase4bCommand::RegisterDestructible {
        owner: owner.clone(),
        token: tok_dest,
        target: DestructTarget::WorldRef(0x1234),
        spec: DestructibleSpec {
            max_hp: 100.0,
            stages: vec![],
            debris: None,
            invalidate_navmesh: true,
            disable_collision_on_breach: true,
        },
    })
    .unwrap();
    rec.execute(Phase4bCommand::FractureProp {
        owner: owner.clone(),
        token: tok_dest,
        impact_point: [1.0, 2.0, 3.0],
        impulse: [0.0, 10.0, 5.0],
        damage: 45.0,
    })
    .unwrap();
    assert_eq!(rec.get_destructible_hp(&owner, tok_dest), Some(55.0));

    let ev = EventV04::CutsceneFinished {
        owner_mod_id: "mod.alpha".into(),
        cutscene: tok_cut,
        key: "boss_intro".into(),
        state: CutsceneState::Skipped,
    };
    assert_eq!(ev.kind(), EventV04Kind::CutsceneFinished);
    assert_eq!(ev.owner_mod_id(), "mod.alpha");
    assert_eq!(HandleKind::from_name("radio-station"), Some(HandleKind::RadioStation));
    assert_eq!(HandleKind::from_name("destructible"), Some(HandleKind::Destructible));
}

#[test]
fn phase4b_asset_paths_take_game_prefix_and_share_segment_rules() {
    // #8192: package-relative paths without `assets/` keep passing; `game:/` is checked alike.
    for ok in ["audio/song1.ogg", "game:/sound/fx/ping.wav", "assets/audio/a.wav"] {
        phase4b::validate_asset_path(ok, "asset").unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
    for bad in [
        "game:/",
        "game:/../escape.wav",
        "game:/sound//ping.wav",
        "game:/sound/./ping.wav",
        "game:/sound\\ping.wav",
        "game:/sound/pi\x07ng.wav",
        "game:/sound/pi?ng.wav",
        "game:/sound/ping /x.wav",
        "game:/C:/ping.wav",
        "/abs/ping.wav",
        "audio/trailing./x.wav",
    ] {
        assert!(phase4b::validate_asset_path(bad, "asset").is_err(), "{bad:?}");
    }
    let e = phase4b::validate_asset_path("/abs/x", "asset").unwrap_err();
    assert!(e.contains("game:/"), "{e}");
}

#[test]
fn game_asset_paths_need_api_041_at_every_validator_boundary() {
    use crate::ApiVersion::{V03, V031, V04, V041};
    use crate::{phase2a, phase2c, phase3_1_world};
    let sound = phase2a::SoundSource::Asset("game:/sound/fx/ping.wav".into());
    let req = phase3_1_world::AssetRequest {
        path: "game:/meshes/x.glb".into(),
        kind: phase3_1_world::AssetKind::StaticGltf,
    };
    type Check<'a> = Box<dyn Fn() -> Result<(), String> + 'a>;
    let checks: Vec<(&str, Check)> = vec![
        ("v02 sound", Box::new(|| phase2a::validate_sound_source(&sound))),
        (
            "v02 say-line audio",
            Box::new(|| phase2c::validate_say_line(1, "hi", Some("game:/sound/a.wav"), 1.0)),
        ),
        (
            "dialogue response audio",
            Box::new(|| phase2c::validate_optional_audio_path(Some("game:/sound/a.wav"))),
        ),
        ("v031 preload", Box::new(|| phase3_1_world::validate_asset_request(&req))),
        (
            "v031 voice lip",
            Box::new(|| phase2a::validate_asset_path("game:/sound/a.lip", &[".lip"], false, "lip")),
        ),
        ("v04 dj line", Box::new(|| phase4b::validate_dj_line("game:/sound/a.wav", None))),
        (
            "v04 destructible",
            Box::new(|| {
                phase4b::validate_destructible(&DestructibleSpec {
                    max_hp: 10.0,
                    stages: vec![FractureStage {
                        hp_threshold: 0.0,
                        replacement_asset: Some("game:/meshes/x.glb".into()),
                        sound_asset: None,
                        vfx_id: None,
                    }],
                    debris: None,
                    invalidate_navmesh: false,
                    disable_collision_on_breach: false,
                })
            }),
        ),
    ];
    for (name, check) in &checks {
        for old in [V03, V031, V04] {
            let err = phase2a::with_asset_api(old, check).expect_err(name);
            assert!(err.contains("0.4.1"), "{name}: {err}");
        }
        phase2a::with_asset_api(V041, check).unwrap_or_else(|e| panic!("{name}: {e}"));
        // Outside a host boundary nothing is gated.
        check().unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    // The scope is restored after the call (and after a nested one).
    phase2a::with_asset_api(V04, || {
        phase2a::with_asset_api(V041, || ());
        assert!(phase2a::validate_sound_source(&sound).is_err());
    });
    assert!(phase2a::validate_sound_source(&sound).is_ok());
}

#[test]
fn destructible_meshes_are_gltf_only_and_take_game_paths() {
    let spec = |replacement: &str, chunk: &str| DestructibleSpec {
        max_hp: 10.0,
        stages: vec![FractureStage {
            hp_threshold: 0.0,
            replacement_asset: Some(replacement.into()),
            sound_asset: None,
            vfx_id: None,
        }],
        debris: Some(DebrisSpec {
            chunk_count: 2,
            chunk_asset: Some(chunk.into()),
            impulse_scale: 1.0,
            lifetime_secs: 2.0,
        }),
        invalidate_navmesh: false,
        disable_collision_on_breach: false,
    };
    phase4b::validate_destructible(&spec("assets/m/a.glb", "game:/meshes/c.gltf")).unwrap();
    phase4b::validate_destructible(&spec("game:/meshes/a.glb", "assets/m/c.GLB")).unwrap();
    for (r, c) in [
        ("assets/m/a.nif", "assets/m/c.glb"),
        ("game:/meshes/a.nif", "assets/m/c.glb"),
        ("assets/m/a.glb", "game:/meshes/c.nif"),
        ("assets/m/a.glb", "assets/m/c.nif"),
        // Not under `assets/` or `game:/`: the glTF loader reads neither.
        ("m/a.glb", "assets/m/c.glb"),
        ("assets/m/a.glb", "m/c.glb"),
    ] {
        assert!(phase4b::validate_destructible(&spec(r, c)).is_err(), "{r} {c}");
    }
    let e = phase4b::validate_destructible(&spec("game:/meshes/a.nif", "assets/m/c.glb")).unwrap_err();
    assert!(e.contains("8779"), "{e}");
}

/// #8192: the `game:/` gate holds at the real host boundaries (a loaded mod's
/// calls and `Host::run_dialogue_choice`), for every API a path-taking
/// binding exists in, not only the validators called directly.
#[test]
fn game_asset_paths_are_gated_at_host_boundaries_per_manifest_api() {
    use crate::phase2a::RecordingPhase2aHost;
    use crate::phase2c::{DialogueChoiceEvent, Phase2cHost, RecordingPhase2cHost};

    assert_eq!(ApiVersion::parse("0.4.1").unwrap(), ApiVersion::V041);
    assert_eq!(ApiVersion::V041.as_str(), "0.4.1");
    assert!(ApiVersion::V04 < ApiVersion::V041);

    for api in ["0.2", "0.3", "0.3.1", "0.4", "0.4.1"] {
        let allowed = api == "0.4.1";
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("codemod.toml"),
            format!(
                "id = \"gate-{}\"\nname = \"Gate\"\nversion = \"1.0.0\"\napi = \"{api}\"\n\
                 runtime = \"luau\"\nscripts = [\"main.luau\"]\nauthors = [\"T\"]\n\
                 license = \"MIT\"\ndescription = \"d\"\n\
                 permissions = [\"audio.play\", \"dialogue.write\", \"events\"]\n\
                 function-prefix = \"Gt_\"\n",
                api.replace('.', "-")
            ),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("main.luau"),
            format!(
                "local allowed = {allowed}\n\
                 function on_init()\n\
                   local h, err = audio.play_sound_2d('game:/sound/fx/ping.wav', 0.8, 1.0)\n\
                   assert((h ~= nil) == allowed, 'play_sound_2d at {api}: ' .. tostring(err and err.message))\n\
                   if not allowed then assert(err.message:find('0.4.1', 1, true)) end\n\
                   local d, derr = dialogue_audio.say_line(0x14, 'hi', 'game:/sound/fx/a.wav', 1.0)\n\
                   assert((d ~= nil) == allowed, 'say_line at {api}')\n\
                 end\n\
                 function on_dialogue_choice(ev)\n\
                   return {{ next_node_id = 'n', text = 't', choices = {{}}, close = false,\n\
                            audio_asset = 'game:/sound/fx/a.wav', duration_secs = 1.0 }}\n\
                 end\n"
            ),
        )
        .unwrap();
        let pkg = Package::open(dir.path()).unwrap_or_else(|e| panic!("{api}: {e:#}"));
        let world = super::gameplay_tests::WorldFixture::combat();
        let mut game = world.game();
        let mut host = super::tests::host();
        host.set_phase2a_host(std::sync::Arc::new(RecordingPhase2aHost::default()))
            .unwrap();
        host.set_phase2c_host(RecordingPhase2cHost::new() as std::sync::Arc<dyn Phase2cHost>)
            .unwrap();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap_or_else(|e| panic!("{api}: {e:#}"));
        let response = host.run_dialogue_choice(
            &pkg.manifest.id,
            Some(&mut game),
            &DialogueChoiceEvent {
                npc: 0xFF00_1000,
                node_id: "root".into(),
                choice_id: "c".into(),
                check_passed: true,
            },
        );
        assert_eq!(response.is_some(), allowed, "run_dialogue_choice at {api}");
    }
}

/// Loads a Luau mod declaring `api` and `permissions`, with a recording
/// phase 4B host attached, and hands `f` the mod's gameplay-tier `Data` so a
/// test calls the generated WIT host traits (the real host boundaries) the way
/// a guest's imports reach them.
fn with_manifest_api_data<R>(api: &str, permissions: &[&str], f: impl FnOnce(&mut Data) -> R) -> R {
    use crate::phase2a::RecordingPhase2aHost;

    let dir = tempfile::tempdir().unwrap();
    let permissions = permissions
        .iter()
        .map(|p| format!("\"{p}\""))
        .collect::<Vec<_>>()
        .join(", ");
    std::fs::write(
        dir.path().join("codemod.toml"),
        format!(
            "id = \"hb-{}\"\nname = \"Boundary\"\nversion = \"1.0.0\"\napi = \"{api}\"\n\
             runtime = \"luau\"\nscripts = [\"main.luau\"]\nauthors = [\"T\"]\n\
             license = \"MIT\"\ndescription = \"d\"\npermissions = [{permissions}]\n\
             function-prefix = \"Hb_\"\n",
            api.replace('.', "-")
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("main.luau"), "function on_init() end\n").unwrap();
    let pkg = Package::open(dir.path()).unwrap_or_else(|e| panic!("{api}: {e:#}"));
    let world = super::gameplay_tests::WorldFixture::combat();
    let mut game = world.game();
    let mut host = super::tests::host();
    host.set_phase2a_host(std::sync::Arc::new(RecordingPhase2aHost::default()))
        .unwrap();
    host.set_phase4b_host(std::sync::Arc::new(crate::phase4b::RecordingPhase4bHost::default()))
        .unwrap();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap_or_else(|e| panic!("{api}: {e:#}"));
    let data = host.mods[0].gameplay.as_mut().unwrap().store.data_mut();
    assert_eq!(data.api.as_str(), api);
    f(data)
}

/// `Err` from a `game:/` host call: the 0.4.1 gate refused it, the answer
/// names the API a mod must declare.
fn assert_game_gated<T: std::fmt::Debug>(r: Result<T, types::Error>, what: &str, api: &str) {
    let err = r.expect_err(&format!("{what} accepted game:/ at api {api}"));
    assert!(
        err.message.contains("0.4.1") && err.message.contains("game:/"),
        "{what} at {api}: {}",
        err.message
    );
}

/// A call that got past the gate: success, or a failure that is not the gate's.
fn assert_game_passes_gate<T: std::fmt::Debug>(r: Result<T, types::Error>, what: &str) {
    if let Err(err) = r {
        assert!(
            !err.message.contains("game:/ paths"),
            "{what} refused at 0.4.1: {}",
            err.message
        );
    }
}

/// #8192, brief item 6: `v03` (`world_builder::Host`) refuses `game:/` below
/// `api = "0.4.1"` and takes it at 0.4.1; an `assets/` path stays valid at 0.3.
#[test]
fn game_asset_paths_are_gated_at_the_v03_world_builder_boundary() {
    use super::v02::hud_overlay::Rgba;
    use super::v03::world_builder::{self, InteriorCellSpec, SpawnPoint};

    let spec = |ambient: &str, key: &str| InteriorCellSpec {
        cell_key: key.into(),
        name: "Cell".into(),
        bounds_min: types::Vec3 { x: -10.0, y: -10.0, z: -1.0 },
        bounds_max: types::Vec3 { x: 10.0, y: 10.0, z: 10.0 },
        ambient_color: Rgba { r: 0.2, g: 0.2, b: 0.2, a: 1.0 },
        ambient_intensity: 0.5,
        fog_color: Rgba { r: 0.1, g: 0.1, b: 0.1, a: 1.0 },
        fog_near: 10.0,
        fog_far: 100.0,
        ambient_audio: Some(ambient.into()),
        default_spawn: SpawnPoint {
            pos: types::Vec3 { x: 0.0, y: 0.0, z: 1.0 },
            yaw: 0.0,
        },
        shell_asset: None,
        allow_fast_travel: false,
    };
    for api in ["0.3", "0.3.1", "0.4", "0.4.1"] {
        with_manifest_api_data(api, &["world.build"], |data| {
            world_builder::Host::define_interior_cell(data, spec("assets/amb/room.wav", "pkg"))
                .unwrap_or_else(|e| panic!("assets/ path refused at {api}: {}", e.message));
            let game = world_builder::Host::define_interior_cell(
                data,
                spec("game:/sound/fx/room.wav", "game"),
            );
            if api == "0.4.1" {
                game.unwrap_or_else(|e| panic!("game:/ refused at 0.4.1: {}", e.message));
            } else {
                assert_game_gated(game, "define_interior_cell", api);
            }
        });
    }
}

/// #8192, brief item 6: `v031` (`assets::Host`, `anim_ik_ext::Host`).
#[test]
fn game_asset_paths_are_gated_at_the_v031_assets_and_voice_boundaries() {
    use super::v03::anim_ik::{AnimIkHandleKind, OwnedHandle};
    use super::v031::anim_ik_ext::{self, Voice};
    use super::v031::assets::{self, AssetKind, AssetRequest};
    use crate::owned_handles::OwnedResource;

    for api in ["0.3.1", "0.4", "0.4.1"] {
        with_manifest_api_data(api, &["assets.preload", "anim.rig", "audio.play"], |data| {
            let preload = |data: &mut Data, path: &str| {
                assets::Host::preload(
                    data,
                    AssetRequest { path: path.into(), kind: AssetKind::StaticGltf },
                )
            };
            // Past the gate the missing asset host is the only refusal left.
            let pkg = preload(data, "assets/m/a.glb").expect_err("no asset host attached");
            assert!(pkg.message.contains("unavailable"), "{api}: {}", pkg.message);
            let game = preload(data, "game:/meshes/m/a.glb");
            if api == "0.4.1" {
                let err = game.expect_err("no asset host attached");
                assert!(err.message.contains("unavailable"), "{api}: {}", err.message);
            } else {
                assert_game_gated(game, "assets.preload", api);
            }

            let owner = data.scope.owner.clone();
            let token = data
                .scope
                .state()
                .insert_handle(
                    &owner,
                    OwnedResource::new(HandleKind::SkinnedRig, 0),
                    std::collections::BTreeSet::new(),
                )
                .unwrap();
            let voice = |audio: &str, lip: Option<&str>| {
                (
                    OwnedHandle { token: token.get(), kind: AnimIkHandleKind::SkinnedRig },
                    Voice {
                        audio: audio.into(),
                        lip: lip.map(Into::into),
                        jaw: None,
                        channels: vec![],
                        fade_ms: 0,
                    },
                )
            };
            for (audio, lip) in [
                ("game:/sound/fx/a.wav", None),
                ("assets/a.wav", Some("game:/sound/fx/a.lip")),
            ] {
                let (rig, spec) = voice(audio, lip);
                let r = anim_ik_ext::Host::play_voice_with_lip(data, rig, spec);
                if api == "0.4.1" {
                    assert_game_passes_gate(r, "play_voice_with_lip");
                } else {
                    assert_game_gated(r, "play_voice_with_lip", api);
                }
            }
        });
    }
}

/// #8192, brief item 6: `v04` (`radio_audio`, `world_destruct`,
/// `camera_cinematic`) only exist from 0.4, so the gate is tested at 0.4
/// (refused) and 0.4.1 (taken).
#[test]
fn game_asset_paths_are_gated_at_the_v04_host_boundaries() {
    use super::v04::camera_cinematic::{self, CameraKeyframe, CutsceneSpec, SubtitleCue};
    use super::v04::radio_audio::{self, RadioStationSpec, RadioTrack};
    use super::v04::world_destruct::{self, DebrisSpec, DestructTarget, DestructibleSpec, FractureStage};

    let station = |asset: &str, key: &str| RadioStationSpec {
        key: key.into(),
        name: "Station".into(),
        transmitter: None,
        tracks: vec![RadioTrack {
            id: "t1".into(),
            asset: asset.into(),
            title: "Title".into(),
            artist: None,
            duration_secs: None,
        }],
        shuffle: false,
        loop_playlist: true,
        initial_enabled: true,
    };
    let cutscene = |voice: &str| CutsceneSpec {
        key: "scene".into(),
        duration_secs: 5.0,
        camera_track: vec![CameraKeyframe {
            time_secs: 0.0,
            position: types::Vec3 { x: 0.0, y: 0.0, z: 1.0 },
            look_at: types::Vec3 { x: 1.0, y: 0.0, z: 1.0 },
            fov_deg: 60.0,
            roll_deg: 0.0,
        }],
        actor_cues: vec![],
        subtitles: vec![SubtitleCue {
            time_secs: 0.0,
            duration_secs: 2.0,
            speaker: "A".into(),
            text: "Hi".into(),
            voice_asset: Some(voice.into()),
        }],
        letterbox: true,
        body_visibility: super::v031::input_camera_ext::BodyVisibility::Inherit,
        skippable: true,
        lock_movement: false,
        priority: 1,
    };
    let destructible = |replacement: &str| DestructibleSpec {
        max_hp: 10.0,
        stages: vec![FractureStage {
            hp_threshold: 0.0,
            replacement_asset: Some(replacement.into()),
            sound_asset: None,
            vfx_id: None,
        }],
        debris: Some(DebrisSpec {
            chunk_count: 2,
            chunk_asset: Some("assets/m/chunk.glb".into()),
            impulse_scale: 1.0,
            lifetime_secs: 2.0,
        }),
        invalidate_navmesh: false,
        disable_collision_on_breach: false,
    };
    let perms = ["audio.radio", "camera.cinematic", "world.destruct"];
    for api in ["0.4", "0.4.1"] {
        let allowed = api == "0.4.1";
        with_manifest_api_data(api, &perms, |data| {
            // radio_audio: a package-relative station gives a handle to queue on.
            let pkg_station = radio_audio::Host::register_radio_station(data, station("assets/m/t.ogg", "pkg"))
                .unwrap_or_else(|e| panic!("assets/ station refused at {api}: {}", e.message));
            let game_station = radio_audio::Host::register_radio_station(
                data,
                station("game:/sound/songs/t.ogg", "game"),
            );
            let dj = radio_audio::Host::queue_radio_dj_line(
                data,
                pkg_station,
                "game:/sound/voice/dj.wav".into(),
                None,
                false,
            );
            // world_destruct and camera_cinematic.
            let destruct = world_destruct::Host::register_destructible(
                data,
                DestructTarget::WorldRef(0x1000),
                destructible("game:/meshes/props/a.glb"),
            );
            let scene = camera_cinematic::Host::play_cutscene(data, cutscene("game:/sound/voice/a.wav"));
            if allowed {
                game_station.unwrap_or_else(|e| panic!("station: {}", e.message));
                dj.unwrap_or_else(|e| panic!("dj line: {}", e.message));
                destruct.unwrap_or_else(|e| panic!("destructible: {}", e.message));
                scene.unwrap_or_else(|e| panic!("cutscene: {}", e.message));
            } else {
                assert_game_gated(game_station, "register_radio_station", api);
                assert_game_gated(dj, "queue_radio_dj_line", api);
                assert_game_gated(destruct, "register_destructible", api);
                assert_game_gated(scene, "play_cutscene", api);
            }
        });
    }
}

#[test]
fn external_bridge_preflight_enforces_net_localhost_and_net_http() {
    let ws_wasm = wat::parse_str(
        r#"
        (component
          (import "nvforever:api/external-bridge@0.4.0" (instance
            (export "ws-connect" (func (param "url" string) (result (result u64 (error string)))))))
          (core module $guest
            (memory (export "mem") 1)
            (func (export "init") (result i32) i32.const 0)
            (func (export "shutdown")))
          (core instance $i (instantiate $guest))
          (alias core export $i "mem" (core memory $mem))
          (func (export "init") (result (result (error string)))
            (canon lift (core func $i "init") (memory $mem)))
          (func (export "on-shutdown") (canon lift (core func $i "shutdown"))))
        "#,
    )
    .unwrap();

    let telemetry_wasm = wat::parse_str(
        r#"
        (component
          (import "nvforever:api/external-bridge@0.4.0" (instance
            (export "telemetry-broadcast" (func (param "channel" string) (param "payload" (list u8)) (result (result (error string)))))))
          (core module $guest
            (memory (export "mem") 1)
            (func (export "init") (result i32) i32.const 0)
            (func (export "shutdown")))
          (core instance $i (instantiate $guest))
          (alias core export $i "mem" (core memory $mem))
          (func (export "init") (result (result (error string)))
            (canon lift (core func $i "init") (memory $mem)))
          (func (export "on-shutdown") (canon lift (core func $i "shutdown"))))
        "#,
    )
    .unwrap();

    let make_manifest = |id: &str, perms: &str| {
        Manifest::parse(&format!(
            r#"
id = "{id}"
name = "External Bridge Preflight Test"
version = "1.0.0"
api = "0.4"
component = "mod.wasm"
authors = ["NVForever"]
license = "MIT"
description = "Preflight test"
function-prefix = "ebt"
permissions = [{perms}]
"#
        ))
        .unwrap()
    };

    // Importing external-bridge with NEITHER token fails load at preflight (§6).
    let mut h = super::tests::host();
    let err = h
        .load(&make_manifest("eb-none", ""), &ws_wasm)
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("interface external-bridge requires permission net.localhost or net.http"),
        "got: {err}"
    );
    assert!(!h.gameplay_active("eb-none"));

    // Importing external-bridge HTTP/WS with ONLY net.localhost loads cleanly.
    let mut h = super::tests::host();
    h.load(&make_manifest("eb-local", r#""net.localhost""#), &ws_wasm)
        .unwrap();
    assert!(h.gameplay_active("eb-local"));

    // Importing external-bridge HTTP/WS with ONLY net.http loads cleanly.
    let mut h = super::tests::host();
    h.load(&make_manifest("eb-http", r#""net.http""#), &ws_wasm)
        .unwrap();
    assert!(h.gameplay_active("eb-http"));

    // Importing UDP telemetry-broadcast requires strictly net.localhost (net.http alone fails load).
    let mut h = super::tests::host();
    let err = h
        .load(&make_manifest("eb-tel-http", r#""net.http""#), &telemetry_wasm)
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("interface external-bridge requires permission net.localhost"),
        "got: {err}"
    );
    let mut h = super::tests::host();
    h.load(&make_manifest("eb-tel-local", r#""net.localhost""#), &telemetry_wasm)
        .unwrap();
    assert!(h.gameplay_active("eb-tel-local"));
}
