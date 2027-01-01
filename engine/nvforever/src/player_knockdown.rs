//! The player knocked down (docs/spec-notes/unconscious.md §5.4): PushActorAway and
//! explosions lay the player down as they do anyone (`fnv_game::unconscious`); here the
//! body drops, the camera watches it, and the player gets up with the game's clip.
//!
//! - **Falling**: the third-person rig is handed to its ragdoll ([`PlayerRig`] and a
//!   [`Corpse`], as for a death, `death_cam.rs`) and thrown with the knockdown's velocity
//!   (`Game::take_shove`); `player_body.rs` leaves the body to the ragdoll meanwhile
//!   ([`PlayerKnockdown::ragdolled`]). A push while the body lies shoves it again.
//! - **The view** [observed: capture `kd_player_knockdown` 2026-10-18, unconscious.md
//!   §5.4]: while the body flies and lies the camera stays exactly where it was when the
//!   player fell, not turning: at the eye in first person, which then shows the body from
//!   outside (the view leaves first person), and where the third-person camera was in third
//!   person. For the getting up the view is the third-person camera behind the player (in
//!   first person too), and a first-person view comes back once the player stands. The held
//!   controls put the player's own view in first person every frame, so the outside view is
//!   told apart from it (`PlayerControl::knockdown_cam`).
//!   A co-op duel's loser is followed instead, from the winner's side, through the fall and
//!   the getting up, as a revived player is [design, #5983].
//! - **Controls**: all held from the fall until the get-up clip is over
//!   (`nvf_play::script::ScriptState::locks`).
//! - **Lying**: the side the body lies on (the knocked-out NPCs' rule, `knockouts.rs`) is
//!   told to the game (IsFacingUp).
//! - **Getting up**: when the game says the knockdown is over (`KnockOut::rising`), the
//!   idle of the side the body lies on is asked for, and once it shows the ragdoll leaves
//!   the world, the character stands where its pelvis lies, turned as that side's clip lies
//!   ([`getup_heading`]), and the idle plays on the body (`GetUpFaceUp` / `GetUpFaceDown`,
//!   FalloutNV.esm 0x00003BD9 / 0x00003BDA, `MT_KnockDownFaceUp.kf` / `…FaceDown.kf`, as PlayIdle would
//!   ask, `idles.rs`). In the frame its first pose is on the bones the character is turned
//!   and moved so that the clip's pelvis and pelvis → head line lie where the ragdoll's did
//!   (the NPCs' rule; [`lay_clip`]). When the idle has played, the game is told (`finish_getting_up`)
//!   and the view and the controls are the player's again.
//! - Without a body or a ragdoll for its skeleton the player stays where they are, the
//!   controls held until the knockdown's time is over.
//! - The player killed while down: the death camera takes over (`death_cam.rs`).
//!
//! Log lines: `player knockdown: the player falls (…)`, `player knockdown: the player gets
//! up face up|down …`, `player knockdown: laid over the ragdoll: …`, `player knockdown:
//! the player is up …`.

use crate::limbs::ActorRig;
use crate::player_body::PlayerBody;
use crate::ragdoll::{Corpse, PlayerRig, Ragdolls};
use bevy::prelude::*;
use fnv_game::idles::IdleSource;
use fnv_sim::FormId;
use nvf_assets::anim_blend::Animator;
use nvf_assets::data::GameData;
use nvf_play::control::{PlayerControl, Pov};
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use nvf_play::script::ScriptState;
use nvf_play::{space, PlayerCamera};

/// Real seconds the getting up may take at most before the game is told it is over
/// anyway (a clip that never started) [design: the clips last 2 s].
pub const RISE_MAX: f32 = 4.0;
/// The get-up idles, by side (face up, face down) [observed: FalloutNV.esm IDLE records,
/// unconscious.md §1].
pub const GETUP_IDLES: [&str; 2] = ["GetUpFaceUp", "GetUpFaceDown"];

/// The player's knockdown on screen.
#[derive(Resource, Default)]
pub struct PlayerKnockdown {
    down: Option<Down>,
    /// The view was from outside (third person, circling) in the last frame the player
    /// was not knocked down. The fall reads this, not the view at the fall: the controls
    /// held while the player is down (`ScriptState::locks`) put the view in first person,
    /// and they may be applied before this notices the knockdown.
    outside_before: bool,
    /// Knockdowns shown and get-up clips played, for the exit report.
    shown: u32,
    clips: u32,
    /// Co-op: another player revived this one where the body lies (`coop.rs`). The next
    /// frame knocks the player down in that pose, so they get up from it, the camera
    /// following the body.
    pub revived: bool,
    /// The knockdown being started is that revive's.
    reviving: bool,
}

impl PlayerKnockdown {
    /// Revived in co-op, the body still lies: about to get up (`coop.rs`; the others'
    /// copies of this player wait for it, `coop/revive.rs`).
    pub fn revive_lying(&self) -> bool {
        self.revived || self.reviving || self.down.as_ref().is_some_and(|d| d.revive && d.phase.lies())
    }

    /// The body lies, about to get up: knocked down and not yet rising. Co-op tells the
    /// others (`flag::LYING`), whose copies of this player get up when it does
    /// (`coop/revive.rs`).
    pub fn lying(&self) -> bool {
        self.revive_lying() || self.down.as_ref().is_some_and(|d| d.phase.lies())
    }

    /// The ragdoll keeps the body until the get-up clip shows in full, including
    /// under a duel's following camera (#5983).
    pub fn ragdolled(&self) -> bool {
        self.down.as_ref().is_some_and(|d| d.phase.lies() && d.body.is_some())
    }

    /// The player is knocked down and this has the camera.
    pub fn active(&self) -> bool {
        self.down.is_some()
    }

    /// The knockdown is seen from outside, from the fall until the player is up: it began in
    /// third person, or the body dropped as a ragdoll (module notes).
    fn seen_from_outside(&self) -> bool {
        self.down.as_ref().is_some_and(|d| d.outside || d.body.is_some())
    }

    /// A co-op revive or duel: the camera follows the body from outside while it lies and gets up
    /// ([`follow`]), whatever the player's own view. The controls held while the player is
    /// down (`ScriptState::locks`) keep that view in first person, so `player_body.rs`
    /// asks this too: the body is seen from outside, never the first-person arms at its
    /// eye (#7449, the owner's playtest 2026-12-11: "ghost arms" in third person while
    /// revived).
    pub fn camera_outside(&self) -> bool {
        self.down.as_ref().is_some_and(|d| d.chase.is_some())
    }

    /// Whether the camera shows the player from outside this frame: the player's own view
    /// (`PlayerControl::third_person_view`) or a revive's or duel's following camera
    /// ([`Self::camera_outside`]).
    pub fn third_person_view(&self, control: &PlayerControl) -> bool {
        control.third_person_view() || self.camera_outside()
    }
}

struct Down {
    /// The view was first person when the player fell.
    was_first: bool,
    /// The view was from outside when the player fell: the third-person view comes back
    /// once the player is up (the controls held while down put it in first person).
    outside: bool,
    /// The third-person rig's root and the rig, when its ragdoll took it.
    body: Option<(Entity, ActorRig)>,
    phase: Phase,
    /// Real seconds since the fall.
    real: f32,
    /// The camera as it was when the player fell: it stays there while the body lies.
    held: Option<Transform>,
    /// A co-op revive or a duel's throw: the camera follows the body from this side (game
    /// space, flat, unit), and its last place.
    chase: Option<(Vec2, Option<Transform>)>,
    /// The side the body was seen lying on.
    face_up: Option<bool>,
    /// A co-op revive's knockdown.
    revive: bool,
}

impl Down {
    /// Give the player the view they had before the fall.
    fn view_back(&self, control: &mut PlayerControl) {
        if self.was_first {
            control.pov = Pov::First;
        } else if self.outside {
            control.pov = Pov::Third;
        }
    }
}

/// The side a duel's winner is on (game space, flat, unit): the knockdown's `shove` is the
/// throw the duel noted (`coop_social::Social::thrown`), away from them.
fn winner_side(thrown: Option<[f32; 3]>, shove: Option<[f32; 3]>) -> Option<Vec2> {
    let [x, y, _] = thrown.filter(|v| Some(*v) == shove)?;
    Vec2::new(-x, -y).try_normalize()
}

enum Phase {
    Lying,
    /// The get-up idle is asked for (when, real seconds) and does not show yet, its clip
    /// being read: the ragdoll keeps the body, which would stand upright meanwhile.
    Asked { idle: Option<FormId>, face_down: bool, since: f32 },
    /// The get-up idle plays: the ragdoll's pelvis and head (game space), whether the clip's
    /// first pose was laid over them, whether the body is given that pose this frame, when it
    /// was asked for (real seconds), and whether it was seen playing.
    Rising { idle: Option<FormId>, lay: Option<([f32; 3], [f32; 3])>, aligned: bool, shows: bool, since: f32, seen: bool },
}

impl Phase {
    /// The body still lies as the ragdoll has it.
    fn lies(&self) -> bool {
        matches!(self, Phase::Lying | Phase::Asked { .. })
    }
}

pub struct PlayerKnockdownPlugin;

impl Plugin for PlayerKnockdownPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerKnockdown>()
            // After the held controls: they put the view in first person, and this gives the
            // player's own back in a frame that still holds them.
            .add_systems(Update, (watch, tell_view).chain().before(nvf_play::player::BodySet).after(crate::death_cam::watch).after(nvf_play::control::enforce_locks))
            .add_systems(Update, (follow, lay_clip).chain().after(crate::ragdoll::pose).run_if(resource_exists::<PhysState>))
            .add_systems(Last, report);
    }
}

/// A bone's world position (Bevy space) by name, from the propagated transforms.
fn bone_at(rig: &ActorRig, globals: &Query<&GlobalTransform>, name: &str) -> Option<Vec3> {
    let &i = rig.skel.by_name.get(name)?;
    globals.get(*rig.nodes.get(i)?).ok().map(|g| g.translation())
}

/// The pelvis and the head, game space.
fn pelvis_head(rig: &ActorRig, globals: &Query<&GlobalTransform>) -> Option<([f32; 3], [f32; 3])> {
    Some((space::to_game(bone_at(rig, globals, "Bip01 Pelvis")?), space::to_game(bone_at(rig, globals, "Bip01 Head")?)))
}

/// Whether the body lies face up (`knockouts.rs`'s rule): its front, (left upper arm −
/// right upper arm) × (head − pelvis) in game space, points up.
fn face_up(rig: &ActorRig, globals: &Query<&GlobalTransform>) -> Option<bool> {
    let g = |n: &str| bone_at(rig, globals, n).map(|p| Vec3::from(space::to_game(p)));
    let (l, r) = (g("Bip01 L UpperArm")?, g("Bip01 R UpperArm")?);
    let (p, h) = (g("Bip01 Pelvis")?, g("Bip01 Head")?);
    Some((l - r).cross(h - p).z > 0.0)
}

/// Whether `idle` plays on the player's third-person body and shows in full: faded in, so
/// the bones hold its own pose, not a mix with what the body showed before.
fn in_full(idles: Option<&crate::idles::PlayerIdles>, idle: Option<FormId>) -> bool {
    shown_in_full(idles.and_then(|i| i.third.playing()).map(|p| (p.idle, p.group, p.play.weight())), idle)
}

/// [`in_full`] over what the body plays: (IDLE record, script group, weight).
fn shown_in_full(playing: Option<(u32, Option<u16>, f32)>, idle: Option<FormId>) -> bool {
    matches!((playing, idle), (Some((id, None, weight)), Some(idle)) if id == idle.0 && weight >= 1.0)
}

/// How the character is to stand so that a pose whose pelvis and head are `got` lies
/// with them on `want` (game space): the new heading (compass, radians) and feet. The
/// pose turns with the character about its feet; heights are left alone.
pub fn lay_over(feet: [f32; 3], heading: f32, got: ([f32; 3], [f32; 3]), want: ([f32; 3], [f32; 3])) -> Option<(f32, [f32; 3])> {
    let flat = |a: [f32; 3], b: [f32; 3]| Vec2::new(b[0] - a[0], b[1] - a[1]);
    let (g, w) = (flat(got.0, got.1), flat(want.0, want.1));
    if g.length() < 1.0 || w.length() < 1.0 {
        return None;
    }
    // Counter-clockwise from above (game z up); a compass heading turns the other way.
    let angle = g.angle_to(w);
    let rel = Vec2::new(got.0[0] - feet[0], got.0[1] - feet[1]);
    let moved = Vec2::from_angle(angle).rotate(rel);
    let shift = Vec2::new(want.0[0] - feet[0], want.0[1] - feet[1]) - moved;
    Some(((heading - angle).rem_euclid(std::f32::consts::TAU), [feet[0] + shift.x, feet[1] + shift.y, feet[2]]))
}

/// The heading (compass, radians) a character is to have for the get-up clip of that side to
/// lie as the body does, from `pelvis` to `head` (game space). Face down the clip lies with
/// its head the way the character faces, face up with its feet that way [design: chosen from
/// this engine's own `laid over the ragdoll` log lines of 2026-12-24, with the character turned
/// head first for both sides: turned by about 0° face down and about 180° face up; not an
/// observation of the original, unconscious.md §5.4]. None for a body that points nowhere
/// along the ground.
fn getup_heading(pelvis: [f32; 3], head: [f32; 3], face_down: bool) -> Option<f32> {
    let along = Vec2::new(head[0] - pelvis[0], head[1] - pelvis[1]);
    if along.length() <= 1.0 {
        return None;
    }
    let ahead = if face_down { along } else { -along };
    Some(ahead.x.atan2(ahead.y).rem_euclid(std::f32::consts::TAU))
}

/// The ragdoll gives the body back: it leaves the world, and the character stands on the
/// ground under its pelvis, facing as the get-up clip of that side lies. Where the pelvis and
/// the head lay.
fn leave_ragdoll(
    commands: &mut Commands,
    phys: Option<&mut PhysState>,
    ragdolls: &mut Ragdolls,
    player: &mut Player,
    body: Option<&(Entity, ActorRig)>,
    globals: &Query<&GlobalTransform>,
    face_down: bool,
) -> Option<([f32; 3], [f32; 3])> {
    let (root, rig) = body?;
    let me = FormId::PLAYER_REF.0;
    let lay = pelvis_head(rig, globals);
    commands.entity(*root).remove::<(PlayerRig, Corpse)>();
    ragdolls.forget(me);
    if let Some(p) = phys {
        p.world.remove_ragdoll(me);
        if let Some((pelvis, _)) = lay {
            p.place_player(pelvis, 60.0, 1000.0);
            player.feet = p.player.as_ref().map_or(pelvis, |c| c.feet);
        }
    }
    if let Some(heading) = lay.and_then(|(pelvis, head)| getup_heading(pelvis, head, face_down)) {
        player.heading = heading;
    }
    lay
}

/// Tell the view whether the knockdown is seen from outside ([`PlayerControl::knockdown_cam`]).
fn tell_view(kd: Res<PlayerKnockdown>, mut control: ResMut<PlayerControl>) {
    let outside = kd.seen_from_outside();
    if control.knockdown_cam != outside {
        control.knockdown_cam = outside;
    }
}

/// Start, carry on and end the player's knockdown.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn watch(
    mut commands: Commands,
    real: Res<Time<Real>>,
    mut script: Option<ResMut<ScriptState>>,
    mut control: ResMut<PlayerControl>,
    body: Res<PlayerBody>,
    data: Option<Res<GameData>>,
    mut ragdolls: ResMut<Ragdolls>,
    (mut phys, mut player, death): (Option<ResMut<PhysState>>, ResMut<Player>, Res<crate::death_cam::DeathCam>),
    (globals, cams, live): (Query<&GlobalTransform>, Query<&Transform, With<PlayerCamera>>, Option<Res<crate::codemod_ui_live_camera::LiveVehicleCamera>>),
    mut kd: ResMut<PlayerKnockdown>,
    mut pushes: MessageWriter<nvf_play::combat::ActorPush>,
    actor_world: Option<Res<crate::actors::ActorWorld>>,
    idles: Option<Res<crate::idles::PlayerIdles>>,
    mut social: Option<ResMut<nvf_play::coop_social::Social>>,
) {
    let me = FormId::PLAYER_REF;
    let thrown = social.as_deref_mut().and_then(|s| s.thrown.take());
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let kd = &mut *kd;
    // Revived in co-op: down again at once, in the pose the body lies in (no shove), to
    // get up from it. Not while still dead or the death camera still has the body. Only
    // `coop.rs` sets `revived`, so single player never comes here [design].
    if kd.revived && !rt.game.is_dead(me) && !death.down() {
        kd.revived = false;
        if kd.down.is_none() && rt.game.knock_down(me, None, [0.0; 3]) {
            kd.reviving = true;
            kd.outside_before = false;
            info!("player knockdown: revived where the body lies: the player gets up from it");
        }
    }
    let knocked = rt.game.knockout(me);
    // Killed while down, or the knockdown gone (a load, ResurrectActor): let go.
    if kd.down.is_some() && (rt.game.is_dead(me) || death.down() || knocked.is_none()) {
        let d = kd.down.take().expect("checked");
        if !rt.game.is_dead(me) {
            d.view_back(&mut control);
            if let Some((root, _)) = d.body.filter(|_| d.phase.lies()) {
                commands.entity(root).remove::<(PlayerRig, Corpse)>();
                if let Some(p) = phys.as_deref_mut() {
                    p.world.remove_ragdoll(me.0);
                }
                ragdolls.forget(me.0);
            }
        }
        info!("player knockdown: over without getting up ({})", if rt.game.is_dead(me) { "the player died" } else { "the knockdown ended" });
        return;
    }
    let Some(k) = knocked else {
        // The player's own view, not a dialogue close-up's (`talk_camera`), which reads as
        // first person past its close point: a knockdown there gets up in the view the
        // player chose.
        kd.outside_before = control.own_third_person();
        return;
    };
    if rt.game.is_dead(me) || death.down() {
        return;
    }
    if kd.down.is_none() {
        if !k.lying() {
            // Up already (a save made while getting up): nothing to show.
            rt.game.finish_getting_up(me);
            return;
        }
        let was_first = !kd.outside_before;
        ragdolls.forget(me.0);
        let templates = crate::ragdoll::worn_templates(actor_world.as_deref(), body.worn());
        let mut corpse = body.third_rig().and_then(|(root, rig)| Some((root, data.as_deref().and_then(|d| ragdolls.corpse(d, &rig, &templates))?, rig)));
        let shove = rt.game.take_shove(me);
        if let (Some((_, c, _)), Some(v)) = (corpse.as_mut(), shove) {
            c.velocity = v;
        }
        let body = corpse.map(|(root, c, rig)| {
            commands.entity(root).insert((PlayerRig(rig.clone()), c));
            (root, rig)
        });
        if was_first && body.is_some() {
            control.pov = Pov::Third;
        }
        info!(
            "player knockdown: the player falls ({}, {} person{}){}",
            k.cause.name(),
            if was_first { "first" } else { "third" },
            if was_first && body.is_some() { ", the view leaves first person" } else { "" },
            match (&body, shove) {
                (Some(_), Some(v)) => format!(": ragdoll thrown at ({:.0}, {:.0}, {:.0}) units/s", v[0], v[1], v[2]),
                (Some(_), None) => ": ragdoll".into(),
                (None, _) => ": no ragdoll, the player stays where they are".into(),
            }
        );
        kd.shown += 1;
        // The camera as the player fell (the eye in first person): it stays there. Under a
        // mod panel's live vehicle view, the game's own camera and not the view.
        let held = live.as_deref().and_then(|l| l.placed_camera()).or_else(|| cams.single().ok().copied());
        // A co-op revive: followed from the side the camera already looks from.
        let reviving = std::mem::take(&mut kd.reviving);
        let from_camera = || {
            let pelvis = body.as_ref().and_then(|(_, rig)| bone_at(rig, &globals, "Bip01 Pelvis"))?;
            let (c, p) = (space::to_game(held?.translation), space::to_game(pelvis));
            Some(Vec2::new(c[0] - p[0], c[1] - p[1]))
        };
        let side = if reviving { Some(from_camera().unwrap_or(Vec2::NEG_Y)) } else { winner_side(thrown, shove) };
        let chase = side.filter(|_| body.is_some()).map(|back| (back.try_normalize().unwrap_or(Vec2::NEG_Y), None));
        if let Some((back, _)) = chase {
            if reviving {
                info!("player knockdown: a revive: the camera follows the body");
            } else {
                info!("player knockdown: a duel's throw: the camera follows the body from the winner's side ({:.2}, {:.2})", back.x, back.y);
            }
        }
        kd.down = Some(Down { was_first: was_first && body.is_some(), outside: !was_first, body, phase: Phase::Lying, real: 0.0, held, chase, face_up: None, revive: reviving });
        return;
    }
    let d = kd.down.as_mut().expect("checked");
    d.real += real.delta_secs();
    match &mut d.phase {
        Phase::Lying if k.lying() => {
            if let Some(dv) = rt.game.take_shove(me) {
                if let Some((pelvis, _)) = d.body.as_ref().and_then(|(_, rig)| pelvis_head(rig, &globals)) {
                    pushes.write(nvf_play::combat::ActorPush { form_id: me.0, point: pelvis, dv, blast: None });
                }
            }
            if let Some(up) = d.body.as_ref().and_then(|(_, rig)| face_up(rig, &globals)) {
                if d.face_up != Some(up) {
                    d.face_up = Some(up);
                    rt.game.set_knocked_side(me, up);
                }
            }
        }
        Phase::Lying => {
            // Its time is over: the get-up clip is asked for.
            let side = usize::from(d.face_up.or(k.facing_up) == Some(false));
            let idle = d.body.as_ref().and_then(|_| rt.game.data.by_edid(GETUP_IDLES[side]).or_else(|| rt.game.data.by_edid(GETUP_IDLES[1 - side])));
            let asked = idle.is_some_and(|i| rt.game.ask_idle(me, i, IdleSource::Script));
            info!(
                "player knockdown: the player gets up face {} {:.1} s after the fall{}",
                if side == 0 { "up" } else { "down" },
                d.real,
                if asked { format!(" ({})", GETUP_IDLES[side]) } else { ", no get-up clip".into() }
            );
            let face_down = side == 1;
            if !asked {
                leave_ragdoll(&mut commands, phys.as_deref_mut(), &mut ragdolls, &mut player, d.body.as_ref(), &globals, face_down);
                rt.game.finish_getting_up(me);
                d.view_back(&mut control);
                kd.down = None;
                info!("player knockdown: the player is up (no clip)");
                return;
            }
            kd.clips += 1;
            d.phase = Phase::Asked { idle, face_down, since: d.real };
        }
        Phase::Asked { idle, face_down, since } => {
            let (idle, face_down, since) = (*idle, *face_down, *since);
            // The clip shows from this frame on, or never came: the ragdoll goes.
            let shows = in_full(idles.as_deref(), idle);
            if shows || d.real - since > RISE_MAX {
                let lay = leave_ragdoll(&mut commands, phys.as_deref_mut(), &mut ragdolls, &mut player, d.body.as_ref(), &globals, face_down);
                d.phase = Phase::Rising { idle, lay, aligned: false, shows, since, seen: false };
            }
        }
        Phase::Rising { idle, shows, since, seen, .. } => {
            let playing = rt.game.idle_playing(me);
            if playing.is_some() && playing == *idle {
                *seen = true;
            }
            // From this frame on the body is given the clip's own pose, no mix ([`lay_clip`]).
            *shows |= in_full(idles.as_deref(), *idle);
            let over = (*seen && playing != *idle) || d.real - *since > RISE_MAX;
            if over {
                rt.game.finish_getting_up(me);
                let was_first = d.was_first;
                info!("player knockdown: the player is up {:.1} s after the fall; the controls{} are theirs again", d.real, if was_first { " and the first-person view" } else { "" });
                d.view_back(&mut control);
                kd.down = None;
            }
        }
    }
}

/// How far behind the revived body and above its middle the camera follows it, game
/// units [design].
pub const CHASE_BACK: f32 = 170.0;
pub const CHASE_UP: f32 = 70.0;
/// How quickly the following camera closes on its place (per second) [design].
const CHASE_RATE: f32 = 5.0;

/// While the body lies, hold the camera where it was when the player fell, up to the frame the
/// get-up clip is laid over it ([`lay_clip`], after this); while the player gets up leave it
/// to the third-person camera. A co-op revive and a duel's throw are followed throughout.
pub(crate) fn follow(real: Res<Time<Real>>, mut kd: ResMut<PlayerKnockdown>, mut phys: ResMut<PhysState>, globals: Query<&GlobalTransform>, mut cams: Query<&mut Transform, With<PlayerCamera>>) {
    let Some(d) = kd.down.as_mut() else { return };
    let Ok(mut t) = cams.single_mut() else { return };
    // Followed through the getting up too.
    if let Some((back, last)) = d.chase.as_mut() {
        // Between the pelvis and the head: on the ground while the body lies, the chest
        // once it stands.
        let bones = d.body.as_ref().and_then(|(_, rig)| Some((bone_at(rig, &globals, "Bip01 Pelvis")?, bone_at(rig, &globals, "Bip01 Head")?)));
        let Some((pelvis, head)) = bones else { return };
        let pelvis = (pelvis + head) * 0.5;
        let p = space::to_game(pelvis);
        let at = space::to_bevy([p[0] + back.x * CHASE_BACK, p[1] + back.y * CHASE_BACK, p[2] + CHASE_UP]);
        let at = crate::death_cam::clear(&mut phys, pelvis, at);
        let want = Transform::from_translation(at).looking_at(pelvis, Vec3::Y);
        let k = 1.0 - (-real.delta_secs() * CHASE_RATE).exp();
        let from = last.unwrap_or(*t);
        let out = Transform { translation: from.translation.lerp(want.translation, k), rotation: from.rotation.slerp(want.rotation, k).normalize(), scale: Vec3::ONE };
        if out.translation.is_finite() && out.rotation.is_finite() {
            *last = Some(out);
            *t = out;
        }
        return;
    }
    if !d.phase.lies() && !matches!(d.phase, Phase::Rising { aligned: false, .. }) {
        return;
    }
    match d.held {
        Some(h) => *t = h,
        None => d.held = Some(*t),
    }
}

/// The pelvis and the head (game space) in the pose the animator gave the bones, its root at
/// `root`: known in the frame of the pose, before the transforms are propagated.
fn posed_pelvis_head(a: &Animator, root: &Transform) -> Option<([f32; 3], [f32; 3])> {
    let root = root.compute_affine();
    let at = |name: &str| a.skel.by_name.get(name).map(|&i| (root * a.model_space(i)).translation.to_array());
    Some((at("Bip01 Pelvis")?, at("Bip01 Head")?))
}

/// Lay the get-up clip's first pose over where the ragdoll lay, in the frame
/// `player_body.rs` gave it to the body: the character is turned and moved ([`lay_over`]),
/// and the drawn body with them, so it is never seen beside where it lay.
fn lay_clip(mut kd: ResMut<PlayerKnockdown>, body: Res<PlayerBody>, mut phys: ResMut<PhysState>, mut player: ResMut<Player>, mut transforms: Query<&mut Transform>) {
    let Some(Phase::Rising { lay, aligned, shows: true, .. }) = kd.down.as_mut().map(|d| &mut d.phase) else { return };
    if *aligned {
        return;
    }
    *aligned = true;
    let mut root = body.third_rig().and_then(|(root, _)| transforms.get_mut(root).ok());
    let got = root.as_deref().zip(body.script_animators().1).and_then(|(root, a)| posed_pelvis_head(a, root));
    let (Some(got), Some(want)) = (got, *lay) else {
        warn!("player knockdown: not laid over the ragdoll: {}{}", if got.is_none() { "no pelvis and head in the clip's pose " } else { "" }, if lay.is_none() { "no pelvis and head where the ragdoll lay" } else { "" });
        return;
    };
    let (was, old) = (player.heading, Vec3::from_array(player.feet));
    let Some((heading, feet)) = lay_over(player.feet, was, got, want) else {
        warn!("player knockdown: not laid over the ragdoll: pelvis to head lies flat over {:.1} units in the clip's pose ({:?} to {:?}) and {:.1} in the ragdoll's ({:?} to {:?}), under 1", Vec2::new(got.1[0] - got.0[0], got.1[1] - got.0[1]).length(), got.0, got.1, Vec2::new(want.1[0] - want.0[0], want.1[1] - want.0[1]).length(), want.0, want.1);
        return;
    };
    // The way round the short way, for the log.
    let turned = (heading - was).sin().atan2((heading - was).cos()).to_degrees();
    let moved = Vec2::new(feet[0] - old.x, feet[1] - old.y).length();
    player.heading = heading;
    phys.place_player(feet, 60.0, 1000.0);
    player.feet = phys.player.as_ref().map_or(feet, |c| c.feet);
    if let Some(root) = root.as_mut() {
        // Compass headings turn clockwise from above.
        let turn = Quat::from_rotation_z(was - heading);
        root.translation = Vec3::from_array(player.feet) + turn * (root.translation - old);
        root.rotation = turn * root.rotation;
    }
    info!("player knockdown: laid over the ragdoll: turned {turned:.0}°, moved {moved:.0} units");
}

fn report(mut exit: MessageReader<AppExit>, kd: Res<PlayerKnockdown>) {
    if exit.read().last().is_none() || kd.shown == 0 {
        return;
    }
    info!("player knockdown: {} knockdown(s) shown, {} get-up clip(s){}", kd.shown, kd.clips, if kd.active() { ", the player down at exit" } else { "" });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..2).all(|i| (a[i] - b[i]).abs() < 1e-3)
    }

    #[test]
    fn a_pose_is_laid_over_the_ragdoll() {
        // The clip's pelvis 10 north of the feet, head further north; the ragdoll lies
        // with its pelvis at (100, 0) and its head to the east.
        let feet = [0.0, 0.0, 5.0];
        let got = ([0.0, 10.0, 0.0], [0.0, 60.0, 0.0]);
        let want = ([100.0, 0.0, 0.0], [150.0, 0.0, 0.0]);
        let (heading, at) = lay_over(feet, 0.0, got, want).unwrap();
        // North to east: a quarter turn clockwise.
        assert!((heading - std::f32::consts::FRAC_PI_2).abs() < 1e-4, "{heading}");
        // The pelvis, turned with the feet, lands on the ragdoll's: 10 east of the feet.
        assert!(close(at, [90.0, 0.0, 5.0]), "{at:?}");
        assert_eq!(at[2], 5.0);
        // Already lying right: nothing moves.
        let (h, at) = lay_over(feet, 1.0, want, want).unwrap();
        assert!((h - 1.0).abs() < 1e-5 && close(at, feet));
        // A body standing on end gives no line along the ground.
        assert!(lay_over(feet, 0.0, ([0.0; 3], [0.0, 0.0, 50.0]), want).is_none());
    }

    #[test]
    fn the_getup_clip_is_laid_over_only_once_it_shows_in_full() {
        // An idle that fades in over 0.2 s: two 60 Hz frames into the clip the body still
        // shows mostly the standing pose under it, whose pelvis and head lie one above the
        // other (0.6 units apart flat in the face-up case that was never laid over
        // [observed: knockdown-player, 2026-11-11]).
        let keys = fnv_actor::idle_play::IdleKeys { length: 2.0, loop_range: None, blend_in: 0.2, blend_out: 0.2 };
        let mut play = fnv_actor::idle_play::IdlePlay::new(keys, Some(1));
        play.advance(2.0 / 60.0);
        assert!(play.weight() < 0.5, "{}", play.weight());
        let idle = Some(FormId(0x3BD9));
        assert!(!shown_in_full(Some((0x3BD9, None, play.weight())), idle));
        play.advance(0.2);
        assert!(shown_in_full(Some((0x3BD9, None, play.weight())), idle));
        // Another idle, a script's group, or nothing playing: not the get-up clip.
        assert!(!shown_in_full(Some((0x3BDA, None, 1.0)), idle));
        assert!(!shown_in_full(Some((0, Some(3), 1.0)), idle));
        assert!(!shown_in_full(None, idle));
        assert!(!shown_in_full(Some((0x3BD9, None, 1.0)), None));
    }

    fn down(chase: Option<(Vec2, Option<Transform>)>, phase: Phase) -> PlayerKnockdown {
        let revive = chase.is_some();
        PlayerKnockdown { down: Some(Down { was_first: true, outside: false, body: None, phase, real: 0.0, held: None, chase, face_up: None, revive }), ..default() }
    }

    /// Only the knockdown the duel noted is followed, from the winner's side.
    #[test]
    fn a_duels_throw_is_followed_from_the_winners_side() {
        let v = Some([-226.0, 226.0, 180.0]);
        assert_eq!(winner_side(None, v), None);
        assert_eq!(winner_side(v, Some([0.0; 3])), None);
        let back = winner_side(v, v).unwrap();
        assert!((back - Vec2::new(1.0, -1.0).normalize()).length() < 1e-5);
    }

    /// The loser is seen from outside throughout, and lies until the get-up clip shows in
    /// full instead of standing first.
    #[test]
    fn a_duels_loser_lies_until_the_getup_clip_shows_in_full() {
        let back = Vec2::NEG_Y;
        let held = PlayerControl { pov: Pov::First, ..default() };
        let mut kd = down(Some((back, None)), Phase::Lying);
        kd.down.as_mut().unwrap().revive = false;
        assert!(kd.third_person_view(&held) && !kd.revive_lying());
        kd.down.as_mut().unwrap().body = Some((Entity::PLACEHOLDER, player_rig()));
        assert!(kd.lying() && kd.ragdolled());
        kd.down.as_mut().unwrap().phase = Phase::Asked { idle: None, face_down: false, since: 0.0 };
        assert!(kd.third_person_view(&held) && kd.lying() && kd.ragdolled());
        kd.down.as_mut().unwrap().phase = Phase::Rising { idle: None, lay: None, aligned: false, shows: true, since: 0.0, seen: true };
        assert!(kd.third_person_view(&held) && !kd.lying() && !kd.ragdolled());
    }

    /// Revived from first person: the held controls keep the player's own view in first
    /// person (`ControlLocks::ALL` sets `Pov::First` every frame), yet the camera follows
    /// the body from outside while it lies and gets up, so the body is drawn as from
    /// outside and the first-person arms are not (#7449).
    #[test]
    fn a_revive_is_seen_from_outside_while_the_view_is_held_in_first_person() {
        let held = PlayerControl { pov: Pov::First, ..default() };
        assert!(!held.third_person_view(), "the locks' first person");
        let chase = Some((Vec2::NEG_Y, None));
        let lying = down(chase, Phase::Lying);
        assert!(lying.camera_outside() && lying.third_person_view(&held));
        let rising = down(chase, Phase::Rising { idle: None, lay: None, aligned: false, shows: false, since: 0.0, seen: false });
        assert!(rising.camera_outside() && rising.third_person_view(&held), "getting up");
        // Not knocked down, or in first person without a ragdoll: the player's own view.
        assert!(!PlayerKnockdown::default().third_person_view(&held));
        assert!(!down(None, Phase::Lying).third_person_view(&held));
        let third = PlayerControl { pov: Pov::Third, ..default() };
        assert!(PlayerKnockdown::default().third_person_view(&third));
    }

    /// The clip's first pose is over the ragdoll in the frame the body is given it, the drawn
    /// body with the character, and only that once.
    #[test]
    fn the_getup_clip_is_laid_over_the_ragdoll_in_its_first_frame() {
        // The clip lies with its pelvis 10 ahead of the feet and its head 60 ahead.
        let locals = [0.0, 10.0, 50.0].map(|y| Transform::from_xyz(0.0, y, 0.0)).to_vec();
        let names = ["Bip01", "Bip01 Pelvis", "Bip01 Head"];
        let skel = nvf_assets::actor::PreparedSkeleton {
            names: names.map(|n| Some(n.to_string())).to_vec(),
            parents: vec![None, Some(0), Some(1)],
            locals,
            by_name: names.iter().enumerate().map(|(i, n)| (n.to_string(), i)).collect(),
            ..default()
        };
        let feet = [100.0, 0.0, 0.0];
        let want = ([100.0, 0.0, 0.0], [150.0, 0.0, 0.0]);
        let mut app = App::new();
        let root = app.world_mut().spawn(Transform::from_translation(Vec3::from_array(feet))).id();
        let rig = ActorRig {
            reference: FormId::PLAYER_REF.0,
            base: 0,
            body: 0,
            skeleton: String::new(),
            skel: std::sync::Arc::new(skel),
            nodes: vec![root; 3],
            base_scale: 1.0,
        };
        app.insert_resource(down(None, Phase::Rising { idle: None, lay: Some(want), aligned: false, shows: false, since: 0.0, seen: false }))
            .insert_resource(PlayerBody::synthetic_script_models((root, rig), None))
            .init_resource::<PhysState>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet, body_eye: None, body_view: None, placed: None })
            .add_systems(Update, lay_clip);
        // Not before the body has the clip's pose.
        app.update();
        assert_eq!(app.world().resource::<Player>().feet, feet);
        if let Some(Phase::Rising { shows, .. }) = app.world_mut().resource_mut::<PlayerKnockdown>().down.as_mut().map(|d| &mut d.phase) {
            *shows = true;
        }
        for _ in 0..2 {
            app.update();
            let player = app.world().resource::<Player>();
            assert!((player.heading - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "{}", player.heading);
            assert!((player.feet[0] - 90.0).abs() < 0.01 && player.feet[1].abs() < 0.01, "{:?}", player.feet);
            let a = app.world().resource::<PlayerBody>().script_animators().1.unwrap();
            let got = posed_pelvis_head(a, app.world().get::<Transform>(root).unwrap()).unwrap();
            assert!(Vec3::from(got.0).truncate().distance(Vec2::new(100.0, 0.0)) < 0.01, "{got:?}");
            assert!(Vec3::from(got.1).truncate().distance(Vec2::new(150.0, 0.0)) < 0.01, "{got:?}");
        }
    }

    #[test]
    fn the_player_gets_up_as_the_clip_of_that_side_lies() {
        let pelvis = [100.0, 50.0, 8.0];
        for face_down in [false, true] {
            for degrees in [0.0_f32, 70.0, 135.0, 250.0] {
                let way = degrees.to_radians();
                let head = [pelvis[0] + 50.0 * way.sin(), pelvis[1] + 50.0 * way.cos(), 10.0];
                let heading = getup_heading(pelvis, head, face_down).unwrap();
                // The clip's pose for a character facing so: its head ahead face down, its
                // feet ahead face up. Laid over the body it is not turned.
                let ahead = if face_down { 50.0 } else { -50.0 };
                let got = (pelvis, [pelvis[0] + ahead * heading.sin(), pelvis[1] + ahead * heading.cos(), 10.0]);
                let (turned, _) = lay_over(pelvis, heading, got, (pelvis, head)).unwrap();
                assert!((turned - heading).cos() > 0.9999, "{face_down} {degrees}: {heading} to {turned}");
                // Face down the character faces the way the head lies, face up away from it.
                assert!((heading - way).cos() * ahead.signum() > 0.9999, "{face_down} {degrees}: {heading}");
            }
        }
        assert!(getup_heading(pelvis, [pelvis[0], pelvis[1], 60.0], true).is_none());
    }

    fn player_rig() -> ActorRig {
        ActorRig {
            reference: FormId::PLAYER_REF.0,
            base: 0,
            body: 0,
            skeleton: String::new(),
            skel: std::sync::Arc::new(nvf_assets::actor::PreparedSkeleton::default()),
            nodes: vec![],
            base_scale: 1.0,
        }
    }

    /// Fallen in first person with a ragdoll: seen from outside until up, whatever the held
    /// controls do to the player's own view, and first person again after it.
    #[test]
    fn a_first_person_fall_is_seen_from_outside_and_ends_in_first_person() {
        use nvf_play::control::{ApplyLocks, ControlLocks};
        let mut intent = nvf_play::player::MoveIntent::default();
        let phases = [
            Phase::Lying,
            Phase::Asked { idle: None, face_down: false, since: 0.0 },
            Phase::Rising { idle: None, lay: None, aligned: true, shows: true, since: 0.0, seen: true },
        ];
        for phase in phases {
            let lies = phase.lies();
            let mut kd = down(None, phase);
            kd.down.as_mut().unwrap().body = Some((Entity::PLACEHOLDER, player_rig()));
            let mut control = PlayerControl { knockdown_cam: kd.seen_from_outside(), ..default() };
            ControlLocks::ALL.apply(&mut intent, &mut control);
            assert!(control.pov == Pov::First && control.third_person_view() && !kd.camera_outside());
            assert_eq!(kd.ragdolled(), lies);
            kd.down.take().unwrap().view_back(&mut control);
            control.knockdown_cam = kd.seen_from_outside();
            assert!(control.pov == Pov::First && !control.third_person_view());
        }
    }

    /// The real systems over a game without data (so without a body).
    fn game_app(pov: Pov, scene_cam: bool) -> App {
        use nvf_play::control::{enforce_locks, ControlLocks, LockStats};
        let mut app = App::new();
        app.add_plugins(PlayerKnockdownPlugin)
            .add_systems(Update, enforce_locks)
            .add_message::<nvf_play::combat::ActorPush>()
            .init_resource::<Time<Real>>()
            .init_resource::<ControlLocks>()
            .init_resource::<LockStats>()
            .init_resource::<nvf_play::player::MoveIntent>()
            .init_resource::<nvf_play::furniture::PlayerSeat>()
            .init_resource::<PlayerBody>()
            .init_resource::<Ragdolls>()
            .init_resource::<crate::death_cam::DeathCam>()
            .insert_resource(PlayerControl { pov, scene_cam, ..default() })
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(ScriptState::over_plugins(&[]));
        app
    }

    fn knock(app: &mut App, rising: Option<f64>) {
        use fnv_game::unconscious::{Cause, KnockOut};
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let knocked = KnockOut { cause: Cause::Pushed, at: 0.0, facing_up: None, left_up: None, held: false, rising, pushed: true, shove: None };
        script.rt.as_mut().unwrap().game.extra.entry(FormId::PLAYER_REF).or_default().knocked_out = Some(knocked);
    }

    /// The player's view while down, and the one they have in the frame they are up, the
    /// controls still held in it.
    fn views(pov: Pov, scene_cam: bool) -> (PlayerControl, PlayerControl) {
        use nvf_play::control::ControlLocks;
        let me = FormId::PLAYER_REF;
        let mut app = game_app(pov, scene_cam);
        app.update();
        knock(&mut app, None);
        app.world_mut().resource_mut::<PlayerControl>().scene_cam = false;
        *app.world_mut().resource_mut::<ControlLocks>() = ControlLocks::ALL;
        app.update();
        app.update();
        assert!(app.world().resource::<PlayerKnockdown>().active());
        let lying = *app.world().resource::<PlayerControl>();
        knock(&mut app, Some(2.4));
        app.update();
        assert!(!app.world().resource::<PlayerKnockdown>().active());
        assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.knockout(me).is_none());
        (lying, *app.world().resource::<PlayerControl>())
    }

    #[test]
    fn the_view_before_the_fall_comes_back_in_a_frame_that_still_holds_the_controls() {
        let (lying, up) = views(Pov::Third, false);
        assert!(lying.pov == Pov::First && lying.knockdown_cam && lying.third_person_view(), "{lying:?}");
        assert!(up.pov == Pov::Third && !up.knockdown_cam, "{up:?}");
        for scene_cam in [false, true] {
            let (_, up) = views(Pov::First, scene_cam);
            assert!(up.pov == Pov::First && !up.third_person_view(), "{up:?}");
        }
    }

    /// Knocked down behind a mod's panel with a live vehicle view: in that same frame the
    /// view is dropped, and the camera is held where the game had it, not where the view was.
    #[test]
    fn a_fall_takes_the_camera_from_a_live_vehicle_view() {
        use crate::codemod_ui_live_camera::{self, LiveVehicleCamera};
        use nvf_codemods::codemod_p2b::{BodyVisibility, CameraLayerState};
        let [eye, behind, shot] = [1.0, 2.0, 3.0].map(|x| Transform::from_xyz(x, 0.0, 0.0));
        let mut app = game_app(Pov::First, false);
        app.add_plugins(bevy::state::app::StatesPlugin)
            .init_state::<nvf_play::PlayState>()
            .init_resource::<PhysState>()
            .init_resource::<CameraLayerState>();
        codemod_ui_live_camera::install(&mut app);
        // The game's own camera leaves the eye once the player is down.
        let place = move |kd: Res<PlayerKnockdown>, mut cams: Query<&mut Transform, With<PlayerCamera>>| {
            *cams.single_mut().unwrap() = if kd.active() { behind } else { eye };
        };
        app.add_systems(Update, place.in_set(nvf_play::player::BodySet).before(follow).before(codemod_ui_live_camera::live_vehicle_camera_system));
        let camera = app.world_mut().spawn((PlayerCamera, eye, Projection::Perspective(PerspectiveProjection::default()))).id();
        app.update();
        app.world_mut().resource_mut::<LiveVehicleCamera>().show_for_test(shot);
        app.update();
        assert_eq!(*app.world().get::<Transform>(camera).unwrap(), shot);
        assert!(!app.world().resource::<CameraLayerState>().is_empty());

        app.world_mut().resource_mut::<LiveVehicleCamera>().show_for_test(shot);
        knock(&mut app, None);
        for _ in 0..2 {
            app.update();
            assert!(app.world().resource::<PlayerKnockdown>().active());
            assert_eq!(*app.world().get::<Transform>(camera).unwrap(), eye);
            let layers = app.world().resource::<CameraLayerState>();
            assert!(layers.is_empty() && !layers.locks_player_movement());
            assert_eq!(layers.resolved_body_visibility(), BodyVisibility::Inherit);
            assert!(!app.world().resource::<LiveVehicleCamera>().has_shot());
        }
    }

    #[test]
    fn the_getup_idles_are_named_by_side() {
        assert_eq!(GETUP_IDLES, ["GetUpFaceUp", "GetUpFaceDown"]);
        assert!(!PlayerKnockdown::default().active() && !PlayerKnockdown::default().ragdolled());
    }
}
