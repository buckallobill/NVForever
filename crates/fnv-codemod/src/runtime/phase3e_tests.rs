//! API 0.3 Pillar 5 (Phase 3E) runtime verification:
//! 2-way `Rust == Luau` parity for `anim-ik` (`anim.rig`),
//! `api = "0.1"` / `api = "0.2"` non-leak in Luau, capability gating,
//! rig/layer quotas, `drain_finished_handles()` reclamation, prefix-scoped layer
//! clearing, `RetireReason::Restore` / `OwnerRetired` cleanup, trap rollback,
//! and strict Luau type & NaN checks.

use super::gameplay_tests::WorldFixture;
use super::*;
use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase3e::{Phase3eAction, Phase3eCommand, Phase3eHost};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::tempdir;

#[derive(Default)]
struct RecordingPhase3eHost {
    actions: Mutex<Vec<Phase3eAction>>,
    ik_layers: Mutex<BTreeSet<(String, String)>>,
    ragdoll_layers: Mutex<BTreeSet<(String, String)>>,
    finished: Mutex<Vec<(OwnerScope, HandleToken)>>,
}

impl RecordingPhase3eHost {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn commands(&self) -> Vec<Phase3eCommand> {
        self.actions
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                Phase3eAction::Command { command, .. } => Some(command.clone()),
                Phase3eAction::Scope(_) => None,
            })
            .collect()
    }

    fn snapshot(&self) -> Vec<Phase3eAction> {
        self.actions.lock().unwrap().clone()
    }

    fn push_finished(&self, owner: OwnerScope, token: HandleToken) {
        self.finished.lock().unwrap().push((owner, token));
    }
}

impl Phase3eHost for RecordingPhase3eHost {
    fn validate_chain_path(&self, _: &OwnerScope, path: &str, bones: &[String]) -> Result<(), String> {
        if path == "assets/rig.glb" && bones == ["Pin", "Tip"] {
            Ok(())
        } else {
            Err("unknown chain path".into())
        }
    }

    fn apply_actions(&self, actions: &[Phase3eAction]) {
        self.actions.lock().unwrap().extend_from_slice(actions);
        for action in actions {
            match action {
                Phase3eAction::Command { owner, command } => {
                    let m = owner.mod_id.to_string();
                    match command {
                        Phase3eCommand::SetIkTarget { layer, .. } => {
                            self.ik_layers
                                .lock()
                                .unwrap()
                                .insert((m, layer.as_str().to_owned()));
                        }
                        Phase3eCommand::ClearIkTarget { layer } => {
                            self.ik_layers
                                .lock()
                                .unwrap()
                                .remove(&(m, layer.as_str().to_owned()));
                        }
                        Phase3eCommand::ClearAllIkTargets => {
                            self.ik_layers.lock().unwrap().retain(|(o, _)| o != &m);
                        }
                        Phase3eCommand::SetActiveRagdoll { layer, .. } => {
                            self.ragdoll_layers
                                .lock()
                                .unwrap()
                                .insert((m, layer.as_str().to_owned()));
                        }
                        Phase3eCommand::ClearActiveRagdoll { layer } => {
                            self.ragdoll_layers
                                .lock()
                                .unwrap()
                                .remove(&(m, layer.as_str().to_owned()));
                        }
                        _ => {}
                    }
                }
                Phase3eAction::Scope(ScopeEvent::OwnerRetired { owner, .. }) => {
                    let m = owner.mod_id.to_string();
                    self.ik_layers.lock().unwrap().retain(|(o, _)| o != &m);
                    self.ragdoll_layers.lock().unwrap().retain(|(o, _)| o != &m);
                }
                Phase3eAction::Scope(_) => {}
            }
        }
    }

    fn ik_layer_count(&self, mod_id: &str) -> usize {
        self.ik_layers
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == mod_id)
            .count()
    }

    fn has_ik_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.ik_layers
            .lock()
            .unwrap()
            .contains(&(mod_id.to_owned(), layer.to_owned()))
    }

    fn ragdoll_layer_count(&self, mod_id: &str) -> usize {
        self.ragdoll_layers
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == mod_id)
            .count()
    }

    fn has_ragdoll_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.ragdoll_layers
            .lock()
            .unwrap()
            .contains(&(mod_id.to_owned(), layer.to_owned()))
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut *self.finished.lock().unwrap())
    }
}

#[derive(Clone, Copy)]
enum GuestKind {
    Rust,
    Luau,
}

fn write_p5_package(
    dir: &std::path::Path,
    id: &str,
    api: &str,
    perms: &str,
    kind: GuestKind,
    inline_source: Option<&str>,
) -> Package {
    let mod_dir = dir.join("CodeMods").join(id);
    std::fs::create_dir_all(&mod_dir).unwrap();
    let entry_line = match kind {
        GuestKind::Rust => {
            let fixture_wasm = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/rust-sdk-v03-p5/p5_fixture.wasm");
            let wasm = std::fs::read(&fixture_wasm).expect("p5_fixture.wasm must be built");
            std::fs::write(mod_dir.join("mod.wasm"), wasm).unwrap();
            r#"component = "mod.wasm""#
        }
        GuestKind::Luau => {
            std::fs::write(mod_dir.join("mod.luau"), inline_source.unwrap()).unwrap();
            "runtime = \"luau\"\nscripts = [\"mod.luau\"]"
        }
    };
    let manifest = format!(
        r#"
id = "{id}"
name = "P5 {id}"
version = "0.3.0"
api = "{api}"
{entry_line}
authors = ["Test"]
license = "MIT"
description = "Phase 3E anim-ik test"
permissions = [{perms}]
function-prefix = "P5_"
"#
    );
    std::fs::write(mod_dir.join("codemod.toml"), manifest).unwrap();
    Package::open(&mod_dir).unwrap()
}

fn run_pkg(
    tmp: &std::path::Path,
    pkg: Package,
) -> (Host, Arc<RecordingPhase3eHost>, WorldFixture) {
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let rec = RecordingPhase3eHost::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3e_host(Arc::clone(&rec) as Arc<dyn Phase3eHost>)
        .unwrap();
    host.load_package_in_game(&pkg, tmp, None, &mut game)
        .unwrap();
    (host, rec, fixture)
}

#[test]
fn wit_v03_mirror_is_byte_identical() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let schema = std::fs::read(manifest_dir.join("../../schemas/codemod/wit-v03/world.wit"))
        .expect("read schema wit-v03");
    let sdk = std::fs::read(manifest_dir.join("../nvforever-codemod/wit-v03/world.wit"))
        .expect("read sdk wit-v03");
    assert_eq!(schema, sdk, "wit-v03/world.wit SDK mirror must be byte-identical");
}

#[test]
fn two_way_rust_luau_parity() {
    let tmp = tempdir().unwrap();

    let rust_pkg = write_p5_package(
        tmp.path(),
        "p5-rust",
        "0.3",
        r#""anim.rig""#,
        GuestKind::Rust,
        None,
    );
    let (_, rec_rust, _) = run_pkg(tmp.path(), rust_pkg);
    let cmds_rust = rec_rust.commands();
    assert_eq!(cmds_rust.len(), 14, "expected 14 Phase3e commands from Rust fixture");

    let luau_code = r#"
function on_init()
    local rig, err = anim_ik.spawn_skinned_rig({
        asset_path = "assets/automaton.glb",
        pos = { x = 100.0, y = 200.0, z = 50.0 },
        rot = { x = 0.0, y = 0.0, z = 0.0, w = 1.0 },
        scale = 1.5,
        initial_clip = "idle_sway",
        looping = true,
        speed = 1.0,
    })
    assert(rig ~= nil, err and err.message or "spawn failed")
    assert(anim_ik.set_rig_transform(rig, { x = 105.0, y = 210.0, z = 55.0 }, { x = 0.0, y = 0.0, z = 0.0, w = 1.0 }, 1.75))
    assert(anim_ik.play_rig_clip(rig, "arm_wave", 0.65, 1.25, true, 0.25))
    assert(anim_ik.stop_rig_clip(rig, "idle_sway", 0.4))
    assert(anim_ik.set_rig_joint_override(rig, "Head", { x = 0.0, y = 15.0, z = 0.0 }, { x = 0.0, y = 1.0, z = 0.0 }, 0.8))
    assert(anim_ik.clear_rig_joint_override(rig, "Head"))
    assert(anim_ik.set_ik_target("rig_reach", {
        subject = { kind = "rig", handle = rig },
        solver = "two-bone",
        limb = "custom-chain",
        chain_bones = { "ShoulderR", "ElbowR", "HandR" },
        target_pos = { x = 120.0, y = 220.0, z = 90.0 },
        pole_vec = { x = 100.0, y = 190.0, z = 80.0 },
        weight = 0.9,
        iterations = 6,
    }))
    assert(anim_ik.set_ik_target("actor_look", {
        subject = { kind = "actor", id = 0x14 },
        solver = "fabrik",
        limb = "head-look",
        target_pos = { x = 150.0, y = 250.0, z = 100.0 },
        weight = 1.0,
        iterations = 8,
    }))
    assert(anim_ik.clear_ik_target("actor_look"))
    assert(anim_ik.set_active_ragdoll("flinch_upper", {
        actor = 0x14,
        bone_group = "upper-body",
        blend_weight = 0.75,
        stiffness = 55.0,
        damping = 7.5,
        max_angle_deg = 35.0,
    }))
    assert(anim_ik.impulse_active_ragdoll(0x14, "upper-body", { x = 200.0, y = -150.0, z = 40.0 }, 0.6))
    assert(anim_ik.clear_active_ragdoll("flinch_upper"))
    assert(anim_ik.clear_all_ik_targets())
    assert(anim_ik.destroy_skinned_rig(rig))
end
"#;
    let luau_pkg = write_p5_package(
        tmp.path(),
        "p5-luau",
        "0.3",
        r#""anim.rig""#,
        GuestKind::Luau,
        Some(luau_code),
    );
    let (_, rec_luau, _) = run_pkg(tmp.path(), luau_pkg);
    assert_eq!(cmds_rust, rec_luau.commands(), "Rust == Luau command parity");

}

#[test]
fn inherited_anim_ik_has_no_chain_or_joint_calls_before_v04() {
    for api in ["0.3", "0.3.1"] {
        let tmp = tempdir().unwrap();
        let pkg = write_p5_package(
            tmp.path(), "chains", api, r#""anim.rig""#, GuestKind::Luau,
            Some(r#"
function on_init()
    assert(type(anim_ik.spawn_skinned_rig) == "function")
    assert(anim_ik.spawn_nif_rig == nil)
    assert(anim_ik.set_rig_cutouts == nil)
    assert(anim_ik.set_rig_photo_cutouts == nil)
    assert(not rig_collision or (not rig_collision.enter_space and not rig_collision.drive_space
        and not rig_collision.space_state and not rig_collision.leave_space and not rig_collision.draw_walker))
    assert(anim_ik.set_rig_chain == nil)
    assert(anim_ik.drive_rig_chain == nil)
    assert(anim_ik.clear_rig_chain == nil)
    assert(anim_ik.set_rig_drawing == nil)
    assert(anim_ik.tie_rig_joint == nil)
    assert(anim_ik.untie_rig_joint == nil)
end
"#),
        );
        run_pkg(tmp.path(), pkg);
    }
}

#[test]
fn chain_calls_error_at_runtime_before_v04_and_succeed_at_v04() {
    // Same body for every api: spawn a rig, then call each chain function under pcall.
    const BODY: &str = r#"
function on_init()
    local r = assert(anim_ik.spawn_skinned_rig({asset_path="assets/rig.glb", pos={x=0,y=0,z=0}}))
    local s = {id="tail", bones={"Pin","Tip"}, stiffness=0.5, damping=6, drag=2, gravity=0.3, wind_scale=1}
    local ok, res = pcall(function() return anim_ik.set_rig_chain(r, s) end)
    CHECK_SET
    ok, res = pcall(function() return anim_ik.drive_rig_chain(r, "tail", {agitation=0.5}) end)
    CHECK_DRIVE
    ok, res = pcall(function() return anim_ik.clear_rig_chain(r, "tail") end)
    CHECK_CLEAR
end
"#;
    for api in ["0.3", "0.3.1"] {
        let tmp = tempdir().unwrap();
        let refused = r#"assert(ok == false and type(res) == "string")"#;
        let src = BODY
            .replace("CHECK_SET", refused)
            .replace("CHECK_DRIVE", refused)
            .replace("CHECK_CLEAR", refused);
        let pkg = write_p5_package(
            tmp.path(), "chains-old", api, r#""anim.rig""#, GuestKind::Luau, Some(&src),
        );
        let (_, rec, _) = run_pkg(tmp.path(), pkg);
        assert!(
            !rec.commands().iter().any(|c| matches!(c, Phase3eCommand::RigChain { .. })),
            "api {api}: a refused chain call must not record a command"
        );
    }
    let tmp = tempdir().unwrap();
    let accepted = "assert(ok == true and res)";
    let src = BODY
        .replace("CHECK_SET", accepted)
        .replace("CHECK_DRIVE", accepted)
        .replace("CHECK_CLEAR", accepted);
    let pkg = write_p5_package(
        tmp.path(), "chains-new", "0.4", r#""anim.rig""#, GuestKind::Luau, Some(&src),
    );
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    assert_eq!(
        rec.commands().iter().filter(|c| matches!(c, Phase3eCommand::RigChain { .. })).count(),
        3
    );
}

#[test]
fn component_importing_rig_chains_is_refused_before_v04() {
    // A component whose only import is the 0.4 rig-chains interface.
    let wasm = wat::parse_str(
        r#"(component (import "nvforever:api/rig-chains@0.4.0" (instance)))"#,
    )
    .unwrap();
    let manifest = |api: &str| {
        Manifest::parse(&format!(
            r#"
id = "chains-wasm"
name = "Chains Wasm"
version = "0.1.0"
api = "{api}"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "imports rig-chains"
permissions = ["anim.rig"]
function-prefix = "Chains_"
"#
        ))
        .unwrap()
    };
    for api in ["0.3", "0.3.1"] {
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let err = host
            .load(&manifest(api), &wasm)
            .err()
            .unwrap_or_else(|| panic!("api {api} must refuse a rig-chains import"));
        let msg = format!("{err:#}");
        assert!(
            msg.contains("rig-chains@0.4") && msg.contains("requires api = \"0.4\""),
            "api {api}: unexpected refusal: {msg}"
        );
        assert!(msg.contains(&format!("manifest declares api = \"{api}\"")), "{msg}");
    }
    // Control: at api 0.4 the import is not refused for its api (any other load
    // failure of this bare component, e.g. missing exports, is unrelated).
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    if let Some(err) = host.load(&manifest("0.4"), &wasm).err() {
        let msg = format!("{err:#}");
        assert!(!msg.contains("requires api"), "api 0.4 wrongly refused: {msg}");
    }
}

#[test]
fn rig_chains_are_validated_in_spawn_transaction() {
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(tmp.path(), "chains", "0.4", r#""anim.rig""#, GuestKind::Luau,
        Some(r#"
function on_init()
    local r = assert(anim_ik.spawn_skinned_rig({asset_path="assets/rig.glb", pos={x=0,y=0,z=0}}))
    local s = {id="tail", bones={"Pin","tip"}, stiffness=0.5, damping=6, drag=2, gravity=0.3, wind_scale=1}
    local ok, err = anim_ik.set_rig_chain(r, s)
    assert(ok == nil and err ~= nil)
    s.bones[2] = "Tip"
    assert(anim_ik.set_rig_chain(r, s))
    assert(anim_ik.drive_rig_chain(r, "tail", {agitation=0.5}))
    assert(anim_ik.clear_rig_chain(r, "tail"))
    assert(not anim_ik.drive_rig_chain(r, "tail", {}))
end
"#));
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    assert_eq!(rec.commands().iter().filter(|c| matches!(c, Phase3eCommand::RigChain { .. })).count(), 3);
}

#[test]
fn component_importing_rig_joints_is_refused_before_v04() {
    // A component whose only import is the 0.4 rig-joints interface.
    let wasm = wat::parse_str(
        r#"(component (import "nvforever:api/rig-joints@0.4.0" (instance)))"#,
    )
    .unwrap();
    let manifest = |api: &str| {
        Manifest::parse(&format!(
            r#"
id = "chains-wasm"
name = "Chains Wasm"
version = "0.1.0"
api = "{api}"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "imports rig-joints"
permissions = ["anim.rig"]
function-prefix = "Chains_"
"#
        ))
        .unwrap()
    };
    for api in ["0.3", "0.3.1"] {
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let err = host
            .load(&manifest(api), &wasm)
            .err()
            .unwrap_or_else(|| panic!("api {api} must refuse a rig-joints import"));
        let msg = format!("{err:#}");
        assert!(
            msg.contains("rig-joints@0.4") && msg.contains("requires api = \"0.4\""),
            "api {api}: unexpected refusal: {msg}"
        );
        assert!(msg.contains(&format!("manifest declares api = \"{api}\"")), "{msg}");
    }
    // Control: at api 0.4 the import is not refused for its api (any other load
    // failure of this bare component, e.g. missing exports, is unrelated).
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    if let Some(err) = host.load(&manifest("0.4"), &wasm).err() {
        let msg = format!("{err:#}");
        assert!(!msg.contains("requires api"), "api 0.4 wrongly refused: {msg}");
    }
}

#[test]
fn nif_spawn_uses_the_same_owned_token_and_refuses_bad_inputs_before_minting() {
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(tmp.path(), "rigid", "0.4", r#""anim.rig""#, GuestKind::Luau,
        Some(r#"
function on_init()
    local zero = {x=0,y=0,z=0}
    local function rejected(path, joints, scale)
        local h, err = anim_ik.spawn_nif_rig({asset_path=path, joints=joints, pos=zero, scale=scale})
        assert(h == nil and err and err.message)
    end
    for _,path in ipairs({"../x.nif","assets/../x.nif","meshes/./x.nif","meshes//x.nif","/meshes/x.nif",
        "C:/x.nif","assets/x.nif:other.nif","meshes\\x.nif","textures/x.nif","meshes/x.glb"}) do
        rejected(path)
    end
    rejected("meshes/a.nif", {"Arm","arm"})
    rejected("meshes/a.nif", {""})
    rejected("meshes/a.nif", nil, 0)
    local many = {}
    for i=1,129 do many[i]="J"..i end
    rejected("meshes/a.nif", many)
    local r = assert(anim_ik.spawn_nif_rig({
        asset_path="meshes/demo.nif", root_node="Body", joints={"Arm"}, pos=zero,
    }))
    assert(anim_ik.set_rig_transform(r,zero,{x=0,y=0,z=0,w=1},1))
    assert(anim_ik.set_rig_joint_override(r,"Arm",{x=0,y=0,z=10},zero,1))
    assert(anim_ik.tie_rig_joint(r,"Arm",{actor=0x14,bone="Hand"}))
    assert(anim_ik.destroy_skinned_rig(r))
    assert(anim_ik.spawn_nif_rig({asset_path="assets/room.nif",pos=zero}))
end
"#));
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    let cmds = rec.commands();
    let [Phase3eCommand::SpawnSkinnedRig { token, spec, nif: Some(nif) },
         Phase3eCommand::SetRigTransform { token: moved, .. },
         Phase3eCommand::SetRigJointOverride { token: posed, .. },
         Phase3eCommand::TieRigJoint { token: tied, .. },
         Phase3eCommand::DestroySkinnedRig { token: gone },
         Phase3eCommand::SpawnSkinnedRig { spec: room, nif: Some(private), .. }] = cmds.as_slice()
    else { panic!("{cmds:?}") };
    assert!([moved, posed, tied, gone].iter().all(|&t| t == token));
    assert_eq!(spec.asset_path, "meshes/demo.nif");
    assert_eq!(nif.root_node.as_deref(), Some("Body"));
    assert_eq!(nif.joints.as_ref().unwrap(), &["Arm"]);
    assert_eq!(room.asset_path, "assets/room.nif");
    assert!(private.root_node.is_none() && private.joints.is_none());
}

#[test]
fn nif_needs_anim_rig() {
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(tmp.path(), "rigid", "0.4", "", GuestKind::Luau, Some(r#"
function on_init()
    local h, e = anim_ik.spawn_nif_rig({asset_path="meshes/demo.nif", pos={x=0,y=0,z=0}})
    assert(h == nil and e.code == "denied")
end
"#));
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    assert!(rec.commands().is_empty());
}

#[test]
fn cutouts_require_a_live_owned_rig_and_bounded_dense_boxes() {
    use crate::phase3e::{RigCutout, validate_cutouts};
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(tmp.path(), "openings", "0.4", r#""anim.rig""#, GuestKind::Luau,
        Some(r#"
function on_init()
    local p = {x=0,y=0,z=0}
    local r = assert(anim_ik.spawn_nif_rig({asset_path="meshes/panel.nif", pos=p}))
    local b = {center=p,half_extents={x=2,y=3,z=4}}
    assert(not anim_ik.set_rig_cutouts(r,"",{b}))
    assert(not anim_ik.set_rig_cutouts(r,"Panel",{b,b,b,b,b}))
    assert(not anim_ik.set_rig_cutouts(r,"Panel",{{center=p,half_extents=p}}))
    assert(not pcall(function() anim_ik.set_rig_cutouts(r,"Panel",{bad=b}) end))
    assert(anim_ik.set_rig_cutouts(r,"Panel",{b}))
    assert(anim_ik.set_rig_cutouts(r,"Panel",{}))
    assert(anim_ik.destroy_skinned_rig(r))
    assert(not anim_ik.set_rig_cutouts(r,"Panel",{b}))
end
"#));
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    let commands = rec.commands();
    let [Phase3eCommand::SpawnSkinnedRig { token, .. },
         Phase3eCommand::SetRigCutouts { token: cut, joint, volumes },
         Phase3eCommand::SetRigCutouts { token: clear, volumes: empty, .. },
         Phase3eCommand::DestroySkinnedRig { .. }] = commands.as_slice()
    else { panic!("{commands:?}") };
    assert!(token == cut && token == clear && joint == "Panel" && empty.is_empty());
    let b = RigCutout { center: [0.; 3], half_extents: [2., 3., 4.] };
    assert_eq!(volumes.as_slice(), &[b]);
    assert!(validate_cutouts(&[b; 4]).is_ok());
    for invalid in [f32::NAN, f32::INFINITY, -1., 0., 8193.] {
        assert!(validate_cutouts(&[RigCutout { half_extents: [invalid; 3], ..b }]).is_err());
    }
    assert!(validate_cutouts(&[RigCutout { center: [f32::NAN; 3], ..b }]).is_err());
}

#[test]
fn photo_cutouts_validate_the_owned_rig_and_stage_separately_from_normal_cutouts() {
    use crate::phase3e::RigCutout;
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(tmp.path(), "photo-openings", "0.4", r#""anim.rig""#, GuestKind::Luau,
        Some(r#"
function on_init()
    local p = {x=0,y=0,z=0}
    local r = assert(anim_ik.spawn_nif_rig({asset_path="meshes/panel.nif", pos=p}))
    local b = {center=p,half_extents={x=2,y=3,z=4}}
    local set = anim_ik.set_rig_photo_cutouts
    assert(not set(r,"",{b}))
    assert(not set(r,"Panel",{b,b,b,b,b}))
    assert(not set(r,"Panel",{{center=p,half_extents=p}}))
    assert(not pcall(function() set(r,"Panel",{[2]=b}) end))
    assert(set(r,"Panel",{b,b,b,b}))
    assert(anim_ik.set_rig_cutouts(r,"Door",{b}))
    assert(set(r,"Panel",{}))
    assert(anim_ik.destroy_skinned_rig(r))
    assert(not set(r,"Panel",{b}))
end
"#));
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    let commands = rec.commands();
    let [Phase3eCommand::SpawnSkinnedRig { token, .. },
         Phase3eCommand::SetRigPhotoCutouts { token: cut, joint, volumes },
         Phase3eCommand::SetRigCutouts { joint: normal, .. },
         Phase3eCommand::SetRigPhotoCutouts { token: clear, volumes: empty, .. },
         Phase3eCommand::DestroySkinnedRig { .. }] = commands.as_slice()
    else { panic!("{commands:?}") };
    assert!(token == cut && token == clear && joint == "Panel" && normal == "Door" && empty.is_empty());
    assert_eq!(volumes.as_slice(), &[RigCutout { center: [0.; 3], half_extents: [2., 3., 4.] }; 4]);
}

#[test]
fn a_rigs_drawing_and_ties_reach_the_engine_as_asked() {
    use crate::phase3e::{JointTie, RigDrawing};
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(tmp.path(), "ties", "0.4", r#""anim.rig""#, GuestKind::Luau,
        Some(r#"
function on_init()
    local r = assert(anim_ik.spawn_skinned_rig({asset_path="assets/rig.glb", pos={x=0,y=0,z=0}}))
    assert(anim_ik.set_rig_drawing(r, "between"))
    assert(not pcall(function() return anim_ik.set_rig_drawing(r, "behind") end))
    assert(anim_ik.tie_rig_joint(r, "Pin", {actor=0x14, bone="Bip01 R Hand"}))
    assert(anim_ik.tie_rig_joint(r, "Pin", {
        actor=0x14, bone="Bip01 R Hand", first_person=true, pos={x=1,y=2,z=3},
        rot={x=0,y=0,z=0,w=2}, follow={"Mid","Tip"}, weight=0.5,
    }))
    -- Named twice, itself, too heavy, no bone: each refused.
    local function refused(t) local ok, err = anim_ik.tie_rig_joint(r, "Pin", t) assert(ok == nil and err ~= nil) end
    refused({actor=0x14, bone="Hand", follow={"Tip","tip"}})
    refused({actor=0x14, bone="Hand", follow={"Pin"}})
    refused({actor=0x14, bone="Hand", weight=1.5})
    refused({actor=0x14, bone=""})
    local many = {}
    for i = 1, 65 do many[i] = "R" .. i end
    refused({actor=0x14, bone="Hand", follow=many})
    assert(anim_ik.untie_rig_joint(r, "Pin"))
end
"#));
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    let commands = rec.commands();
    let Some(Phase3eCommand::SpawnSkinnedRig { token, .. }) = commands.first() else { panic!("{commands:?}") };
    let (token, joint) = (*token, "Pin".to_string());
    let plain = JointTie {
        actor: 0x14, bone: "Bip01 R Hand".into(), first_person: None, pos: [0.0; 3], rot: None, follow: Vec::new(), weight: 1.0,
    };
    let full = JointTie {
        first_person: Some(true), pos: [1.0, 2.0, 3.0], rot: Some([0.0, 0.0, 0.0, 1.0]),
        follow: vec!["Mid".into(), "Tip".into()], weight: 0.5, ..plain.clone()
    };
    assert_eq!(commands[1..], [
        Phase3eCommand::SetRigDrawing { token, drawing: RigDrawing::Between },
        Phase3eCommand::TieRigJoint { token, joint: joint.clone(), tie: Some(plain) },
        Phase3eCommand::TieRigJoint { token, joint: joint.clone(), tie: Some(full) },
        Phase3eCommand::TieRigJoint { token, joint, tie: None },
    ]);
}

#[test]
fn a_rig_is_struck_as_the_material_its_mod_names() {
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(tmp.path(), "struck", "0.4", r#""anim.rig""#, GuestKind::Luau,
        Some(r#"
function on_init()
    local r = assert(anim_ik.spawn_skinned_rig({asset_path="assets/rig.glb", pos={x=0,y=0,z=0}}))
    assert(anim_ik.set_rig_hit_material(r, "organic"))
    local ok, err = anim_ik.set_rig_hit_material(r, "leather")
    assert(ok == nil and err.message:find("leather") and err.message:find("cloth"))
    assert(anim_ik.set_rig_hit_material(r))
end
"#));
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    let commands = rec.commands();
    let Some(Phase3eCommand::SpawnSkinnedRig { token, .. }) = commands.first() else { panic!("{commands:?}") };
    let token = *token;
    assert_eq!(commands[1..], [
        Phase3eCommand::SetRigHitMaterial { token, material: Some("organic") },
        Phase3eCommand::SetRigHitMaterial { token, material: None },
    ]);
}

#[test]
fn the_held_rope_example_loads() {
    let tmp = tempdir().unwrap();
    let source = include_str!("../../../../examples/codemods/held-rope/main.luau");
    let pkg = write_p5_package(tmp.path(), "held-rope", "0.4", r#""events", "input.bind", "anim.rig""#, GuestKind::Luau, Some(source));
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    assert!(rec.commands().is_empty(), "nothing is spawned before the key is pressed");
}

#[test]
fn v01_and_v02_mods_cannot_access_anim_ik_in_luau() {
    let tmp = tempdir().unwrap();
    for api in ["0.1", "0.2"] {
        let luau = write_p5_package(
            tmp.path(),
            &format!("no-leak-luau-{}", api.replace('.', "")),
            api,
            "",
            GuestKind::Luau,
            Some("function on_init() assert(anim_ik == nil, 'anim_ik leaked to older api') end"),
        );
        let (_, rec, _) = run_pkg(tmp.path(), luau);
        assert!(rec.commands().is_empty());

    }
}

#[test]
fn capability_gating_denies_mod_without_anim_rig() {
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(
        tmp.path(),
        "no-cap-p5",
        "0.3",
        "",
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    local h, err = anim_ik.spawn_skinned_rig({
        asset_path = "assets/a.glb",
        pos = { x = 0, y = 0, z = 0 },
    })
    assert(h == nil and err ~= nil and err.code == "denied", "expected denied")
end
"#,
        ),
    );
    let (_, rec, _) = run_pkg(tmp.path(), pkg);
    assert!(rec.commands().is_empty());
}

#[test]
fn prefix_scoped_layer_clearing_and_restore_retire() {
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(
        tmp.path(),
        "p5-layers",
        "0.3",
        r#""anim.rig""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    assert(anim_ik.set_ik_target("shared", {
        subject = { kind = "actor", id = 0x14 },
        solver = "two-bone",
        limb = "right-arm",
        target_pos = { x = 10, y = 20, z = 30 },
    }))
    assert(anim_ik.set_active_ragdoll("shared", {
        actor = 0x14,
        bone_group = "torso",
        blend_weight = 0.5,
        stiffness = 40.0,
        damping = 6.0,
        max_angle_deg = 30.0,
    }))
    -- Clearing IK layer "shared" must NOT clear ragdoll layer "shared".
    assert(anim_ik.clear_ik_target("shared"))
end
"#,
        ),
    );
    let (mut host, rec, _fixture) = run_pkg(tmp.path(), pkg);
    assert!(!rec.has_ik_layer("p5-layers", "shared"));
    assert!(rec.has_ragdoll_layer("p5-layers", "shared"));

    // Restore must emit OwnerRetired and clear remaining ragdoll layer.
    host.restore(Default::default()).unwrap();
    assert!(!rec.has_ragdoll_layer("p5-layers", "shared"));
    assert!(rec
        .snapshot()
        .iter()
        .any(|a| matches!(a, Phase3eAction::Scope(ScopeEvent::OwnerRetired { .. }))));
}

#[test]
fn rig_quota_and_finished_handle_reclamation() {
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(
        tmp.path(),
        "p5-quota",
        "0.3",
        r#""anim.rig", "events""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    events_v03.subscribe("portal-traversed")
    for i = 1, 16 do
        local h, err = anim_ik.spawn_skinned_rig({
            asset_path = "assets/a.glb",
            pos = { x = i, y = 0, z = 0 },
        })
        assert(h ~= nil, err and err.message or "spawn failed")
    end
    local h17, err17 = anim_ik.spawn_skinned_rig({
        asset_path = "assets/a.glb",
        pos = { x = 17, y = 0, z = 0 },
    })
    assert(h17 == nil and err17 ~= nil and err17.code == "failed", "17th rig must fail quota")
end
function on_event_v03(ev)
    if ev.kind == "portal-traversed" then
        local h, err = anim_ik.spawn_skinned_rig({
            asset_path = "assets/a.glb",
            pos = { x = 99, y = 0, z = 0 },
        })
        assert(h ~= nil, err and err.message or "reclaimed slot should allow spawn")
    end
end
"#,
        ),
    );
    let (mut host, rec, fixture) = run_pkg(tmp.path(), pkg);
    assert_eq!(rec.commands().len(), 16);
    let (owner, first_tok) = match &rec.snapshot()[0] {
        Phase3eAction::Command {
            owner,
            command: Phase3eCommand::SpawnSkinnedRig { token, .. },
        } => (owner.clone(), *token),
        other => panic!("unexpected first action: {other:?}"),
    };
    rec.push_finished(owner, first_tok);
    let mut game = fixture.game();
    host.begin_frame(GameTime {
        frame: 1,
        ..GameTime::default()
    });
    host.dispatch_event_v03(
        Some(&mut game),
        crate::phase3a::EventV03::PortalTraversed { target_mod_id: None, portal_handle: 1, actor: 1, dst_cell: None },
    );
    assert_eq!(rec.commands().len(), 17, "reclaimed slot should allow 17th spawn");
}

#[test]
fn trap_rolls_back_staged_phase3e_commands() {
    let tmp = tempdir().unwrap();
    let pkg = write_p5_package(
        tmp.path(),
        "p5-trap",
        "0.3",
        r#""anim.rig""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    assert(anim_ik.spawn_skinned_rig({
        asset_path = "assets/a.glb",
        pos = { x = 1, y = 2, z = 3 },
    }))
    error("boom after spawn")
end
"#,
        ),
    );
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let rec = RecordingPhase3eHost::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3e_host(Arc::clone(&rec) as Arc<dyn Phase3eHost>)
        .unwrap();
    let _ = host.load_package_in_game(&pkg, tmp.path(), None, &mut game);
    assert!(
        rec.commands().is_empty(),
        "trapped on_init must roll back staged Phase3e commands"
    );
}

#[test]
fn strict_luau_type_and_nan_checks() {
    let tmp = tempdir().unwrap();
    let luau = write_p5_package(
        tmp.path(),
        "p5-strict-luau",
        "0.3",
        r#""anim.rig""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    local ok1 = pcall(function()
        anim_ik.set_ik_target("bad", {
            subject = { kind = "actor", id = 0x14 },
            solver = "bogus",
            limb = "right-arm",
            target_pos = { x = 0, y = 0, z = 0 },
        })
    end)
    assert(not ok1, "invalid solver must raise")
    local ok2 = pcall(function()
        anim_ik.set_ik_target("bad2", {
            subject = { kind = "actor", id = 0x14 },
            solver = "fabrik",
            limb = "custom-chain",
            chain_bones = "not-a-table",
            target_pos = { x = 0, y = 0, z = 0 },
        })
    end)
    assert(not ok2, "non-table chain_bones must raise")
    local ok3 = pcall(function()
        anim_ik.spawn_skinned_rig({
            asset_path = "assets/a.glb",
            pos = { x = 0/0, y = 0, z = 0 },
        })
    end)
    assert(not ok3, "NaN pos must raise")
    local ok4 = pcall(function()
        anim_ik.impulse_active_ragdoll(0x14, "bogus-group", { x = 1, y = 0, z = 0 }, 0.5)
    end)
    assert(not ok4, "bogus bone group must raise")
end
"#,
        ),
    );
    let (_, rec_l, _) = run_pkg(tmp.path(), luau);
    assert!(rec_l.commands().is_empty());

}
