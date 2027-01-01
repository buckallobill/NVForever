//! Poker (docs/design/poker.md): Texas Hold'em at a casino table against four opponents,
//! NVForever's own minigame (the original has none). The rules and the opponents are
//! `fnv_game::poker`; the table is drawn by the engine (nvforever `poker_view.rs`) into
//! [`PokerView`], which `screen` shows under the text.
//!
//! - Opened by the console's `poker [casino]` or the test aid ([`OpenPoker`]); refused with
//!   fewer than [`MIN_CAPS`] caps (a corner message).
//! - The player's stack is the buy-in ([`BUY_IN`] or the caps carried, the smaller); no caps
//!   change hands until the player leaves, when the difference is added or taken
//!   ([`settle`]). Leaving in the middle of a hand forfeits what is in the pot.
//! - It is a `PlayState::Menu`: the world and the game clock stand still.
//! - The casino's floor is heard and its radio station plays (`sound`); the world's music,
//!   loops and radios are quiet meanwhile.
//!
//! Keys: E checks or calls, R raises to the amount shown, the mouse wheel or Up/Down change
//! it by the big blind (with Shift by five), A all in, F folds, Space deals the next hand
//! at once, Tab or Esc leaves. The choices can be clicked.
//!
//! Test aid `NVF_PLAY_TEST_POKER=<seconds>:<step>[,…]`: `seed:<n>` and `caps:<n>` (before
//! `open`), `open[:<casino letter>]`, `check`, `call`, `raise:<to>`, `allin`, `fold`, `auto`
//! (the player's seat plays by the opponents' rules), `next`, `exit`. At exit, when the
//! table was asked for: "poker summary: …".

pub mod screen;
pub mod sound;

use crate::coop_tables::poker::{self as shared, Intent, Move, PokerNet};
use crate::coop_tables::Tables;
use nvf_play::pause::{AidTime, Paused};
use nvf_play::sim::SimState;
use nvf_play::{PlaySet, PlayState};
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use nvf_play::ui_pointer::PointerState;
use fnv_game::poker::{self as rules, Action, Event, Seat, Street, Style, Table};
use fnv_sim::FormId;
use rand_chacha::ChaCha8Rng;
use rand_core::SeedableRng;

/// The player's seat: nearest the camera.
pub const PLAYER: usize = 0;
pub const OPPONENTS: usize = 4;
/// The most a buy-in takes, and the least caps to sit down with [design].
pub const BUY_IN: u32 = 200;
pub const MIN_CAPS: u32 = 100;
pub const SMALL_BLIND: u32 = 5;
pub const BIG_BLIND: u32 = 10;
/// An opponent's stack: from and to [design].
pub const OPPONENT_STACK: (u32, u32) = (150, 300);
/// Seconds an opponent takes over a choice, from and to; the player's seat when it plays
/// by itself (`auto`) the same [design].
pub const THINK_SECONDS: (f32, f32) = (0.6, 1.2);
/// Seconds from a hand's end to the next deal [design].
pub const NEXT_HAND_SECONDS: f32 = 3.0;
/// Seconds the table stays after the game ends (the player out, or every opponent).
pub const END_SECONDS: f32 = 3.0;
/// Seconds the menu takes to fade as it closes.
pub const LEAVE_SECONDS: f32 = 0.5;
/// Seconds between two cards dealt, and from a hand's start to its first card (the
/// shuffle is heard first) [design].
pub const DEAL_STEP: f32 = 0.12;
pub const SHUFFLE_SECONDS: f32 = 0.9;

pub use nvf_play::minigame_hooks::{OpenPoker, PokerCasino as Casino};

/// The table's picture, drawn by the engine while it is open; `anchors`: where each seat's
/// label goes, as fractions of the view from its top left (the engine projects the seats).
/// No picture: the table stands at a table in the world, seen by the game's own camera.
#[derive(Resource, Clone, Debug)]
pub struct PokerView {
    pub image: Option<Handle<Image>>,
    pub anchors: Vec<Vec2>,
}

/// The open table, if any.
#[derive(Resource, Default)]
pub struct PokerScreen(pub Option<Session>);

pub struct Session {
    pub table: Table,
    pub casino: Casino,
    pub buy_in: u32,
    /// The line in the middle: a hand's result, the game's end.
    pub status: Option<String>,
    /// What the player will raise to with R.
    pub raise_to: u32,
    /// Aid seconds when the table opened, when the hand's first card was dealt and when
    /// each street's cards came (the view slides the cards in from then: [`Session::card_time`]).
    pub opened: f32,
    pub dealt_at: f32,
    pub street_at: [f32; 3],
    /// The player's seat plays by itself (test aid `auto`).
    pub auto: bool,
    /// The game is over (why), since when.
    pub ended: Option<(f32, String)>,
    pub leaving: Option<f32>,
    next_choice: Option<f32>,
    next_hand: Option<f32>,
    /// Sounds to play (`sound`): when (aid seconds) and which record.
    pub cues: Vec<(f32, &'static str)>,
    /// Hands won by a person at the table, to show as highlights then.
    pub wins: Vec<(f32, String)>,
    /// Hands dealt to the player and hands it won, for the summary. A hand counts when its
    /// cards are dealt ([`Session::dealt_in`]), so one the player folds or leaves counts too.
    hands: u32,
    won: u32,
    /// The poker table in the world this was opened at: the engine
    /// draws the table there, the room around it.
    pub table_ref: Option<FormId>,
    /// At a table the players of a co-op session share (docs/spec-notes/
    /// coop-shared-tables.md §11): the host runs the hand, this game plays it on its copy.
    pub coop: Option<Coop>,
}

/// What a menu at a shared table keeps.
#[derive(Debug, Clone, PartialEq)]
pub struct Coop {
    /// The table's name in the session.
    pub id: u32,
    /// This player's id in the session.
    pub me: u8,
    /// The hand the copy of the table plays (0: none yet), the choices of its log played,
    /// and the seat of this player at the host's table, which the copy is turned on.
    pub hand: u32,
    pub played: usize,
    pub seat: Option<usize>,
    /// Host order, so an identity reset need not replay choices or count a new deal.
    pub owners: [Option<u8>; shared::SEATS],
    /// A choice asked for and not yet told (menu seconds).
    pub asked: Option<f32>,
}

impl Session {
    /// When a seat's `k`th hole card is dealt: one card each from the small blind round,
    /// then the second (aid seconds).
    pub fn card_time(&self, seat: usize, k: usize) -> f32 {
        let n = self.table.seats.len();
        let dealt: Vec<usize> = (1..=n).map(|d| (self.table.button + d) % n).filter(|&i| !self.table.seats[i].hole.is_empty()).collect();
        let pos = dealt.iter().position(|&i| i == seat).unwrap_or(0);
        self.dealt_at + (pos + k * dealt.len()) as f32 * DEAL_STEP
    }

    /// When the board's `j`th card is dealt.
    pub fn board_time(&self, j: usize) -> f32 {
        let (street, k) = if j < 3 { (0, j) } else { (j - 2, 0) };
        self.street_at[street] + k as f32 * DEAL_STEP * 1.5
    }

    pub fn player(&self) -> &Seat {
        &self.table.seats[PLAYER]
    }

    fn watching(&self) -> bool {
        self.coop.as_ref().is_some_and(|c| c.seat.is_none())
    }

    fn stop_watching(&mut self, now: f32) {
        if self.watching() && self.table.hand != 0 {
            // A public table cannot play on alone. Start with the watcher's own buy-in.
            self.table = opening_table(self.buy_in, seed_now(now));
            self.status = None;
        }
    }

    /// A hand's cards were dealt to the player: alone, each hand the table starts; at a
    /// shared table, each hand the host deals this player into (not one it only watches).
    fn dealt_in(&mut self) {
        self.hands += 1;
    }

    /// The player's turn, with nothing in the way.
    /// Where the table is for its controller buttons (`nvf_play::pad::menu_buttons`): between
    /// hands A deals the next.
    pub fn hint_at(&self) -> nvf_play::pad::MenuAt {
        let tab = if self.table.street == Street::Over { nvf_play::pad::POKER_BETWEEN_HANDS } else { 0 };
        nvf_play::pad::MenuAt { code: Some(nvf_play::pad::POKER_MENU), tab }
    }

    pub fn players_turn(&self) -> bool {
        self.table.to_act == Some(PLAYER) && !self.auto && self.leaving.is_none() && self.ended.is_none() && self.coop.as_ref().is_none_or(|c| c.seat.is_some() && c.asked.is_none())
    }

    /// What the player keeps on leaving now: the stack, less what is in the pot.
    pub fn stack_on_leaving(&self) -> u32 {
        if self.watching() { self.buy_in } else { self.player().stack }
    }

    pub fn fade(&self, now: f32) -> f32 {
        self.leaving.map_or(1.0, |since| (1.0 - (now - since) / LEAVE_SECONDS).clamp(0.0, 1.0))
    }

    /// The least and most the player's raise may be, while it is the player's turn.
    pub fn raise_range(&self) -> Option<(u32, u32)> {
        self.table.legal(PLAYER).raise
    }

    fn clamp_raise(&mut self) {
        if let Some((lo, hi)) = self.raise_range() {
            self.raise_to = self.raise_to.clamp(lo, hi);
        }
    }

    fn begin_leaving(&mut self, now: f32, why: &str) {
        if self.leaving.is_none() {
            info!("poker: leaving ({why})");
            self.leaving = Some(now);
        }
    }
}

/// A command for the open table.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub enum PokerInput {
    /// Check or call, whichever the bet asks.
    CheckCall,
    /// Raise to the amount chosen, or to this.
    Raise(Option<u32>),
    AllIn,
    Fold,
    /// Change the raise by this many big blinds.
    Adjust(i32),
    Next,
    Auto,
    Exit,
}

#[derive(Resource, Default, Debug)]
struct PokerStats {
    asked: u32,
    opened: u32,
    refused: u32,
    hands: u32,
    won: u32,
    settled: i64,
}

impl PokerStats {
    /// A table closed: the hands it dealt the player, the hands the player won and the caps
    /// settled go into the summary. The hands are taken here, from the table's own count,
    /// so a shared table's hands (dealt by the host) are in it as a table's alone are.
    fn closed(&mut self, s: &Session, delta: i64) {
        self.hands += s.hands;
        self.won += s.won;
        self.settled += delta;
    }
}

/// `NVF_PLAY_TEST_POKER`, and a request waiting for the player to be in the world (the
/// console asks while its own menu is still open).
#[derive(Resource, Default)]
struct PokerAid {
    steps: Vec<(f32, AidStep)>,
    seed: Option<u64>,
    waiting: Option<(OpenPoker, f32)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum AidStep {
    Open(Casino),
    Seed(u64),
    Caps(u32),
    Input(PokerInput),
}

fn parse_aid(v: &str) -> Result<Vec<(f32, AidStep)>, String> {
    nvf_play::timed(v)?
        .into_iter()
        .map(|(t, what)| {
            let (op, arg) = what.split_once(':').unwrap_or((what, ""));
            let num = |name: &str| arg.trim().parse::<u64>().map_err(|_| format!("{what:?}: expected {op}:<{name}>"));
            let step = match op {
                "open" => AidStep::Open(Casino::from_letter(arg).ok_or_else(|| format!("{what:?}: expected open:<t, g, u, l or b>"))?),
                "seed" => AidStep::Seed(num("n")?),
                "caps" => AidStep::Caps(num("n")? as u32),
                "check" | "call" => AidStep::Input(PokerInput::CheckCall),
                "raise" if arg.is_empty() => AidStep::Input(PokerInput::Raise(None)),
                "raise" => AidStep::Input(PokerInput::Raise(Some(num("to")? as u32))),
                "allin" => AidStep::Input(PokerInput::AllIn),
                "fold" => AidStep::Input(PokerInput::Fold),
                "auto" => AidStep::Input(PokerInput::Auto),
                "next" => AidStep::Input(PokerInput::Next),
                "exit" => AidStep::Input(PokerInput::Exit),
                _ => return Err(format!("{what:?}: expected seed:, caps:, open, check, call, raise, allin, fold, auto, next or exit")),
            };
            Ok((t, step))
        })
        .collect()
}

pub struct PokerPlugin;

impl Plugin for PokerPlugin {
    fn build(&self, app: &mut App) {
        let steps = match std::env::var("NVF_PLAY_TEST_POKER").map(|v| parse_aid(&v)) {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                warn!("NVF_PLAY_TEST_POKER: {e}");
                Vec::new()
            }
            Err(_) => Vec::new(),
        };
        app.init_resource::<PokerScreen>()
            .init_resource::<PokerStats>()
            .init_resource::<PokerNet>()
            .insert_resource(PokerAid { steps, ..default() })
            .add_message::<OpenPoker>()
            .add_message::<PokerInput>()
            .add_systems(
                Update,
                (
                    run_aid,
                    (keys, buttons, leave_before_deal).chain().run_if(in_state(PlayState::Menu)),
                    shared::pump,
                    open,
                    (follow, apply, step).chain().run_if(in_state(PlayState::Menu)),
                    screen::draw,
                    screen::fade,
                    sound::sound,
                )
                    .chain()
                    .after(nvf_play::menu::open_menus)
                    .in_set(PlaySet::Ui),
            )
            .add_systems(OnExit(PlayState::Menu), close)
            .add_systems(Last, report);
    }
}

fn run_aid(time: AidTime, mut aid: ResMut<PokerAid>, mut sim: ResMut<SimState>, mut open: MessageWriter<OpenPoker>, mut input: MessageWriter<PokerInput>) {
    if aid.steps.is_empty() {
        return;
    }
    let Some(now) = time.world_secs() else { return };
    let mut due: Vec<(f32, AidStep)> = aid.steps.iter().filter(|(t, _)| *t <= now).copied().collect();
    due.sort_by(|a, b| a.0.total_cmp(&b.0));
    aid.steps.retain(|(t, _)| *t > now);
    for (_, step) in due {
        info!("test aid NVF_PLAY_TEST_POKER: {step:?}");
        match step {
            AidStep::Open(casino) => {
                open.write(OpenPoker { casino, table: None });
            }
            AidStep::Seed(s) => aid.seed = Some(s),
            AidStep::Caps(n) => {
                let have = caps(&mut sim);
                let r = if n > have { sim.world.add_item(FormId::PLAYER_REF, CAPS, (n - have) as i32).map(|_| ()) } else { sim.world.remove_item(FormId::PLAYER_REF, CAPS, (have - n) as i32).map(|_| ()) };
                if let Err(e) = r {
                    warn!("test aid NVF_PLAY_TEST_POKER: caps: {e}");
                }
                info!("test aid NVF_PLAY_TEST_POKER: the player's caps {have} -> {}", caps(&mut sim));
            }
            AidStep::Input(i) => {
                input.write(i);
            }
        }
    }
}

/// The caps item [observed: MISC 0x0000000F `Caps001`].
pub const CAPS: FormId = nvf_play::menu::model::CAPS;

fn caps(sim: &mut SimState) -> u32 {
    sim.world.item_count(FormId::PLAYER_REF, CAPS).unwrap_or(0).max(0) as u32
}

fn seed_now(now: f32) -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ now.to_bits() as u64
}

/// The line when the table refuses [design: NVForever's words].
pub fn refusal_line() -> String {
    format!("You need at least {MIN_CAPS} caps to play.")
}

fn opening_table(buy_in: u32, seed: u64) -> Table {
    let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0x5EA7);
    let mut seats = vec![Seat::new("You", buy_in, Style { tightness: 0.5, aggression: 0.5, bluff: 0.05 })];
    for i in 1..=OPPONENTS {
        let (lo, hi) = OPPONENT_STACK;
        let stack = (lo + ((hi - lo) as f32 * rules::unit(&mut rng)) as u32) / SMALL_BLIND * SMALL_BLIND;
        seats.push(Seat::new(&format!("Seat {i}"), stack, Style::random(&mut rng)));
    }
    Table::new(seats, SMALL_BLIND, BIG_BLIND, seed)
}

#[allow(clippy::too_many_arguments)]
fn open(
    mut requests: MessageReader<OpenPoker>,
    state: Res<State<PlayState>>,
    mut next: ResMut<NextState<PlayState>>,
    mut screen: ResMut<PokerScreen>,
    paused: Res<Paused>,
    mut sim: ResMut<SimState>,
    mut aid: ResMut<PokerAid>,
    time: AidTime,
    (mut stats, mut corner): (ResMut<PokerStats>, Option<ResMut<nvf_play::corner_messages::CornerMessages>>),
    (tables, mut net, extra): (Option<Res<Tables>>, ResMut<PokerNet>, Option<Res<nvf_play::extra_games::ExtraGames>>),
) {
    let now = time.elapsed_secs();
    if let Some(r) = requests.read().last().copied() {
        stats.asked += 1;
        aid.waiting = Some((r, now));
    }
    let Some((asked, at)) = aid.waiting else { return };
    if *state.get() != PlayState::Playing || screen.0.is_some() || paused.0 {
        // The console asks with its own menu open: wait for it to close.
        if now - at > 2.0 {
            info!("poker: request ignored, the player is not in the world");
            aid.waiting = None;
        }
        return;
    }
    aid.waiting = None;
    let have = caps(&mut sim);
    if have < MIN_CAPS {
        stats.refused += 1;
        let line = refusal_line();
        info!("poker: refused ({have} caps): on screen: {line:?}");
        if let Some(c) = corner.as_deref_mut() {
            c.push(line.into());
        }
        return;
    }
    let buy_in = have.min(BUY_IN);
    let seed = aid.seed.unwrap_or_else(|| seed_now(now));
    let table = opening_table(buy_in, seed);
    info!(
        "poker: open at {} (seed {seed}): buy-in {buy_in} of {have} caps, blinds {SMALL_BLIND}/{BIG_BLIND}; opponents {}",
        asked.casino.title(),
        table.seats[1..].iter().map(|s| format!("{} {} (tight {:.2}, aggressive {:.2}, bluff {:.2})", s.name, s.stack, s.style.tightness, s.style.aggression, s.style.bluff)).collect::<Vec<_>>().join(", ")
    );
    stats.opened += 1;
    let mut s = new_session(table, asked.casino, buy_in, now);
    s.table_ref = asked.table;
    // Poker is NVForever's own (the original has none): shared only with the host's Extra Co-op
    // Games on; with it off the table plays as alone.
    if Tables::in_session(tables.as_deref()) && nvf_play::extra_games::enabled(extra.as_deref()) {
        // The table is the host's: this menu waits for the next hand's cards.
        let id = asked.table.map_or(0xCA51_0000 | u32::from(shared::casino_code(asked.casino)), |t| t.0);
        net.arrive(id, asked.casino, buy_in);
        s.next_hand = None;
        s.status = Some(fnv_util::words::tr("Waiting for the next hand...").to_string());
        s.coop = Some(Coop { id, me: tables.as_deref().and_then(|t| t.me).unwrap_or(0), hand: 0, played: 0, seat: None, owners: [None; shared::SEATS], asked: None });
        info!("poker: at the shared table {id:08X}: the host deals");
    }
    screen.0 = Some(s);
    next.set(PlayState::Menu);
}

fn new_session(table: Table, casino: Casino, buy_in: u32, now: f32) -> Session {
    Session {
        table,
        casino,
        buy_in,
        status: None,
        raise_to: 2 * BIG_BLIND,
        opened: now,
        dealt_at: now,
        street_at: [now; 3],
        auto: false,
        ended: None,
        leaving: None,
        next_choice: None,
        next_hand: Some(now + 1.0),
        cues: Vec::new(),
        wins: Vec::new(),
        hands: 0,
        won: 0,
        table_ref: None,
        coop: None,
    }
}

fn keys(keys: nvf_play::pad::ActionButtons<KeyCode>, scroll: Option<Res<AccumulatedMouseScroll>>, screen: Res<PokerScreen>, mut out: MessageWriter<PokerInput>) {
    let keys = keys.snapshot();
    let Some(s) = screen.0.as_ref() else { return };
    if s.leaving.is_some() {
        return;
    }
    if keys.any_just_pressed([KeyCode::Escape, KeyCode::Tab]) {
        out.write(PokerInput::Exit);
        return;
    }
    // Input belongs to the screen the player saw. The pump can deal this
    // watcher into the first turn before apply reads these commands.
    if s.watching() {
        return;
    }
    if keys.just_pressed(KeyCode::Space) {
        out.write(PokerInput::Next);
    }
    if keys.just_pressed(KeyCode::KeyE) {
        out.write(PokerInput::CheckCall);
    }
    if keys.just_pressed(KeyCode::KeyR) {
        out.write(PokerInput::Raise(None));
    }
    if keys.just_pressed(KeyCode::KeyA) {
        out.write(PokerInput::AllIn);
    }
    if keys.just_pressed(KeyCode::KeyF) {
        out.write(PokerInput::Fold);
    }
    let big = if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) { 5 } else { 1 };
    let mut steps = 0;
    if keys.just_pressed(KeyCode::ArrowUp) {
        steps += big;
    }
    if keys.just_pressed(KeyCode::ArrowDown) {
        steps -= big;
    }
    if let Some(y) = scroll.map(|s| s.delta.y).filter(|y| *y != 0.0) {
        steps += y.signum() as i32 * big;
    }
    if steps != 0 {
        out.write(PokerInput::Adjust(steps));
    }
}

fn buttons(screen: Res<PokerScreen>, pressed: Query<(&PointerState, &screen::PokerButton), Changed<PointerState>>, mut out: MessageWriter<PokerInput>) {
    if screen.0.is_none() {
        return;
    }
    for (i, b) in &pressed {
        if *i == PointerState::Pressed {
            out.write(b.0);
        }
    }
}

/// Get up before the host ticks its deal timer. Keep following the host until close
/// in case it already took a bet or posted a blind.
fn leave_before_deal(mut input: MessageReader<PokerInput>, screen: Res<PokerScreen>, mut net: ResMut<PokerNet>) {
    let exit = input.read().any(|cmd| *cmd == PokerInput::Exit);
    if screen.0.as_ref().is_some_and(|s| s.coop.is_some() && (exit || s.leaving.is_some())) {
        net.begin_leave();
    }
}

/// The table's events into the log, and the screen's lines.
fn log_events(s: &mut Session, events: &[Event], now: f32) {
    for e in events {
        let name = |i: usize| s.table.seats[i].name.clone();
        match e {
            Event::HandStarted { number, button } => {
                // The last hand's cards gathered, a shuffle, then a card at a time.
                if *number > 1 {
                    s.cues.push((now, sound::COLLECT_DEALER));
                }
                s.cues.push((now + 0.2, sound::SHUFFLE));
                s.dealt_at = now + SHUFFLE_SECONDS;
                for i in 0..s.table.seats.len() {
                    for k in 0..s.table.seats[i].hole.len() {
                        let t = s.card_time(i, k);
                        s.cues.push((t, sound::DEAL));
                    }
                }
                s.status = None;
                info!("poker: hand {number}: {} has the button; the player holds {}", name(*button), s.player().hole.iter().map(|c| c.short()).collect::<Vec<_>>().join(" "));
            }
            Event::Blind { seat, amount, big } => {
                s.cues.push((now, sound::CHIPS));
                info!("poker: {} posts the {} blind {amount}", name(*seat), if *big { "big" } else { "small" });
            }
            Event::Acted { seat, action, put } => {
                s.cues.push((now, match action {
                    Action::Fold => sound::FOLD,
                    Action::Check => sound::CHECK,
                    _ => sound::CHIPS,
                }));
                let what = match action {
                    Action::Fold => "folds".to_string(),
                    Action::Check => "checks".to_string(),
                    Action::Call => format!("calls {put}"),
                    Action::Raise(to) => format!("raises to {to}"),
                    Action::AllIn => format!("goes all in ({put})"),
                };
                info!("poker: {} {what}", name(*seat));
            }
            Event::Street { street, cards } => {
                let i = match street {
                    Street::Flop => 0,
                    Street::Turn => 1,
                    _ => 2,
                };
                s.street_at[i] = now;
                let first = s.table.community.len() - cards.len();
                for j in first..s.table.community.len() {
                    let t = s.board_time(j);
                    s.cues.push((t, sound::DEAL));
                    s.cues.push((t + DEAL_STEP, sound::FLIP));
                }
                info!("poker: {}: {}", street.name(), cards.iter().map(|c| c.short()).collect::<Vec<_>>().join(" "));
            }
            Event::Shown { seat, value } => {
                if !s.cues.iter().any(|c| c.1 == sound::FLIP && c.0 >= now) {
                    s.cues.push((now, sound::FLIP));
                }
                info!("poker: {} shows {} ({})", name(*seat), s.table.seats[*seat].hole.iter().map(|c| c.short()).collect::<Vec<_>>().join(" "), value.describe());
            }
            Event::Won { seat, amount, value } => {
                let with = value.map(|v| format!(" with {}", v.describe())).unwrap_or_default();
                info!("poker: {} wins {amount}{with}", name(*seat));
                s.cues.push((now + 0.3, sound::COLLECT_CHIPS));
                if *seat == PLAYER {
                    s.cues.push((now + 0.1, sound::WIN));
                }
                // The player's win is a highlight.
                if *seat == PLAYER {
                    s.wins.push((now + 0.3, fnv_util::words::tr("YOU WIN THE HAND").to_string()));
                }
                let who = if *seat == PLAYER { "You win".to_string() } else { format!("{} wins", name(*seat)) };
                let line = format!("{who} {amount}{with}");
                s.status = Some(match &s.status {
                    Some(prev) => format!("{prev}   {line}"),
                    None => line,
                });
                if *seat == PLAYER {
                    s.won += 1;
                }
            }
            Event::Out { seat } => info!("poker: {} is out of chips", name(*seat)),
            Event::HandOver => {
                // Beaten at the showdown.
                if s.table.showdown && s.player().in_hand() && !s.table.winners.iter().any(|w| w.0 == PLAYER) {
                    s.cues.push((now + 0.1, sound::LOSE));
                }
                info!("poker: hand {} over: stacks {}", s.table.hand, s.table.seats.iter().map(|x| format!("{} {}", x.name, x.stack)).collect::<Vec<_>>().join(", "));
                s.next_hand = Some(now + NEXT_HAND_SECONDS);
            }
        }
    }
}

/// Replay only here. Give the screen a fresh table without the deck, hole cards or
/// hand values. The next change can replay the bounded log from scratch.
fn public_table(start: &shared::Start, log: &[shared::Rec], names: &Tables) -> Option<Table> {
    let name = |p: Option<u8>, i| p.map_or_else(|| format!("Seat {i}"), |q| names.name(q));
    let (mut full, _) = shared::replica(start, 0, &name)?;
    for rec in log {
        shared::play(&mut full, rec, 0).ok()?;
    }
    for seat in &mut full.seats {
        seat.hole = Vec::new();
    }
    let mut public = Table::new(full.seats, SMALL_BLIND, BIG_BLIND, 0);
    public.hand = full.hand;
    public.button = full.button;
    public.community = full.community;
    public.street = full.street;
    public.to_act = full.to_act;
    public.current_bet = full.current_bet;
    public.showdown = full.showdown;
    public.winners = full.winners.into_iter().map(|(i, amount, _)| (i, amount, None)).collect();
    Some(public)
}

/// At a shared table: what the host tells. A hand it deals is dealt on this game's copy of
/// the table, turned so that this player's seat is the bottom one; the choices of its log
/// are played on the copy in order (`crate::coop_tables::poker`). A table that turns this
/// player away closes the menu.
#[allow(clippy::too_many_arguments)]
fn follow(
    net: Res<PokerNet>,
    mut screen: ResMut<PokerScreen>,
    time: AidTime,
    tables: Option<Res<Tables>>,
    extra: Option<Res<nvf_play::extra_games::ExtraGames>>,
    mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
    mut next: ResMut<NextState<PlayState>>,
) {
    let Some(s) = screen.0.as_mut() else { return };
    let Some(mut c) = s.coop.clone() else { return };
    if !crate::coop_tables::native_on(tables.as_deref(), extra.as_deref()) {
        if s.leaving.is_some() {
            return;
        }
        // The session ended under the menu, or the host turned Extra Co-op Games off (the
        // shared tables are let go then, `shared::pump`): the copy plays on as the single
        // table [design]. A copy's own shuffle is always the same one (the host picks the
        // cards), so the table gets a new seed for the hands it deals from now on.
        let now = time.elapsed_secs();
        s.stop_watching(now);
        if s.table.street == Street::Over {
            info!("poker: the table is not shared any more: the next hand is dealt alone");
        } else {
            info!("poker: the table is not shared any more: hand {} plays on alone", s.table.hand);
        }
        s.coop = None;
        s.table.rng = ChaCha8Rng::seed_from_u64(seed_now(now));
        s.next_hand = Some(now + NEXT_HAND_SECONDS);
        return;
    }
    if let Some(why) = net.refused {
        s.stop_watching(time.elapsed_secs());
        info!("poker: turned away from the shared table ({why:?})");
        if let Some(m) = corner.as_deref_mut() {
            m.push(fnv_util::words::tr("The table is full.").into());
        }
        s.coop = None;
        next.set(PlayState::Playing);
        return;
    }
    let (Some(v), Some(names)) = (net.view.as_ref(), tables.as_deref()) else { return };
    let Some(start) = v.start.as_ref() else { return };
    let now = time.elapsed_secs();
    let owners = start.seats.map(|s| s.0);
    if c.hand == start.hand && c.owners != owners {
        let rotation = c.seat.unwrap_or(0);
        for (i, seat) in s.table.seats.iter_mut().enumerate() {
            let host_seat = (i + rotation) % shared::SEATS;
            if c.owners[host_seat].is_some() && owners[host_seat].is_none() {
                seat.name = format!("Seat {i}");
            }
        }
    }
    c.owners = owners;
    // A returning player can still be named in the old deal. The waiting list wins.
    if v.waiting.contains(&c.me) {
        if c.seat.is_some() || c.hand != start.hand || c.played != v.log.len() {
            let Some(public) = public_table(start, &v.log, names) else { return };
            s.table = public;
            // A delayed view from the previous visit may have reached this menu first.
            if c.seat.is_some() {
                s.cues.clear();
                s.wins.clear();
                (s.hands, s.won) = (0, 0);
                s.ended = None;
                s.status = Some(fnv_util::words::tr("Waiting for the next hand...").to_string());
            }
            s.street_at = [now - 10.0; 3];
            (c.hand, c.played, c.seat, c.asked) = (start.hand, v.log.len(), None, None);
        }
        s.coop = Some(c);
        return;
    }
    let mut live = true;
    if c.hand != start.hand {
        // A hand dealt while this game watches is dealt live; one already under way when
        // it walked up is rebuilt from its log, without its sounds.
        live = c.hand != 0 || v.log.is_empty();
        // A busted player keeps the last stack until the menu closes.
        let Some(seat) = start.seats.iter().position(|(p, _)| *p == Some(c.me)) else { return };
        let name = |p: Option<u8>, l: usize| match p {
            Some(q) if q == c.me => "You".to_string(),
            Some(q) => names.name(q),
            None => format!("Seat {l}"),
        };
        let Some((table, ev)) = shared::replica(start, seat, &name) else {
            warn!("poker: the host's hand {} does not deal on this copy", start.hand);
            return;
        };
        s.table = table;
        s.raise_to = 2 * BIG_BLIND;
        s.status = None;
        s.ended = None;
        s.next_choice = None;
        s.next_hand = None;
        (c.hand, c.played, c.seat, c.asked) = (start.hand, 0, Some(seat), None);
        s.dealt_in();
        if live {
            log_events(s, &ev, now);
        } else {
            s.dealt_at = now - 10.0;
            s.street_at = [now - 10.0; 3];
        }
        info!("poker: hand {} at the shared table (seated): {}", start.hand, if live { "dealt" } else { "joined in play" });
    }
    let Some(seat) = c.seat else { return };
    while c.played < v.log.len() {
        let rec = v.log[c.played];
        match shared::play(&mut s.table, &rec, seat) {
            Ok(ev) => {
                if live {
                    log_events(s, &ev, now);
                }
            }
            Err(e) => {
                warn!("poker: the host's choice {:?} of seat {} does not play on this copy: {e}", rec.what, rec.seat);
                break;
            }
        }
        c.played += 1;
        c.asked = None;
    }
    s.coop = Some(c);
}

fn apply(mut input: MessageReader<PokerInput>, mut screen: ResMut<PokerScreen>, time: AidTime, mut net: ResMut<PokerNet>) {
    let now = time.elapsed_secs();
    for &cmd in input.read() {
        let Some(s) = screen.0.as_mut() else { return };
        if s.leaving.is_some() {
            continue;
        }
        match cmd {
            PokerInput::Exit => {
                let why = if !s.watching() && s.table.street != Street::Over && s.player().in_hand() { "the player left in the middle of a hand" } else { "the player left" };
                s.begin_leaving(now, why);
            }
            _ if s.watching() => {}
            PokerInput::Next => {
                if s.next_hand.is_some() {
                    s.next_hand = Some(now);
                }
            }
            PokerInput::Auto => {
                s.auto = true;
                info!("poker: the player's seat plays by itself");
            }
            PokerInput::Adjust(steps) => {
                let before = s.raise_to;
                s.raise_to = (s.raise_to as i64 + steps as i64 * BIG_BLIND as i64).max(0) as u32;
                s.clamp_raise();
                match s.raise_to.cmp(&before) {
                    std::cmp::Ordering::Greater => s.cues.push((now, sound::BET_UP)),
                    std::cmp::Ordering::Less => s.cues.push((now, sound::BET_DOWN)),
                    std::cmp::Ordering::Equal => s.cues.push((now, sound::INVALID)),
                }
            }
            _ if !s.players_turn() => {}
            PokerInput::CheckCall | PokerInput::Raise(_) | PokerInput::AllIn | PokerInput::Fold => {
                let action = match cmd {
                    PokerInput::CheckCall => Action::Call,
                    PokerInput::Raise(to) => Action::Raise(to.unwrap_or(s.raise_to)),
                    PokerInput::AllIn => Action::AllIn,
                    _ => Action::Fold,
                };
                // At a shared table the host takes the choice and tells it (`follow`).
                if let Some(c) = s.coop.as_mut() {
                    let what = match action {
                        Action::Fold => Move::Fold,
                        Action::Check | Action::Call => Move::Call,
                        Action::Raise(to) => Move::Raise(to),
                        Action::AllIn => Move::AllIn,
                    };
                    c.asked = Some(now);
                    net.ask(Intent::Act(what));
                    info!("poker: the player's {what:?} asked of the host");
                    continue;
                }
                match s.table.act(PLAYER, action) {
                    Ok(ev) => log_events(s, &ev, now),
                    Err(e) => {
                        info!("poker: the player's {action:?} refused: {e}");
                        s.cues.push((now, sound::INVALID));
                    }
                }
            }
        }
    }
}

/// The table's frame: opponents' choices, the next deal, the game's end, leaving.
fn step(time: AidTime, mut screen: ResMut<PokerScreen>, mut next: ResMut<NextState<PlayState>>, mut net: ResMut<PokerNet>, mut progress: Local<Option<(u32, usize, f32)>>) {
    let Some(s) = screen.0.as_mut() else { return };
    let now = time.elapsed_secs();
    if let Some(since) = s.leaving {
        // A departing blind can still win by default. An all-in seat never gets a turn.
        let live = s.table.street != Street::Over && s.player().in_hand();
        if let Some(c) = s.coop.as_ref().filter(|c| {
            net.awaiting_deal || (c.seat.is_some() && net.view.is_some() && live)
        }) {
            if progress.is_none_or(|(hand, played, _)| (hand, played) != (c.hand, c.played)) {
                *progress = Some((c.hand, c.played, now));
            }
            // [design] Don't strand a menu if the last update never reaches this game.
            if progress.is_some_and(|(_, _, at)| now - at < shared::TURN_SECONDS + NEXT_HAND_SECONDS) {
                s.leaving = Some(now);
                return;
            }
        }
        if now - since >= LEAVE_SECONDS {
            *progress = None;
            info!("poker: closed");
            next.set(PlayState::Playing);
        }
        return;
    }
    *progress = None;
    if let Some((since, _)) = &s.ended {
        if now - since >= END_SECONDS {
            s.begin_leaving(now, "the game is over");
        }
        return;
    }
    if let Some(mut c) = s.coop.clone() {
        // The host deals and the opponents choose; this menu plays what it is told
        // (`follow`), is out when its stack is, and stands in for a seat on `auto`.
        if c.asked.is_some_and(|t| now - t > 1.5) {
            c.asked = None;
        }
        if s.table.street == Street::Over && c.seat.is_some() && s.player().out {
            let why = "You are out of chips".to_string();
            info!("poker: the game is over: {why}");
            s.status = Some(why.clone());
            s.ended = Some((now, why));
        } else if s.auto && s.table.to_act == Some(PLAYER) && c.seat.is_some() && c.asked.is_none() && s.table.street != Street::Over {
            let m = match s.table.decide(PLAYER) {
                Action::Fold => Move::Fold,
                Action::Check | Action::Call => Move::Call,
                Action::Raise(to) => Move::Raise(to),
                Action::AllIn => Move::AllIn,
            };
            c.asked = Some(now);
            net.ask(Intent::Act(m));
        }
        s.coop = Some(c);
        return;
    }
    if s.table.street == Street::Over {
        // The game is over when the player is out or every opponent is.
        let over = if s.player().out {
            Some("You are out of chips".to_string())
        } else if s.table.playing() < 2 {
            Some("You cleaned out the table".to_string())
        } else {
            None
        };
        if let Some(why) = over {
            info!("poker: the game is over: {why}");
            s.status = Some(why.clone());
            s.ended = Some((now, why));
            return;
        }
        if s.next_hand.is_some_and(|t| now >= t) {
            s.next_hand = None;
            if let Some(ev) = s.table.start_hand() {
                s.dealt_in();
                s.raise_to = 2 * BIG_BLIND;
                log_events(s, &ev, now);
            }
        }
        return;
    }
    // A seat that is not the player (or the player playing by itself) chooses after a
    // moment.
    let Some(seat) = s.table.to_act else { return };
    if seat == PLAYER && !s.auto {
        s.clamp_raise();
        return;
    }
    let Some(at) = s.next_choice else {
        let (lo, hi) = THINK_SECONDS;
        s.next_choice = Some(now + lo + (hi - lo) * rules::unit(&mut s.table.rng));
        return;
    };
    if now < at {
        return;
    }
    s.next_choice = None;
    let action = s.table.decide(seat);
    match s.table.act(seat, action) {
        Ok(ev) => log_events(s, &ev, now),
        Err(e) => warn!("poker: {}'s {action:?} refused: {e}", s.table.seats[seat].name),
    }
}

/// The caps the player gains (or, below zero, loses) leaving with `stack` after buying in
/// with `buy_in`.
pub fn settlement(stack: u32, buy_in: u32) -> i64 {
    stack as i64 - buy_in as i64
}

/// Add or take the difference.
fn settle(sim: &mut SimState, delta: i64) -> Result<(), String> {
    match delta {
        0 => Ok(()),
        d if d > 0 => sim.world.add_item(FormId::PLAYER_REF, CAPS, d as i32).map(|_| ()).map_err(|e| e.to_string()),
        d => sim.world.remove_item(FormId::PLAYER_REF, CAPS, (-d) as i32).map(|_| ()).map_err(|e| e.to_string()),
    }
}

fn close(mut screen: ResMut<PokerScreen>, mut sim: ResMut<SimState>, mut stats: ResMut<PokerStats>, mut net: ResMut<PokerNet>) {
    let Some(s) = screen.0.take() else { return };
    if s.coop.is_some() {
        net.leave();
    }
    let stack = s.stack_on_leaving();
    let delta = settlement(stack, s.buy_in);
    let before = caps(&mut sim);
    match settle(&mut sim, delta) {
        Ok(()) => info!("poker: settled: left with {stack} of a {} buy-in, {delta:+} caps ({before} -> {}); {} hands, {} won", s.buy_in, caps(&mut sim), s.hands, s.won),
        Err(e) => warn!("poker: could not settle {delta:+} caps: {e}"),
    }
    stats.closed(&s, delta);
}

fn report(mut exit: MessageReader<AppExit>, stats: Res<PokerStats>) {
    if exit.read().next().is_none() || stats.asked == 0 {
        return;
    }
    let s = &*stats;
    info!("poker summary: {} asked, {} opened ({} refused); {} hands dealt, {} won by the player; caps {:+}", s.asked, s.opened, s.refused, s.hands, s.won, s.settled);
}

/// [design, #2403] Synthetic logical/ineffective states for detector regressions.
#[cfg(feature = "report-test-support")]
#[doc(hidden)]
pub fn report_progress_fixture(step: usize) -> PokerScreen {
    let mut table = Table::new(vec![Seat::new("Synthetic seat", 100, Style { tightness: 0.5, aggression: 0.5, bluff: 0.0 })], 1, 2, step as u64);
    if step >= 2 {
        table.seats[0].stack = 90;
    }
    PokerScreen(Some(Session {
        table,
        casino: Casino::Plain,
        buy_in: 100,
        status: (step >= 3).then(|| "Synthetic result".into()),
        raise_to: if step >= 1 { 4 } else { 2 },
        opened: step as f32,
        dealt_at: step as f32,
        street_at: [step as f32; 3],
        auto: false,
        ended: None,
        leaving: None,
        next_choice: Some(step as f32),
        next_hand: None,
        cues: vec![],
        hands: 0,
        won: 0,
        wins: vec![],
        table_ref: None,
        coop: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aid_reads_its_steps() {
        let s = parse_aid("1:seed:42,1:caps:500,2:open:g,3:call,4:raise:60,5:raise,6:fold,7:allin,8:auto,9:next,10:exit,11:open").unwrap();
        assert_eq!(s[0], (1.0, AidStep::Seed(42)));
        assert_eq!(s[1], (1.0, AidStep::Caps(500)));
        assert_eq!(s[2], (2.0, AidStep::Open(Casino::Gomorrah)));
        assert_eq!(s[3], (3.0, AidStep::Input(PokerInput::CheckCall)));
        assert_eq!(s[4], (4.0, AidStep::Input(PokerInput::Raise(Some(60)))));
        assert_eq!(s[5], (5.0, AidStep::Input(PokerInput::Raise(None))));
        assert_eq!(s[10], (10.0, AidStep::Input(PokerInput::Exit)));
        assert_eq!(s[11], (11.0, AidStep::Open(Casino::Tops)));
        assert!(parse_aid("1:open:x").is_err());
        assert!(parse_aid("1:bluff").is_err());
    }

    #[test]
    fn casinos_name_the_games_textures() {
        let c = rules::Card::parse("Ah").unwrap();
        assert_eq!(Casino::Tops.card_texture(c), "textures\\terminals\\nv_playingcards\\deckt\\cardt_h01.dds");
        assert_eq!(Casino::UltraLuxe.back_texture(), "textures\\terminals\\nv_playingcards\\decku\\cardu_back.dds");
        assert!(Casino::UltraLuxe.felt().ends_with("table02u.dds"));
        assert!(Casino::Lucky38.logo().is_none());
    }

    /// The summary counts the hands dealt to the player: one played to its end and one
    /// that never reached its end on this screen (folded, then the player left) are two.
    #[test]
    fn the_summary_counts_the_hands_dealt_to_the_player() {
        let table = Table::new(vec![Seat::new("Synthetic seat", 100, Style { tightness: 0.5, aggression: 0.5, bluff: 0.0 })], 1, 2, 7);
        let mut s = new_session(table, Casino::Plain, 100, 0.0);
        s.dealt_in();
        log_events(&mut s, &[Event::HandOver], 1.0);
        s.dealt_in();
        assert_eq!(s.hands, 2, "a hand counts when it is dealt, not when it ends");
        let mut stats = PokerStats::default();
        stats.closed(&s, -10);
        assert_eq!((stats.hands, stats.won, stats.settled), (2, 0, -10));
    }

    #[test]
    fn leaving_settles_the_difference() {
        assert_eq!(settlement(260, 200), 60);
        assert_eq!(settlement(0, 200), -200);
        assert_eq!(settlement(200, 200), 0);
    }

    fn test_session(stacks: &[u32]) -> Session {
        let seats = stacks
            .iter()
            .enumerate()
            .map(|(i, &chips)| Seat::new(&format!("Seat {i}"), chips, Style { tightness: 0.5, aggression: 0.5, bluff: 0.0 }))
            .collect();
        let mut table = Table::new(seats, SMALL_BLIND, BIG_BLIND, 42);
        table.start_hand().unwrap();
        Session {
            table,
            casino: Casino::Plain,
            buy_in: stacks[PLAYER],
            status: None,
            raise_to: 2 * BIG_BLIND,
            opened: 0.0,
            dealt_at: 0.0,
            street_at: [0.0; 3],
            auto: false,
            ended: None,
            leaving: None,
            next_choice: None,
            next_hand: None,
            cues: Vec::new(),
            hands: 0,
            won: 0,
            wins: Vec::new(),
            table_ref: None,
            coop: None,
        }
    }

    const SHARED: u32 = 0x3333;

    /// One game at a shared table: the host's own (`far` is `None`), or a guest's with the
    /// host's tables beside it, joined by the messages the two would send.
    struct Rig {
        app: App,
        far: Option<shared::PokerHost>,
        t: f32,
    }

    impl Rig {
        fn new(host: bool) -> Rig {
            let me = if host { 0 } else { 1 };
            let mut tables = Tables { on: true, me: Some(me), host, ..Default::default() };
            tables.names.insert(0, "Host".into());
            tables.names.insert(1, "Guest".into());
            let mut extra = nvf_play::extra_games::ExtraGames::default();
            if host {
                extra.set_own(true);
            } else {
                extra.set_host(Some(true));
            }
            let mut net = PokerNet::default();
            net.arrive(SHARED, Casino::Tops, BUY_IN);
            let seats = (0..=OPPONENTS).map(|i| Seat::new(&format!("Seat {i}"), BUY_IN, Style { tightness: 0.5, aggression: 0.5, bluff: 0.0 })).collect();
            let mut s = new_session(Table::new(seats, SMALL_BLIND, BIG_BLIND, 1), Casino::Tops, BUY_IN, 0.0);
            s.next_hand = None;
            s.coop = Some(Coop { id: SHARED, me, hand: 0, played: 0, seat: None, owners: [None; shared::SEATS], asked: None });
            let mut app = App::new();
            app.init_resource::<Time>()
                .init_resource::<Time<Real>>()
                .init_resource::<nvf_play::pause::PlayClock>()
                .init_resource::<NextState<PlayState>>()
                .insert_resource(net)
                .insert_resource(tables)
                .insert_resource(extra)
                .insert_resource(PokerScreen(Some(s)))
                .add_message::<PokerInput>()
                .add_systems(Update, (leave_before_deal, shared::pump, follow, apply, step).chain());
            Rig { app, far: (!host).then(shared::PokerHost::default), t: 0.0 }
        }

        /// A quarter second on, then the messages between the two games.
        fn frame(&mut self) {
            let dt = std::time::Duration::from_millis(250);
            self.t += dt.as_secs_f32();
            self.app.world_mut().resource_mut::<Time>().advance_by(dt);
            self.app.world_mut().resource_mut::<Time<Real>>().advance_by(dt);
            self.app.update();
            let mut tables = self.app.world_mut().resource_mut::<Tables>();
            let sent = std::mem::take(&mut tables.actions_out);
            let Some(far) = self.far.as_mut() else { return };
            let mut departures = Vec::new();
            for (table, _, blob) in sent {
                let intent = Intent::decode(&blob).expect("an ask reads");
                far.handle(self.t, 1, table, &intent);
                if let Intent::Leave(request) = intent {
                    departures.push((table, request));
                }
            }
            far.tick(self.t);
            for (table, view) in far.tells() {
                let blob = shared::Tell::State(view).encode().expect("a table fits");
                tables.actions_in.push((0, table, crate::coop_tables::game::POKER, blob));
            }
            for (table, request) in departures {
                let blob = shared::Tell::Left { player: 1, request }.encode().unwrap();
                tables.actions_in.push((0, table, crate::coop_tables::game::POKER, blob));
            }
        }

        fn s(&self) -> &Session {
            self.app.world().resource::<PokerScreen>().0.as_ref().unwrap()
        }

        fn cash_out(&mut self) -> u32 {
            use bevy::ecs::system::RunSystemOnce;
            let world = self.app.world_mut();
            world.init_resource::<PokerStats>();
            world.get_resource_or_insert_with(|| {
                let mut sim = SimState::over_placed([]);
                sim.world.get(FormId::PLAYER_REF).unwrap().inventory.get_or_insert_default().add(CAPS, 400);
                sim
            });
            world.run_system_once(close).unwrap();
            caps(&mut world.resource_mut::<SimState>())
        }

        /// Frames until `done`, at most `secs`.
        fn until(&mut self, what: &str, secs: u32, done: impl Fn(&Session) -> bool) {
            for _ in 0..secs * 4 {
                if done(self.s()) {
                    return;
                }
                self.frame();
            }
            assert!(done(self.s()), "not in {secs} s: {what}");
        }
    }

    fn watching_flop(returning: bool) -> (Rig, shared::View) {
        let mut r = Rig::new(false);
        let mut seats = [(None, BUY_IN); shared::SEATS];
        seats[0] = (Some(0), 150);
        // Back while the old hand still names this player. It no longer owns that seat.
        seats[4] = (returning.then_some(1), 120);
        let start = shared::Start { hand: 7, button: 4, seats, top: (0..shared::TOP as u8).map(rules::Card).collect() };
        let log = [(3, Move::Fold), (4, Move::Call), (0, Move::Call), (1, Move::Call), (2, Move::Call),
                   (1, Move::Raise(20)), (2, Move::Call), (4, Move::Call)]
            .into_iter().map(|(seat, what)| shared::Rec { seat, what }).collect();
        let v = shared::View { round: 9, casino: 0, start: Some(start), log, waiting: vec![1] };
        r.app.world_mut().resource_mut::<PokerNet>().view = Some(v.clone());
        r.app.update();
        (r, v)
    }

    #[test]
    fn a_watcher_sees_the_public_hand_until_dealt_in() {
        let (mut r, mut v) = watching_flop(true);
        let s = r.s();
        assert!(s.watching() && !s.players_turn());
        assert_eq!(s.table.to_act, Some(PLAYER));
        assert_eq!(s.table.community, vec![rules::Card(11), rules::Card(12), rules::Card(13)]);
        assert_eq!((s.table.pot(), s.table.seats[1].bet, s.table.seats[0].stack), (100, 20, 140));
        assert_eq!(screen::seat_lines(s, 3).1, "FOLDED");
        assert!(s.table.seats.iter().all(|x| x.hole.is_empty()));
        assert_eq!(settlement(s.stack_on_leaving(), s.buy_in), 0);
        assert_eq!(screen::choices(s).iter().map(|c| c.1).collect::<Vec<_>>(), [PokerInput::Exit]);
        for cmd in [PokerInput::Auto, PokerInput::Adjust(1), PokerInput::AllIn] {
            r.app.world_mut().write_message(cmd);
        }
        r.app.update();
        assert!(!r.s().auto && r.s().cues.is_empty());
        assert!(r.app.world().resource::<PokerNet>().out.is_empty());

        // The bottom seat folds. The other three check through to showdown.
        v.log.push(shared::Rec { seat: 0, what: Move::Fold });
        v.log.extend([1, 2, 4, 1, 2, 4].map(|seat| shared::Rec { seat, what: Move::Call }));
        r.app.world_mut().resource_mut::<PokerNet>().view = Some(v.clone());
        r.app.update();
        let s = r.s();
        assert!(s.table.showdown && s.table.seats[0].folded);
        assert_eq!(s.table.community.len(), 5);
        assert!(s.table.seats.iter().all(|x| x.hole.is_empty()));
        assert!(s.table.winners.iter().all(|w| w.2.is_none()));
        assert!(s.wins.is_empty() && s.cues.is_empty());
        assert_eq!((s.hands, s.won, s.stack_on_leaving()), (0, 0, BUY_IN));

        let start = v.start.as_mut().unwrap();
        start.hand += 1;
        start.seats[4] = (Some(1), BUY_IN);
        v.waiting.clear();
        v.log.clear();
        r.app.world_mut().resource_mut::<PokerNet>().view = Some(v);
        r.app.update();
        assert_eq!(r.s().coop.as_ref().unwrap().seat, Some(4));
        assert_eq!((r.s().hands, r.s().player().hole.len()), (1, 2));
        assert!(!r.s().watching());
    }

    #[test]
    fn removing_an_owner_refreshes_the_waiting_screen_without_another_choice() {
        let (mut r, mut v) = watching_flop(false);
        r.app.world_mut().resource_mut::<Tables>().names.insert(2, "Guest Two".into());
        let start = v.start.as_mut().unwrap();
        start.hand += 1;
        start.seats[0].0 = Some(2);
        r.app.world_mut().resource_mut::<PokerNet>().view = Some(v.clone());
        r.app.update();
        assert_eq!(r.s().table.seats[0].name, "Guest Two");
        v.start.as_mut().unwrap().seats[0].0 = None;
        r.app.world_mut().resource_mut::<PokerNet>().view = Some(v);
        r.app.update();
        assert_eq!(r.s().table.seats[0].name, "Seat 0");
        assert_eq!((r.s().table.pot(), r.s().hands), (100, 0));
        assert!(r.s().table.seats.iter().all(|seat| seat.hole.is_empty()));
    }

    #[test]
    fn a_retired_owner_is_renamed_in_the_seated_players_rotation() {
        let (mut r, mut v) = watching_flop(false);
        v.waiting.clear();
        v.log.clear();
        let start = v.start.as_mut().unwrap();
        start.hand += 1;
        start.seats[4] = (Some(1), BUY_IN);
        r.app.world_mut().resource_mut::<PokerNet>().view = Some(v.clone());
        r.app.update();
        assert_eq!(r.s().table.seats[1].name, "Host");
        v.start.as_mut().unwrap().seats[0].0 = None;
        r.app.world_mut().resource_mut::<PokerNet>().view = Some(v);
        r.app.update();
        assert_eq!(r.s().table.seats[1].name, "Seat 1");
        assert_eq!(r.s().player().name, "You");
        assert_eq!(r.s().hands, 1);
    }

    #[test]
    fn a_key_pressed_while_watching_cannot_bet_on_the_incoming_deal() {
        let (mut r, mut v) = watching_flop(false);
        let start = v.start.as_mut().unwrap();
        start.hand += 1;
        start.seats[3] = (Some(1), BUY_IN);
        v.waiting.clear();
        v.log.clear();
        let mut input = ButtonInput::<KeyCode>::default();
        input.press(KeyCode::KeyA);
        r.app.insert_resource(input).add_systems(Update, keys.before(leave_before_deal));
        r.app.world_mut().resource_mut::<PokerNet>().view = Some(v);
        r.app.update();
        assert!(r.s().players_turn());
        assert!(r.app.world().resource::<PokerNet>().out.is_empty());
    }

    #[test]
    fn a_watcher_starts_with_its_own_buy_in_when_sharing_ends() {
        let (mut r, _) = watching_flop(false);
        assert_eq!(r.s().table.street, Street::Flop);
        r.app.world_mut().resource_mut::<nvf_play::extra_games::ExtraGames>().set_host(Some(false));
        r.app.update();
        let s = r.s();
        assert!(s.coop.is_none());
        assert_eq!((s.table.hand, s.table.pot(), s.player().stack), (0, 0, BUY_IN));
        assert!(s.table.community.is_empty());
    }

    /// The host turns Extra Co-op Games off while a hand is on and it is this player's turn:
    /// the hand goes on alone with the same cards and stacks, the player's choice counts,
    /// the hand ends and the next one is dealt.
    #[test]
    fn a_hand_plays_on_alone_when_the_host_turns_the_extra_games_off() {
        for host in [true, false] {
            let who = if host { "host" } else { "guest" };
            let mut r = Rig::new(host);
            r.until("the player's turn in a shared hand", 600, |s| s.coop.is_some() && s.players_turn());
            let of = |s: &Session| (s.table.hand, s.table.street, s.table.pot(), s.table.community.clone(), s.table.seats.iter().map(|x| (x.stack, x.hole.clone())).collect::<Vec<_>>());
            let before = of(r.s());
            assert_ne!(before.1, Street::Over, "{who}: in the middle of a hand");

            {
                let mut extra = r.app.world_mut().resource_mut::<nvf_play::extra_games::ExtraGames>();
                if host {
                    extra.set_own(false);
                } else {
                    extra.set_host(Some(false));
                }
            }
            r.frame();
            assert!(r.s().coop.is_none(), "{who}: the table is the player's own");
            assert!(r.app.world().resource::<PokerNet>().host.is_empty(), "{who}: no shared table is kept");
            assert_eq!(of(r.s()), before, "{who}: the hand stands as it was");
            assert!(r.s().players_turn(), "{who}: it is still the player's turn");

            let stack = r.s().player().stack;
            r.app.world_mut().write_message(PokerInput::Fold);
            r.frame();
            assert!(r.s().player().folded, "{who}: the player's choice counts");
            r.until("the hand's end", 300, |s| s.table.street == Street::Over);
            assert_eq!(r.s().player().stack, stack, "{who}: a folded hand costs what was in the pot, no more");
            r.until("the next hand", 10, |s| s.table.hand == before.0 + 1 && s.table.street != Street::Over);
            assert_eq!(r.s().player().hole.len(), 2, "{who}: dealt in");
        }
    }

    #[test]
    fn exit_on_the_deal_frame_gives_up_the_next_big_blind_before_the_fade() {
        for host in [true, false] {
            let mut r = Rig::new(host);
            let me = if host { 0 } else { 1 };
            let mut dealer = shared::PokerHost::default();
            // Fill seats 4 through 0. Seat 3 folds first and owes the next big blind.
            for p in [2, me, 3, 4, 5] {
                r.app.world_mut().resource_mut::<Tables>().names.entry(p).or_default();
                dealer.handle(-1.0, p, SHARED, &Intent::Arrive { casino: 0, buy_in: BUY_IN });
            }
            dealer.tick(0.0);
            for p in [me, 2, 5, 4] {
                dealer.handle(0.0, p, SHARED, &Intent::Act(Move::Fold));
            }
            if host {
                r.app.world_mut().resource_mut::<PokerNet>().host = dealer;
            } else {
                r.far = Some(dealer);
            }
            while r.t + 0.25 < NEXT_HAND_SECONDS {
                r.frame();
            }
            assert_eq!(r.s().coop.as_ref().unwrap().seat, Some(3));
            assert_eq!((r.s().table.hand, r.s().table.street, r.s().player().stack), (1, Street::Over, BUY_IN));
            r.app.world_mut().write_message(PokerInput::Exit);
            r.frame();
            assert!(r.s().leaving.is_some());
            let net = r.app.world().resource::<PokerNet>();
            assert!(net.at.is_none());
            assert_eq!(net.view.as_ref().unwrap().start.as_ref().unwrap().hand, 1);
            let dealer = r.far.as_ref().unwrap_or(&net.host);
            let next = dealer.view(SHARED).unwrap().start.unwrap();
            assert_eq!(next.hand, 2);
            assert!(next.seats.iter().all(|s| s.0 != Some(me)));
            assert_eq!(dealer.table(SHARED).unwrap().seats[3].bet, BIG_BLIND);
            r.frame();
            assert_eq!((r.s().hands, r.s().table.hand, r.s().stack_on_leaving()), (1, 1, BUY_IN));
        }
    }

    #[test]
    fn a_fold_and_the_old_result_do_not_acknowledge_exit_before_the_next_blind() {
        let mut r = Rig::new(false);
        let dealer = r.far.as_mut().unwrap();
        for p in [2, 1, 3, 4, 5] {
            dealer.handle(-1.0, p, SHARED, &Intent::Arrive { casino: 0, buy_in: BUY_IN });
        }
        dealer.tick(0.0);
        dealer.handle(0.0, 1, SHARED, &Intent::Act(Move::Fold));
        r.frame();
        r.frame();
        assert!(r.s().player().folded);
        for p in [2, 5, 4] {
            r.far.as_mut().unwrap().handle(r.t, p, SHARED, &Intent::Act(Move::Fold));
        }
        r.frame();
        let result = std::mem::take(&mut r.app.world_mut().resource_mut::<Tables>().actions_in);
        while r.t < 0.5 + NEXT_HAND_SECONDS {
            r.frame();
        }
        let mut delayed = std::mem::take(&mut r.app.world_mut().resource_mut::<Tables>().actions_in);
        assert_eq!(r.far.as_ref().unwrap().table(SHARED).unwrap().seats[3].bet, BIG_BLIND);
        r.app.world_mut().write_message(PokerInput::Exit);
        for _ in 0..4 {
            r.frame();
            delayed.append(&mut r.app.world_mut().resource_mut::<Tables>().actions_in);
        }
        assert!(!matches!(r.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
        r.app.world_mut().resource_mut::<Tables>().actions_in = result;
        for _ in 0..4 {
            r.frame();
            delayed.append(&mut r.app.world_mut().resource_mut::<Tables>().actions_in);
        }
        assert_eq!(r.s().table.street, Street::Over);
        assert!(!matches!(r.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
        r.app.world_mut().resource_mut::<Tables>().actions_in = delayed;
        r.frame();
        assert!(!r.app.world().resource::<PokerNet>().awaiting_deal);
        assert_eq!(r.s().stack_on_leaving(), BUY_IN - BIG_BLIND);
        // Seat 4 calls. The others fold, then the host stands for the departing blind.
        for (p, action) in [(2, Move::Call), (5, Move::Fold), (4, Move::Fold), (3, Move::Fold)] {
            r.far.as_mut().unwrap().handle(r.t, p, SHARED, &Intent::Act(action));
        }
        for _ in 0..7 {
            r.frame();
        }
        assert!(r.s().player().folded);
        assert!(matches!(r.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
        assert_eq!(r.cash_out(), 400 - BIG_BLIND);
    }

    #[test]
    fn exit_cancels_a_call_still_in_the_menu_queue() {
        let mut r = Rig::new(true);
        r.app.world_mut().resource_mut::<PokerNet>().host.handle(0.0, 1, SHARED, &Intent::Arrive { casino: 0, buy_in: BUY_IN });
        r.until("first to act", 3, Session::players_turn);
        r.app.world_mut().write_message(PokerInput::CheckCall);
        r.frame();
        assert_eq!(r.app.world().resource::<PokerNet>().out, [(SHARED, Intent::Act(Move::Call))]);
        r.app.world_mut().write_message(PokerInput::Exit);
        r.frame();
        let net = r.app.world().resource::<PokerNet>();
        assert_eq!(net.host.table(SHARED).unwrap().pot(), SMALL_BLIND + BIG_BLIND);
        assert_eq!(r.cash_out(), 400);
    }

    #[test]
    fn a_call_confirmed_on_exit_or_during_the_fade_costs_once() {
        for delayed in [false, true] {
            let mut r = Rig::new(false);
            r.far.as_mut().unwrap().handle(0.0, 0, SHARED, &Intent::Arrive { casino: 0, buy_in: BUY_IN });
            r.until("first to act", 3, Session::players_turn);
            r.app.world_mut().write_message(PokerInput::CheckCall);
            r.frame();
            r.frame(); // The host took the call. Its reply is in the inbox.
            assert_eq!(r.far.as_ref().unwrap().table(SHARED).unwrap().seats[3].stack, BUY_IN - BIG_BLIND);
            assert_eq!(r.s().player().stack, BUY_IN);
            r.app.world_mut().write_message(PokerInput::Exit);
            if delayed {
                let reply = std::mem::take(&mut r.app.world_mut().resource_mut::<Tables>().actions_in);
                r.frame();
                r.app.world_mut().resource_mut::<Tables>().actions_in.extend(reply);
            }
            r.frame();
            assert_eq!(r.s().stack_on_leaving(), BUY_IN - BIG_BLIND);
            r.frame(); // Leave also broadcasts the same call.
            assert_eq!(r.cash_out(), 400 - BIG_BLIND);
        }
    }

    fn blind_in_flight() -> Rig {
        let mut r = Rig::new(false);
        let dealer = r.far.as_mut().unwrap();
        for p in [0, 2] {
            dealer.handle(0.0, p, SHARED, &Intent::Arrive { casino: 0, buy_in: BUY_IN });
        }
        r.frame(); // The third arrival gets seat 2. Fill the last two seats.
        for p in [3, 4] {
            r.far.as_mut().unwrap().handle(r.t, p, SHARED, &Intent::Arrive { casino: 0, buy_in: BUY_IN });
        }
        for _ in 1..4 {
            r.frame();
        }
        let dealer = r.far.as_ref().unwrap();
        assert_eq!(dealer.human(SHARED, 2), Some(1));
        assert_eq!(dealer.table(SHARED).unwrap().seats[2].bet, BIG_BLIND);
        assert_eq!(r.s().hands, 0);
        r
    }

    #[test]
    fn a_blind_told_after_the_fade_still_counts_on_exit() {
        let mut r = blind_in_flight();
        let mut delayed = std::mem::take(&mut r.app.world_mut().resource_mut::<Tables>().actions_in);
        r.app.world_mut().write_message(PokerInput::Exit);
        for _ in 0..4 {
            r.frame();
            delayed.append(&mut r.app.world_mut().resource_mut::<Tables>().actions_in);
        }
        assert!(r.s().watching());
        assert!(!matches!(r.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
        r.app.world_mut().resource_mut::<Tables>().actions_in = delayed;
        r.frame();
        assert_eq!(r.s().stack_on_leaving(), BUY_IN - BIG_BLIND);
        let dealer = r.far.as_mut().unwrap();
        for seat in [3, 4, 0, 1] {
            let p = dealer.human(SHARED, seat).unwrap();
            dealer.handle(r.t, p, SHARED, &Intent::Act(Move::Fold));
        }
        for _ in 0..4 {
            r.frame();
        }
        assert!(matches!(r.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
        // The stand-in world has no caps form to pay a win with, so check what is owed.
        assert_eq!(settlement(r.s().stack_on_leaving(), BUY_IN), i64::from(SMALL_BLIND));
    }

    #[test]
    fn a_silent_table_cannot_keep_a_departing_watcher() {
        let mut r = blind_in_flight();
        r.app.world_mut().write_message(PokerInput::Exit);
        for _ in 0..200 {
            r.app.world_mut().resource_mut::<Tables>().actions_in.clear();
            r.frame();
        }
        assert!(matches!(r.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
        assert_eq!(r.cash_out(), 400);
    }

    #[test]
    fn a_blind_already_in_the_hosts_pot_is_paid_on_exit() {
        let mut r = blind_in_flight();
        r.app.world_mut().write_message(PokerInput::Exit);
        r.frame();
        r.frame();
        assert!(r.s().leaving.is_some());
        assert_eq!((r.s().hands, r.s().stack_on_leaving()), (1, BUY_IN - BIG_BLIND));
        assert_eq!(r.cash_out(), 400 - BIG_BLIND);
    }

    #[test]
    fn a_win_before_the_departed_seats_turn_reaches_the_fading_menu() {
        let mut r = blind_in_flight();
        r.frame();
        r.app.world_mut().write_message(PokerInput::Exit);
        r.frame();
        let dealer = r.far.as_mut().unwrap();
        for seat in [3, 4, 0, 1] {
            let p = dealer.human(SHARED, seat).unwrap();
            dealer.handle(r.t, p, SHARED, &Intent::Act(Move::Fold));
        }
        assert_eq!(dealer.table(SHARED).unwrap().seats[2].stack, BUY_IN + SMALL_BLIND);
        r.frame();
        r.frame();
        assert_eq!((r.s().won, r.s().stack_on_leaving()), (1, BUY_IN + SMALL_BLIND));
    }

    #[test]
    fn a_live_blind_waits_past_the_fade_for_the_hosts_result() {
        let mut r = blind_in_flight();
        r.frame();
        r.app.world_mut().write_message(PokerInput::Exit);
        for _ in 0..5 {
            r.frame();
        }
        assert!(!matches!(r.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
        let dealer = r.far.as_mut().unwrap();
        for seat in [3, 4, 0, 1] {
            let p = dealer.human(SHARED, seat).unwrap();
            dealer.handle(r.t, p, SHARED, &Intent::Act(Move::Fold));
        }
        for _ in 0..4 {
            r.frame();
        }
        assert!(matches!(r.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
        // The stand-in world has no caps form to pay a win with, so check what is owed.
        assert_eq!(settlement(r.s().stack_on_leaving(), BUY_IN), i64::from(SMALL_BLIND));
    }

    #[test]
    fn returning_before_the_waiting_list_arrives_cannot_take_the_old_stack() {
        use bevy::ecs::system::RunSystemOnce;
        let mut r = blind_in_flight();
        r.frame();
        r.app.world_mut().write_message(PokerInput::Exit);
        r.frame();
        // Hold the host's broadcast after Leave until the next visit.
        let stale = std::mem::take(&mut r.app.world_mut().resource_mut::<Tables>().actions_in);
        assert!(!stale.is_empty());
        let paid = r.cash_out();
        assert_eq!(paid, 400 - BIG_BLIND);
        r.app.init_resource::<Paused>().init_resource::<PokerAid>().insert_resource(State::new(PlayState::Playing)).add_message::<OpenPoker>();
        let world = r.app.world_mut();
        world.write_message(OpenPoker { casino: Casino::Tops, table: Some(FormId(SHARED)) });
        world.run_system_once(open).unwrap();
        world.resource_mut::<Tables>().actions_in = stale;
        r.frame();
        assert!(r.s().watching() && r.s().cues.is_empty());
        assert_eq!((r.s().hands, r.s().stack_on_leaving()), (0, BUY_IN));
        r.frame(); // Now the waiting list names us. The same hand is public.
        assert!(r.s().watching() && r.s().table.seats.iter().all(|s| s.hole.is_empty()));
        assert_eq!(r.s().table.hand, 1);
        assert_eq!(r.cash_out(), paid);
    }

    fn press_key_a(session: Session) -> Session {
        let mut app = App::new();
        let mut keys_input = ButtonInput::<KeyCode>::default();
        keys_input.press(KeyCode::KeyA);
        app.add_plugins(MinimalPlugins)
            .init_resource::<nvf_play::pause::PlayClock>()
            .init_resource::<PokerNet>()
            .insert_resource(keys_input)
            .insert_resource(PokerScreen(Some(session)))
            .add_message::<PokerInput>()
            .add_systems(Update, (keys, apply).chain());
        app.update();
        app.world_mut().resource_mut::<PokerScreen>().0.take().unwrap()
    }

    #[test]
    fn key_a_all_in_respects_closed_raise_rights() {
        let mut s = test_session(&[200, 200, 35]);
        s.table.act(PLAYER, Action::Raise(30)).unwrap();
        s.table.act(1, Action::Call).unwrap();
        s.table.act(2, Action::AllIn).unwrap();
        assert_eq!(s.table.to_act, Some(PLAYER));
        assert_eq!(s.table.legal(PLAYER), fnv_game::poker::Legal { to_call: 5, raise: None });

        let choices = screen::choices(&s);
        assert!(choices.iter().any(|(label, cmd, on)| *cmd == PokerInput::AllIn && !on && label.contains("ALL IN")));

        let after = press_key_a(s);
        assert_eq!(after.table.seats[PLAYER].bet, 35);
        assert_eq!(after.table.seats[PLAYER].stack, 165);
        assert!(!after.table.seats[PLAYER].all_in);
        assert_eq!(after.table.current_bet, 35);
    }

    #[test]
    fn key_a_all_in_allows_true_short_call_and_open_raise() {
        // True short all-in call when stack <= owed.
        let mut short_call = test_session(&[25, 200, 200]);
        short_call.table.act(PLAYER, Action::Call).unwrap();
        short_call.table.act(1, Action::Call).unwrap();
        short_call.table.act(2, Action::Raise(50)).unwrap();
        assert_eq!(short_call.table.to_act, Some(PLAYER));
        assert_eq!(short_call.table.legal(PLAYER), fnv_game::poker::Legal { to_call: 15, raise: None });
        assert!(screen::choices(&short_call).iter().any(|(_, cmd, on)| *cmd == PokerInput::AllIn && *on));

        let after_short = press_key_a(short_call);
        assert!(after_short.table.seats[PLAYER].all_in);
        assert_eq!(after_short.table.seats[PLAYER].stack, 0);
        assert_eq!(after_short.table.seats[PLAYER].bet, 25);
        assert_eq!(after_short.table.current_bet, 50);

        // Open raise rights still allow full AllIn raise.
        let open_raise = test_session(&[200, 200, 200]);
        assert!(screen::choices(&open_raise).iter().any(|(_, cmd, on)| *cmd == PokerInput::AllIn && *on));
        let after_open = press_key_a(open_raise);
        assert!(after_open.table.seats[PLAYER].all_in);
        assert_eq!(after_open.table.seats[PLAYER].stack, 0);
        assert_eq!(after_open.table.seats[PLAYER].bet, 200);
        assert_eq!(after_open.table.current_bet, 200);
    }
}
