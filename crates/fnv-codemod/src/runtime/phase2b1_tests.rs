//! Code-mod API 0.2 Phase 2B.1 2-way parity tests (`Rust == Luau`):
//! `hud-overlay` (`ui.overlay`), `combat-pipeline` (`combat.write`: `on-pre-damage`
//! & `spawn-projectile`), `radial-select` events, deterministic multi-mod folding,
//! permission denials, `api == "0.1"` non-leak, validation, trap rollback,
//! `in_shutdown` guard, and finished-handle reclamation.

use super::{gameplay_tests::WorldFixture, tests::host, *};
use crate::modifiers::TierKind;
use crate::owned_handles::HandleKind;
use crate::phase2b1::{
    fold_damage_decisions, DamageDecision, DamageKind, FoldedDamageDecision, Phase2b1Action,
    Phase2b1Command, PreDamageEvent, RecordingPhase2b1Host, ScreenPoint,
};
use std::fs;
use std::path::Path;
use std::sync::Arc;

const P2B1_WASM: &[u8] =
    include_bytes!("../../tests/fixtures/rust-sdk-v02-p2b1/p2b1_fixture.wasm");
const P2B1_LUAU: &str = include_str!("../../tests/fixtures/rust-sdk-v02-p2b1/p2b1.luau");
const ID: &str = "p2b1-parity";

#[derive(Clone, Copy, Debug)]
enum Guest {
    Rust,
    Luau,
}

fn p2b1_package(dir: &Path, id: &str, guest: Guest, permissions: &str) -> Package {
    let runtime = match guest {
        Guest::Rust => {
            fs::write(dir.join("mod.wasm"), P2B1_WASM).unwrap();
            "component = \"mod.wasm\"".to_owned()
        }
        Guest::Luau => {
            fs::write(dir.join("main.luau"), P2B1_LUAU).unwrap();
            "runtime = \"luau\"\nscripts = [\"main.luau\"]".to_owned()
        }
    };
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{id}"
name = "Phase 2B.1 parity"
version = "1.0.0"
api = "0.2"
{runtime}
authors = ["Test"]
license = "MIT"
description = "Phase 2B.1 2-way parity fixture"
permissions = [{permissions}]
function-prefix = "P2b1_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

fn script_pkg(
    dir: &Path,
    id: &str,
    api: &str,
    runtime: &str,
    ext: &str,
    permissions: &str,
    src: &str,
) -> Package {
    let script_name = format!("main.{ext}");
    fs::write(dir.join(&script_name), src).unwrap();
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{id}"
name = "Test {id}"
version = "1.0.0"
api = "{api}"
runtime = "{runtime}"
scripts = ["{script_name}"]
authors = ["Test"]
license = "MIT"
description = "Phase 2B.1 test"
permissions = [{permissions}]
function-prefix = "P2b1T_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

fn run_parity_guest(guest: Guest) -> (Vec<Phase2b1Command>, FoldedDamageDecision, FoldedDamageDecision) {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = p2b1_package(
        tmp.path(),
        ID,
        guest,
        "\"ui.overlay\", \"combat.write\", \"events\"",
    );
    let p2b1 = Arc::new(RecordingPhase2b1Host::default());
    p2b1.set_screen_point(Some(ScreenPoint {
        x: 0.42,
        y: 0.37,
        depth: 250.0,
        on_screen: true,
    }));

    let mut h = host();
    let world = WorldFixture::combat();
    let mut game = world.game();
    h.set_phase2b1_host(Arc::clone(&p2b1) as Arc<dyn crate::phase2b1::Phase2b1Host>)
        .unwrap();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap_or_else(|e| panic!("{guest:?} load failed: {e:#}"));

    // Verify 9 committed commands + radial handle released during init.
    let commands = p2b1.commands();
    assert_eq!(commands.len(), 9, "guest={guest:?} expected 9 commands");
    assert!(matches!(commands[0], Phase2b1Command::DrawRect { .. }));
    assert!(matches!(commands[1], Phase2b1Command::UpdateRect { .. }));
    assert!(matches!(commands[2], Phase2b1Command::DrawBar { .. }));
    assert!(matches!(commands[3], Phase2b1Command::UpdateBar { .. }));
    assert!(matches!(commands[4], Phase2b1Command::DrawText { .. }));
    assert!(matches!(commands[5], Phase2b1Command::UpdateText { .. }));
    assert!(matches!(commands[6], Phase2b1Command::DrawIcon { .. }));
    assert!(matches!(commands[7], Phase2b1Command::DrawRadialMenu { .. }));
    assert!(matches!(
        commands[8],
        Phase2b1Command::SpawnProjectile { .. }
    ));

    // Verify radial-select event delivery does not fault any guest.
    p2b1.push_radial_event(ID.to_owned(), 5, "parry".to_owned());
    h.drain_phase2b_events(None);
    assert!(h.gameplay_active(ID), "guest={guest:?} stayed active after radial-select");

    // Verify on-pre-damage on normal hit and headshot parry.
    let body_event = PreDamageEvent {
        attacker: Some(0x99),
        target: 0x14,
        base_damage: 100.0,
        weapon: Some(0x1234),
        damage_kind: DamageKind::Ballistic,
        is_critical: false,
        is_headshot: false,
        hit_pos: Some([10.0, 20.0, 30.0]),
        blast_center: None,
        source_pos: None,
        victim_pos: None,
    };
    let head_event = PreDamageEvent {
        is_headshot: true,
        is_critical: true,
        blast_center: Some([1.0, 2.0, 3.0]),
        source_pos: Some([4.0, 5.0, 6.0]),
        victim_pos: Some([7.0, 8.0, 9.0]),
        ..body_event.clone()
    };
    let body_decision = h.run_pre_damage(None, &body_event).expect("subscribed");
    let head_decision = h.run_pre_damage(None, &head_event).expect("subscribed");

    let data = h.mods[0].gameplay.as_mut().unwrap().store.data_mut();
    assert!(super::v02::combat_pipeline::Host::get_damage_origins(data).is_none());

    // Verify full retirement on unload.
    assert!(h.unload(ID).unwrap());
    let retired = p2b1.actions().into_iter().any(|a| {
        matches!(
            a,
            Phase2b1Action::Scope(ScopeEvent::OwnerRetired { ref owner, .. }) if owner.mod_id.as_ref() == ID
        )
    });
    assert!(retired, "guest={guest:?} emitted OwnerRetired on unload");
    assert_eq!(h.with_scope(|s| s.handles().len()), 0);

    (commands, body_decision, head_decision)
}

#[test]
fn pre_damage_keeps_blast_center_separate_from_contact_positions() {
    let event = PreDamageEvent {
        attacker: Some(10), target: 20, base_damage: 50.0, weapon: None,
        damage_kind: DamageKind::Explosion, is_critical: false, is_headshot: false,
        hit_pos: None, blast_center: Some([1.0, 2.0, 3.0]),
        source_pos: Some([4.0, 5.0, 6.0]), victim_pos: Some([7.0, 8.0, 9.0]),
    };
    let wit = super::v02::to_wit_pre_damage_event(&event);
    assert!(wit.hit_pos.is_none());
    let origins = super::v02::to_wit_damage_origins(&event);
    assert_eq!(origins.blast_center.map(super::v02::from_wit_vec3), event.blast_center);
    assert_eq!(origins.source_pos.map(super::v02::from_wit_vec3), event.source_pos);
    assert_eq!(origins.victim_pos.map(super::v02::from_wit_vec3), event.victim_pos);
}

#[test]
fn two_way_parity_rust_luau() {
    let (rust_cmds, rust_body, rust_head) = run_parity_guest(Guest::Rust);
    let (luau_cmds, luau_body, luau_head) = run_parity_guest(Guest::Luau);

    assert_eq!(rust_cmds, luau_cmds, "Rust vs Luau command parity");

    assert_eq!(rust_body, luau_body, "Rust vs Luau body pre-damage parity");
    assert!((rust_body.effective_damage - 45.0).abs() < 1e-4);
    assert!(!rust_body.cancelled);
    assert!((rust_body.reflect_to_attacker - 10.0).abs() < 1e-4);

    assert_eq!(rust_head, luau_head, "Rust vs Luau headshot pre-damage parity");
    assert_eq!(rust_head.effective_damage, 0.0);
    assert!(rust_head.cancelled);
    assert!((rust_head.reflect_to_attacker - 12.0).abs() < 1e-4);
}

#[test]
fn multi_mod_pre_damage_folds_deterministically_and_sanitizes() {
    // Base 100 -> mod1 (scale 0.5, flat -10, reflect 5) => 40 -> mod2 (scale 2.0, flat +3, reflect 7) => 83, reflect 12.
    let folded = fold_damage_decisions(
        100.0,
        [
            DamageDecision {
                scale: 0.5,
                flat_delta: -10.0,
                cancel: false,
                reflect_to_attacker: 5.0,
            },
            DamageDecision {
                scale: 2.0,
                flat_delta: 3.0,
                cancel: false,
                reflect_to_attacker: 7.0,
            },
        ],
    );
    assert!((folded.effective_damage - 83.0).abs() < 1e-4);
    assert!(!folded.cancelled);
    assert!((folded.reflect_to_attacker - 12.0).abs() < 1e-4);

    // Non-finite and out-of-range guest values are sanitized cleanly.
    let sanitized = fold_damage_decisions(
        50.0,
        [DamageDecision {
            scale: f32::NAN,
            flat_delta: f32::INFINITY,
            cancel: false,
            reflect_to_attacker: 99_999.0,
        }],
    );
    assert!((sanitized.effective_damage - 50.0).abs() < 1e-4);
    assert!((sanitized.reflect_to_attacker - 10_000.0).abs() < 1e-4);
}

#[test]
fn permission_denials_and_v01_non_leak() {
    // 1. Missing `ui.overlay` denies draw_rect in Luau.
    let tmp1 = tempfile::tempdir().unwrap();
    let pkg_luau = script_pkg(
        tmp1.path(),
        "deny-hud-luau",
        "0.2",
        "luau",
        "luau",
        "\"combat.write\"",
        r#"
function on_init()
    local h, err = hud_overlay.draw_rect({ x = 0.1, y = 0.1, w = 0.2, h = 0.2 })
    assert(h == nil and err ~= nil and err.code == "denied", "expected denied")
end
"#,
    );
    let mut h = host();
    let world = WorldFixture::combat();
    let mut game = world.game();
    h.load_package_in_game(&pkg_luau, tmp1.path(), None, &mut game)
        .unwrap();

    // 2. Missing `combat.write` denies spawn_projectile in Luau.
    let tmp2 = tempfile::tempdir().unwrap();
    let pkg_combat = script_pkg(
        tmp2.path(),
        "deny-combat-luau",
        "0.2",
        "luau",
        "luau",
        "\"ui.overlay\"",
        r#"
function on_init()
    local h, err = combat.spawn_projectile({
        visual = "procedural:sphere",
        origin = { x = 0, y = 0, z = 0 },
        direction = { x = 0, y = 1, z = 0 },
    })
    assert(h == nil and err ~= nil and err.code == "denied", "expected denied")
end
"#,
    );
    h.load_package_in_game(&pkg_combat, tmp2.path(), None, &mut game)
        .unwrap();

    // 3. `api = "0.1"` does not leak `hud_overlay` or `combat` into Luau.
    let tmp3 = tempfile::tempdir().unwrap();
    let pkg_v01_luau = script_pkg(
        tmp3.path(),
        "v01-luau-noleak",
        "0.1",
        "luau",
        "luau",
        "",
        r#"
function on_init()
    assert(hud_overlay == nil, "hud_overlay leaked to 0.1")
    assert(combat == nil, "combat leaked to 0.1")
    assert(nvf == nil, "nvf leaked to 0.1")
end
"#,
    );
    h.load_package_in_game(&pkg_v01_luau, tmp3.path(), None, &mut game)
        .unwrap();
}

#[test]
fn validation_trap_rollback_shutdown_guard_and_reclamation() {
    // 1. Validation rejections (path traversal, invalid radial entry count, zero direction).
    let tmp1 = tempfile::tempdir().unwrap();
    let pkg_val = script_pkg(
        tmp1.path(),
        "p2b1-validation",
        "0.2",
        "luau",
        "luau",
        "\"ui.overlay\", \"combat.write\"",
        r#"
function on_init()
    local h1, e1 = hud_overlay.draw_icon({ asset = "../secret.png", x = 0.1, y = 0.1, w = 0.1, h = 0.1 })
    assert(h1 == nil and e1.code == "invalid-arg", "expected traversal rejected")

    local h2, e2 = hud_overlay.draw_radial_menu({
        entries = { { id = "only-one", label = "One" } }
    })
    assert(h2 == nil and e2.code == "invalid-arg", "expected <2 radial entries rejected")

    local h3, e3 = combat.spawn_projectile({
        visual = "procedural:sphere",
        origin = { x = 0, y = 0, z = 0 },
        direction = { x = 0, y = 0, z = 0 },
    })
    assert(h3 == nil and e3.code == "invalid-arg", "expected zero direction rejected")
end
"#,
    );
    let mut h = host();
    let world = WorldFixture::combat();
    let mut game = world.game();
    let p2b1 = Arc::new(RecordingPhase2b1Host::default());
    h.set_phase2b1_host(Arc::clone(&p2b1) as Arc<dyn crate::phase2b1::Phase2b1Host>)
        .unwrap();
    h.load_package_in_game(&pkg_val, tmp1.path(), None, &mut game)
        .unwrap();
    assert!(p2b1.commands().is_empty());

    // 2. Trap rollback: staged draw_rect + spawn_projectile are NOT published when init fails.
    let tmp2 = tempfile::tempdir().unwrap();
    let pkg_trap = script_pkg(
        tmp2.path(),
        "p2b1-trap-rollback",
        "0.2",
        "luau",
        "luau",
        "\"ui.overlay\", \"combat.write\"",
        r#"
function on_init()
    assert(hud_overlay.draw_rect({ x = 0.1, y = 0.1, w = 0.2, h = 0.1 }))
    assert(combat.spawn_projectile({
        visual = "procedural:sphere",
        origin = { x = 0, y = 0, z = 0 },
        direction = { x = 0, y = 1, z = 0 },
    }))
    error("boom during init")
end
"#,
    );
    assert!(h
        .load_package_in_game(&pkg_trap, tmp2.path(), None, &mut game)
        .is_err());
    assert!(
        p2b1.commands().is_empty(),
        "failed init must roll back staged commands"
    );

    // 3. `in_shutdown` guard + finished-handle reclamation.
    let tmp3 = tempfile::tempdir().unwrap();
    let pkg_life = script_pkg(
        tmp3.path(),
        "p2b1-lifecycle",
        "0.2",
        "luau",
        "luau",
        "\"ui.overlay\", \"combat.write\"",
        r#"
function on_init()
    assert(hud_overlay.draw_rect({ x = 0.1, y = 0.1, w = 0.2, h = 0.1, ttl_secs = 1.0 }))
    assert(combat.spawn_projectile({
        visual = "procedural:sphere",
        origin = { x = 0, y = 0, z = 0 },
        direction = { x = 0, y = 1, z = 0 },
    }))
end

function on_shutdown()
    local h, err = hud_overlay.draw_rect({ x = 0.2, y = 0.2, w = 0.1, h = 0.1 })
    assert(h == nil and err ~= nil and err.code == "wrong-stage", "expected wrong-stage in shutdown")
end
"#,
    );
    h.load_package_in_game(&pkg_life, tmp3.path(), None, &mut game)
        .unwrap();
    let owner = h.scope_owner("p2b1-lifecycle", TierKind::Gameplay).unwrap();
    assert_eq!(h.with_scope(|s| s.handles().owner_kind_len(&owner, HandleKind::HudElement)), 1);
    assert_eq!(h.with_scope(|s| s.handles().owner_kind_len(&owner, HandleKind::Projectile)), 1);

    // Simulate engine reclaiming both finished handles (TTL expiry + projectile hit).
    let tokens: Vec<_> = p2b1
        .commands()
        .into_iter()
        .filter_map(|c| match c {
            Phase2b1Command::DrawRect { token, .. }
            | Phase2b1Command::SpawnProjectile { token, .. } => Some(token),
            _ => None,
        })
        .collect();
    assert_eq!(tokens.len(), 2);
    for t in tokens {
        p2b1.push_finished_handle(owner.clone(), t);
    }
    let reclaimed = h.drain_finished_phase2a_handles();
    assert_eq!(reclaimed, 2);
    assert_eq!(h.with_scope(|s| s.handles().len()), 0);

    // Unload triggers `on_shutdown` which verifies `wrong-stage` guard.
    assert!(h.unload("p2b1-lifecycle").unwrap());
}

#[test]
fn prompt_is_gated_and_invalid_specs_never_reach_the_engine() {
    use crate::phase2b::{Phase2bCommand, Phase2bHost, RecordingPhase2bHost};
    const SRC: &str = r#"
function on_init()
    events.subscribe("tick")
end
function on_event()
    local ok, err = nvf.hud_overlay.prompt({
        action = "Take", name = "Pump", form = 0x100, weight = 1.5, value = 7,
        note = "Spare", grey = true, lines = {{action = "Fly", hold = true}},
    })
    if not ok then storage.set("seen", err.code) return end
    for _, spec in ipairs({
        {}, {action = ""}, {action = string.rep("x", 65)},
        {action = "A", name = string.rep("x", 97)}, {action = "A", note = string.rep("x", 65)},
        {action = "A\n"}, {action = "A", note = "\u{85}"}, {action = "A", key = "bad key"},
        {action = "A", weight = 0/0}, {action = "A", value = math.huge},
        {action = "A", form = 1.5}, {action = "A", form = 0},
        {action = "A", grey = 1}, {action = "A", lines = {{action = ""}}},
        {action = "A", lines = {{action = "Fly", key = "a\t"}}},
        {action = "A", lines = {[2] = {action = "Skip"}}},
        {action = "A", lines = {{}, {}, {}, {}, {}}},
    }) do
        local yes, why = nvf.hud_overlay.prompt(spec)
        assert(yes == nil and why.code == "invalid-arg")
    end
    storage.set("seen", "ok")
end
"#;
    for (id, perms, expected) in [
        ("prompt-ok", r#""ui.overlay", "events", "save""#, "ok"),
        ("prompt-denied", r#""events", "save""#, "denied"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = script_pkg(tmp.path(), id, "0.4", "luau", "luau", perms, SRC);
        let bridge = Arc::new(RecordingPhase2bHost::default());
        let mut h = host();
        h.set_phase2b_host(Arc::clone(&bridge) as Arc<dyn Phase2bHost>).unwrap();
        let world = WorldFixture::combat();
        let mut game = world.game();
        h.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
        h.gameplay_stage(&mut game, Some(0.016));
        assert_eq!(h.snapshot()[id].storage["seen"].as_slice(), expected.as_bytes());
        let commands = bridge.commands();
        if expected == "ok" {
            let [Phase2bCommand::Prompt { spec, .. }] = commands.as_slice() else { panic!("{commands:?}") };
            assert!(spec.grey && spec.lines[0].hold);
            assert_eq!(spec.form, Some(0x100));
        } else {
            assert!(commands.is_empty());
        }
    }
}

#[test]
fn a_mod_reads_the_hud_colour_as_it_is_now() {
    const SRC: &str = r#"
function on_init()
    events.subscribe("tick")
end

function on_event()
    local c, err = hud_overlay.color()
    storage.set("seen", c and string.format("%g %g %g", c.r, c.g, c.b) or err.code)
end
"#;
    let seen = |id: &str, api: &str, permissions: &str| {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = script_pkg(tmp.path(), id, api, "luau", "luau", permissions, SRC);
        let hud = Arc::new(RecordingPhase2b1Host::default());
        let mut h = host();
        h.set_phase2b1_host(Arc::clone(&hud) as Arc<dyn crate::phase2b1::Phase2b1Host>)
            .unwrap();
        let world = WorldFixture::combat();
        let mut game = world.game();
        h.load_package_in_game(&pkg, tmp.path(), None, &mut game)
            .unwrap();
        [[1.0, 0.75, 0.25], [0.0, 1.0, 0.5]].map(|color| {
            hud.set_hud_color(color);
            h.gameplay_stage(&mut game, Some(0.016));
            String::from_utf8(h.snapshot()[id].storage["seen"].clone()).unwrap()
        })
    };
    // The second answer is the colour the player changed to in between.
    let all = r#""ui.overlay", "events", "save""#;
    assert_eq!(seen("hud-colour", "0.4", all), ["1 0.75 0.25", "0 1 0.5"]);
    assert_eq!(seen("hud-colour-denied", "0.4", r#""events", "save""#), ["denied", "denied"]);
}

#[test]
fn a_mod_asks_how_high_the_water_stands() {
    const SRC: &str = r#"
function on_init()
    events.subscribe("tick")
end

function on_event()
    local z, err = spatial.water_height({ x = 1, y = 2, z = 3 })
    storage.set("seen", z and string.format("%g", z) or err and err.code or "dry")
end
"#;
    let seen = |id: &str, permissions: &str| {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = script_pkg(tmp.path(), id, "0.4", "luau", "luau", permissions, SRC);
        let p2b = Arc::new(crate::phase2b::RecordingPhase2bHost::default());
        let mut h = host();
        h.set_phase2b_host(Arc::clone(&p2b) as Arc<dyn crate::phase2b::Phase2bHost>).unwrap();
        let world = WorldFixture::combat();
        let mut game = world.game();
        h.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
        [Some(64.5), None].map(|surface| {
            p2b.set_water_surface(surface);
            h.gameplay_stage(&mut game, Some(0.016));
            String::from_utf8(h.snapshot()[id].storage["seen"].clone()).unwrap()
        })
    };
    assert_eq!(seen("water-height", r#""game.read", "events", "save""#), ["64.5", "dry"]);
    assert_eq!(seen("water-height-denied", r#""events", "save""#), ["denied", "denied"]);
}
