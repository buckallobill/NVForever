//! Code-mod API 0.2 Phase 2C 2-way parity tests (`Rust == Luau`):
//! `content` (`content.define`), `ai-patrols` (`ai.control`), `dialogue-audio`
//! (`dialogue.write`), `custom-activate`, `on-dialogue-choice`, permission
//! denials, `api == "0.1"` non-leak, lifecycle retirement, and `.nvfsave`
//! `runtime_forms_v1` round-trip + uninstall-tombstone proof.

use super::{gameplay_tests::WorldFixture, tests::host, *};
use crate::phase2c::{
    DialogueChoiceEvent, DialogueResponse, Phase2cAction, Phase2cCommand, Phase2cHost,
    RecordingPhase2cHost, CODEMOD_RUNTIME_FORM_BASE, CODEMOD_RUNTIME_FORM_END,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

const P2C_WASM: &[u8] =
    include_bytes!("../../tests/fixtures/rust-sdk-v02-p2c/p2c_fixture.wasm");
const P2C_LUAU: &str = include_str!("../../tests/fixtures/rust-sdk-v02-p2c/p2c.luau");
const ID: &str = "p2c-parity";

#[derive(Clone, Copy, Debug)]
enum Guest {
    Rust,
    Luau,
}

fn p2c_package(dir: &Path, id: &str, guest: Guest, permissions: &str) -> Package {
    let runtime = match guest {
        Guest::Rust => {
            fs::write(dir.join("mod.wasm"), P2C_WASM).unwrap();
            "component = \"mod.wasm\"".to_owned()
        }
        Guest::Luau => {
            fs::write(dir.join("main.luau"), P2C_LUAU).unwrap();
            "runtime = \"luau\"\nscripts = [\"main.luau\"]".to_owned()
        }
    };
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{id}"
name = "Phase 2C parity"
version = "1.0.0"
api = "0.2"
{runtime}
authors = ["Test"]
license = "MIT"
description = "Phase 2C 2-way parity fixture"
permissions = [{permissions}]
function-prefix = "P2c_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

fn normalize_commands(actions: &[Phase2cAction]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|a| match a {
            Phase2cAction::Command(cmd) => Some(match cmd {
                Phase2cCommand::SetContainerRules {
                    container,
                    base,
                    rules,
                    ..
                } => format!("rules:{container:08x}:{base:08x}:{rules:?}"),
                Phase2cCommand::SetReviveItem { item, .. } => format!("revive-item:{item:?}"),
                Phase2cCommand::SetHeldDown { actor, held, .. } => format!("held-down:{actor:08x}:{held}"),
                Phase2cCommand::RegisterPremade { premade, .. } => {
                    format!("premade:{}:{:?}:{:?}:{:?}", premade.name, premade.special, premade.tags, premade.trait_edid)
                }
                Phase2cCommand::SetSecondAction { claim, .. } => match claim {
                    Some(c) => format!("second-action:{:08x}:{}:{:?}", c.target, c.word, c.activate_word),
                    None => "second-action:none".to_string(),
                },
                Phase2cCommand::DefineRuntimeForm { form_id, spec, .. } => {
                    format!("define:{:08x}:{}:{}", form_id, spec.kind().as_str(), spec.key())
                }
                Phase2cCommand::SpawnWorldRef { ref_id, spec, .. } => {
                    format!("spawn:{:08x}:base={:08x}", ref_id, spec.base)
                }
                Phase2cCommand::ChangeSpawnEquipment { ref_id, change, .. } => {
                    format!("equipment:{ref_id:08x}:{change:?}")
                }
                Phase2cCommand::InjectLeveledItem {
                    list_id,
                    item,
                    level,
                    count,
                    ..
                } => format!("lvli:{:08x}:{:08x}:{level}:{count}", list_id, item),
                Phase2cCommand::InjectLeveledActor {
                    list_id,
                    actor_base,
                    level,
                    count,
                    ..
                } => format!("lvln:{:08x}:{:08x}:{level}:{count}", list_id, actor_base),
                Phase2cCommand::PatchFormLayer {
                    form_id,
                    name,
                    patch,
                    ..
                } => format!(
                    "patch:{:08x}:{}:dmg={:?}:model={:?}",
                    form_id,
                    name.as_str(),
                    patch.damage,
                    patch.model
                ),
                Phase2cCommand::ClearFormLayer { name, .. } => {
                    format!("clear-layer:{}", name.as_str())
                }
                Phase2cCommand::SetAiOrder { actor, .. } => format!("ai-order:{:08x}", actor),
                Phase2cCommand::ClearAiOrders { actor, .. } => {
                    format!("clear-ai:{:08x}", actor)
                }
                Phase2cCommand::SetCompanion { actor, enabled, .. } => {
                    format!("companion:{:08x}:{enabled}", actor)
                }
                Phase2cCommand::SetAggressionLayer { actor, value, .. } => {
                    format!("aggression:{:08x}:{value}", actor)
                }
                Phase2cCommand::SetConfidenceLayer { actor, value, .. } => {
                    format!("confidence:{:08x}:{value}", actor)
                }
                Phase2cCommand::RegisterEncounterSpawner { spec, .. } => {
                    format!("spawner:{}", spec.name)
                }
                Phase2cCommand::RegisterDialogueRoot { node_id, choices, .. } => {
                    format!("dlg-root:{node_id}:choices={}", choices.len())
                }
                Phase2cCommand::OpenDialogue { npc, node_id, .. } => {
                    format!("open-dlg:{:08x}:{node_id}", npc)
                }
                Phase2cCommand::RegisterActivatorPrompt {
                    prompt_text, verb, ..
                } => format!("activator:{verb}:{prompt_text}"),
                Phase2cCommand::SayLine {
                    actor,
                    text,
                    audio_asset,
                    ..
                } => format!("say:{:08x}:{text}:{:?}", actor, audio_asset),
            }),
            Phase2cAction::Scope(_) => None,
        })
        .collect()
}

fn run_parity_guest(guest: Guest) -> (Vec<String>, DialogueResponse, DialogueResponse) {
    let dir = tempfile::tempdir().unwrap();
    let pkg = p2c_package(
        dir.path(),
        ID,
        guest,
        "\"events\", \"content.define\", \"ai.control\", \"dialogue.write\"",
    );
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>)
        .unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();

    let trace = normalize_commands(&p2c.actions());
    assert_eq!(trace.len(), 13, "expected 13 Phase 2C commands from {guest:?}");

    let pass_resp = h
        .run_dialogue_choice(
            ID,
            Some(&mut game),
            &DialogueChoiceEvent {
                npc: 0xFF00_1000,
                node_id: "root".into(),
                choice_id: "speech_join".into(),
                check_passed: true,
            },
        )
        .expect("on-dialogue-choice pass response");
    let fail_resp = h
        .run_dialogue_choice(
            ID,
            Some(&mut game),
            &DialogueChoiceEvent {
                npc: 0xFF00_1000,
                node_id: "root".into(),
                choice_id: "speech_join".into(),
                check_passed: false,
            },
        )
        .expect("on-dialogue-choice fail response");

    // Unload must emit OwnerRetired cleaning up all handles & layers.
    p2c.clear();
    let _ = h.unload_in_game(ID, &mut game);
    assert!(
        p2c.actions()
            .iter()
            .any(|a| matches!(a, Phase2cAction::Scope(ScopeEvent::OwnerRetired { .. }))),
        "unload must retire Phase 2C owner for {guest:?}"
    );

    (trace, pass_resp, fail_resp)
}

#[test]
fn phase2c_two_way_parity_rust_luau() {
    let (rust_trace, rust_pass, rust_fail) = run_parity_guest(Guest::Rust);
    let (luau_trace, luau_pass, luau_fail) = run_parity_guest(Guest::Luau);

    assert_eq!(rust_trace, luau_trace, "Rust vs Luau Phase 2C command parity");
    assert_eq!(rust_pass, luau_pass, "Rust vs Luau dialogue pass parity");
    assert_eq!(rust_fail, luau_fail, "Rust vs Luau dialogue fail parity");

    assert!(!rust_pass.close);
    assert_eq!(rust_pass.next_node_id, "joined");
    assert_eq!(rust_pass.audio_asset.as_deref(), Some("assets/vera_hello.wav"));
    assert!(rust_fail.close);
}

#[test]
fn phase2c_permission_denial_and_v01_non_leak() {
    // Missing `content.define`, `ai.control`, `dialogue.write` must deny calls cleanly.
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
local r, err = content.define_misc({ key = "denied_item", name = "Denied" })
assert(inventory.set_rules == nil, "container rules must not leak to 0.2")
assert(r == nil and err.code == "denied", "expected denied for content.define")
local npc, why = content.define_npc({key = "guard", name = "Guard", face_from = 42})
assert(npc == nil and why.code == "denied")
local h, err2 = ai_patrols.order_follow(0x14, 0x14, 100.0)
assert(h == nil and err2.code == "denied", "expected denied for ai.control")
local d, err3 = dialogue_audio.say_line(0x14, "hi", nil, 1.0)
assert(d == nil and err3.code == "denied", "expected denied for dialogue.write")
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2c-denied"
name = "Denied test"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Permission denial test"
permissions = []
function-prefix = "P2cD_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();

    // API 0.1 Luau must NOT expose `content`, `ai_patrols`, or `dialogue_audio`.
    let dir01 = tempfile::tempdir().unwrap();
    fs::write(
        dir01.path().join("main.luau"),
        r#"
assert(content == nil, "content must not leak to 0.1")
assert(inventory.set_rules == nil, "container rules must not leak to 0.1")
assert(ai_patrols == nil, "ai_patrols must not leak to 0.1")
assert(dialogue_audio == nil, "dialogue_audio must not leak to 0.1")
"#,
    )
    .unwrap();
    fs::write(
        dir01.path().join("codemod.toml"),
        r#"id = "p2c-v01-noleak"
name = "0.1 non-leak"
version = "1.0.0"
api = "0.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "0.1 non-leak test"
permissions = []
function-prefix = "P2c01_"
"#,
    )
    .unwrap();
    let pkg01 = Package::open(dir01.path()).unwrap();
    let mut h01 = host();
    h01.load_package_in_game(&pkg01, dir01.path(), None, &mut game).unwrap();
}

#[test]
fn runtime_forms_v1_save_roundtrip_rebind_and_uninstall_tombstone() {
    use fnv_save::{
        rebind_runtime_forms_json, EngineSnapshot, PluginEntry, PluginRemap, Remapped,
        RuntimeFormBinding, RuntimeFormsSection, SaveBody, SaveHeader,
    };

    let form_weapon = CODEMOD_RUNTIME_FORM_BASE;
    let form_npc = CODEMOD_RUNTIME_FORM_BASE + 1;
    assert!(form_npc < CODEMOD_RUNTIME_FORM_END);

    // 1. Build a save body referencing both runtime forms (inventory item + world ref).
    let game_json = serde_json::json!({
        "sim": {
            "refs": {
                "0xFF001000": { "base": format!("0x{form_npc:08X}"), "pos": [10.0, 20.0, 30.0] },
                "0x00000014": {
                    "base": "0x00000007",
                    "inventory": [
                        { "item": format!("0x{form_weapon:08X}"), "count": 1 },
                        { "item": "0x0000000F", "count": 250 }
                    ]
                }
            }
        }
    });
    let mut body = SaveBody::new(game_json, EngineSnapshot::new());
    body.runtime_forms_v1 = Some(RuntimeFormsSection::new(vec![
        RuntimeFormBinding {
            mod_id: "wasteland-companion".into(),
            content_key: "plasma_carbine".into(),
            kind: "weapon".into(),
            form_id: form_weapon,
            fallback_name: Some("Plasma Carbine".into()),
            fallback_base: Some(0x0000_4344),
        },
        RuntimeFormBinding {
            mod_id: "wasteland-companion".into(),
            content_key: "scout_vera".into(),
            kind: "npc".into(),
            form_id: form_npc,
            fallback_name: Some("Scout Vera".into()),
            fallback_base: Some(0x0010_4C51),
        },
    ]));

    // 2. Encode & decode `.nvfsave` binary container cleanly.
    let mut header = SaveHeader::new(fnv_save::SaveKind::Manual);
    header.plugins = vec![PluginEntry {
        name: "FalloutNV.esm".into(),
        size: 1024,
    }];
    let bytes = fnv_save::encode(&header, &[], &serde_json::to_vec(&body).unwrap());
    let decoded = fnv_save::decode(Path::new("p2c_roundtrip.nvfsave"), &bytes, true).unwrap();
    let restored: SaveBody<serde_json::Value> = serde_json::from_slice(&decoded.body).unwrap();
    let section = restored.runtime_forms_v1.as_ref().expect("runtime_forms_v1 preserved");
    assert_eq!(section.version, 1);
    assert_eq!(section.bindings.len(), 2);

    // PluginRemap must treat runtime FormIDs as Kept (not Gone) even when load order shifts.
    let remap = PluginRemap::from_names(&header.plugins, &["FalloutNV.esm".into()]);
    assert_eq!(remap.form(form_weapon), Remapped::Kept(form_weapon));
    assert!(!fnv_save::is_gone(form_weapon));

    // 3. Reload WITH mod active (simulating shifted live FormIDs): rebinds cleanly!
    let shifted_weapon = CODEMOD_RUNTIME_FORM_BASE + 10;
    let shifted_npc = CODEMOD_RUNTIME_FORM_BASE + 11;
    let mut rebound_game = restored.game.clone();
    let rebind = BTreeMap::from([(form_weapon, shifted_weapon), (form_npc, shifted_npc)]);
    let rep_active = rebind_runtime_forms_json(&mut rebound_game, &rebind, &BTreeSet::new());
    assert_eq!(rep_active.rebound_ids, 2);
    assert_eq!(rep_active.tombstoned_forms, 0);
    assert_eq!(
        rebound_game["sim"]["refs"]["0xFF001000"]["base"],
        format!("0x{shifted_npc:08X}")
    );
    assert_eq!(
        rebound_game["sim"]["refs"]["0x00000014"]["inventory"][0]["item"],
        format!("0x{shifted_weapon:08X}")
    );

    // 4. Reload AFTER uninstalling mod: missing runtime forms become inert tombstones!
    let mut uninstalled_game = restored.game.clone();
    let tombstones = BTreeSet::from([form_weapon, form_npc]);
    let rep_uninstalled =
        rebind_runtime_forms_json(&mut uninstalled_game, &BTreeMap::new(), &tombstones);
    assert_eq!(rep_uninstalled.tombstoned_forms, 2);
    assert_eq!(rep_uninstalled.dropped_refs, 1);
    assert_eq!(rep_uninstalled.dropped_items, 1);
    assert!(uninstalled_game["sim"]["refs"].get("0xFF001000").is_none());
    let player_inv = uninstalled_game["sim"]["refs"]["0x00000014"]["inventory"]
        .as_array()
        .unwrap();
    assert_eq!(player_inv.len(), 1);
    assert_eq!(player_inv[0]["item"], "0x0000000F");
}

#[test]
fn clear_form_layer_preserves_same_named_weather_layer() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
local layer = { name = "shared-name", priority = 10, weight = 1.0, mode = "override" }
assert(weather.set_layer(layer, { fog_density = 0.5 }))
assert(content.patch_form_layer(0x00004344, layer, { damage = 70.0 }))
assert(content.clear_form_layer("shared-name") == true)
-- Clearing the form layer must NOT remove the same-named weather layer!
assert(weather.clear_layer("shared-name") == true)
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2c-layer-iso"
name = "Layer isolation test"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Verify clear-form-layer only clears content.form:* targets"
permissions = ["weather.write", "content.define"]
function-prefix = "P2cL_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
}

#[test]
fn phase2c_validation_rejects_bad_nif_paths_and_zero_form_ids() {
    use crate::phase2c::{
        validate_optional_model_path, validate_runtime_form_spec, FactionDef, FactionDisposition,
        FactionRelation, NpcDef, NpcFactionRank, RuntimeFormSpec, WeaponDef,
    };

    assert!(validate_optional_model_path(Some("meshes\\clutter\\crate01.nif")).is_ok());
    assert!(validate_optional_model_path(Some("meshes\\bad\x07ctrl.nif")).is_err());
    assert!(validate_optional_model_path(Some("meshes\\bad:drive.nif")).is_err());
    assert!(validate_optional_model_path(Some(&format!("meshes\\{}.nif", "a".repeat(260)))).is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Weapon(WeaponDef {
        key: "w".into(),
        clone_from: Some(0),
        name: "W".into(),
        model: None,
        damage: None,
        fire_rate: None,
        spread: None,
        clip_size: None,
        ammo: None,
        value: None,
        weight: None,
    }))
    .is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Weapon(WeaponDef {
        key: "w".into(),
        clone_from: None,
        name: "W".into(),
        model: None,
        damage: None,
        fire_rate: None,
        spread: None,
        clip_size: None,
        ammo: Some(0),
        value: None,
        weight: None,
    }))
    .is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Faction(FactionDef {
        key: "f".into(),
        name: "F".into(),
        hidden: false,
        relations: vec![FactionRelation {
            other: 0,
            disposition: FactionDisposition::Ally,
        }],
    }))
    .is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Npc(NpcDef {
        key: "n".into(),
        clone_from: None,
        face_from: None,
        name: "N".into(),
        race: Some(0),
        female: false,
        level: 1,
        health: None,
        factions: Vec::new(),
        inventory: Vec::new(),
    }))
    .is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Npc(NpcDef {
        key: "n".into(),
        clone_from: None,
        face_from: None,
        name: "N".into(),
        race: None,
        female: false,
        level: 1,
        health: None,
        factions: vec![NpcFactionRank { faction: 0, rank: 0 }],
        inventory: Vec::new(),
    }))
    .is_err());
}

#[test]
fn luau_npc_face_is_optional_and_zero_is_rejected_before_allocation() {
    use crate::phase2c::RuntimeFormSpec;

    let dir = tempfile::tempdir().unwrap();
    let pkg = v04_package(
        dir.path(),
        ID,
        r#""content.define", "input.bind""#,
        r#"
local bad, err = content.define_npc({key = "bad", name = "Bad", face_from = 0})
assert(not bad and err)
local huge, why = content.define_npc({
    key = "huge", name = "Huge", clone_from = 42, face_from = 43,
    inventory = {{item = 12, count = 2147483648}},
})
assert(not huge and why.code == "invalid-arg")
local stack = {{item = 12, count = 2147483648}}
assert(content.define_npc({key = "first", name = "First", clone_from = 42, inventory = stack}))
stack[1].count = 2147483647
assert(content.define_npc({
    key = "second", name = "Second", clone_from = 42, face_from = 43, inventory = stack,
}))
function on_second_action(target)
    assert(content.define_npc({key = "third", name = "Third", face_from = 44}))
    if target == 1 then error("discard the new form") end
end
"#,
    );
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>)
        .unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(p2c.resolve_runtime_form(ID, "bad").is_none());
    assert!(p2c.resolve_runtime_form(ID, "huge").is_none());
    h.dispatch_second_action(ID, 1, Some(&mut game));
    assert!(!p2c.actions().iter().any(|action| matches!(
        action,
        Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            spec: RuntimeFormSpec::Npc(npc), ..
        }) if npc.key == "third"
    )));
    h.dispatch_second_action(ID, 2, Some(&mut game));
    let sources: Vec<_> = p2c
        .actions()
        .iter()
        .filter_map(|action| match action {
            Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
                spec: RuntimeFormSpec::Npc(npc),
                ..
            }) => Some((npc.clone_from, npc.face_from)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sources,
        [(Some(42), None), (Some(42), Some(43)), (None, Some(44))]
    );
}

#[test]
fn donor_and_spawn_check_capacity_before_reserving_ids() {
    use super::v02::content::{Host as _, NpcFaceDef, SpawnRefSpec};

    let dir = tempfile::tempdir().unwrap();
    let pkg = v04_package(dir.path(), ID, r#""content.define""#, "-- empty");
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    let data = h.mods[0].gameplay.as_mut().unwrap().store.data_mut();
    data.scope.begin();
    for _ in 1..ownership::MAX_TRANSACTION_ACTIONS {
        data.clear_form_layer("unused".into()).unwrap();
    }
    let npc = |key: &str| NpcFaceDef {
        key: key.into(), clone_from: None, face_from: Some(42), name: "Scout".into(),
        race: None, female: false, level: 1, health: None, factions: vec![], inventory: vec![],
    };
    let last = data.define_npc_with_face(npc("last")).unwrap();
    assert_eq!(data.define_npc_with_face(npc("overflow")).unwrap_err().code, ErrorCode::Failed);
    assert!(p2c.resolve_runtime_form(ID, "overflow").is_none());
    let zero = || types::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    let spawn = SpawnRefSpec {
        base: last.form_id, cell: None, position: zero(), rotation: zero(), scale: 1.0,
    };
    assert_eq!(data.spawn_world_ref(spawn).unwrap_err().code, ErrorCode::Failed);
    let counts = |kind| data.scope.state().handles().owner_kind_len(&data.scope.owner, kind);
    assert_eq!(counts(crate::owned_handles::HandleKind::RuntimeForm), 1);
    assert_eq!(counts(crate::owned_handles::HandleKind::WorldReference), 0);
    data.scope.commit();
    assert_eq!(p2c.allocate_world_ref(last.form_id).unwrap(), 0xFF00_1000);
    assert!(matches!(p2c.actions().last(), Some(Phase2cAction::Command(
        Phase2cCommand::DefineRuntimeForm { form_id, .. }
    )) if *form_id == last.form_id));
}

#[test]
fn failed_audio_tick_keeps_the_successful_stop_definition_and_handle() {
    use crate::owned_handles::HandleKind;

    let dir = tempfile::tempdir().unwrap();
    let pkg = v04_package(dir.path(), ID, r#""content.define", "audio.control""#, r#"
function on_sounds_stop(ids)
    assert(content.define_npc({key = "stop", name = "Stop", face_from = 42}))
end
function on_audio_tick(dt)
    assert(content.define_misc({key = "tick", name = "Tick"}))
    error("unrelated tick failure")
end
"#);
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.lift_audio_time_limit();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    let _ = h.run_audio_decide(0.016, vec![], vec![1]);
    let stop = p2c.resolve_runtime_form(ID, "stop").unwrap();
    assert!(p2c.resolve_runtime_form(ID, "tick").is_some());
    let actions = p2c.actions();
    let [Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm { token, form_id, .. })] =
        actions.as_slice() else { panic!("only the stop definition should commit") };
    assert_eq!(*form_id, stop);
    let scope = &h.mods[0].gameplay.as_ref().unwrap().store.data().scope;
    assert_eq!(
        scope.state().handles().owner_kind_backends(&scope.owner, HandleKind::RuntimeForm),
        [(*token, u64::from(stop))]
    );
}

#[test]
fn failed_redefinition_without_a_face_keeps_the_committed_donor_until_success() {
    use crate::owned_handles::HandleKind;
    use crate::phase2c::RuntimeFormSpec;

    let dir = tempfile::tempdir().unwrap();
    let pkg = v04_package(dir.path(), ID, r#""content.define", "input.bind""#, r#"
assert(content.define_npc({key = "scout", name = "Scout", face_from = 42}))
function on_second_action(target)
    assert(content.define_npc({key = "scout", name = "Replacement"}))
    if target ~= 2 then error("replacement failed") end
end
"#);
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    let id = p2c.resolve_runtime_form(ID, "scout").unwrap();
    let definitions = || p2c.actions().into_iter().filter_map(|action| match action {
        Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            form_id, spec: RuntimeFormSpec::Npc(npc), ..
        }) => Some((form_id, npc.face_from)),
        _ => None,
    }).collect::<Vec<_>>();

    h.dispatch_second_action(ID, 1, Some(&mut game));
    assert_eq!(definitions(), [(id, Some(42))]);
    let scope = &h.mods[0].gameplay.as_ref().unwrap().store.data().scope;
    assert_eq!(scope.state().handles().owner_kind_len(&scope.owner, HandleKind::RuntimeForm), 1);
    h.dispatch_second_action(ID, 2, Some(&mut game));
    assert_eq!(definitions(), [(id, Some(42)), (id, None)]);
    // With the donor cleared, a legacy-only call keeps its previous error behaviour.
    h.dispatch_second_action(ID, 3, Some(&mut game));
    assert_eq!(definitions(), [(id, Some(42)), (id, None), (id, None)]);
}

#[test]
fn two_failing_luau_audio_callbacks_publish_neither_donor() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = v04_package(dir.path(), ID, r#""content.define", "audio.control""#, r#"
function on_sounds_stop(ids)
    assert(content.define_npc({key = "stop", name = "Stop", face_from = 42}))
    error("stop failed")
end
function on_audio_tick(dt)
    assert(content.define_npc({key = "tick", name = "Tick", face_from = 43}))
    error("tick failed")
end
"#);
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.lift_audio_time_limit();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    let _ = h.run_audio_decide(0.016, vec![], vec![1]);
    // Reservations survive rollback, so these prove both callbacks ran.
    assert!(p2c.resolve_runtime_form(ID, "stop").is_some());
    assert!(p2c.resolve_runtime_form(ID, "tick").is_some());
    assert!(!p2c.actions().iter().any(|action| matches!(
        action, Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm { .. })
    )));
}

#[test]
fn quota_rejection_does_not_leak_runtime_form_or_world_ref_ids() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
local form_errs = 0
for i = 1, 270 do
    local res, err = content.define_misc({ key = "m_" .. tostring(i), name = "M" })
    if res == nil then
        form_errs = form_errs + 1
    end
end
assert(form_errs == 14, "expected 14 form quota rejections, got " .. tostring(form_errs))

local ref_errs = 0
for i = 1, 270 do
    local res, err = content.spawn_world_ref({
        base = 0x0000000F,
        position = { x = 0, y = 0, z = 0 },
        rotation = { x = 0, y = 0, z = 0 },
        scale = 1.0,
    })
    if res == nil then
        ref_errs = ref_errs + 1
    end
end
assert(ref_errs == 14, "expected 14 ref quota rejections, got " .. tostring(ref_errs))
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2c-quota-check"
name = "Quota Check"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Quota pre-check test"
permissions = ["content.define"]
function-prefix = "P2cQ_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>)
        .unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();

    assert!(
        p2c.resolve_runtime_form("p2c-quota-check", "m_256").is_some(),
        "256th runtime form should be allocated"
    );
    assert!(
        p2c.resolve_runtime_form("p2c-quota-check", "m_257").is_none(),
        "quota-rejected define_misc calls must never allocate past 256 FormIDs"
    );
    let next_ref = p2c.allocate_world_ref(1).unwrap();
    assert_eq!(
        next_ref,
        0xFF00_1000 + 256,
        "quota-rejected spawn_ref calls must never allocate past 256 world refs"
    );
}

#[test]
fn phase2c_and_2d_refuse_game_nif_models_but_keep_vanilla_and_package_nifs() {
    use crate::phase2c::validate_optional_model_path;
    // #8192 / #8779: a `game:/` .nif would silently become a placeholder box.
    let e = validate_optional_model_path(Some("game:/meshes/clutter/crate01.nif")).unwrap_err();
    assert!(e.contains("8779"), "{e}");
    assert!(validate_optional_model_path(Some("meshes\\clutter\\crate01.nif")).is_ok());
    assert!(validate_optional_model_path(Some("assets/meshes/crate.nif")).is_ok());
    assert!(validate_optional_model_path(Some("game:/meshes/clutter/crate01.glb")).is_ok());
    assert!(validate_optional_model_path(Some("assets/m/crate.glb")).is_ok());
}

/// Code Mods 0.4 `content-v04.define-perk-v04` from Luau (#6540): the picture, the
/// requirements and "only in co-op" reach the registry beside 0.2's fields, and a bad
/// picture path, a requirement on no actor value and too many requirements are refused
/// without a form.
#[test]
fn luau_v04_define_perk_carries_picture_requirements_and_coop_only() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
function on_init()
    local res, err = nvf.content_v04.define_perk({
        key = "night-shift",
        name = "Night Shift",
        description = "Ours.",
        min_level = 4,
        ranks = 2,
        icon = "interface\\icons\\ours\\night_shift.dds",
        requirements = { { actor_value = 5, at_least = 6 }, { actor_value = 41, at_least = 30 } },
        coop_only = true,
    })
    assert(res ~= nil and err == nil, "define_perk failed: " .. tostring(err and err.message))
    local plain = nvf.content_v04.define_perk({ key = "plain", name = "Plain" })
    assert(plain ~= nil, "a perk with no extras is accepted")
    local bad = {
        { key = "bad-icon", name = "B", icon = "..\\secret.dds" },
        { key = "bad-ext", name = "B", icon = "interface\\a.png" },
        { key = "bad-av", name = "B", requirements = { { actor_value = 73, at_least = 1 } } },
        { key = "bad-least", name = "B", requirements = { { actor_value = 5, at_least = -1 } } },
    }
    local many = {}
    for i = 1, 9 do many[i] = { actor_value = 5, at_least = i } end
    bad[#bad + 1] = { key = "bad-many", name = "B", requirements = many }
    for _, spec in ipairs(bad) do
        local r, e = nvf.content_v04.define_perk(spec)
        assert(r == nil and e ~= nil and e.code == "invalid-arg", spec.key .. " must be refused")
    end
end
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2c-perk-v04"
name = "Perk extras"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "define-perk-v04"
permissions = ["content.define"]
function-prefix = "P2cP_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    assert!(h.gameplay_active("p2c-perk-v04"));

    let perks: Vec<crate::phase2c::PerkDef> = p2c
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm { spec: crate::phase2c::RuntimeFormSpec::Perk(p), .. }) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(perks.len(), 2, "the refused ones define nothing: {perks:?}");
    assert_eq!(
        perks[0],
        crate::phase2c::PerkDef {
            key: "night-shift".into(),
            clone_from: None,
            name: "Night Shift".into(),
            description: "Ours.".into(),
            min_level: 4,
            ranks: 2,
            playable: true,
            extras: Some(crate::phase2c::PerkExtras {
                icon: Some(r"interface\icons\ours\night_shift.dds".into()),
                requirements: vec![(5, 6.0), (41, 30.0)],
                coop_only: true,
            }),
        }
    );
    assert_eq!(perks[1].extras, Some(crate::phase2c::PerkExtras::default()));
    for key in ["bad-icon", "bad-ext", "bad-av", "bad-least", "bad-many"] {
        assert!(p2c.resolve_runtime_form("p2c-perk-v04", key).is_none(), "{key} got a form");
    }
}

/// A co-op players list for `coop-revive-v04.downed-peers`, over the recording host.
struct DownedHost {
    inner: Arc<RecordingPhase2cHost>,
    down: Vec<u32>,
}

impl Phase2cHost for DownedHost {
    fn allocate_runtime_form(&self, mod_id: &str, key: &str, kind: crate::phase2c::RuntimeFormKind) -> Result<u32, String> {
        self.inner.allocate_runtime_form(mod_id, key, kind)
    }
    fn resolve_runtime_form(&self, mod_id: &str, key: &str) -> Option<u32> {
        self.inner.resolve_runtime_form(mod_id, key)
    }
    fn allocate_world_ref(&self, base: u32) -> Result<u32, String> {
        self.inner.allocate_world_ref(base)
    }
    fn apply_actions(&self, actions: &[Phase2cAction]) {
        self.inner.apply_actions(actions);
    }
    fn coop_downed_peers(&self) -> Vec<u32> {
        self.down.clone()
    }
}

fn coop_revive_package(dir: &Path, id: &str, permissions: &str, script: &str) -> Package {
    fs::write(dir.join("main.luau"), script).unwrap();
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{id}"
name = "Co-op revive"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "coop-revive-v04"
permissions = [{permissions}]
function-prefix = "CoRv_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

/// Code Mods 0.4 `coop-revive-v04` from Luau (#9740): the item claim reaches the engine
/// bridge (set, changed, taken back), `downed-peers` answers the bridge's list, and the
/// four co-op events reach a mod through `on_coop_revive_event`, and only the kinds it
/// is subscribed to.
#[test]
fn luau_v04_coop_revive_claim_peers_and_events() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = coop_revive_package(
        dir.path(),
        "coop-revive-mod",
        r#""game.read", "game.write", "events", "save""#,
        r#"
local seen = {}
function on_init()
    local peers = nvf.coop_revive_v04.downed_peers()
    storage.set("peers", tostring(#peers) .. ":" .. tostring(peers[1]) .. "," .. tostring(peers[2]))
    local ok, err = nvf.coop_revive_v04.set_revive_item(0x1234)
    assert(ok and err == nil, "claim failed: " .. tostring(err and err.message))
    assert(nvf.coop_revive_v04.set_revive_item(0x1235))
    assert(nvf.coop_revive_v04.set_revive_item(nil))
    local bad, e = nvf.coop_revive_v04.set_revive_item(0)
    assert(bad == nil and e.code == "invalid-arg", "form id 0 must be refused")
    nvf.coop_revive_v04.subscribe("player-downed")
    nvf.coop_revive_v04.subscribe("player-up")
    nvf.coop_revive_v04.unsubscribe("player-up")
    nvf.coop_revive_v04.subscribe("revive-given")
    nvf.coop_revive_v04.subscribe("revived")
end
function on_coop_revive_event(e)
    if e.kind == "player_downed" then seen[#seen + 1] = "down:" .. tostring(e.peer_id)
    elseif e.kind == "player_up" then seen[#seen + 1] = "up:" .. tostring(e.peer_id)
    elseif e.kind == "revive_given" then seen[#seen + 1] = "given:" .. tostring(e.target_peer) .. ":" .. tostring(e.item)
    elseif e.kind == "revived" then seen[#seen + 1] = "revived:" .. tostring(e.by_peer)
    end
    storage.set("seen", table.concat(seen, " "))
end
"#,
    );
    let world = WorldFixture::new();
    let mut game = world.game();
    let recording = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::new(DownedHost { inner: Arc::clone(&recording), down: vec![2, 5] }) as Arc<dyn Phase2cHost>).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    assert!(h.gameplay_active("coop-revive-mod"));
    assert_eq!(h.snapshot()["coop-revive-mod"].storage["peers"], b"2:2,5");
    let claims: Vec<String> = normalize_commands(&recording.actions()).into_iter().filter(|c| c.starts_with("revive-item")).collect();
    assert_eq!(claims, ["revive-item:Some(4660)", "revive-item:Some(4661)", "revive-item:None"]);

    use crate::phase2c::CoopReviveEvent;
    for event in [
        CoopReviveEvent::PlayerDowned { peer_id: 2 },
        CoopReviveEvent::PlayerUp { peer_id: 2 },
        CoopReviveEvent::ReviveGiven { target_peer: 2, item: 0x15 },
        CoopReviveEvent::Revived { by_peer: 1 },
    ] {
        h.dispatch_coop_revive_event(event, Some(&mut game));
    }
    assert_eq!(h.snapshot()["coop-revive-mod"].storage["seen"], b"down:2 given:2:21 revived:1", "player-up was unsubscribed from");
}

/// Without `game.write` the item claim is refused, and nothing reaches the bridge.
#[test]
fn luau_v04_coop_revive_claim_needs_game_write() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = coop_revive_package(
        dir.path(),
        "coop-revive-ro",
        r#""game.read", "save""#,
        r#"
function on_init()
    local ok, err = nvf.coop_revive_v04.set_revive_item(0x1234)
    storage.set("claim", ok and "taken" or tostring(err and err.code))
    storage.set("peers", tostring(#nvf.coop_revive_v04.downed_peers()))
end
"#,
    );
    let world = WorldFixture::new();
    let mut game = world.game();
    let recording = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&recording) as Arc<dyn Phase2cHost>).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    let snap = h.snapshot();
    assert_eq!(snap["coop-revive-ro"].storage["claim"], b"denied");
    assert_eq!(snap["coop-revive-ro"].storage["peers"], b"0");
    assert!(normalize_commands(&recording.actions()).iter().all(|c| !c.starts_with("revive-item")));
}

fn v04_package(dir: &Path, id: &str, permissions: &str, script: &str) -> Package {
    fs::write(dir.join("main.luau"), script).unwrap();
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{id}"
name = "V04 test"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "0.4 test mod"
permissions = [{permissions}]
function-prefix = "V04T_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

#[test]
fn container_rules_require_an_owned_container_and_game_write() {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"
local rack = assert(content.define_world_object({key = "rack", kind = "container", name = "Rack"}))
local function refused(code, ref, rules)
    local ok, err = inventory.set_rules(ref, rules)
    assert(not ok and err.code == code, tostring(err and err.message))
end
refused("denied", 0x106, {})
refused("not-found", 0x5555, {})
refused("not-found", RETIRED_ID, {})
refused("invalid-arg", 0, {})
refused("invalid-arg", 0x109, { text = " " })
refused("invalid-arg", 0x109, { text = string.rep("a", 121) })
refused("invalid-arg", 0x109, { text = "two\nlines" })
refused("invalid-arg", 0x109, { text = "two" .. string.char(226, 128, 168) .. "lines" })
refused("invalid-arg", 0x109, { only = { { item = 5, text = "a" .. string.char(226, 128, 169) .. "b" } } })
refused("invalid-arg", 0x109, { max_weight = -1 })
refused("invalid-arg", 0x109, { max_weight = 0 / 0 })
refused("invalid-arg", 0x109, { only = { { item = 0 } } })
refused("invalid-arg", 0x109, { only = { { item = 5, most = -1 } } })
refused("invalid-arg", 0x109, { only = { { item = 5 }, { item = 5 } } })
refused("invalid-arg", 0x109, { only = { [2] = { item = 5 } } })
local many = {}
for i = 1, 65 do many[i] = { item = i } end
refused("invalid-arg", 0x109, { only = many })
many[65] = nil
assert(inventory.set_rules(0x109, { only = many }))
assert(inventory.set_rules(0x109, {
    only = { { item = 0xFE7F8001, most = 1, text = "Full." } },
    text = "Tools only.", quest_text = "Keep it.", max_weight = 12.5, weight_text = "Too heavy.",
}))
assert(inventory.set_rules(0x109, { only = {} }))
assert(inventory.set_rules(0x109, nil))
function on_second_action(target)
    if target == 3 then
        assert(mod_scope.release_handle(rack.handle))
        refused("denied", 0x109, {})
        storage.set("after_release", "denied")
        return
    end
    assert(inventory.set_rules(0x109, { text = "Changed." }))
    if target == 1 then error("discard this change") end
end
"#;
    let fixture = WorldFixture::placing(0x109, CODEMOD_RUNTIME_FORM_BASE);
    let mut game = fixture.game();
    let stale = game
        .world
        .place(fnv_sim::FormId(0x104), None, [0.0; 3], [0.0; 3], 1)
        .unwrap();
    game.world.mark_transient_reference(stale).unwrap();
    game.world.set_enabled(stale, false).unwrap();
    let pkg = v04_package(
        dir.path(),
        "rack",
        r#""content.define", "game.write", "input.bind", "save""#,
        &script.replace("RETIRED_ID", &stale.0.to_string()),
    );
    let recording = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&recording) as Arc<dyn Phase2cHost>)
        .unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    let actions = recording.actions();
    let rules: Vec<_> = actions
        .iter()
        .filter_map(|a| match a {
            Phase2cAction::Command(Phase2cCommand::SetContainerRules {
                base,
                container,
                rules,
                ..
            }) => {
                assert_eq!((*base, *container), (CODEMOD_RUNTIME_FORM_BASE, 0x109));
                Some(rules.as_ref())
            }
            _ => None,
        })
        .collect();
    assert_eq!(rules.len(), 4);
    assert_eq!(rules[0].unwrap().only.as_ref().unwrap().len(), 64);
    let rule = rules[1].unwrap();
    let item = &rule.only.as_ref().unwrap()[0];
    assert_eq!((item.item, item.most), (0xFE7F_8001, Some(1)));
    assert_eq!(item.text.as_deref(), Some("Full."));
    assert_eq!(rule.max_weight, Some(12.5));
    assert_eq!(rule.weight_text.as_deref(), Some("Too heavy."));
    assert_eq!(rule.quest_text.as_deref(), Some("Keep it."));
    assert!(rules[2].unwrap().only.as_ref().unwrap().is_empty());
    assert!(rules[3].is_none());

    h.dispatch_second_action("rack", 1, Some(&mut game));
    assert_eq!(recording.actions().len(), actions.len());
    h.dispatch_second_action("rack", 2, Some(&mut game));
    assert_eq!(recording.actions().len(), actions.len() + 1);

    let other = tempfile::tempdir().unwrap();
    let denied = r#"
local ok, err = inventory.set_rules(0x109, nil)
assert(not ok and err.code == "denied")
"#;
    let pkg = v04_package(other.path(), "other", r#""game.write""#, denied);
    h.load_package_in_game(&pkg, other.path(), None, &mut game)
        .unwrap();
    h.dispatch_second_action("rack", 3, Some(&mut game));
    assert!(h.gameplay_active("rack"));
    assert_eq!(h.snapshot()["rack"].storage["after_release"], b"denied");
    assert_eq!(normalize_commands(&recording.actions()).len(), 6);
}

#[test]
fn failed_registered_functions_keep_the_committed_container_rule() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = v04_package(
        dir.path(),
        "rack",
        r#""content.define", "game.write", "script.functions""#,
        r#"
local fail, wrong
function on_init()
    assert(content.define_world_object({key = "rack", kind = "container", name = "Rack"}))
    assert(inventory.set_rules(0x109, { max_weight = 4 }))
    fail = script.register_function("V04T_Fail", {}, "int")
    wrong = script.register_function("V04T_Wrong", {}, "int")
    script.register_function("V04T_Clear", {}, "int")
end
function on_call(id)
    assert(inventory.set_rules(0x109, nil))
    if id == fail then error("failed after clear") end
    if id == wrong then return "text" end
    return 1
end
"#,
    );
    let fixture = WorldFixture::placing(0x109, CODEMOD_RUNTIME_FORM_BASE);
    let mut game = fixture.game();
    let recording = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(recording.clone()).unwrap();
    // Exercise the component's Err alone, as with a Wasm guest that has no
    // private Luau error notification. Otherwise that notification masks the bug.
    h.script_linker_v04.allow_shadowing(true);
    h.script_linker_v04
        .root()
        .func_wrap("discard-failed-callback", |_, (): ()| Ok(()))
        .unwrap();
    h.script_linker_v04.allow_shadowing(false);
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    let ctx = Ctx {
        unit: "container rules".into(),
        opcode: 0,
        on: None,
        self_ref: None,
        action_ref: None,
        quest: None,
        inst: None,
        in_condition: false,
    };
    let weights = || {
        recording
            .actions()
            .into_iter()
            .filter_map(|action| match action {
                Phase2cAction::Command(Phase2cCommand::SetContainerRules { rules, .. }) => {
                    Some(rules.and_then(|r| r.max_weight))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(weights(), [Some(4.0)]);
    for (name, code) in [
        ("V04T_Fail", ErrorCode::Failed),
        ("V04T_Wrong", ErrorCode::WrongType),
    ] {
        let err = h.call_function(&mut game, name, &ctx, vec![]).unwrap_err();
        assert_eq!(err.code, code);
        if code == ErrorCode::Failed {
            assert!(err.message.contains("failed after clear"), "{err}");
        }
        assert_eq!(weights(), [Some(4.0)], "{name}");
    }
    assert_eq!(
        h.call_function(&mut game, "V04T_Clear", &ctx, vec![]).unwrap(),
        XVal::Num(1.0)
    );
    assert_eq!(weights(), [Some(4.0), None]);
}

#[test]
fn container_rules_require_write_even_for_the_defining_mod() {
    assert_eq!(
        crate::capabilities::import_any_permissions("container-rules", Some("set-rules")),
        &["game.write"],
    );
    let dir = tempfile::tempdir().unwrap();
    let pkg = v04_package(
        dir.path(),
        "reader",
        r#""content.define", "game.read""#,
        r#"
assert(content.define_world_object({key = "rack", kind = "container", name = "Rack"}))
local function denied(rules)
    local ok, err = inventory.set_rules(0x109, rules)
    assert(not ok and err.code == "denied" and string.find(err.message, "game.write", 1, true))
end
denied({})
denied(nil)
"#,
    );
    let fixture = WorldFixture::placing(0x109, CODEMOD_RUNTIME_FORM_BASE);
    let mut h = host();
    h.set_phase2c_host(RecordingPhase2cHost::new()).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut fixture.game())
        .unwrap();
}

#[test]
fn container_rules_reject_an_item_cloned_as_a_container() {
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    // The engine's clone keeps the source record's signature and data.
    let mut form = game.world.forms.bases[&fnv_sim::FormId(0x104)].clone();
    form.id = fnv_sim::FormId(CODEMOD_RUNTIME_FORM_BASE);
    let base = form.id;
    game.world.forms.upsert_runtime_base(form);
    let target = game.world.place(base, None, [0.0; 3], [0.0; 3], 1).unwrap();
    assert!(game.world.inspect_inventory(target).is_err());
    let dir = tempfile::tempdir().unwrap();
    let script = r#"
assert(content.define_world_object({key = "rack", kind = "container", name = "Rack", clone_from = 0x104}))
local ok, err = inventory.set_rules(TARGET_ID, {})
assert(not ok and err.code == "denied")
"#;
    let pkg = v04_package(
        dir.path(),
        "wrong-kind",
        r#""content.define", "game.write""#,
        &script.replace("TARGET_ID", &target.0.to_string()),
    );
    let mut h = host();
    h.set_phase2c_host(RecordingPhase2cHost::new()).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
}

#[test]
fn container_rule_write_limit_resets_each_callback() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = v04_package(
        dir.path(),
        "rack",
        r#""content.define", "game.write", "input.bind", "save""#,
        r#"
assert(content.define_world_object({key = "rack", kind = "container", name = "Rack"}))
function on_second_action(target)
    for i = 1, 31 do assert(inventory.set_rules(0x109, { max_weight = i })) end
    assert(inventory.set_rules(0x109, nil))
    local ok, err = inventory.set_rules(0x109, {})
    assert(not ok and err.code == "failed")
    storage.set("limited", tostring(target))
end
"#,
    );
    let fixture = WorldFixture::placing(0x109, CODEMOD_RUNTIME_FORM_BASE);
    let mut game = fixture.game();
    let recording = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&recording) as Arc<dyn Phase2cHost>)
        .unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    for target in 1..=2 {
        h.dispatch_second_action("rack", target, Some(&mut game));
        assert_eq!(
            h.snapshot()["rack"].storage["limited"],
            target.to_string().as_bytes()
        );
        let writes = recording
            .actions()
            .iter()
            .filter(|a| matches!(a, Phase2cAction::Command(Phase2cCommand::SetContainerRules { .. })))
            .count();
        assert_eq!(writes, 32 * target as usize);
    }
}

/// Code Mods 0.4 `second-action-v04` from Luau (#9732): a claim reaches the engine
/// bridge (set, replaced, taken back), bad words and a zero target are refused, and the
/// press of Ready Item reaches the claiming mod's `on_second_action`, and only that mod's.
#[test]
fn luau_v04_second_action_claim_and_press() {
    let script = r#"
function on_init()
    local ok, err = nvf.second_action_v04.set(0x501, "Light fire", "Craft")
    assert(ok and err == nil, "claim failed: " .. tostring(err and err.message))
    assert(nvf.second_action_v04.set(0x502, "Ring bell"))
    nvf.second_action_v04.clear()
    assert(nvf.second_action_v04.set(0x503, "Knock"))
    for _, bad in ipairs({ { 0, "Word" }, { 0x501, "" }, { 0x501, "two\nlines" }, { 0x501, string.rep("x", 49) }, { 0x501, "Word", "" } }) do
        local r, e = nvf.second_action_v04.set(bad[1], bad[2], bad[3])
        assert(r == nil and e.code == "invalid-arg", "a bad claim must be refused")
    end
end
function on_second_action(target)
    storage.set("pressed", tostring(target))
end
"#;
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = v04_package(dir_a.path(), "second-a", r#""input.bind", "save""#, script);
    let b = v04_package(dir_b.path(), "second-b", r#""input.bind", "save""#, "function on_second_action(target)\n    storage.set(\"pressed\", tostring(target))\nend\n");
    let world = WorldFixture::new();
    let mut game = world.game();
    let recording = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&recording) as Arc<dyn Phase2cHost>).unwrap();
    h.load_package_in_game(&a, dir_a.path(), None, &mut game).unwrap();
    h.load_package_in_game(&b, dir_b.path(), None, &mut game).unwrap();
    let claims: Vec<String> = normalize_commands(&recording.actions()).into_iter().filter(|c| c.starts_with("second-action")).collect();
    assert_eq!(
        claims,
        [
            "second-action:00000501:Light fire:Some(\"Craft\")",
            "second-action:00000502:Ring bell:None",
            "second-action:none",
            "second-action:00000503:Knock:None",
        ]
    );
    h.dispatch_second_action("second-a", 0x503, Some(&mut game));
    let snap = h.snapshot();
    assert_eq!(snap["second-a"].storage["pressed"], b"1283");
    assert!(!snap["second-b"].storage.contains_key("pressed"), "another mod is not told");
    // A mod that is not loaded: nothing happens.
    h.dispatch_second_action("no-such-mod", 0x503, Some(&mut game));
}

/// Without `input.bind` the second action is refused; without `game.read` the world
/// reads are. With `game.read` they answer lists, and refuse a bad radius or type.
#[test]
fn luau_v04_second_action_and_world_reads_need_their_permissions() {
    let script = r#"
function on_init()
    local ok, err = nvf.second_action_v04.set(0x501, "Light fire")
    storage.set("claim", ok and "taken" or tostring(err and err.code))
    local near, e1 = nvf.world_read_v04.refs_near(0x14, 500, { "LIGH", "MSTT" }, 8)
    storage.set("near", near and ("list:" .. tostring(#near)) or tostring(e1 and e1.code))
    local forms, e2 = nvf.world_read_v04.script_forms(0x00DEAD00)
    storage.set("forms", forms and ("list:" .. tostring(#forms)) or tostring(e2 and e2.code))
    local bad1, e3 = nvf.world_read_v04.refs_near(0x14, -1)
    local bad2, e4 = nvf.world_read_v04.refs_near(0x14, 10, { "TOOLONG" })
    local bad3, e5 = nvf.world_read_v04.refs_near(0, 10)
    storage.set("bad", tostring(e3 and e3.code) .. "," .. tostring(e4 and e4.code) .. "," .. tostring(e5 and e5.code))
end
"#;
    let run = |id: &str, permissions: &str| {
        let dir = tempfile::tempdir().unwrap();
        let pkg = v04_package(dir.path(), id, permissions, script);
        let world = WorldFixture::new();
        let mut game = world.game();
        let recording = RecordingPhase2cHost::new();
        let mut h = host();
        h.set_phase2c_host(Arc::clone(&recording) as Arc<dyn Phase2cHost>).unwrap();
        h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
        let storage = h.snapshot()[id].storage.clone();
        let text = |k: &str| String::from_utf8(storage[k].clone()).unwrap();
        (text("claim"), text("near"), text("forms"), text("bad"), normalize_commands(&recording.actions()))
    };
    let (claim, near, forms, bad, commands) = run("reads-none", r#""save""#);
    assert_eq!((claim.as_str(), near.as_str(), forms.as_str()), ("denied", "denied", "denied"));
    assert!(commands.iter().all(|c| !c.starts_with("second-action")));
    let _ = bad;
    let (claim, near, forms, bad, _) = run("reads-all", r#""game.read", "input.bind", "save""#);
    assert_eq!(claim, "taken");
    assert!(near.starts_with("list:"), "refs_near answers a list: {near}");
    assert_eq!(forms, "list:0", "a base with no script names nothing");
    assert_eq!(bad, "invalid-arg,invalid-arg,invalid-arg");
}

/// Code Mods 0.4 `lang-v04` from Luau (#6540): a mod's own words come in the chosen
/// language from its `assets/lang/<id>.toml`; a line it has no translation for, a
/// language it has no file for, and English all give the mod's own text. It needs no
/// permission.
#[test]
fn luau_v04_mod_words_follow_the_chosen_language() {
    let script = r#"
function on_init()
    storage.set("language", nvf.lang_v04.language())
    storage.set("known", nvf.lang_v04.translate("Light fire"))
    storage.set("unknown", nvf.lang_v04.translate("No such line"))
end
"#;
    let run = |language: Option<&str>| {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets/lang")).unwrap();
        fs::write(dir.path().join("assets/lang/de.toml"), "name = \"Deutsch\"\n[words]\n\"Light fire\" = \"Feuer anzünden\"\n").unwrap();
        fs::write(dir.path().join("assets/lang/it.toml"), "[words").unwrap();
        let pkg = v04_package(dir.path(), "lang-mod", r#""save""#, script);
        let world = WorldFixture::new();
        let mut game = world.game();
        let mut h = host();
        if let Some(language) = language {
            h.set_language(language);
        }
        h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
        let storage = h.snapshot()["lang-mod"].storage.clone();
        let text = |k: &str| String::from_utf8(storage[k].clone()).unwrap();
        (text("language"), text("known"), text("unknown"))
    };
    assert_eq!(run(None), ("en".into(), "Light fire".into(), "No such line".into()));
    assert_eq!(run(Some("de")), ("de".into(), "Feuer anzünden".into(), "No such line".into()));
    assert_eq!(run(Some("fr")), ("fr".into(), "Light fire".into(), "No such line".into()), "no file for French");
    assert_eq!(run(Some("it")).1, "Light fire", "a file that is not a words table is not read");
    assert_eq!(run(Some("../de")).0, "en", "an id that could not name a file is English");
}

/// Code Mods 0.4 `split-premades-v04` from Luau (#9735): a well-formed premade reaches
/// the engine bridge; one whose points do not add up, with a skill tagged twice, with
/// too few values, or with a name a save cannot carry is refused.
#[test]
fn luau_v04_premades_are_registered_only_when_well_formed() {
    let script = r#"
function on_init()
    local ok, err = nvf.split_premades_v04.register({ name = "Test One", special = { 5, 7, 5, 4, 5, 8, 6 }, tags = { 32, 34, 35 }, trait = "SomeTrait" })
    assert(ok and err == nil, "refused: " .. tostring(err and err.message))
    assert(nvf.split_premades_v04.register({ name = "Test-2", special = { 8, 5, 8, 3, 4, 6, 6 }, tags = { 32, 34, 36 } }))
    local bad = {
        { name = "Points", special = { 10, 10, 10, 10, 10, 10, 10 }, tags = { 32, 34, 35 } },
        { name = "Twice", special = { 5, 7, 5, 4, 5, 8, 6 }, tags = { 32, 32, 34 } },
        { name = "Short", special = { 5, 7, 5 }, tags = { 32, 34, 35 } },
        { name = "bad/name", special = { 5, 7, 5, 4, 5, 8, 6 }, tags = { 32, 34, 35 } },
        { name = "Trait", special = { 5, 7, 5, 4, 5, 8, 6 }, tags = { 32, 34, 35 }, trait = "not an id" },
    }
    for _, spec in ipairs(bad) do
        local r, e = nvf.split_premades_v04.register(spec)
        assert(r == nil and e.code == "invalid-arg", spec.name .. " must be refused")
    end
end
"#;
    let dir = tempfile::tempdir().unwrap();
    let pkg = v04_package(dir.path(), "premades-mod", r#""content.define""#, script);
    let world = WorldFixture::new();
    let mut game = world.game();
    let recording = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&recording) as Arc<dyn Phase2cHost>).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    assert!(h.gameplay_active("premades-mod"));
    let premades: Vec<String> = normalize_commands(&recording.actions()).into_iter().filter(|c| c.starts_with("premade:")).collect();
    assert_eq!(
        premades,
        [
            "premade:Test One:[5, 7, 5, 4, 5, 8, 6]:[32, 34, 35]:Some(\"SomeTrait\")",
            "premade:Test-2:[8, 5, 8, 3, 4, 6, 6]:[32, 34, 36]:None",
        ]
    );
}

/// Code Mods 0.4 `actor-control-v04` from Luau (#7405): the player can be knocked down
/// and held down; the hold is in the game and reaches the bridge (so it ends with the
/// mod); a reference that is no actor and a shove out of range are refused; without
/// `game.write` nothing happens.
#[test]
fn luau_v04_knock_down_and_hold_down() {
    let script = r#"
function on_init()
    local down, e1 = nvf.actor_control_v04.knock_down(0x14, { x = 0, y = -120, z = 60 })
    storage.set("down", down == nil and tostring(e1 and e1.code) or type(down))
    local held, e2 = nvf.actor_control_v04.set_held_down(0x14, true)
    storage.set("held", held and "yes" or tostring(e2 and e2.code))
    local _, e3 = nvf.actor_control_v04.knock_down(0x14, { x = 0, y = 0, z = 99999 })
    local _, e4 = nvf.actor_control_v04.knock_down(0x00DEAD00)
    local _, e5 = nvf.actor_control_v04.set_held_down(0x00DEAD00, true)
    storage.set("bad", tostring(e3 and e3.code) .. "," .. tostring(e4 and e4.code) .. "," .. tostring(e5 and e5.code))
end
"#;
    let run = |id: &str, permissions: &str| {
        let dir = tempfile::tempdir().unwrap();
        let pkg = v04_package(dir.path(), id, permissions, script);
        let world = WorldFixture::new();
        let mut game = world.game();
        let recording = RecordingPhase2cHost::new();
        let mut h = host();
        h.set_phase2c_host(Arc::clone(&recording) as Arc<dyn Phase2cHost>).unwrap();
        h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
        let storage = h.snapshot()[id].storage.clone();
        let text = |k: &str| String::from_utf8(storage[k].clone()).unwrap();
        let held_in_game = game.extra.get(&fnv_sim::FormId::PLAYER_REF).is_some_and(|e| e.set_unconscious());
        (text("down"), text("held"), text("bad"), held_in_game, normalize_commands(&recording.actions()))
    };
    let (down, held, bad, in_game, commands) = run("knock-yes", r#""game.write", "save""#);
    assert_eq!(down, "boolean", "knock-down answers whether it went down");
    assert_eq!(held, "yes");
    assert!(!in_game, "the call only records the hold: the bridge sets it, so one that traps holds no one");
    assert_eq!(bad, "invalid-arg,wrong-type,wrong-type");
    assert_eq!(commands.iter().filter(|c| c.starts_with("held-down")).collect::<Vec<_>>(), ["held-down:00000014:true"]);
    let (down, held, _, in_game, commands) = run("knock-no", r#""save""#);
    assert_eq!((down.as_str(), held.as_str(), in_game), ("denied", "denied", false));
    assert!(commands.iter().all(|c| !c.starts_with("held-down")));
}

/// The mod of the smoke scenario `codemod-v04-additions`: what its `on_init` registers
/// and claims is taken, a premade with the taken name is not, and the press reaches it.
#[test]
fn the_smoke_scenarios_mod_registers_and_claims() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/smoke/fixtures/codemod-v04-additions");
    let pkg = Package::open(&folder).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let recording = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&recording) as Arc<dyn Phase2cHost>).unwrap();
    h.set_language("de");
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    let commands = normalize_commands(&recording.actions());
    let of = |kind: &str| commands.iter().filter(|c| c.starts_with(kind)).count();
    assert_eq!((of("define:"), of("premade:"), of("revive-item:")), (1, 1, 1), "{commands:?}");
    assert!(commands.contains(&"second-action:000e9b02:Asche aufwirbeln:None".to_string()), "{commands:?}");
    h.dispatch_second_action("v04-additions", 0x000E_9B02, Some(&mut game));
    assert_eq!(h.snapshot()["v04-additions"].storage["pressed"], b"through", "its handler ran to the end");
}

/// Code Mods 0.4 `screen-v04` from Luau (#7405): the size the engine published, nothing
/// before there is a window, and nothing without `ui.overlay`.
#[test]
fn luau_v04_screen_size_needs_a_window_and_ui_overlay() {
    let script = r#"
function on_init()
    local s = nvf.screen_v04.size()
    storage.set("size", s and (tostring(s.width) .. "x" .. tostring(s.height)) or "none")
end
"#;
    let run = |id: &str, permissions: &str, size: Option<[f32; 2]>| {
        let dir = tempfile::tempdir().unwrap();
        let pkg = v04_package(dir.path(), id, permissions, script);
        let world = WorldFixture::new();
        let mut game = world.game();
        let hud = Arc::new(crate::phase2b1::RecordingPhase2b1Host::default());
        hud.set_screen_size(size);
        let mut h = host();
        h.set_phase2b1_host(Arc::clone(&hud) as Arc<dyn crate::phase2b1::Phase2b1Host>).unwrap();
        h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
        String::from_utf8(h.snapshot()[id].storage["size"].clone()).unwrap()
    };
    assert_eq!(run("screen-yes", r#""ui.overlay", "save""#, Some([1920.0, 1080.0])), "1920x1080");
    assert_eq!(run("screen-early", r#""ui.overlay", "save""#, None), "none");
    assert_eq!(run("screen-bad", r#""ui.overlay", "save""#, Some([0.0, f32::NAN])), "none");
    assert_eq!(run("screen-no", r#""save""#, Some([1920.0, 1080.0])), "none");
}
