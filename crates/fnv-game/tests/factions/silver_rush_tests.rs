use super::*;

fn detects(g: &mut Game<'_>, watcher: FormId, actor: FormId) {
    g.detection.pairs.insert(
        (watcher, actor),
        (
            Detection {
                band: Band::Detected,
                value: 5.0,
                ..Default::default()
            },
            g.time,
        ),
    );
}

#[test]
fn the_disabled_customer_cannot_recruit_before_awareness_is_settled() {
    let f = fixture();
    let mut g = game(&f);
    only_near(&mut g, &[COWARD_REF, HELPER_REF]);
    let (customer, guard, player) = (FormId(COWARD_REF), FormId(HELPER_REF), FormId::PLAYER_REF);
    g.start_combat(customer, player);
    // A measured target has cleared the initial scripted acquisition marker.
    fighting(&mut g, customer.0, player.0);
    detects(&mut g, guard, customer);
    assert_eq!(g.call_allies(), 0);

    g.world.set_enabled(customer, false).unwrap();
    g.lose_unmeasured(&[guard, player].into_iter().collect());
    assert!(!g.awareness.forced.contains(&(customer, player)));
    assert!(
        g.awareness.state(customer).in_combat(),
        "the fade left a combat entry until settlement"
    );
    assert_eq!(g.call_allies(), 0);
    g.settle_awareness();
    assert!(g.awareness.get(customer).is_none());
    assert!(!g.would_attack(guard, player));
}

#[test]
fn teammates_ignore_a_disabled_attacker_before_awareness_settles() {
    let f = fixture();
    let mut g = game(&f);
    only_near(&mut g, &[BANDIT_REF, LOAFER_REF]);
    let (attacker, mate, player) = (FormId(BANDIT_REF), FormId(LOAFER_REF), FormId::PLAYER_REF);
    g.extra.entry(mate).or_default().teammate = true;
    detects(&mut g, mate, player);
    fighting(&mut g, BANDIT_REF, PLAYER);
    g.world.set_enabled(attacker, false).unwrap();
    assert!(g.awareness.get(attacker).is_some_and(|a| a.state.in_combat() && a.targets.contains_key(&player)));

    assert_eq!(g.call_allies(), 0);
    assert_eq!(g.teammates_assist(), 0);
    assert!(!g.awareness.get(mate).is_some_and(|a| a.alarms.iter().any(|alarm| alarm.owner == attacker)));

    g.world.set_enabled(attacker, true).unwrap();
    assert_eq!(g.teammates_assist(), 1);
}

#[test]
fn an_escort_ignores_a_disabled_attacker_before_awareness_settles() {
    use fnv_game::package::{PackageDef, PackageType, Target, TargetKind};

    let mut f = fixture();
    let (attacker, escort, player) = (FormId(BANDIT_REF), FormId(HELPER_REF), FormId::PLAYER_REF);
    let package = FormId(0x8F0);
    f.data.package_defs.insert(package, PackageDef {
        ty: PackageType::Escort,
        target: Some(Target { kind: TargetKind::Reference(Some(player)), count_distance: 0 }),
        ..Default::default()
    });
    let mut g = game(&f);
    only_near(&mut g, &[BANDIT_REF, HELPER_REF]);
    g.extra.entry(escort).or_default().current_package = Some(package);
    detects(&mut g, escort, player);
    fighting(&mut g, BANDIT_REF, PLAYER);
    g.world.set_enabled(attacker, false).unwrap();
    assert!(g.awareness.get(attacker).is_some_and(|a| a.state.in_combat() && a.targets.contains_key(&player)));

    assert_eq!(g.call_allies(), 0);
    assert!(!g.provocations.holds(escort, attacker));
    assert!(!g.awareness.get(escort).is_some_and(|a| a.alarms.iter().any(|alarm| alarm.owner == attacker)));

    g.world.set_enabled(attacker, true).unwrap();
    assert_eq!(g.escorts_assist(), 1);
    assert!(g.provocations.holds(escort, attacker));
}
