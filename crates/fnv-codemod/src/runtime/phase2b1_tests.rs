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
    };
    let head_event = PreDamageEvent {
        is_headshot: true,
        is_critical: true,
        ..body_event.clone()
    };
    let body_decision = h.run_pre_damage(None, &body_event).expect("subscribed");
    let head_decision = h.run_pre_damage(None, &head_event).expect("subscribed");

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
fn spatial_radio_rolls_back_errors_and_counts_pending_sources() {
    use crate::phase4b::{Phase4bCommand, RecordingPhase4bHost};
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "source-test",
        "0.4",
        "luau",
        "luau",
        r#""events", "audio.radio""#,
        r#"
local first = true
function on_init() events.subscribe("tick") end
function on_event()
    assert(nvf.radio_audio == radio_audio)
    assert(#radio_audio.stations() == 0)
    assert(radio_audio.source_line("speaker") == nil)
    local s = {station=1, pos={x=1, y=2, z=3}, range=90, volume=0.5}
    assert(radio_audio.set_source("", nil) == nil)
    for i = 1,8 do assert(radio_audio.set_source("slot"..i, s)) end
    assert(radio_audio.set_source("extra", s) == nil)
    assert(radio_audio.set_source("slot2", nil))
    assert(radio_audio.set_source("extra", s))
    if first then first = false error("cancel") end
end
"#,
    );
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    let rec = Arc::new(RecordingPhase4bHost::default());
    h.set_phase4b_host(rec.clone()).unwrap();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap();
    h.gameplay_stage(&mut game, Some(0.016));
    assert!(rec.commands().is_empty());
    h.gameplay_stage(&mut game, Some(0.016));
    let commands = rec.commands();
    assert_eq!(commands.len(), 10);
    assert!(
        matches!(&commands[8], Phase4bCommand::SetRadioSource { key, spec: None, .. } if key == "slot2")
    );
    assert!(
        matches!(&commands[9], Phase4bCommand::SetRadioSource { key, spec: Some(spec), .. }
        if key == "extra" && spec.pos == [1.0, 2.0, 3.0])
    );
}

#[test]
fn spatial_radio_waits_for_the_registered_return_type_before_commit() {
    use crate::phase4b::{Phase4bCommand, RecordingPhase4bHost};
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "radio-function",
        "0.4",
        "luau",
        "luau",
        r#""script.functions", "audio.radio""#,
        r#"
local first = true
function on_init()
    script.register_function("P2b1T_Play", {}, "int")
end
function on_call()
    local s = {station=1, pos={x=1, y=2, z=3}, range=90, volume=0.5}
    assert(radio_audio.set_source("speaker", s))
    if first then
        first = false
        return "text"
    end
    return 1
end
"#,
    );
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    let rec = Arc::new(RecordingPhase4bHost::default());
    h.set_phase4b_host(rec.clone()).unwrap();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap();
    let ctx = Ctx {
        unit: "radio".into(),
        opcode: 0,
        on: None,
        self_ref: None,
        action_ref: None,
        quest: None,
        inst: None,
        in_condition: false,
    };
    let mut call = || h.call_function(&mut game, "P2b1T_Play", &ctx, vec![]);
    assert_eq!(call().unwrap_err().code, ErrorCode::WrongType);
    assert!(rec.commands().is_empty());
    assert_eq!(call().unwrap(), XVal::Num(1.0));
    assert!(matches!(
        rec.commands().as_slice(),
        [Phase4bCommand::SetRadioSource { key, spec: Some(_), .. }] if key == "speaker"
    ));
}

#[test]
fn radio_reads_and_stops_require_audio_radio() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "source-denied",
        "0.4",
        "luau",
        "luau",
        "",
        r#"
function on_init()
    local list, e = radio_audio.stations()
    assert(not list and e.code == "denied")
    local ok, why = radio_audio.set_source("speaker", nil)
    assert(not ok and why.code == "denied")
    local line, err = radio_audio.source_line("speaker")
    assert(not line and err.code == "denied")
end
"#,
    );
    let world = WorldFixture::combat();
    let mut game = world.game();
    host()
        .load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap();
}

#[test]
fn placed_refs_are_bounded_and_friendly_fire_requires_net_sync() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "read-bounds",
        "0.4",
        "luau",
        "luau",
        r#""game.read""#,
        r#"
function on_init()
    local function find(ids, max)
        return world.find_refs{base_ids = ids, center = {x=0,y=0,z=0}, radius = 100, max = max}
    end
    assert(#find({1, 1}, 1) == 0)
    for _, ids in {{}, {0}, table.create(65, 1)} do
        local rows, err = find(ids, 1)
        assert(rows == nil and err.code == "invalid-arg")
    end
    assert(find({1}, 257) == nil)
    local on, err = coop_net.friendly_fire()
    assert(on == nil and err.code == "denied")
end
"#,
    );
    let world = WorldFixture::new();
    let mut h = host();
    h.set_phase2b_host(Arc::new(crate::phase2b::RecordingPhase2bHost::default())).unwrap();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut world.game())
        .unwrap();
}

#[test]
fn spatial_reads_report_a_missing_backend() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(), "no-spatial", "0.4", "luau", "luau", r#""game.read""#,
        r#"
function on_init()
    local p = {x=0, y=0, z=0}
    local rows, err = world.find_refs{base_ids={1}, center=p, radius=10}
    assert(rows == nil and err.code == "not-loaded")
    local z, why = spatial.water_height(p)
    assert(z == nil and why.code == "not-loaded")
end
"#,
    );
    let world = WorldFixture::new();
    host().load_package_in_game(&pkg, tmp.path(), None, &mut world.game()).unwrap();
}

#[test]
fn friendly_fire_reads_the_current_game_policy_without_a_combat_bridge() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "coop-policy",
        "0.4",
        "luau",
        "luau",
        r#""net.sync", "events", "save""#,
        r#"
function on_init() events.subscribe("tick") end
function on_event()
    local on, err = coop_net.friendly_fire()
    assert(err == nil)
    storage.set("seen", tostring(on))
end
"#,
    );
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap();
    for off in [false, true, false] {
        game.coop_no_friendly_fire = off;
        h.gameplay_stage(&mut game, Some(0.016));
        let seen = String::from_utf8(h.snapshot()["coop-policy"].storage["seen"].clone()).unwrap();
        assert_eq!(seen, (!off).to_string());
    }
}

#[test]
fn friendly_fire_waits_for_the_host_even_during_init() {
    use crate::phase3a::{EventV03, FriendlyFirePolicy, PeerInfo, Phase3aAction, Phase3aHost};
    use std::sync::Mutex;

    struct Rules(Mutex<FriendlyFirePolicy>);
    impl Phase3aHost for Rules {
        fn apply_actions(&self, _: &[Phase3aAction]) {}

        fn friendly_fire_policy(&self) -> FriendlyFirePolicy {
            *self.0.lock().unwrap()
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(), "joining", "0.4", "luau", "luau",
        r#""net.sync", "events", "save""#,
        r#"
function on_init()
    local on, err = coop_net.friendly_fire()
    assert(on == nil and err.code == "not-loaded")
    events_v03.subscribe("peer-joined")
end
function on_event_v03(event)
    assert(event.kind == "peer-joined")
    local on, err = coop_net.friendly_fire()
    assert((on == nil) == (err ~= nil))
    storage.set("seen", err and err.code or tostring(on))
end
"#,
    );
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    let rules = Arc::new(Rules(Mutex::new(FriendlyFirePolicy::WaitingForHost)));
    h.set_phase3a_host(rules.clone()).unwrap();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    for (policy, expected) in [
        (FriendlyFirePolicy::WaitingForHost, "not-loaded"),
        (FriendlyFirePolicy::Known(false), "false"),
        (FriendlyFirePolicy::WaitingForHost, "not-loaded"),
        (FriendlyFirePolicy::Known(true), "true"),
    ] {
        *rules.0.lock().unwrap() = policy;
        h.dispatch_event_v03(
            Some(&mut game),
            EventV03::PeerJoined {
                peer: PeerInfo { peer_id: 0, name: "Host".into(), is_host: true, ping_ms: 5 },
            },
        );
        assert_eq!(h.snapshot()["joining"].storage["seen"], expected.as_bytes());
    }
}

#[test]
fn friendly_fire_in_audio_returns_wrong_stage_and_keeps_gameplay_alive() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(), "audio-policy", "0.4", "luau", "luau",
        r#""net.sync", "audio.control", "events", "save", "game.read""#,
        r#"
local seen
function on_init() events.subscribe("tick") end
function on_audio_tick(dt)
    local on, err = coop_net.friendly_fire()
    local rows, why = world.find_refs{base_ids={1}, center={x=0,y=0,z=0}, radius=10}
    assert(on == nil and err.code == "wrong-stage")
    assert(rows == nil and why.code == "wrong-stage")
    seen = err.code
end
function on_event()
    assert(coop_net.friendly_fire() == true)
    storage.set("seen", seen)
end
"#,
    );
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    h.disable_audio_epoch_limit();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    h.run_audio_decide(0.016, Vec::new(), Vec::new());
    assert!(h.has_audio_control_mods());
    h.gameplay_stage(&mut game, Some(0.016));
    assert_eq!(h.snapshot()["audio-policy"].storage["seen"], b"wrong-stage");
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
        h.set_phase2b_host(Arc::clone(&p2b) as Arc<dyn crate::phase2b::Phase2bHost>)
            .unwrap();
        let world = WorldFixture::combat();
        let mut game = world.game();
        h.load_package_in_game(&pkg, tmp.path(), None, &mut game)
            .unwrap();
        [Some(0.0), None].map(|surface| {
            p2b.set_water_surface(surface);
            h.gameplay_stage(&mut game, Some(0.016));
            String::from_utf8(h.snapshot()[id].storage["seen"].clone()).unwrap()
        })
    };
    assert_eq!(
        seen("water-height", r#""game.read", "events", "save""#),
        ["0", "dry"]
    );
    assert_eq!(
        seen("water-height-denied", r#""events", "save""#),
        ["denied", "denied"]
    );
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
        h.set_phase2b_host(Arc::clone(&bridge) as Arc<dyn Phase2bHost>)
            .unwrap();
        let world = WorldFixture::combat();
        let mut game = world.game();
        h.load_package_in_game(&pkg, tmp.path(), None, &mut game)
            .unwrap();
        h.gameplay_stage(&mut game, Some(0.016));
        assert_eq!(
            h.snapshot()[id].storage["seen"].as_slice(),
            expected.as_bytes()
        );
        let commands = bridge.commands();
        if expected == "ok" {
            let [Phase2bCommand::Prompt { spec, .. }] = commands.as_slice() else {
                panic!("{commands:?}")
            };
            assert!(spec.grey && spec.lines[0].hold);
            assert_eq!(spec.form, Some(0x100));
        } else {
            assert!(commands.is_empty());
        }
    }
}

#[test]
fn audio_callbacks_cannot_queue_a_prompt_for_the_next_frame() {
    use crate::phase2b::RecordingPhase2bHost;
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "audio-prompt",
        "0.4",
        "luau",
        "luau",
        r#""audio.control", "ui.overlay", "save""#,
        r#"
function on_audio_tick()
    local ok, err = hud_overlay.prompt({action = "Late"})
    storage.set("result", ok and "accepted" or err.code)
end
"#,
    );
    let bridge = Arc::new(RecordingPhase2bHost::default());
    let mut h = host();
    h.disable_audio_epoch_limit();
    h.set_phase2b_host(bridge.clone()).unwrap();
    let world = WorldFixture::combat();
    let mut game = world.game();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    let _ = h.run_audio_decide(0.016, vec![], vec![]);
    assert_eq!(h.snapshot()["audio-prompt"].storage["result"].as_slice(), b"wrong-stage");
    assert!(bridge.commands().is_empty());
}

#[test]
fn a_gameplay_event_after_hud_collection_returns_wrong_stage() {
    struct ClosedHud;
    impl crate::phase2b::Phase2bHost for ClosedHud {
        fn accepts_prompts(&self) -> bool {
            false
        }
        fn apply_action(&self, action: crate::phase2b::Phase2bAction) {
            assert!(!matches!(action, crate::phase2b::Phase2bAction::Command(
                crate::phase2b::Phase2bCommand::Prompt { .. }
            )));
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "closed-hud",
        "0.4",
        "luau",
        "luau",
        r#""events", "ui.overlay", "save""#,
        r#"
function on_init() events.subscribe("tick") end
function on_event()
    local ok, err = hud_overlay.prompt({action = "Late"})
    storage.set("result", ok and "accepted" or err.code)
end
"#,
    );
    let mut h = host();
    h.set_phase2b_host(Arc::new(ClosedHud)).unwrap();
    let world = WorldFixture::combat();
    let mut game = world.game();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    h.gameplay_stage(&mut game, Some(0.016));
    assert_eq!(h.snapshot()["closed-hud"].storage["result"].as_slice(), b"wrong-stage");
}

#[test]
fn a_failed_prompt_callback_leaves_no_row_and_can_retry() {
    use crate::phase2b::{Phase2bCommand, Phase2bHost, RecordingPhase2bHost};
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "retry-prompt",
        "0.4",
        "luau",
        "luau",
        r#""events", "ui.overlay""#,
        r#"
local first = true
function on_init() events.subscribe("tick") end
function on_event()
    assert(hud_overlay.prompt({action = "Inspect"}))
    if first then first = false error("cancel") end
end
"#,
    );
    let bridge = Arc::new(RecordingPhase2bHost::default());
    let mut h = host();
    h.set_phase2b_host(Arc::clone(&bridge) as Arc<dyn Phase2bHost>)
        .unwrap();
    let world = WorldFixture::combat();
    let mut game = world.game();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap();
    h.gameplay_stage(&mut game, Some(0.016));
    assert!(bridge.commands().is_empty());
    h.gameplay_stage(&mut game, Some(0.016));
    assert!(matches!(
        bridge.commands().as_slice(),
        [Phase2bCommand::Prompt { .. }]
    ));
}

#[test]
fn dust_rejects_invalid_inputs_and_discards_failed_callbacks() {
    for api in ["0.4", "0.4.1"] {
        check_dust_callbacks(api);
    }
}

fn check_dust_callbacks(api: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "dust-test",
        api,
        "luau",
        "luau",
        r#""events", "vfx.draw""#,
        r#"
local first = true
function on_init() events.subscribe("tick") end
function on_event()
    local puff = {pos={x=0,y=0,z=0}, vel={x=0,y=0,z=15}, color={r=1,g=0.7,b=0.4},
                  strength=0.5, size=30, lifetime=1}
    assert(vfx.emit_dust(puff))
    puff.facing_light = 1
    assert(not pcall(vfx.emit_dust, puff))
    puff.facing_light = false
    puff.strength = 2
    assert(vfx.emit_dust(puff) == nil)
    puff.strength, puff.growth, puff.facing_light = 0.5, 6, true
    assert(vfx.emit_dust(puff))
    puff.wind = -1
    assert(vfx.emit_dust(puff) == nil)
    puff.strength, puff.wind = 0, 1
    assert(vfx.emit_dust(puff))
    if first then first = false error("cancel") end
end
"#,
    );
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    let effects = Arc::new(crate::phase2a::RecordingPhase2aHost::default());
    h.set_phase2a_host(effects.clone()).unwrap();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap();
    h.gameplay_stage(&mut game, Some(0.016));
    assert!(effects.actions().is_empty());
    h.gameplay_stage(&mut game, Some(0.016));
    use crate::phase2a::{Phase2aAction, Phase2aCommand};
    let puffs: Vec<_> = effects
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            Phase2aAction::Command(Phase2aCommand::EmitDust {
                motion,
                facing_light,
                ..
            }) => Some((motion, facing_light)),
            _ => None,
        })
        .collect();
    assert_eq!(
        puffs,
        [
            (None, false),
            (
                Some(crate::phase2a::PuffMotion {
                    growth: 6.0,
                    wind: 0.24,
                    rise: 0.0,
                    drag: 2.3,
                    swirl: 0.0,
                    camera_fade: 0.0,
                }),
                true
            )
        ],
        "what is left out keeps the plain puff's value"
    );
}

#[test]
fn dust_requires_draw_permission_and_api_04() {
    for api in ["0.3", "0.3.1", "0.4", "0.4.1"] {
        let tmp = tempfile::tempdir().unwrap();
        let src = if matches!(api, "0.3" | "0.3.1") {
            "assert(vfx.emit_dust == nil)"
        } else {
            r#"
local ok, err = vfx.emit_dust({
    pos={x=0,y=0,z=0}, vel={x=1,y=0,z=2}, color={r=1,g=1,b=1},
    strength=1, size=4, lifetime=1,
})
assert(not ok and err.code == "denied")
"#
        };
        let pkg = script_pkg(tmp.path(), "dust-gate", api, "luau", "luau", "", src);
        let world = WorldFixture::combat();
        let mut game = world.game();
        host()
            .load_package_in_game(&pkg, tmp.path(), None, &mut game)
            .unwrap();
    }
}

#[test]
fn crosshair_reads_and_holds_use_separate_permissions() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(),
        "hud-read",
        "0.4",
        "luau",
        "luau",
        r#""ui.overlay""#,
        r#"
function on_init()
    assert(hud_overlay.crosshair().visible == false)
    local ok, err = hud_overlay.hide_crosshair()
    assert(ok == nil and err.code == "denied")
    ok, err = input.hold_fire()
    assert(ok == nil and err.code == "denied")
end
"#,
    );
    let world = WorldFixture::new();
    host()
        .load_package_in_game(&pkg, tmp.path(), None, &mut world.game())
        .unwrap();
}

#[test]
fn crosshair_visibility_comes_from_the_adapter_only_with_ui_permission() {
    struct Visible;
    impl crate::phase2b::Phase2bHost for Visible {
        fn crosshair_visible(&self) -> bool {
            true
        }
        fn apply_action(&self, _: crate::phase2b::Phase2bAction) {}
    }
    let mut h = host();
    h.set_phase2b_host(Arc::new(Visible)).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    for (id, permissions, check) in [
        ("hud-visible", r#""ui.overlay""#, "assert(mark.visible == true)"),
        ("hud-denied", r#""input.bind""#, r#"assert(mark == nil and err.code == "denied")"#),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let source = format!("function on_init() local mark, err = hud_overlay.crosshair() {check} end");
        let pkg = script_pkg(tmp.path(), id, "0.4", "luau", "luau", permissions, &source);
        h.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    }
}

#[test]
fn warned_events_still_publish_legacy_input_blocks_and_releases() {
    use crate::phase2b::{Phase2bCommand, RecordingPhase2bHost};
    let tmp = tempfile::tempdir().unwrap();
    let pkg = script_pkg(
        tmp.path(), "block-retry", "0.3.1", "luau", "luau", r#""events", "input.bind""#,
        r#"
local tick = 0
function on_init()
    assert(input.register_action("jump_key", "Space"))
    events.subscribe("tick")
end
function on_event()
    tick += 1
    assert(input.set_control_blocked("Activate", tick < 3))
    assert(input.set_input_consumed("jump_key", tick < 3))
    if tick ~= 2 then error("warn after changing input") end
end
"#,
    );
    let mut h = host();
    let input = Arc::new(RecordingPhase2bHost::default());
    input.set_control("Activate", Default::default());
    let blocks = Arc::new(RecordingPhase2b1Host::default());
    h.set_phase2b_host(input.clone()).unwrap();
    h.set_phase2b1_host(blocks.clone()).unwrap();
    let world = WorldFixture::combat();
    let mut game = world.game();
    h.load_package_in_game(&pkg, tmp.path(), None, &mut game).unwrap();
    assert!(matches!(input.commands().as_slice(), [Phase2bCommand::RegisterAction { .. }]));
    let _ = input.take_actions();
    // A warned block, a successful repeat, then a warned release.
    for expected in [true, true, false] {
        h.gameplay_stage(&mut game, Some(0.016));
        assert!(matches!(
            blocks.commands().as_slice(),
            [Phase2b1Command::SetControlBlocked { blocked, .. }] if *blocked == expected
        ));
        assert!(matches!(
            input.commands().as_slice(),
            [Phase2bCommand::ConsumeAction { consumed, .. }] if *consumed == expected
        ));
        let _ = blocks.take_actions();
        let _ = input.take_actions();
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
    assert_eq!(
        seen("hud-colour-denied", "0.4", r#""events", "save""#),
        ["denied", "denied"]
    );
}
