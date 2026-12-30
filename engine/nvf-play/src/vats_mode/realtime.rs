//! The real-time V.A.T.S. style (docs/design/vats-mode.md §22) [design: the fork owner
//! 2026-12-10, "it should use the pre existing limb highlighting logic that nvf uses for
//! the classic, though aiming should be done with the mouse or right stick and there
//! should be no marking - it is just a percentage based auto aim, movement should be
//! enabled"; and the owner's answers of 2026-12-11].
//!
//! - **On and off**: V (`Control::Vats`) with the style chosen and a gun or a melee
//!   weapon in hand turns it on; V again, or B on a controller, turns it off (the
//!   controls bound to B are held back meanwhile, `ControlHold::pad_back`); so does
//!   putting the weapon away, another weapon, a menu, a script's lock on fighting, death,
//!   or the AP falling below one round's. Nothing is queued: it is real time. The mode
//!   itself stays off ([`Phase::Off`]): the world runs at its own speed, the player walks
//!   and turns the view as always.
//! - **The lit limb**: the actor under the crosshair, else the best one in sight within
//!   [`CONE`] ([`target`]: enemies and the actor already lit get a head start, and the
//!   latter stays eligible out to [`HOLD_CONE`]), and of its parts the one under the crosshair,
//!   else the one in sight nearest the crosshair's line ([`nearest`]).
//!   That part is lit by nvforever's `vats_highlight` (`VatsMode::highlighted`), and its
//!   chance is the one label drawn (`draw_previews`), over its head in the HUD's colour
//!   [design: the fork owner 2026-12-29], worked out as Mark and Fire's are
//!   (§17). Other co-op players are never lit.
//! - **Rounds**: with a part lit and the trigger held, every round the weapon fires on
//!   its own cycle (an automatic's whole stream) goes at the part: rolled on the shown
//!   chance (§17.4), a hit straight at it, a miss wide of it ([`wide_point`]), through
//!   `crate::combat::fire` (`VatsMode::rt_gun_fired`). Each round takes the attack's AP
//!   shared out over a burst's rounds ([`round_cost`]).
//! - **Melee**: a swing's blow with a part lit within reach lands on it on the shown
//!   chance, or on no one (`VatsMode::melee_mark`); each blow takes the attack's AP,
//!   shared out over an automatic blade's blows.
//! - **AP**: they do not come back while the style is on, and drain at [`DRAIN`] a
//!   second besides ([`drained`]).
//!
//! Log: `vats realtime: on (...)`, `vats realtime: off (<why>)`, `vats realtime: shot|blow at
//! <name> <part>: <chance>% to hit: hit|missed (rolled <r>), <cost> AP`.

use super::*;
use crate::bindings::ControlHold;

/// AP a second the style drains while on [design: the fork owner 2026-12-11, "a slow
/// drain the whole time you're in VATS"; two a second empties a 70 AP bar in 35 s].
pub const DRAIN: f32 = 2.0;

/// How much wider than a first draw a missed round is drawn when every first draw's line
/// still meets the target (a big creature's other parts) [design].
const WIDER: [f32; 3] = [1.0, 2.0, 3.0];

/// How far off the crosshair an actor in sight is still lit, degrees [design: the fork
/// owner 2026-12-29, "it should have some more forgiveness"; Mark and Fire's 10 asked the
/// player to aim at the target already].
pub const CONE: f32 = 25.0;
/// How far off the crosshair the actor lit already stays lit [design].
pub const HOLD_CONE: f32 = 35.0;
/// An enemy counts as this much nearer the crosshair than a bystander, degrees [design].
const ENEMY_LEAD: f32 = 12.0;
/// The actor lit already counts as this much nearer than another [design].
const HELD_LEAD: f32 = 8.0;
/// How far to each side of its middle and top an actor's body reaches, game units: one at
/// arm's length fills more of the view than its middle's angle says [design].
const BODY_HALF: f32 = 20.0;
/// An actor counts as a degree further off the crosshair for every so many units away, so
/// the near one of two goes first [design].
const FAR_DEGREE: f32 = 400.0;
/// The label's point is this far over the middle of the highest part, game units [design].
const OVER_HEAD: f32 = 16.0;

/// An actor near the crosshair: its `angle` off the line in degrees ([`body_angle`]) and
/// how `far` it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Near {
    pub actor: u32,
    pub angle: f32,
    pub far: f32,
    pub enemy: bool,
    pub held: bool,
}

/// Degrees between the line from `from` along `dir` (a unit vector) and the nearest of the
/// body's `points`, less what [`BODY_HALF`] covers at that distance; `None` without points.
pub fn body_angle(from: [f32; 3], dir: [f32; 3], points: impl IntoIterator<Item = [f32; 3]>) -> Option<f32> {
    let one = |p: [f32; 3]| {
        let d = [p[0] - from[0], p[1] - from[1], p[2] - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3);
        let angle = ((d[0] * dir[0] + d[1] * dir[1] + d[2] * dir[2]) / len).clamp(-1.0, 1.0).acos();
        (angle - (BODY_HALF / len).atan()).max(0.0).to_degrees()
    };
    points.into_iter().map(one).min_by(f32::total_cmp)
}

/// The actors to try, best first; those too far off the crosshair are left out. `widest`
/// is the angular limit used when the sighted camera has no viewport.
pub fn ranked(mut near: Vec<Near>, widest: f32) -> Vec<Near> {
    let lead = |n: &Near| n.angle + n.far / FAR_DEGREE - if n.enemy { ENEMY_LEAD } else { 0.0 } - if n.held { HELD_LEAD } else { 0.0 };
    near.retain(|n| n.angle <= (if n.held { HOLD_CONE } else { CONE }).min(widest));
    near.sort_by(|a, b| lead(a).total_cmp(&lead(b)));
    near
}

/// The ray can just graze an exposed end of a part whose centre is hidden.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Contact {
    pub part: Option<u8>,
    pub point: [f32; 3],
}

/// The actor real time lights and, with the crosshair on it, the part it is on: the one
/// under the crosshair, else the first of [`ranked`] whose middle or highest part is in sight. A
/// companion is lit only under the crosshair, another player never ([`preview_actor`]).
#[allow(clippy::too_many_arguments)]
pub(super) fn target(
    v: &VatsMode,
    phys: &mut PhysState,
    mut script: Option<&mut ScriptState>,
    sim: &mut SimState,
    eye: [f32; 3],
    from: [f32; 3],
    dir: [f32; 3],
    reach: f32,
    filter: &Filter,
    sight_fov: f32,
) -> Option<(u32, Option<Contact>)> {
    let rt = v.rt.as_ref()?;
    if let Some((Owner::Actor { form_id, part, .. }, point)) = phys.ray(from, dir, reach, filter.clone()).map(|h| (h.owner, h.point)) {
        if !crate::combat::is_dead(script.as_deref(), form_id) {
            if !rt.in_view(point) {
                return None;
            }
            preview_actor(true, Some(ClassicTarget::Actor(form_id)), script.as_deref())?;
            barred(v, script.as_deref_mut(), sim, form_id).ok()?;
            let part = (part != fnv_phys::actors::WHOLE).then_some(part);
            return Some((form_id, Some(Contact { part, point })));
        }
    }
    let held = rt.lit.map(|(actor, _)| actor);
    let widest = if sight_fov > 0.0 { sight_fov / 2.0 } else { f32::MAX };
    let visible = |p: &[f32; 3]| rt.in_view(*p);
    let mut near = Vec::new();
    for actor in phys.world.actor_volumes() {
        if actor == FormId::PLAYER_REF.0 {
            continue;
        }
        let Some(p) = phys.world.actor_aim_point(actor) else { continue };
        let d = [p[0] - from[0], p[1] - from[1], p[2] - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if !(1.0..=reach).contains(&len) {
            continue;
        }
        let top = phys.world.actor_highest_part_center(actor);
        let Some(angle) = body_angle(from, dir, std::iter::once(p).chain(top).filter(visible)) else { continue };
        let limit = if held == Some(actor) { HOLD_CONE } else { CONE };
        if angle > limit.min(widest) || crate::combat::is_dead(script.as_deref(), actor) {
            continue;
        }
        let id = FormId(actor);
        let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|s| &s.game);
        if fnv_game::coop::is_player_actor(actor, game.is_some_and(|g| g.is_coop_actor(id))) || game.is_some_and(|g| g.is_teammate(id)) {
            continue;
        }
        near.push(Near { actor, angle, far: len, enemy: false, held: held == Some(actor) });
    }
    if let Some(s) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).filter(|_| !near.is_empty()) {
        with_world(s, sim, |s| {
            for n in &mut near {
                n.enemy = crate::hud_target::hostile_to_player(&mut s.game, FormId(n.actor));
            }
        });
    }
    let winner = ranked(near, widest).into_iter().find(|n| {
        let actor = n.actor;
        let points = [phys.world.actor_aim_point(actor), phys.world.actor_highest_part_center(actor)];
        if !points.into_iter().flatten().filter(visible).any(|p| in_sight(phys, from, p)) {
            return false;
        }
        // Around a shoulder camera's cover the eye may see only a limb, or nothing.
        // In the latter case try the next actor before building a preview or calling mods.
        if eye != from && !points.into_iter().flatten().filter(visible).any(|p| in_sight(phys, eye, p))
            && !phys.world.actor_part_centers(actor).into_iter().filter(visible).any(|p| in_sight(phys, eye, p))
        {
            return false;
        }
        barred(v, script.as_deref_mut(), sim, actor).is_ok()
    })?;
    if v.preview.target != Some(ClassicTarget::Actor(winner.actor)) {
        info!("vats realtime: acquired {:08X} off ray at {:.1} degrees after body allowance", winner.actor, winner.angle);
    }
    Some((winner.actor, None))
}

/// Why the style ends when the AP run out (also the HUD's line).
const OUT_OF_AP: &str = "out of action points";

/// One round's roll on the lit part, kept until a round or blow leaves with it.
#[derive(Debug, Clone)]
struct Roll {
    /// The roll in [0, 1): it hits when below the part's chance at the moment the round
    /// leaves.
    u: f32,
    /// The draws a miss's wide point is taken from ([`wide_point`]).
    draws: [(f32, f32); MISS_DRAWS],
}

/// What left, or would leave now, with a roll: to spend and log.
#[derive(Debug, Clone)]
struct Out {
    name: String,
    part: String,
    chance: f32,
    rolled: f32,
    hit: bool,
    rounds: u32,
}

/// The style's state while it is on.
#[derive(Debug, Default, Clone)]
pub(super) struct Rt {
    /// Last projected view down the sights. The 3D scope samples a disc in a square image.
    pub(super) view: Option<EntryFrustum>,
    pub(super) lens: bool,
    /// The actor and part lit now.
    pub lit: Option<(u32, Option<u8>)>,
    /// AP one round or blow takes ([`round_cost`]).
    cost: f32,
    melee: bool,
    drew_weapon: bool,
    attacked: bool,
    /// The roll for the next round.
    next: Option<Roll>,
    /// The roll's outcome now, for the round that leaves with it.
    shown: Option<Out>,
    /// Rounds that left with a roll since the last frame.
    out: Vec<Out>,
    /// The melee blow on the lit part within reach (`VatsMode::melee_mark`): its actor,
    /// point, reach and whether the roll lets it land.
    pub blow: Option<(u32, [f32; 3], f32, bool)>,
}

impl VatsMode {
    /// The Real Time preview belongs to the mounted lens, including its part mask.
    pub fn real_time_lens(&self) -> bool {
        self.rt.as_ref().is_some_and(|rt| rt.lens)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test_real_time_lens() -> Self {
        Self { style: VatsStyle::RealTime, rt: Some(Rt { lens: true, ..default() }), ..default() }
    }
}

impl Rt {
    pub(super) fn in_view(&self, point: [f32; 3]) -> bool {
        self.view.as_ref().is_none_or(|view| {
            view.contains(point).is_some_and(|(_, radius)| !self.lens || radius <= 1.0)
        })
    }

    /// Record any attack for the holster tweak and charge AP only for an aimed attack.
    pub(super) fn fired(&mut self, rounds: u32) {
        self.attacked = true;
        if let Some(o) = self.shown.take() {
            self.out.push(Out { rounds, ..o });
            self.next = None;
            self.blow = None;
        }
    }

    pub(super) fn interrupt(&mut self, processed: u32) {
        if let Some(out) = self.out.last_mut() {
            out.rounds = processed;
        }
    }

    /// A melee blow: one at the lit part takes AP, an ordinary swing only counts as an attack.
    pub(super) fn blow_out(&mut self, aimed: bool) {
        if aimed {
            self.fired(1);
        } else {
            self.attacked = true;
        }
    }

    fn restore_holster(&self, same_weapon_out: bool) -> bool {
        self.drew_weapon && !self.attacked && same_weapon_out
    }
}

/// AP one round of an attack takes: the attack's `cost` (one shot, one burst, one swing)
/// shared out over its `rounds` [design: the fork owner 2026-12-11, "a 3-shot burst
/// costing 9 AP means 3 AP per shot"].
pub fn round_cost(cost: f32, rounds: u32) -> f32 {
    cost / rounds.max(1) as f32
}

/// The rounds of one attack of `style`; `blows` for a melee weapon.
pub fn rounds_of(style: AttackStyle, blows: u32) -> u32 {
    match style {
        AttackStyle::Burst { shots, .. } => shots,
        AttackStyle::Melee => blows,
        AttackStyle::Single | AttackStyle::Thrown => 1,
    }
}

/// The AP `dt` seconds in the style take, at most what is left.
pub fn drained(ap: f32, dt: f32) -> f32 {
    (DRAIN * dt.max(0.0)).min(ap.max(0.0))
}

/// The AP `rounds` rounds of `cost` take, at most what is left.
pub fn spent(ap: f32, cost: f32, rounds: u32) -> f32 {
    (cost * rounds as f32).min(ap.max(0.0))
}

/// Whether the style stays on with `ap` left: one more round's worth.
pub fn stays(ap: f32, cost: f32) -> bool {
    ap + 1e-3 >= cost
}

/// The point a missed round goes through: the first of the `draws` (`miss_point`) whose
/// line from `eye` does not meet the target (`meets`), then the same drawn wider
/// ([`WIDER`]); the widest last draw if every one does. A miss does not land on the
/// target it missed [observed: the first version, a miss that still struck].
pub fn wide_point(eye: [f32; 3], point: [f32; 3], draws: &[(f32, f32)], mut meets: impl FnMut([f32; 3]) -> bool) -> [f32; 3] {
    let mut last = point;
    for k in WIDER {
        for &(u1, u2) in draws {
            let m = miss_point(eye, point, u1, u2);
            let p = [point[0] + (m[0] - point[0]) * k, point[1] + (m[1] - point[1]) * k, point[2] + (m[2] - point[2]) * k];
            if !meets(p) {
                return p;
            }
            last = p;
        }
    }
    last
}

/// Of the parts' points, the one nearest the crosshair's line from `from` along `dir` (a
/// unit vector), by angle; points behind the eye are skipped.
fn nearest(from: [f32; 3], dir: [f32; 3], parts: &[PreviewPart]) -> Option<usize> {
    let mut best: Option<(f32, usize)> = None;
    for (i, part) in parts.iter().enumerate().filter(|(_, p)| p.shown) {
        let p = part.spot.point;
        let d = [p[0] - from[0], p[1] - from[1], p[2] - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if len < 1e-3 {
            continue;
        }
        let cos = (d[0] * dir[0] + d[1] * dir[1] + d[2] * dir[2]) / len;
        if cos > 0.0 && best.is_none_or(|b| cos > b.0) {
            best = Some((cos, i));
        }
    }
    best.map(|b| b.1)
}

/// A direct hit wins only with a valid aim point, just like an off-ray choice.
fn lit_part(from: [f32; 3], dir: [f32; 3], parts: &[PreviewPart]) -> Option<usize> {
    parts.iter().position(|p| p.under && p.shown).or_else(|| nearest(from, dir, parts))
}

fn label_point(phys: &PhysState, actor: u32) -> Option<[f32; 3]> {
    if let Some([x, y, z]) = phys.world.actor_highest_part_center(actor) {
        return Some([x, y, z + OVER_HEAD]);
    }
    let body = phys.world.actor_volume(actor)?;
    let [x, y, z] = body.feet;
    Some([x, y, z + body.height.max(2.0 * body.radius)])
}

/// The social list follows snapshots. The runtime already identifies host stand-ins,
/// and guest puppets have reserved references even before the list catches up.
pub(super) fn preview_actor(real_time: bool, target: Option<ClassicTarget>, script: Option<&ScriptState>) -> Option<ClassicTarget> {
    target.filter(|target| {
        if !real_time {
            return true;
        }
        !target.actor().is_some_and(|id| {
            let stand_in = script.and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_coop_actor(FormId(id)));
            fnv_game::coop::is_player_actor(id, stand_in)
        })
    })
}

fn leave(v: &mut VatsMode, why: &str, restore_holster: bool, sounds: &mut Sounds) {
    if let Some(rt) = v.rt.take() {
        v.preview = Preview::default();
        v.rt_aim = None;
        v.put_away |= rt.restore_holster(restore_holster);
        sounds.play(v, "UIVATSExit");
        info!("vats realtime: off ({why})");
    }
}

/// A refused entry: a weapon drawn for it goes back, as Classic's refusals do.
fn refuse(v: &mut VatsMode, why: &str, hud: &mut HudMessage, sounds: &mut Sounds) {
    v.put_away |= std::mem::take(&mut v.drew_weapon);
    refuse_enter(v, why, hud, sounds);
}

/// Take `amount` AP off the player (none in god mode).
fn take_ap(script: Option<&mut ScriptState>, sim: &mut SimState, amount: f32) {
    if amount <= 0.0 || crate::combat::god_mode() {
        return;
    }
    if let Some(rt) = script.and_then(|s| s.rt.as_mut()) {
        with_world(rt, sim, |rt| fnv_game::functions::add_actor_value_damage(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, f64::from(amount)));
    }
}

/// The hold on the controls bound to B (`ControlHold::pad_back`): on while real time is
/// on, and after it until the B that left is let go, since a control that acts on its
/// release (the Pip-Boy) must not follow it [design: as the classic screen's B, issue
/// #2311]. Its own system, after [`frame`]: `ControlInput` reads the hold, so `frame`
/// cannot also write it.
pub(super) fn hold_b(vats: Res<VatsMode>, pads: crate::pad::ActionPads, hold: Option<ResMut<ControlHold>>) {
    let Some(mut hold) = hold else { return };
    let b_down = pads.iter().any(|g| g.pressed(GamepadButton::East));
    let want = held_back(vats.rt.is_some(), hold.pad_back, b_down);
    if hold.pad_back != want {
        hold.pad_back = want;
    }
}

/// Whether B's controls are held back: real time is `on`, or they `were` and B is still down.
pub fn held_back(on: bool, were: bool, b_down: bool) -> bool {
    on || (were && b_down)
}

#[derive(SystemParam)]
pub(super) struct Sights<'w, 's> {
    cameras: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<PlayerCamera>>,
    lenses: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<crate::aim_zoom::LensCamera>>,
    scope: Option<Res<'w, crate::aim_zoom::Scope>>,
}

#[derive(SystemParam)]
pub(super) struct FrameState<'w> {
    time: Res<'w, Time>,
    state: Res<'w, State<PlayState>>,
    locks: Res<'w, ControlLocks>,
    idle_hold: Option<Res<'w, crate::control::IdleHold>>,
    style: Res<'w, VatsStyle>,
    lobby: Option<Res<'w, crate::lobby_settings::LobbySettings>>,
}

type RuntimeIn<'w> = (ResMut<'w, SimState>, Option<ResMut<'w, ScriptState>>, ResMut<'w, PhysState>);

pub(super) fn frame(
    (state, sights): (FrameState, Sights),
    mut vats: ResMut<VatsMode>,
    (combat, parts): (Option<Res<Combat>>, Res<ActorParts>),
    (mut sim, mut script, mut phys): RuntimeIn,
    (player, control): (Res<Player>, Res<PlayerControl>),
    input: ControlInput,
    (mut hud, mut sounds): (ResMut<HudMessage>, Sounds),
) {
    let FrameState { time, state, locks, idle_hold, style, lobby } = state;
    let v = &mut *vats;
    v.rt_aim = None;
    let ask = std::mem::take(&mut v.rt_ask);
    if *state.get() == PlayState::Loading {
        leave(v, "loading", false, &mut sounds);
        return;
    }
    let Some(combat) = combat else {
        leave(v, "combat is unavailable", false, &mut sounds);
        return;
    };
    let playing = *state.get() == PlayState::Playing;
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let dead = game.is_some_and(|g| g.is_dead(FormId::PLAYER_REF));
    let held = game.is_some_and(|g| g.in_menu());
    let drinking = crate::control::drink_frozen(idle_hold.as_deref());
    let waiting_for_host = lobby.as_ref().is_some_and(|l| l.waiting_for_vats_style_lock());
    if v.rt.is_none() {
        if !ask || v.phase != Phase::Off || waiting_for_host {
            return;
        }
        // On: a gun or a melee weapon in hand [design: the fork owner 2026-12-11,
        // "real-time VATS works for melee too"].
        let allowed = playing && !dead && !held && !drinking && !locks.fighting && control.weapon_out;
        let ready = match validate_enter(VatsStyle::RealTime, &combat, script.as_deref_mut(), &mut sim, phys.world.params.gravity, allowed) {
            Ok(r) if r.weapon.style != AttackStyle::Thrown => r,
            Ok(_) => return refuse(v, "Real-time V.A.T.S. needs a gun or a melee weapon.", &mut hud, &mut sounds),
            Err(why) => return refuse(v, why, &mut hud, &mut sounds),
        };
        let w = ready.weapon;
        let melee = w.style == AttackStyle::Melee;
        let cost = round_cost(w.cost, rounds_of(w.style, combat.player_vats_blows()));
        // At least one round's AP, else it would end as it began.
        if !stays(ready.ap_now - ready.entry_ap as f32, cost) {
            return refuse(v, Refusal::ActionPoints.message(), &mut hud, &mut sounds);
        }
        deduct_entry_ap(script.as_deref_mut(), &mut sim, ready.entry_ap);
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            rt.game.vats_opened = true;
        }
        let sight_fov = combat.sight_fov().filter(|&(id, _)| id == w.id).map_or(0.0, |(_, f)| f);
        v.weapon = Some(InHand { id: w.id, reach: w.reach, style: w.style, melee_reach: w.melee_reach, sight_fov, skill: ready.skill, hit: combat.rules.vats_hit, special: None });
        v.style = VatsStyle::RealTime;
        v.preview = Preview::default();
        v.rt = Some(Rt { cost, melee, drew_weapon: std::mem::take(&mut v.drew_weapon), ..Default::default() });
        v.stats.entered += 1;
        v.fired = 0;
        sounds.play(v, "UIVATSEnter");
        info!(
            "vats realtime: on ({}, {:.1} AP a {} ({:.0} an attack), {} AP)",
            w.edid,
            cost,
            if melee { "blow" } else { "round" },
            w.cost,
            ready.ap_raw.map_or_else(|| "unlimited".to_string(), |a| format!("{:.0}", a.0))
        );
        // A shot on the entry frame uses this frame's preview too. Passive drain
        // still starts on the following frame.
        return aim(v, &combat, &parts, script.as_deref_mut(), &mut sim, &mut phys, &player, &control, &sights);
    }
    // What left since the last frame takes its AP, and the stay drains more [design: the
    // fork owner 2026-12-11, "drains per shot, plus a slow drain the whole time you're
    // in VATS"].
    let (cost, melee, out) = match v.rt.as_mut() {
        Some(rt) => (rt.cost, rt.melee, std::mem::take(&mut rt.out)),
        None => return,
    };
    for o in out {
        let ap = ap_to_mark(script.as_deref_mut(), &mut sim);
        let take = spent(ap, cost, o.rounds);
        take_ap(script.as_deref_mut(), &mut sim, take);
        for _ in 0..o.rounds {
            v.record_roll(o.hit);
        }
        v.fired += o.rounds;
        v.stats.shots += o.rounds;
        v.spent += take;
        v.stats.ap_spent += take;
        info!(
            "vats realtime: {} at {} {}: {:.0}% to hit: {} (rolled {:.0}){}, {take:.1} AP",
            if melee { "blow" } else { "shot" },
            o.name,
            o.part,
            o.chance,
            if o.hit { "hit" } else { "missed" },
            o.rolled,
            if o.rounds > 1 { format!(", {} rounds", o.rounds) } else { String::new() },
        );
    }
    let pad_back = playing && input.pads.iter().any(|g| g.just_pressed(GamepadButton::East));
    let same_weapon_out = control.weapon_out && v.weapon.as_ref().map(|w| w.id) == combat.player_weapon();
    let why = if ask {
        Some("V pressed again")
    } else if pad_back {
        Some("B pressed")
    } else if !playing || held {
        Some("a menu opened")
    } else if dead {
        Some("the player died")
    } else if locks.fighting {
        Some("a script disabled fighting")
    } else if drinking {
        Some(crate::control::idle_hold_why(idle_hold.as_deref()))
    } else if !same_weapon_out {
        Some("the weapon left the hand")
    } else if waiting_for_host || classic::in_use(*style, lobby.as_deref()) != VatsStyle::RealTime {
        // The host's lock changed to another style, or the player's own did, while it ran.
        Some("the V.A.T.S. style changed")
    } else {
        None
    };
    // Skip passive drain on an exit or when prior attacks already spent the last usable AP.
    let why = why.or_else(|| {
        let ap = ap_to_mark(script.as_deref_mut(), &mut sim);
        if !stays(ap, cost) {
            return Some(OUT_OF_AP);
        }
        let drain = drained(ap, time.delta_secs());
        take_ap(script.as_deref_mut(), &mut sim, drain);
        (!stays(ap - drain, cost)).then_some(OUT_OF_AP)
    });
    if let Some(why) = why {
        if why == OUT_OF_AP {
            hud.show(Refusal::ActionPoints.message().to_string());
            sounds.play(v, "UIVATSInsufficientAP");
        }
        // A drink in hand keeps the weapon as it is (the classic styles' exit too).
        return leave(v, why, same_weapon_out && !drinking, &mut sounds);
    }
    aim(v, &combat, &parts, script.as_deref_mut(), &mut sim, &mut phys, &player, &control, &sights);
}

#[allow(clippy::too_many_arguments)]
fn aim(
    v: &mut VatsMode,
    combat: &Combat,
    parts: &ActorParts,
    script: Option<&mut ScriptState>,
    sim: &mut SimState,
    phys: &mut PhysState,
    player: &Player,
    control: &PlayerControl,
    sights: &Sights,
) {
    // Sample here so the first preview also uses the projected view, including lens sway.
    let Some(rt) = v.rt.as_mut() else { return };
    let melee = rt.melee;
    rt.lens = control.aiming && sights.scope.as_ref().is_some_and(|s| s.on && s.lens_3d);
    let camera = if rt.lens {
        sights.lenses.single().ok()
    } else if control.aiming {
        sights.cameras.single().ok()
    } else {
        None
    };
    rt.view = camera.and_then(|(c, t)| EntryFrustum::from_camera(c, t));
    // Share the preview's points and sight checks, then show just the lit choice.
    preview(v, combat, parts, None, None, script, sim, phys, player, control, None);
    let (from, dir) = preview_ray(v, control, player);
    let eye = player.eye();
    let part = lit_part(from, dir, &v.preview.parts);
    let lit = v.preview.target.and_then(ClassicTarget::actor).zip(part);
    // The label stands over the highest part, a person's head.
    v.preview.above = lit.and_then(|(actor, _)| label_point(phys, actor));
    for (i, p) in v.preview.parts.iter_mut().enumerate() {
        let on = lit.is_some_and(|(_, l)| l == i);
        (p.under, p.shown) = (on, on);
    }
    let lit_now = lit.and_then(|(actor, i)| v.preview.parts.get(i).map(|p| (actor, p.part)));
    // A roll for the lit part, kept while it stays lit; another part rolls afresh.
    // (The aim going to another part of the same choice is not another choice, #9449.)
    let same = |was: (u32, Option<u8>)| lit.is_some_and(|(actor, i)| was.0 == actor && v.preview.parts[i].covers(was.1));
    let stale = v.rt.as_ref().is_some_and(|rt| rt.lit != lit_now && !rt.lit.is_some_and(same));
    if stale {
        if let Some((actor, i)) = lit {
            let p = &v.preview.parts[i];
            debug!("vats realtime: lit {} {actor:08X} {} {}", p.spot.name, p.spot.part, chance_text(p.spot.chance));
        }
    }
    let need_roll = lit_now.is_some() && (stale || v.rt.as_ref().is_some_and(|rt| rt.next.is_none()));
    let fresh = need_roll.then(|| {
        let u = v.two().0;
        let draws: [(f32, f32); MISS_DRAWS] = std::array::from_fn(|_| v.two());
        (u, draws)
    });
    let Some(rt) = v.rt.as_mut() else { return };
    rt.lit = lit_now;
    if stale {
        rt.next = None;
    }
    if let Some((u, draws)) = fresh {
        rt.next = Some(Roll { u, draws });
    }
    rt.shown = None;
    rt.blow = None;
    let (Some((actor, i)), Some(roll)) = (lit, rt.next.clone()) else { return };
    let (point, chance, name, part) = {
        let s = &v.preview.parts[i].spot;
        (s.point, s.chance, s.name.clone(), s.part.clone())
    };
    // The roll on the chance shown now (§17.4); the test aid forces it.
    let hit = forced_roll().unwrap_or_else(|| rolled_hit(chance, roll.u));
    let shown = Out { name, part, chance, rolled: roll.u * 100.0, hit, rounds: 1 };
    if melee {
        // Within the swing's reach across the ground, as Mark and Fire's blow (§16.2).
        let close = v.weapon.as_ref().map_or(0.0, |w| w.melee_reach) + CLOSE_SLACK;
        let flat = ((point[0] - eye[0]).powi(2) + (point[1] - eye[1]).powi(2)).sqrt();
        if let Some(rt) = v.rt.as_mut().filter(|_| flat <= close) {
            rt.blow = Some((actor, point, close, hit));
            rt.shown = Some(shown);
        }
        return;
    }
    if !control.trigger {
        return;
    }
    let aim = if hit {
        point
    } else {
        // Wide of the part, on a line that meets the target nowhere [design: the fork
        // owner 2026-12-11, "show the bullet actually going wide"].
        let filter = shot_filter(phys);
        wide_point(eye, point, &roll.draws, |p| {
            let d = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3);
            let met = phys.ray(eye, [d[0] / len, d[1] / len, d[2] / len], REACH, filter.clone());
            met.is_some_and(|h| matches!(h.owner, Owner::Actor { form_id, .. } if form_id == actor))
        })
    };
    v.rt_aim = Some(aim);
    if let Some(rt) = v.rt.as_mut() {
        rt.shown = Some(shown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranking_uses_the_played_world_and_skips_a_barred_winner() {
        use crate::sim::test_world;
        use fnv_phys::HitVolume;
        let mut base = test_world::item_base(0x570);
        base.sig = *b"NPC_";
        base.data = fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None });
        let mut sim = test_world::sim(vec![base], Vec::new());
        let [near, foe] = [50.0, -120.0].map(|y| sim.world.place(FormId(0x570), None, [500.0, y, 0.0], [0.0; 3], 1).unwrap());
        let mut script = ScriptState::over_no_plugins();
        script.rt.as_mut().unwrap().game.player.crime_enemies.insert(foe);
        let mut phys = PhysState::default();
        for (id, y) in [(near, 50.0), (foe, -120.0)] {
            phys.world.set_actor_volume(id.0, HitVolume { feet: [500.0, y, 0.0], radius: 10.0, height: 160.0, dead: false });
        }
        phys.world.update_queries();
        let player = Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 80.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
        let combat = Combat::from_forms(fnv_combat::CombatForms::default());
        let gun = InHand { id: FormId(1), reach: REACH, style: AttackStyle::Single, melee_reach: 0.0, sight_fov: 0.0, skill: 50.0, hit: HitTuning::default(), special: None };
        let mut v = VatsMode { rt: Some(Rt::default()), style: VatsStyle::RealTime, weapon: Some(gun), ..Default::default() };
        let mut pick = |v: &mut VatsMode, script: &mut ScriptState| {
            preview(v, &combat, &ActorParts::default(), None, None, Some(script), &mut sim, &mut phys, &player, &PlayerControl::default(), None);
            v.preview.target.and_then(ClassicTarget::actor).map(FormId)
        };
        assert_eq!(pick(&mut v, &mut script), Some(foe), "enabled in the simulation, outside combat");
        assert_eq!(v.previewed().count(), 1);
        // Same frame clock, so the cached parts would otherwise be reused.
        v.rt.as_mut().unwrap().lit = Some((foe.0, None));
        script.rt.as_mut().unwrap().game.other.jip14.vats_off.insert(foe);
        assert_eq!(pick(&mut v, &mut script), Some(near), "the held actor is no longer legal");
        script.rt.as_mut().unwrap().game.other.jip14.vats_off.clear();
        v.rt.as_mut().unwrap().lit = None;
        let g = &mut script.rt.as_mut().unwrap().game;
        g.coop_guest = true;
        g.coop_verdicts.insert(foe);
        assert_eq!(pick(&mut v, &mut script), Some(near), "a host neutral verdict overrides local crime");
        script.rt.as_mut().unwrap().game.coop_hostile.insert(foe);
        assert_eq!(pick(&mut v, &mut script), Some(foe), "the host now reports hostility");
        script.rt.as_mut().unwrap().game.extra.entry(foe).or_default().teammate = true;
        assert_eq!(pick(&mut v, &mut script), Some(near), "no companion off the ray");
    }

    #[test]
    fn sighted_acquisition_checks_the_view_before_body_allowance_and_hold() {
        use bevy::camera::CameraProjection;
        use fnv_phys::HitVolume;
        let eye = [0.0, 0.0, 80.0];
        let dir = [1.0, 0.0, 0.0];
        let mut sim = crate::sim::test_world::sim(Vec::new(), Vec::new());
        let mut phys = PhysState::default();
        let id = 0x574;
        phys.world.set_actor_volume(id, HitVolume { feet: [3000.0, 0.0, 495.0], radius: 8.0, height: 160.0, dead: false });
        phys.world.update_queries();
        assert_eq!(label_point(&phys, id), Some([3000.0, 0.0, 655.0]));
        let filter = shot_filter(&phys);
        let mut v = VatsMode { rt: Some(Rt { lit: Some((id, None)), ..Default::default() }), ..Default::default() };
        let mut pick = |v: &VatsMode| {
            let fallback = if v.rt.as_ref().unwrap().view.is_some() { 0.0 } else { 20.0 };
            target(v, &mut phys, None, &mut sim, eye, eye, dir, REACH, &filter, fallback)
        };
        assert_eq!(pick(&v), Some((id, None)), "inside the nominal ten-degree half angle");
        let view = |degrees, aspect| EntryFrustum {
            clip_from_view: PerspectiveProjection { fov: crate::free_cam::vertical_fov(degrees), aspect_ratio: aspect, ..Default::default() }.get_clip_from_view(),
            transform: GlobalTransform::from(Transform::from_translation(space::to_bevy(eye)).looking_to(space::to_bevy(dir), Vec3::Y)),
            aspect,
        };
        v.rt.as_mut().unwrap().view = Some(view(20.0, 16.0 / 9.0));
        assert_eq!(pick(&v), None, "the entire capsule is above the top edge");
        v.rt.as_mut().unwrap().view = Some(view(40.0, 16.0 / 9.0));
        assert_eq!(pick(&v), Some((id, None)), "zooming out brings it back");
        let rt = v.rt.as_mut().unwrap();
        rt.view = Some(view(20.0, 1.0));
        let corner = [3000.0, 350.0, 430.0];
        assert!(rt.in_view(corner));
        rt.lens = true;
        assert!(!rt.in_view(corner), "the square image is clipped to the lens disc");
        assert!(rt.in_view([3000.0, 350.0, 80.0]));
    }

    #[test]
    fn an_unlit_preview_gets_no_hold_and_a_covered_winner_gives_way() {
        use fnv_phys::HitVolume;
        let eye = [0.0, 0.0, 80.0];
        let from = [0.0, 40.0, 80.0];
        let dir = [1.0, 0.0, 0.0];
        let mut sim = crate::sim::test_world::sim(Vec::new(), Vec::new());
        let mut phys = PhysState::default();
        let body = |y| HitVolume { feet: [500.0, y, 0.0], radius: 8.0, height: 160.0, dead: false };
        phys.world.set_actor_volume(7, body(340.0));
        let filter = shot_filter(&phys);
        let preview = Preview { target: Some(ClassicTarget::Actor(7)), ..Default::default() };
        let mut v = VatsMode { rt: Some(Rt::default()), preview, ..Default::default() };
        let mut pick = |v: &VatsMode, phys: &mut PhysState| {
            phys.world.update_queries();
            target(v, phys, None, &mut sim, eye, from, dir, REACH, &filter, 0.0)
        };
        assert_eq!(pick(&v, &mut phys), None, "29 degrees after the body allowance");
        v.rt.as_mut().unwrap().lit = Some((7, None));
        assert_eq!(pick(&v, &mut phys), Some((7, None)));
        // At x=100 the eye's ray to actor 7 crosses y=12, the shoulder's crosses y=44.
        phys.world.set_actor_volume(7, body(60.0));
        assert!(phys.world.add_static_box(0x900, [100.0, 12.0, 80.0], [5.0, 6.0, 30.0]));
        assert_eq!(pick(&v, &mut phys), None, "no aim through cover");
        phys.world.set_actor_volume(8, body(180.0));
        assert_eq!(pick(&v, &mut phys), Some((8, None)), "the other actor is open");
        phys.world.set_actor_volume(fnv_game::coop::PUPPET_BASE, body(40.0));
        assert_eq!(pick(&v, &mut phys), None, "a direct player hit cannot redirect to another actor");
    }

    #[test]
    fn a_direct_hit_uses_the_exposed_contact_only_when_the_eye_can_reach_it() {
        use bevy::camera::CameraProjection;
        let mut sim = crate::sim::test_world::sim(Vec::new(), Vec::new());
        let mut phys = PhysState::default();
        phys.world.set_actor_volume(7, fnv_phys::HitVolume { feet: [18.0, 300.0, 0.0], radius: 25.0, height: 160.0, dead: false });
        let mut player = Player { heading: 0.0, pitch: 0.0, eye_height: 80.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
        let eye = player.eye();
        let control = PlayerControl { crosshair: Some(Crosshair::placed(eye, 0.0, 0.0, eye)), ..Default::default() };
        let combat = Combat::from_forms(fnv_combat::CombatForms::default());
        let gun = InHand { id: FormId(1), reach: REACH, style: AttackStyle::Single, melee_reach: 0.0, sight_fov: 0.0, skill: 50.0, hit: HitTuning::default(), special: None };
        let mut v = VatsMode { rt: Some(Rt::default()), style: VatsStyle::RealTime, weapon: Some(gun), ..Default::default() };
        let mut pick = |v: &mut VatsMode, phys: &mut PhysState, player: &Player| {
            phys.world.update_queries();
            preview(v, &combat, &ActorParts::default(), None, None, None, &mut sim, phys, player, &control, None);
            assert_eq!(v.preview.target, Some(ClassicTarget::Actor(7)));
            lit_part(eye, [0.0, 1.0, 0.0], &v.preview.parts).map(|i| v.preview.parts[i].spot.point)
        };
        assert_eq!(pick(&mut v, &mut phys, &player), Some([18.0, 300.0, 80.0]));
        // A narrow lens contains the contact on the ray, but not the centre.
        let rt = v.rt.as_mut().unwrap();
        rt.lens = true;
        rt.view = Some(EntryFrustum {
            clip_from_view: PerspectiveProjection { fov: 0.06, aspect_ratio: 1.0, ..default() }.get_clip_from_view(),
            transform: GlobalTransform::from_translation(space::to_bevy(eye)),
            aspect: 1.0,
        });
        let contact = pick(&mut v, &mut phys, &player).unwrap();
        assert!(contact[0].abs() < 0.01 && (275.0..300.0).contains(&contact[1]));
        // The same preview, now with a post between the eye and the centre.
        v.rt = Some(Rt::default());
        assert!(phys.world.add_static_box(0x900, [9.0, 150.0, 80.0], [3.0, 5.0, 30.0]));
        assert_eq!(pick(&mut v, &mut phys, &player), Some(contact));
        // The shoulder camera still sees the edge. Both firing lines are blocked.
        player.feet[0] = -40.0;
        assert!(phys.world.add_static_box(0x901, [-16.0, 150.0, 80.0], [8.0, 5.0, 30.0]));
        assert_eq!(pick(&mut v, &mut phys, &player), None);
    }

    #[test]
    fn an_enemy_wide_of_the_crosshair_is_lit_and_stays_lit() {
        let near = |actor, angle, enemy, held| Near { actor, angle, far: 400.0, enemy, held };
        let first = |list: &[Near], widest| ranked(list.to_vec(), widest).first().map(|n| n.actor);
        assert_eq!(first(&[near(1, 20.0, true, false)], f32::MAX), Some(1), "wide of the old 10 degrees");
        assert_eq!(first(&[near(1, 30.0, true, false)], f32::MAX), None);
        assert_eq!(first(&[near(1, 30.0, true, true)], f32::MAX), Some(1), "lit already: kept further out");
        assert_eq!(first(&[near(1, 5.0, false, false), near(2, 14.0, true, false)], f32::MAX), Some(2), "an enemy before a bystander");
        assert_eq!(first(&[near(1, 5.0, false, false), near(2, 20.0, true, false)], f32::MAX), Some(1), "the enemy advantage is twelve degrees");
        assert_eq!(first(&[near(1, 12.0, true, true), near(2, 8.0, true, false)], f32::MAX), Some(1), "no flicker between two");
        assert_eq!(first(&[near(1, 20.0, true, true), near(2, 2.0, true, false)], f32::MAX), Some(2), "aiming at another takes it");
        assert_eq!(first(&[near(1, 20.0, true, true)], 10.0), None, "out of the scope's view");
        let far = Near { far: 4000.0, ..near(1, 6.0, true, false) };
        assert_eq!(first(&[far, near(2, 10.0, true, false)], f32::MAX), Some(2), "the near one of two");
    }

    #[test]
    fn someone_at_arms_length_is_measured_to_the_head_too() {
        // 18 degrees to the side: the middle alone, below the eye, is further off.
        let (sin, cos) = 18f32.to_radians().sin_cos();
        let (middle, head) = ([80.0 * cos, 80.0 * sin, -45.0], [80.0 * cos, 80.0 * sin, -4.0]);
        let angle = |points: &[[f32; 3]]| body_angle([0.0; 3], [1.0, 0.0, 0.0], points.iter().copied()).unwrap();
        assert!(angle(&[middle, head]) < angle(&[middle]) && angle(&[middle, head]) < CONE);
        let mut phys = PhysState::default();
        let volume = fnv_phys::HitVolume { feet: [middle[0], middle[1], -90.0], radius: 10.0, height: 90.0, dead: false };
        let capsule = |part, p, radius| fnv_phys::PartCapsule { part, a: p, b: p, radius };
        phys.world.set_actor_parts(7, volume, &[capsule(1, middle, 10.0), capsule(2, head, 5.0)]);
        assert_eq!(phys.world.actor_highest_part_center(7), Some(head));
        assert_eq!(label_point(&phys, 7), Some([head[0], head[1], head[2] + OVER_HEAD]));
    }

    /// Exercise Use through the live input, V.A.T.S. and combat systems. Each
    /// update is 50 ms, the pistol's interval is 500 ms and its Hit key is late.
    fn shooting_app(automatic: bool, target: bool) -> (App, Entity) {
        use crate::{bindings::InputDevice, combat::{CasingFx, CombatStats, PlayerLimbs, ShotFired}, pad::device::tests::playing_app, sfx::ScaledSound, sim::test_world};
        use bevy::ecs::system::RunSystemOnce;
        use fnv_sim::forms::{BaseData, ItemKind};

        const GUN: FormId = FormId(0x650);
        const AMMO: FormId = FormId(0x651);
        const PROJ: FormId = FormId(0x652);
        let mut weapon = test_world::item_base(GUN.0);
        weapon.sig = *b"WEAP";
        if let BaseData::Item(item) = &mut weapon.data {
            item.kind = ItemKind::Weapon;
            item.health = Some(100);
        }
        let mut ammo = test_world::item_base(AMMO.0);
        ammo.sig = *b"AMMO";
        if let BaseData::Item(item) = &mut ammo.data {
            item.kind = ItemKind::Ammo;
        }
        let mut sim = test_world::sim(vec![weapon, ammo], Vec::new());
        sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
        sim.world.add_item(FormId::PLAYER_REF, AMMO, 12).unwrap();
        sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(GUN, fnv_combat::data::WeaponStats {
            health: 100, clip_size: 12, ammo_use: 1, ammo: Some(AMMO), projectile: Some(PROJ), projectile_count: 1,
            anim_type: Some("Pistol - Ballistic (1 Hand)".into()), attack_mult: 1.0, anim_mult: 1.0,
            automatic, fire_rate: 8.0, attack_shots_per_sec: 2.0, action_points: Some(12.0),
            ..Default::default()
        });
        forms.ammo.insert(AMMO, Default::default());
        forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { kind: Some("Missile".into()), speed: 2000.0, range: 4000.0, ..Default::default() });
        let mut phys = PhysState::default();
        if target {
            phys.world.set_actor_volume(0x501, fnv_phys::HitVolume { feet: [0.0, 300.0, 0.0], radius: 25.0, height: 180.0, dead: false });
            phys.world.update_queries();
        }
        let (mut app, pad) = playing_app(InputDevice::KeyboardMouse);
        let mut anim = WeaponAnim { ready: true, ..Default::default() };
        anim.timing.hit_time = Some(0.3);
        app.insert_resource(VatsStyle::RealTime)
            .init_resource::<VatsSlowdown>().init_resource::<VatsMode>()
            .insert_resource(Combat::from_forms(forms)).insert_resource(sim).insert_resource(phys)
            .insert_resource(anim).init_resource::<ActorParts>().init_resource::<PlayerLimbs>().init_resource::<CombatStats>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>().init_resource::<MoveIntent>().init_resource::<HudMessage>()
            .add_message::<ShotFired>().add_message::<CasingFx>().add_message::<ScaledSound>()
            .add_message::<PlaySound>().add_message::<LoopSound>().add_message::<ActorFire>()
            .add_systems(Update, (read_keys, update, frame, crate::combat::fire).chain().after(crate::control::read_controls));
        app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();
        app.update();
        (app, pad)
    }

    fn press(app: &mut App, pad: Entity, key: Control, down: bool) {
        crate::pad::device::tests::control_button(app, pad, crate::bindings::InputDevice::KeyboardMouse, key, down);
    }

    fn shots(app: &App) -> u32 {
        let v = app.world().resource::<VatsMode>();
        assert!(v.real_time_active() && !v.holds_input() && !v.playing_back() && v.queue.is_empty());
        app.world().resource::<crate::combat::CombatStats>().shots
    }

    #[test]
    fn the_label_projects_the_swayed_image_onto_the_mounted_disc() {
        use bevy::camera::{CameraProjection, RenderTargetInfo};
        let mut camera = Camera::default();
        camera.computed.clip_from_view = PerspectiveProjection { aspect_ratio: 2.0, ..default() }.get_clip_from_view();
        camera.computed.target_info = Some(RenderTargetInfo { physical_size: UVec2::new(1600, 800), scale_factor: 1.0 });
        let eye = GlobalTransform::IDENTITY;
        let sway = Transform::from_rotation(Quat::from_rotation_y(0.1));
        let zoom = Projection::Perspective(PerspectiveProjection { fov: 2.0 * 0.1_f32.atan(), aspect_ratio: 1.0, ..default() });
        let mount = Transform::from_xyz(1.0, -0.5, -10.0).with_rotation(Quat::from_rotation_z(0.2));
        // Half a radius right and a quarter up in the zoomed view.
        let head = sway.transform_point(Vec3::new(5.0, 2.5, -100.0));
        let expected = camera.world_to_viewport(&eye, mount.transform_point(Vec3::new(1.0, 0.5, 0.0))).unwrap();
        let rim = camera.world_to_viewport(&eye, mount.transform_point(Vec3::Y * 2.0)).unwrap();
        let ordinary = camera.world_to_viewport(&eye, head).unwrap();
        let mut world = World::new();
        let player = world.spawn((PlayerCamera, camera, Transform::IDENTITY, eye)).id();
        // No propagation yet. The previous global transforms don't include this turn.
        world.spawn((crate::aim_zoom::LensCamera, zoom, sway, ChildOf(player)));
        world.spawn((crate::aim_zoom::LensDisc { radius: 2.0 }, mount, ChildOf(player)));
        let mut state = bevy::ecs::system::SystemState::<PreviewCameras>::new(&mut world);
        let cameras = state.get(&world).unwrap();
        assert!(cameras.position(true, space::to_game(head)).unwrap().distance(expected) < 0.01);
        let above = sway.transform_point(Vec3::new(0.0, 20.0, -100.0));
        assert!(cameras.position(true, space::to_game(above)).unwrap().distance(rim) < 0.01);
        assert!(cameras.position(false, space::to_game(head)).unwrap().distance(ordinary) < 0.01);
    }

    #[test]
    fn the_entry_shot_uses_the_lens_ray() {
        use bevy::camera::{CameraProjection, RenderTargetInfo};
        use crate::aim_zoom::{LensCamera, Scope};

        let (mut app, pad) = shooting_app(false, false);
        // The player looks north. Only the lens points east at this actor.
        {
            let mut phys = app.world_mut().resource_mut::<PhysState>();
            phys.world.set_actor_volume(0x501, fnv_phys::HitVolume { feet: [300.0, 0.0, 0.0], radius: 25.0, height: 180.0, dead: false });
            phys.world.update_queries();
        }
        let mut camera = Camera::default();
        camera.computed.clip_from_view = PerspectiveProjection::default().get_clip_from_view();
        camera.computed.target_info = Some(RenderTargetInfo { physical_size: UVec2::splat(512), scale_factor: 1.0 });
        let eye = app.world().resource::<Player>().eye();
        let lens = Transform::from_translation(space::to_bevy(eye)).looking_to(space::to_bevy([1.0, 0.0, 0.0]), Vec3::Y);
        app.world_mut().spawn((LensCamera, camera, lens, GlobalTransform::from(lens)));
        app.insert_resource(Scope { on: true, lens_3d: true, ..Default::default() });
        for key in [Control::Block, Control::Vats, Control::Use] {
            press(&mut app, pad, key, true);
        }
        app.update();
        assert_eq!(shots(&app), 1);
        let rt = app.world().resource::<VatsMode>().rt.as_ref().unwrap();
        assert_eq!(rt.lit, Some((0x501, None)));
        assert_eq!(rt.out.len(), 1);
    }

    #[test]
    fn three_fast_presses_in_one_cycle_fire_once() {
        let (mut app, pad) = shooting_app(false, true);
        press(&mut app, pad, Control::Vats, true);
        for _ in 0..3 {
            press(&mut app, pad, Control::Use, true);
            app.update();
            assert_eq!(shots(&app), 1, "the first shot leaves even on the entry frame");
            press(&mut app, pad, Control::Use, false);
            app.update();
        }
        for _ in 0..30 {
            app.update();
        }
        assert_eq!(shots(&app), 1, "nothing plays back after release");
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.stats.shots, 1, "the entry shot used the lit part");
        assert_eq!(v.stats.ap_spent, 12.0);
        press(&mut app, pad, Control::Use, true);
        app.update();
        assert_eq!(shots(&app), 2, "a fresh pull after recovery works");
    }

    #[test]
    fn letting_go_stops_the_automatic_stream() {
        let (mut app, pad) = shooting_app(true, true);
        press(&mut app, pad, Control::Vats, true);
        press(&mut app, pad, Control::Use, true);
        for _ in 0..6 {
            app.update();
        }
        assert_eq!(shots(&app), 3, "at 0, 125 and 250 ms");
        press(&mut app, pad, Control::Use, false);
        for _ in 0..12 {
            app.update();
        }
        assert_eq!(shots(&app), 3);
        assert_eq!(app.world().resource::<VatsMode>().stats.shots, 3);
    }

    #[test]
    fn a_jam_interrupts_an_unassisted_burst_at_the_first_round() {
        for jam in [false, true] {
            let (mut app, pad) = shooting_app(true, false);
            // The automatic can fire at 0, 125 and 250 ms in this one update.
            app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(250)));
            if jam {
                let mut combat = app.world_mut().resource_mut::<Combat>();
                combat.tuning.jam_condition = 2.0;
                combat.tuning.jam_curve = 1.0;
                combat.tuning.jam_chance_max = 3.0;
            }
            press(&mut app, pad, Control::Vats, true);
            press(&mut app, pad, Control::Use, true);
            app.update();
            let fired = if jam { 1 } else { 3 };
            assert_eq!(shots(&app), fired);
            assert_eq!(app.world().resource::<crate::combat::CombatStats>().jams, u32::from(jam));
            let combat = app.world().resource::<Combat>();
            assert_eq!(combat.player_magazine(app.world().resource::<SimState>()), Some((12 - fired, 0, 1)));
            assert!(app.world().resource::<VatsMode>().rt.as_ref().unwrap().out.is_empty());
        }
    }

    #[test]
    fn a_press_without_a_lit_target_still_fires() {
        let (mut app, pad) = shooting_app(false, false);
        press(&mut app, pad, Control::Vats, true);
        app.update();
        press(&mut app, pad, Control::Use, true);
        app.update();
        assert_eq!(shots(&app), 1);
        assert_eq!(app.world().resource::<crate::combat::CombatStats>().projectiles, 1);
        let v = app.world().resource::<VatsMode>();
        assert!(v.highlighted().is_none() && v.rt.as_ref().unwrap().out.is_empty());
    }

    #[test]
    fn a_miss_still_launches_a_round_and_spends_its_ap() {
        let (mut app, pad) = shooting_app(false, true);
        press(&mut app, pad, Control::Vats, true);
        app.update();
        // Above the hit chance cap. Keep the lit part and the miss draws.
        app.world_mut().resource_mut::<VatsMode>().rt.as_mut().unwrap().next.as_mut().unwrap().u = 0.999;
        press(&mut app, pad, Control::Use, true);
        app.update();
        assert_eq!(shots(&app), 1);
        assert_eq!(app.world().resource::<crate::combat::CombatStats>().projectiles, 1);
        press(&mut app, pad, Control::Use, false);
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.stats.misses, 1);
        assert_eq!(v.stats.ap_spent, 12.0);
    }

    #[test]
    fn drawing_drops_a_tap_but_the_ready_frame_can_fire() {
        for fresh in [false, true] {
            let (mut app, pad) = shooting_app(false, false);
            app.world_mut().resource_mut::<PlayerControl>().weapon_out = false;
            app.world_mut().resource_mut::<WeaponAnim>().ready = false;
            press(&mut app, pad, Control::Vats, true);
            app.update();
            assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Drawing);
            press(&mut app, pad, Control::Use, true);
            app.update();
            press(&mut app, pad, Control::Use, false);
            app.update();
            assert_eq!(app.world().resource::<crate::combat::CombatStats>().shots, 0);
            app.world_mut().resource_mut::<WeaponAnim>().ready = true;
            if fresh {
                press(&mut app, pad, Control::Use, true);
            }
            app.update();
            assert_eq!(shots(&app), u32::from(fresh));
        }
    }

    #[test]
    fn holding_a_pistol_pull_from_the_draw_does_not_fire_on_entry() {
        let (mut app, pad) = shooting_app(false, false);
        app.world_mut().resource_mut::<PlayerControl>().weapon_out = false;
        app.world_mut().resource_mut::<WeaponAnim>().ready = false;
        press(&mut app, pad, Control::Vats, true);
        app.update();
        press(&mut app, pad, Control::Use, true);
        app.update();
        app.world_mut().resource_mut::<WeaponAnim>().ready = true;
        app.update();
        assert_eq!(shots(&app), 0);
        press(&mut app, pad, Control::Use, false);
        app.update();
        press(&mut app, pad, Control::Use, true);
        app.update();
        assert_eq!(shots(&app), 1);
    }

    #[test]
    fn switching_to_real_time_discards_a_marked_volley_before_its_first_shot() {
        let (mut app, pad) = shooting_app(false, true);
        app.insert_resource(VatsStyle::DeadEye);
        press(&mut app, pad, Control::Vats, true);
        app.update();
        press(&mut app, pad, Control::Vats, false);
        press(&mut app, pad, Control::Use, true);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().queue.len(), 1);
        press(&mut app, pad, Control::Use, false);
        press(&mut app, pad, Control::Activate, true);
        app.update();
        assert!(app.world().resource::<VatsMode>().playing_back());
        app.insert_resource(VatsStyle::RealTime);
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert!(!v.active() && v.queue.is_empty() && v.run.is_none());
        assert_eq!(app.world().resource::<crate::combat::CombatStats>().shots, 0);
    }

    #[test]
    fn a_live_lock_change_ends_real_time() {
        use crate::lobby_settings::LobbySettings;
        let in_use = |l: &LobbySettings| crate::vats_classic::in_use(VatsStyle::Classic, Some(l));
        let mut l = LobbySettings::default();
        l.set_session(true);
        assert!(l.set_own("vats-style-lock", "Real Time"));
        assert_eq!(in_use(&l), VatsStyle::RealTime, "locked on: it stays");
        assert!(l.set_own("vats-style-lock", "Off"));
        assert_ne!(in_use(&l), VatsStyle::RealTime, "the lock let go: the frame's exit check sees another style");
        assert!(l.set_own("vats-style-lock", "Mark and Fire"));
        assert_ne!(in_use(&l), VatsStyle::RealTime);
    }

    #[test]
    fn leaving_keeps_the_replacement_weapon_and_any_weapon_that_attacked() {
        let mut rt = Rt { drew_weapon: true, ..Default::default() };
        assert!(rt.restore_holster(true));
        assert!(!rt.restore_holster(false), "the weapon was switched or put away");
        // An ordinary round outside the lit preview costs no AP and still counts as firing.
        rt.fired(1);
        assert!(rt.out.is_empty());
        assert!(!rt.restore_holster(true));
        assert!(!Rt::default().restore_holster(true), "the weapon was already out at entry");
    }

    #[test]
    fn an_ordinary_swing_past_a_lit_part_takes_no_ap() {
        let out = Out { name: "Target".into(), part: "Arm".into(), chance: 50.0, rolled: 10.0, hit: true, rounds: 1 };
        let mut rt = Rt { drew_weapon: true, shown: Some(out), ..Default::default() };
        rt.blow_out(false);
        assert!(rt.out.is_empty(), "something stood between: no AP");
        assert!(!rt.restore_holster(true), "it still counts as an attack");
        rt.blow_out(true);
        assert_eq!(rt.out.len(), 1);
    }

    #[test]
    fn player_bodies_are_excluded_before_the_social_snapshot_exists() {
        let host_actor = FormId(0x1234);
        let mut script = ScriptState::over_no_plugins();
        script.rt.as_mut().unwrap().game.coop_actors.insert(host_actor, String::new());
        let stand_in = Some(ClassicTarget::Actor(host_actor.0));
        let puppet = Some(ClassicTarget::Actor(fnv_game::coop::PUPPET_BASE));
        let npc = Some(ClassicTarget::Actor(0x2345));

        assert_eq!(preview_actor(true, stand_in, Some(&script)), None);
        assert_eq!(preview_actor(true, puppet, None), None);
        assert_eq!(preview_actor(true, npc, Some(&script)), npc);
        assert_eq!(preview_actor(false, stand_in, Some(&script)), stand_in);
    }

    #[test]
    fn the_part_nearest_the_crosshair_is_lit_when_none_is_under_it() {
        let (eye, dir) = ([0.0; 3], [1.0, 0.0, 0.0]);
        let mut parts = [30.0, 5.0, -20.0].map(|y| PreviewPart {
            shown: true, spot: Spot { point: [100.0, y, 0.0], ..Default::default() }, ..Default::default()
        });
        assert_eq!(lit_part(eye, dir, &parts), Some(1));
        parts[2].under = true;
        assert_eq!(lit_part(eye, dir, &parts), Some(2), "the ray beats a nearer centre");
        parts[2].under = false;
        parts[1].shown = false;
        assert_eq!(lit_part(eye, dir, &parts), Some(2));
        parts[2].shown = false;
        parts[0].spot.point[0] = -100.0;
        assert_eq!(lit_part(eye, dir, &parts), None, "only hidden points ahead");
        parts[2].under = true;
        assert_eq!(lit_part(eye, dir, &parts), None, "the camera hit alone cannot make a hidden point valid");
        assert_eq!(nearest(eye, dir, &[]), None);
    }

    #[test]
    fn the_shown_percentage_is_the_marks_chance_and_falls_with_range() {
        let gun = InHand { id: FormId(1), reach: REACH, style: AttackStyle::Single, melee_reach: 75.0, sight_fov: 0.0, skill: 50.0, hit: HitTuning::default(), special: None };
        let head = Spot { point: [500.0, 0.0, 0.0], base: 30.0, size: SIZE_TORSO, ..Default::default() };
        let near = chance_of(&head, &gun, [0.0; 3], Some(2.0));
        let far = chance_of(&Spot { point: [3000.0, 0.0, 0.0], ..head.clone() }, &gun, [0.0; 3], Some(2.0));
        assert!(near > far && far >= 0.0 && near <= 100.0, "{near} {far}");
        let mut text = String::new();
        preview_text(&mut text, "Head", near, true);
        assert_eq!(text, format!("[Head {near:.0}%]"));
    }

    #[test]
    fn a_round_takes_the_attacks_ap_shared_over_its_rounds() {
        // The owner's example: a 3-shot burst costing 9 AP is 3 AP a shot.
        let burst = AttackStyle::Burst { shots: 3, interval: 0.1 };
        assert_eq!(round_cost(9.0, rounds_of(burst, 1)), 3.0);
        // A single shot, a shotgun's pellets included, takes the whole attack's.
        assert_eq!(round_cost(20.0, rounds_of(AttackStyle::Single, 1)), 20.0);
        // A swing takes its own; an automatic blade's blows share it.
        assert_eq!(round_cost(15.0, rounds_of(AttackStyle::Melee, 1)), 15.0);
        assert_eq!(round_cost(30.0, rounds_of(AttackStyle::Melee, 5)), 6.0);
        // No rounds count as one.
        assert_eq!(round_cost(12.0, 0), 12.0);
        // Ten rounds of a 4-round SMG burst of 25 AP take 62.5.
        let smg = AttackStyle::Burst { shots: 4, interval: 1.0 / 9.0 };
        assert!((spent(100.0, round_cost(25.0, rounds_of(smg, 1)), 10) - 62.5).abs() < 1e-4);
    }

    #[test]
    fn the_ap_drain_slowly_and_never_below_none() {
        assert!((drained(70.0, 1.0) - DRAIN).abs() < 1e-6);
        assert!((drained(70.0, 0.5) - DRAIN * 0.5).abs() < 1e-6);
        // A 70 AP bar lasts 35 s with no shots.
        let (mut ap, mut t) = (70.0_f32, 0.0_f32);
        while ap > 0.0 && t < 100.0 {
            ap -= drained(ap, 0.1);
            t += 0.1;
        }
        assert!((t - 35.0).abs() < 0.2, "{t}");
        assert_eq!(drained(0.5, 1.0), 0.5, "no more than is left");
        assert_eq!(drained(10.0, -1.0), 0.0);
        // Rounds take no more than is left either.
        assert_eq!(spent(5.0, 3.0, 2), 5.0);
        assert_eq!(spent(-1.0, 3.0, 2), 0.0);
    }

    #[test]
    fn the_style_ends_when_the_ap_fall_below_one_round() {
        assert!(stays(3.0, 3.0));
        assert!(stays(9.0, 3.0));
        assert!(!stays(2.9, 3.0));
        assert!(!stays(0.0, 0.5));
        // Unlimited AP (god mode) never end it.
        assert!(stays(f32::INFINITY, 25.0));
    }

    #[test]
    fn a_miss_goes_wide_of_every_part_of_the_target() {
        let (eye, point) = ([0.0; 3], [1000.0, 0.0, 0.0]);
        let draws = [(0.0, 0.5), (0.5, 0.1), (1.0, 0.9)];
        let away = |p: [f32; 3]| ((p[1] - point[1]).powi(2) + (p[2] - point[2]).powi(2)).sqrt();
        // A small target: the first draw misses it.
        let p = wide_point(eye, point, &draws, |p| away(p) < 30.0);
        assert_eq!(p, miss_point(eye, point, 0.0, 0.5));
        // A big one, 100 units every way: the draws go wider until the line clears it.
        let p = wide_point(eye, point, &draws, |p| away(p) < 100.0);
        assert!(away(p) >= 100.0, "{}", away(p));
    }

    #[test]
    fn a_rounds_roll_is_spent_once_and_the_next_rolls_afresh() {
        let mut rt = Rt { cost: 3.0, next: Some(Roll { u: 0.2, draws: [(0.0, 0.0); MISS_DRAWS] }), ..Default::default() };
        // Nothing shown (the trigger let go): nothing is spent.
        rt.fired(2);
        assert!(rt.out.is_empty() && rt.next.is_some());
        rt.shown = Some(Out { name: "Raider".into(), part: "Head".into(), chance: 50.0, rolled: 20.0, hit: true, rounds: 1 });
        rt.fired(2);
        assert_eq!(rt.out.len(), 1);
        assert_eq!(rt.out[0].rounds, 2);
        assert!(rt.next.is_none() && rt.shown.is_none() && rt.blow.is_none());
    }

    #[test]
    fn exit_frames_stop_drain_and_loading_discards_the_old_session() {
        use crate::{bindings::InputDevice, pad::device::tests::playing_app, sim::test_world};

        for (state, ask, lock, ap, expected) in [
            (PlayState::Playing, true, "Off", 10.0, 7.0),
            (PlayState::Playing, false, "Off", 5.0, 2.0),
            // The host's lock went to another style while it ran.
            (PlayState::Playing, false, "Classic", 10.0, 7.0),
            (PlayState::Loading, false, "Off", 10.0, 10.0),
        ] {
            let mut lobby = crate::lobby_settings::LobbySettings::default();
            lobby.set_session(true);
            lobby.set_host(Some(vec![("vats-style-lock".into(), lock.into())]));
            let (mut app, _) = playing_app(InputDevice::KeyboardMouse);
            let mut sim = test_world::sim(Vec::new(), Vec::new());
            let mut script = ScriptState::over_no_plugins();
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, ap).unwrap();
            });

            app.world_mut().resource_mut::<NextState<PlayState>>().set(state);
            app.insert_resource(VatsMode {
                    rt: Some(Rt {
                        cost: 3.0,
                        drew_weapon: true,
                        attacked: true,
                        out: vec![Out { name: "Target".into(), part: "Arm".into(), chance: 50.0, rolled: 10.0, hit: true, rounds: 1 }],
                        ..Default::default()
                    }),
                    rt_ask: ask,
                    ..Default::default()
                })
                .insert_resource(VatsStyle::RealTime)
                .insert_resource(lobby)
                .insert_resource(Combat::from_forms(Default::default()))
                .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .insert_resource(sim)
                .insert_resource(script)
                .init_resource::<PhysState>()
                .init_resource::<ControlLocks>()
                .init_resource::<ActorParts>()
                .init_resource::<HudMessage>()
                .add_message::<PlaySound>()
                .add_message::<LoopSound>()
                .add_message::<ActorFire>();
            app.update();
            app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(50));
            use bevy::ecs::system::RunSystemOnce;
            app.world_mut().run_system_once(frame).unwrap();

            let v = app.world().resource::<VatsMode>();
            assert!(!v.real_time_active());
            assert!(v.highlighted().is_none() && v.rt_aim.is_none() && !v.put_away);
            let after = app.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
                player_ap(Some(&mut script), &mut world.resource_mut::<SimState>()).unwrap().0
            });
            assert!((after - expected).abs() < 1e-3, "{state:?} {ask} {lock}: AP {after}, expected {expected}");
        }
    }

    #[test]
    fn a_replacement_weapon_cannot_use_the_previous_weapons_aim() {
        let mut v = VatsMode {
            rt: Some(Rt::default()),
            rt_aim: Some([1.0, 2.0, 3.0]),
            weapon: Some(InHand {
                id: FormId(1), reach: REACH, style: AttackStyle::Single, melee_reach: 0.0,
                sight_fov: 0.0, skill: 50.0, hit: HitTuning::default(), special: None,
            }),
            ..Default::default()
        };
        assert!(!v.rt_weapon_matches(FormId(2)));
        assert_eq!(v.rt_gun_fired(FormId(2), 1), None);
        assert!(!v.rt.as_ref().unwrap().attacked);
    }

    #[test]
    fn bs_controls_stay_held_back_until_b_is_let_go() {
        assert!(held_back(true, false, false), "on: held back");
        assert!(held_back(false, true, true), "left with B: still held while B is down");
        assert!(!held_back(false, true, false), "B let go: free again");
        assert!(!held_back(false, false, true), "B outside real time is B");
    }

    /// The systems' parameters do not conflict (bevy's B0002 is a panic when the system
    /// is first built, which no other test here does) [observed: the first laptop run,
    /// `frame` wrote `ControlHold` while its `ControlInput` read it].
    #[test]
    fn the_systems_parameters_do_not_conflict() {
        use bevy::ecs::system::IntoSystem;
        let mut world = World::new();
        let mut a = IntoSystem::into_system(frame);
        a.initialize(&mut world);
        let mut b = IntoSystem::into_system(hold_b);
        b.initialize(&mut world);
    }

}
