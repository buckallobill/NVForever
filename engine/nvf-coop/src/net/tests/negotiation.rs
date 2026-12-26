use super::*;

fn guest(hub: &Hub, n: u8) -> Session {
    Session::join_on(Box::new(hub.endpoint(addr(n))), Box::new(secret()), &[addr(1)], 0, "Guest", u64::from(n))
}

fn voice(events: &[Event]) -> bool {
    events.iter().any(|e| matches!(e, Event::Voice(_)))
}

#[test]
fn radio_actions_follow_each_links_agreement() {
    use crate::action::{Action, ANYONE, AUDIO};
    let radio = |from, blob| Action { game: AUDIO, from, table: 0, blob }.encode().unwrap();
    let stations = radio(0, vec![4, 1, 0, 42, 0, 0, 0]);
    let pipboy = radio(ANYONE, vec![3, 42, 0, 0, 0]);
    let delivered = |events: &[Event], bytes: &[u8]| events.iter().any(|e| matches!(e, Event::Reliable { item, .. } if item.as_slice() == bytes));
    for (host_has, guest_has, mismatch) in [(true, true, false), (false, true, false), (true, false, false), (true, true, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut g = guest(&hub, 2);
        if !host_has {
            host.offer.without_radio_sync();
        }
        if !guest_has {
            g.offer.without_radio_sync();
        }
        if mismatch {
            g.offer.bump_revision(features::RADIO_SYNC);
        }
        let mut clock = Instant::now();
        let step = Duration::from_millis(10);
        run(&mut [&mut host, &mut g], &mut clock, step, |seen| welcomed(&seen[1]));
        let agreed = host_has && guest_has && !mismatch;
        assert_eq!(host.supports(addr(2), features::RADIO_SYNC), agreed);
        assert_eq!(g.supports(addr(1), features::RADIO_SYNC), agreed);
        assert!(host.send_reliable(None, stations.clone()));
        assert_eq!(host.peers[0].rel.pending(), usize::from(agreed));
        assert!(host.send_reliable(None, vec![1]));
        let seen = run(&mut [&mut host, &mut g], &mut clock, step, |s| delivered(&s[1], &[1]));
        assert_eq!(delivered(&seen[1], &stations), agreed);
        assert_eq!(g.radio_sync(), agreed);
        assert!(g.send_reliable(None, pipboy.clone()));
        assert_eq!(g.rel.pending(), usize::from(agreed));
        assert!(g.send_reliable(None, vec![2]));
        let seen = run(&mut [&mut host, &mut g], &mut clock, step, |s| delivered(&s[0], &[2]));
        assert_eq!(delivered(&seen[0], &pipboy), agreed);
        if !agreed {
            // Bypass both send gates. Ignore unsolicited items but acknowledge
            // their sequence numbers so the following ordinary items arrive.
            assert!(host.peers[0].rel.push(stations.clone()));
            assert!(g.rel.push(pipboy.clone()));
            assert!(host.send_reliable(None, vec![3]));
            assert!(g.send_reliable(None, vec![4]));
            let seen = run(&mut [&mut host, &mut g], &mut clock, step, |s| delivered(&s[0], &[4]) && delivered(&s[1], &[3]));
            assert!(!delivered(&seen[1], &stations));
            assert!(!delivered(&seen[0], &pipboy));
        }
    }
}

#[test]
fn targeted_radio_relay_skips_only_the_unsupported_link() {
    use crate::action::{Action, AUDIO};
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut a = guest(&hub, 2);
    let mut b = guest(&hub, 3);
    b.offer.without_radio_sync();
    let mut clock = Instant::now();
    run(&mut [&mut host, &mut a, &mut b], &mut clock, Duration::from_millis(10), |s| welcomed(&s[1]) && welcomed(&s[2]));
    let relay = Action { game: AUDIO, from: 3, table: 0, blob: vec![3, 42, 0, 0, 0] }.encode().unwrap();
    for id in [a.id().unwrap(), b.id().unwrap()] {
        assert!(host.send_reliable(Some(id), relay.clone()));
    }
    for p in &host.peers {
        assert_eq!(p.rel.pending(), usize::from(Some(p.id) == a.id()));
    }
}

#[test]
fn mixed_builds_share_state_and_only_send_negotiated_voice() {
    for (host_voice, guest_voice) in [(true, true), (false, true), (true, false)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !host_voice {
            host.offer.without_voice();
        }
        if !guest_voice {
            guest.offer.without_voice();
        }
        host.set_state(state(1.0));
        guest.set_state(state(2.0));
        let mut clock = Instant::now();
        let has_state = |events: &[Event]| events.iter().any(|e| matches!(e, Event::State { .. }));
        run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| has_state(&seen[0]) && has_state(&seen[1]));
        let both = host_voice && guest_voice;
        assert_eq!(host.supports(addr(2), features::VOICE), both);
        assert_eq!(guest.supports(addr(1), features::VOICE), both);
        let before = (host.sent.borrow().clone(), guest.sent.borrow().clone());
        host.send_voice(vec![1]);
        guest.send_voice(vec![2]);
        if !both {
            assert_eq!(*host.sent.borrow(), before.0);
            assert_eq!(*guest.sent.borrow(), before.1);
        }
        host.tick(clock);
        guest.tick(clock);
        assert_eq!(voice(&host.take_events()), both);
        assert_eq!(voice(&guest.take_events()), both);
    }
}

#[test]
fn mixed_builds_share_state_and_negotiate_optional_chat() {
    for (host_chat, guest_chat, rev_mismatch) in [(true, true, false), (false, true, false), (true, false, false), (true, true, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !host_chat {
            host.offer.without_feature(features::CHAT);
        }
        if !guest_chat {
            guest.offer.without_feature(features::CHAT);
        }
        if rev_mismatch {
            guest.offer.bump_revision(features::CHAT);
        }
        host.set_state(state(1.0));
        guest.set_state(state(2.0));
        let mut clock = Instant::now();
        let has_state = |events: &[Event]| events.iter().any(|e| matches!(e, Event::State { .. }));
        run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| has_state(&seen[0]) && has_state(&seen[1]));
        let both = host_chat && guest_chat && !rev_mismatch;
        assert_eq!(host.supports(addr(2), CHAT_FEATURE), both);
        assert_eq!(host.supports_peer(1, CHAT_FEATURE), both);
        assert_eq!(host.supports_peer(0, CHAT_FEATURE), host_chat);
        assert_eq!(guest.supports(addr(1), CHAT_FEATURE), both);
        assert_eq!(guest.supports_peer(0, CHAT_FEATURE), both);
        assert!(!guest.supports_peer(1, CHAT_FEATURE));
        // Core reliable actions continue normally even when chat is unnegotiated or mismatched.
        let mut actions = crate::action::Actions::default();
        actions.register(10, crate::guard::Rate { burst: 4.0, per_sec: 1.0 }, Box::new(crate::action::AnyBlob));
        host.add_rule(crate::action::Actions::kind(), Box::new(actions));
        let core_action = crate::action::Action { game: 10, from: crate::action::ANYONE, table: u32::MAX, blob: vec![1] }.encode().unwrap();
        assert!(host.send_reliable(Some(1), core_action.clone()));
        let seen = run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| seen[1].iter().any(|e| matches!(e, Event::Reliable { .. })));
        assert!(seen[1].iter().any(|e| matches!(e, Event::Reliable { id: 0, .. })));
        assert!(guest.send_reliable(None, core_action));
        let seen = run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| seen[0].iter().any(|e| matches!(e, Event::Reliable { id: 1, .. })));
        assert!(seen[0].iter().any(|e| matches!(e, Event::Reliable { id: 1, .. })));
    }
}

/// Party mode's unasked talks (#9950): agreed per guest, never a reason to refuse a join.
#[test]
fn party_talks_from_objects_are_agreed_only_when_both_have_the_same_revision() {
    assert_eq!((PARTY_USE_FEATURE, features::feature_name(9950)), (9950, Some("Party Talks From Objects")));
    for (host_has, guest_has, rev_mismatch) in [(true, true, false), (false, true, false), (true, false, false), (true, true, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !host_has {
            host.offer.without_feature(PARTY_USE_FEATURE);
        }
        if !guest_has {
            guest.offer.without_feature(PARTY_USE_FEATURE);
        }
        if rev_mismatch {
            guest.offer.bump_revision(PARTY_USE_FEATURE);
        }
        host.set_state(state(1.0));
        guest.set_state(state(2.0));
        let mut clock = Instant::now();
        let has_state = |events: &[Event]| events.iter().any(|e| matches!(e, Event::State { .. }));
        run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| has_state(&seen[0]) && has_state(&seen[1]));
        let both = host_has && guest_has && !rev_mismatch;
        assert_eq!(host.supports_peer(1, PARTY_USE_FEATURE), both);
        assert_eq!(guest.supports_peer(0, PARTY_USE_FEATURE), both);
    }
}

/// A build with Listen to Conversation and one without it play together, whichever hosts, and
/// a lobby with both kinds tells them apart (#5218).
#[test]
fn a_game_without_listen_to_conversation_joins_and_goes_without_it() {
    for host_has in [true, false] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let (mut new, mut old) = (guest(&hub, 2), guest(&hub, 3));
        old.offer.without_feature(features::LISTEN);
        if !host_has {
            host.offer.without_feature(features::LISTEN);
        }
        let welcomed = |events: &[Event]| events.iter().any(|e| matches!(e, Event::Welcomed(_)));
        run(&mut [&mut host, &mut new, &mut old], &mut Instant::now(), Duration::from_millis(10), |seen| seen[1..].iter().all(|s| welcomed(s)));
        let [new_id, old_id] = [&new, &old].map(|g| g.id().expect("let in"));
        assert_eq!(host.supports_peer(0, LISTEN_FEATURE), host_has);
        assert_eq!(host.supports_peer(new_id, LISTEN_FEATURE), host_has);
        assert_eq!(new.supports_peer(0, LISTEN_FEATURE), host_has);
        assert!(!host.supports_peer(old_id, LISTEN_FEATURE));
        assert!(!old.supports_peer(0, LISTEN_FEATURE));
    }
}

/// A power attack of the host's NPC reaches the guest that agreed to the lane and not the one
/// that did not; both hear the pose that counts it. A guest's own swing goes through the host
/// to the others, and never back to it.
#[test]
fn acts_reach_only_the_guests_that_agreed_to_the_lane() {
    use crate::acts::{Attack, Swing, What};
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let (mut new, mut old, mut other) = (guest(&hub, 2), guest(&hub, 3), guest(&hub, 4));
    old.offer.without_feature(features::ACTS);
    let mut clock = Instant::now();
    let welcomed = |events: &[Event]| events.iter().any(|e| matches!(e, Event::Welcomed(_)));
    run(&mut [&mut host, &mut new, &mut old, &mut other], &mut clock, Duration::from_millis(10), |seen| seen[1..].iter().all(|s| welcomed(s)));
    let ids = [&new, &old, &other].map(|g| g.id().unwrap());
    let heard = |s: &mut Session| s.take_events().into_iter().filter_map(|e| if let Event::Acts { from, acts, .. } = e { Some((from, acts)) } else { None }).collect::<Vec<_>>();
    let power = Act { who: Who::Npc(9), count: 4, what: What::Attack(Attack { kind: attack::POWER_FORWARD, ..Attack::default() }) };
    let pose = ActorPose { reference: 9, feet: [0.0; 3], heading: 0.0, pitch: 0.0, flags: 0, attacks: 4, blocks: 0 };
    for id in ids {
        host.send_npc_acts(id, &[power]);
        host.send_actors(id, &[pose]);
    }
    for g in [&mut new, &mut old, &mut other] {
        g.tick(clock);
    }
    let first = new.take_events();
    let at = |f: fn(&Event) -> bool| first.iter().position(f);
    assert!(at(|e| matches!(e, Event::Acts { .. })).unwrap() < at(|e| matches!(e, Event::Actors { .. })).unwrap(), "what it was, before its count");
    assert_eq!(first.iter().filter(|e| matches!(e, Event::Acts { from: 0, acts, .. } if acts == &[power])).count(), 1, "once for its copies");
    let events = old.take_events();
    assert!(events.iter().any(|e| matches!(e, Event::Actors { .. })) && !events.iter().any(|e| matches!(e, Event::Acts { .. })));
    heard(&mut other);

    let swing = Attack { kind: attack::SWING, swing: Swing { group: Swing::LEFT, form_b: true }, turn: 0 };
    // The state that counts it follows it at once: the others hear the swing first, without
    // the host's game in between.
    new.send_own_act(7, What::Attack(swing));
    new.set_state(PlayerState { attacks: 7, attack_kind: attack::SWING, ..PlayerState::at(Place::Interior(1), [0.0; 3], 0.0) });
    clock += Duration::from_millis(100);
    new.tick(clock);
    host.tick(clock);
    let told = Act { who: Who::Player(ids[0]), count: 7, what: What::Attack(swing) };
    assert_eq!(heard(&mut host), [(ids[0], vec![told])]);
    for g in [&mut new, &mut old, &mut other] {
        g.tick(clock);
    }
    assert_eq!((heard(&mut new), heard(&mut old)), (vec![], vec![]));
    let events = other.take_events();
    let swung = events.iter().position(|e| matches!(e, Event::Acts { from: 0, acts, .. } if acts == &[told]));
    let counted = events.iter().position(|e| matches!(e, Event::State { state, .. } if state.attacks == 7));
    assert!(swung.is_some() && swung < counted, "{swung:?} {counted:?}");
}

/// Where the host's knocked-down NPCs lie goes to the guest that agreed to the lane, one copy
/// while they fall, however many there are; one that did not is sent nothing. A guest's own
/// word on it goes nowhere.
#[test]
fn lying_bodies_reach_only_the_guests_that_agreed_to_the_lane() {
    use crate::acts::{Lie, What};
    use crate::repl::PoseBone;
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let (mut new, mut old) = (guest(&hub, 2), guest(&hub, 3));
    old.offer.without_feature(features::ACTS);
    let mut clock = Instant::now();
    let welcomed = |events: &[Event]| events.iter().any(|e| matches!(e, Event::Welcomed(_)));
    run(&mut [&mut host, &mut new, &mut old], &mut clock, Duration::from_millis(10), |seen| seen[1..].iter().all(|s| welcomed(s)));
    let ids = [&new, &old].map(|g| g.id().unwrap());
    let heard = |s: &mut Session| s.take_events().into_iter().filter_map(|e| if let Event::Acts { acts, .. } = e { Some(acts) } else { None }).flatten().collect::<Vec<_>>();
    let lie = Lie { pelvis: PoseBone::new([10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0]), chest: None, at_rest: false, face_up: None, left_up: None };
    let down: Vec<Act> = (0..40).map(|n| Act { who: Who::Npc(n), count: 1, what: What::Lies(lie) }).collect();
    let before = host.sent.borrow().clone();
    for id in ids {
        host.send_npc_acts_once(id, &down);
    }
    assert_eq!(host.sent.borrow().get(&addr(3)), before.get(&addr(3)), "nothing it did not agree to");
    assert_ne!(host.sent.borrow().get(&addr(2)), before.get(&addr(2)));
    for g in [&mut new, &mut old] {
        g.tick(clock);
    }
    assert_eq!((heard(&mut new), heard(&mut old)), (down.clone(), vec![]));
    // A guest cannot place the host's bodies.
    new.send_npc_acts_once(0, &down);
    new.send_own_act(1, What::Lies(lie));
    host.tick(clock);
    assert_eq!(heard(&mut host), vec![]);
}

#[test]
fn player_throws_use_only_the_agreed_lane_and_relay_once_without_echo() {
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let (mut a, mut b, mut old) = (guest(&hub, 2), guest(&hub, 3), guest(&hub, 4));
    old.offer.without_feature(features::PLAYER_THROW);
    let mut now = Instant::now();
    run(&mut [&mut host, &mut a, &mut b, &mut old], &mut now, Duration::from_millis(10), |seen| seen[1..].iter().all(|s| s.iter().any(|e| matches!(e, Event::Welcomed(_)))));
    let heard = |s: &mut Session| s.take_events().into_iter().filter_map(|e| if let Event::Acts { acts, .. } = e { Some(acts) } else { None }).flatten().collect::<Vec<_>>();
    let fall = acts::FallId { process: 7, number: 1 };
    let what = acts::player_throw(fall, state(0.0).place, false, [200.0, 0.0, 100.0]).unwrap();
    let own = |id| Act { who: Who::Player(id), count: 1, what };
    let id = a.id().unwrap();
    let msg = Msg::Acts(vec![own(id)]);
    let mut packet = encode(&msg);
    assert_eq!(decode(&packet), Some(msg));
    assert_eq!(extension(&packet).unwrap().0, features::PLAYER_THROW);
    packet[MAGIC.len() + 1..][..4].copy_from_slice(&features::ACTS.to_le_bytes());
    assert!(decode(&packet).is_none(), "an older lane cannot carry this act");
    // A forged player id, and a guest that agreed only to ordinary acts.
    host.handle(&encode(&Msg::Acts(vec![own(0)])), addr(2), now);
    host.handle(&encode(&Msg::Acts(vec![own(old.id().unwrap())])), addr(4), now);
    assert!(heard(&mut host).is_empty());
    let before = host.sent.borrow().get(&addr(4)).copied();
    a.send_own_act(1, what);
    host.receive(now);
    assert_eq!(heard(&mut host), [own(id)]);
    let host_fall = acts::FallId { process: 9, number: 1 };
    let host_launch = acts::player_throw(host_fall, state(0.0).place, false, [200.0, 0.0, 100.0]).unwrap();
    host.send_own_act(1, host_launch);
    assert_eq!(host.sent.borrow().get(&addr(4)).copied(), before);
    for g in [&mut a, &mut b, &mut old] {
        g.receive(now);
    }
    let launched = Act { what: host_launch, ..own(0) };
    assert_eq!(heard(&mut a), [launched]);
    assert_eq!(heard(&mut b), [own(id), launched]);
    assert!(heard(&mut old).is_empty());
    old.send_own_act(1, what);
    host.receive(now);
    assert!(heard(&mut host).is_empty());
    // A repeated Hello does reset the reliable stream. It cannot make a
    // further push new, even to a guest hearing the host relay it.
    let push = acts::player_throw(fall, state(0.0).place, true, [5.0; 3]).unwrap();
    a.send_own_act(2, push);
    host.receive(now);
    b.receive(now);
    let pushed = Act { count: 2, what: push, ..own(id) };
    assert_eq!(heard(&mut host), [pushed]);
    assert_eq!(heard(&mut b), [pushed]);
    let Role::Guest { token, .. } = &a.role else { panic!() };
    let hello = |token| encode(&Msg::Hello { token, lobby: 0, proof: a.admission.hello(), name: String::new(), offer: a.offer.clone() });
    host.handle(&hello(*token), addr(2), now);
    a.send_own_act(2, push);
    host.receive(now);
    b.receive(now);
    assert!(heard(&mut host).is_empty() && heard(&mut b).is_empty());
    // The new game can start counting from one. A late relay from
    // its predecessor cannot change the active process back.
    let next = acts::FallId { process: 3, number: 1 };
    let restarted = Act { what: acts::player_throw(next, state(0.0).place, false, [5.0; 3]).unwrap(), ..own(id) };
    a.send_own_act(restarted.count, restarted.what);
    host.receive(now);
    b.receive(now);
    assert_eq!(heard(&mut host), [restarted]);
    assert_eq!(heard(&mut b), [restarted]);
    b.handle(&encode(&Msg::Acts(vec![Act { count: 3, ..pushed }])), addr(1), now);
    a.send_own_act(3, push);
    host.receive(now);
    b.receive(now);
    assert!(heard(&mut host).is_empty() && heard(&mut b).is_empty());
    // A late subscriber gets the ordinary lying state and no old impulse.
    let mut late = guest(&hub, 5);
    host.set_state(PlayerState { flags: flag::LYING, ..state(1.0) });
    run(&mut [&mut host, &mut late], &mut now, Duration::from_millis(10), |seen| {
        assert!(!seen[1].iter().any(|e| matches!(e, Event::Acts { .. })));
        seen[1].iter().any(|e| matches!(e, Event::State { id: 0, state, .. } if state.has(flag::LYING)))
    });
    let lie = acts::Lie { pelvis: crate::repl::PoseBone::new([0.0; 3], [0.0, 0.0, 0.0, 1.0]), chest: None, at_rest: true, face_up: None, left_up: None };
    let rest = acts::What::PlayerRest { fall: host_fall, place: state(1.0).place, lie };
    host.send_own_act(1, rest);
    late.receive(now);
    assert_eq!(heard(&mut late), [Act { what: rest, ..own(0) }]);
    old.receive(now);
    assert!(old.take_events().iter().any(|e| matches!(e, Event::State { state, .. } if state.has(flag::LYING))));
}

#[test]
fn an_older_guest_or_host_keeps_the_ordinary_lying_state() {
    for older_host in [false, true] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let (mut sender, mut observer) = (guest(&hub, 2), guest(&hub, 3));
        if older_host {
            host.offer.without_feature(features::PLAYER_THROW);
        } else {
            sender.offer.without_feature(features::PLAYER_THROW);
        }
        let lying = PlayerState { flags: flag::LYING, ..state(1.0) };
        sender.set_state(lying);
        host.set_state(lying);
        let mut now = Instant::now();
        run(&mut [&mut host, &mut sender, &mut observer], &mut now, Duration::from_millis(10), |seen| {
            seen[1].iter().any(|e| matches!(e, Event::State { id: 0, state, .. } if *state == lying))
                && seen[2].iter().any(|e| matches!(e, Event::State { id, state, .. } if *id != 0 && *state == lying))
        });
        assert!(!sender.supports_peer(0, features::PLAYER_THROW));
    }
}

#[test]
fn mixed_lobby_supports_peer_distinguishes_patched_and_unpatched_guests() {
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut patched = guest(&hub, 2);
    let mut unpatched = guest(&hub, 3);
    unpatched.offer.without_feature(features::CHAT);
    let now = Instant::now();
    patched.tick(now);
    unpatched.tick(now);
    host.tick(now);
    patched.tick(now);
    unpatched.tick(now);
    assert_eq!(patched.id(), Some(1));
    assert_eq!(unpatched.id(), Some(2));
    assert!(host.supports_peer(0, CHAT_FEATURE));
    assert!(host.supports_peer(1, CHAT_FEATURE));
    assert!(!host.supports_peer(2, CHAT_FEATURE));
    assert!(patched.supports_peer(0, CHAT_FEATURE));
    assert!(!unpatched.supports_peer(0, CHAT_FEATURE));
}

/// Who damages the host's cars must be the same for the whole lobby (#5574): a build
/// without the destruction stages, or with another revision, is refused on either side.
#[test]
fn a_lobby_without_the_destruction_stages_admits_no_mixed_pair() {
    for (missing_on_host, other_revision) in [(false, false), (true, false), (false, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if other_revision {
            guest.offer.bump_revision(5574);
        } else {
            let older = if missing_on_host { &mut host.offer } else { &mut guest.offer };
            older.without_feature(5574);
        }
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.take_events(), [Event::Incompatible(Mismatch::Required(5574))]);
        assert_eq!(guest.id(), None);
        assert!(host.peers.is_empty());
    }
}

#[test]
fn terminal_choices_are_optional_and_need_both_sides() {
    for (on_host, on_guest) in [(true, true), (false, true), (true, false)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !on_host {
            host.offer.without_feature(features::TERMINAL_CHOICE);
        }
        if !on_guest {
            guest.offer.without_feature(features::TERMINAL_CHOICE);
        }
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.id(), Some(1), "an older build still joins");
        assert_eq!(guest.supports_peer(0, TERMINAL_CHOICE_FEATURE), on_host && on_guest);
    }
}

/// The ash and goo pile records (#6000) travel in the core's change and effect items, which
/// a game that does not know them drops whole: a lobby does not admit a mixed pair.
#[test]
fn a_lobby_does_not_admit_a_mixed_pair_for_ash_piles() {
    for old_host in [false, true] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        let older = if old_host { &mut host.offer } else { &mut guest.offer };
        older.without_feature(6000);
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.take_events(), [Event::Incompatible(Mismatch::Required(6000))]);
        assert_eq!(guest.id(), None);
        assert!(host.peers.is_empty());
    }
}

#[test]
fn guest_place_requires_matching_builds() {
    for missing_on_host in [false, true] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        let offer = if missing_on_host { &mut host.offer } else { &mut guest.offer };
        offer.without_guest_place();
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.take_events(), [Event::Incompatible(Mismatch::Required(features::GUEST_PLACE))]);
        assert!(host.peers.is_empty());
    }
}

#[test]
fn spawn_only_travels_from_the_host_with_guest_place_selected() {
    use crate::progress::Progress;
    for selected in [true, false] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !selected {
            host.offer.without_guest_place();
            guest.offer.without_guest_place();
        }
        let mut clock = Instant::now();
        guest.tick(clock);
        host.tick(clock);
        guest.tick(clock);
        assert_eq!(guest.id(), Some(1));
        assert_eq!(host.supports(addr(2), features::GUEST_PLACE), selected);
        assert_eq!(guest.supports(addr(1), features::GUEST_PLACE), selected);
        let spawn = Progress::Spawn { found: false, interior: false, cell: 0, feet: [0.0; 3], yaw: 0.0 };
        let item = Progress::For { to: 1, what: Box::new(spawn) }.encode();
        assert!(!guest.send_reliable(None, item.clone()));
        assert!(host.send_reliable(Some(1), item.clone()));
        assert_eq!(host.peers[0].rel.pending(), usize::from(selected));
        if !selected {
            // [design] An unsolicited Spawn must not block the next reliable item.
            assert!(host.peers[0].rel.push(item.clone()));
        }
        let next = Progress::Save { stamp: 1, kind: Progress::AUTO }.encode();
        assert!(host.send_reliable(Some(1), next.clone()));
        let seen = run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| {
            seen[1].iter().any(|e| matches!(e, Event::Reliable { item, .. } if item == &next))
        });
        assert_eq!(seen[1].contains(&Event::Reliable { id: 0, item }), selected);
    }
}

/// #10059: a placed blast's angles go to the guest that agreed to them; the other one gets
/// the same blast as an older build wrote it.
#[test]
fn a_placed_blasts_angles_go_only_to_the_guests_that_agreed_to_them() {
    use crate::repl::{pack_blast, Blast};
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let (mut new, mut old) = (guest(&hub, 2), guest(&hub, 3));
    old.offer.without_feature(features::BLAST_TURN);
    let mut clock = Instant::now();
    let welcomed = |events: &[Event]| events.iter().any(|e| matches!(e, Event::Welcomed(_)));
    run(&mut [&mut host, &mut new, &mut old], &mut clock, Duration::from_millis(10), |seen| seen[1..].iter().all(|s| welcomed(s)));
    let turned = Blast { explosion: 0x1234, pos: [1.0, 2.0, 3.0], look: Blast::OWN, turn: Some([0.0, 0.0, 0.5]) };
    let plain = pack_blast(&Blast { turn: None, ..turned });
    assert!(host.send_reliable(None, pack_blast(&turned)));
    let got = |events: &[Event]| events.iter().find_map(|e| if let Event::Reliable { item, .. } = e { Some(item.clone()) } else { None });
    let seen = run(&mut [&mut host, &mut new, &mut old], &mut clock, Duration::from_millis(10), |seen| seen[1..].iter().all(|s| got(s).is_some()));
    assert_eq!(got(&seen[1]), Some(pack_blast(&turned)));
    assert_eq!(got(&seen[2]), Some(plain));
}

#[test]
fn incompatible_rules_and_cores_never_allocate_a_slot() {
    for (side, reason) in [(0, Mismatch::Required(100001)), (1, Mismatch::Required(100001)), (1, Mismatch::Core)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        let offer = if side == 0 { &mut host.offer } else { &mut guest.offer };
        match reason {
            Mismatch::Required(id) => offer.require(id),
            Mismatch::Core => offer.other_core(),
        }
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.take_events(), [Event::Incompatible(reason)]);
        assert_eq!(guest.id(), None);
        assert!(host.peers.is_empty() && host.take_events().is_empty());
    }
}

/// Read the bytes before a new receiver could hide a bad send from the test.
fn next_state(session: &mut Session) -> PlayerState {
    let mut buf = [0; 1500];
    while let Some((n, _)) = session.transport.recv_from(&mut buf).unwrap() {
        if let Some(Msg::State { state, .. }) = decode(&buf[..n]) {
            return state;
        }
    }
    panic!("expected a state packet");
}

#[test]
fn mixed_weapon_check_builds_join_and_omit_joining() {
    for (host_has_it, guest_has_it) in [(false, true), (true, false), (true, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !host_has_it {
            host.offer.without(WEAPON_CHECK_FEATURE);
        } else if !guest_has_it {
            guest.offer.without(WEAPON_CHECK_FEATURE);
        } else {
            guest.offer.bump_revision(WEAPON_CHECK_FEATURE);
        }
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        let joining = PlayerState { more: more_flag::JOINING | more_flag::IN_MENU, ..state(1.0) };
        guest.set_state(joining);
        guest.tick(now);
        assert_eq!(guest.id(), Some(1));
        assert!(!guest.supports_peer(0, WEAPON_CHECK_FEATURE));
        assert!(!host.supports_peer(1, WEAPON_CHECK_FEATURE));
        assert_eq!(next_state(&mut host).more, more_flag::IN_MENU);
        // A peer that sets the bit anyway cannot influence the host's door checks.
        host.handle(&encode(&Msg::State { id: 1, seq: 10, state: joining }), addr(2), now);
        assert!(host.take_events().iter().any(|e| matches!(e, Event::State { id: 1, state, .. } if state.more == more_flag::IN_MENU)));
        guest.handle(&encode(&Msg::State { id: 0, seq: 10, state: joining }), addr(1), now);
        assert!(guest.take_events().iter().any(|e| matches!(e, Event::State { id: 0, state, .. } if state.more == more_flag::IN_MENU)));
    }
}

#[test]
fn only_the_agreeing_guest_gets_weapon_checks_and_only_the_host_sees_joining() {
    use crate::repl::{pack_effects, Effect};
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut new = guest(&hub, 2);
    let mut old = guest(&hub, 3);
    old.offer.without(WEAPON_CHECK_FEATURE);
    let mut now = Instant::now();
    new.tick(now);
    old.tick(now);
    host.tick(now);
    new.set_state(PlayerState { more: more_flag::JOINING, ..state(1.0) });
    new.tick(now);
    old.tick(now);
    host.tick(now);
    assert!(host.take_events().iter().any(|e| matches!(e, Event::State { id: 1, state, .. } if state.more == more_flag::JOINING)));
    assert_eq!(next_state(&mut old).more, 0);

    let checks = [
        Effect::DoorCheck { container: 3, cell: 4 },
        Effect::Checkpoint { cell: 4, container: 3, code: 40, except: 0, back: false },
        Effect::Checkpoint { cell: 4, container: 3, code: -1, except: 0, back: true },
    ];
    let item = pack_effects(&checks, crate::rel::ITEM_MAX).remove(0);
    assert!(host.send_reliable(None, item.clone()));
    assert_eq!(host.peers[0].rel.pending(), 1);
    assert_eq!(host.peers[1].rel.pending(), 0);
    // Bypass the sender. An unsolicited check must not swallow the music beside it.
    let music = Effect::Music { music: 7 };
    let mut mixed = checks.to_vec();
    mixed.push(music.clone());
    assert!(host.peers[1].rel.push(pack_effects(&mixed, crate::rel::ITEM_MAX).remove(0)));
    let seen = settle(&mut [&mut host, &mut new, &mut old], &mut now, Duration::from_millis(10));
    assert!(seen[1].contains(&Event::Reliable { id: 0, item }));
    let heard: Vec<_> = seen[2].iter().filter_map(|e| match e {
        Event::Reliable { item, .. } => crate::repl::unpack_effects(item),
        _ => None,
    }).flatten().collect();
    assert_eq!(heard, [music]);
}

#[test]
fn friendly_fire_effects_negotiates_required_and_rejects_unpatched_or_legacy_peers() {
    const FRIENDLY_FIRE_EFFECTS: u32 = 8119;
    use crate::repl::{pack_effects, unpack_effects, Effect};
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut good = guest(&hub, 2);
    let mut clock = Instant::now();
    run(&mut [&mut host, &mut good], &mut clock, Duration::from_millis(10), |seen| welcomed(&seen[1]));
    assert!(host.supports(addr(2), FRIENDLY_FIRE_EFFECTS));
    assert!(good.supports(addr(1), FRIENDLY_FIRE_EFFECTS));
    for item in pack_effects(&[Effect::HitCompanion { actor: 0, last: false }, Effect::HitCompanion { actor: 0x104C80, last: true }], crate::rel::ITEM_MAX) {
        assert!(host.send_reliable(Some(1), item));
    }
    let seen = settle(&mut [&mut host, &mut good], &mut clock, Duration::from_millis(10));
    let got: Vec<_> = seen[1]
        .iter()
        .filter_map(|e| match e {
            Event::Reliable { item, .. } => unpack_effects(item),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(got, vec![Effect::HitCompanion { actor: 0, last: false }, Effect::HitCompanion { actor: 0x104C80, last: true }]);

    // Peer missing 8119 (either side) or with a mismatched revision is refused with Incompatible without allocating a slot.
    for (host_missing, rev_mismatch) in [(false, false), (true, false), (false, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if host_missing {
            host.offer.without_feature(FRIENDLY_FIRE_EFFECTS);
        } else if rev_mismatch {
            guest.offer.bump_revision(FRIENDLY_FIRE_EFFECTS);
        } else {
            guest.offer.without_feature(FRIENDLY_FIRE_EFFECTS);
        }
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.take_events(), [Event::Incompatible(Mismatch::Required(FRIENDLY_FIRE_EFFECTS))]);
        assert_eq!(guest.id(), None);
        assert!(host.peers.is_empty());
    }

    // Legacy NVCO packets are ignored without allocating a slot.
    let mut legacy_hello = b"NVCO".to_vec();
    legacy_hello.extend_from_slice(&[255, 1]);
    legacy_hello.extend_from_slice(&99u64.to_le_bytes());
    host.handle(&legacy_hello, addr(3), clock);
    assert_eq!(host.peers.len(), 1);
}

#[test]
fn destroyed_doors_are_required_before_the_host_sends_destroyed_references() {
    use crate::repl::{pack_changes, Change, Value};
    for old_host in [false, true] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        let older = if old_host { &mut host.offer } else { &mut guest.offer };
        older.without_destroyed_doors();
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.take_events(), [Event::Incompatible(Mismatch::Required(6382))]);
        assert_eq!(guest.id(), None);
        assert!(host.peers.is_empty());

        let before = host.sent.borrow().get(&addr(2)).copied();
        let changes = [Change { reference: 0x0013_3881, value: Value::Destroyed(true) }];
        for item in pack_changes(&changes, 1100) {
            assert!(host.send_reliable(None, item));
        }
        host.tick(now + Duration::from_millis(100));
        assert_eq!(host.sent.borrow().get(&addr(2)).copied(), before);
    }
}

#[test]
fn late_join_cannot_downgrade_an_active_lobby() {
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut first = guest(&hub, 2);
    let mut late = guest(&hub, 3);
    host.offer.require(100001);
    first.offer.require(100001);
    let now = Instant::now();
    first.tick(now);
    host.tick(now);
    first.tick(now);
    assert_eq!(first.id(), Some(1));
    late.tick(now);
    host.tick(now);
    late.tick(now);
    assert_eq!(late.take_events(), [Event::Incompatible(Mismatch::Required(100001))]);
    assert_eq!(host.peers.len(), 1);
    let mut compatible = guest(&hub, 4);
    compatible.offer.require(100001);
    compatible.offer.without_voice();
    compatible.tick(now);
    host.tick(now);
    compatible.tick(now);
    assert_eq!(compatible.id(), Some(2));
    host.send_voice(vec![1]);
    first.tick(now);
    compatible.tick(now);
    assert!(voice(&first.take_events()));
    assert!(!voice(&compatible.take_events()));
}

fn offer_slot(g: &mut Session, given: u8, now: Instant) {
    let proof = secret().answer(2, Some(given));
    g.handle(&encode(&Msg::Welcome { id: given, proof, agreed: Offer::default() }), addr(1), now);
}

fn finish_profile(g: &mut Session, plugins: Vec<String>, now: Instant) {
    let profile = crate::join_error::JoinProfile::new("0.9.2", plugins);
    for page in join_diag::pack_profile(7, &profile) {
        g.handle(&encode(&Msg::JoinDiag(page)), addr(1), now);
    }
}

#[test]
fn a_restart_during_profile_verification_resumes_hello_and_discards_partial_pages() {
    let hub = Hub::new();
    let mut host = hub.endpoint(addr(1));
    let mut g = guest(&hub, 2);
    let now = Instant::now();
    g.set_join_profile("0.9.2", &[]);
    offer_slot(&mut g, 1, now);
    let plugins = (0..255).map(|i| format!("Plugin_{i:03}_LongName.esp")).collect();
    let pages = join_diag::pack_profile(3, &crate::join_error::JoinProfile::new("0.9.2", plugins));
    assert!(pages.len() > 1);
    g.handle(&encode(&Msg::JoinDiag(pages[0].clone())), addr(1), now);
    offer_slot(&mut g, 1, now);
    assert!(g.pending_welcome.as_ref().unwrap().assembler.is_some());
    g.handle(&encode(&Msg::Restarting), addr(1), now);
    assert!(g.pending_welcome.is_none());
    assert!(g.take_events().is_empty());
    let later = now + HELLO_EVERY;
    g.tick(later);
    let mut buf = [0; 1500];
    let (len, _) = host.recv_from(&mut buf).unwrap().unwrap();
    assert!(matches!(decode(&buf[..len]), Some(Msg::Hello { .. })));
    offer_slot(&mut g, 2, later);
    finish_profile(&mut g, vec![], later);
    assert_eq!(g.take_events(), [Event::Welcomed(2)]);
}

#[test]
fn a_reassigned_slot_waits_for_the_profile_before_host_back_or_state() {
    let hub = Hub::new();
    let mut g = guest(&hub, 2);
    let now = Instant::now();
    g.set_join_profile("0.9.2", &[]);
    g.set_state(state(1.0));
    offer_slot(&mut g, 1, now);
    finish_profile(&mut g, vec![], now);
    assert_eq!(g.take_events(), [Event::Welcomed(1)]);
    g.handle(&encode(&Msg::Restarting), addr(1), now);
    assert_eq!(g.take_events(), [Event::HostRestarting]);
    // [design] An answer and profile from the old run can arrive together.
    offer_slot(&mut g, 1, now);
    finish_profile(&mut g, vec![], now);
    assert!(g.host_agreement.is_none() && g.pending_welcome.is_none());
    assert!(g.take_events().is_empty());
    g.tick(now);
    offer_slot(&mut g, 2, now);
    let seq = g.seq;
    g.tick(now);
    assert_eq!(g.id(), None);
    assert_eq!(g.seq, seq);
    assert!(g.take_events().is_empty());
    finish_profile(&mut g, vec![], now);
    assert_eq!(g.id(), Some(2));
    assert_eq!(g.take_events(), [Event::HostBack, Event::Welcomed(2)]);

    // Two loads in a row: the last one returns the guest to its original slot.
    g.handle(&encode(&Msg::Restarting), addr(1), now);
    g.tick(now);
    offer_slot(&mut g, 1, now);
    g.handle(&encode(&Msg::Restarting), addr(1), now);
    g.tick(now);
    offer_slot(&mut g, 2, now);
    assert_eq!(g.take_events(), [Event::HostRestarting]);
    finish_profile(&mut g, vec![], now);
    assert_eq!(g.id(), Some(2));
    assert!(g.pending_welcome.is_none());
    assert!(g.take_events().contains(&Event::HostBack));
}

#[test]
fn a_provisional_guest_can_lose_the_host_or_receive_its_goodbye() {
    let hub = Hub::new();
    let mut g = guest(&hub, 2);
    let now = Instant::now();
    g.set_join_profile("0.9.2", &[]);
    offer_slot(&mut g, 1, now);
    g.tick(now + LOST_AFTER);
    assert!(g.pending_welcome.is_none() && g.host_agreement.is_none());
    offer_slot(&mut g, 1, now + LOST_AFTER);
    g.handle(&encode(&Msg::Bye { id: 0 }), addr(1), now + LOST_AFTER);
    assert!(g.pending_welcome.is_none());
    assert_eq!(g.take_events(), [Event::HostGone]);
}

#[test]
fn an_incompatible_restarting_host_can_still_explain_the_refusal() {
    let hub = Hub::new();
    let mut g = guest(&hub, 2);
    let now = Instant::now();
    offer_slot(&mut g, 1, now);
    g.handle(&encode(&Msg::Restarting), addr(1), now);
    let proof = secret().answer(2, None);
    let build = "0.9.2".to_owned();
    g.handle(&encode(&Msg::JoinDiag(DiagPacket::HostBuild { proof, build: build.clone() })), addr(1), now);
    assert_eq!(g.host_build, Some(build));
    g.handle(&encode(&Msg::Incompatible { proof, reason: Mismatch::Core }), addr(1), now);
    assert!(g.take_events().contains(&Event::Incompatible(Mismatch::Core)));
}

#[test]
fn an_answer_before_the_requested_hello_cannot_settle_the_old_slot() {
    let hub = Hub::new();
    let mut g = guest(&hub, 2);
    let now = Instant::now();
    g.set_join_profile("0.9.2", &[]);
    offer_slot(&mut g, 1, now);
    finish_profile(&mut g, vec![], now);
    assert_eq!(g.id(), Some(1));
    g.handle(&encode(&Msg::Who), addr(1), now);
    offer_slot(&mut g, 1, now);
    assert!(g.host_agreement.is_none());
    g.tick(now);
    offer_slot(&mut g, 2, now);
    finish_profile(&mut g, vec![], now);
    assert_eq!(g.id(), Some(2));
    offer_slot(&mut g, 1, now);
    assert_eq!(g.id(), Some(2));
}

#[test]
fn a_late_welcome_after_a_load_does_not_strand_scene_actors() {
    use crate::repl::{pack_changes, Change, Value};
    let hub = Hub::new();
    let mut g = guest(&hub, 2);
    let now = Instant::now();
    g.set_join_profile("0.9.2", &[]);
    offer_slot(&mut g, 1, now);
    finish_profile(&mut g, vec![], now);
    g.handle(&encode(&Msg::Restarting), addr(1), now);
    assert_eq!(g.take_events(), [Event::Welcomed(1), Event::HostRestarting]);

    // The other guest gets back first, so this guest changes slots.
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    host.set_join_profile("0.9.2", &[]);
    let mut other = guest(&hub, 3);
    other.tick(now);
    g.tick(now);
    host.tick(now);
    g.tick(now);
    assert_eq!(g.id(), Some(2));
    assert!(g.take_events().contains(&Event::HostBack));

    let story = crate::progress::encode_story(&[crate::story::StoryEntry::Dead { base: 7, count: 1 }]);
    assert!(host.send_reliable(Some(2), story.clone()));
    host.tick(now);
    g.tick(now);
    assert!(g.take_events().contains(&Event::Reliable { id: 0, item: story }));
    host.tick(now);
    assert_eq!(host.peers.iter().find(|p| p.id == 2).unwrap().rel.pending(), 0);

    // A second answer to Hello arrives after the host has retired item zero.
    offer_slot(&mut g, 2, now);
    // A copy from before the load still proves the same token.
    offer_slot(&mut g, 1, now);
    assert_eq!(g.id(), Some(2));
    assert!(g.pending_welcome.is_none());
    assert!(g.take_events().is_empty());
    let changes = [
        Change { reference: 9, value: Value::Enabled { enabled: true, deleted: false } },
        Change { reference: 9, value: Value::Anim { furniture: 0, weapon: 0, hostile: false, space: 8 } },
    ];
    let item = pack_changes(&changes, ITEM_MAX).remove(0);
    assert!(host.send_reliable(Some(2), item.clone()));
    host.send_actors(2, &[pose(9)]);
    host.tick(now);
    g.tick(now);
    let events = g.take_events();
    assert!(events.iter().any(|e| matches!(e, Event::Actors { poses, .. } if poses.as_slice() == [pose(9)])));
    assert!(events.contains(&Event::Reliable { id: 0, item }), "{events:?}");
    assert!(!events.contains(&Event::RelReset { id: 0 }));

    // A repeated Hello really can start a new stream in the same slot.
    let epoch = g.host_epoch.unwrap().wrapping_add(1);
    offer_slot(&mut g, 2, now);
    let frame = Frame { ack: 0, first: 0, items: vec![vec![7]] };
    g.handle(&encode(&Msg::Rel { epoch, frame }), addr(1), now);
    assert_eq!(g.take_events(), [Event::RelReset { id: 0 }, Event::Reliable { id: 0, item: vec![7] }]);
}

#[test]
fn a_restart_in_the_same_slot_checks_the_profile_before_reporting_host_back() {
    let hub = Hub::new();
    let mut g = guest(&hub, 2);
    let now = Instant::now();
    g.set_join_profile("0.9.2", &["one.esp".into()]);
    offer_slot(&mut g, 1, now);
    finish_profile(&mut g, vec!["one.esp".into()], now);
    assert_eq!(g.take_events(), [Event::Welcomed(1)]);
    g.handle(&encode(&Msg::Restarting), addr(1), now);
    g.tick(now);
    offer_slot(&mut g, 1, now);
    finish_profile(&mut g, vec!["one.esp".into()], now);
    assert_eq!(g.take_events(), [Event::HostRestarting, Event::HostBack]);
    g.handle(&encode(&Msg::Restarting), addr(1), now);
    g.tick(now);
    offer_slot(&mut g, 1, now);
    offer_slot(&mut g, 1, now);
    assert!(g.pending_welcome.as_ref().unwrap().same_slot);
    finish_profile(&mut g, vec!["other.esp".into()], now);
    let events = g.take_events();
    assert!(events.iter().any(|e| matches!(e, Event::JoinRejected(_))));
    assert!(!events.contains(&Event::HostBack));
    assert_eq!(g.id(), None);
}

#[test]
fn join_diag_wire_packets_round_trip() {
    let mut big_plugins = Vec::new();
    for i in 0..255 {
        big_plugins.push(format!("Plugin_{i:03}_LongName.esp"));
    }
    let pages = crate::net::join_diag::pack_profile(
        7,
        &crate::join_error::JoinProfile::new("0.9.2+nightly.12345", big_plugins.clone()),
    );
    assert!(pages.len() > 1, "expected multi-page packing for 255 plugins");
    for pkt in &pages {
        let bytes = encode(&Msg::JoinDiag(pkt.clone()));
        assert!(bytes.len() <= 1024);
        assert_eq!(decode(&bytes), Some(Msg::JoinDiag(pkt.clone())));
    }
    let hb = Msg::JoinDiag(DiagPacket::HostBuild { proof: 42, build: "0.9.2".into() });
    assert_eq!(decode(&encode(&hb)), Some(hb));
    let req = Msg::JoinDiag(DiagPacket::ProfileReq { serial: 7, page: 2 });
    assert_eq!(decode(&encode(&req)), Some(req));
}

#[test]
fn join_diag_rejects_mismatched_load_order_and_build() {
    use crate::join_error::JoinErrorDetail;

    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    host.set_join_profile(
        "0.9.2",
        &["FalloutNV.esm".into(), "DeadMoney.esm".into(), "HonestHearts.esm".into()],
    );
    let mut bad_order = guest(&hub, 2);
    bad_order.set_join_profile(
        "0.9.2",
        &["falloutnv.esm".into(), "HonestHearts.esm".into(), "ExtraMod.esp".into()],
    );

    let mut clock = Instant::now();
    let seen = run(&mut [&mut host, &mut bad_order], &mut clock, Duration::from_millis(10), |s| {
        s[1].iter().any(|e| matches!(e, Event::JoinRejected(_)))
    });
    assert!(!welcomed(&seen[1]), "guest must not welcome before profile passes");
    let rejected = seen[1].iter().find_map(|e| match e {
        Event::JoinRejected(err) => Some(err),
        _ => None,
    });
    let Some(err) = rejected else { panic!("expected JoinRejected") };
    match &err.detail {
        JoinErrorDetail::LoadOrderMismatch { diff: Some(diff), host_count: Some(3), guest_count: Some(3) } => {
            assert_eq!(diff.missing, vec!["DeadMoney.esm"]);
            assert_eq!(diff.extra, vec!["ExtraMod.esp"]);
            assert_eq!(diff.wrong_order.len(), 1);
            assert_eq!(diff.wrong_order[0].plugin, "HonestHearts.esm");
            assert_eq!((diff.wrong_order[0].guest_slot, diff.wrong_order[0].host_slot), (2, 3));
        }
        other => panic!("unexpected detail: {other:?}"),
    }
    assert_eq!(bad_order.id(), None);
    host.tick(clock);
    assert!(host.peers.is_empty(), "Bye from rejected guest should free host slot");

    let mut bad_build = guest(&hub, 3);
    bad_build.set_join_profile(
        "0.9.2+nightly.20261210.1",
        &["FalloutNV.esm".into(), "DeadMoney.esm".into(), "HonestHearts.esm".into()],
    );
    let seen = run(&mut [&mut host, &mut bad_build], &mut clock, Duration::from_millis(10), |s| {
        s[1].iter().any(|e| matches!(e, Event::JoinRejected(_)))
    });
    let rejected = seen[1].iter().find_map(|e| match e {
        Event::JoinRejected(err) => Some(err.detail.clone()),
        _ => None,
    });
    assert_eq!(
        rejected,
        Some(JoinErrorDetail::BuildMismatch { host_build: "0.9.2".into(), guest_build: "0.9.2+nightly.20261210.1".into() })
    );
}

#[test]
fn join_diag_accepts_large_identical_load_order_and_older_peers() {
    let big: Vec<String> = (0..255).map(|i| format!("Mod_{i:03}_Something.esp")).collect();
    let big_ci: Vec<String> = (0..255).map(|i| format!("mod_{i:03}_something.esp")).collect();
    for (host_diag, guest_diag) in [(true, true), (false, true), (true, false)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        host.set_join_profile("0.9.2", &big);
        guest.set_join_profile("0.9.2", &big_ci);
        if !host_diag {
            host.offer.without_join_diag();
        }
        if !guest_diag {
            guest.offer.without_join_diag();
        }
        host.set_state(state(1.0));
        guest.set_state(state(2.0));
        let mut clock = Instant::now();
        let has_state = |events: &[Event]| events.iter().any(|e| matches!(e, Event::State { .. }));
        run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |s| {
            has_state(&s[0]) && has_state(&s[1])
        });
        assert_eq!(guest.id(), Some(1));
        assert_eq!(host.supports(addr(2), features::JOIN_DIAG), host_diag && guest_diag);
    }
}

#[test]
fn incompatible_carries_host_build_when_join_diag_offered() {
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    host.set_join_profile("0.9.2+nightly.99", &[]);
    host.offer.other_core();
    let mut g = guest(&hub, 2);
    g.set_join_profile("0.9.1", &[]);
    let now = Instant::now();
    g.tick(now);
    host.tick(now);
    g.tick(now);
    assert_eq!(g.take_events(), [Event::Incompatible(Mismatch::Core)]);
    assert_eq!(g.host_build().as_deref(), Some("0.9.2+nightly.99"));
}

#[test]
fn join_diag_handles_long_plugin_names_via_lossless_hash() {
    use crate::join_error::JoinErrorDetail;

    let prefix = "VeryLongCommunityModCompilationPrefix_".repeat(4);
    assert!(prefix.len() > 128);
    let long_a = format!("{prefix}VariantA.esp");
    let long_a_upper = long_a.to_ascii_uppercase();
    let long_b = format!("{prefix}VariantB.esp");

    // Identical installs with >128-byte plugin filename connect cleanly despite wire truncation.
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut ok_guest = guest(&hub, 2);
    host.set_join_profile("0.9.2", &["FalloutNV.esm".into(), long_a.clone()]);
    ok_guest.set_join_profile("0.9.2", &["falloutnv.esm".into(), long_a_upper]);
    let mut clock = Instant::now();
    run(&mut [&mut host, &mut ok_guest], &mut clock, Duration::from_millis(10), |s| welcomed(&s[1]));
    assert_eq!(ok_guest.id(), Some(1));

    // Mismatched >128-byte filenames sharing the same 128-byte wire prefix still refuse!
    let mut bad_guest = guest(&hub, 3);
    bad_guest.set_join_profile("0.9.2", &["FalloutNV.esm".into(), long_b]);
    let seen = run(&mut [&mut host, &mut bad_guest], &mut clock, Duration::from_millis(10), |s| {
        s[1].iter().any(|e| matches!(e, Event::JoinRejected(_)))
    });
    assert!(!welcomed(&seen[1]));
    let rejected = seen[1].iter().find_map(|e| match e {
        Event::JoinRejected(err) => Some(&err.detail),
        _ => None,
    });
    assert!(matches!(rejected, Some(JoinErrorDetail::LoadOrderMismatch { .. })), "{rejected:?}");
    assert_eq!(bad_guest.id(), None);
}

#[test]
fn unknown_extensions_are_skipped_but_bad_lengths_count() {
    let (_, mut host, _, now) = host_with_raw_guest();
    let bad = host.bad_messages(1);
    let mut packet = encode(&Msg::Voice(VoiceFrame { player: 1, seq: 1, data: vec![1] }));
    packet[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
    host.handle(&packet, addr(2), now);
    assert_eq!(host.bad_messages(1), bad);
    assert!(host.take_events().is_empty());
    host.handle(&packet[..packet.len() - 1], addr(2), now);
    packet.push(0);
    host.handle(&packet, addr(2), now);
    packet.resize(12 + 1025, 0);
    packet[10..12].copy_from_slice(&1025u16.to_le_bytes());
    host.handle(&packet, addr(2), now);
    assert_eq!(host.bad_messages(1), bad + 3);
}

/// The end of a staked match rides in the table view's stake (revision 2; nvf-play
/// `coop_tables::StakeView`): a build that reads another layout, or settles by itself, may
/// not sit at the same table.
#[test]
fn the_table_games_are_required_at_one_revision_on_both_sides() {
    const TABLE_GAMES: u32 = 7767;
    for (host_has, guest_has, same_revision) in [(true, true, true), (true, false, true), (false, true, true), (true, true, false)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !host_has {
            host.offer.without_feature(TABLE_GAMES);
        }
        if !guest_has {
            guest.offer.without_feature(TABLE_GAMES);
        }
        if !same_revision {
            guest.offer.bump_revision(TABLE_GAMES);
        }
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        if host_has && guest_has && same_revision {
            assert_eq!(host.peers.len(), 1);
        } else {
            assert_eq!(guest.take_events(), [Event::Incompatible(Mismatch::Required(TABLE_GAMES))]);
            assert!(host.peers.is_empty());
        }
    }
}

#[test]
fn quest_log_gaps_negotiates_required_and_rejects_unpatched_or_legacy_peers() {
    const QUEST_LOG_GAPS: u32 = 8120;
    use crate::progress::{self, Item};
    use crate::story::StoryEntry;
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut good = guest(&hub, 2);
    let mut clock = Instant::now();
    run(&mut [&mut host, &mut good], &mut clock, Duration::from_millis(10), |seen| welcomed(&seen[1]));
    assert!(host.supports(addr(2), QUEST_LOG_GAPS));
    assert!(good.supports(addr(1), QUEST_LOG_GAPS));
    let target = StoryEntry::Target { quest: 0x0015_D980, slot: 0, objective: 10, target: 0x0015_D981, ignores_locks: true, at: Some((0x3C, [1.0, 2.0, 3.0])) };
    assert!(host.send_reliable(Some(1), progress::encode_story(std::slice::from_ref(&target))));
    let seen = settle(&mut [&mut host, &mut good], &mut clock, Duration::from_millis(10));
    let got: Vec<_> = seen[1]
        .iter()
        .filter_map(|e| match e {
            Event::Reliable { item, .. } => match progress::decode(item)? {
                Item::Story(entries) => Some(entries),
                _ => None,
            },
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(got, vec![target]);

    // Peer missing 8120 (either side) or with a mismatched revision is refused with Incompatible without allocating a slot.
    for (host_missing, rev_mismatch) in [(false, false), (true, false), (false, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if host_missing {
            host.offer.without_feature(QUEST_LOG_GAPS);
        } else if rev_mismatch {
            guest.offer.bump_revision(QUEST_LOG_GAPS);
        } else {
            guest.offer.without_feature(QUEST_LOG_GAPS);
        }
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.take_events(), [Event::Incompatible(Mismatch::Required(QUEST_LOG_GAPS))]);
        assert_eq!(guest.id(), None);
        assert!(host.peers.is_empty());
    }

    // Legacy NVCO packets are ignored without allocating a slot.
    let mut legacy_hello = b"NVCO".to_vec();
    legacy_hello.extend_from_slice(&[254, 1]);
    legacy_hello.extend_from_slice(&99u64.to_le_bytes());
    host.handle(&legacy_hello, addr(3), clock);
    assert_eq!(host.peers.len(), 1);
}

#[test]
fn a_selection_outside_the_offer_never_opens_gameplay() {
    let hub = Hub::new();
    let mut guest = guest(&hub, 2);
    guest.offer.without_voice();
    let now = Instant::now();
    let proof = secret().answer(2, Some(1));
    guest.handle(&encode(&Msg::Welcome { id: 1, proof, agreed: Offer::default() }), addr(1), now);
    guest.handle(&encode(&Msg::State { id: 0, seq: 1, state: state(1.0) }), addr(1), now);
    assert_eq!(guest.host_addr(), None);
    assert_eq!(guest.id(), None);
    assert!(guest.take_events().is_empty());
}

#[test]
fn party_guest_menu_negotiates_required_and_rejects_unpatched_or_legacy_peers() {
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut guest_ok = guest(&hub, 2);
    let mut clock = Instant::now();
    guest_ok.tick(clock);
    host.tick(clock);
    guest_ok.tick(clock);
    assert_eq!(guest_ok.id(), Some(1));
    assert!(host.supports(addr(2), features::PARTY_GUEST_MENU));
    assert!(guest_ok.supports(addr(1), features::PARTY_GUEST_MENU));

    // Positive negotiated flow: Party action payloads (item 0x40) transfer in both directions.
    let activate_item = vec![crate::repl::comp::ITEM, 41, 0, 0, 0, 0, 6, 1, 0, 0, 0, 0xA3, 0xCD, 0x0A, 0x00];
    let menu_reply_item = vec![crate::repl::comp::ITEM, 41, 1, 0, 0, 0, 17, 1, 0, 0, 0, 0, 0x87, 0xF6, 0x0A, 0x00, 3, 0, 0];
    assert!(guest_ok.send_reliable(None, activate_item.clone()));
    assert!(host.send_reliable(Some(1), menu_reply_item.clone()));
    run(&mut [&mut host, &mut guest_ok], &mut clock, Duration::from_millis(10), |seen| {
        let host_got = seen[0].iter().any(|e| matches!(e, Event::Reliable { id: 1, item } if item == &activate_item));
        let guest_got = seen[1].iter().any(|e| matches!(e, Event::Reliable { id: 0, item } if item == &menu_reply_item));
        host_got && guest_got
    });

    // Both mismatch directions (host missing 8122, guest missing 8122) and revision mismatch
    // refuse cleanly with Incompatible(Required(8122)) without allocating a slot.
    for (host_missing, rev_mismatch) in [(false, false), (true, false), (false, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest_bad = guest(&hub, 2);
        if host_missing {
            host.offer.without_feature(features::PARTY_GUEST_MENU);
        } else if rev_mismatch {
            guest_bad.offer.bump_revision(features::PARTY_GUEST_MENU);
        } else {
            guest_bad.offer.without_feature(features::PARTY_GUEST_MENU);
        }
        let now = Instant::now();
        guest_bad.tick(now);
        host.tick(now);
        guest_bad.tick(now);
        assert_eq!(guest_bad.take_events(), [Event::Incompatible(Mismatch::Required(features::PARTY_GUEST_MENU))]);
        assert_eq!(guest_bad.id(), None);
        assert!(host.peers.is_empty());
    }

    // Legacy NVCO packets are ignored without allocating a slot.
    let mut legacy_hello = b"NVCO".to_vec();
    legacy_hello.extend_from_slice(&[252, 1]);
    legacy_hello.extend_from_slice(&99u64.to_le_bytes());
    host.handle(&legacy_hello, addr(3), clock);
    assert_eq!(host.peers.len(), 1);
}

#[test]
fn moving_host_retries_a_lost_selection_before_resuming() {
    let (hub, _old, mut guest, now) = host_with_raw_guest();
    let mut moved = Session::host_on(Box::new(hub.endpoint(addr(3))), Box::new(secret()));
    moved.offer.without_voice();
    assert!(guest.move_host(addr(3)));
    guest.tick(now);
    moved.tick(now);
    let mut buf = [0; 1500];
    while guest.transport.recv_from(&mut buf).unwrap().is_some() {}
    assert!(guest.host_agreement.is_none());
    let later = now + HELLO_EVERY;
    guest.tick(later);
    moved.tick(later);
    guest.tick(later);
    assert!(guest.host_agreement.is_some());
    assert!(!guest.supports(addr(3), features::VOICE));
}

#[test]
fn renegotiation_pauses_senders_and_refusal_retires_peers() {
    let (hub, mut host, mut guest, now) = host_with_raw_guest();
    host.set_state(state(2.0));
    let mut clock = now;
    run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| seen[1].iter().any(|e| matches!(e, Event::State { id: 0, .. })));
    guest.send_hit(hit(1));
    assert!(!guest.world.hit_copies.is_empty());
    guest.handle(&encode(&Msg::Who), addr(1), clock);
    guest.send_hit(hit(2));
    assert!(guest.world.hit_copies.is_empty());
    assert!(!guest.send_voice(vec![1]));
    let seq = guest.seq;
    assert!(guest.send_reliable(None, vec![1]));
    let resent = guest.rel.resent;
    guest.tick(clock);
    guest.tick(clock + Duration::from_secs(2));
    assert_eq!(guest.seq, seq);
    assert_eq!(guest.rel.resent, resent);
    assert!(guest.move_host(addr(3)));
    let mut replacement = Session::host_on(Box::new(hub.endpoint(addr(3))), Box::new(secret()));
    replacement.offer.other_core();
    let later = clock + Duration::from_secs(3);
    guest.tick(later);
    replacement.tick(later);
    guest.tick(later);
    let events = guest.take_events();
    assert!(events.contains(&Event::Left(0)));
    assert!(events.contains(&Event::Incompatible(Mismatch::Core)));
    assert!(guest.peers.is_empty());
    assert_eq!(guest.id(), None);
}

fn item_uses(events: &[Event]) -> Vec<crate::item_use::ItemUse> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::ItemUse(u) => Some(*u),
            _ => None,
        })
        .collect()
}

#[test]
fn mixed_builds_share_state_and_only_send_negotiated_item_use() {
    use crate::item_use::use_kind;
    for (host_use, guest_use, rev_mismatch) in [(true, true, false), (false, true, false), (true, false, false), (true, true, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !host_use {
            host.offer.without_item_use();
        }
        if !guest_use {
            guest.offer.without_item_use();
        }
        if rev_mismatch {
            guest.offer.bump_revision(features::ITEM_USE);
        }
        host.set_state(state(1.0));
        guest.set_state(state(2.0));
        let mut clock = Instant::now();
        let has_state = |events: &[Event]| events.iter().any(|e| matches!(e, Event::State { .. }));
        run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| has_state(&seen[0]) && has_state(&seen[1]));
        let both = host_use && guest_use && !rev_mismatch;
        assert_eq!(host.supports(addr(2), features::ITEM_USE), both);
        assert_eq!(guest.supports(addr(1), features::ITEM_USE), both);
        let before = (host.sent.borrow().clone(), guest.sent.borrow().clone());
        assert!(host.send_item_use(use_kind::EAT));
        assert!(guest.send_item_use(use_kind::DRINK));
        if !both {
            assert_eq!(*host.sent.borrow(), before.0);
            assert_eq!(*guest.sent.borrow(), before.1);
        }
        host.tick(clock);
        guest.tick(clock);
        let host_got = item_uses(&host.take_events());
        let guest_got = item_uses(&guest.take_events());
        if both {
            assert_eq!(host_got, vec![crate::item_use::ItemUse { player: 1, seq: 0, kind: use_kind::DRINK }]);
            assert_eq!(guest_got, vec![crate::item_use::ItemUse { player: 0, seq: 0, kind: use_kind::EAT }]);
        } else {
            assert!(host_got.is_empty());
            assert!(guest_got.is_empty());
        }
    }
}

#[test]
fn relay_omits_unsupported_guest_and_unsolicited_item_use_is_inert() {
    use crate::item_use::{use_kind, ItemUse};
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut supported = guest(&hub, 2);
    let mut unsupported = guest(&hub, 3);
    unsupported.offer.without_item_use();
    let now = Instant::now();
    supported.tick(now);
    unsupported.tick(now);
    host.tick(now);
    supported.tick(now);
    unsupported.tick(now);
    assert_eq!(supported.id(), Some(1));
    assert_eq!(unsupported.id(), Some(2));
    assert!(host.supports(addr(2), features::ITEM_USE));
    assert!(!host.supports(addr(3), features::ITEM_USE));
    assert!(supported.send_item_use(use_kind::INJECT));
    host.tick(now);
    let got = item_uses(&host.take_events());
    assert_eq!(got, vec![ItemUse { player: 1, seq: 0, kind: use_kind::INJECT }]);
    let sent_to_unsupported = host.sent.borrow().get(&addr(3)).copied();
    host.relay_item_use(got[0].player, got[0]);
    assert_eq!(host.sent.borrow().get(&addr(3)).copied(), sent_to_unsupported, "no bytes sent to unsupported guest");
    unsupported.tick(now);
    assert!(item_uses(&unsupported.take_events()).is_empty());
    // An unsolicited optional-lane packet from an unsupported peer has no effect and no penalty.
    let bad = host.bad_messages(2);
    let unsolicited = encode(&Msg::ItemUse(ItemUse { player: 2, seq: 0, kind: use_kind::EAT }));
    host.handle(&unsolicited, addr(3), now);
    assert_eq!(host.bad_messages(2), bad);
    assert!(item_uses(&host.take_events()).is_empty());
}

#[test]
fn late_join_and_renegotiation_suppress_stale_item_uses() {
    use crate::item_use::use_kind;
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    host.set_state(state(1.0));
    // Host uses an item before any guest connects: nothing is queued or carried in PlayerState.
    assert!(host.send_item_use(use_kind::EAT));
    let mut late = guest(&hub, 2);
    let mut clock = Instant::now();
    run(&mut [&mut host, &mut late], &mut clock, Duration::from_millis(10), |seen| seen[1].iter().any(|e| matches!(e, Event::State { id: 0, .. })));
    assert!(item_uses(&late.take_events()).is_empty(), "late join sees no prior item use");
    // Renegotiation pauses local sends until a fresh Welcome arrives.
    late.handle(&encode(&Msg::Who), addr(1), clock);
    assert!(!late.send_item_use(use_kind::DRINK));
    clock += HELLO_EVERY;
    late.tick(clock);
    host.tick(clock);
    late.tick(clock);
    assert!(late.send_item_use(use_kind::DRINK));
    host.tick(clock);
    assert_eq!(item_uses(&host.take_events()), vec![crate::item_use::ItemUse { player: 1, seq: 0, kind: use_kind::DRINK }]);
}

/// #5213: a build with the shared roulette, slot and poker tables and one without them (main's)
/// never share a lobby: the one that joins is told the games disagree on feature 5213, no slot
/// is allocated, and nothing is heard from either side's gameplay. Main's own table games
/// (blackjack, matches: 7767) are a separate feature and stay agreed when this one is absent.
#[test]
fn a_build_without_the_casino_tables_is_refused_cleanly() {
    const CASINO_TABLES: u32 = 5213;
    const TABLE_GAMES: u32 = 7767;
    for host_has_it in [false, true] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        assert!(host.offer.has(CASINO_TABLES) && guest.offer.has(CASINO_TABLES), "this build declares it");
        assert!(host.offer.has(TABLE_GAMES) && guest.offer.has(TABLE_GAMES), "and main's table games beside it");
        if host_has_it { guest.offer.without(CASINO_TABLES) } else { host.offer.without(CASINO_TABLES) }
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.take_events(), [Event::Incompatible(Mismatch::Required(CASINO_TABLES))], "host has it: {host_has_it}");
        assert_eq!(guest.id(), None);
        assert!(host.peers.is_empty() && host.take_events().is_empty());
    }
}

fn sneak_views(events: &[Event]) -> Vec<crate::sneak::SneakView> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Sneak(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}

/// The host's sneak view of a guest (#8176) reaches that guest alone, only over the
/// negotiated lane, the newest once; a guest cannot send one.
#[test]
fn the_sneak_view_goes_to_its_own_guest_on_the_negotiated_lane_only() {
    use crate::sneak::SneakView;
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut a = guest(&hub, 2);
    let mut b = guest(&hub, 3);
    let mut old = guest(&hub, 4);
    old.offer.without_sneak();
    let now = Instant::now();
    for s in [&mut a, &mut b, &mut old] {
        s.tick(now);
    }
    host.tick(now);
    for s in [&mut a, &mut b, &mut old] {
        s.tick(now);
    }
    assert_eq!((a.id(), b.id(), old.id()), (Some(1), Some(2), Some(3)));
    assert!(host.supports(addr(2), features::SNEAK) && !host.supports(addr(4), features::SNEAK));
    for s in [&mut a, &mut b, &mut old] {
        s.take_events();
    }
    let seen = SneakView { seq: 0, fighting: 0x0010_4F0A, searching: 0, detected_by: vec![0x0010_4F0A] };
    host.send_sneak(1, seen.clone());
    host.send_sneak(1, SneakView { detected_by: vec![0x0010_4F0A, 0x0001_0203], ..seen.clone() });
    let to_old = host.sent.borrow().get(&addr(4)).copied();
    host.send_sneak(3, seen.clone());
    assert_eq!(host.sent.borrow().get(&addr(4)).copied(), to_old, "no bytes to a guest without the lane");
    // Not a guest's to send.
    assert!(a.supports(addr(1), features::SNEAK));
    a.send_sneak(0, seen.clone());
    a.tick(now);
    b.tick(now);
    old.tick(now);
    let got = sneak_views(&a.take_events());
    assert_eq!(got.len(), 1, "the newer replaces the waiting one: {got:?}");
    assert_eq!(got[0].detected_by, vec![0x0010_4F0A, 0x0001_0203]);
    assert!(sneak_views(&b.take_events()).is_empty(), "another guest's view is not this one's");
    assert!(sneak_views(&old.take_events()).is_empty());
    // A guest's sneak packet at the host is dropped as the host's own kind.
    let bad = host.bad_messages(1);
    host.handle(&encode(&Msg::Sneak(seen)), addr(2), now);
    assert!(sneak_views(&host.take_events()).is_empty());
    assert_eq!(host.bad_messages(1), bad + 1);
}

/// A host's restart for a load goes only to a guest that agreed to it (#5908): one without
/// the feature hears nothing, and finds the host lost as before.
#[test]
fn a_restart_is_told_only_to_a_guest_with_the_feature() {
    for guest_has in [true, false] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !guest_has {
            guest.offer.without(features::RESTART);
        }
        host.set_state(state(1.0));
        guest.set_state(state(2.0));
        let mut clock = Instant::now();
        let has_state = |events: &[Event]| events.iter().any(|e| matches!(e, Event::State { .. }));
        run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| has_state(&seen[0]) && has_state(&seen[1]));
        assert_eq!(host.supports(addr(2), features::RESTART), guest_has);
        let before = host.sent.borrow().clone();
        host.restarting();
        if !guest_has {
            assert_eq!(*host.sent.borrow(), before, "nothing sent to a guest without the feature");
        }
        guest.tick(clock);
        assert_eq!(guest.take_events().contains(&Event::HostRestarting), guest_has);
    }
}

/// #9147: the host's stealth-field snapshot reaches a guest that negotiated the lane, once
/// across its copies and replacing the last; a guest or host without it neither sends nor
/// hears one, and the rest of the link goes on.
#[test]
fn stealth_fields_go_only_on_the_negotiated_lane() {
    use crate::stealth::Cloaked;
    let stealth = |events: Vec<Event>| events.into_iter().filter_map(|e| match e {
        Event::Stealth(f) => Some(f.actors),
        _ => None,
    }).collect::<Vec<_>>();
    for (host_has, guest_has) in [(true, true), (false, true), (true, false)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !host_has {
            host.offer.without_feature(features::STEALTH);
        }
        if !guest_has {
            guest.offer.without_feature(features::STEALTH);
        }
        host.set_state(state(1.0));
        guest.set_state(state(2.0));
        let mut clock = Instant::now();
        let has_state = |events: &[Event]| events.iter().any(|e| matches!(e, Event::State { .. }));
        run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| has_state(&seen[0]) && has_state(&seen[1]));
        let both = host_has && guest_has;
        let cloaked = vec![Cloaked { reference: 0x000B_9A2D, chameleon: 75, shaders: vec![0x0015_8A64] }];
        assert_eq!(host.send_stealth(1, cloaked.clone(), true), both);
        assert!(!guest.send_stealth(0, cloaked.clone(), true), "a guest sends none");
        guest.tick(clock);
        assert_eq!(stealth(guest.take_events()), if both { vec![cloaked.clone()] } else { Vec::new() }, "taken once across its copies");
        // Two snapshots before the guest reads: only the newest waits.
        assert_eq!(host.send_stealth(1, Vec::new(), true), both);
        assert_eq!(host.send_stealth(1, cloaked.clone(), false), both);
        guest.tick(clock);
        assert_eq!(stealth(guest.take_events()), if both { vec![cloaked] } else { Vec::new() });
        host.tick(clock);
        assert!(!host.take_events().iter().any(|e| matches!(e, Event::Stealth(_))));
        assert!(host.bad_messages(1) == 0, "the host refused nothing");
    }
}

/// #9276: the host's out-cold snapshot reaches a guest that negotiated the lane, once
/// across its copies and replacing the last; a guest or host without it neither sends nor
/// hears one, and the rest of the link goes on.
#[test]
fn out_cold_actors_go_only_on_the_negotiated_lane() {
    use crate::out_cold::{flag, Downed};
    let out_cold = |events: Vec<Event>| {
        events
            .into_iter()
            .filter_map(|e| match e {
                Event::OutCold(f) => Some(f.actors),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for (host_has, guest_has) in [(true, true), (false, true), (true, false)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !host_has {
            host.offer.without_feature(features::OUT_COLD);
        }
        if !guest_has {
            guest.offer.without_feature(features::OUT_COLD);
        }
        host.set_state(state(1.0));
        guest.set_state(state(2.0));
        let mut clock = Instant::now();
        let has_state = |events: &[Event]| events.iter().any(|e| matches!(e, Event::State { .. }));
        run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| has_state(&seen[0]) && has_state(&seen[1]));
        let both = host_has && guest_has;
        // Two Vault 22 Spore Carriers set unconscious by their ambush script, one of them
        // also off the host's compass.
        let downed = vec![Downed { reference: 0x000F_3D6D, flags: flag::UNCONSCIOUS }, Downed { reference: 0x000F_3D74, flags: flag::UNCONSCIOUS | flag::OFF_COMPASS }];
        assert_eq!(host.send_out_cold(1, downed.clone(), true), both);
        assert!(!guest.send_out_cold(0, downed.clone(), true), "a guest sends none");
        guest.tick(clock);
        assert_eq!(out_cold(guest.take_events()), if both { vec![downed.clone()] } else { Vec::new() }, "taken once across its copies");
        // Two snapshots before the guest reads: only the newest waits (the carriers woke).
        assert_eq!(host.send_out_cold(1, downed.clone(), true), both);
        assert_eq!(host.send_out_cold(1, Vec::new(), false), both);
        guest.tick(clock);
        assert_eq!(out_cold(guest.take_events()), if both { vec![Vec::new()] } else { Vec::new() });
        host.tick(clock);
        assert!(!host.take_events().iter().any(|e| matches!(e, Event::OutCold(_))));
        assert!(host.bad_messages(1) == 0, "the host refused nothing");
    }
}

fn reward_earlies(events: &[Event]) -> Vec<crate::reward_early::RewardEarly> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::RewardEarly(r) => Some(*r),
            _ => None,
        })
        .collect()
}

#[test]
fn mixed_builds_share_state_and_only_send_negotiated_reward_early() {
    use crate::reward_early::RewardEarly;
    for (host_early, guest_early, rev_mismatch) in [(true, true, false), (false, true, false), (true, false, false), (true, true, true)] {
        let hub = Hub::new();
        let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
        let mut guest = guest(&hub, 2);
        if !host_early {
            host.offer.without_reward_early();
        }
        if !guest_early {
            guest.offer.without_reward_early();
        }
        if rev_mismatch {
            guest.offer.bump_revision(features::REWARD_EARLY);
        }
        host.set_state(state(1.0));
        guest.set_state(state(2.0));
        let mut clock = Instant::now();
        let has_state = |events: &[Event]| events.iter().any(|e| matches!(e, Event::State { .. }));
        run(&mut [&mut host, &mut guest], &mut clock, Duration::from_millis(10), |seen| has_state(&seen[0]) && has_state(&seen[1]));
        let both = host_early && guest_early && !rev_mismatch;
        assert_eq!(host.supports(addr(2), features::REWARD_EARLY), both);
        assert_eq!(guest.supports(addr(1), features::REWARD_EARLY), both);
        let r = RewardEarly { quest: 0x0010_4C1D, award: 100, xp: 250, caps: 50 };
        let before = host.sent.borrow().clone();
        assert!(host.send_reward_early(r));
        assert!(!guest.send_reward_early(r), "host-only message");
        if !both {
            assert_eq!(*host.sent.borrow(), before, "no bytes sent when 8652 is not agreed");
        }
        guest.tick(clock);
        let guest_got = reward_earlies(&guest.take_events());
        if both {
            assert_eq!(guest_got, vec![r]);
        } else {
            assert!(guest_got.is_empty());
        }
    }
}

#[test]
fn mixed_lobby_sends_reward_early_only_to_agreed_guest_and_drops_unagreed_receive() {
    use crate::reward_early::RewardEarly;
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut supported = guest(&hub, 2);
    let mut unsupported = guest(&hub, 3);
    unsupported.offer.without_reward_early();
    let now = Instant::now();
    supported.tick(now);
    unsupported.tick(now);
    host.tick(now);
    supported.tick(now);
    unsupported.tick(now);
    assert_eq!(supported.id(), Some(1));
    assert_eq!(unsupported.id(), Some(2));
    assert!(host.supports(addr(2), features::REWARD_EARLY));
    assert!(!host.supports(addr(3), features::REWARD_EARLY));
    let r = RewardEarly { quest: 0x0010_4C1D, award: 100, xp: 300, caps: 25 };
    let sent_to_unsupported = host.sent.borrow().get(&addr(3)).copied();
    assert!(host.send_reward_early(r));
    assert_eq!(host.sent.borrow().get(&addr(3)).copied(), sent_to_unsupported, "no bytes sent to unsupported guest");
    supported.tick(now);
    unsupported.tick(now);
    assert_eq!(reward_earlies(&supported.take_events()), vec![r]);
    assert!(reward_earlies(&unsupported.take_events()).is_empty());
    // An unsolicited 8652 packet arriving on an unagreed link is dropped silently on both sides.
    let raw = encode(&Msg::RewardEarly(r));
    unsupported.handle(&raw, addr(1), now);
    assert!(reward_earlies(&unsupported.take_events()).is_empty());
    let bad = host.bad_messages(2);
    host.handle(&raw, addr(3), now);
    assert_eq!(host.bad_messages(2), bad);
    assert!(reward_earlies(&host.take_events()).is_empty());
}

/// A lobby of a guest with award numbers, one without the feature and one of another
/// revision of it: each gets every reward once, live and in a catch-up, in the form it reads.
#[test]
fn a_reward_names_its_award_only_to_a_guest_that_agreed() {
    use crate::progress::Progress;
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut guests = [guest(&hub, 2), guest(&hub, 3), guest(&hub, 4)];
    guests[1].offer.without_reward_early();
    guests[2].offer.bump_revision(features::REWARD_EARLY);
    let mut now = Instant::now();
    guests.iter_mut().for_each(|g| g.tick(now));
    host.tick(now);
    guests.iter_mut().for_each(|g| g.tick(now));
    let reward = |award| Progress::Reward { quest: 0x0010_4C1D, award, xp: 150, caps: 25 };
    let caught_up = |to, award| Progress::For { to, what: Box::new(reward(award)) };
    assert!(host.send_reliable(None, reward(9).encode()));
    for to in 1..=3 {
        assert!(host.send_reliable(Some(to), caught_up(to, 9).encode()));
    }
    now += Duration::from_millis(10);
    host.tick(now);
    for (g, (to, award)) in guests.iter_mut().zip([(1, 9), (2, 0), (3, 0)]) {
        g.tick(now);
        assert_eq!(g.id(), Some(to));
        let got: Vec<_> = g.take_events().into_iter().filter_map(|e| if let Event::Reliable { item, .. } = e { Some(item) } else { None }).collect();
        assert_eq!(got, vec![reward(award).encode(), caught_up(to, award).encode()], "guest {to}");
    }
}

/// A numbered reward on a link that did not agree to it is dropped, and what follows is not.
#[test]
fn an_unagreed_numbered_reward_is_dropped_and_the_stream_goes_on() {
    use crate::progress::Progress;
    let hub = Hub::new();
    let mut host = Session::host_on(Box::new(hub.endpoint(addr(1))), Box::new(secret()));
    let mut guest = guest(&hub, 2);
    guest.offer.without_reward_early();
    let mut now = Instant::now();
    guest.tick(now);
    host.tick(now);
    guest.tick(now);
    let after = Progress::Reload { stamp: 1 }.encode();
    assert!(host.peers[0].rel.push(Progress::Reward { quest: 1, award: 1, xp: 1, caps: 0 }.encode()));
    assert!(host.peers[0].rel.push(after.clone()));
    now += Duration::from_millis(10);
    host.tick(now);
    guest.tick(now);
    let got: Vec<_> = guest.take_events().into_iter().filter_map(|e| if let Event::Reliable { item, .. } = e { Some(item) } else { None }).collect();
    assert_eq!(got, vec![after]);
}
