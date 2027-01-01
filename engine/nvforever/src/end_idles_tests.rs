//! A package's end idle and the next package's walk (#9506): the real `idles::drive` and
//! `deaths` systems on one drawn person, its clips and records written for the test, in
//! the order report R-NXC7T555's log shows them.

use super::*;
use crate::idles::{ActorIdle, IdleHolds, Idles, PlayerIdles};
use crate::limbs::ActorRig;
use crate::locomotion::{ClipSet, Dying, Locomotion, SetClip};
use crate::outfits::tests::{asset_fixture_with, floats, nif, words, TestFiles};
use crate::ragdoll::{Corpse, Ragdolls};
use bevy::prelude::*;
use fnv_actor::locomotion::{ClipInfo, Move};
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_game::idles::IdleSource;
use fnv_game::package::flags;
use fnv_game::Game;
use fnv_sim::FormId;
use nvf_assets::actor::{bind_clip, ActorCtx, ActorParts, PreparedSkeleton};
use nvf_assets::model::ModelCtx;
use nvf_play::combat::{ActorHit, ForcedHitReaction};
use nvf_play::script::ScriptState;
use nvf_play::RefVisual;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

const DEATH: u32 = 0xA01;
const WAVE: u32 = 0xA02;
const DANCE: u32 = 0xA03;
const SPEECH: u32 = 0xA04;
const DEATH_ONCE: u32 = 0xA05;
const HAIL: u32 = 0xA06;
const P_DEATH: u32 = 0xB01;
const P_NEXT: u32 = 0xB02;
const P_WAVE: u32 = 0xB03;
const P_WAVE_MUST: u32 = 0xB04;
const P_DANCE_MUST: u32 = 0xB05;
const P_SPEECH_MUST: u32 = 0xB06;
const P_DEATH_ONCE: u32 = 0xB07;
const P_HAIL: u32 = 0xB08;
const P_HAIL_MUST: u32 = 0xB09;
const P_SCRIPT: u32 = 0xB0A;
const NPC: u32 = 0xC01;
const DAD: u32 = 0xD01;
const OTHER: u32 = 0xD02;
const CELL: u32 = 0xE01;
const SKELETON: &str = "Characters\\_Male\\skeleton.nif";
const THIGH: &str = "Bip01 L Thigh";

/// A clip's file: name, length, loop, priority of the thigh's track.
type ClipFile = (&'static str, f32, Option<(f32, f32)>, u8);

/// The clips. `Death` is the
/// shape of `LooseDadsDeath` [observed: the report's log]; the legs of `hail` lose to the
/// walk's.
const CLIPS: [ClipFile; 6] =
    [("death", 8.0, Some((7.67, 7.97)), 50), ("wave", 3.0, None, 50), ("dance", 3.0, Some((0.5, 2.9)), 50), ("speech", 40.0, None, 50), ("walk", 1.0, None, 30), ("hail", 3.0, None, 10)];

fn kf((_, length, looped, priority): ClipFile) -> Vec<u8> {
    let mut sequence = Vec::new();
    words(&mut sequence, &[0, 1, 1, 1, u32::MAX]); // name, count, growth, interpolator, controller
    sequence.push(priority);
    words(&mut sequence, &[1, u32::MAX, u32::MAX, u32::MAX, u32::MAX]); // the thigh
    floats(&mut sequence, &[1.0]);
    words(&mut sequence, &[2, 0]); // text keys, looping clip
    floats(&mut sequence, &[1.0, 0.0, length]);
    words(&mut sequence, &[u32::MAX, u32::MAX]); // manager, accumulation root
    sequence.extend(0u16.to_le_bytes());
    let mut interpolator = Vec::new();
    floats(&mut interpolator, &[0.0, 0.0, -10.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    words(&mut interpolator, &[u32::MAX]);
    let (from, to) = looped.unwrap_or((0.0, 0.0));
    let mut keys = Vec::new();
    words(&mut keys, &[u32::MAX, if looped.is_some() { 2 } else { 0 }]);
    if looped.is_some() {
        for (t, text) in [(from, 2), (to, 3)] {
            floats(&mut keys, &[t]);
            words(&mut keys, &[text]);
        }
    }
    nif(&[("NiControllerSequence", sequence), ("NiTransformInterpolator", interpolator), ("NiTextKeyExtraData", keys)], &["Test", THIGH, "StartLoop", "EndLoop"])
}

fn plugin() -> Vec<u8> {
    fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
        Subrecord { sig: *sig, data, extended: false }
    }
    fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
        let body = write_subrecords(subs);
        [&sig[..], &(body.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
    }
    fn group(label: [u8; 4], ty: i32, body: &[u8]) -> Vec<u8> {
        [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &ty.to_le_bytes(), &[0; 8], body].concat()
    }
    let name = |s: &str| sub(b"EDID", [s.as_bytes(), &[0]].concat());
    let head = record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0xF00u32.to_le_bytes()].concat())]);
    // Special Idle section; loops: for ever (255), or none.
    let idles: Vec<u8> = [(DEATH, "death", 255), (DEATH_ONCE, "death", 0), (WAVE, "wave", 0), (DANCE, "dance", 255), (SPEECH, "speech", 0), (HAIL, "hail", 0)]
        .into_iter()
        .flat_map(|(id, file, loops)| {
            let path = format!("Characters\\_Male\\IdleAnims\\{file}.kf\0");
            record(b"IDLE", id, &[name(&format!("{file}{id:X}")), sub(b"MODL", path.into_bytes()), sub(b"ANAM", vec![0; 8]), sub(b"DATA", vec![7, loops, loops, 0, 0, 0, 0, 0])])
        })
        .collect();
    // Travel packages (type 6), each with an end idle.
    let packs: Vec<u8> = [(P_DEATH, 0, DEATH), (P_DEATH_ONCE, 0, DEATH_ONCE), (P_NEXT, 0, 0), (P_WAVE, 0, WAVE), (P_WAVE_MUST, flags::MUST_COMPLETE, WAVE), (P_DANCE_MUST, flags::MUST_COMPLETE, DANCE), (P_SPEECH_MUST, flags::MUST_COMPLETE, SPEECH), (P_HAIL, 0, HAIL), (P_HAIL_MUST, flags::MUST_COMPLETE, HAIL), (P_SCRIPT, 0, 0)]
        .into_iter()
        .flat_map(|(id, flags, end)| {
            record(
                b"PACK",
                id,
                &[
                    name(&format!("Pack{id:X}")),
                    sub(b"PKDT", [&flags.to_le_bytes()[..], &[6, 0], &[0; 6]].concat()),
                    sub(b"PLDT", [0i32.to_le_bytes(), 0u32.to_le_bytes(), 0i32.to_le_bytes()].concat()),
                    sub(b"PSDT", [&[0xFF, 0xFF, 0, 0xFF][..], &0u32.to_le_bytes()].concat()),
                    sub(b"POEA", vec![]),
                    sub(b"INAM", end.to_le_bytes().to_vec()),
                ],
            )
        })
        .collect();
    let npcs = [record(b"NPC_", 7, &[name("Player")]), record(b"NPC_", NPC, &[name("Dad")])].concat();
    let actors: Vec<u8> = [DAD, OTHER].into_iter().flat_map(|id| record(b"ACHR", id, &[sub(b"NAME", NPC.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])).collect();
    let cell = [record(b"CELL", CELL, &[name("Purifier")]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &actors))].concat();
    [head, group(*b"NPC_", 0, &npcs), group(*b"IDLE", 0, &idles), group(*b"PACK", 0, &packs), group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell)))].concat()
}

struct Scene {
    app: App,
    dad: Entity,
    _files: TestFiles,
}

impl Scene {
    /// Dad drawn standing, the clips read, nothing playing.
    fn new() -> Scene {
        let (mut app, files) = asset_fixture_with(|dir| {
            let folder = dir.join("meshes/characters/_male/idleanims");
            std::fs::create_dir_all(&folder).unwrap();
            for c in CLIPS {
                std::fs::write(folder.join(format!("{}.kf", c.0)), kf(c)).unwrap();
            }
        });
        let plugin = fnv_esm::Plugin::parse(&plugin(), "Purity.esm".into()).unwrap();
        app.insert_resource(ScriptState::over_plugins(&[plugin]))
            .init_resource::<Time>()
            .init_resource::<Idles>()
            .init_resource::<PlayerIdles>()
            .init_resource::<IdleHolds>()
            .init_resource::<Ragdolls>()
            .add_message::<ActorHit>()
            .add_message::<ForcedHitReaction>()
            .add_message::<nvf_play::dismember::Dismembered>()
            .add_systems(Update, crate::idles::drive)
            .add_plugins(crate::deaths::DeathsPlugin);
        let bones = [("Bip01", None), ("Bip01 Pelvis", Some(0)), (THIGH, Some(1))];
        let skel = Arc::new(PreparedSkeleton {
            names: bones.iter().map(|(n, _)| Some(n.to_string())).collect(),
            parents: bones.iter().map(|(_, p)| *p).collect(),
            locals: vec![Transform::IDENTITY; bones.len()],
            by_name: bones.iter().enumerate().map(|(i, (n, _))| (n.to_string(), i)).collect::<HashMap<_, _>>(),
            ..Default::default()
        });
        use bevy::ecs::system::RunSystemOnce;
        let bind = skel.clone();
        let walk = app
            .world_mut()
            .run_system_once(move |mut parts: ResMut<ActorParts>, mut models: ModelCtx| {
                let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
                let mut read = |n: &str| ctx.clip(&format!("meshes\\Characters\\_Male\\IdleAnims\\{n}.kf")).unwrap();
                let clips: Vec<_> = CLIPS.iter().map(|c| read(c.0)).collect();
                Arc::new(bind_clip(&bind, clips[4].clone()))
            })
            .unwrap();
        let mut set = ClipSet::default();
        set.clips.insert(Move::Forward, SetClip { bound: walk, info: ClipInfo { duration: 1.0, speed: 80.0, foot_phase: 0.3, blend_time: 0.2 }, path: "walk.kf".into() });
        let nodes: Vec<Entity> = bones.iter().map(|_| app.world_mut().spawn(GlobalTransform::IDENTITY).id()).collect();
        let rig = ActorRig { reference: DAD, base: NPC, body: NPC, skeleton: SKELETON.into(), skel, nodes, base_scale: 1.0 };
        let dad = app.world_mut().spawn((RefVisual(DAD), rig, Locomotion::new(Arc::new(set), 0.0), Transform::IDENTITY, GlobalTransform::IDENTITY)).id();
        Scene { app, dad, _files: files }
    }

    fn game(&mut self) -> &mut Game<'static> {
        &mut self.app.world_mut().resource_mut::<ScriptState>().into_inner().rt.as_mut().unwrap().game
    }

    /// `package` is done (its end idle is asked for) and the next one is chosen in the same
    /// frame.
    fn package_ends(&mut self, package: u32) {
        let g = self.game();
        g.extra.entry(FormId(DAD)).or_default().current_package = Some(FormId(package));
        g.package_event(FormId(DAD), FormId(package), 1);
        g.extra.get_mut(&FormId(DAD)).unwrap().current_package = Some(FormId(P_NEXT));
    }

    /// A script adds a package, which takes over at once.
    fn script_adds(&mut self, package: u32) {
        let x = self.game().extra.entry(FormId(DAD)).or_default();
        (x.script_package, x.current_package) = (Some(FormId(package)), Some(FormId(package)));
    }

    /// `seconds` of frames; `walks`: his package has somewhere for him to go
    /// (`residents.rs` says so each frame).
    fn run(&mut self, seconds: f32, walks: bool) {
        for _ in 0..(seconds / 0.05).round() as usize {
            {
                let mut h = self.app.world_mut().resource_mut::<IdleHolds>();
                h.breaking.clear();
                if walks {
                    h.breaking.insert(DAD);
                }
            }
            self.app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(50));
            self.app.update();
            self.app.world_mut().resource_mut::<IdleHolds>().moved.clear();
        }
    }

    /// The idle he plays, and seconds into its clip (`None`: none, or it fades out).
    fn plays(&self) -> Option<(u32, f32)> {
        self.app.world().get::<ActorIdle>(self.dad).and_then(|i| i.0.playing()).map(|p| (p.idle, p.play.time()))
    }

    /// Whether his walk waits for his idle.
    fn held(&self) -> bool {
        self.app.world().resource::<IdleHolds>().held.contains(&DAD)
    }

    /// Dad lying in the last pose of his death, his next package waiting to walk him away.
    fn lying() -> Scene {
        let mut s = Scene::new();
        s.package_ends(P_DEATH);
        s.run(0.55, false);
        s.run(9.0, true);
        assert_eq!(s.plays(), Some((DEATH, 8.0)));
        s
    }

    /// Something befell him as he lay there: he gets up at once and may walk.
    fn gets_up(mut self, why: &str) {
        self.run(0.05, true);
        assert_eq!(self.plays(), None, "{why}: let go");
        self.run(0.5, true);
        assert!(!self.held(), "{why}: free to walk");
    }
}

/// The report: his death package ends with `LooseDadsDeath`, his next package wants him
/// back at his mark 0.57 s later, and the timer kills him 14.65 s in.
#[test]
fn dads_death_plays_to_its_last_pose_though_his_next_package_walks() {
    let mut s = Scene::new();
    s.package_ends(P_DEATH);
    s.run(0.55, false);
    assert!(s.held());
    s.run(1.0, true);
    let (idle, t) = s.plays().expect("the walk does not cut it");
    // His clip begins once the idle has faded in, 0.2 s after it (#10179).
    assert!(idle == DEATH && (1.2..1.4).contains(&t), "{t}");
    s.run(13.1, true);
    assert_eq!(s.plays(), Some((DEATH, 8.0)), "lying in the last pose when the timer kills him");
    assert!(s.held(), "and not walked away");
}

#[test]
fn the_last_pose_is_not_held_for_good() {
    let mut s = Scene::lying();
    s.run(POSE_HOLD_SECONDS, true);
    assert_eq!(s.plays(), None);
    s.run(0.5, true);
    assert!(!s.held());
}

/// No walk asked for: the pose is held as long, then he gets up too.
#[test]
fn the_last_pose_is_held_when_the_next_package_stays_here() {
    for (package, idle) in [(P_DEATH, DEATH), (P_DEATH_ONCE, DEATH_ONCE)] {
        let mut s = Scene::new();
        s.package_ends(package);
        s.run(12.0, false);
        assert_eq!(s.plays(), Some((idle, 8.0)));
        s.run(12.0, false);
        assert_eq!(s.plays(), None);
    }
}

/// The owner's rule of 2026-10-31 for the end idle of a package without Must Complete.
#[test]
fn an_ordinary_packages_end_idle_is_broken_out_of_to_walk() {
    let mut s = Scene::new();
    s.package_ends(P_WAVE);
    s.run(0.55, false);
    assert_eq!(s.plays().map(|p| p.0), Some(WAVE));
    assert!(s.held());
    s.run(0.05, true);
    assert_eq!(s.plays(), None, "broken out of");
    s.run(0.5, true);
    assert!(!s.held());
    // One that leaves the legs to the walk never held him: it plays on as he goes.
    let mut s = Scene::new();
    s.package_ends(P_HAIL);
    s.run(0.55, true);
    assert_eq!(s.plays().map(|p| p.0), Some(HAIL));
    assert!(!s.held(), "he walks at once");
}

/// A Must Complete package's end idle plays to its end before the list's next package
/// walks him off, though it leaves the legs to the walk [observed: p87c, #9506].
#[test]
fn a_must_complete_packages_end_idle_plays_to_its_end() {
    for (package, idle, length, why) in [(P_HAIL_MUST, HAIL, 3.0, "its legs lose to the walk"), (P_WAVE_MUST, WAVE, 3.0, "it poses the legs"), (P_DANCE_MUST, DANCE, 3.0, "it loops: the pass under way"), (P_SPEECH_MUST, SPEECH, 40.0, "a long one")] {
        let mut s = Scene::new();
        s.package_ends(package);
        s.run(length - 0.4, true);
        assert_eq!(s.plays().map(|p| p.0), Some(idle), "{why}");
        assert!(s.held(), "{why}: he stands");
        s.run(1.4, true);
        assert_eq!(s.plays(), None, "{why}: once, and no longer");
        assert!(!s.held(), "{why}: then he walks");
    }
}

/// A package a script adds while the idle plays cuts it, whatever the ended package's flags
/// [observed: p87a, p87c, #9506], a held pose's too.
#[test]
fn a_scripts_package_cuts_the_end_idle() {
    for (package, why) in [(P_HAIL_MUST, "Must Complete"), (P_HAIL, "without it"), (P_WAVE_MUST, "posing the legs"), (P_DEATH, "ending in a pose")] {
        let mut s = Scene::new();
        s.package_ends(package);
        s.run(0.7, false);
        assert!(s.plays().is_some(), "{why}");
        s.script_adds(P_SCRIPT);
        s.run(0.05, false);
        assert_eq!(s.plays(), None, "{why}: cut");
        s.run(0.5, true);
        assert!(!s.held(), "{why}: he walks");
    }
}

/// A script's package that was there as the idle began does not cut it: the actor breaks
/// out of it to walk, as from any idle.
#[test]
fn a_scripts_package_there_from_the_start_leaves_the_owners_rule() {
    let mut s = Scene::new();
    s.package_ends(P_WAVE_MUST);
    s.script_adds(P_SCRIPT);
    s.run(0.55, false);
    assert_eq!(s.plays().map(|p| p.0), Some(WAVE));
    s.run(0.05, true);
    assert_eq!(s.plays(), None);
}

/// Something that befalls him lets a Must Complete package's end idle go as well: he may
/// walk, and an idle that leaves his legs alone plays on.
#[test]
fn attacked_a_must_complete_packages_end_idle_holds_him_no_more() {
    let mut s = Scene::new();
    s.package_ends(P_HAIL_MUST);
    s.run(0.55, true);
    assert!(s.held());
    s.app.world_mut().write_message(hit(DAD, false));
    s.run(0.1, true);
    assert!(!s.held() && s.plays().is_some());
}

/// The same clip asked for by a script, or by a package as it begins or changes.
#[test]
fn only_a_packages_end_plays_out() {
    for source in [IdleSource::Script, IdleSource::PackageBegin, IdleSource::PackageChange] {
        let mut s = Scene::new();
        s.game().ask_idle(FormId(DAD), FormId(DEATH), source);
        s.run(0.55, false);
        assert!(s.held() && s.plays().is_some());
        s.run(0.05, true);
        assert_eq!(s.plays(), None, "{source:?}");
    }
}

#[test]
fn attacked_he_gets_up() {
    let mut s = Scene::lying();
    s.app.world_mut().write_message(hit(DAD, false));
    s.gets_up("hit");
    let mut s = Scene::lying();
    s.app.world_mut().write_message(hit(OTHER, false));
    s.run(0.05, true);
    assert!(s.plays().is_some(), "another's hit is not his");
}

#[test]
fn in_combat_he_gets_up() {
    let mut s = Scene::lying();
    s.game().awareness.actors.entry(FormId(DAD)).or_default().state = fnv_game::awareness::State::Combat;
    s.gets_up("combat");
}

#[test]
fn talked_to_he_gets_up_but_his_own_line_does_not_raise_him() {
    let line = |conversation: Option<u32>| fnv_game::game::Speech {
        speaker: FormId(DAD),
        target: Some(FormId(OTHER)),
        topic: FormId(0),
        info: FormId(0),
        remaining: 5.0,
        say_to: conversation.is_none(),
        greeting: false,
        farewell: false,
        conversation,
        earlier_topics: Vec::new(),
        hello: false,
        look: fnv_game::game::LineLook::Both,
        response: 0,
        force_subtitles: false,
        local_subtitles: false,
        remote_source: None,
        two_d: false,
        end_ran: false,
        remote: false,
        leads_on: false,
        through: None,
        speaks_as: None,
    };
    let mut s = Scene::lying();
    s.game().speech.push(line(None));
    s.run(0.5, true);
    assert!(s.plays().is_some(), "a line said as he dies");
    s.game().speech = vec![line(Some(1))];
    s.gets_up("a conversation");
}

#[test]
fn moved_by_a_script_he_gets_up() {
    let mut s = Scene::lying();
    s.app.world_mut().resource_mut::<IdleHolds>().moved.insert(DAD);
    s.gets_up("MoveTo");
}

#[test]
fn disabled_he_is_let_go_early_in_the_clip_too() {
    let mut s = Scene::new();
    s.package_ends(P_DEATH);
    s.run(1.0, true);
    assert!(s.plays().is_some());
    s.game().world.set_enabled(FormId(DAD), false).unwrap();
    s.gets_up("Disable");
}

/// #10995: limp in a code mod's rig he plays no idle and starts none, until it lets him up;
/// one a script asks for is played.
#[test]
fn limp_in_a_rig_he_starts_no_idle() {
    let mut s = Scene::lying();
    s.app.world_mut().resource_mut::<IdleHolds>().limp.insert(DAD);
    s.run(0.5, false);
    assert_eq!(s.plays(), None, "what he played stops");
    s.game().ask_idle(FormId(DAD), FormId(DANCE), IdleSource::Listener);
    s.run(0.5, false);
    assert_eq!(s.plays(), None, "and none starts");
    s.game().ask_idle(FormId(DAD), FormId(DANCE), IdleSource::Script);
    s.run(0.5, false);
    assert_eq!(s.plays().map(|p| p.0), Some(DANCE), "but a script's");
    let mut s = Scene::lying();
    s.app.world_mut().resource_mut::<IdleHolds>().limp.insert(DAD);
    s.run(0.5, false);
    s.app.world_mut().resource_mut::<IdleHolds>().limp.clear();
    s.game().ask_idle(FormId(DAD), FormId(DANCE), IdleSource::Listener);
    s.run(0.5, false);
    assert_eq!(s.plays().map(|p| p.0), Some(DANCE), "up again");
}

fn hit(form_id: u32, died: bool) -> ActorHit {
    ActorHit { form_id, died, knocked_out: false, location: 0, crippled: false, part_crippled: false, torso_crippled: false, by: None, share: 0.1, guard_broken: false, weapon: None }
}

/// Ground under him, and a ragdoll of one body on his pelvis.
fn ground_and_ragdoll(s: &mut Scene) {
    use fnv_collide::ragdoll::{Ragdoll, RagdollBody};
    use fnv_collide::{CollisionObject, Iso, Motion, Shape};
    let mut phys = nvf_play::phys::PhysState::default();
    let cell = phys.cell_at([0.0; 3]);
    phys.cells.insert(cell, nvf_play::phys::LoadedCell::default());
    s.app.insert_resource(phys);
    let object = CollisionObject {
        node: Some("Bip01 Pelvis".into()),
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Dynamic,
        layer: fnv_phys::layers::BIPED,
        mass: 10.0,
        friction: 0.3,
        restitution: 0.0,
        shape: Shape::Sphere { radius: 8.0 }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    };
    let body = RagdollBody { object, linear_damping: 0.1, angular_damping: 0.05, stored: Iso::IDENTITY, unit: 7.0, inertia: None };
    s.app.world_mut().resource_mut::<Ragdolls>().give(SKELETON, Ragdoll { bodies: vec![body], joints: vec![], problems: vec![] });
}

/// The timer's `KillActor` (no hit): the ragdoll takes the pose he lies in. His body is
/// not laid out first, which turns a lying one upright.
#[test]
fn killed_by_the_timer_he_falls_from_the_pose_he_lies_in() {
    let mut s = Scene::lying();
    ground_and_ragdoll(&mut s);
    s.game().extra.get_mut(&FormId(DAD)).unwrap().dead = true;
    s.run(0.05, true);
    let w = s.app.world();
    let dying = w.get::<Dying>(s.dad).expect("shown dead");
    assert!(dying.clip.is_none() && dying.t == 0.0, "no death pose over it");
    assert!(!w.get::<Corpse>(s.dad).unwrap().laid_out, "its ragdoll takes the bones as they are");
    assert_eq!(*w.get::<Transform>(s.dad).unwrap(), Transform::IDENTITY, "not turned on its back");
    s.run(0.5, true);
    assert_eq!(s.plays(), None, "dead, his idle is over");
}

/// Killed by a script with no such idle: shown dead as before.
#[test]
fn killed_by_a_script_standing_he_is_laid_out_as_before() {
    let mut s = Scene::new();
    ground_and_ragdoll(&mut s);
    s.game().extra.entry(FormId(DAD)).or_default().dead = true;
    s.run(0.05, false);
    assert!(s.app.world().get::<Corpse>(s.dad).unwrap().laid_out);
    assert_ne!(*s.app.world().get::<Transform>(s.dad).unwrap(), Transform::IDENTITY);
}
