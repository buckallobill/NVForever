use super::*;
use fnv_game::game::RunCtx;
use fnv_nav::obstacles::Obstacle;
use fnv_sim::refs::{EnableParent, Lock, FLAG_INITIALLY_DISABLED};

fn navigation_fixture() -> Fixture {
    let mut f = fixture();
    f.refs.refs.get_mut(&FormId(DOOR_A)).unwrap().lock = Some(Lock {
        level: 255,
        key: None,
        leveled: false,
    });
    f.refs.refs.get_mut(&FormId(M3)).unwrap().flags |= FLAG_INITIALLY_DISABLED;
    f
}

fn add_obstacle(s: &mut Sim<'_>) {
    s.nav.set_obstacles(vec![Obstacle {
        reference: M3,
        space: A,
        position: [150.0, 150.0, 0.0],
        rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        scale: 1.0,
        bounds: ([-40.0, -40.0, 0.0], [40.0, 40.0, 90.0]),
        initially_enabled: false,
    }], |_| false);
}

fn poll_navigation(s: &mut Sim<'_>, enabled: bool) {
    for id in [DOOR_A, M3] {
        assert_eq!(s.game.present(FormId(id)), enabled, "reference {id:x}");
    }
    s.ai.apply_door_presence(&mut s.game, &mut s.nav);
    s.ai.apply_door_locks(&mut s.game, &mut s.nav);
    s.ai.apply_obstacles(&mut s.game, &mut s.nav);
    assert_eq!(!s.nav.disabled_doors.contains(&DOOR_A), enabled, "door presence");
    assert_eq!(s.nav.door_locks.contains_key(&DOOR_A), enabled, "door lock");
    assert_eq!(s.nav.obstacles[&M3].enabled, enabled, "obstacle presence");
    assert_eq!(s.nav.cut_triangles() > 0, enabled, "obstacle navmesh cuts");
}

/// An obstacle that cut the navmesh disabled: the packages set aside as out of reach may
/// be chosen again at once; one enabled (a way closed) leaves them set aside (#7051).
#[test]
fn an_obstacle_disabled_brings_back_the_packages_set_aside() {
    let f = fixture();
    let mut s = sim(&f, &[R_TRAVEL]);
    add_obstacle(&mut s);
    let actor = FormId(R_TRAVEL);
    let package = FormId(P_TRAVEL_B);
    let set_aside = |s: &Sim<'_>| s.game.extra.get(&actor).is_some_and(|e| e.package_blocked.contains_key(&package));
    s.game.block_package(actor, package, 1.0);
    assert!(set_aside(&s));
    // M3 stands enabled in the game: the first poll brings it in and it cuts.
    assert!(s.ai.apply_obstacles(&mut s.game, &mut s.nav).is_some());
    assert!(s.nav.cut_triangles() > 0);
    assert!(set_aside(&s), "a way closed brings nothing back");
    // A script's Disable: the cut is gone and the package comes back.
    s.game.world.set_enabled(FormId(M3), false).unwrap();
    let (changed, again) = s.ai.apply_obstacles(&mut s.game, &mut s.nav).expect("changed");
    assert_eq!(changed, vec![M3]);
    assert_eq!(s.nav.cut_triangles(), 0);
    assert!(again.contains(&actor), "{again:?}");
    assert!(!set_aside(&s));
}

#[test]
fn a_deep_enable_parent_updates_door_presence_locks_and_obstacles() {
    const FIRST: u32 = 0xC000;
    const LAST: u32 = FIRST + 19;
    let mut f = navigation_fixture();
    let template = f.refs.refs[&FormId(M3)].clone();
    let link = |id| EnableParent { reference: FormId(id), opposite: false, pop_in: false };
    for id in FIRST..=LAST {
        let mut marker = template.clone();
        marker.id = FormId(id);
        marker.edid = None;
        marker.flags &= !FLAG_INITIALLY_DISABLED;
        marker.enable_parent = (id != LAST).then(|| link(id + 1));
        f.refs.refs.insert(marker.id, marker);
    }
    for child in [DOOR_A, M3] {
        f.refs.refs.get_mut(&FormId(child)).unwrap().enable_parent = Some(link(FIRST));
    }
    let mut s = sim(&f, &[]);
    add_obstacle(&mut s);
    poll_navigation(&mut s, true);
    s.game.world.set_enabled(FormId(LAST), false).unwrap();
    poll_navigation(&mut s, false);
    s.game.world.set_enabled(FormId(LAST), true).unwrap();
    poll_navigation(&mut s, true);

    // A cycle falls back to each child's own flag. Both graph consumers must
    // still finish building and using the index once the loop exists.
    s.game.world.set_enabled(FormId(M3), true).unwrap();
    s.game.world.set_enable_parent(FormId(LAST), Some(FormId(FIRST)));
    poll_navigation(&mut s, true);
    s.game.world.set_enabled(FormId(LAST), false).unwrap();
    poll_navigation(&mut s, true);
}

#[test]
fn script_assigned_dynamic_parent_updates_door_presence_locks_and_obstacles() {
    let f = navigation_fixture();
    let mut s = sim(&f, &[]);
    add_obstacle(&mut s);
    let parent = s.game.world.place(
        FormId(STAT), Some(FormId(CELL_A)), [0.0; 3], [0.0; 3], 1,
    ).unwrap();
    let ctx = RunCtx { self_ref: Some(parent), ..Default::default() };
    s.game.run_query(
        "ref p\nBegin Function {}\nlet p := GetSelfAlt\nDoorA.SetEnableParent p\nM3.SetEnableParent p\nEnd",
        ctx,
    ).unwrap();
    for child in [DOOR_A, M3] {
        assert_eq!(s.game.world.enable_parent(FormId(child)).unwrap().reference, parent);
    }
    poll_navigation(&mut s, true);

    for (command, enabled) in [("Disable", false), ("Enable", true)] {
        s.game.run_query(
            &format!("ref p\nBegin Function {{}}\nlet p := GetSelfAlt\np.{command}\nEnd"),
            ctx,
        ).unwrap();
        poll_navigation(&mut s, enabled);
    }
}
