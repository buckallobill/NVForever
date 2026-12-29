use super::*;

#[test]
fn exhausted_callable_regions_return_no_handle_before_adding_units_or_lambdas() {
    let (forms, refs, data) = fixture();
    let mut g = Game::new(
        &data,
        World::new(&forms, &refs, Default::default()),
        GameConfig {
            strict: true,
            ..Default::default()
        },
    );
    g.next_compiled = TEMP_REF_BASE;
    assert!(g
        .compile_source("exhausted", "Begin Function {}\nEnd\n".into())
        .is_none());
    assert!(g.compiled_files.is_empty() && g.compiled_slots.is_empty());
    assert_eq!(g.next_compiled, TEMP_REF_BASE);
    assert!(g.events.iter().any(|e| matches!(&e.kind, EventKind::Skipped { what, .. } if what == "exhausted: no compiled-script ID left")), "{:?}", g.events);
    g.next_lambda = FormId::FIRST_DYNAMIC.0;
    let result = g.run_query(
        "Begin Function {}\nSetFunctionValue (Begin Function {}\nEnd)\nEnd\n",
        Default::default(),
    );
    assert_eq!(result, Err("runtime lambda handles exhausted".into()));
    assert!(g.lambdas.is_empty() && g.lambda_slots.is_empty());
    assert!(g.lambda_ids.is_empty());
    assert_eq!(g.next_lambda, FormId::FIRST_DYNAMIC.0);
    assert!(g.compiled_files.is_empty() && g.compiled_slots.is_empty());
    g.other.jip13.made_packages = FormId::FIRST_DYNAMIC.0 - LAMBDA_BASE;
    let result = crate::nvse_jip13::call(
        &mut g,
        &Default::default(),
        "traveltoref",
        Some(FormId::PLAYER_REF),
        &[fnv_script::vm::XVal::Ref(1)],
    );
    assert_eq!(
        result,
        Some(Err("runtime travel package handles exhausted".into()))
    );
    assert!(g.package_overrides.is_empty());
    assert!(
        !g.extra.contains_key(&FormId::PLAYER_REF),
        "capacity failure precedes actor/package mutation"
    );
    assert_eq!(
        g.other.jip13.made_packages,
        FormId::FIRST_DYNAMIC.0 - LAMBDA_BASE
    );
}

#[test]
fn non_strict_lambda_exhaustion_keeps_the_existing_recoverable_error_policy() {
    let (forms, refs, data) = fixture();
    let mut g = Game::new(
        &data,
        World::new(&forms, &refs, Default::default()),
        Default::default(),
    );
    assert!(!g.cfg.strict, "characterize the accepted default mode");
    g.next_lambda = FormId::FIRST_DYNAMIC.0;
    let result = g.run_query(
        "Begin Function {}\nSetFunctionValue (Begin Function {}\nEnd)\nEnd\n",
        Default::default(),
    );
    assert_eq!(result, Ok(fnv_script::vm::XVal::Num(0.0)));
    assert_eq!(g.events.iter().filter(|e| matches!(&e.kind, EventKind::Skipped { what, .. } if what == "runtime lambda handles exhausted")).count(), 1, "{:?}", g.events);
    assert!(g.lambdas.is_empty() && g.lambda_slots.is_empty() && g.lambda_ids.is_empty());
    assert_eq!(g.next_lambda, FormId::FIRST_DYNAMIC.0);
    assert!(g.compiled_files.is_empty() && g.compiled_slots.is_empty());
    assert!(g.udf.is_empty() && g.ext.is_empty());
}

#[test]
fn last_free_handles_keep_cached_lambda_identity_and_refuse_only_new_allocations() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(
        &data,
        World::new(&forms, &refs, Default::default()),
        GameConfig {
            strict: true,
            ..Default::default()
        },
    );
    let maker =
        "Begin Function {}\nSetFunctionValue (Begin Function {}\nSetFunctionValue 7\nEnd)\nEnd\n";
    g.next_compiled = TEMP_REF_BASE - 1;
    let compiled = g
        .compile_source("last free unit", maker.into())
        .expect("last compiled slot must remain usable");
    assert_eq!(compiled, TEMP_REF_BASE - 1);
    assert_eq!(g.next_compiled, TEMP_REF_BASE);
    assert!(g.compile_source("past last unit", maker.into()).is_none());
    assert_eq!((g.compiled_files.len(), g.compiled_slots.len()), (1, 1));
    assert_eq!(g.next_compiled, TEMP_REF_BASE);
    g.next_lambda = FormId::FIRST_DYNAMIC.0 - 1;
    let first = g
        .run_function(&XVal::Ref(compiled), None, vec![], None, Default::default())
        .unwrap();
    assert_eq!(first, XVal::Ref(FormId::FIRST_DYNAMIC.0 - 1));
    assert_eq!(g.next_lambda, FormId::FIRST_DYNAMIC.0);
    let cached = g
        .run_function(&XVal::Ref(compiled), None, vec![], None, Default::default())
        .unwrap();
    assert_eq!(
        cached, first,
        "the same maker/instance reuses its existing identity at capacity"
    );
    assert_eq!(
        g.run_function(&cached, None, vec![], None, Default::default())
            .unwrap(),
        XVal::Num(7.0)
    );
    assert_eq!(
        (g.lambdas.len(), g.lambda_slots.len(), g.lambda_ids.len()),
        (1, 1, 1)
    );
    let distinct = g.run_query(maker, Default::default());
    assert_eq!(
        distinct,
        Err("runtime lambda handles exhausted".into()),
        "a different query unit cannot borrow the cached maker's identity"
    );
    assert_eq!(
        (g.lambdas.len(), g.lambda_slots.len(), g.lambda_ids.len()),
        (1, 1, 1)
    );
    assert_eq!(g.next_lambda, FormId::FIRST_DYNAMIC.0);
    assert_eq!((g.compiled_files.len(), g.compiled_slots.len()), (1, 1));

    let mut g = Game::new(
        &data,
        World::new(&forms, &refs, Default::default()),
        Default::default(),
    );
    g.other.jip13.made_packages = FormId::FIRST_DYNAMIC.0 - LAMBDA_BASE - 1;
    let travel = |g: &mut Game<'_>| {
        crate::nvse_jip13::call(
            g,
            &Default::default(),
            "traveltoref",
            Some(FormId::PLAYER_REF),
            &[XVal::Ref(1)],
        )
    };
    assert_eq!(travel(&mut g), Some(Ok(XVal::Num(0.0))));
    let last = FormId(FormId::FIRST_DYNAMIC.0 - 1);
    assert_eq!(g.extra[&FormId::PLAYER_REF].script_package, Some(last));
    assert_eq!(g.package_overrides.len(), 1);
    assert!(g.package_overrides.contains_key(&last));
    let full = g.other.jip13.made_packages;
    assert_eq!(full, FormId::FIRST_DYNAMIC.0 - LAMBDA_BASE);
    // The same journey asked again keeps the package made for it (#3150), so it needs
    // no handle; a different one does, and none is left.
    assert_eq!(travel(&mut g), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.package_overrides.len(), 1);
    assert_eq!(g.other.jip13.made_packages, full);
    assert_eq!(
        crate::nvse_jip13::call(
            &mut g,
            &Default::default(),
            "traveltoref",
            Some(FormId::PLAYER_REF),
            &[XVal::Ref(1), XVal::Num(1.0)],
        ),
        Some(Err("runtime travel package handles exhausted".into()))
    );
    assert_eq!(g.other.jip13.made_packages, full);
    assert_eq!(g.extra[&FormId::PLAYER_REF].script_package, Some(last));
    assert_eq!(g.extra.len(), 1);
    assert_eq!(g.package_overrides.len(), 1);
}

/// SetPackageLocationRadius and the other package setters keep one changed copy of a
/// package: a call that changes nothing makes no new one (#3150; each copy lives for the
/// session).
#[test]
fn package_setters_called_again_with_the_same_values_make_no_new_copy() {
    use crate::package::{Location, LocationKind, PackageDef, Target, TargetKind};
    use fnv_script::vm::XVal;
    let (forms, refs, mut data) = fixture();
    let p = FormId(0x840);
    data.package_defs.insert(p, PackageDef { target: Some(Target { kind: TargetKind::LinkedReference, count_distance: 3 }), ..Default::default() });
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let other = |g: &mut Game<'_>, name: &str, args: &[XVal]| crate::nvse_other::call(g, &Default::default(), name, None, args);
    let rest = |g: &mut Game<'_>, name: &str, args: &[XVal]| crate::nvse_rest::call(g, &Default::default(), name, None, args);
    // A value the record already has: no copy at all.
    assert!(rest(&mut g, "setpackagetargetdistance", &[XVal::Ref(p.0), XVal::Num(3.0)]).is_some());
    assert!(g.package_overrides.is_empty());
    assert!(other(&mut g, "setpackagelocationradius", &[XVal::Ref(p.0), XVal::Num(512.0)]).is_some());
    let first: *const PackageDef = g.package_def(&p).unwrap();
    for _ in 0..1000 {
        other(&mut g, "setpackagelocationradius", &[XVal::Ref(p.0), XVal::Num(512.0)]);
        rest(&mut g, "setpackagetargetdistance", &[XVal::Ref(p.0), XVal::Num(3.0)]);
    }
    assert_eq!(g.package_overrides.len(), 1);
    assert!(std::ptr::eq(g.package_def(&p).unwrap(), first), "the same copy is still the package's definition");
    // A real change still takes: the copy is replaced.
    other(&mut g, "setpackagelocationreference", &[XVal::Ref(p.0), XVal::Ref(0x14)]);
    let def = g.package_def(&p).unwrap();
    assert_eq!(def.location, Some(Location { kind: LocationKind::NearReference(Some(FormId(0x14))), radius: 512 }));
    assert_eq!(def.target.map(|t| t.count_distance), Some(3));
    assert_eq!(g.package_overrides.len(), 1);
}

/// SetPackageFlag writes through `Game::change_package` (so every `Game::package_def`
/// consumer sees it and repeated no-ops keep one allocation per #3150), and authored
/// package overrides survive same-run save loads via `Game::Session` while resetting on a
/// fresh-run restore (and synthetic TravelToRef packages are never carried across loads).
#[test]
fn set_package_flag_uses_package_overrides_and_survives_same_run_session_only() {
    use crate::package::{flags, PackageDef, Target, TargetKind};
    use fnv_script::vm::XVal;
    let (forms, refs, mut data) = fixture();
    let p = FormId(0x840);
    data.package_defs.insert(p, PackageDef { target: Some(Target { kind: TargetKind::LinkedReference, count_distance: 3 }), ..Default::default() });
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let gaps = |g: &mut Game<'_>, name: &str, args: &[XVal]| crate::nvse_gaps::call(g, &Default::default(), name, None, args);
    let other = |g: &mut Game<'_>, name: &str, args: &[XVal]| crate::nvse_other::call(g, &Default::default(), name, None, args);

    // No-op SetPackageFlag (clearing an already-clear bit) creates no override copy.
    assert_eq!(gaps(&mut g, "getpackageflag", &[XVal::Ref(p.0), XVal::Num(13.0)]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(gaps(&mut g, "setpackageflag", &[XVal::Ref(p.0), XVal::Num(13.0), XVal::Num(0.0)]), Some(Ok(XVal::Num(0.0))));
    assert!(g.package_overrides.is_empty());

    // Setting ALWAYS_RUN (bit 13) + location radius updates Game::package_def; repeated calls do not reallocate.
    assert_eq!(gaps(&mut g, "setpackageflag", &[XVal::Ref(p.0), XVal::Num(13.0), XVal::Num(1.0)]), Some(Ok(XVal::Num(0.0))));
    assert!(other(&mut g, "setpackagelocationradius", &[XVal::Ref(p.0), XVal::Num(512.0)]).is_some());
    assert_eq!(gaps(&mut g, "getpackageflag", &[XVal::Ref(p.0), XVal::Num(13.0)]), Some(Ok(XVal::Num(1.0))));
    assert!(g.package_def(&p).unwrap().has(flags::ALWAYS_RUN));
    let ptr: *const PackageDef = g.package_def(&p).unwrap();
    for _ in 0..1000 {
        gaps(&mut g, "setpackageflag", &[XVal::Ref(p.0), XVal::Num(13.0), XVal::Num(1.0)]);
    }
    assert!(std::ptr::eq(g.package_def(&p).unwrap(), ptr));

    // A synthetic TravelToRef package is readable via GetPackageFlag, but must not be carried in Game::Session.
    assert_eq!(
        crate::nvse_jip13::call(&mut g, &Default::default(), "traveltoref", Some(FormId::PLAYER_REF), &[XVal::Ref(1), XVal::Num(1.0)]),
        Some(Ok(XVal::Num(0.0)))
    );
    let made = g.extra[&FormId::PLAYER_REF].script_package.unwrap();
    assert_eq!(gaps(&mut g, "getpackageflag", &[XVal::Ref(made.0), XVal::Num(13.0)]), Some(Ok(XVal::Num(1.0))));

    // Fresh-run restore without put_session resets authored overrides and drops synthetic packages.
    let snap = g.snapshot();
    let mut fresh = Game::restore(&data, World::restore(&forms, &refs, &snap.sim).unwrap(), Default::default(), &snap).unwrap();
    assert_eq!(gaps(&mut fresh, "getpackageflag", &[XVal::Ref(p.0), XVal::Num(13.0)]), Some(Ok(XVal::Num(0.0))));
    assert!(!fresh.package_def(&p).unwrap().has(flags::ALWAYS_RUN));
    assert_eq!(fresh.package_def(&p).unwrap().location, None);
    assert!(fresh.package_def(&made).is_none());

    // Same-run save load transfers authored overrides through Game::Session, excluding synthetic packages.
    let session = g.take_session();
    let mut same_run = Game::restore(&data, World::restore(&forms, &refs, &snap.sim).unwrap(), Default::default(), &snap).unwrap();
    same_run.put_session(session);
    assert_eq!(gaps(&mut same_run, "getpackageflag", &[XVal::Ref(p.0), XVal::Num(13.0)]), Some(Ok(XVal::Num(1.0))));
    assert!(same_run.package_def(&p).unwrap().has(flags::ALWAYS_RUN));
    assert_eq!(same_run.package_def(&p).unwrap().location.map(|l| l.radius), Some(512));
    assert!(same_run.package_def(&made).is_none());
}

#[test]
fn temp_ref_is_bounded_strictly_below_bullet_snap_sound_base() {
    const {
        assert!(COMPILED_BASE < TEMP_REF_BASE);
        assert!(TEMP_REF_BASE < BULLET_SNAP_SOUND_BASE);
        assert!(BULLET_SNAP_SOUND_BASE < CAMERA_OVERLAY_BASE);
        assert!(CAMERA_OVERLAY_BASE < LAMBDA_BASE);
        assert!(BULLET_SNAP_SOUND_BASE == 0xFE7E_0000);
        assert!(CAMERA_OVERLAY_BASE == 0xFE7F_0000);
    }

    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    // Seed the last occupied slot directly to exercise the boundary.
    g.temp_refs.push((FormId(BULLET_SNAP_SOUND_BASE - 2), (FormId(0), FormId(0))));
    let container = FormId(0x14);
    let item = FormId(0x0001_0001);
    let last_valid = g.temp_ref(container, item);
    assert_eq!(last_valid, FormId(BULLET_SNAP_SOUND_BASE - 1));
    assert_eq!(g.temp_item(last_valid), Some((container, item)));
    // Re-querying an already allocated pair at capacity reuses its existing slot.
    assert_eq!(g.temp_ref(container, item), last_valid);
    // BulletSnap's 0xFE7E_0000..0xFE7F_0000 window and CAMERA_OVERLAY_BASE are never read as temp_item.
    for reserved in [
        FormId(BULLET_SNAP_SOUND_BASE),
        FormId(BULLET_SNAP_SOUND_BASE + 9),
        FormId(CAMERA_OVERLAY_BASE - 1),
        FormId(CAMERA_OVERLAY_BASE),
        FormId(CAMERA_OVERLAY_BASE + 1),
    ] {
        assert_eq!(g.temp_item(reserved), None, "reserved id {reserved:?} must not map to temp_item");
    }
}

#[test]
#[should_panic(expected = "temporary inventory references exhausted")]
fn temp_ref_refuses_allocation_into_bullet_snap_sound_range() {
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    g.temp_refs.push((FormId(BULLET_SNAP_SOUND_BASE - 1), (FormId(0), FormId(0))));
    let _ = g.temp_ref(FormId(0x14), FormId(0x0001_0002));
}

fn fixture() -> (fnv_sim::FormStore, fnv_sim::RefTable, GameData) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let path = root.join("script/functions.json");
    let table = fnv_script::FunctionTable::load(&path).unwrap();
    let json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let lo = fnv_esm::LoadOrder::new(&[]).unwrap();
    let schema = fnv_esm::Schema::load_dir(root.join("fnv")).unwrap();
    let forms = fnv_sim::FormStore::default();
    let refs = fnv_sim::RefTable::default();
    let data = GameData::build(&lo, &schema, table, &json, &refs);
    (forms, refs, data)
}

#[test]
fn collision_ready_validates_the_footprint_and_fails_closed_without_physics() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    let mut call = |args: &[XVal]| g.invoke_gameplay_extender("GetCollisionReady", &ctx, args);
    assert_eq!(call(&[-50.0, 4.0, 4096.0].map(XVal::Num)), Some(Ok(XVal::Num(0.0))));
    struct Live;
    impl crate::phys_ask::PhysAsk for Live {
        fn view(&self, _: fnv_sim::FormId) -> Option<crate::ext_state::nvse_jip13::PhysView> {
            None
        }
        fn collision_ready(&self, xy: [f32; 2], margin: f32) -> bool {
            xy == [-50., 4.] && margin == 4096.
        }
    }
    let result = crate::phys_ask::with_phys(&Live, || call(&[-50., 4., 4096.].map(XVal::Num)));
    assert_eq!(result, Some(Ok(XVal::Num(1.0))));
    assert!(matches!(call(&[]), Some(Err(_))));
    for bad in [[f64::NAN, 0., 0.], [0., f64::MAX, 0.], [0., 0., -1.], [0., 0., 4097.]] {
        assert!(matches!(call(&bad.map(XVal::Num)), Some(Err(_))));
    }
}

/// A code mod's `camera.set_pov` goes through `script.call`: ToggleFirstPerson files the same
/// view request the NVSE function does, and a bad argument is an error that files nothing.
#[test]
fn code_mod_view_calls_file_the_scripted_view_request() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    assert_eq!(g.invoke_gameplay_extender("ToggleFirstPerson", &ctx, &[XVal::Num(0.0)]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.view_request, Some(false));
    assert_eq!(g.invoke_gameplay_extender("ToggleFirstPerson", &ctx, &[XVal::Num(1.0)]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.view_request, Some(true));
    g.gaps.view_request = None;
    assert!(matches!(g.invoke_gameplay_extender("ToggleFirstPerson", &ctx, &[XVal::Str("first".into())]), Some(Err(_))));
    assert_eq!(g.gaps.view_request, None, "a bad argument changes nothing");
}

/// `SetCameraEase` files the view change's move for the engine, with or without the aim.
#[test]
fn a_code_mod_camera_ease_files_the_move() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    assert_eq!(g.invoke_gameplay_extender("SetCameraEase", &ctx, &[XVal::Num(0.7)]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.ease_request, Some((0.7, false)));
    assert_eq!(g.invoke_gameplay_extender("SetCameraEase", &ctx, &[XVal::Num(0.5), XVal::Num(1.0)]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.ease_request, Some((0.5, true)));
    g.gaps.ease_request = None;
    assert!(matches!(g.invoke_gameplay_extender("SetCameraEase", &ctx, &[XVal::Num(0.0)]), Some(Err(_))));
    assert_eq!(g.gaps.ease_request, None, "a bad argument changes nothing");
    assert_eq!(g.invoke_gameplay_extender("SetViewKeyEase", &ctx, &[XVal::Num(0.35)]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.view_key_ease_request, Some(0.35));
    assert_eq!(g.invoke_gameplay_extender("SetViewKeyEase", &ctx, &[XVal::Num(0.0)]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.view_key_ease_request, Some(0.0));
    assert!(!g.gaps.knockdown_view, "the engine's own camera until asked");
    assert_eq!(g.invoke_gameplay_extender("SetKnockdownView", &ctx, &[XVal::Num(1.0)]), Some(Ok(XVal::Num(0.0))));
    assert!(g.gaps.knockdown_view);
    assert!(matches!(g.invoke_gameplay_extender("SetKnockdownView", &ctx, &[]), Some(Err(_))));
    assert!(g.gaps.knockdown_view, "a bad argument changes nothing");
    assert_eq!(g.invoke_gameplay_extender("SetKnockdownView", &ctx, &[XVal::Num(0.0)]), Some(Ok(XVal::Num(0.0))));
    assert!(!g.gaps.knockdown_view);
    let lean = [XVal::Num(100.0), XVal::Num(122.0), XVal::Num(145.0), XVal::Num(1600.0)];
    assert_eq!(g.invoke_gameplay_extender("SetRideLean", &ctx, &lean), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.ride_lean_request, Some([100.0, 122.0, 145.0, 1600.0]));
    assert!(matches!(g.invoke_gameplay_extender("SetRideLean", &ctx, &[XVal::Num(-1.0)]), Some(Err(_))));
    assert_eq!(g.invoke_gameplay_extender("SetRideAirborne", &ctx, &[XVal::Num(1.0)]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.ride_airborne_request, Some(true));
    assert!(matches!(g.invoke_gameplay_extender("SetRideAirborne", &ctx, &[]), Some(Err(_))));
    assert_eq!(g.invoke_gameplay_extender("SetRideWaitText", &ctx, &[XVal::Str("You cannot wait while riding.".into())]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.ride_wait_text_request.as_deref(), Some("You cannot wait while riding."));
    assert!(matches!(g.invoke_gameplay_extender("SetRideWaitText", &ctx, &[XVal::Num(1.0)]), Some(Err(_))));
    assert_eq!(g.invoke_gameplay_extender("SetRideRebound", &ctx, &[XVal::Num(0.6)]), Some(Ok(XVal::Num(0.0))));
    let handling = [0.42, 0.8, 1070.0, 80.0, 55.0, 0.7, 60.0].map(XVal::Num);
    assert_eq!(g.invoke_gameplay_extender("SetRideHandling", &ctx, &handling), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.ride_handling_request, Some([0.42, 0.8, 1070.0, 80.0, 55.0, 0.7, 60.0, 0.0, 0.0, 0.0, 0.0, 0.0]));
    assert!(matches!(g.invoke_gameplay_extender("SetRideHandling", &ctx, &[XVal::Num(9.0)]), Some(Err(_))));
    // The air share goes to 1.5; what is refused changes nothing.
    let air = |share: f64| [0.42, 0.8, 1070.0, 80.0, 55.0, share, 60.0].map(XVal::Num);
    assert_eq!(g.invoke_gameplay_extender("SetRideHandling", &ctx, &air(1.5)), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.ride_handling_request.map(|asked| asked[5]), Some(1.5));
    for bad in [1.51, -0.1] {
        assert!(matches!(g.invoke_gameplay_extender("SetRideHandling", &ctx, &air(bad)), Some(Err(_))), "{bad}");
        assert_eq!(g.gaps.ride_handling_request.map(|asked| asked[5]), Some(1.5));
    }
    assert_eq!(g.gaps.ride_rebound_request, Some(0.6));
    let wobble = [XVal::Num(650.0), XVal::Num(1600.0)];
    assert_eq!(g.invoke_gameplay_extender("GetRideLandingSpeed", &ctx, &[]), Some(Ok(XVal::Num(0.0))));
    g.gaps.ride_landing_speed = 2655.0;
    assert_eq!(g.invoke_gameplay_extender("GetRideLandingSpeed", &ctx, &[]), Some(Ok(XVal::Num(2655.0))));
    assert!(matches!(g.invoke_gameplay_extender("GetRideLandingSpeed", &ctx, &[XVal::Num(1.0)]), Some(Err(_))));
    assert_eq!(g.invoke_gameplay_extender("SetRideWobble", &ctx, &wobble), Some(Ok(XVal::Num(0.0))));
    assert!(matches!(g.invoke_gameplay_extender("SetRideWobble", &ctx, &[XVal::Num(-1.0)]), Some(Err(_))));
    for bad in [
        vec![], vec![650.0], vec![650.0, 650.0], vec![650.0, 400.0],
        vec![650.0, 650.000001], vec![1.0, 10001.0], vec![1.0, f64::NAN],
        vec![f64::INFINITY, 1000.0], vec![1.0, 2.0, 3.0],
    ] {
        let args: Vec<_> = bad.into_iter().map(XVal::Num).collect();
        assert!(matches!(g.invoke_gameplay_extender("SetRideWobble", &ctx, &args), Some(Err(_))));
    }
    assert_eq!(g.gaps.ride_wobble_request, Some([650.0, 1600.0]));
    for pair in [[9999.5, 10000.0], [0.0, 0.0]] {
        let args = pair.map(XVal::Num);
        assert_eq!(g.invoke_gameplay_extender("SetRideWobble", &ctx, &args), Some(Ok(XVal::Num(0.0))));
        assert_eq!(g.gaps.ride_wobble_request, Some(pair.map(|v| v as f32)));
    }
    assert_eq!(g.invoke_gameplay_extender("SetRideWobble", &ctx, &[XVal::Num(0.0)]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.ride_wobble_request, Some([0.0; 2]));
    assert!(g.gaps.ride_wobble_clear, "asked for once and kept until the engine takes it");
    // The mod that set it last takes it along, another one does not.
    assert_eq!(g.invoke_gameplay_extender("SetRideWobble", &ctx, &wobble), Some(Ok(XVal::Num(0.0))));
    (g.gaps.ride_wobble_owner, g.gaps.ride_wobble_clear) = (Some(3), false);
    g.code_mod_purge_boxes(4);
    assert_eq!((g.gaps.ride_wobble_request, g.gaps.ride_wobble_clear), (Some([650.0, 1600.0]), false));
    g.code_mod_purge_boxes(3);
    assert_eq!((g.gaps.ride_wobble_request, g.gaps.ride_wobble_owner), (None, None));
    assert!(g.gaps.ride_wobble_clear);
    assert_eq!(g.invoke_gameplay_extender("SetRideRider", &ctx, &[XVal::Num(10.0), XVal::Num(4.0), XVal::Num(0.8)]), Some(Ok(XVal::from_value(Value::ZERO))));
    assert_eq!(g.gaps.ride_rider_request, Some([10.0, 4.0, 0.8]));
    assert_eq!(g.invoke_gameplay_extender("SetRideRider", &ctx, &[XVal::Num(-4.0)]), Some(Ok(XVal::from_value(Value::ZERO))));
    assert_eq!(g.gaps.ride_rider_request, Some([-4.0, 0.0, 1.0]));
    assert!(matches!(g.invoke_gameplay_extender("SetRideRider", &ctx, &[XVal::Num(4.0), XVal::Num(-1.0)]), Some(Err(_))));
}

#[test]
fn collision_hint_rejects_remote_points_and_invalid_numbers() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    let mut call = |args: &[XVal]| g.invoke_gameplay_extender("RequestCollisionAhead", &ctx, args);
    assert_eq!(call(&[-8192., 0.].map(XVal::Num)), Some(Ok(XVal::Num(0.0))));
    struct Live;
    impl crate::phys_ask::PhysAsk for Live {
        fn view(&self, _: fnv_sim::FormId) -> Option<crate::ext_state::nvse_jip13::PhysView> {
            None
        }
        fn request_collision_ahead(&self, offset: [f32; 2]) -> bool {
            offset == [-8192., 0.]
        }
    }
    let result = crate::phys_ask::with_phys(&Live, || call(&[-8192., 0.].map(XVal::Num)));
    assert_eq!(result, Some(Ok(XVal::Num(1.0))));
    assert!(matches!(call(&[XVal::Num(1.)]), Some(Err(_))));
    for bad in [[f64::INFINITY, 0.], [0., f64::NAN], [6000., 6000.]] {
        assert!(matches!(call(&bad.map(XVal::Num)), Some(Err(_))));
    }
}

/// A code mod's StopIdle ends the actor's idle and drops one still asked for; without an
/// actor it is an error that stops nothing.
#[test]
fn code_mod_stop_idle_ends_the_actors_idle() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let actor = FormId(0x7A01);
    let mut ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: Some(actor), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    g.idle_requests.push(crate::idles::IdleRequest { actor, idle: FormId(0x7A00), source: crate::idles::IdleSource::Script, pov: None });
    assert_eq!(g.invoke_gameplay_extender("StopIdle", &ctx, &[]), Some(Ok(XVal::Num(0.0))));
    assert_eq!(g.gaps.idle_stops, [actor]);
    assert!(g.idle_requests.is_empty());
    ctx.on = None;
    assert!(matches!(g.invoke_gameplay_extender("StopIdle", &ctx, &[]), Some(Err(_))));
    assert_eq!(g.gaps.idle_stops, [actor]);
}

/// A code mod's IsAiming answers for this machine's own player, named or not; another actor is
/// an error, not a "no".
#[test]
fn code_mod_is_aiming_answers_for_the_player() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let mut ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: Some(FormId::PLAYER_REF), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    assert_eq!(g.invoke_gameplay_extender("IsAiming", &ctx, &[]), Some(Ok(XVal::Num(0.0))));
    g.jip2.told.aiming = true;
    assert_eq!(g.invoke_gameplay_extender("IsAiming", &ctx, &[]), Some(Ok(XVal::Num(1.0))));
    ctx.on = None;
    assert_eq!(g.invoke_gameplay_extender("IsAiming", &ctx, &[]), Some(Ok(XVal::Num(1.0))));
    ctx.on = Some(FormId(0x7A01));
    assert!(matches!(g.invoke_gameplay_extender("IsAiming", &ctx, &[]), Some(Err(_))));
}

/// A code mod's IsControlPressed reads this machine's player's controls as the engine tells
/// them, not in a menu nor where a script disabled one; and only reads.
#[test]
fn code_mod_is_control_pressed_reads_the_players_controls() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let mut ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    let (crouch, run) = (XVal::Num(8.0), XVal::Num(9.0));
    let read = |g: &mut Game, ctx: &crate::functions::Ctx, control: &XVal| {
        g.invoke_gameplay_extender("IsControlPressed", ctx, std::slice::from_ref(control)).unwrap().unwrap()
    };
    // Held on a controller: no key of the control is.
    g.input.played_controls = Some(1 << 9);
    assert_eq!((read(&mut g, &ctx, &crouch), read(&mut g, &ctx, &run)), (XVal::Num(0.0), XVal::Num(1.0)));
    ctx.on = Some(FormId::PLAYER_REF);
    assert_eq!(read(&mut g, &ctx, &run), XVal::Num(1.0));
    g.input.disabled_controls.insert(9);
    assert_eq!(read(&mut g, &ctx, &run), XVal::Num(0.0), "a script disabled it");
    g.input.disabled_controls.clear();
    g.menu = Some(crate::game::menus::INVENTORY);
    assert_eq!(read(&mut g, &ctx, &run), XVal::Num(0.0), "in a menu");
    g.menu = None;
    for bad in [&[] as &[XVal], &[XVal::Num(28.0)], &[XVal::Num(-1.0)], &[XVal::Num(8.5)], &[XVal::Num(9.0), XVal::Num(2.0)]] {
        assert!(matches!(g.invoke_gameplay_extender("IsControlPressed", &ctx, bad), Some(Err(_))), "{bad:?}");
    }
    ctx.on = Some(FormId(0x7A01));
    assert!(matches!(g.invoke_gameplay_extender("IsControlPressed", &ctx, &[XVal::Num(9.0)]), Some(Err(_))));
    ctx.on = None;
    // What a control is on, by its number and by name.
    g.input.bindings = vec![(None, None), (None, None), (None, None), (None, None), (None, None), (Some(33), None)];
    assert_eq!(g.invoke_gameplay_extender("GetControl", &ctx, &[XVal::Num(5.0), XVal::Num(0.0)]), Some(Ok(XVal::Num(33.0))));
    assert_eq!(g.invoke_gameplay_extender("GetKeyName", &ctx, &[XVal::Num(33.0)]), Some(Ok(XVal::Str("F".into()))));
    assert!(matches!(g.invoke_gameplay_extender("GetControl", &ctx, &[]), Some(Err(_))));
    for writes in ["TapControl", "HoldControl", "ReleaseControl", "DisableControl", "EnableControl", "SetControl"] {
        assert_eq!(g.invoke_gameplay_extender(writes, &ctx, &[XVal::Num(9.0)]), None, "{writes}");
    }
}

/// A code mod's GetIsRagdolled sees somebody PushActorAway threw, whom GetKnockedState calls
/// standing, until they are up again; without an actor it is an error.
#[test]
fn code_mod_get_is_ragdolled_sees_a_pushed_player_until_they_are_up() {
    use crate::unconscious::{Cause, KnockOut};
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let mut ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: Some(FormId::PLAYER_REF), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    assert_eq!(g.invoke_gameplay_extender("GetIsRagdolled", &ctx, &[]), Some(Ok(XVal::Num(0.0))));
    for rising in [None, Some(3.0)] {
        let down = KnockOut { cause: Cause::Pushed, at: 0.0, facing_up: None, left_up: None, held: false, rising, pushed: true, shove: None };
        g.extra.entry(FormId::PLAYER_REF).or_default().knocked_out = Some(down);
        assert_eq!(g.invoke_gameplay_extender("GetIsRagdolled", &ctx, &[]), Some(Ok(XVal::Num(1.0))), "rising: {rising:?}");
    }
    g.extra.entry(FormId::PLAYER_REF).or_default().knocked_out = None;
    assert_eq!(g.invoke_gameplay_extender("GetIsRagdolled", &ctx, &[]), Some(Ok(XVal::Num(0.0))));
    ctx.on = None;
    assert!(matches!(g.invoke_gameplay_extender("GetIsRagdolled", &ctx, &[]), Some(Err(_))));
}

/// A code mod's HolsterWeapon asks the engine to put the player's weapon away, on the host
/// and on a co-op guest (whose DisablePlayerControls does nothing).
#[test]
fn code_mod_holster_puts_the_local_players_weapon_away() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    for guest in [false, true] {
        let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
        g.coop_guest = guest;
        let ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: Some(FormId::PLAYER_REF), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        assert_eq!(g.invoke_gameplay_extender("HolsterWeapon", &ctx, &[]), Some(Ok(XVal::Num(0.0))));
        assert_eq!(g.hud.weapon_asks, [(FormId::PLAYER_REF, false)], "guest: {guest}");
    }
}

/// A code mod's SetWeaponOut files one draw for the local player, on the host and on a
/// co-op guest, without a script's lasting hold; 0 and a later HolsterWeapon take it back.
#[test]
fn code_mod_weapon_out_asks_for_one_draw() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    for guest in [false, true] {
        let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
        g.coop_guest = guest;
        let ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: Some(FormId::PLAYER_REF), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        assert!(!g.take_draw_ask(), "nothing without a call");
        assert_eq!(g.invoke_gameplay_extender("SetWeaponOut", &ctx, &[XVal::Num(1.0)]), Some(Ok(XVal::Num(0.0))));
        assert!(g.hud.forced_out.is_empty() && g.hud.weapon_due.is_empty() && g.hud.weapon_asks.is_empty(), "guest: {guest}");
        assert!(g.take_draw_ask(), "guest: {guest}");
        assert!(!g.take_draw_ask(), "one call, one draw");
        for (name, args) in [("HolsterWeapon", vec![]), ("SetWeaponOut", vec![XVal::Num(0.0)])] {
            g.invoke_gameplay_extender("SetWeaponOut", &ctx, &[XVal::Num(1.0)]).unwrap().unwrap();
            assert_eq!(g.invoke_gameplay_extender(name, &ctx, &args), Some(Ok(XVal::Num(0.0))));
            assert!(!g.take_draw_ask(), "{name}");
            assert_eq!(std::mem::take(&mut g.hud.weapon_asks), [(FormId::PLAYER_REF, false)], "{name}");
        }
    }
}

/// It is an error for anybody but the player, and files nothing.
#[test]
fn code_mod_weapon_out_is_for_the_player_only() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    for on in [Some(FormId(0x7A01)), None] {
        let ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        for out in [1.0, 0.0] {
            assert!(matches!(g.invoke_gameplay_extender("SetWeaponOut", &ctx, &[XVal::Num(out)]), Some(Err(_))), "{on:?} {out}");
        }
    }
    assert!(!g.hud.draw_ask && g.hud.weapon_asks.is_empty() && g.hud.forced_out.is_empty());
}

/// Restrained, unconscious, dead or in a menu the player cannot draw, so a mod's ask is
/// dropped, not kept until it could be done.
#[test]
fn code_mod_weapon_out_is_dropped_where_the_player_cannot_draw() {
    use fnv_script::vm::XVal;
    let (forms, refs, data) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let ctx = crate::functions::Ctx { unit: "t".into(), opcode: 0, on: Some(FormId::PLAYER_REF), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    type Set = fn(&mut Game, bool);
    let set: [(&str, Set); 4] = [
        ("restrained", |g, on| g.extra.entry(FormId::PLAYER_REF).or_default().restrained = on),
        ("unconscious", |g, on| g.extra.entry(FormId::PLAYER_REF).or_default().unconscious = on),
        ("dead", |g, on| g.extra.entry(FormId::PLAYER_REF).or_default().dead = on),
        ("menu", |g, on| g.menu = on.then_some(1002)),
    ];
    for (what, set) in set {
        set(&mut g, true);
        g.invoke_gameplay_extender("SetWeaponOut", &ctx, &[XVal::Num(1.0)]).unwrap().unwrap();
        assert!(!g.take_draw_ask(), "{what}");
        set(&mut g, false);
        assert!(!g.take_draw_ask(), "{what}: not kept");
        g.invoke_gameplay_extender("SetWeaponOut", &ctx, &[XVal::Num(1.0)]).unwrap().unwrap();
        assert!(g.take_draw_ask(), "{what}: over");
    }
}
