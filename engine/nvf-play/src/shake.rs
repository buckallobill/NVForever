//! Explosions shake the camera [design]: an explosion within reach of the player
//! (`crate::rumble::explosion`, the controller's rumble for it: full inside its radius,
//! fading out over the distance a blast is felt) shakes the view for that pulse's
//! length, the shake dying away as it goes. Several at once do not add up: the view shakes
//! as hard as the strongest of them is now ([`strength`]), so an explosion placed again
//! and again at one spot holds one steady shake (Mothership Zeta's ship battle places its
//! rumble explosion on every frame for a minute, [observed: player report R-J3Q8V88R,
//! #9055]; summed, 30-40 of them held the view at the most violent shake) [hypothesis:
//! docs/spec-notes/camera.md §6, observer check 9055-overlapping-explosion-shakes]. The
//! shake turns the view a little (at most [`MOST_TURN`]), on top of wherever the camera was put
//! (`crate::control::place_camera`, a script's camera, the free camera), only while the
//! game plays (a menu holds it, as it holds the game's clock).
//!
//! The original shakes the view on explosions [hypothesis: Stewie's Tweaks
//! `bScaleExplosionShake` scales a camera shake the game has]; how strongly is not
//! measured, so the numbers are ours. The player's Scale Explosion Shake tweak multiplies
//! it (`crate::tweaks`; 0 for none) [design: docs/design/tweaks.md].
//!
//! A body part blown apart or severed sets off its own small blast (the BPTD's explodable
//! explosion, `ExplosionFx::gore`; FalloutNV.esm's DefaultBodyPartData gives every
//! explodable part 0x0001540D, radius 55 [observed: `fnvtool combat form`]), which within
//! [`crate::rumble::EXPLOSION_FELT`] shook the view on gory kills, felt as a shake on
//! critical hits [observed: the owner, 2026-11-17]. It shakes the
//! view only with the Gore Shake setting (Gameplay › Camera) on, off by default [design:
//! the owner, 2026-11-17]; real explosions shake it either way.
//!
//! Its reach is short: only a kill close to the player (melee, point-blank) shakes the
//! view, one at range never does, the setting on or off [design: the owner, 2026-12-21,
//! #9442]. It is felt in full within its own radius and fades to nothing at
//! [`GORE_REACH`], whatever radius its EXPL has ([`gore_pulse`]), measured from the
//! nearest point of the player's body, feet to eyes ([`from_body`]), as a head goes off
//! at eye height.
//!
//! Which blasts are a body part's is told by the explosion itself
//! (`fnv_combat::CombatForms::body_part_blast`), so it holds for every way one is set off:
//! a limb blown off or cut (nvforever `dismember`), in co-op each game's own copy of that,
//! a script's, and one another co-op player's game sent (`coop::replication::blasts_in`;
//! the message has no mark for it and needs none). A creature that blows up whole (a
//! turret, `crate::combat`'s `turret_death`) sets off its destruction stage's explosion,
//! a real one.
//!
//! An explosion that is a push only ([`push_only`]) neither shakes the view nor rumbles
//! the controller (`crate::rumble`) [design: #7716; whether the original shakes for such
//! explosions is not known]. It is one whose EXPL does no damage (DATA damage 0), has no
//! model (no MODL), no sound of its own (DATA sound 1 and sound 2 none, read from the
//! effect forms when they are loaded), no radiation (DATA radiation level 0) and no
//! object effect (no EITM): what is left of it is its DATA force, which pushes loose
//! objects. Mods place such explosions to nudge a corpse or clutter (a player report
//! [observed: R-TTHWKY4R] logged 19 of a mod's `aaaNudgeExplosion` and
//! `aaaNudgeExplosion2` within 1.5 s at a corpse, felt as a strong shake after the kill).
//! An explosion whose EXPL is not loaded shakes as before (by its distance alone).
//!
//! A script shakes the view too (#10355): JohnnyGuitar's SetCameraShake `multiplier
//! seconds` shakes the view and the whole HUD, JIP's SetCameraShakeNoHUDShudder the view
//! alone [documented: their pages; observed: docs/spec-notes/ext-jg7.md, "Camera shake and
//! HUD shudder in the original"]. The HUD's part is as measured: every frame it jumps to a
//! new place [`HUD_JUMP`] interface units from its rest, in a direction that keeps
//! changing ([`ScriptShake::hud_jump`]), and does not fade [observed: 20.0 units, no fall in
//! the 2 s watched, `SetCameraShake 2 3`]; when the seconds are up it is put back at its
//! rest exactly ([`shake_hud`]). The rest is ours [design, not measured; observer check
//! 10355-script-camera-shake]: the jump is the same whatever the multiplier; the view
//! shakes as an explosion's shake of strength `multiplier` would (1 a full explosion's, at
//! most 2), steady for the seconds given and without fading, unscaled by the Scale
//! Explosion Shake tweak (it is not an explosion); with an explosion's shake under way the
//! stronger of the two leads; a second call replaces the first (0 seconds or a multiplier
//! of 0 stops it); a menu holds it as it holds the explosions' shakes, and a shake under
//! way when a save is loaded runs out on its own.

use crate::combat::{Combat, ExplosionFx};
use crate::player::Player;
use crate::sfx::Sfx;
use fnv_combat::data::ExplosionStats;
use crate::{PlaySet, PlayerCamera};
use bevy::prelude::*;

/// The most the view turns at full shake, radians (about 0.8 degrees) [design].
pub const MOST_TURN: f32 = 0.014;

/// How fast the view shakes, two rates so the motion does not repeat (Hz) [design].
const RATES: [f32; 2] = [23.0, 17.0];

/// The player's Scale Explosion Shake tweak's camera multiplier (1: as it is).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ShakeScale(pub f32);

impl Default for ShakeScale {
    fn default() -> Self {
        Self(1.0)
    }
}

/// The Gore Shake setting: a body part's own blast shakes the view too (off by default).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GoreShake(pub bool);

/// Whether explosion `e` shakes the view with Gore Shake `gore` (module notes).
fn shakes_view(e: &ExplosionFx, gore: GoreShake) -> bool {
    !e.gore || gore.0
}

/// How far from the player's body a body part's own blast shakes the view at most, units
/// [design: #9442, a melee or point-blank kill]: two bodies' radii and the reach of a blow
/// (45 + 107 × the weapon's Reach, `fnv_combat::damage::melee_reach`) for a Reach of
/// about 1.4.
pub const GORE_REACH: f32 = 200.0;

/// The shake of a body part's blast of `radius`, `distance` units from the player's body:
/// the most within its radius, fading to none at [`GORE_REACH`] (module notes).
pub fn gore_pulse(distance: f32, radius: f32) -> Option<crate::rumble::Pulse> {
    if distance >= GORE_REACH {
        return None;
    }
    let t = if distance <= radius { 1.0 } else { 1.0 - (distance - radius) / (GORE_REACH - radius) };
    (t > 0.05).then_some(crate::rumble::Pulse { strong: t, weak: 0.6 * t, secs: 0.25 + 0.35 * t })
}

/// How far `point` is from the player's body: from the nearest point between the feet and
/// the eyes.
fn from_body(p: &Player, point: Vec3) -> f32 {
    let (feet, eye) = (Vec3::from(p.feet), Vec3::from(p.eye()));
    let up = eye - feet;
    let t = ((point - feet).dot(up) / up.length_squared().max(1e-3)).clamp(0.0, 1.0);
    point.distance(feet + up * t)
}

/// The shake explosion `e` of `radius` gives the view of player `p`, with Gore Shake
/// `gore` (module notes).
fn shake_of(e: &ExplosionFx, p: &Player, radius: f32, gore: GoreShake) -> Option<crate::rumble::Pulse> {
    let at = Vec3::from(e.point);
    if !shakes_view(e, gore) {
        None
    } else if e.gore {
        gore_pulse(from_body(p, at), radius)
    } else {
        crate::rumble::explosion(Vec3::from(p.feet).distance(at), radius)
    }
}

/// Whether an EXPL `x` is a push only, with its effect form `fx` when loaded (module notes).
pub fn push_only(x: &ExplosionStats, fx: Option<&fnv_combat::fx::ExplosionFx>) -> bool {
    let no_model = |m: Option<&String>| m.is_none_or(|m| m.trim().is_empty());
    x.damage <= 0.0
        && no_model(x.model.as_ref())
        && fx.is_none_or(|f| no_model(f.model.as_ref()) && f.sound_1.is_none() && f.sound_2.is_none())
        && x.radiation_level <= 0.0
        && x.enchantment.is_none()
}

/// The radius (EXPL DATA) of explosion `e` when it is felt at all (shakes the view or
/// rumbles the pad): `None` for a push only (module notes); 0 when its EXPL is not loaded.
pub fn felt_radius(e: &ExplosionFx, combat: Option<&fnv_combat::CombatForms>, fx: Option<&fnv_combat::fx::FxForms>) -> Option<f32> {
    let Some(x) = combat.and_then(|c| c.explosions.get(&e.explosion)) else { return Some(0.0) };
    if push_only(x, fx.and_then(|f| f.explosions.get(&e.explosion))) {
        return None;
    }
    Some(x.radius)
}

/// How far the HUD jumps from its rest during a script's shake, interface units (960 to
/// the view's height) [observed: 20.0 of HUDMainMenu's units, module notes].
pub const HUD_JUMP: f32 = 20.0;
/// How far the HUD's direction turns from one jump to the next, radians (the golden angle,
/// so no two jumps in a row go the same way) [design].
const JUMP_TURN: f32 = 2.399_963;
/// The most seconds a script's shake lasts [design: a bound on what a script asks].
const MOST_SCRIPT_SECS: f32 = 600.0;

/// A script's camera shake under way (SetCameraShake, SetCameraShakeNoHUDShudder; module
/// notes).
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct ScriptShake {
    /// The view's shake, as an explosion's strength (0 to 2).
    strong: f32,
    /// Seconds left.
    left: f32,
    /// Whether the HUD shakes too.
    hud: bool,
    /// The HUD's jumps so far, for their direction.
    jumps: u32,
}

impl ScriptShake {
    /// A script asks for a shake of `multiplier` for `seconds`, the HUD with it when `hud`;
    /// it replaces the one under way (module notes).
    pub fn ask(&mut self, multiplier: f64, seconds: f64, hud: bool) {
        let strong = if multiplier.is_finite() { multiplier.clamp(0.0, 2.0) as f32 } else { 0.0 };
        let secs = if seconds.is_finite() { (seconds as f32).clamp(0.0, MOST_SCRIPT_SECS) } else { 0.0 };
        *self = Self { strong, left: if strong > 0.0 { secs } else { 0.0 }, hud, jumps: self.jumps };
    }

    /// Whether a shake is under way.
    pub fn on(&self) -> bool {
        self.left > 0.0
    }

    /// `dt` seconds of play.
    pub fn age(&mut self, dt: f32) {
        self.left = (self.left - dt.max(0.0)).max(0.0);
    }

    /// The view's shake now, as an explosion's strength.
    pub fn view(&self) -> f32 {
        if self.on() { self.strong } else { 0.0 }
    }

    /// The HUD's place for this frame, interface units from its rest (x right, y down), or
    /// `None` when it rests.
    pub fn hud_jump(&mut self) -> Option<Vec2> {
        if !self.on() || !self.hud {
            return None;
        }
        self.jumps = (self.jumps + 1) % 100_000;
        let a = self.jumps as f32 * JUMP_TURN;
        Some(Vec2::new(a.cos(), a.sin()) * HUD_JUMP)
    }
}

/// The HUD's roots, the ones `tm` hides (`crate::free_cam`'s `hide_menus`), and the tile
/// HUD's ([`crate::tiles::draw::HudTiles`]).
type HudRoots = Or<(
    With<crate::hud::HudRoot>,
    With<crate::tiles::vanilla::EnemyPiece>,
    With<crate::reticle::Root>,
    With<crate::corner_messages::AreaRoot>,
    With<crate::quest_messages::AreaRoot>,
    With<crate::tiles::vanilla::LimbRoot>,
    With<crate::tiles::vanilla::WordsRoot>,
    With<crate::tiles::vanilla::MeterRoot>,
    With<crate::tiles::vanilla::BreathRoot>,
    With<crate::radiation::MeterRoot>,
    With<crate::tiles::draw::HudTiles>,
)>;

/// Moves the HUD's roots for a script's shake and puts them back at their rest once it is
/// over (module notes). `rest` keeps each moved root's own translation; a root with one of
/// its own (not zero) is left where it is. While the game does not play the HUD holds its
/// place.
fn jump_hud<'a>(shake: &mut ScriptShake, playing: bool, rest: &mut Vec<(Entity, Val2)>, roots: impl Iterator<Item = (Entity, Mut<'a, UiTransform>)>) {
    if !shake.on() || !shake.hud {
        if rest.is_empty() {
            return;
        }
        for (e, mut t) in roots {
            if let Some(&(_, was)) = rest.iter().find(|r| r.0 == e) {
                t.translation = was;
            }
        }
        rest.clear();
        info!("shake: the HUD is back at rest");
        return;
    }
    if !playing {
        return;
    }
    let Some(jump) = shake.hud_jump() else { return };
    let _hud = crate::interface::hud_units();
    let to = Val2::new(crate::interface::u(jump.x), crate::interface::u(jump.y));
    for (e, mut t) in roots {
        if !rest.iter().any(|r| r.0 == e) {
            if !matches!(t.translation, Val2 { x: Val::Px(0.0) | Val::Auto, y: Val::Px(0.0) | Val::Auto }) {
                continue;
            }
            rest.push((e, t.translation));
        }
        t.translation = to;
    }
}

#[allow(clippy::type_complexity)]
fn shake_hud(
    state: Res<State<crate::PlayState>>,
    mut shake: ResMut<ScriptShake>,
    mut rest: Local<Vec<(Entity, Val2)>>,
    mut roots: Query<(Entity, &mut UiTransform), (HudRoots, Without<crate::hud_readability::HudSize>)>,
) {
    if rest.is_empty() && !(shake.on() && shake.hud) {
        return;
    }
    jump_hud(&mut shake, *state.get() == crate::PlayState::Playing, &mut rest, roots.iter_mut());
}

/// The shakes under way: strength (0 to 1), seconds left, their whole length.
#[derive(Resource, Default)]
struct Shakes(Vec<(f32, f32, f32)>);

/// The shake's strength now (0 to 1): the strongest of the shakes under way, each faded by
/// the time it has left; overlapping shakes do not add up (module notes).
fn strength(shakes: &[(f32, f32, f32)]) -> f32 {
    shakes.iter().map(|&(s, left, len)| s * (left / len.max(1e-3)).clamp(0.0, 1.0)).fold(0.0, f32::max)
}

/// Starts a shake of `strong` for `secs`, leaving out the shakes it outlasts at no less
/// strength (they could never be the strongest again), so a shake started every frame
/// keeps one entry, not one per frame.
fn start(shakes: &mut Vec<(f32, f32, f32)>, strong: f32, secs: f32) {
    // Both fade in straight lines: one no weaker now that lasts at least as long is no
    // weaker to the old one's end.
    shakes.retain(|&old| !(strong >= strength(&[old]) && secs >= old.1));
    shakes.push((strong, secs, secs));
}

/// The view's turn (yaw, pitch) at `t` seconds for `amount` of shake.
pub fn turn(amount: f32, t: f32) -> (f32, f32) {
    let a = amount.min(2.0) * MOST_TURN;
    (a * (std::f32::consts::TAU * RATES[0] * t).sin(), a * (std::f32::consts::TAU * RATES[1] * t + 1.3).sin())
}

#[allow(clippy::too_many_arguments)]
fn shake(
    time: Res<Time>,
    state: Res<State<crate::PlayState>>,
    scale: Res<ShakeScale>,
    gore: Res<GoreShake>,
    combat: Option<Res<Combat>>,
    sfx: Option<Res<Sfx>>,
    player: Option<Res<Player>>,
    mut booms: MessageReader<ExplosionFx>,
    mut shakes: ResMut<Shakes>,
    mut cams: Query<&mut Transform, With<PlayerCamera>>,
    mut push_logged: Local<bool>,
    (mut script, mut asked): (Option<ResMut<crate::script::ScriptState>>, ResMut<ScriptShake>),
) {
    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
        use fnv_extender::traits::NvseJg7Game as _;
        for (multiplier, seconds, hud) in rt.game.take_camera_shakes() {
            asked.ask(multiplier, seconds, hud);
            info!("shake: a script shakes the view{} for {seconds:.2} s (multiplier {multiplier})", if hud { " and the HUD" } else { "" });
        }
    }
    for e in booms.read() {
        let Some(p) = player.as_deref() else { continue };
        let d = Vec3::from(p.feet).distance(Vec3::from(e.point));
        let Some(radius) = felt_radius(e, combat.as_deref().map(|c| &c.forms), sfx.as_deref().map(|s| &s.forms)) else {
            if crate::rumble::explosion(d, 0.0).is_some() && !std::mem::replace(&mut *push_logged, true) {
                info!("shake: {} {d:.0} units away is a push only (no damage, model or sound): the view stays still", e.explosion);
            }
            continue;
        };
        let pulse = shake_of(e, p, radius, *gore);
        if e.gore && crate::rumble::explosion(d, radius).is_some() {
            let how = match (gore.0, pulse) {
                (false, _) => "leaves the view still (Gore Shake off)".to_string(),
                (true, Some(_)) => "shakes the view (Gore Shake on)".to_string(),
                (true, None) => format!("leaves the view still (Gore Shake on, out of its reach of {GORE_REACH:.0})"),
            };
            info!("shake: a body part's blast {} {d:.0} units away {how}", e.explosion);
        }
        if let Some(p) = pulse {
            start(&mut shakes.0, p.strong, p.secs);
        }
    }
    if *state.get() != crate::PlayState::Playing {
        return;
    }
    let dt = time.delta_secs();
    for s in &mut shakes.0 {
        s.1 -= dt;
    }
    shakes.0.retain(|s| s.1 > 0.0);
    let ours = asked.view();
    asked.age(dt);
    let amount = (strength(&shakes.0) * scale.0.max(0.0)).max(ours);
    if amount <= 0.0 {
        return;
    }
    let Ok(mut t) = cams.single_mut() else { return };
    let (yaw, pitch) = turn(amount, time.elapsed_secs());
    t.rotation *= Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
}

pub struct ShakePlugin;

impl Plugin for ShakePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShakeScale>().init_resource::<GoreShake>().init_resource::<Shakes>().init_resource::<ScriptShake>().add_message::<ExplosionFx>().add_systems(
            Update,
            (
                shake.in_set(PlaySet::Physics).after(crate::control::place_camera).after(crate::script_camera::script_camera).after(crate::free_cam::fly).after(crate::dialogue_orbit::orbit),
                shake_hud.in_set(PlaySet::Ui),
            ),
        );
        crate::settings::add_setting(
            app,
            crate::settings::Setting {
                key: "gore-shake",
                group: crate::pause::GROUP_MENUS,
                label: "Gore shake",
                note: "On: a body part blown apart right by you (a melee or point-blank kill) shakes the view too; one at range never does. Off: only real explosions shake it.",
                switches: "",
                get: |w| w.resource::<GoreShake>().0,
                set: |w, on| w.resource_mut::<GoreShake>().0 = on,
                slider: None,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #10355: SetCameraShake's HUD jumps always the measured distance, in a direction
    /// that changes from one frame to the next, for the seconds asked; NoHUDShudder's
    /// shake leaves the HUD alone.
    #[test]
    fn a_scripts_shake_jumps_the_hud_for_its_seconds() {
        let mut s = ScriptShake::default();
        assert!(!s.on() && s.view() == 0.0 && s.hud_jump().is_none(), "nothing asked: still");
        s.ask(2.0, 3.0, true);
        assert_eq!(s.view(), 2.0);
        let jumps: Vec<Vec2> = (0..60).map(|_| s.hud_jump().unwrap()).collect();
        for w in jumps.windows(2) {
            assert!((w[0].length() - HUD_JUMP).abs() < 1e-3 && (w[1].length() - HUD_JUMP).abs() < 1e-3);
            assert!(w[0].angle_to(w[1]).abs() > 0.5, "a new direction every jump: {w:?}");
        }
        s.age(2.9);
        assert_eq!(s.view(), 2.0, "no fading");
        assert!(s.hud_jump().is_some());
        s.age(0.2);
        assert!(!s.on() && s.view() == 0.0 && s.hud_jump().is_none(), "over after 3 s");
        s.ask(1.0, 2.0, false);
        assert_eq!(s.view(), 1.0);
        assert!(s.hud_jump().is_none(), "NoHUDShudder: the view alone");
        // A second call replaces the first; 0 seconds or a multiplier of 0 stops it.
        s.ask(0.5, 1.0, true);
        assert_eq!(s.view(), 0.5);
        s.ask(2.0, 0.0, true);
        assert!(!s.on());
        s.ask(0.0, 5.0, true);
        assert!(!s.on());
        s.ask(f64::NAN, 5.0, true);
        assert!(!s.on());
        s.ask(9.0, f64::INFINITY, true);
        assert!(!s.on(), "seconds that are no number shake nothing");
        s.ask(9.0, 1.0, true);
        assert_eq!(s.view(), 2.0, "at most 2");
        assert!(turn(s.view(), 0.3).0.abs() <= 2.0 * MOST_TURN);
    }

    /// #10355: the HUD's roots move while the shake lasts and are back at their exact rest
    /// after it, a menu holding them where they are; a root with a place of its own stays.
    #[test]
    fn the_hud_is_back_at_rest_after_a_scripts_shake() {
        use bevy::ecs::system::RunSystemOnce as _;
        let mut world = World::new();
        let hud = world.spawn((crate::hud::HudRoot, Node::default())).id();
        let own = world.spawn((crate::reticle::Root, Node::default(), UiTransform::from_translation(Val2::px(3.0, 4.0)))).id();
        let other = world.spawn(Node::default()).id();
        let mut shake = ScriptShake::default();
        shake.ask(2.0, 1.0, true);
        world.insert_resource(shake);
        world.insert_resource(Rest::default());
        #[derive(Resource, Default)]
        struct Rest(Vec<(Entity, Val2)>);
        let step = |world: &mut World, playing: bool, dt: f32| {
            world
                .run_system_once(move |mut s: ResMut<ScriptShake>, mut rest: ResMut<Rest>, mut roots: Query<(Entity, &mut UiTransform), HudRoots>| {
                    jump_hud(&mut s, playing, &mut rest.0, roots.iter_mut());
                    s.age(if playing { dt } else { 0.0 });
                })
                .unwrap();
        };
        let at = |world: &World, e: Entity| world.get::<UiTransform>(e).unwrap().translation;
        let mut seen = Vec::new();
        for _ in 0..10 {
            step(&mut world, true, 0.05);
            assert_ne!(at(&world, hud), Val2::ZERO, "moved");
            seen.push(at(&world, hud));
        }
        assert!(seen.windows(2).all(|w| w[0] != w[1]), "a new place each frame");
        let held = at(&world, hud);
        step(&mut world, false, 0.05);
        assert_eq!(at(&world, hud), held, "a menu holds it");
        assert_eq!(at(&world, own), Val2::px(3.0, 4.0), "a root with a place of its own is left alone");
        assert_eq!(at(&world, other), Val2::ZERO, "not the HUD's");
        for _ in 0..30 {
            step(&mut world, true, 0.05);
        }
        assert!(!world.resource::<ScriptShake>().on());
        assert_eq!(at(&world, hud), Val2::ZERO, "back at its exact rest");
        assert!(world.resource::<Rest>().0.is_empty());
        // NoHUDShudder: the view shakes, the HUD stays.
        world.resource_mut::<ScriptShake>().ask(2.0, 1.0, false);
        step(&mut world, true, 0.05);
        assert_eq!(at(&world, hud), Val2::ZERO);
    }

    #[test]
    fn a_shake_dies_away_and_the_strongest_leads() {
        assert_eq!(strength(&[(1.0, 0.5, 0.5)]), 1.0);
        assert_eq!(strength(&[(1.0, 0.25, 0.5)]), 0.5);
        assert_eq!(strength(&[(1.0, 0.25, 0.5), (0.5, 0.5, 0.5)]), 0.5, "the strongest now, not the sum");
        assert_eq!(strength(&[(1.0, 0.4, 0.5), (0.5, 0.5, 0.5)]), 0.8);
        assert_eq!(strength(&[]), 0.0);
        let (y, p) = turn(1.0, 0.123);
        assert!(y.abs() <= MOST_TURN && p.abs() <= MOST_TURN);
        assert_eq!(turn(0.0, 0.5), (0.0, 0.0));
    }

    /// Runs `frames` steps of `dt`, starting a shake of `strong` for `secs` on every one
    /// (the order of `shake`: start, then age), and gives the strength after each.
    fn every_frame(strong: f32, secs: f32, frames: usize, dt: f32) -> (Vec<f32>, usize) {
        let mut shakes = Vec::new();
        let mut seen = Vec::new();
        let mut most = 0;
        for _ in 0..frames {
            start(&mut shakes, strong, secs);
            most = most.max(shakes.len());
            for s in &mut shakes {
                s.1 -= dt;
            }
            shakes.retain(|s| s.1 > 0.0);
            seen.push(strength(&shakes));
        }
        (seen, most)
    }

    #[test]
    fn an_explosion_every_frame_holds_a_steady_shake() {
        // #9055: a script places one explosion on every frame for 60 s (made-up radius and
        // distance).
        let p = crate::rumble::explosion(700.0, 100.0).unwrap();
        for fps in [30.0, 60.0, 144.0] {
            let (seen, most) = every_frame(p.strong, p.secs, (60.0 * fps) as usize, 1.0 / fps);
            let top = seen.iter().copied().fold(0.0, f32::max);
            assert!(top <= p.strong + 1e-6, "{fps} fps: never more than one shake ({top} > {})", p.strong);
            let steady = &seen[fps as usize..];
            let low = steady.iter().copied().fold(f32::MAX, f32::min);
            assert!(p.strong - low < p.strong * 0.1, "{fps} fps: steady, not pulsing ({low} of {})", p.strong);
            assert_eq!(most, 1, "{fps} fps: one entry, not one per frame");
        }
        // The amount turned stays that of one shake, far from the cap of 2.
        let (y, _) = turn(strength(&[(p.strong, p.secs, p.secs)]), 0.01);
        assert!(y.abs() <= p.strong * MOST_TURN);
    }

    #[test]
    fn a_weaker_shake_does_not_cut_a_stronger_one_short() {
        let mut shakes = Vec::new();
        start(&mut shakes, 1.0, 0.6);
        start(&mut shakes, 0.3, 0.3);
        assert_eq!(shakes.len(), 2);
        assert_eq!(strength(&shakes), 1.0);
        // A strong long one replaces a weak short one it outlasts.
        start(&mut shakes, 1.0, 0.6);
        assert_eq!(shakes.len(), 1, "{shakes:?}");
        // A strong short one does not replace a weaker one that lasts longer.
        let mut shakes = vec![(0.5, 2.0, 2.0)];
        start(&mut shakes, 1.0, 0.25);
        assert_eq!(shakes.len(), 2);
        for s in &mut shakes {
            s.1 -= 0.3;
        }
        shakes.retain(|s| s.1 > 0.0);
        assert!((strength(&shakes) - 0.5 * 1.7 / 2.0).abs() < 1e-6, "the long one shakes on");
    }

    #[test]
    fn a_body_parts_blast_shakes_the_view_only_with_gore_shake_on() {
        let boom = |gore| ExplosionFx { explosion: fnv_sim::FormId(0x0001540D), point: [0.0; 3], cause: None, normal: None, turn: None, look: crate::combat::ExplosionLook::Own, gore, shared: false, own: false, remote: false, stump: None };
        assert_eq!(GoreShake::default(), GoreShake(false), "off by default");
        assert!(!shakes_view(&boom(true), GoreShake(false)));
        assert!(shakes_view(&boom(true), GoreShake(true)));
        assert!(shakes_view(&boom(false), GoreShake(false)), "a real explosion shakes it either way");
        assert!(shakes_view(&boom(false), GoreShake(true)));
    }

    fn player() -> Player {
        Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [1000.0, 0.0, 50.0], body_eye: None, body_view: None, placed: None }
    }

    /// #9442: a body part's blast (radius 55) at range shakes nothing, Gore Shake on or
    /// off; close by it shakes the view with the setting on alone. A real explosion's
    /// reach is as it was.
    #[test]
    fn a_body_parts_blast_at_range_never_shakes_the_view() {
        let p = player();
        let at = |away: f32, up: f32, gore| ExplosionFx { point: [1000.0 + away, 0.0, 50.0 + up], gore, ..boom(0x0001_540D) };
        for away in [GORE_REACH, 300.0, 700.0, 1400.0, 5000.0] {
            for on in [false, true] {
                assert_eq!(shake_of(&at(away, 100.0, true), &p, 55.0, GoreShake(on)), None, "{away} units away, Gore Shake {on}");
                // A blast a mod gave a great radius reaches no further.
                assert_eq!(shake_of(&at(away, 100.0, true), &p, 2000.0, GoreShake(on)), None, "{away} units away, radius 2000");
            }
        }
        // A head at eye height, two bodies' radii off: full, not 122 units from the feet.
        assert_eq!(shake_of(&at(45.0, 112.0, true), &p, 55.0, GoreShake(true)).map(|s| s.strong), Some(1.0));
        assert_eq!(shake_of(&at(45.0, 112.0, true), &p, 55.0, GoreShake(false)), None, "off: still");
        // At the reach of a fist: felt, and weaker.
        let blow = shake_of(&at(152.0, 112.0, true), &p, 55.0, GoreShake(true)).unwrap();
        assert!(blow.strong > 0.2 && blow.strong < 0.5, "{blow:?}");
        // Real explosions: as before, whatever the setting.
        for on in [false, true] {
            assert_eq!(shake_of(&at(700.0, 0.0, false), &p, 55.0, GoreShake(on)), crate::rumble::explosion(700.0, 55.0));
        }
        assert!(crate::rumble::explosion(700.0, 55.0).is_some());
    }

    fn boom(id: u32) -> ExplosionFx {
        ExplosionFx { explosion: fnv_sim::FormId(id), point: [0.0; 3], cause: None, normal: None, turn: None, look: crate::combat::ExplosionLook::Own, gore: false, shared: false, own: false, remote: false, stump: None }
    }

    #[test]
    fn a_push_only_explosion_does_not_shake() {
        // A mod's nudge: no damage, no model, no sound, only force.
        let nudge = ExplosionStats { edid: Some("aaaNudgeExplosion".into()), force: 50.0, radius: 100.0, ..Default::default() };
        let silent = fnv_combat::fx::ExplosionFx::default();
        assert!(push_only(&nudge, Some(&silent)));
        assert!(push_only(&nudge, None), "sound forms not loaded: by the rest");
        let mut combat = fnv_combat::CombatForms::default();
        combat.explosions.insert(fnv_sim::FormId(0x0C00_0001), nudge.clone());
        assert_eq!(felt_radius(&boom(0x0C00_0001), Some(&combat), None), None, "right at the player's feet, no shake");
        // Any one of damage, a model, a sound, radiation or an object effect makes it felt.
        assert!(!push_only(&ExplosionStats { damage: 1.0, ..nudge.clone() }, Some(&silent)));
        assert!(!push_only(&ExplosionStats { model: Some(r"Effects\Boom.NIF".into()), ..nudge.clone() }, Some(&silent)));
        assert!(!push_only(&nudge, Some(&fnv_combat::fx::ExplosionFx { sound_1: Some(fnv_sim::FormId(7)), ..Default::default() })));
        assert!(!push_only(&ExplosionStats { radiation_level: 5.0, ..nudge.clone() }, Some(&silent)));
        assert!(!push_only(&ExplosionStats { enchantment: Some(fnv_sim::FormId(8)), ..nudge }, Some(&silent)));
    }

    #[test]
    fn a_frag_explosion_still_shakes() {
        // Made-up record (CONTRIBUTING: tests use invented names and values).
        let frag = ExplosionStats { edid: Some("TestBoomExplosion".into()), model: Some(r"Effects\TestBoom.NIF".into()), damage: 70.0, force: 150.0, radius: 260.0, ..Default::default() };
        let fx = fnv_combat::fx::ExplosionFx { model: frag.model.clone(), sound_1: Some(fnv_sim::FormId(9)), ..Default::default() };
        assert!(!push_only(&frag, Some(&fx)));
        let mut combat = fnv_combat::CombatForms::default();
        combat.explosions.insert(fnv_sim::FormId(0x0001_0001), frag);
        let radius = felt_radius(&boom(0x0001_0001), Some(&combat), None);
        assert_eq!(radius, Some(260.0));
        assert_eq!(crate::rumble::explosion(100.0, radius.unwrap()).map(|p| p.strong), Some(1.0));
        assert_eq!(felt_radius(&boom(0x0002_0002), Some(&combat), None), Some(0.0), "an EXPL not loaded shakes as before");
    }
}
