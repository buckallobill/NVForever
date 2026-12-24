//! The Luau `surface` table against a real [`SurfaceStore`]: what a mod writes is what the
//! store holds, and each mistake is an error the mod can read.

use super::{gameplay_tests::WorldFixture, tests::host, *};
use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2d::{Phase2dAction, Phase2dCommand, Phase2dHost, VehicleState};
use crate::surface::store::{Place, SurfaceStore};
use crate::surface::{Background, Blend, Ground, Mask, SurfaceError, SurfaceErrorKind, SurfaceKey, SurfaceOp, SurfaceState, SurfaceTarget};
use std::fs;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const ID: &str = "surface-sample";

#[derive(Default)]
struct StoreHost(Mutex<SurfaceStore>);

impl StoreHost {
    fn lock(&self) -> MutexGuard<'_, SurfaceStore> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn key(id: &str) -> SurfaceKey {
    SurfaceKey::Object(ID.into(), id.into())
}

/// One persistent object, "one"; every handle is a plain one.
fn place(store: &SurfaceStore, target: &SurfaceTarget) -> Result<Place, SurfaceError> {
    match target {
        SurfaceTarget::Handle(token) => Ok(store.place(*token, None)),
        SurfaceTarget::Persist(id) if id == "one" => Ok(Place::Key(key(id))),
        SurfaceTarget::Persist(_) => Err(SurfaceError::new(SurfaceErrorKind::NotFound, "no such object")),
        _ => Err(SurfaceError::new(SurfaceErrorKind::Unavailable, "reserved")),
    }
}

impl Phase2dHost for StoreHost {
    fn check_surface(&self, owner: &OwnerScope, target: &SurfaceTarget, _: bool, staged: &[SurfaceOp], op: &SurfaceOp) -> Result<Option<u32>, SurfaceError> {
        let mut store = self.lock();
        let place = place(&store, target)?;
        store.check(owner, &place, staged, op)
    }

    fn surface_state(&self, _: &OwnerScope, target: &SurfaceTarget) -> Result<Option<Arc<SurfaceState>>, SurfaceError> {
        let store = self.lock();
        Ok(store.get(&place(&store, target)?).cloned())
    }

    fn apply_actions(&self, actions: &[Phase2dAction]) {
        for action in actions {
            if let Phase2dAction::Command { owner, command: Phase2dCommand::Surface { target, op } } = action {
                let mut store = self.lock();
                let place = place(&store, target).unwrap();
                store.write(owner, place, op.clone());
            }
        }
    }

    fn get_vehicle_state(&self, _: &OwnerScope, _: HandleToken) -> Result<VehicleState, String> {
        Err("none here".into())
    }

    fn validate_mount(&self, _: &OwnerScope, _: HandleToken, _: u32, _: u32) -> Result<(), String> {
        Err("none here".into())
    }
}

fn run(permission: &str, script: &str) -> Result<Arc<StoreHost>, String> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("codemod.toml"), format!(r#"id = "{ID}"
name = "Surface sample"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Write surface states"
permissions = ["{permission}"]
script-permissions = ["{permission}"]
function-prefix = "SurfaceSample_"
"#)).unwrap();
    fs::write(root.join("main.luau"), script).unwrap();
    let pkg = Package::open(root).map_err(|e| format!("{e:#}"))?;
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut h = host();
    let store = Arc::new(StoreHost::default());
    h.set_phase2d_host(store.clone()).unwrap();
    h.load_package_in_game(&pkg, root, None, &mut game).map_err(|e| format!("{e:#}"))?;
    Ok(store)
}

#[test]
fn a_mod_draws_wipes_and_marks_in_one_call() {
    let store = run("render.material", r#"
function on_init()
    assert(surface.set("one", { materials = { skin = {
        base_map = "assets/base.png", base_color = {0.5, 0.4, 0.3}, roughness = 0.8,
        layers = {
            { name = "low", mask = { height = {0.2, 1.5} }, color = {r=0.1, g=0.2, b=0.3}, wipe = 2 },
            { name = "all", blend = "multiply", strength = 0.5,
              mask = { map = "assets/mask.png", channel = 4, uv = 1 },
              tile = { color = "assets/tile.png", size = 0.25 } },
        } } } }))
    assert(surface.set("one", { layers = { all = 0.75, low = { cutoff = 0.2, color = {0.3, 0.2, 0.1}, roughness = 0.9 } } }))
    assert(surface.wipe("one", { layers = {"all"}, amount = 0.25 }))
    local spec = { sheet = "assets/marks.png", grid = {4, 2}, cell = {4, 1}, at = {1, 2, 3}, normal = {0, 0, 2},
        space = "rest", size = 0.1 }
    local first = assert(surface.add("one", spec))
    local second = assert(surface.add("one", spec))
    assert(second == first + 1, "marks made in one call have their own ids")
    assert(surface.set_mark("one", second, { size = 0.2 }))
    assert(surface.remove("one", first))
    spec.part, spec.normal_map, spec.orm = "lid", "assets/relief.png", "assets/orm.png"
    assert(surface.add("one", spec))
    assert(surface.add("one", spec))
    assert(surface.remove("one", { part = "lid" }))
    spec.part = "body"
    assert(surface.add("one", spec))
    local away = { sheet = "assets/marks.png", at = {1, 2, 3}, normal = {0, 0, 0}, space = "rest", size = 0.1 }
    local none, err = surface.add("one", away)
    assert(none == nil and err.code == "invalid-arg", "a normal without a direction")
    away.space = "world"
    none, err = surface.add("one", away)
    assert(none == nil and err.code == "invalid-arg", "nor in the world")
    local sign = { sheet = "textures/signs/a.dds", area = {0.1, 0.2, 0.6, 0.9}, background = "dark", tint = {0.5, 0.4, 0.3},
        painted = true, at = {1, 2, 3}, normal = {0, 0, 1}, space = "rest", size = 0.5, part = "lid" }
    assert(surface.add("one", sign))
    sign.background, sign.tint = { of = {1, 0, 0}, high = 0.5 }, nil
    sign.brightness = 1.4
    assert(surface.add("one", sign))
    sign.sheet = "textures/../a.dds"
    assert(not surface.add("one", sign))
end
"#).unwrap();
    let store = store.lock();
    let state = store.get(&Place::Key(key("one"))).unwrap();
    let skin = &state.materials["skin"];
    assert_eq!(skin.base_map.as_deref(), Some("assets/base.png"));
    assert_eq!((skin.base_color, skin.roughness), (Some([0.5, 0.4, 0.3]), Some(0.8)));
    let (low, all) = (&skin.layers[0], &skin.layers[1]);
    assert_eq!((low.mask.clone(), low.wipe, low.strength), (Mask::Height { low: 0.2, high: 1.5 }, Some(1), 1.0));
    assert_eq!((low.color, low.roughness), ([0.3, 0.2, 0.1], Some(0.9)));
    assert_eq!((low.cover, low.cutoff, low.softness, low.edge_detail), (1.0, 0.2, 1.0, 0.0));
    assert_eq!(all.mask, Mask::Map { map: "assets/mask.png".into(), channel: 3, uv: 1 });
    assert_eq!((all.blend, all.strength), (Blend::Multiply, 0.5));
    assert_eq!(all.tile.as_ref().unwrap().size, 0.25);
    let [mark, body, sign, on_red] = state.marks.as_slice() else { panic!("four marks are left: {:?}", state.marks) };
    assert_eq!((sign.sheet.as_str(), sign.area, sign.tint, sign.painted), ("textures/signs/a.dds", Some([0.1, 0.2, 0.6, 0.9]), Some([0.5, 0.4, 0.3]), true));
    assert_eq!(sign.background, Some(Background { of: Ground::Dark, low: 0.3, high: 0.45 }));
    assert_eq!(on_red.background, Some(Background { of: Ground::Color([1.0, 0.0, 0.0]), low: 0.12, high: 0.5 }));
    assert_eq!((sign.brightness, on_red.brightness), (1.0, 1.4));
    assert_eq!((mark.background.is_none(), mark.painted), (true, false));
    assert_eq!((body.parts.as_slice(), body.normal_map.as_deref(), body.orm.as_deref()),
        (["body".to_owned()].as_slice(), Some("assets/relief.png"), Some("assets/orm.png")));
    assert_eq!((mark.id, mark.cell, mark.size, mark.normal), (2, [3, 0], 0.2, [0.0, 0.0, 1.0]));
}

#[test]
fn a_handle_has_a_look_and_can_show_another_objects() {
    let store = run(r#"render.material", "anim.rig"#, r#"
function on_init()
    local zero = {x=0, y=0, z=0}
    local rig = assert(anim_ik.spawn_skinned_rig({ asset_path="assets/thing.glb", pos=zero,
        rot={x=0,y=0,z=0,w=1}, scale=1, speed=1, looping=true }))
    assert(surface.set(rig, { materials = { skin = { layers = { { name = "own" } } } } }))
    assert(surface.set("one", { materials = { skin = { layers = { { name = "shared" } } } } }))
    assert(surface.mirror(rig, "one"))
end
"#).unwrap();
    let store = store.lock();
    assert!(store.get(&Place::Key(key("one"))).is_some());
    assert_eq!(store.own().len(), 1);
}

#[test]
fn mistakes_are_errors_and_leave_nothing() {
    let store = run("render.material", r#"
local function code(ok, err)
    assert(ok == nil, "expected an error")
    return err.code
end
function on_init()
    assert(code(surface.set("two", {})) == "not-found")
    assert(code(surface.set({ reference = 5 }, {})) == "failed")
    assert(code(surface.set({ item = 5 }, {})) == "failed")
    assert(code(surface.wipe("one", { layers = {"none"}, amount = 1 })) == "not-found")
    assert(code(surface.set("one", { materials = { skin = { layers = { { name = "a", strength = 2 } } } } })) == "invalid-arg")
    assert(code(surface.set("one", { materials = { skin = { color_map = "../outside.png" } } })) == "invalid-arg")
    assert(code(surface.remove("one", 9)) == "not-found")
    assert(not pcall(surface.set, "one", { materials = { skin = { layers = { { name = "a", wipe = 0 } } } } }))
    assert(not pcall(surface.wipe, "one", { layers = {"a"} }), "no amount")
    local info = assert(surface.list("one"))
    assert(#info.layers == 0 and #info.marks == 0)
end
"#).unwrap();
    assert!(store.lock().get(&Place::Key(key("one"))).is_none());
}

#[test]
fn the_material_permission_is_needed() {
    let store = run("anim.rig", r#"
local function denied(what, ok, err)
    assert(ok == nil and err.code == "denied", what)
end
function on_init()
    local rig = assert(anim_ik.spawn_skinned_rig({ asset_path="assets/thing.glb", pos={x=0, y=0, z=0},
        rot={x=0,y=0,z=0,w=1}, scale=1, speed=1, looping=true }))
    for _, of in {"one", rig} do
        denied("set", surface.set(of, { materials = { skin = { layers = { { name = "own" } } } } }))
        denied("wipe", surface.wipe(of, { layers = {"own"}, amount = 1 }))
        denied("add", surface.add(of, { sheet = "assets/marks.png", at = {1, 2, 3}, normal = {0, 0, 1}, space = "rest", size = 0.1 }))
        denied("set_mark", surface.set_mark(of, 1, { size = 0.2 }))
        denied("remove", surface.remove(of, "all"))
        denied("list", surface.list(of))
    end
    denied("mirror", surface.mirror(rig, "one"))
end
"#).unwrap();
    let store = store.lock();
    assert!(store.get(&Place::Key(key("one"))).is_none() && store.own().is_empty());
    assert!(!store.active(), "nothing of it reached the store");
}
