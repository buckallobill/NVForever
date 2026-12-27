//! #7011: a named moveable static (the Wild Wasteland skeletons WWSkeletonOwen and
//! WWSkeletonBeru, MSTT records with a FULL) is shown by its name alone under the
//! crosshair, E doing nothing (`BaseData::Static`, `Action::Name`); only the collision ray
//! names one, never its render box.
use super::*;

#[test]
fn a_named_moveable_static_is_shown_by_name_alone() {
    let sim = sim();
    assert_eq!(describe(&sim, index(), SKELETON_REF), Some(("Test Bones".into(), Action::Name)));
    let t = Targeted { form_id: SKELETON_REF, name: "Test Bones".into(), action: Action::Name, distance: 80.0, source: pick::Source::Collision, crime: false, empty: false, through: None };
    assert!(t.prompted(), "the crosshair shows it");
    let p = crate::reticle::Prompt::of(&t, &sim);
    assert_eq!((p.action.as_str(), p.name.as_str()), ("", "Test Bones"), "no action, the name alone");
}

#[test]
fn the_collision_ray_names_it_and_e_does_nothing() {
    let mut app = scene(&[(SKELETON_REF, 100.0)]);
    app.update();
    let shown = app.world().resource::<Target>().0.as_ref().map(|t| (t.form_id, t.name.clone(), t.action.clone(), t.source));
    assert_eq!(shown, Some((SKELETON_REF, "Test Bones".into(), Action::Name, Source::Collision)));
    press_e(&mut app);
    assert!(drain::<RefChanged>(&mut app).is_empty(), "nothing changes");
    assert!(drain::<OpenContainer>(&mut app).is_empty());
    assert!(drain::<crate::world_sounds::Activated>(&mut app).is_empty(), "no activation sound");
    assert_eq!(app.world().resource::<HudMessage>().text(), "", "no placeholder line");
    assert!(app.world().resource::<SimState>().world.peek(FormId(SKELETON_REF)).is_none(), "not even materialised");
}

#[test]
fn its_render_box_alone_names_nothing() {
    // No collision: a moveable static drawn without it (a dust cloud,
    // RepConFXDustMyst) takes no crosshair through its box.
    let mut app = scene(&[]);
    visual(&mut app, SKELETON_REF, [60.0, 0.0, 100.0]);
    app.update();
    assert_eq!(target(&app), None);
    // An item whose box lies in front of the static's collision is still the target.
    let mut app = scene(&[(SKELETON_REF, 100.0)]);
    visual(&mut app, SKELETON_REF, [100.0, 0.0, 100.0]);
    visual(&mut app, STIM_REF, [60.0, 0.0, 100.0]);
    app.update();
    assert_eq!(target(&app), Some((STIM_REF, Source::Bounds)));
}
