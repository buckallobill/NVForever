use super::{query, with_game, XVal};
use fnv_game::functions::senses::Reticle;
use fnv_game::ray::{with_caster, CastKind, Hit};

fn assert_near(actual: XVal, expected: f64, label: &str) {
    let XVal::Num(v) = actual else {
        panic!("{label}: expected number, got {actual:?}");
    };
    assert!((v - expected).abs() < 1e-4, "{label}: got {v}, expected {expected}");
}

#[test]
fn omitted_max_range_returns_minus_one_on_miss_and_player_base_distance_on_hit() {
    with_game(|g| {
        // PlayerREF starts at (0, 0, 0); reticle eye starts at (0, 0, 118) aiming +X.
        g.senses.reticle = Some(Reticle {
            start: [0.0, 0.0, 118.0],
            dir: [1.0, 0.0, 0.0],
            hit: Some(120.0),
            limb: None,
        });
        let expected_at_origin = (120.0f64.powi(2) + 118.0f64.powi(2)).sqrt();
        for call in ["GetReticleRange", "GetReticleRange 0", "GetReticleRange 19"] {
            assert_near(query(g, &format!("SetFunctionValue ({call})")), expected_at_origin, call);
        }

        // Moving PlayerREF changes the distance origin to PlayerREF's base position.
        query(g, "PlayerREF.SetPos Z 200");
        let expected_moved = (120.0f64.powi(2) + (118.0f64 - 200.0).powi(2)).sqrt();
        assert_near(query(g, "SetFunctionValue (GetReticleRange)"), expected_moved, "moved player");

        // Open-sky miss with omitted maxRange always returns -1.
        g.senses.reticle.as_mut().unwrap().hit = None;
        for call in ["GetReticleRange", "GetReticleRange 0", "GetReticleRange 19"] {
            assert_eq!(query(g, &format!("SetFunctionValue ({call})")), XVal::Num(-1.0), "{call}");
        }
    });
}

#[test]
fn explicit_max_range_returns_endpoint_distance_on_miss_zero_and_negative() {
    with_game(|g| {
        g.senses.reticle = Some(Reticle {
            start: [0.0, 0.0, 118.0],
            dir: [1.0, 0.0, 0.0],
            hit: None,
            limb: None,
        });
        // Sky miss with explicit maxRange = 300 returns dist(player, start + dir * 300), not -1.
        let sky_300 = (300.0f64.powi(2) + 118.0f64.powi(2)).sqrt();
        for call in ["GetReticleRange 19 300", "GetReticleRange 0 300"] {
            assert_near(query(g, &format!("SetFunctionValue ({call})")), sky_300, call);
        }

        // Explicit maxRange = 0 resolves to ret.start.
        assert_near(query(g, "SetFunctionValue (GetReticleRange 19 0)"), 118.0, "maxRange 0");

        // Explicit negative maxRange casts backward along -dir.
        g.senses.reticle = Some(Reticle {
            start: [0.0, 0.0, 118.0],
            dir: [0.0, 0.0, 1.0],
            hit: None,
            limb: None,
        });
        assert_near(query(g, "SetFunctionValue (GetReticleRange 19 -1)"), 117.0, "maxRange -1");

        // Distant hit beyond maxRange clamps to endpoint at maxRange; closer hit returns hit point.
        g.senses.reticle = Some(Reticle {
            start: [0.0, 0.0, 118.0],
            dir: [1.0, 0.0, 0.0],
            hit: Some(500.0),
            limb: None,
        });
        assert_near(query(g, "SetFunctionValue (GetReticleRange 19 300)"), sky_300, "distant hit > 300");

        g.senses.reticle.as_mut().unwrap().hit = Some(80.5);
        let hit_80_5 = (80.5f64.powi(2) + 118.0f64.powi(2)).sqrt();
        assert_near(query(g, "SetFunctionValue (GetReticleRange 19 300)"), hit_80_5, "close hit < 300");
    });
}

#[test]
fn physics_caster_distinguishes_world_and_camera_clearance_filters() {
    with_game(|g| {
        // Actor at x = 100 (World only); static wall behind at x = 260 (World + CameraClearance).
        let scene = |from: [f32; 3], to: [f32; 3], kind: CastKind| -> Option<Hit> {
            let dx = to[0] - from[0];
            if dx <= 1e-4 {
                return None;
            }
            if kind == CastKind::World && from[0] < 100.0 && to[0] >= 100.0 {
                let t = (100.0 - from[0]) / dx;
                let p = [100.0, from[1] + (to[1] - from[1]) * t, from[2] + (to[2] - from[2]) * t];
                return Some(Hit { distance: 100.0 - from[0], point: p, form: Some(0x104C0F), material: None });
            }
            if from[0] < 260.0 && to[0] >= 260.0 {
                let t = (260.0 - from[0]) / dx;
                let p = [260.0, from[1] + (to[1] - from[1]) * t, from[2] + (to[2] - from[2]) * t];
                return Some(Hit { distance: 260.0 - from[0], point: p, form: None, material: None });
            }
            None
        };
        g.senses.reticle = Some(Reticle {
            start: [0.0, 0.0, 118.0],
            dir: [1.0, 0.0, 0.0],
            hit: Some(100.0),
            limb: None,
        });

        let dist_actor = (100.0f64.powi(2) + 118.0f64.powi(2)).sqrt();
        let dist_wall = (260.0f64.powi(2) + 118.0f64.powi(2)).sqrt();
        let dist_50 = (50.0f64.powi(2) + 118.0f64.powi(2)).sqrt();

        with_caster(&scene, || {
            // Filters 0 and 6 hit the actor at x = 100.
            for call in ["GetReticleRange", "GetReticleRange 0", "GetReticleRange 0 300", "GetReticleRange 6 300"] {
                assert_near(query(g, &format!("SetFunctionValue ({call})")), dist_actor, call);
            }
            // Filters 8 and 19 skip the actor and hit the static wall at x = 260 (with or without maxRange).
            for call in ["GetReticleRange 8", "GetReticleRange 19", "GetReticleRange 8 300", "GetReticleRange 19 300"] {
                assert_near(query(g, &format!("SetFunctionValue ({call})")), dist_wall, call);
            }
            // Shorter maxRange = 50 misses both actor and wall, returning endpoint distance.
            for call in ["GetReticleRange 19 50", "GetReticleRange 0 50"] {
                assert_near(query(g, &format!("SetFunctionValue ({call})")), dist_50, call);
            }
        });

        // Omitted maxRange with filter 19 returns -1 when CameraClearance misses behind the actor.
        let actor_only = |from: [f32; 3], to: [f32; 3], kind: CastKind| -> Option<Hit> {
            (kind == CastKind::World && to[0] >= 100.0 && from[0] < 100.0).then_some(Hit {
                distance: 100.0 - from[0],
                point: [100.0, from[1], from[2]],
                form: Some(0x104C0F),
                material: None,
            })
        };
        with_caster(&actor_only, || {
            assert_eq!(query(g, "SetFunctionValue (GetReticleRange 19)"), XVal::Num(-1.0));
            assert_eq!(query(g, "SetFunctionValue (GetReticleRange 8)"), XVal::Num(-1.0));
        });
    });
}
