use super::super::{draw_joint, evaluate_rig_blend_tree, JointSample, RigJointOverride, RigTracks};
use super::*;
use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
use fnv_codemod::phase3e::RigDrawing;
use nvf_assets::actor::PreparedSkeleton;
use nvf_play::tick_interp::{TickClock, TickTrack};

const STEPS_A_SECOND: f64 = 60.0;
const RINGS: usize = 12;
const GAP: f32 = 18.0;
/// In the hand, on its own axes.
const HOLD: Vec3 = Vec3::new(6.0, 1.9, -3.2);

fn key() -> (OwnerScope, HandleToken) {
    let owner = OwnerScope::new(SessionEpoch(1), "test", InstanceGeneration(1), TierKind::Gameplay);
    (owner, HandleToken::new(1).unwrap())
}

fn ring(i: usize) -> String {
    format!("Ring{i}")
}

fn tie(pos: Vec3) -> JointTie {
    JointTie {
        actor: PLAYER_REF,
        bone: "Bip01 R Hand".into(),
        first_person: None,
        pos: pos.to_array(),
        rot: None,
        follow: (1..RINGS).map(ring).collect(),
        weight: 1.0,
    }
}

/// A world with a flat rope (every ring hangs from the root) and the player's arms, drawn
/// larger by the node they hang from as the view's lens does.
struct Scene {
    app: App,
    lens: Entity,
    hand: Entity,
    rings: Vec<Entity>,
}

impl Scene {
    fn new() -> Self {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::transform::TransformPlugin))
            .init_resource::<AnimIkRuntime>()
            .add_systems(PostUpdate, hold_tied_joints.after(bevy::transform::TransformSystems::Propagate));
        let world = app.world_mut();
        let root = world.spawn(Transform::IDENTITY).id();
        let rings: Vec<Entity> = (0..RINGS).map(|_| world.spawn((Transform::IDENTITY, ChildOf(root))).id()).collect();
        let lens = world.spawn(Transform::from_scale(Vec3::new(1.3, 1.0, 1.3))).id();
        let arms = world.spawn((Transform::IDENTITY, ChildOf(lens))).id();
        let hand = world.spawn((Transform::IDENTITY, ChildOf(arms))).id();
        let body = world.spawn(Transform::IDENTITY).id();
        let mut player = PlayerBody::for_extra_camera_test(body, arms, true);
        let skeleton = PreparedSkeleton {
            names: vec![None, Some("Bip01 R Hand".into())],
            parents: vec![None, Some(0)],
            locals: vec![Transform::IDENTITY; 2],
            bind_world: vec![Affine3A::IDENTITY; 2],
            by_name: [("Bip01 R Hand".to_string(), 1)].into_iter().collect(),
            bbx_half_width: None,
        };
        player.set_first_person_bones_for_test(skeleton, vec![arms, hand]);
        world.insert_resource(player);
        let (owner, token) = key();
        let rig = LiveSkinnedRig {
            owner: owner.clone(),
            root,
            root_transform: Transform::IDENTITY,
            node_entities: rings.iter().copied().enumerate().collect(),
            node_base_transforms: (0..RINGS).map(|i| (i, Transform::IDENTITY)).collect(),
            node_parents: (0..RINGS).map(|i| (i, None)).collect(),
            named_nodes: (0..RINGS).map(|i| (ring(i), i)).collect(),
            animations: Vec::new(),
            active_clips: Vec::new(),
            joint_overrides: BTreeMap::new(),
            tracks: RigTracks::default(),
            morphs: Vec::new(),
            vats_ref_id: None,
            bounds: None,
            hit_material: None,
        };
        world.resource_mut::<AnimIkRuntime>().rigs.insert((owner, token), rig);
        Self { app, lens, hand, rings }
    }

    fn tie(&mut self, joint: &str, tie: Option<JointTie>) {
        change(&mut self.app.world_mut().resource_mut::<AnimIkRuntime>(), key(), joint, tie);
    }

    fn write(&mut self, places: &[Vec3]) {
        let mut runtime = self.app.world_mut().resource_mut::<AnimIkRuntime>();
        let rig = runtime.rigs.get_mut(&key()).unwrap();
        for (i, place) in places.iter().enumerate() {
            let value = RigJointOverride { rot_euler_deg: [0.0; 3], pos_offset: place.to_array(), weight: 1.0 };
            rig.joint_overrides.insert(i, value);
            rig.tracks.joints.entry(i).or_default().write(value.into());
        }
    }

    /// Lay the rig out for `clock` as the engine does, then draw. Where the rings were put before
    /// the ties, and where they are drawn.
    fn draw(&mut self, clock: TickClock) -> (Vec<Vec3>, Vec<Vec3>) {
        let world = self.app.world_mut();
        let poses = evaluate_rig_blend_tree(&world.resource::<AnimIkRuntime>().rigs[&key()], Some(clock), false);
        for (i, pose) in &poses {
            world.get_mut::<Transform>(self.rings[*i]).unwrap().set_if_neq(*pose);
        }
        self.app.update();
        let drawn = self.rings.iter().map(|&e| self.at(e).translation()).collect();
        (poses.values().map(|p| p.translation).collect(), drawn)
    }

    fn at(&self, entity: Entity) -> GlobalTransform {
        *self.app.world().get::<GlobalTransform>(entity).unwrap()
    }
}

/// A clock of frames, each with the steps it takes. The mod hears of them in the next frame.
struct Frames {
    time: f64,
    steps: u64,
}

impl Frames {
    fn next(&mut self, seconds: f64) -> (TickClock, u64) {
        let before = self.steps;
        self.time += seconds * STEPS_A_SECOND;
        self.steps = self.time.floor() as u64;
        (TickClock { tick: self.steps, alpha: self.time.fract() as f32 }, before)
    }
}

/// The rope from `start`, straight or in tight bends.
fn rope(start: Vec3, bent: bool) -> Vec<Vec3> {
    let mut at = start;
    (0..RINGS).map(|i| {
        let here = at;
        let turn = if bent { (i as f32 * 1.9).sin() * 1.4 } else { 0.15 };
        at += Quat::from_rotation_z(turn) * Vec3::X * GAP;
        here
    }).collect()
}

fn widest(places: &[Vec3]) -> f32 {
    places.windows(2).map(|p| p[0].distance(p[1])).fold(0.0, f32::max)
}

#[test]
fn a_rope_stays_whole_and_in_a_moving_hand() {
    for drawing in [RigDrawing::Between, RigDrawing::Written] {
        for frame_ms in [7.0, 16.0, 33.0] {
            let mut scene = Scene::new();
            scene.app.world_mut().resource_mut::<AnimIkRuntime>().rigs.get_mut(&key()).unwrap().tracks.drawing = drawing;
            scene.tie("Ring0", Some(tie(HOLD)));
            let mut frames = Frames { time: 0.0, steps: 0 };
            let mut seen = HOLD;
            let (mut told, mut missed) = (0, 0.0_f32);
            for frame in 0..240 {
                let (clock, before) = frames.next(frame_ms / 1000.0);
                // The mod writes one rope for each step told of, from the hand it last saw.
                // Its shape changes at once every quarter of a second.
                for step in told + 1..=before {
                    scene.write(&rope(seen, (step / 15) % 2 == 1));
                }
                told = before;
                {
                    let mut runtime = scene.app.world_mut().resource_mut::<AnimIkRuntime>();
                    let tracks = &mut runtime.rigs.get_mut(&key()).unwrap().tracks;
                    tracks.lag.note(clock.tick, before);
                    tracks.commit(before);
                }
                // The arm moves and the view swings every frame.
                let t = (frames.time / STEPS_A_SECOND) as f32;
                *scene.app.world_mut().get_mut::<Transform>(scene.hand).unwrap() =
                    Transform::from_xyz(30.0 * (t * 9.0).sin(), 12.0 * (t * 7.0).cos(), 10.0).with_rotation(Quat::from_rotation_z((t * 8.0).sin()));
                scene.app.world_mut().get_mut::<Transform>(scene.lens).unwrap().rotation = Quat::from_rotation_y((t * 5.0).sin() * 0.3);
                let (laid, drawn) = scene.draw(clock);
                seen = scene.at(scene.hand).transform_point(HOLD);
                if frame < 10 {
                    continue; // nothing written yet
                }
                assert!(drawn[0].distance(seen) < 0.01, "{drawing:?} {frame_ms} ms, frame {frame}: {} from the hand", drawn[0].distance(seen));
                assert!(widest(&laid) < GAP + 0.01, "{drawing:?} {frame_ms} ms, frame {frame}: torn between two shapes");
                // A shift of `s` over a rope `l` long opens a gap by at most `s / l` of itself.
                let length: f32 = laid.windows(2).map(|p| p[0].distance(p[1])).sum();
                let most = widest(&laid) * (1.0 + laid[0].distance(seen) / length) + 0.01;
                assert!(widest(&drawn) <= most, "{drawing:?} {frame_ms} ms, frame {frame}: a gap of {} for {most}", widest(&drawn));
                assert!(drawn[RINGS - 1].distance(laid[RINGS - 1]) < 0.01, "the far end stays");
                missed = missed.max(laid[0].distance(seen));
            }
            assert!(missed > 1.0, "without the tie the end leaves the hand ({missed})");
        }
    }
}

#[test]
fn drawn_between_its_writes_a_rig_moves_evenly_and_never_past_them() {
    for frame_ms in [7.0, 16.0, 33.0] {
        // Told in the next frame, and told at once.
        for late in [true, false] {
            let mut tracks = RigTracks { drawing: RigDrawing::Between, ..Default::default() };
            let mut frames = Frames { time: 0.0, steps: 0 };
            let (mut told, mut last) = (0, None::<f64>);
            let write = |step: u64| RigJointOverride { rot_euler_deg: [0.0; 3], pos_offset: [step as f32, 0.0, 0.0], weight: 1.0 };
            for frame in 0..200 {
                let (clock, before) = frames.next(frame_ms / 1000.0);
                let answered = if late { before } else { clock.tick };
                for step in told + 1..=answered {
                    tracks.joints.entry(0).or_default().write(write(step).into());
                }
                told = told.max(answered);
                tracks.lag.note(clock.tick, answered);
                tracks.commit(answered);
                let x = f64::from(tracks.joint(0, write(told), Some(clock)).offset.x);
                assert!(x <= told as f64 + 1e-3, "{frame_ms} ms: {x} is past {told}");
                if frame > 20 {
                    let went = x - last.unwrap();
                    assert!((went - frame_ms * STEPS_A_SECOND / 1000.0).abs() < 0.01, "{frame_ms} ms late {late}, frame {frame}: went {went}");
                }
                last = Some(x);
            }
        }
    }
}

#[test]
fn a_rig_is_drawn_ahead_unless_told_otherwise() {
    let at = |x: f32| RigJointOverride { rot_euler_deg: [0.0, x, 0.0], pos_offset: [x, 0.0, 0.0], weight: 1.0 };
    let mut tracks = RigTracks::default();
    let mut alone = TickTrack::<JointSample>::default();
    for (tick, x) in [(1, 0.0), (2, 3.0), (3, 8.0), (4, 13.0)] {
        tracks.joints.entry(0).or_default().write(at(x).into());
        alone.write(at(x).into());
        tracks.lag.note(tick + 2, tick);
        tracks.commit(tick);
        alone.commit_persistent(tick);
        for alpha in [0.0, 0.4, 0.9] {
            let clock = TickClock { tick: tick + 2, alpha };
            let drawn = tracks.joint(0, at(x), Some(clock));
            let expected = draw_joint(&alone, clock.render_time()).unwrap();
            assert_eq!((drawn.offset, drawn.rotation), (expected.offset, expected.rotation));
        }
    }
    let clock = Some(TickClock { tick: 6, alpha: 0.9 });
    assert!(tracks.joint(0, at(13.0), clock).offset.x > 13.0);
    for drawing in [RigDrawing::Between, RigDrawing::Written] {
        tracks.drawing = drawing;
        assert!(tracks.joint(0, at(13.0), clock).offset.x <= 13.0);
    }
}

#[test]
fn a_tie_turns_fades_and_lets_go() {
    let mut scene = Scene::new();
    let places = rope(Vec3::ZERO, false);
    scene.write(&places);
    scene.app.world_mut().resource_mut::<AnimIkRuntime>().rigs.get_mut(&key()).unwrap().tracks.commit(1);
    let clock = TickClock { tick: 1, alpha: 1.0 };
    let hand = Transform::from_xyz(0.0, 40.0, 0.0).with_rotation(Quat::from_rotation_y(0.5));
    *scene.app.world_mut().get_mut::<Transform>(scene.hand).unwrap() = hand;

    let turn = Quat::from_rotation_x(0.8);
    scene.tie("ring0", Some(JointTie { rot: Some(turn.to_array()), ..tie(Vec3::ZERO) }));
    let (_, drawn) = scene.draw(clock);
    assert!(drawn[0].distance(hand.translation) < 1e-3);
    let bone_turn = scene.at(scene.hand).rotation();
    assert!(scene.at(scene.rings[0]).rotation().angle_between(bone_turn * turn) < 1e-3);
    // The joints that give way keep their own turn.
    assert!(scene.at(scene.rings[1]).rotation().angle_between(Quat::IDENTITY) < 1e-3);

    scene.tie("Ring0", Some(JointTie { weight: 0.5, ..tie(Vec3::ZERO) }));
    let (_, drawn) = scene.draw(clock);
    assert!(drawn[0].distance(hand.translation * 0.5) < 1e-3, "{:?}", drawn[0]);

    // No such bone, then no tie: exactly as written.
    scene.tie("Ring0", Some(JointTie { bone: "Tail".into(), ..tie(Vec3::ZERO) }));
    assert_eq!(scene.draw(clock).1, places);
    scene.tie("Ring0", Some(tie(Vec3::ZERO)));
    assert_ne!(scene.draw(clock).1, places);
    scene.tie("Ring0", None);
    assert_eq!(scene.draw(clock).1, places);
    assert!(scene.app.world().resource::<AnimIkRuntime>().ties.is_empty());
}

#[test]
fn what_hangs_from_a_tied_joint_goes_with_it() {
    let mut scene = Scene::new();
    let world = scene.app.world_mut();
    let hanging = world.spawn((Transform::from_xyz(0.0, 0.0, 5.0), ChildOf(scene.rings[0]))).id();
    *world.get_mut::<Transform>(scene.hand).unwrap() = Transform::from_xyz(0.0, 25.0, 0.0);
    scene.tie("Ring0", Some(tie(Vec3::ZERO)));
    scene.draw(TickClock { tick: 1, alpha: 1.0 });
    let at = scene.at(hanging).translation();
    assert!(at.distance(Vec3::new(0.0, 25.0, 5.0)) < 1e-3, "{at:?}");
}

#[test]
fn a_rope_between_two_hands_reaches_both() {
    let places: BTreeMap<usize, Affine3A> =
        (0..RINGS).map(|i| (i, Affine3A::from_translation(Vec3::X * GAP * i as f32))).collect();
    let last = RINGS - 1;
    let to = |bone: &str, joints: Vec<usize>| {
        let spec = JointTie { bone: bone.into(), pos: [0.0; 3], ..tie(Vec3::ZERO) };
        Tie { spec, follow: joints }
    };
    let ties = BTreeMap::from([
        (0, to("left", (1..=last).collect())),
        (last, to("right", (0..last).rev().collect())),
    ]);
    let (left, right) = (Vec3::new(-3.0, 20.0, 0.0), Vec3::new(205.0, -15.0, 4.0));
    let held = tied_places(&ties, |i| places.get(&i).copied(), |t| {
        Some(Affine3A::from_translation(if t.bone == "left" { left } else { right }))
    });
    let at: Vec<Vec3> = held.values().map(|p| p.translation.into()).collect();
    assert_eq!(at.len(), RINGS);
    assert!(at[0].distance(left) < 1e-3 && at[last].distance(right) < 1e-3);
    assert!(widest(&at) < GAP * 1.3, "{}", widest(&at));
}
