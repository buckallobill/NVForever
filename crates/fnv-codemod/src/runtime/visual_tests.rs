use super::{tests::*, *};
use std::sync::atomic::AtomicUsize;
use wasmtime::{component::Resource, Trap};

const PLAYER: u32 = 0x14;
const CAPE: &str = include_str!("../../../../examples/codemods/cape/codemod.toml");
const NEGATIVE_PERMISSIONS: &str = "permissions = [\"visual.bones\", \"game.write\"]";

#[test]
fn component_without_visual_tick_still_loads() {
    let wasm = wat::parse_str(
        r#"
        (component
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
    for manifest in [Manifest::parse(MANIFEST).unwrap(), visual_manifest("hello")] {
        let mut host = host();
        host.load(&manifest, &wasm).unwrap();
        assert!(host.gameplay_active("hello"));
        assert!(!host.visual_active("hello"));
    }
}

#[test]
fn visual_import_permissions_are_checked_at_link_time() {
    for (import, permission) in [
        ("visual-bones", "visual.bones"),
        ("nif-data", "visual.nif-data"),
        ("world-query", "visual.world"),
    ] {
        let wasm = fixture(
            &format!(r#"(import "nvforever:api/{import}@0.1.0" (instance))"#),
            "",
            "unreachable",
            "",
            "",
        );
        let mut host = host();
        let error = host
            .load(&Manifest::parse(MANIFEST).unwrap(), &wasm)
            .unwrap_err();
        assert!(error.to_string().contains(&format!(
            "interface {import} requires permission {permission}"
        )));
        assert!(!host.gameplay_active("hello"));
    }
}

struct Rig {
    live_views: Arc<AtomicUsize>,
    cape_bones: u32,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.live_views.fetch_sub(1, Ordering::Relaxed);
    }
}

impl VisualSkeletonView for Rig {
    fn bone(&self, name: &str) -> Option<u32> {
        let i = name.strip_prefix("Cape")?.parse().ok()?;
        (1..=self.cape_bones).contains(&i).then_some(i)
    }

    fn bone_names(&self) -> Vec<String> {
        std::iter::once("Attachment".into())
            .chain((1..=self.cape_bones).map(|i| format!("Cape{i}")))
            .collect()
    }

    fn world_transform(&self, bone: u32) -> Option<BoneTransform> {
        (bone <= self.cape_bones).then(|| pose(0.0, -8.0 * bone as f32, 100.0))
    }

    fn local_transform(&self, bone: u32) -> Option<BoneTransform> {
        (bone <= self.cape_bones).then(|| pose(0.0, -8.0, 0.0))
    }

    fn parent(&self, bone: u32) -> Option<u32> {
        bone.checked_sub(1)
    }
}

fn vec3(x: f32, y: f32, z: f32) -> VisualVec3 {
    VisualVec3 { x, y, z }
}

fn pose(x: f32, y: f32, z: f32) -> BoneTransform {
    BoneTransform {
        translation: vec3(x, y, z),
        rotation: BoneRotation {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        },
        scale: 1.0,
    }
}

#[derive(Default)]
struct Scene {
    first_person: bool,
    ragdolled: bool,
    distance: f32,
    cape_bones: Option<u32>,
    overrides: BTreeMap<u32, BoneTransform>,
    cleared: Vec<u32>,
    cleared_mod: Vec<String>,
    extra_reads: BTreeMap<String, usize>,
    wind_reads: usize,
    velocity_reads: usize,
    rays: usize,
    water_queries: usize,
    floor: Option<f32>,
    hits: usize,
}

#[derive(Default)]
struct Mock {
    scene: Mutex<Scene>,
    live_views: Arc<AtomicUsize>,
}

impl VisualBonesHost for Mock {
    fn skeleton_of(
        &self,
        actor: u32,
    ) -> std::result::Result<Box<dyn VisualSkeletonView>, GuestError> {
        assert_eq!(actor, PLAYER);
        self.live_views.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(Rig {
            live_views: self.live_views.clone(),
            cape_bones: self.scene.lock().unwrap().cape_bones.unwrap_or(4),
        }))
    }

    fn velocity(&self, actor: u32) -> VisualVec3 {
        assert_eq!(actor, PLAYER);
        self.scene.lock().unwrap().velocity_reads += 1;
        vec3(0.0, 90.0, 0.0)
    }

    fn is_first_person(&self, actor: u32) -> bool {
        assert_eq!(actor, PLAYER);
        self.scene.lock().unwrap().first_person
    }

    fn camera_distance(&self, actor: u32) -> f32 {
        assert_eq!(actor, PLAYER);
        self.scene.lock().unwrap().distance
    }

    fn is_ragdolled(&self, actor: u32) -> bool {
        assert_eq!(actor, PLAYER);
        self.scene.lock().unwrap().ragdolled
    }

    fn set_local_override(&self, id: &str, actor: u32, bone: u32, t: BoneTransform) {
        assert!(["cape", "hello"].contains(&id));
        assert_eq!(actor, PLAYER);
        self.scene.lock().unwrap().overrides.insert(bone, t);
    }

    fn clear_override(&self, id: &str, actor: u32, bone: u32) {
        assert_eq!(id, "cape");
        assert_eq!(actor, PLAYER);
        let mut scene = self.scene.lock().unwrap();
        scene.overrides.remove(&bone);
        scene.cleared.push(bone);
    }

    fn clear_mod_overrides(&self, id: &str) {
        let mut scene = self.scene.lock().unwrap();
        scene.overrides.clear();
        scene.cleared_mod.push(id.into());
    }
}

impl NifDataHost for Mock {
    fn string_data(&self, _: u32, _: Option<&str>, _: &str) -> Option<String> {
        None
    }

    fn float_data(&self, model: u32, node: Option<&str>, name: &str) -> Option<f32> {
        assert_eq!((model, node), (PLAYER, None));
        *self
            .scene
            .lock()
            .unwrap()
            .extra_reads
            .entry(name.into())
            .or_default() += 1;
        match name {
            "stiffness" => Some(0.95),
            "damping" => Some(0.1),
            "gravity" => Some(140.0),
            _ => None,
        }
    }

    fn int_data(&self, _: u32, _: Option<&str>, _: &str) -> Option<i32> {
        None
    }
}

impl WorldQueryHost for Mock {
    fn raycast(&self, from: VisualVec3, to: VisualVec3) -> Option<RaycastHit> {
        let mut scene = self.scene.lock().unwrap();
        scene.rays += 1;
        let floor = scene.floor?;
        if !(from.z >= floor && to.z < floor) {
            return None;
        }
        let alpha = (from.z - floor) / (from.z - to.z);
        let delta = vec3(to.x - from.x, to.y - from.y, to.z - from.z);
        scene.hits += 1;
        Some(RaycastHit {
            point: vec3(from.x + alpha * delta.x, from.y + alpha * delta.y, floor),
            normal: vec3(0.0, 0.0, 1.0),
            distance: alpha * (delta.x * delta.x + delta.y * delta.y + delta.z * delta.z).sqrt(),
        })
    }

    fn wind(&self) -> VisualVec3 {
        self.scene.lock().unwrap().wind_reads += 1;
        vec3(90.0, 0.0, 0.0)
    }

    fn water_height_at(&self, _: VisualVec3) -> Option<f32> {
        self.scene.lock().unwrap().water_queries += 1;
        None
    }
}

fn component(var: &str) -> Vec<u8> {
    std::fs::read(
        std::env::var_os(var).unwrap_or_else(|| panic!("build the component and set {var}")),
    )
    .unwrap()
}

fn with_adapter(adapter: &Arc<Mock>) -> Host {
    let mut host = host();
    host.set_visual_host(adapter.clone()).unwrap();
    host
}

fn tick(host: &mut Host, dt: f32) {
    host.visual_frame(dt, Duration::from_millis(20)).unwrap();
}

fn with_visual_data(f: impl FnOnce(&mut Data, &Mock)) {
    let adapter = Arc::new(Mock::default());
    let mut host = with_adapter(&adapter);
    host.load(&visual_manifest("hello"), &fixture("", "", "", "", ""))
        .unwrap();
    let mut slot = host.mods[0].visual.lock().unwrap();
    let data = slot.as_mut().unwrap().store.data_mut();
    data.visual_state.as_mut().unwrap().in_tick = true;
    f(data, &adapter);
}

#[test]
fn bone_writes_reject_invalid_quaternions_before_the_adapter() {
    use nvforever::api::visual_bones::{Host, HostSkeleton};

    with_visual_data(|data, adapter| {
        let skeleton = Host::skeleton_of(data, PLAYER).unwrap().unwrap();
        let mut t = pose(0.0, 0.0, 0.0);
        for x in [0.0, 1e-7, f32::NAN, f32::INFINITY, f32::MAX] {
            t.rotation = BoneRotation {
                x,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            };
            let result = data.set_local_override(Resource::new_borrow(skeleton.rep()), 1, t);
            assert!(result.is_err(), "accepted invalid rotation x={x}");
            assert!(adapter.scene.lock().unwrap().overrides.is_empty());
        }
    });
}

#[test]
fn bone_writes_normalize_non_unit_quaternions_before_the_adapter() {
    use nvforever::api::visual_bones::{Host, HostSkeleton};

    with_visual_data(|data, adapter| {
        let skeleton = Host::skeleton_of(data, PLAYER).unwrap().unwrap();
        let mut t = pose(1.0, 2.0, 3.0);
        t.rotation = BoneRotation {
            x: -3.0,
            y: 0.0,
            z: 0.0,
            w: 4.0,
        };
        data.set_local_override(Resource::new_borrow(skeleton.rep()), 1, t)
            .unwrap();

        let applied = adapter.scene.lock().unwrap().overrides[&1];
        assert!((applied.rotation.x + 0.6).abs() <= f32::EPSILON);
        assert!((applied.rotation.w - 0.8).abs() <= f32::EPSILON);
        assert_eq!((applied.rotation.y, applied.rotation.z), (0.0, 0.0));
        assert_eq!(
            (
                applied.translation.x,
                applied.translation.y,
                applied.translation.z
            ),
            (1.0, 2.0, 3.0)
        );
        assert_eq!(applied.scale, t.scale);
    });
}

#[test]
fn gameplay_world_queries_check_stage_before_coordinates() {
    use nvforever::api::world_query::Host;

    let adapter = Arc::new(Mock::default());
    let mut host = with_adapter(&adapter);
    host.load(
        &Manifest::parse(MANIFEST).unwrap(),
        &fixture("", "", "", "", ""),
    )
    .unwrap();
    let data = host.mods[0].gameplay.as_mut().unwrap().store.data_mut();
    let ray = data.raycast(vec3(f32::NAN, 0.0, 0.0), vec3(0.0, 1.0, 2.0));
    let water = data.water_height_at(vec3(0.0, f32::INFINITY, 0.0));
    let stage_errors = [
        ray.err().map(|err| err.to_string()),
        water.err().map(|err| err.to_string()),
    ];
    let expected = format!(
        "{:?}: visual API requires the visual instance",
        ErrorCode::WrongStage
    );
    assert_eq!(
        stage_errors.each_ref().map(Option::as_deref),
        [Some(expected.as_str()); 2]
    );
    let scene = adapter.scene.lock().unwrap();
    assert_eq!((scene.rays, scene.water_queries), (0, 0));
}

#[test]
fn world_queries_reject_non_finite_coordinates_before_the_adapter() {
    use nvforever::api::world_query::Host;

    with_visual_data(|data, adapter| {
        let valid = vec3(0.0, 1.0, 2.0);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for point in [
                vec3(bad, 0.0, 0.0),
                vec3(0.0, bad, 0.0),
                vec3(0.0, 0.0, bad),
            ] {
                assert!(data.raycast(valid, point).unwrap().is_none());
                assert!(data.raycast(point, valid).unwrap().is_none());
                assert!(data.water_height_at(point).unwrap().is_none());
            }
        }
        {
            let scene = adapter.scene.lock().unwrap();
            assert_eq!((scene.rays, scene.water_queries), (0, 0));
        }
        data.raycast(valid, vec3(1.0, 2.0, 3.0)).unwrap();
        data.water_height_at(valid).unwrap();
        let scene = adapter.scene.lock().unwrap();
        assert_eq!((scene.rays, scene.water_queries), (1, 1));
    });
}

#[test]
#[ignore = "run after building the cape Wasm example"]
fn cape_component_clears_removed_bones_on_rig_changes() {
    let wasm = component("NVF_CAPE_COMPONENT");
    let adapter = Arc::new(Mock::default());
    let mut host = with_adapter(&adapter);
    host.load(&Manifest::parse(CAPE).unwrap(), &wasm).unwrap();
    tick(&mut host, 1.0 / 60.0);
    let before = {
        let mut scene = adapter.scene.lock().unwrap();
        scene.cape_bones = Some(2);
        scene.overrides.keys().copied().collect::<Vec<_>>()
    };
    assert_eq!(before, [1, 2, 3, 4]);
    tick(&mut host, 1.0 / 60.0);
    assert!(host.visual_active("cape"));
    let (remaining, cleared) = {
        let mut scene = adapter.scene.lock().unwrap();
        scene.cape_bones = Some(0);
        (
            scene.overrides.keys().copied().collect::<Vec<_>>(),
            std::mem::take(&mut scene.cleared),
        )
    };
    assert_eq!(remaining, [1, 2]);
    assert_eq!(cleared, [3, 4]);
    tick(&mut host, 1.0 / 60.0);
    assert!(host.visual_active("cape"));
    let (overrides, cleared, bulk_clear) = {
        let scene = adapter.scene.lock().unwrap();
        (
            scene.overrides.len(),
            scene.cleared.clone(),
            !scene.cleared_mod.is_empty(),
        )
    };
    assert_eq!(overrides, 0);
    assert_eq!(cleared, [1, 2]);
    assert!(!bulk_clear);
}

#[test]
#[ignore = "run after building the cape Wasm example"]
fn cape_component_moves_four_bones_and_clears_overrides() {
    let wasm = component("NVF_CAPE_COMPONENT");
    let mut manifest = Manifest::parse(CAPE).unwrap();
    for permission in ["visual.bones", "visual.nif-data", "visual.world"] {
        assert!(manifest.permissions.remove(permission));
        let error = host().load(&manifest, &wasm).unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("requires permission {permission}")),
            "{error:#}"
        );
        manifest.permissions.insert(permission.into());
    }

    let adapter = Arc::new(Mock::default());
    let mut host = with_adapter(&adapter);
    host.load(&manifest, &wasm).unwrap();
    for frame in 0..60 {
        tick(&mut host, 1.0 / 60.0);
        assert!(
            host.visual_active("cape"),
            "visual tier stopped at frame {frame}"
        );
        assert_eq!(adapter.live_views.load(Ordering::Relaxed), 0);
        let scene = adapter.scene.lock().unwrap();
        assert_eq!(scene.overrides.len(), 4);
        for t in scene.overrides.values() {
            let p = t.translation;
            assert!([p.x, p.y, p.z].into_iter().all(f32::is_finite));
            let length = (p.x * p.x + p.y * p.y + p.z * p.z).sqrt();
            assert!(
                (7.0..9.0).contains(&length),
                "unexpected link length {length}"
            );
        }
    }
    {
        let mut scene = adapter.scene.lock().unwrap();
        let first = scene.overrides[&1].translation;
        assert!(first.x > 0.0 && first.y < 0.0 && first.z < 0.0, "{first:?}");
        assert_eq!(
            scene.extra_reads.values().copied().collect::<Vec<_>>(),
            [60; 3]
        );
        assert_eq!(scene.wind_reads, 60);
        assert_eq!(scene.velocity_reads, 60);
        assert!(scene.rays > 60);
        scene.first_person = true;
    }
    tick(&mut host, 1.0 / 60.0);
    {
        let mut scene = adapter.scene.lock().unwrap();
        assert_eq!(scene.cleared, [1, 2, 3, 4]);
        assert!(scene.overrides.is_empty());
        scene.cleared.clear();
        scene.first_person = false;
    }
    tick(&mut host, 1.0 / 60.0);
    adapter.scene.lock().unwrap().distance = 701.0;
    tick(&mut host, 1.0 / 60.0);
    {
        let mut scene = adapter.scene.lock().unwrap();
        assert_eq!(scene.cleared, [1, 2, 3, 4]);
        assert!(scene.overrides.is_empty());
        scene.cleared.clear();
        scene.distance = 0.0;
    }
    tick(&mut host, 1.0 / 60.0);
    adapter.scene.lock().unwrap().ragdolled = true;
    tick(&mut host, 1.0 / 60.0);
    assert_eq!(adapter.scene.lock().unwrap().cleared, [1, 2, 3, 4]);

    {
        let mut scene = adapter.scene.lock().unwrap();
        scene.ragdolled = false;
        scene.floor = Some(99.4);
    }
    for _ in 0..12 {
        tick(&mut host, 1.0 / 60.0);
        let scene = adapter.scene.lock().unwrap();
        assert!(scene.overrides[&1].translation.z >= -0.6);
    }
    assert!(adapter.scene.lock().unwrap().hits > 0);
    host.shutdown();
    let scene = adapter.scene.lock().unwrap();
    assert_eq!(scene.cleared_mod, ["cape"]);
    assert!(scene.overrides.is_empty());
}

#[test]
#[ignore = "run after building the visual Wasm fixture"]
fn visual_fixture_isolates_init_epoch_trap_and_gameplay_writes() {
    let wasm = component("NVF_VISUAL_FIXTURE_COMPONENT");
    let manifest = Manifest::parse(&format!("{MANIFEST}\n{NEGATIVE_PERMISSIONS}")).unwrap();
    let adapter = Arc::new(Mock::default());
    adapter.scene.lock().unwrap().distance = -1.0;
    let mut host = with_adapter(&adapter);
    host.load(&manifest, &wasm).unwrap();
    assert!(!host.visual_active("hello"));
    assert!(host
        .config_changed("hello", "after-visual-init")
        .unwrap()
        .is_some());
    assert_eq!(adapter.live_views.load(Ordering::Relaxed), 0);

    for dt in [-1.0, -2.0] {
        let adapter = Arc::new(Mock::default());
        let mut host = with_adapter(&adapter);
        host.load(&manifest, &wasm).unwrap();
        assert!(host.visual_active("hello"));
        assert_eq!(adapter.live_views.load(Ordering::Relaxed), 0);
        tick(&mut host, -3.0);
        assert!(
            host.visual_active("hello"),
            "a stage error should be recoverable"
        );
        let start = Instant::now();
        tick(&mut host, dt);
        assert!(start.elapsed() < Duration::from_millis(250));
        assert!(!host.visual_active("hello"));
        assert_eq!(adapter.live_views.load(Ordering::Relaxed), 0);
        {
            let scene = adapter.scene.lock().unwrap();
            assert!(scene.overrides.is_empty());
            assert_eq!(scene.cleared_mod, ["hello"]);
        }
        assert!(host
            .config_changed("hello", "after-visual-tick")
            .unwrap()
            .is_some());
    }

    // Verify the looping component's exact trap, independently of retirement.
    let adapter = Arc::new(Mock::default());
    let mut host = with_adapter(&adapter);
    host.load(&manifest, &wasm).unwrap();
    let mut slot = host.mods[0].visual.lock().unwrap();
    let _epoch = host.ticker.as_ref().unwrap().enter();
    let error = slot
        .as_mut()
        .unwrap()
        .call_visual(-1.0, VISUAL_EPOCHS)
        .unwrap_err();
    assert_eq!(error.downcast_ref::<Trap>(), Some(&Trap::Interrupt));
}

#[test]
#[ignore = "run after building the visual Wasm fixture"]
fn skeleton_handles_expire_and_retained_tokens_are_bounded() {
    let wasm = component("NVF_VISUAL_FIXTURE_COMPONENT");
    let manifest = Manifest::parse(&format!("{MANIFEST}\n{NEGATIVE_PERMISSIONS}")).unwrap();
    let adapter = Arc::new(Mock::default());
    let mut host = with_adapter(&adapter);
    host.load(&manifest, &wasm).unwrap();

    tick(&mut host, -4.0);
    assert!(host.visual_active("hello"));
    assert_eq!(adapter.live_views.load(Ordering::Relaxed), 0);
    tick(&mut host, -6.0);
    assert!(
        host.visual_active("hello"),
        "expired handles can be dropped"
    );
    tick(&mut host, -4.0);
    let mut slot = host.mods[0].visual.lock().unwrap();
    let error = slot
        .as_mut()
        .unwrap()
        .call_visual(-5.0, VISUAL_EPOCHS)
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("skeleton handle expired"),
        "{error:#}"
    );
    assert_eq!(adapter.live_views.load(Ordering::Relaxed), 0);
    drop(slot);

    let adapter = Arc::new(Mock::default());
    let mut host = with_adapter(&adapter);
    host.load(&manifest, &wasm).unwrap();
    let mut slot = host.mods[0].visual.lock().unwrap();
    let error = slot
        .as_mut()
        .unwrap()
        .call_visual(-7.0, VISUAL_EPOCHS)
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("skeleton handle limit exceeded"),
        "{error:#}"
    );
    assert_eq!(adapter.live_views.load(Ordering::Relaxed), 0);
}
