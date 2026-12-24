//! A code mod's balance ring (`ui-menus` `balance-start`): the drinking contest's way of play
//! on its own. The mouse, the left stick or the movement keys steer; Tab or the pad's B gives
//! up; the player's legs, hands and view are held while it runs. The rules are
//! [`fnv_game::balance`]; what winning means is the mod's.
//!
//! `NVF_PLAY_TEST_BALANCE=<skill>` (tests and films) steers for the player: 1 holds the
//! middle, a value below 0 runs out of the ring.

use crate::casino_hud::{self, CasinoFaces};
use crate::codemod_p4b::Phase4bBridge;
use crate::drink_contest::{disc, ring, CIRCLE_TOP, MOUSE_FULL, PROMPT_BASE, SCALE};
use crate::script::ScriptState;
use crate::PlayState;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use fnv_game::balance::{self, Balance, Outcome, TICK_HZ};
use fnv_util::words::tr;

/// The controls held while a ring runs (see the drinking contest's lock).
const LOCK_KEY: &str = "nvforever:mod_balance";
const LOCKS: [bool; 7] = [true, true, true, false, true, true, true];

/// The one ring on screen, whichever mod asked for it.
#[derive(Debug, Clone)]
pub(crate) struct Run {
    pub owner: String,
    pub title: String,
    pub game: Balance,
    acc: f32,
}

impl Run {
    pub fn new(owner: String, title: String, game: Balance) -> Run {
        Run {
            owner,
            title,
            game,
            acc: 0.0,
        }
    }

    /// Real time passed: whole steps of the game.
    fn advance(&mut self, secs: f32, steer: [f32; 2]) {
        let step = 1.0 / TICK_HZ as f32;
        self.acc += secs.clamp(0.0, 0.1);
        while self.acc >= step {
            self.acc -= step;
            self.game.step(steer);
        }
    }
}

fn aid() -> Option<f32> {
    std::env::var("NVF_PLAY_TEST_BALANCE").ok()?.parse().ok()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn play_balance(
    input: crate::pad::ActionButtons<KeyCode>,
    motion: Res<AccumulatedMouseMotion>,
    pads: crate::pad::ActionPads,
    real: Res<Time<Real>>,
    windows: Query<&Window>,
    state: Res<State<PlayState>>,
    bridge: Res<Phase4bBridge>,
    mut script: Option<ResMut<ScriptState>>,
    mut smooth: Local<Vec2>,
) {
    let playing = *state.get() == PlayState::Playing;
    let dt = real.delta_secs().max(1e-3);
    // The mouse in interface units (the view is 960 high), y up.
    let scale = windows
        .iter()
        .next()
        .map_or(1.0, |w| 960.0 / w.height().max(1.0));
    let mouse = if playing {
        Vec2::new(motion.delta.x, -motion.delta.y) * scale / (dt * MOUSE_FULL)
    } else {
        Vec2::ZERO
    };
    *smooth = smooth.lerp(mouse.clamp_length_max(1.0), (dt * 20.0).min(1.0));
    let stick = if playing {
        crate::pad::stick(&pads, true)
    } else {
        Vec2::ZERO
    };
    let key = |a: KeyCode, b: KeyCode| {
        if playing && (input.pressed(a) || input.pressed(b)) {
            1.0
        } else {
            0.0
        }
    };
    let keys = Vec2::new(
        key(KeyCode::KeyD, KeyCode::ArrowRight) - key(KeyCode::KeyA, KeyCode::ArrowLeft),
        key(KeyCode::KeyW, KeyCode::ArrowUp) - key(KeyCode::KeyS, KeyCode::ArrowDown),
    )
    .clamp_length_max(1.0);
    let mut v = [*smooth, stick, keys]
        .into_iter()
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .unwrap_or(Vec2::ZERO);
    let give_up = playing
        && (input.just_pressed(KeyCode::Tab)
            || pads.iter().any(|g| g.just_pressed(GamepadButton::East)));
    let running = bridge.with_balance(|run| {
        let Some(run) = run.as_mut() else {
            return false;
        };
        if let Some(skill) = aid() {
            let p = Vec2::new(run.game.pos[0], run.game.pos[1]);
            v = if skill < 0.0 {
                Vec2::X
            } else {
                (-p * 4.0 * skill).clamp_length_max(1.0)
            };
        }
        if playing && !run.game.over() {
            run.advance(dt, [v.x, v.y]);
            if give_up {
                run.game.outcome = Outcome::Lost;
            }
        }
        !run.game.over()
    });
    if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
        if running {
            rt.game.other.alt_locks.insert(LOCK_KEY.to_string(), LOCKS);
        } else {
            rt.game.other.alt_locks.remove(LOCK_KEY);
        }
    }
}

#[derive(Component)]
pub(crate) struct BalanceRoot;

pub(crate) fn draw_balance(
    mut commands: Commands,
    bridge: Res<Phase4bBridge>,
    real: Res<Time<Real>>,
    casino: Option<Res<CasinoFaces>>,
    old: Query<Entity, With<BalanceRoot>>,
) {
    for e in &old {
        commands.entity(e).despawn();
    }
    let Some(run) = bridge.with_balance(|run| run.clone().filter(|r| !r.game.over())) else {
        return;
    };
    let plain;
    let f = match casino.as_deref() {
        Some(f) => f,
        None => {
            plain = CasinoFaces::plain();
            &plain
        }
    };
    let root = commands
        .spawn((
            BalanceRoot,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            GlobalZIndex(25),
            Pickable::IGNORE,
        ))
        .id();
    commands.entity(root).with_children(|p| {
        circles(p, f, &run, real.elapsed_secs());
        casino_hud::help_line(p, f, tr("Mouse, left stick or WASD: steer    Tab: give up"));
    });
}

/// The ring, the circle, how long is left and the words under them.
fn circles(p: &mut ChildSpawnerCommands, f: &CasinoFaces, run: &Run, now: f32) {
    use crate::interface::{amber, u};
    let game = &run.game;
    let count;
    let prompt = match game.outcome {
        Outcome::Countdown => {
            count = format!(
                "{}",
                (balance::COUNTDOWN.saturating_sub(game.tick) as f32 / TICK_HZ as f32)
                    .ceil()
                    .max(1.0)
            );
            count.as_str()
        }
        _ if game.out() > 0.0 => tr("Get back in!"),
        _ => run.title.as_str(),
    };
    let half = SCALE * 1.15;
    let pw = casino_hud::width(f, 2, prompt);
    let box_w = (half * 2.0).max(pw + 40.0);
    let box_h = PROMPT_BASE - (CIRCLE_TOP - half) + 30.0;
    let node = Node {
        position_type: PositionType::Absolute,
        left: Val::Percent(50.0),
        margin: UiRect::left(u(-box_w / 2.0)),
        top: u(CIRCLE_TOP - half),
        width: u(box_w),
        height: u(box_h),
        ..default()
    };
    p.spawn(node).with_children(|b| {
        casino_hud::glass(b, 0.0, 0.0, box_w, box_h);
        let (cx, cy) = (box_w / 2.0, half);
        let blink = game.out() > 0.0 && (now * 6.0).fract() < 0.5;
        ring(
            b,
            cx,
            cy,
            game.rules.ring * SCALE,
            3.0,
            if blink { amber(255.0) } else { amber(220.0) },
        );
        disc(
            b,
            cx + game.pos[0] * SCALE,
            cy - game.pos[1] * SCALE,
            game.rules.ball * SCALE,
            amber(255.0).with_alpha(0.85),
        );
        let base = PROMPT_BASE - (CIRCLE_TOP - half);
        casino_hud::line(b, f, 2, prompt, (box_w - pw) / 2.0, base, amber(255.0));
        // How much of the holding is done.
        let done = (game.held() / game.rules.hold_secs).clamp(0.0, 1.0);
        let bar = |w: f32, color: Color| {
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: u(20.0),
                    top: u(base + 12.0),
                    width: u(w),
                    height: u(5.0),
                    ..default()
                },
                BackgroundColor(color),
            )
        };
        b.spawn(bar(box_w - 40.0, amber(255.0).with_alpha(0.18)));
        b.spawn(bar((box_w - 40.0) * done, amber(255.0)));
    });
}
