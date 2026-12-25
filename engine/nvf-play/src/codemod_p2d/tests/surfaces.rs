use super::*;
use fnv_codemod::surface::{
    Bounds, Layer, Material, Space, SpaceHit, Spot, SurfaceErrorKind, SurfaceKey, SurfaceOp, SurfacePatch, SurfaceState,
    SurfaceTarget, WipeSpec,
};

const ONE: &str = "one";

fn look() -> SurfaceOp {
    let layers = vec![
        Layer { name: "spots".into(), wipe: Some(0), ..Layer::default() },
        Layer { name: "whole".into(), ..Layer::default() },
    ];
    SurfaceOp::Set(Some(SurfacePatch {
        materials: vec![("skin".into(), Some(Material { layers, ..Material::default() }))],
        layers: Vec::new(),
    }))
}

fn wipe(layer: &str, spot: Option<Spot>) -> SurfaceOp {
    SurfaceOp::Wipe(WipeSpec { spot, layers: vec![layer.into()], amount: 0.5 })
}

fn write(b: &Phase2dBridge, own: &OwnerScope, target: SurfaceTarget, op: SurfaceOp) {
    b.check_surface(own, &target, false, &[], &op).unwrap();
    b.apply_actions(&[Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::Surface { target, op } }]);
}

fn parked_or_drawn(b: &Phase2dBridge, own: &OwnerScope, raw: u64) -> HandleToken {
    let token = HandleToken::new(raw).unwrap();
    b.apply_actions(&[Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::SpawnPersistentVehicle {
        token,
        vehicle_key: sample_spec(true).vehicle_key,
        pos: [100.0, 200.0, 50.0],
        rot: [0.0, 0.0, 0.0, 1.0],
        persist_id: ONE.into(),
        data: None,
    } }]);
    token
}

fn key() -> SurfaceKey {
    SurfaceKey::Object("objects".into(), ONE.into())
}

fn strength(state: &SurfaceState) -> f32 {
    state.materials["skin"].layers[1].strength
}

/// A bridge with one persistent vehicle that has a look.
fn with_look() -> (Phase2dBridge, OwnerScope, HandleToken) {
    let (b, own) = (Phase2dBridge::new(), owner("objects"));
    define(&b, &own, true);
    let token = parked_or_drawn(&b, &own, 1);
    assert!(!b.surfaces_active(), "nothing until it is used");
    write(&b, &own, SurfaceTarget::Handle(token), look());
    b.with_surfaces(Phase2dState::link_surfaces);
    (b, own, token)
}

#[test]
fn the_renderer_hears_of_a_change_once_and_places_a_world_point() {
    let (b, own, token) = with_look();
    let view = SurfaceBridge::from(b.clone());
    assert!(view.active());
    let changes = view.take_changes();
    assert_eq!(changes.len(), 1);
    assert_eq!((changes[0].token, changes[0].dirty.look), (token, true));
    assert!(view.take_changes().is_empty());
    // The id and the handle are the same object.
    write(&b, &own, SurfaceTarget::Persist(ONE.into()), wipe("whole", None));
    assert_eq!(strength(&view.state(token).unwrap()), 0.5);
    let spot = Spot { at: [101.0, 200.0, 50.0], radius: 10.0, space: Space::World };
    write(&b, &own, SurfaceTarget::Handle(token), wipe("spots", Some(spot)));
    let [ask] = view.take_space_requests()[..] else { panic!("one point to place") };
    assert_eq!((ask.token, ask.at), (token, Some(spot.at)));
    let bounds = Bounds { min: [-1.0; 3], max: [1.0; 3] };
    view.answer_space(ask.id, Ok(SpaceHit { at: [0.0; 3], normal: [0.0, 1.0, 0.0], per_unit: 0.05, bounds, parts: Vec::new() }));
    assert!(view.state(token).unwrap().wipe.is_some());
}

#[test]
fn a_look_is_saved_with_its_object_and_goes_with_it() {
    let sim = {
        let play = crate::script_draw::tests::play_over(&[]);
        crate::sim::SimState::new(play.lo, play.schema, play.index)
    };
    let (b, own, _) = with_look();
    write(&b, &own, SurfaceTarget::Persist(ONE.into()), wipe("whole", None));
    let (objects, looks) = (b.build_save_section(&sim), b.build_surfaces_section().unwrap());
    let looks: fnv_save::SurfacesSection = serde_json::from_slice(&serde_json::to_vec(&looks).unwrap()).unwrap();

    let next = Phase2dBridge::new();
    next.restore_from_save(objects);
    next.restore_surfaces(Some(looks.clone()));
    // Its mod has not claimed the object, or is not installed: the look stays with the object.
    next.with_surfaces(Phase2dState::link_surfaces);
    assert_eq!(next.build_surfaces_section().as_ref(), Some(&looks));
    define(&next, &own, true);
    let token = parked_or_drawn(&next, &own, 9);
    next.with_surfaces(Phase2dState::link_surfaces);
    let view = SurfaceBridge::from(next.clone());
    assert_eq!(strength(&view.state(token).unwrap()), 0.5);
    assert_eq!(view.take_changes().len(), 1);
    // The mod gives its look again at every start: what was wiped stays wiped.
    write(&next, &own, SurfaceTarget::Handle(token), look());
    assert_eq!(strength(&view.state(token).unwrap()), 0.5);

    // An older save: nothing from before stays.
    next.restore_from_save(None);
    next.restore_surfaces(None);
    assert!(!next.surfaces_active());
    assert!(next.build_surfaces_section().is_none());
    // A look without its object goes.
    next.restore_surfaces(Some(looks));
    next.with_surfaces(Phase2dState::link_surfaces);
    assert!(next.build_surfaces_section().is_none());
}

#[test]
fn a_look_that_cannot_be_read_is_left_out() {
    let (b, _, _) = with_look();
    let mut looks = b.build_surfaces_section().unwrap();
    looks.surfaces[0].state.truncate(3);
    b.restore_surfaces(Some(looks));
    assert!(b.build_surfaces_section().is_none());
}

#[test]
fn a_guest_shows_the_hosts_look_and_may_only_wipe() {
    let (b, own, token) = with_look();
    let home = b.build_surfaces_section();
    assert!(home.is_some());
    b.set_coop_guest_mode(true);
    let mut host = b.lock().surfaces.own()[&key()].clone();
    Arc::make_mut(&mut host).materials.get_mut("skin").unwrap().layers[1].strength = 0.25;
    b.receive_surface(key(), Some(host.clone()), fnv_codemod::surface::Dirty::ALL);
    b.receive_surface(SurfaceKey::Object("objects".into(), "theirs".into()), Some(host), fnv_codemod::surface::Dirty::ALL);
    b.with_surfaces(Phase2dState::link_surfaces);
    assert_eq!(b.build_surfaces_section(), home, "a guest saves its own, none of the host's");
    let target = SurfaceTarget::Persist(ONE.into());
    assert_eq!(b.check_surface(&own, &target, false, &[], &look()).unwrap_err().kind, SurfaceErrorKind::Denied);
    write(&b, &own, target, wipe("whole", None));
    assert_eq!(b.take_surface_asks().len(), 1);
    b.set_coop_guest_mode(false);
    assert_eq!(strength(&SurfaceBridge::from(b).state(token).unwrap()), 1.0, "its own is as it was");
}

#[test]
fn the_host_wipes_for_a_guest_who_stands_there() {
    let (b, _, token) = with_look();
    let spec = WipeSpec { spot: None, layers: vec!["whole".into()], amount: 0.5 };
    assert!(!b.wipe_for_guest(key(), spec.clone(), [9000.0, 0.0, 0.0], 1000.0));
    assert!(b.wipe_for_guest(key(), spec.clone(), [150.0, 200.0, 50.0], 1000.0));
    assert_eq!(strength(&SurfaceBridge::from(b.clone()).state(token).unwrap()), 0.5);
    let other = SurfaceKey::Object("other".into(), ONE.into());
    assert!(!b.wipe_for_guest(other, spec, [150.0, 200.0, 50.0], 1000.0));
}

#[test]
fn targets_of_later_steps_and_unknown_objects_are_refused() {
    let (b, own, _) = with_look();
    let kind = |target| b.check_surface(&own, &target, false, &[], &look()).unwrap_err().kind;
    assert_eq!(kind(SurfaceTarget::Persist("two".into())), SurfaceErrorKind::NotFound);
    assert_eq!(kind(SurfaceTarget::Reference(5)), SurfaceErrorKind::Unavailable);
    assert_eq!(kind(SurfaceTarget::Item(5)), SurfaceErrorKind::Unavailable);
    assert!(b.check_surface(&own, &SurfaceTarget::Persist("two".into()), true, &[], &look()).is_ok(), "made in the same call");
}
