//! Blackjack at the casinos' tables (docs/spec-notes/blackjack.md): a table's script calls
//! ShowBlackJackMenuParams (`fnv_game::blackjack::BlackjackRequest`) and the menu opens
//! when the player carries the casino's chips and is not banned there; else a corner
//! message says why. The rules are `fnv_game::blackjack`; the table, its cards and the bet's
//! chips are the game's models, drawn by the engine (nvforever `blackjack_view.rs`) into
//! [`BlackjackView`], which `screen` shows behind the menu's text.
//!
//! - The bet is taken from the chips as the cards are dealt (and again for a double or a
//!   split); what a hand wins comes back as it is settled. The round's net goes to the
//!   player's earnings at the casino (`fnv_game::blackjack::add_earnings`), which set the
//!   winnings level the casino's scripts read; at the max winnings the player is banned
//!   and the menu closes after the round.
//! - The cards come out one after another as the models' sequences deal them
//!   ([`DEAL_GAP`]); the buttons wait until they are down.
//! - The first time, the help message `HelpBlackjack` comes up over the menu, as
//!   lockpicking's (`nvf_play::lockpick::help`).
//! - It is a `PlayState::Menu`: the world and the game clock stand still.
//! - In a co-op session the menu is at a table the host's game keeps for every player at
//!   it (docs/spec-notes/coop-shared-tables.md, `crate::coop_tables::blackjack`): the
//!   player watches the table, sits between hands, and is dealt in when anyone at the
//!   table starts a hand; the host draws every card and each game plays its own seat from
//!   the cards told ([`follow`]), with its own chips ([`Coop`]).
//!
//! Keys [documented: menus\black_jack_menu.xml `_PCButton_*`]: F Hit; W Double Down (Deal
//! between rounds); E Split (Increase Bet); Q Switch Hands (Decrease Bet); S Surrender
//! (Max Bet); R Stay (Exit Game). Esc leaves between rounds [design]. The buttons can be
//! clicked.
//!
//! Test aid `NVF_PLAY_TEST_BLACKJACK=<seconds>:<step>[,…]`: `seed:<n>` (before `open`),
//! `chips:<casino hex>:<n>` (the player carries that many of the casino's chips),
//! `earnings:<casino hex>:<n>`, `open:<casino hex>[:<min>:<max>]` (as the tables' script
//! does), `stack:<card>-<card>-…` (the next cards out of the shoe, e.g. `Ah-9c-Kd-7s`),
//! `bet:<n>`, `join` (at a shared table), `deal`, `hit`, `stay`, `double`, `split`, `switch`, `surrender`, `up`,
//! `down`, `max`, `help` (closes the help box), `auto` (rounds play by themselves: deal,
//! hit under 17, stay), `exit`. At exit, when the menu was asked for: "blackjack
//! summary: …".

pub mod screen;

use nvf_play::casino_speed::CasinoSpeed;
use crate::coop_tables::blackjack::{BlackjackNet, Intent, Why};
use crate::coop_tables::Tables;
use nvf_play::lockpick::Help;
use nvf_play::pause::{AidTime, Paused};
use nvf_play::script::{with_world, ScriptState};
use nvf_play::sim::SimState;
use crate::flourish::{Flourish, Highlight};
use nvf_play::ui_sounds::{UiEvent, UiMenu, UiSound, UiSoundRated};
use nvf_play::PlayState;
use nvf_play::PlaySet;
use bevy::prelude::*;
use nvf_play::ui_pointer::PointerState;
use fnv_game::blackjack::shared::{apply_step, Mode, Step, View};
use fnv_game::blackjack::{self as rules, Action, BlackjackRequest, CasinoDef, Card, Closed, Event, Outcome, Phase, Refusal, Rules, Seat, Table};
use fnv_sim::FormId;
use fnv_util::words::{tr, trf};
use rand_chacha::ChaCha8Rng;
use rand_core::SeedableRng;

/// The menu's code to scripts (blackjack.md §1).
pub const MENU_BLACKJACK: u16 = rules::MENU_CODE;
/// Seconds between one card and the next leaving the shoe [design: the models' deal
/// sequences take 0.63 s; the next starts before one lands].
pub const DEAL_GAP: f32 = 0.45;
/// A deal sequence's length, and the discard's [observed: the models' text keys].
pub const CARD_SECONDS: f32 = 0.633;
pub const DISCARD_SECONDS: f32 = 1.3;
/// The dealer's hole card turning over in place (`Dealer_Reveal`, played in this time by
/// the view), then the pause before the dealer draws or the result shows [design: a 0.25 to 0.4 s flip, then 0.5 to 0.8 s].
pub const REVEAL_SECONDS: f32 = 0.35;
pub const REVEAL_PAUSE: f32 = 0.65;
/// Seconds the shuffle takes before the deal [design].
pub const SHUFFLE_SECONDS: f32 = 1.0;
/// Seconds the table stays after the round that banned the player [design].
pub const END_SECONDS: f32 = 3.0;
/// Seconds the menu takes to fade as it closes.
pub const LEAVE_SECONDS: f32 = 0.5;
/// Seconds the buttons wait for the host's answer to a choice at a shared table, then come
/// back [design: a host that never answers must not freeze the menu].
pub const ASK_SECONDS: f32 = 2.5;
/// Seconds a shared table's menu waits for the host's first word before it gives up
/// [design].
pub const TABLE_WAIT_SECONDS: f32 = 10.0;

/// Ask for the menu (the script function, the test aid).
#[derive(Message, Clone, Copy, Debug)]
pub struct OpenBlackjack(pub BlackjackRequest);

/// The table's picture, drawn by the engine while the menu is open.
#[derive(Resource, Clone, Debug)]
pub struct BlackjackView {
    /// The picture of the table drawn alone; `None` when the game's own camera shows the
    /// table where it stands in the world (the room is the backdrop).
    pub image: Option<Handle<Image>>,
}

#[derive(Resource, Default)]
pub struct BlackjackScreen(pub Option<Session>);

/// A card as the table shows it: whose, its place in that hand, and when its deal
/// sequence started (aid seconds). Hand 1 is the split hand (the `Hand2` model).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub seat: Seat,
    pub index: usize,
    pub card: Card,
    pub since: f32,
}

pub struct Session {
    pub casino: FormId,
    pub def: CasinoDef,
    pub chip: FormId,
    /// The chip item's name ("Gomorrah Chip").
    pub chip_name: String,
    pub table: Table,
    pub bet: u32,
    /// The casino's chips the player carries now (the bets on the table taken out).
    pub chips: u32,
    pub earnings: i64,
    pub max_winnings: u32,
    pub status: Option<String>,
    pub help: Option<Help>,
    pub opened: f32,
    /// The cards on the table, in the order they were dealt.
    pub shown: Vec<Shown>,
    /// When the hole card was turned over.
    pub reveal: Option<f32>,
    /// When the last round's cards started to be swept away (they are gone after
    /// [`DISCARD_SECONDS`]).
    pub discard: Option<(f32, Vec<Shown>)>,
    /// When the settled round's cards are swept off (aid seconds).
    pub collect_at: Option<f32>,
    /// The buttons wait until then (aid seconds): the cards are still coming.
    pub busy_until: f32,
    /// The round's result line, shown from then.
    pending: Option<(f32, String)>,
    /// Sounds to play when their time comes.
    sounds: Vec<(f32, UiEvent)>,
    /// Hands won to show as highlights when their time comes: whether it was a blackjack.
    wins: Vec<(f32, bool)>,
    /// The round took the earnings to the max: the menu closes then.
    pub banned_at: Option<f32>,
    pub leaving: Option<(f32, &'static str)>,
    /// The test aid plays by itself.
    auto: bool,
    /// Asked to leave during a round: the menu leaves once it is over.
    leave_after: bool,
    /// Exit pressed in a hand was told to the host at once (the seat goes with the hand).
    leave_told: bool,
    /// What the last round paid back (from when, how many chips): on the table at the
    /// seat until the next bet is set.
    pub paid: Option<(f32, u32)>,
    /// The table in the world the menu is at (`crate::roulette::world_table`): the menu's
    /// table and camera stand where it does, the room around it the backdrop (nvforever
    /// `blackjack_view.rs`).
    pub table_ref: Option<FormId>,
    /// At a table the host's game keeps for every player at it (co-op), else `None`.
    pub coop: Option<Coop>,
    /// This player's Casino Speed tweak, read as the menu opened: it scales the cards' and
    /// the dealer's pacing on this screen only (the cards, rounds and wire are unchanged).
    pub speed: CasinoSpeed,
}

/// A session at a shared table: what the host last told, and how much of this seat's round
/// this game has followed.
pub struct Coop {
    /// The table (its reference in the world).
    pub table: u32,
    /// This player in the session.
    pub me: u8,
    pub view: Option<View>,
    /// The players' names, as the session knows them.
    pub names: Vec<(u8, String)>,
    /// The round whose steps of this seat were played, and how many of them.
    round: u32,
    applied: usize,
    /// Asked of the host at this time (aid seconds): the buttons wait for its answer.
    asked: Option<f32>,
    /// The host has dealt this seat a hand that waits for this screen to finish the last
    /// one ([`follow`]): it is played before the player can be gone.
    held: bool,
}

impl Coop {
    pub fn new(table: u32, me: u8) -> Coop {
        Coop { table, me, view: None, names: Vec::new(), round: 0, applied: 0, asked: None, held: false }
    }

    /// Whether `tells`, not followed yet, deal this seat a further hand.
    fn dealt_in(&self, tells: &[View]) -> bool {
        tells.iter().any(|v| v.round != self.round && v.seat(self.me).is_some_and(|s| !s.steps.is_empty()))
    }

    fn show_roster(&mut self, view: &View, tables: Option<&Tables>) {
        if self.view.as_ref() != Some(view) {
            self.view = Some(view.clone());
            self.asked = None;
            if let Some(t) = tables {
                self.names = t.names.keys().map(|&p| (p, t.name(p))).collect();
            }
        }
    }

    /// This player's place at the table, as told.
    pub fn mode(&self) -> Option<Mode> {
        self.view.as_ref()?.seat(self.me).map(|s| s.mode)
    }

    /// A hand is under way at the table.
    pub fn hand_on(&self) -> bool {
        self.view.as_ref().is_some_and(|v| v.phase == Phase::Playing)
    }

    fn name(&self, player: u8) -> String {
        self.names.iter().find(|(p, _)| *p == player).map_or_else(|| trf("Player {n}", &[("n", &(player + 1))]), |(_, n)| n.clone())
    }
}

/// Seconds the chips a round paid stay before the buttons come back [design].
pub const PAID_SECONDS: f32 = 1.2;
/// Seconds a settled round's cards stay to be read before they are swept off; the chips
/// stay until the next bet [design].
pub const COLLECT_SECONDS: f32 = 1.5;

/// The cards on the table swept off from `now` (none when there are none).
fn sweep(shown: &mut Vec<Shown>, discard: &mut Option<(f32, Vec<Shown>)>, now: f32) -> bool {
    if shown.is_empty() {
        return false;
    }
    *discard = Some((now, std::mem::take(shown)));
    true
}

/// When a new deal's first card may leave the shoe: after the cards being swept off are
/// gone (they are the same cards of the models).
fn after_discard(discard: &Option<(f32, Vec<Shown>)>, t: f32, speed: CasinoSpeed) -> f32 {
    discard.as_ref().map_or(t, |(d, _)| t.max(d + speed.scale(DISCARD_SECONDS)))
}

impl Session {
    /// The menu's buttons wait for the cards.
    pub fn busy(&self, now: f32) -> bool {
        now < self.busy_until || self.help.is_some() || self.leaving.is_some() || self.banned_at.is_some() || self.coop.as_ref().is_some_and(|c| c.asked.is_some_and(|t| now - t < ASK_SECONDS))
    }

    /// At a shared table with no hand of this player's under way, one may start (or sit
    /// for) now: the table between hands, and the host has told it.
    pub fn between_hands(&self) -> bool {
        self.coop.as_ref().is_some_and(|c| c.view.is_some() && !c.held && !c.hand_on()) && self.table.phase != Phase::Playing
    }

    pub fn betting(&self) -> bool {
        self.table.phase != Phase::Playing
    }

    /// Whether the player can get up now: no hand under way, none dealt and waiting for
    /// this screen ([`Coop::held`]), the cards down.
    fn may_leave(&self, now: f32) -> bool {
        self.betting() && now >= self.busy_until && !self.coop.as_ref().is_some_and(|c| c.held)
    }

    /// The chips on the table at this player's seat now: the bet being set, the hands'
    /// stakes, then what the round paid back.
    pub fn chips_shown(&self, now: f32) -> u32 {
        if !self.betting() {
            return self.table.staked();
        }
        match self.paid {
            Some((t, _)) if now < t => self.table.staked(),
            Some((_, n)) => n,
            None => self.bet,
        }
    }

    /// How much of the menu is drawn: 1, down to 0 as it leaves.
    pub fn fade(&self, now: f32) -> f32 {
        self.leaving.map_or(1.0, |(since, _)| (1.0 - (now - since) / LEAVE_SECONDS).clamp(0.0, 1.0))
    }

    fn begin_leaving(&mut self, now: f32, why: &'static str) {
        if self.leaving.is_none() {
            info!("blackjack: leaving ({why})");
            self.leaving = Some((now, why));
            self.help = None;
        }
    }

    /// The choices of the six buttons now, top to bottom (blackjack.md §5): the label,
    /// the key and the command; `None` for a button not drawn.
    pub fn buttons(&self) -> [Option<(&'static str, String, BlackjackInput)>; 6] {
        let h = |k: KeyCode| nvf_play::pad::hint(&[k], nvf_play::pad::at_menu(fnv_game::blackjack::MENU_CODE));
        if let Some(c) = &self.coop {
            // At a shared table the buttons depend on where this player is in it.
            if self.table.phase != Phase::Playing && !self.between_hands() {
                // Watching a hand, or the host has not told the table yet: only leaving.
                return [None, None, None, None, None, Some((tr("Exit Game"), h(KeyCode::KeyR), BlackjackInput::Exit))];
            }
            if self.table.phase == Phase::Playing && self.table.waiting {
                return [None, None, None, None, None, Some((tr("Exit Game"), h(KeyCode::KeyR), BlackjackInput::Exit))];
            }
            if self.betting() {
                return [
                    (c.mode() != Some(Mode::Seated)).then(|| (tr("Join"), h(KeyCode::KeyF), BlackjackInput::Join)),
                    Some((tr("Deal"), h(KeyCode::KeyW), BlackjackInput::Deal)),
                    Some((tr("Increase Bet"), h(KeyCode::KeyE), BlackjackInput::Bet { up: true })),
                    Some((tr("Decrease Bet"), h(KeyCode::KeyQ), BlackjackInput::Bet { up: false })),
                    Some((tr("Max Bet"), h(KeyCode::KeyS), BlackjackInput::MaxBet)),
                    Some((tr("Exit Game"), h(KeyCode::KeyR), BlackjackInput::Exit)),
                ];
            }
        }
        if self.betting() {
            [
                None,
                Some((tr("Deal"), h(KeyCode::KeyW), BlackjackInput::Deal)),
                Some((tr("Increase Bet"), h(KeyCode::KeyE), BlackjackInput::Bet { up: true })),
                Some((tr("Decrease Bet"), h(KeyCode::KeyQ), BlackjackInput::Bet { up: false })),
                Some((tr("Max Bet"), h(KeyCode::KeyS), BlackjackInput::MaxBet)),
                Some((tr("Exit Game"), h(KeyCode::KeyR), BlackjackInput::Exit)),
            ]
        } else {
            let l = self.table.legal(self.chips);
            let b = |on: bool, label, key, a| on.then_some((label, key, BlackjackInput::Play(a)));
            [
                b(l.hit, tr("Hit"), h(KeyCode::KeyF), Action::Hit),
                b(l.double, tr("Double Down"), h(KeyCode::KeyW), Action::Double),
                b(l.split, tr("Split"), h(KeyCode::KeyE), Action::Split),
                b(l.switch, tr("Switch Hands"), h(KeyCode::KeyQ), Action::Switch),
                b(l.surrender, tr("Surrender"), h(KeyCode::KeyS), Action::Surrender),
                b(l.stay, tr("Stay"), h(KeyCode::KeyR), Action::Stay),
            ]
        }
    }

    /// The lines of the table's panel at a shared table: the dealer, then every player at
    /// the table with its bet, cards and chips (the live view a watcher has).
    pub fn table_lines(&self) -> Vec<String> {
        let Some(c) = &self.coop else { return Vec::new() };
        let Some(v) = &c.view else { return Vec::new() };
        let mut lines = Vec::new();
        if !v.dealer.is_empty() {
            let shown = if v.hole_shown || v.phase != Phase::Playing { v.dealer.len() } else { 1 };
            let mut cards: Vec<String> = v.dealer.iter().take(shown).map(|c| c.short()).collect();
            if shown < v.dealer.len() {
                cards.push("##".into());
            }
            lines.push(trf("Dealer: {cards}", &[("cards", &cards.join(" "))]));
        }
        for seat in &v.seats {
            let name = if seat.player == c.me { tr("You").to_string() } else { c.name(seat.player) };
            if seat.steps.is_empty() {
                lines.push(match seat.mode {
                    Mode::Seated => trf("{name}: sits, bet {bet}, chips {chips}", &[("name", &name), ("bet", &seat.bet), ("chips", &seat.chips)]),
                    _ => trf("{name}: watching", &[("name", &name)]),
                });
                continue;
            }
            let t = seat.table(v.rules);
            let hands: Vec<String> = t
                .hands
                .iter()
                .map(|h| {
                    let cards: Vec<String> = h.cards.iter().map(|c| c.short()).collect();
                    let word = h.outcome.map(|o| format!(" {}", outcome_word(o))).unwrap_or_default();
                    format!("{} ({}){word}", cards.join(" "), h.total().0)
                })
                .collect();
            lines.push(trf("{name}: bet {bet}, {hands}, chips {chips}", &[("name", &name), ("bet", &t.staked()), ("hands", &hands.join(" | ")), ("chips", &seat.chips)]));
        }
        lines
    }

    /// The third row's title, with the casino's name as its record has it: "Won at
    /// Gommorah:" (NVForever's own words [design, #4495]).
    pub fn earnings_title(&self) -> String {
        trf("Won at {casino}:", &[("casino", &self.def.name)])
    }
}

/// A command for the open menu.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub enum BlackjackInput {
    Deal,
    Bet { up: bool },
    MaxBet,
    SetBet(u32),
    /// Sit at a shared table for the next hand.
    Join,
    Play(Action),
    CloseHelp,
    Exit,
}

#[derive(Resource, Default, Debug)]
struct BlackjackStats {
    asked: u32,
    opened: u32,
    refused: u32,
    rounds: u32,
    won: u32,
    lost: u32,
    pushed: u32,
    naturals: u32,
    net: i64,
    banned: u32,
}

/// `NVF_PLAY_TEST_BLACKJACK`.
#[derive(Resource, Default)]
struct BlackjackAid {
    steps: Vec<(f32, AidStep)>,
    seed: Option<u64>,
    /// Cards stacked before the menu opened, for its first deal.
    stack: Vec<Card>,
}

#[derive(Debug, Clone, PartialEq)]
enum AidStep {
    Seed(u64),
    Chips(u32, u32),
    Earnings(u32, i64),
    Open(BlackjackRequest),
    Stack(Vec<Card>),
    Auto,
    Input(BlackjackInput),
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

fn parse_aid(v: &str) -> Result<Vec<(f32, AidStep)>, String> {
    nvf_play::timed(v)?
        .into_iter()
        .map(|(t, what)| {
            let (op, arg) = what.split_once(':').unwrap_or((what, ""));
            let parts: Vec<&str> = arg.split(':').collect();
            let bad = || format!("{what:?}: expected seed:<n>, chips:<casino>:<n>, earnings:<casino>:<n>, open:<casino>[:<min>:<max>], stack:<cards>, bet:<n>, join, deal, hit, stay, double, split, switch, surrender, up, down, max, help, auto or exit");
            let num = |s: Option<&&str>| s.and_then(|s| s.trim().parse::<i64>().ok()).ok_or_else(bad);
            let step = match op {
                "seed" => AidStep::Seed(num(parts.first())? as u64),
                "chips" => AidStep::Chips(parts.first().and_then(|s| hex(s)).ok_or_else(bad)?, num(parts.get(1))?.max(0) as u32),
                "earnings" => AidStep::Earnings(parts.first().and_then(|s| hex(s)).ok_or_else(bad)?, num(parts.get(1))?),
                "open" => {
                    let casino = FormId(parts.first().and_then(|s| hex(s)).ok_or_else(bad)?);
                    let (min_bet, max_bet) = if parts.len() >= 3 { (num(parts.get(1))? as u32, num(parts.get(2))? as u32) } else { (1, 200) };
                    AidStep::Open(BlackjackRequest { casino, min_bet, max_bet, max_winnings: 0, table: None })
                }
                "stack" => AidStep::Stack(arg.split('-').map(|c| Card::parse(c.trim()).ok_or_else(bad)).collect::<Result<_, _>>()?),
                "bet" => AidStep::Input(BlackjackInput::SetBet(num(parts.first())?.max(0) as u32)),
                "deal" => AidStep::Input(BlackjackInput::Deal),
                "join" => AidStep::Input(BlackjackInput::Join),
                "hit" => AidStep::Input(BlackjackInput::Play(Action::Hit)),
                "stay" => AidStep::Input(BlackjackInput::Play(Action::Stay)),
                "double" => AidStep::Input(BlackjackInput::Play(Action::Double)),
                "split" => AidStep::Input(BlackjackInput::Play(Action::Split)),
                "switch" => AidStep::Input(BlackjackInput::Play(Action::Switch)),
                "surrender" => AidStep::Input(BlackjackInput::Play(Action::Surrender)),
                "up" => AidStep::Input(BlackjackInput::Bet { up: true }),
                "down" => AidStep::Input(BlackjackInput::Bet { up: false }),
                "max" => AidStep::Input(BlackjackInput::MaxBet),
                "help" => AidStep::Input(BlackjackInput::CloseHelp),
                "auto" => AidStep::Auto,
                "exit" => AidStep::Input(BlackjackInput::Exit),
                _ => return Err(bad()),
            };
            Ok((t, step))
        })
        .collect()
}

pub struct BlackjackPlugin;

impl Plugin for BlackjackPlugin {
    fn build(&self, app: &mut App) {
        let steps = match std::env::var("NVF_PLAY_TEST_BLACKJACK").map(|v| parse_aid(&v)) {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                warn!("NVF_PLAY_TEST_BLACKJACK: {e}");
                Vec::new()
            }
            Err(_) => Vec::new(),
        };
        app.init_resource::<BlackjackScreen>()
            .init_resource::<BlackjackNet>()
            .init_resource::<Tables>()
            .init_resource::<BlackjackStats>()
            .insert_resource(BlackjackAid { steps, ..default() })
            .add_message::<OpenBlackjack>()
            .add_message::<BlackjackInput>()
            .add_systems(
                Update,
                (crate::coop_tables::blackjack::pump, run_aid, scripts_open, open, (keys, buttons, auto_play, follow, apply, step).chain().run_if(in_state(PlayState::Menu)), screen::draw, screen::fade)
                    .chain()
                    .after(nvf_play::menu::open_menus)
                    .in_set(PlaySet::Ui),
            )
            .add_systems(OnExit(PlayState::Menu), close)
            .add_systems(Last, report);
    }
}

#[allow(clippy::too_many_arguments)]
fn run_aid(
    time: AidTime,
    mut aid: ResMut<BlackjackAid>,
    mut open: MessageWriter<OpenBlackjack>,
    mut input: MessageWriter<BlackjackInput>,
    mut screen: ResMut<BlackjackScreen>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    mut net: ResMut<BlackjackNet>,
) {
    if aid.steps.is_empty() {
        return;
    }
    let Some(now) = time.world_secs() else { return };
    let mut due: Vec<(f32, AidStep)> = aid.steps.iter().filter(|(t, _)| *t <= now).cloned().collect();
    due.sort_by(|a, b| a.0.total_cmp(&b.0));
    aid.steps.retain(|(t, _)| *t > now);
    for (_, step) in due {
        info!("test aid NVF_PLAY_TEST_BLACKJACK: {step:?}");
        match step {
            AidStep::Seed(s) => aid.seed = Some(s),
            AidStep::Chips(casino, n) => {
                let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { continue };
                let Some(chip) = fnv_game::casino::chip(&rt.game, FormId(casino)) else {
                    warn!("blackjack: {casino:08X} is not a casino with a chip");
                    continue;
                };
                with_world(rt, &mut sim, |rt| {
                    let have = rt.game.world.item_count(FormId::PLAYER_REF, chip).unwrap_or(0);
                    let n = n as i32;
                    if n > have {
                        let _ = rt.game.world.add_item(FormId::PLAYER_REF, chip, n - have);
                    } else if n < have {
                        let _ = rt.game.world.remove_item(FormId::PLAYER_REF, chip, have - n);
                    }
                });
                info!("blackjack: the player carries {n} of {chip}");
            }
            AidStep::Earnings(casino, n) => {
                let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { continue };
                rt.game.player.casino_earnings.insert(FormId(casino), n);
            }
            AidStep::Open(r) => {
                open.write(OpenBlackjack(r));
            }
            AidStep::Stack(cards) => match screen.0.as_mut() {
                // At a shared table the host's shoe gives the cards (the test aid works
                // on the table this game keeps when it hosts).
                Some(s) if s.coop.is_some() => {
                    let table = s.coop.as_ref().map_or(0, |c| c.table);
                    net.host.stack(table, &cards);
                }
                Some(s) => s.table.stack(&cards),
                None => aid.stack.extend(cards),
            },
            AidStep::Auto => {
                if let Some(s) = screen.0.as_mut() {
                    s.auto = true;
                }
            }
            AidStep::Input(i) => {
                input.write(i);
            }
        }
    }
}

/// The menus scripts asked for (ShowBlackJackMenuParams), opened while playing.
/// A poker table's (`crate::poker_tables`: a blackjack table's script) opens poker.
fn scripts_open(script: Option<ResMut<ScriptState>>, state: Res<State<PlayState>>, mut open: MessageWriter<OpenBlackjack>, mut poker: MessageWriter<crate::poker::OpenPoker>, sim: Option<Res<SimState>>) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    if rt.game.blackjack_requests.is_empty() || *state.get() != PlayState::Playing {
        return;
    }
    if let Some(r) = rt.game.blackjack_requests.pop() {
        match r.table.zip(sim.as_deref()).and_then(|(t, sim)| crate::poker_tables::casino_of(sim, t)) {
            Some(casino) => {
                info!("blackjack: {:?} is a poker table: poker at {}", r.table, casino.title());
                poker.write(crate::poker::OpenPoker { casino, table: r.table });
            }
            None => {
                open.write(OpenBlackjack(r));
            }
        }
    }
    rt.game.blackjack_requests.clear();
}

/// A seed: different every time unless the test aid gives one.
fn seed(casino: FormId, now: f32) -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ ((casino.0 as u64) << 24) ^ now.to_bits() as u64
}

/// The line shown when the menu does not open [hypothesis: the words are NVForever's],
/// in the chosen language (`lang/*.toml`, #3146).
pub fn refusal_line(r: Closed, casino: &str, chip: &str) -> String {
    match r {
        Closed::NoCasino => tr("This table is closed.").into(),
        Closed::NoChips => trf("You need {chip}s to play here.", &[("chip", &chip)]),
        Closed::Banned => trf("You have been banned from gambling at {casino}.", &[("casino", &casino)]),
    }
}

#[allow(clippy::too_many_arguments)]
fn open(
    mut requests: MessageReader<OpenBlackjack>,
    state: Res<State<PlayState>>,
    mut next: ResMut<NextState<PlayState>>,
    mut screen: ResMut<BlackjackScreen>,
    paused: Res<Paused>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    mut aid: ResMut<BlackjackAid>,
    time: AidTime,
    (mut stats, mut corner, mut sounds, bindings): (ResMut<BlackjackStats>, Option<ResMut<nvf_play::corner_messages::CornerMessages>>, MessageWriter<UiSound>, Res<nvf_play::bindings::Bindings>),
    play: Option<Res<nvf_play::PlayWorld>>,
    (tables, mut net, tweaks): (Option<Res<Tables>>, ResMut<BlackjackNet>, Option<Res<nvf_play::tweaks::TweakSettings>>),
) {
    let Some(OpenBlackjack(r)) = requests.read().last().copied() else { return };
    stats.asked += 1;
    if *state.get() != PlayState::Playing || screen.0.is_some() || paused.0 {
        info!("blackjack: request for {} ignored, the player is not in the world", r.casino);
        return;
    }
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else {
        warn!("blackjack: scripts are not running; the table needs the game's rules");
        return;
    };
    let def = rt.game.data.casinos.get(&r.casino).cloned();
    let chip = fnv_game::casino::chip(&rt.game, r.casino);
    let chip_name = chip.and_then(|c| sim.name(c).map(std::borrow::Cow::into_owned)).unwrap_or_else(|| tr("chip").into());
    let max_winnings = if r.max_winnings > 0 { r.max_winnings } else { def.as_ref().map_or(0, |d| d.max_winnings) };
    let now = time.elapsed_secs();
    let (opening, chips) = with_world(rt, &mut sim, |rt| {
        let chips = chip.map_or(0, |c| rt.game.world.item_count(FormId::PLAYER_REF, c).unwrap_or(0).max(0) as u32);
        (rules::opening(&rt.game, r.casino, chips, max_winnings), chips)
    });
    let (Some(def), Some(chip)) = (def, chip) else {
        warn!("blackjack: {} is not a casino with a chip", r.casino);
        return;
    };
    // At a shared table a player without chips may still watch (joining needs them).
    let shared = Tables::in_session(tables.as_deref());
    let opening = match opening {
        Err(Closed::NoChips) if shared => Ok(()),
        o => o,
    };
    if let Err(why) = opening {
        stats.refused += 1;
        let line = refusal_line(why, &def.name, &chip_name);
        info!("blackjack: {} refused ({why:?}, {chips} chips): on screen: {line:?}", def.name);
        if let Some(c) = corner.as_deref_mut() {
            c.push(line.into());
        }
        sounds.write(UiSound { menu: UiMenu::Blackjack, event: UiEvent::Refused });
        return;
    }
    stats.opened += 1;
    let rng = ChaCha8Rng::seed_from_u64(aid.seed.unwrap_or_else(|| seed(r.casino, now)));
    let table_rules = Rules { min_bet: r.min_bet, max_bet: r.max_bet, payout: def.payout, stay_soft17: def.stay_soft17 };
    let mut table = Table::new(table_rules, def.decks, def.shuffle_share, rng);
    table.hold_dealer = shared;
    // The player's Luck (casino-luck.md §6); a shared table's dealer deals for every
    // seat, so it plays straight there.
    if !shared {
        table.luck = with_world(rt, &mut sim, |rt| fnv_game::casino::player_luck_level(&mut rt.game));
    }
    info!("blackjack: played at Luck {} (casino-luck.md)", table.luck);
    let casino_speed = tweaks.as_deref().map_or_else(CasinoSpeed::default, |t| t.casino_speed);
    table.stack(&std::mem::take(&mut aid.stack));
    let earnings = rt.game.player.casino_earnings.get(&r.casino).copied().unwrap_or(0);
    info!(
        "blackjack: open at {} ({}): bets {} to {}, {} decks shuffled at {:.0}%, blackjack pays {}, dealer {} soft 17; {chips} {chip_name}s, earnings {earnings} of {max_winnings}, casino speed {}",
        def.name,
        r.casino,
        r.min_bet,
        r.max_bet,
        def.decks,
        def.shuffle_share * 100.0,
        def.payout,
        if def.stay_soft17 { "stays on" } else { "hits" },
        casino_speed.name()
    );
    rt.game.open_menu(MENU_BLACKJACK);
    let help = rules::first_help(&mut rt.game).map(|(title, text)| Help::new(&rt.game, title, &text, &bindings));
    if let Some(h) = &help {
        info!("blackjack: help message {} {:?} shown (first use)", rules::HELP_MESSAGE, h.title);
    }
    let bet = table.clamp_bet(r.min_bet, chips);
    let table_ref = crate::roulette::world_table(&sim, play.as_deref(), r.table, def.table_model.as_deref(), "blackjack");
    let coop = shared.then(|| {
        let id = r.table.map_or(r.casino.0, |t| t.0);
        net.arrive(id, r.casino.0, r.min_bet, r.max_bet, chips);
        info!("blackjack: at the shared table {id:08X}: watching until joined or dealt in");
        let mut c = Coop::new(id, tables.as_deref().and_then(|t| t.me).unwrap_or(0));
        c.names = tables.as_deref().map(|t| t.names.keys().map(|&p| (p, t.name(p))).collect()).unwrap_or_default();
        c
    });
    match table_ref {
        Some(t) => info!("blackjack: at the table {t} in the world (asked by {:?})", r.table),
        None => info!("blackjack: no blackjack table near in the world; the menu draws its table alone"),
    }
    let watch_line = (shared && chips == 0).then(|| refusal_line(Closed::NoChips, &def.name, &chip_name));
    screen.0 = Some(Session {
        casino: r.casino,
        def,
        chip,
        chip_name,
        table,
        bet,
        chips,
        earnings,
        max_winnings,
        status: watch_line,
        help,
        opened: now,
        shown: Vec::new(),
        reveal: None,
        discard: None,
        collect_at: None,
        busy_until: now,
        pending: None,
        sounds: Vec::new(),
        wins: Vec::new(),
        banned_at: None,
        leaving: None,
        auto: false,
        leave_after: false,
        leave_told: false,
        paid: None,
        table_ref,
        coop,
        speed: casino_speed,
    });
    sounds.write(UiSound { menu: UiMenu::Blackjack, event: UiEvent::Opened });
    next.set(PlayState::Menu);
}

/// The keys [documented: the menu file's `_PCButton_*`].
fn keys(keys: nvf_play::pad::ActionButtons<KeyCode>, screen: Res<BlackjackScreen>, time: AidTime, mut out: MessageWriter<BlackjackInput>) {
    let keys = keys.snapshot();
    let Some(s) = screen.0.as_ref() else { return };
    if s.leaving.is_some() {
        return;
    }
    if s.help.is_some() {
        if keys.any_just_pressed([KeyCode::KeyE, KeyCode::Escape, KeyCode::Tab, KeyCode::Enter]) {
            out.write(BlackjackInput::CloseHelp);
        }
        return;
    }
    if s.busy(time.elapsed_secs()) {
        return;
    }
    let pressed = [KeyCode::KeyF, KeyCode::KeyW, KeyCode::KeyE, KeyCode::KeyQ, KeyCode::KeyS, KeyCode::KeyR];
    let buttons = s.buttons();
    for (key, b) in pressed.iter().zip(buttons) {
        if let (true, Some((_, _, cmd))) = (keys.just_pressed(*key), b) {
            out.write(cmd);
        }
    }
    if s.betting() && keys.any_just_pressed([KeyCode::Escape, KeyCode::Tab]) {
        out.write(BlackjackInput::Exit);
    }
}

/// A clicked button: the menu's own, or the help box's Close.
type Clicked<'a> = (&'a PointerState, AnyOf<(&'a screen::BlackjackButton, &'a nvf_play::lockpick::screen::LockButton)>);

fn buttons(screen: Res<BlackjackScreen>, pressed: Query<Clicked, Changed<PointerState>>, mut out: MessageWriter<BlackjackInput>) {
    if screen.0.is_none() {
        return;
    }
    for (i, (b, help)) in &pressed {
        if *i != PointerState::Pressed {
            continue;
        }
        if let Some(b) = b {
            out.write(b.0);
        }
        // The help box's Close (drawn by the lockpicking menu's help).
        if help.is_some_and(|h| h.0 == nvf_play::lockpick::LockpickInput::CloseHelp) {
            out.write(BlackjackInput::CloseHelp);
        }
    }
}

/// The test aid's `auto`: rounds play by themselves (deal, hit under 17, stay) [design].
fn auto_play(screen: Res<BlackjackScreen>, time: AidTime, mut out: MessageWriter<BlackjackInput>) {
    let Some(s) = screen.0.as_ref().filter(|s| s.auto) else { return };
    if s.busy(time.elapsed_secs()) {
        return;
    }
    // At a shared table: nothing to do while watching a hand or waiting for the others.
    if s.coop.is_some() && s.table.phase != Phase::Playing && !s.between_hands() {
        return;
    }
    if s.table.waiting {
        return;
    }
    let cmd = if s.betting() {
        if s.leave_after {
            return;
        }
        if s.chips < s.table.rules.min_bet {
            BlackjackInput::Exit
        } else {
            BlackjackInput::Deal
        }
    } else {
        let h = &s.table.hands[s.table.active];
        BlackjackInput::Play(if h.total().0 < 17 && s.table.legal(s.chips).hit { Action::Hit } else { Action::Stay })
    };
    out.write(cmd);
}

/// What a hand's outcome is called on the screen [hypothesis: the words are NVForever's].
pub fn outcome_word(o: Outcome) -> &'static str {
    match o {
        Outcome::Blackjack => tr("Blackjack"),
        Outcome::Win => tr("You win"),
        Outcome::Push => tr("Push"),
        Outcome::Lose => tr("Dealer wins"),
        Outcome::Bust => tr("Bust"),
        Outcome::Surrendered => tr("Surrendered"),
    }
}

/// The result line of a round [hypothesis: the words are NVForever's].
pub fn result_line(outcomes: &[(Outcome, u32)], dealer: u32, net: i64) -> String {
    let parts: Vec<&str> = outcomes.iter().map(|(o, _)| outcome_word(*o)).collect();
    let net = match net {
        n if n > 0 => format!("+{n}"),
        n => n.to_string(),
    };
    let dealer = if dealer > 21 { tr("Dealer busts").to_string() } else { trf("Dealer has {dealer}", &[("dealer", &dealer)]) };
    format!("{}. {dealer}. {net}", parts.join(" / "))
}

#[allow(clippy::too_many_arguments)]
fn apply(
    mut input: MessageReader<BlackjackInput>,
    mut screen: ResMut<BlackjackScreen>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    time: AidTime,
    mut stats: ResMut<BlackjackStats>,
    mut sounds: MessageWriter<UiSound>,
    mut net: ResMut<BlackjackNet>,
) {
    let now = time.elapsed_secs();
    for &cmd in input.read() {
        let Some(s) = screen.0.as_mut() else { return };
        match cmd {
            BlackjackInput::CloseHelp => {
                if s.help.take().is_some() {
                    info!("blackjack: help message closed");
                }
                continue;
            }
            _ if s.leaving.is_some() || s.help.is_some() || s.banned_at.is_some() => continue,
            BlackjackInput::Exit => {
                if s.may_leave(now) {
                    s.begin_leaving(now, "the player left");
                } else {
                    s.leave_after = true;
                }
                continue;
            }
            _ => {}
        }
        // At a shared table the host deals and plays the cards: this game asks, and plays
        // what it is told (`follow`).
        if s.coop.is_some() {
            coop_input(s, cmd, now, &mut net, &mut sounds);
            continue;
        }
        if matches!(cmd, BlackjackInput::Deal | BlackjackInput::Bet { .. } | BlackjackInput::MaxBet | BlackjackInput::SetBet(_)) && s.betting() && now >= s.busy_until {
            s.paid = None;
        }
        let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
        match cmd {
            BlackjackInput::Bet { up } if s.betting() => {
                let before = s.bet;
                s.bet = s.table.step_bet(s.bet, up, s.chips);
                if s.bet != before {
                    sounds.write(UiSound { menu: UiMenu::Blackjack, event: UiEvent::Value { up } });
                }
            }
            BlackjackInput::MaxBet if s.betting() => {
                let before = s.bet;
                s.bet = s.table.max_bet(s.chips);
                if s.bet != before {
                    sounds.write(UiSound { menu: UiMenu::Blackjack, event: UiEvent::Value { up: s.bet > before } });
                }
            }
            BlackjackInput::SetBet(b) if s.betting() => s.bet = s.table.clamp_bet(b, s.chips),
            BlackjackInput::Deal if s.betting() => {
                s.bet = s.table.clamp_bet(s.bet, s.chips);
                let bet = s.bet;
                let chips = s.chips;
                match s.table.deal(bet, chips) {
                    Ok(events) => dealt(s, events, bet, chips, now, &mut stats, rt, &mut sim),
                    Err(Refusal::Chips) => s.status = Some(trf("You don't have enough {chip}s.", &[("chip", &s.chip_name)])),
                    Err(e) => info!("blackjack: deal refused ({e:?})"),
                }
            }
            BlackjackInput::Play(a) if !s.betting() => {
                let free = s.chips;
                let bet = s.table.hands.get(s.table.active).map_or(0, |h| h.bet);
                match s.table.act(a, free) {
                    Ok(events) => {
                        if matches!(a, Action::Double | Action::Split) {
                            take_chips(rt, &mut sim, s, bet);
                        }
                        let hand = s.table.active;
                        info!("blackjack: {} (hand {})", a.name(), hand + 1);
                        let t = now.max(s.busy_until);
                        schedule(s, events, t, &mut stats, rt, &mut sim);
                    }
                    Err(e) => info!("blackjack: {} refused ({e:?})", a.name()),
                }
            }
            _ => {}
        }
    }
}

/// A round dealt (the single table's, or the shared table's as this seat is told it): last
/// round's cards swept off, the bet taken, the cards put on the table.
#[allow(clippy::too_many_arguments)]
fn dealt(s: &mut Session, events: Vec<Event>, bet: u32, chips: u32, now: f32, stats: &mut BlackjackStats, rt: &mut nvf_play::script::Runtime, sim: &mut SimState) {
    // Last round's cards are swept off first.
    let mut t = after_discard(&s.discard, now.max(s.busy_until), s.speed);
    s.collect_at = None;
    if sweep(&mut s.shown, &mut s.discard, now) {
        s.sounds.push((now, UiEvent::Collected { dealer: false }));
        s.sounds.push((now + s.speed.scale(0.3), UiEvent::Collected { dealer: true }));
        t = after_discard(&s.discard, t, s.speed);
    }
    s.reveal = None;
    s.status = None;
    take_chips(rt, sim, s, bet);
    rt.game.count_stat(fnv_game::misc_stats::BLACKJACK_GAMES_PLAYED, 1.0);
    stats.rounds += 1;
    info!("blackjack: round {}: bet {bet} of {chips} chips", s.table.rounds);
    schedule(s, events, t, stats, rt, sim);
}

/// A button pressed at a shared table: what to ask of the host (module notes).
fn coop_input(s: &mut Session, cmd: BlackjackInput, now: f32, net: &mut BlackjackNet, sounds: &mut MessageWriter<UiSound>) {
    let sitting = s.coop.as_ref().and_then(Coop::mode) == Some(Mode::Seated);
    let between = s.between_hands() && now >= s.busy_until;
    let ask = |s: &mut Session, net: &mut BlackjackNet, intent: Intent| {
        net.ask(intent);
        if let Some(c) = s.coop.as_mut() {
            c.asked = Some(now);
        }
    };
    match cmd {
        BlackjackInput::Bet { .. } | BlackjackInput::MaxBet | BlackjackInput::SetBet(_) if between => {
            let before = s.bet;
            s.bet = match cmd {
                BlackjackInput::Bet { up } => s.table.step_bet(s.bet, up, s.chips),
                BlackjackInput::MaxBet => s.table.max_bet(s.chips),
                BlackjackInput::SetBet(b) => s.table.clamp_bet(b, s.chips),
                _ => before,
            };
            if s.bet != before && !matches!(cmd, BlackjackInput::SetBet(_)) {
                sounds.write(UiSound { menu: UiMenu::Blackjack, event: UiEvent::Value { up: s.bet > before } });
            }
            // A seat's bet is the host's to know once the player sat.
            if sitting {
                net.ask(Intent::Seat { bet: s.bet, chips: s.chips });
            }
        }
        BlackjackInput::Join if between => {
            s.paid = None;
            s.bet = s.table.clamp_bet(s.bet, s.chips);
            ask(s, net, Intent::Seat { bet: s.bet, chips: s.chips });
        }
        BlackjackInput::Deal if between => {
            s.paid = None;
            s.bet = s.table.clamp_bet(s.bet, s.chips);
            if s.chips < s.table.rules.min_bet {
                s.status = Some(trf("You don't have enough {chip}s.", &[("chip", &s.chip_name)]));
                return;
            }
            net.ask(Intent::Seat { bet: s.bet, chips: s.chips });
            ask(s, net, Intent::Deal { chips: s.chips });
        }
        BlackjackInput::Play(a) if s.table.phase == Phase::Playing && !s.table.waiting && now >= s.busy_until => {
            let chips = s.chips;
            ask(s, net, Intent::Act { action: a, chips });
        }
        _ => {}
    }
}

/// The host's tells, followed: the table as told (for the panel), this seat's round played
/// on the menu's table step by step from the cards the host drew, its chips taken and paid
/// as the single table does; a lost session or a refusal ends the menu.
#[allow(clippy::too_many_arguments)]
fn follow(
    mut net: ResMut<BlackjackNet>,
    tables: Option<Res<Tables>>,
    mut screen: ResMut<BlackjackScreen>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    time: AidTime,
    mut stats: ResMut<BlackjackStats>,
) {
    let Some(s) = screen.0.as_mut() else { return };
    if s.coop.is_none() {
        return;
    }
    if s.leaving.is_some() {
        // Getting up is told at once, not when the menu has faded: the table must not
        // deal a player in who has gone.
        if net.at.is_some() {
            net.leave();
        }
        return;
    }
    let now = time.elapsed_secs();
    let held = s.coop.as_ref().is_some_and(|c| c.dealt_in(&net.queue));
    if let Some(c) = s.coop.as_mut() {
        c.held = held;
    }
    if s.leave_after && !s.leave_told && net.at.is_some() {
        // Exit pressed in a hand, or with the next one dealt already: told now so nobody
        // deals this seat in again; the hand is played out before the menu closes [design].
        s.leave_told = true;
        // The host's own menu also follows the table's tells until this seat is paid.
        if held || !s.betting() {
            net.ask(Intent::Leave);
        } else {
            net.leave();
        }
    }
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
    // A guest can lose the host while the link is still up for the departure save.
    if tables.as_deref().is_none_or(|t| !t.on || t.over) {
        finish_received(s, rt, &mut sim, &mut stats, &mut net, now);
        net.detach();
        // Keep the disconnect message through the fade and silence the replay.
        s.pending = None;
        s.sounds.clear();
        s.wins.clear();
        s.collect_at = None;
        let back = refund(rt, &mut sim, s);
        info!("blackjack: the co-op session ended at the table: {back} chips given back");
        s.status = Some(tr("The connection to the table was lost.").into());
        s.begin_leaving(now, "the co-op session ended");
        return;
    }
    if let Some(why) = net.refused.take() {
        info!("blackjack: the host turned this player away from the table ({why:?})");
        s.status = Some(match why {
            Why::Closed => tr("This table is closed.").into(),
            Why::Full => tr("The table is full.").into(),
            Why::Chips => tr("Nobody at the table can cover the least bet.").into(),
        });
        // A refused start leaves the table open; a refused arrival ends the menu.
        if s.coop.as_ref().is_some_and(|c| c.view.is_none()) {
            s.begin_leaving(now, "turned away from the table");
            return;
        }
    }
    if net.view.is_none() && net.queue.is_empty() {
        if now - s.opened > TABLE_WAIT_SECONDS && s.coop.as_ref().is_some_and(|c| c.view.is_none()) {
            s.status = Some(tr("The host did not answer for the table.").into());
            s.begin_leaving(now, "no answer from the host");
        }
        return;
    }
    if net.already_applied {
        // Display the previous visit's result without advancing this visit's step count.
        if let (Some(c), Some(view)) = (&mut s.coop, &net.view) {
            c.show_roster(view, tables.as_deref());
            s.table.rules = view.rules;
        }
        return;
    }
    // Follow every tell in order. A faster peer can deal again while this screen is
    // still turning over the dealer's cards or showing the previous result.
    let mut followed = 0;
    let mut done = false;
    for (i, view) in net.queue.iter().enumerate() {
        let next_round = s.coop.as_ref().is_some_and(|c| view.round != c.round);
        if next_round && s.table.phase == Phase::Over && (now < s.busy_until || s.pending.is_some()) {
            break;
        }
        follow_view(s, rt, &mut sim, &mut stats, view, tables.as_deref(), now);
        followed = i + 1;
        // Keep the final result on the panel, before the roster drops this seat.
        // A ban ends play even if another deal has already arrived.
        if s.banned_at.is_some() || (s.leave_told && s.betting() && !s.coop.as_ref().is_some_and(|c| c.dealt_in(&net.queue[followed..]))) {
            done = true;
            break;
        }
    }
    if done {
        if s.leave_told {
            net.detach();
        } else {
            net.leave();
        }
    } else {
        net.queue.drain(..followed);
    }
    let held = s.coop.as_ref().is_some_and(|c| c.dealt_in(&net.queue));
    if let Some(c) = s.coop.as_mut() {
        c.held = held;
    }
}

/// Settle hands already received before refunding any unfinished stake. Each
/// settlement includes the whole log, even when the deal never reached the screen.
fn finish_received(s: &mut Session, rt: &mut nvf_play::script::Runtime, sim: &mut SimState, stats: &mut BlackjackStats, net: &mut BlackjackNet, now: f32) {
    let Some(me) = s.coop.as_ref().map(|c| c.me) else { return };
    for view in net.queue.drain(..) {
        if s.banned_at.is_some() {
            break;
        }
        if view.phase == Phase::Over && matches!(view.seat(me).and_then(|seat| seat.steps.last()), Some(Step::Settle { .. })) {
            follow_view(s, rt, sim, stats, &view, None, now);
        }
    }
}

/// One tell of the host's, followed (see [`follow`]).
fn follow_view(s: &mut Session, rt: &mut nvf_play::script::Runtime, sim: &mut SimState, stats: &mut BlackjackStats, view: &View, tables: Option<&Tables>, now: f32) {
    let (me, mut applied, new_round) = {
        let c = s.coop.as_mut().expect("a shared table");
        c.show_roster(view, tables);
        // A new hand: this seat's steps start again.
        let new_round = view.round != c.round;
        if new_round {
            c.round = view.round;
            c.applied = 0;
        }
        (c.me, c.applied, new_round)
    };
    // A hand of this seat that never got its settling (a tell lost) is given up with its
    // stake back, so the menu is not stuck in it.
    if (new_round || (s.leave_told && view.seat(me).is_none())) && s.table.phase == Phase::Playing {
        let back = refund(rt, sim, s);
        warn!("blackjack: the seat's hand ended without settlement: {back} chips given back");
    }
    s.table.rules = view.rules;
    let steps: Vec<Step> = view.seat(me).map(|v| v.steps.clone()).unwrap_or_default();
    while applied < steps.len() {
        let step = steps[applied].clone();
        applied += 1;
        follow_step(s, rt, sim, stats, &step, now);
    }
    if let Some(c) = s.coop.as_mut() {
        c.applied = applied;
    }
}

/// One step of this seat's round, as the single table's inputs would play it.
fn follow_step(s: &mut Session, rt: &mut nvf_play::script::Runtime, sim: &mut SimState, stats: &mut BlackjackStats, step: &Step, now: f32) {
    match step {
        Step::Deal { bet, shuffled, .. } => match apply_step(&mut s.table, step) {
            Ok(mut events) => {
                if *shuffled {
                    events.insert(0, Event::Shuffled);
                }
                s.bet = *bet;
                let chips = s.chips;
                dealt(s, events, *bet, chips, now, stats, rt, sim);
            }
            Err(e) => warn!("blackjack: a deal told for this seat was refused ({e:?})"),
        },
        Step::Act { action, .. } => {
            let bet = s.table.hands.get(s.table.active).map_or(0, |h| h.bet);
            match apply_step(&mut s.table, step) {
                Ok(events) => {
                    if matches!(action, Action::Double | Action::Split) {
                        take_chips(rt, sim, s, bet);
                    }
                    info!("blackjack: {} (hand {})", action.name(), s.table.active + 1);
                    let t = now.max(s.busy_until);
                    schedule(s, events, t, stats, rt, sim);
                }
                Err(e) => warn!("blackjack: a choice told for this seat ({}) was refused ({e:?})", action.name()),
            }
        }
        Step::Settle { .. } => match apply_step(&mut s.table, step) {
            Ok(events) => {
                let t = now.max(s.busy_until);
                schedule(s, events, t, stats, rt, sim);
            }
            Err(e) => warn!("blackjack: the dealer's turn told for this seat was refused ({e:?})"),
        },
    }
    // The hands are done: the others are awaited.
    if s.table.phase == Phase::Playing && s.table.waiting {
        s.pending = Some((s.busy_until, tr("Waiting for the other players...").into()));
    }
}

/// Give back the chips staked on a hand that will not be settled (the session ended);
/// returns how many.
fn refund(rt: &mut nvf_play::script::Runtime, sim: &mut SimState, s: &mut Session) -> u32 {
    if s.table.phase != Phase::Playing {
        return 0;
    }
    let back = s.table.staked();
    let chip = s.chip;
    if back > 0 {
        with_world(rt, sim, |rt| {
            let _ = rt.game.world.add_item(FormId::PLAYER_REF, chip, back as i32);
        });
        s.chips += back;
    }
    s.table.hands.clear();
    s.table.waiting = false;
    s.table.phase = Phase::Betting;
    back
}

/// Chips from the player to the table.
fn take_chips(rt: &mut nvf_play::script::Runtime, sim: &mut SimState, s: &mut Session, n: u32) {
    let chip = s.chip;
    with_world(rt, sim, |rt| {
        let _ = rt.game.world.remove_item(FormId::PLAYER_REF, chip, n as i32);
    });
    s.chips = s.chips.saturating_sub(n);
}

/// A round's events, put on the table one after another from `t`; the chips won paid and
/// the earnings counted at once (the screen shows the result when the cards are down).
fn schedule(s: &mut Session, events: Vec<Event>, mut t: f32, stats: &mut BlackjackStats, rt: &mut nvf_play::script::Runtime, sim: &mut SimState) {
    let speed = s.speed;
    let t0 = t;
    for e in events {
        match e {
            Event::Shuffled => {
                info!("blackjack: the shoe is shuffled ({} cards)", s.table.shoe.len());
                s.sounds.push((t, UiEvent::Shuffled));
                t += speed.scale(SHUFFLE_SECONDS);
            }
            Event::Card { seat, index, card, up } => {
                info!("blackjack: {} {} card {}: {}", seat_name(seat), ordinal(index), if up { "up" } else { "down" }, card.short());
                s.shown.push(Shown { seat, index, card, since: t });
                s.sounds.push((t, UiEvent::CardDealt));
                t += speed.scale(DEAL_GAP);
            }
            Event::Split => {
                info!("blackjack: split");
                if let Some(c) = s.shown.iter_mut().find(|c| c.seat == Seat::Hand(0) && c.index == 1) {
                    c.seat = Seat::Hand(1);
                    c.index = 0;
                    c.since = t;
                }
                s.sounds.push((t, UiEvent::CardDealt));
                t += speed.scale(DEAL_GAP);
            }
            Event::Reveal(card) => {
                info!("blackjack: the dealer turns over {}", card.short());
                s.reveal = Some(t);
                s.sounds.push((t, UiEvent::CardFlipped));
                t += speed.scale(REVEAL_SECONDS + REVEAL_PAUSE);
            }
            Event::Active(h) => info!("blackjack: playing hand {}", h + 1),
            Event::HandOver { hand, outcome } => info!("blackjack: hand {} {}", hand + 1, outcome.name()),
            Event::Settled { outcomes, dealer, net } => {
                if let Some(natural) = won(&outcomes) {
                    s.wins.push((t, natural));
                }
                let paid: u32 = outcomes.iter().map(|(_, p)| p).sum();
                let chip = s.chip;
                if paid > 0 {
                    with_world(rt, sim, |rt| {
                        let _ = rt.game.world.add_item(FormId::PLAYER_REF, chip, paid as i32);
                    });
                    s.chips += paid;
                }
                s.earnings = rules::add_earnings(&mut rt.game, s.casino, net, s.max_winnings);
                let level = rules::winnings_level(s.earnings, s.max_winnings);
                // Read before the next deal clears the table; a shared table never has any.
                let line = fnv_game::casino::with_feel(s.table.feel(), result_line(&outcomes, dealer, net));
                let names: Vec<&str> = outcomes.iter().map(|(o, _)| o.name()).collect();
                info!("blackjack: round {} over: {} (dealer {dealer}); paid {paid}, net {net}; {} chips, earnings {} (level {level}); on screen: {line:?}", s.table.rounds, names.join(", "), s.chips, s.earnings);
                stats.net += net;
                match net.cmp(&0) {
                    std::cmp::Ordering::Greater => stats.won += 1,
                    std::cmp::Ordering::Less => stats.lost += 1,
                    std::cmp::Ordering::Equal => stats.pushed += 1,
                }
                stats.naturals += outcomes.iter().filter(|(o, _)| *o == Outcome::Blackjack).count() as u32;
                s.pending = Some((t, line));
                s.paid = Some((t, paid));
                s.collect_at = Some(t + speed.scale(COLLECT_SECONDS));
                t += speed.scale(PAID_SECONDS);
                if net != 0 {
                    s.sounds.push((t, UiEvent::RoundOver { won: net > 0 }));
                }
                // No Casino Bans: never banned at the max winnings [design: docs/design/tweaks.md].
                if rules::bans_at_max(&rt.game.tweaks, s.earnings, s.max_winnings) {
                    stats.banned += 1;
                    info!("blackjack: the earnings reached {} at {}: banned", s.max_winnings, s.def.name);
                    s.banned_at = Some(t);
                }
            }
        }
    }
    s.busy_until = s.busy_until.max(t + speed.scale(CARD_SECONDS - DEAL_GAP));
    let span = t - t0;
    info!(
        "blackjack: round {} presented at {}: {span:.2}s from the deal to the result ({:.2}s at 1x), table busy {:.2}s",
        s.table.rounds,
        speed.name(),
        span * speed.factor(),
        s.busy_until - t0
    );
}

fn seat_name(seat: Seat) -> &'static str {
    match seat {
        Seat::Hand(0) => "player",
        Seat::Hand(_) => "player's split hand",
        Seat::Dealer => "dealer",
    }
}

/// A round won (any hand a win or a blackjack): whether one was a blackjack.
fn won(outcomes: &[(Outcome, u32)]) -> Option<bool> {
    outcomes.iter().any(|(o, _)| matches!(o, Outcome::Win | Outcome::Blackjack)).then(|| outcomes.iter().any(|(o, _)| *o == Outcome::Blackjack))
}

/// The highlight of a hand won.
fn win_flourish(natural: bool, speed: CasinoSpeed) -> Flourish {
    let text = if natural { tr("BLACKJACK") } else { tr("YOU WIN THE HAND") };
    Flourish { kind: Highlight::HandWon, text: text.into(), rate: speed.factor() }
}

fn ordinal(i: usize) -> String {
    format!("#{}", i + 1)
}

/// Timed sounds and lines; the end after a ban; leaving.
fn step(time: AidTime, mut screen: ResMut<BlackjackScreen>, mut next: ResMut<NextState<PlayState>>, mut sounds: MessageWriter<UiSoundRated>, mut flourish: MessageWriter<Flourish>) {
    let Some(s) = screen.0.as_mut() else { return };
    let now = time.elapsed_secs();
    // Several due at once: one banner (they would lie over each other).
    let mut due = None;
    s.wins.retain(|&(t, natural)| {
        if t <= now {
            due = Some(due.unwrap_or(false) || natural);
            false
        } else {
            true
        }
    });
    if let Some(natural) = due {
        flourish.write(win_flourish(natural, s.speed));
    }
    s.sounds.retain(|(t, e)| {
        if *t <= now {
            sounds.write(s.speed.ui_sound(UiMenu::Blackjack, *e));
            false
        } else {
            true
        }
    });
    if s.pending.as_ref().is_some_and(|(t, _)| *t <= now) {
        s.status = s.pending.take().map(|(_, l)| l);
    }
    if s.discard.as_ref().is_some_and(|(t, _)| now - t >= s.speed.scale(DISCARD_SECONDS)) {
        s.discard = None;
    }
    // A settled round's cards are swept off once read (the chips stay until the next bet).
    if s.collect_at.is_some_and(|t| t <= now) {
        s.collect_at = None;
        if sweep(&mut s.shown, &mut s.discard, now) {
            s.reveal = None;
            s.sounds.push((now, UiEvent::Collected { dealer: false }));
            s.sounds.push((now + s.speed.scale(0.3), UiEvent::Collected { dealer: true }));
        }
    }
    if s.leave_after && s.may_leave(now) {
        s.begin_leaving(now, "the player left after the round");
    }
    if let Some(at) = s.banned_at {
        if now - at >= END_SECONDS {
            s.begin_leaving(now, "banned from the casino");
        }
    }
    if let Some((since, why)) = s.leaving {
        if now - since >= LEAVE_SECONDS {
            info!("blackjack: closed ({why})");
            next.set(PlayState::Playing);
        }
    }
}

fn close(
    mut screen: ResMut<BlackjackScreen>,
    mut script: Option<ResMut<ScriptState>>,
    mut sounds: MessageWriter<UiSound>,
    mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
    mut net: ResMut<BlackjackNet>,
    mut sim: ResMut<SimState>,
    (mut stats, time): (ResMut<BlackjackStats>, AidTime),
) {
    let Some(mut s) = screen.0.take() else { return };
    if s.coop.is_some() {
        // Walking away from the table (a hand not settled is given back, the host stands it).
        if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
            finish_received(&mut s, rt, &mut sim, &mut stats, &mut net, time.elapsed_secs());
            let back = refund(rt, &mut sim, &mut s);
            if back > 0 {
                info!("blackjack: the menu closed in a hand: {back} chips given back");
            }
        }
        net.leave();
    }
    sounds.write(UiSound { menu: UiMenu::Blackjack, event: UiEvent::Closed });
    if s.banned_at.is_some() {
        if let Some(c) = corner.as_deref_mut() {
            c.push(refusal_line(Closed::Banned, &s.def.name, &s.chip_name).into());
        }
    }
    info!("blackjack: closed at {}: {} rounds, {} chips, earnings {}", s.def.name, s.table.rounds, s.chips, s.earnings);
    if let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) {
        if rt.game.menu == Some(MENU_BLACKJACK) {
            rt.game.close_menu();
        }
    }
}

fn report(mut exit: MessageReader<AppExit>, stats: Res<BlackjackStats>) {
    if exit.read().next().is_none() || stats.asked == 0 {
        return;
    }
    let s = &*stats;
    info!(
        "blackjack summary: {} asked, {} opened ({} refused); {} rounds: {} won, {} lost, {} pushed, {} naturals; net {}; {} bans",
        s.asked, s.opened, s.refused, s.rounds, s.won, s.lost, s.pushed, s.naturals, s.net, s.banned
    );
}

/// [design, #2403] Synthetic logical/ineffective states for detector regressions.
#[cfg(feature = "report-test-support")]
#[doc(hidden)]
pub fn report_progress_fixture(step: usize) -> BlackjackScreen {
    let mut table = Table::new(Rules { min_bet: 1, max_bet: 100, payout: 1.5, stay_soft17: true }, 1, 0.5, ChaCha8Rng::seed_from_u64(42));
    if step >= 2 {
        table.rounds = 1;
    }
    BlackjackScreen(Some(Session {
        casino: FormId(42),
        def: CasinoDef::default(),
        chip: FormId(43),
        chip_name: String::new(),
        table,
        bet: if step >= 1 { 2 } else { 1 },
        chips: 100,
        earnings: 0,
        max_winnings: 1000,
        status: (step >= 3).then(|| "Synthetic result".into()),
        help: None,
        opened: step as f32,
        shown: vec![],
        reveal: None,
        discard: None,
        busy_until: step as f32,
        pending: None,
        sounds: vec![],
        banned_at: None,
        leaving: None,
        auto: false,
        leave_after: false,
        leave_told: false,
        collect_at: None,
        wins: vec![],
        paid: None,
        table_ref: None,
        coop: None,
        speed: CasinoSpeed::default(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aid_reads_its_steps() {
        let s = parse_aid("1:seed:7,1:chips:140521:500,2:open:140521,2:open:144C3F:5:50,3:stack:Ah-Kd-9c-7s,4:bet:25,5:deal,6:hit,7:stay,8:auto,9:exit,9:earnings:140521:-20").unwrap();
        assert_eq!(s[0], (1.0, AidStep::Seed(7)));
        assert_eq!(s[1], (1.0, AidStep::Chips(0x140521, 500)));
        assert_eq!(s[2], (2.0, AidStep::Open(BlackjackRequest { casino: FormId(0x140521), min_bet: 1, max_bet: 200, max_winnings: 0, table: None })));
        assert_eq!(s[3], (2.0, AidStep::Open(BlackjackRequest { casino: FormId(0x144C3F), min_bet: 5, max_bet: 50, max_winnings: 0, table: None })));
        assert_eq!(s[4].1, AidStep::Stack(["Ah", "Kd", "9c", "7s"].iter().map(|c| Card::parse(c).unwrap()).collect()));
        assert_eq!(s[5].1, AidStep::Input(BlackjackInput::SetBet(25)));
        assert_eq!(s[7].1, AidStep::Input(BlackjackInput::Play(Action::Hit)));
        assert_eq!(s[9].1, AidStep::Auto);
        assert_eq!(s[11].1, AidStep::Earnings(0x140521, -20));
        assert!(parse_aid("1:fold").is_err());
        assert!(parse_aid("1:stack:Zz").is_err());
    }

    #[test]
    fn result_lines_say_what_happened() {
        assert_eq!(result_line(&[(Outcome::Blackjack, 25)], 16, 15), "Blackjack. Dealer has 16. +15");
        assert_eq!(result_line(&[(Outcome::Win, 20), (Outcome::Bust, 0)], 22, 0), "You win / Bust. Dealer busts. 0");
        assert_eq!(result_line(&[(Outcome::Lose, 0)], 20, -10), "Dealer wins. Dealer has 20. -10");
        // A bust (or a surrender) alone: no dealer's total, it drew nothing.
        assert_eq!(result_line(&[(Outcome::Bust, 0)], 13, -20), "Bust. Dealer has 13. -20");
        assert_eq!(result_line(&[(Outcome::Bust, 0), (Outcome::Surrendered, 5)], 13, -15), "Bust / Surrendered. Dealer has 13. -15");
        let natural = win_flourish(true, CasinoSpeed::X3);
        assert_eq!((natural.text.as_str(), natural.rate), ("BLACKJACK", 3.0));
        let ordinary = win_flourish(false, CasinoSpeed::X1);
        assert_eq!((ordinary.text.as_str(), ordinary.rate), ("YOU WIN THE HAND", 1.0));
    }

    fn session() -> Session {
        let rules = Rules { min_bet: 5, max_bet: 200, payout: 1.5, stay_soft17: true };
        Session {
            table_ref: None,
            casino: FormId(1),
            def: CasinoDef::default(),
            chip: FormId(2),
            chip_name: "chip".into(),
            table: Table::new(rules, 6, 0.75, ChaCha8Rng::seed_from_u64(1)),
            bet: 25,
            chips: 500,
            earnings: 0,
            max_winnings: 0,
            status: None,
            help: None,
            opened: 0.0,
            shown: Vec::new(),
            reveal: None,
            discard: None,
            collect_at: None,
            busy_until: 0.0,
            pending: None,
            sounds: Vec::new(),
            wins: Vec::new(),
            banned_at: None,
            leaving: None,
            auto: false,
            leave_after: false,
            leave_told: false,
            paid: None,
            coop: None,
            speed: CasinoSpeed::default(),
        }
    }

    #[test]
    fn a_settled_rounds_cards_are_swept_and_the_next_deal_waits_for_them() {
        let card = |i| Shown { seat: Seat::Hand(0), index: i, card: Card::new(10, 0), since: 0.0 };
        let (mut shown, mut discard) = (vec![card(0), card(1)], None);
        assert!(sweep(&mut shown, &mut discard, 5.0));
        assert!(shown.is_empty() && discard.as_ref().is_some_and(|d| d.0 == 5.0 && d.1.len() == 2));
        assert!(!sweep(&mut shown, &mut discard, 6.0), "nothing left to sweep");
        assert_eq!(discard.as_ref().unwrap().0, 5.0, "the sweep under way is kept");
        // A deal at 5.5 waits for the cards to be gone; one later goes at once.
        let x1 = CasinoSpeed::default();
        assert_eq!(after_discard(&discard, 5.5, x1), 5.0 + DISCARD_SECONDS);
        assert_eq!(after_discard(&discard, 9.0, x1), 9.0);
        assert_eq!(after_discard(&None, 5.5, x1), 5.5);
    }

    #[test]
    fn this_seats_chips_are_the_bet_the_stakes_then_the_payout() {
        let mut s = session();
        assert_eq!(s.chips_shown(0.0), 25);
        s.table.deal(25, 500).unwrap();
        if s.table.phase == Phase::Playing {
            assert_eq!(s.chips_shown(0.0), 25);
        }
        s.table.phase = Phase::Over;
        s.paid = Some((5.0, 50));
        assert_eq!((s.chips_shown(4.0), s.chips_shown(5.0)), (25, 50));
    }

    #[test]
    fn refusals_name_the_chip_and_the_casino() {
        assert_eq!(refusal_line(Closed::NoChips, "Gallaway", "Gallaway Chip"), "You need Gallaway Chips to play here.");
        assert!(refusal_line(Closed::Banned, "The Kegs", "x").contains("The Kegs"));
    }

    // ---- the menu at a shared table, through the real systems (`follow`, `apply`, `step`),
    // the host's table played beside it and its tells fed in at chosen moments -----------

    use crate::coop_tables::blackjack::TableHost;
    use fnv_game::blackjack::shared::Mode as SeatMode;

    const T: u32 = 0x777;
    const CHIP: u32 = 0x300;
    const ME: u8 = 1;

    fn casino() -> CasinoDef {
        CasinoDef { name: "Test".into(), decks: 1, shuffle_share: 0.5, payout: 1.5, stay_soft17: true, chip: Some(FormId(CHIP)), ..Default::default() }
    }

    fn lookup(id: u32) -> Option<CasinoDef> {
        (id == 7).then(casino)
    }

    fn cards(s: &str) -> Vec<Card> {
        s.split_whitespace().map(|c| Card::parse(c).unwrap()).collect()
    }

    /// This game's menu (player 1 of a session, a guest), and the host's tables beside it.
    struct Rig {
        app: App,
        host: TableHost,
        t: f32,
    }

    impl Rig {
        fn new(chips: i32) -> Rig {
            let mut script = ScriptState::over_plugins_with(&[], |d| {
                d.casinos.insert(FormId(7), casino());
            });
            let mut sim = nvf_play::sim::test_world::sim(vec![nvf_play::sim::test_world::item_base(CHIP)], Vec::new());
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                let _ = rt.game.world.add_item(FormId::PLAYER_REF, FormId(CHIP), chips);
            });
            let mut s = session();
            s.casino = FormId(7);
            s.chip = FormId(CHIP);
            s.chips = chips as u32;
            s.def = casino();
            s.table.rules = Rules { min_bet: 5, max_bet: 100, payout: 1.5, stay_soft17: true };
            s.table.hold_dealer = true;
            s.bet = 5;
            let mut c = Coop::new(T, ME);
            c.names = vec![(0, "Host".into()), (1, "Me".into()), (2, "Other".into())];
            s.coop = Some(c);
            let mut tables = Tables { on: true, me: Some(ME), host: false, ..Default::default() };
            tables.names.insert(0, "Host".into());
            tables.names.insert(1, "Me".into());
            tables.names.insert(2, "Other".into());
            let mut net = BlackjackNet::default();
            net.arrive(T, 7, 5, 100, chips as u32);
            let mut app = App::new();
            app.init_resource::<Time>()
                .init_resource::<nvf_play::pause::PlayClock>()
                .init_resource::<BlackjackStats>()
                .init_resource::<NextState<PlayState>>()
                .insert_resource(net)
                .insert_resource(tables)
                .insert_resource(BlackjackScreen(Some(s)))
                .insert_resource(sim)
                .insert_resource(script)
                .add_message::<UiSound>()
                .add_message::<UiSoundRated>()
                .add_message::<Flourish>()
                .add_message::<BlackjackInput>()
                .add_systems(Update, (follow, apply, step).chain());
            Rig { app, host: TableHost::default(), t: 0.0 }
        }

        /// The menu at a single table: no host, the menu's own table deals.
        fn alone(chips: i32) -> Rig {
            let mut r = Rig::new(chips);
            r.app.world_mut().resource_mut::<BlackjackNet>().detach();
            let s = r.s();
            s.coop = None;
            s.table.hold_dealer = false;
            r
        }

        /// One frame, `secs` on; then the link: what the menu asked goes to the host, and
        /// the host's table, if it changed, is told to the menu (the next frame follows it).
        fn frame(&mut self, secs: f32) {
            self.t += secs;
            self.app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(secs));
            self.app.update();
            let out = std::mem::take(&mut self.app.world_mut().resource_mut::<BlackjackNet>().out);
            for (table, intent) in out {
                if let Some(why) = self.host.handle(self.t, ME, table, &intent, &lookup) {
                    self.app.world_mut().resource_mut::<BlackjackNet>().refused = Some(why);
                }
            }
            self.tell();
        }

        fn tell(&mut self) {
            for (id, v) in self.host.tells() {
                if id == T {
                    let mut net = self.app.world_mut().resource_mut::<BlackjackNet>();
                    net.view = Some(v.clone());
                    net.queue.push(v);
                }
            }
        }

        /// Time passes (the cards come down, the buttons come back).
        fn wait(&mut self, secs: u64) {
            self.t += secs as f32;
            self.app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs(secs));
        }

        /// What the other player (2) asks, at the host.
        fn other(&mut self, i: Intent) {
            self.host.handle(self.t, 2, T, &i, &lookup);
            self.tell();
        }

        fn press(&mut self, c: BlackjackInput) {
            self.app.world_mut().write_message(c);
            self.frame(0.1);
            self.frame(0.1);
        }

        fn s(&mut self) -> &mut Session {
            self.app.world_mut().resource_mut::<BlackjackScreen>().into_inner().0.as_mut().unwrap()
        }

        fn chips(&mut self) -> i32 {
            self.app.world_mut().resource_mut::<SimState>().world.item_count(FormId::PLAYER_REF, FormId(CHIP)).unwrap_or(0)
        }

        fn labels(&mut self) -> Vec<&'static str> {
            self.s().buttons().iter().flatten().map(|b| b.0).collect()
        }
    }

    #[test]
    fn a_player_who_walks_up_mid_hand_watches_it_and_is_dealt_in_by_the_next() {
        let mut r = Rig::new(500);
        // The other player is at the table already and starts a hand before this one arrives.
        r.app.world_mut().resource_mut::<BlackjackNet>().out.clear();
        r.host.handle(0.0, 2, T, &Intent::Arrive { casino: 7, min: 5, max: 100, chips: 300 }, &lookup);
        r.host.stack(T, &cards("10h 9c 6d 7s 5c 8h 5h"));
        r.host.handle(0.0, 2, T, &Intent::Deal { chips: 300 }, &lookup);
        r.tell();
        // Walks up now: watching.
        r.app.world_mut().resource_mut::<BlackjackNet>().arrive(T, 7, 5, 100, 500);
        r.frame(0.1);
        r.frame(0.1);
        assert_eq!(r.s().coop.as_ref().unwrap().mode(), Some(SeatMode::Watching));
        assert!(r.s().coop.as_ref().unwrap().hand_on());
        assert_eq!(r.labels(), vec!["Exit Game"], "a hand is under way: nothing to join");
        assert_eq!(r.chips(), 500, "nothing taken from a watcher");
        let lines = r.s().table_lines();
        assert!(lines.iter().any(|l| l.contains("Other")), "the other player's seat is on the panel: {lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("Dealer: ")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("watching")), "{lines:?}");
        // The hand ends.
        r.other(Intent::Act { action: Action::Stay, chips: 295 });
        r.frame(0.1);
        r.frame(0.1);
        assert!(!r.s().coop.as_ref().unwrap().hand_on());
        assert_eq!(r.labels(), vec!["Join", "Deal", "Increase Bet", "Decrease Bet", "Max Bet", "Exit Game"]);
        // Starting the next hand deals this player in with no second prompt.
        r.host.stack(T, &cards("10h 9c 6d 7s 5c 8h"));
        r.wait(10);
        r.press(BlackjackInput::Deal);
        assert_eq!(r.s().coop.as_ref().unwrap().mode(), Some(SeatMode::Playing));
        assert_eq!(r.chips(), 495, "this player's own chips paid the bet");
        assert_eq!(r.s().table.hands.len(), 1, "its seat is played on its own table");
    }

    #[test]
    fn this_seat_is_played_from_the_hosts_cards_and_paid_in_its_own_chips() {
        let mut r = Rig::new(500);
        r.frame(0.1);
        r.frame(0.1);
        assert_eq!(r.labels()[0], "Join");
        // This seat's first card, the dealer's up card, this seat's second, the hole, then the dealer's draw.
        r.host.stack(T, &cards("10h 7s 9c 8h 3d"));
        r.wait(10);
        r.press(BlackjackInput::SetBet(10));
        r.wait(10);
        r.press(BlackjackInput::Deal);
        // Dealt: 10 and 9 against the dealer's 7 + 8 = 15: stands, the dealer draws a 3 to 18.
        assert_eq!(r.s().table.hands[0].cards, cards("10h 9c"));
        assert_eq!(r.s().table.staked(), 10, "the bet was set to 10 before the hand");
        assert_eq!(r.chips(), 490);
        r.wait(10);
        r.press(BlackjackInput::Play(Action::Stay));
        r.wait(10);
        r.frame(0.1);
        r.frame(0.1);
        assert_eq!(r.s().table.phase, Phase::Over);
        assert_eq!(r.s().table.dealer, cards("7s 8h 3d"), "the host's dealer, the same cards");
        assert_eq!(r.chips(), 510, "a win pays 2 to 1: 10 staked, 20 back");
        let lines = r.s().table_lines();
        assert!(lines.iter().any(|l| l.contains("You win")), "{lines:?}");
    }

    #[test]
    fn casino_speed_shortens_the_deal_and_the_waits_but_deals_the_same_cards_and_pays_the_same() {
        // One hand from the host's cards at a speed: the cards, the chips, and how long the
        // four cards take to come down and the buttons to come back.
        let play = |speed: CasinoSpeed| {
            let mut r = Rig::new(500);
            r.s().speed = speed;
            r.frame(0.1);
            r.frame(0.1);
            r.host.stack(T, &cards("10h 7s 9c 8h 3d"));
            r.wait(10);
            r.press(BlackjackInput::SetBet(10));
            r.wait(10);
            r.press(BlackjackInput::Deal);
            let (first, last) = r.s().shown.iter().fold((f32::MAX, f32::MIN), |(lo, hi), c| (lo.min(c.since), hi.max(c.since)));
            let held = r.s().busy_until - first;
            let hand = r.s().table.hands[0].cards.clone();
            r.wait(10);
            r.press(BlackjackInput::Play(Action::Stay));
            r.wait(10);
            r.frame(0.1);
            r.frame(0.1);
            (hand, r.s().table.dealer.clone(), r.chips(), last - first, held)
        };
        let (hand1, dealer1, chips1, span1, held1) = play(CasinoSpeed::X1);
        let (hand3, dealer3, chips3, span3, held3) = play(CasinoSpeed::X3);
        assert_eq!((hand1, dealer1, chips1), (hand3, dealer3, chips3), "the same cards and payout at any speed");
        assert!(span3 < span1 && (span3 - span1 / 3.0).abs() < 1e-3, "the cards come down 3x as close: {span1} then {span3}");
        assert!(held3 < held1, "the buttons come back sooner: {held1} then {held3}");
    }

    #[test]
    fn casino_speed_plays_each_sound_at_its_scaled_time_at_the_speeds_rate() {
        // The sounds of a hand's deal and of its stay (the dealer's turn and the result), as
        // (seconds after the press, event, rate), heard frame by frame.
        let heard = |speed: CasinoSpeed| {
            let mut r = Rig::new(500);
            r.s().speed = speed;
            r.frame(0.1);
            r.frame(0.1);
            r.host.stack(T, &cards("10h 7s 9c 8h 3d"));
            r.wait(10);
            r.press(BlackjackInput::SetBet(10));
            r.wait(10);
            let phase = |r: &mut Rig, input: BlackjackInput, frames: u32| {
                let start = r.t;
                r.app.world_mut().write_message(input);
                let mut out: Vec<(f32, UiEvent, f32)> = Vec::new();
                for _ in 0..frames {
                    r.frame(0.01);
                    let t = r.t - start;
                    out.extend(r.app.world_mut().resource_mut::<bevy::ecs::message::Messages<UiSoundRated>>().drain().map(|m| (t, m.sound.event, m.rate)));
                }
                out
            };
            let deal = phase(&mut r, BlackjackInput::Deal, 400);
            r.wait(10);
            let stay = phase(&mut r, BlackjackInput::Play(Action::Stay), 800);
            (deal, stay)
        };
        let ((deal1, stay1), (deal3, stay3)) = (heard(CasinoSpeed::X1), heard(CasinoSpeed::X3));
        assert!(deal1.iter().any(|s| s.1 == UiEvent::CardDealt));
        for (x1, x3) in [(deal1, deal3), (stay1, stay3)] {
            assert!(!x1.is_empty());
            assert_eq!(x1.iter().map(|s| s.1).collect::<Vec<_>>(), x3.iter().map(|s| s.1).collect::<Vec<_>>(), "the same sounds in the same order");
            for ((t1, _, r1), (t3, _, r3)) in x1.iter().zip(&x3) {
                assert_eq!((*r1, *r3), (1.0, 3.0), "the rate is the speed");
                assert!((t3 - t1 / 3.0).abs() < 0.03, "{t1} at 1x, {t3} at 3x");
            }
        }
    }

    #[test]
    fn a_dealers_natural_ends_the_round_at_the_deal_at_a_single_table() {
        // The player's cards, whether the round is a push, and the chips after it.
        for (deal, word, chips) in [("10h Ac 9d Ks", "Dealer wins", 490), ("Ah Kc Qd As", "Push", 500)] {
            let mut r = Rig::alone(500);
            r.wait(10);
            r.press(BlackjackInput::SetBet(10));
            r.s().table.stack(&cards(deal));
            r.press(BlackjackInput::Deal);
            assert_eq!((r.s().table.rounds, r.s().table.phase), (1, Phase::Over), "{deal}");
            assert!(r.s().reveal.is_some(), "the hole card is turned over");
            assert_eq!(r.chips(), chips, "{deal}: only the plain bet can be lost");
            // Pressed while the cards still fall and after: nothing to play any more.
            r.press(BlackjackInput::Play(Action::Double));
            r.wait(10);
            r.press(BlackjackInput::Play(Action::Double));
            assert_eq!((r.chips(), r.s().table.hands[0].cards.len()), (chips, 2), "{deal}");
            let status = r.s().status.clone().unwrap_or_default();
            assert!(status.starts_with(word), "{status}");
            r.press(BlackjackInput::Deal);
            assert_eq!(r.s().table.rounds, 2, "the next hand can be dealt");
        }
    }

    #[test]
    fn a_dealers_natural_ends_the_hand_for_both_seats_at_the_deal() {
        let mut r = Rig::new(500);
        r.host.handle(0.0, 2, T, &Intent::Arrive { casino: 7, min: 5, max: 100, chips: 300 }, &lookup);
        r.frame(0.1);
        r.host.stack(T, &cards("10h 9c Kd 7s 8h Ad"));
        r.wait(10);
        r.press(BlackjackInput::SetBet(10));
        r.wait(10);
        r.press(BlackjackInput::Deal);
        assert_eq!(r.s().table.phase, Phase::Over, "the other seat is not waited for");
        assert_eq!((r.s().table.hands[0].cards.len(), r.s().table.dealer.len()), (2, 2));
        assert_eq!(r.chips(), 490, "the bet is lost, once");
        r.wait(10);
        r.press(BlackjackInput::Deal);
        assert_eq!(r.s().table.rounds, 2, "the next hand can be dealt");
    }

    #[test]
    fn a_seat_that_has_stood_waits_for_the_other_players_and_a_repeated_tell_changes_nothing() {
        let mut r = Rig::new(500);
        r.host.handle(0.0, 2, T, &Intent::Arrive { casino: 7, min: 5, max: 100, chips: 300 }, &lookup);
        r.frame(0.1);
        r.host.stack(T, &cards("10h 9c 6d 7s 5c 8h 5h"));
        r.wait(10);
        r.press(BlackjackInput::Deal);
        assert_eq!(r.chips(), 495);
        r.wait(10);
        r.press(BlackjackInput::Play(Action::Stay));
        assert!(r.s().table.waiting);
        assert_eq!(r.labels(), vec!["Exit Game"], "only leaving while the other plays");
        // The same table told again and again: nothing is taken twice.
        for _ in 0..3 {
            let v = r.host.table(T).unwrap().view();
            let mut net = r.app.world_mut().resource_mut::<BlackjackNet>();
            net.view = Some(v.clone());
            net.queue.push(v);
            r.frame(0.1);
        }
        assert_eq!(r.chips(), 495);
        assert_eq!(r.s().coop.as_ref().unwrap().applied, 2, "the deal and the stay, each once");
        r.other(Intent::Act { action: Action::Stay, chips: 295 });
        r.wait(10);
        r.frame(0.1);
        r.frame(0.1);
        assert_eq!(r.s().table.phase, Phase::Over, "settled once the other is done");
    }

    #[test]
    fn a_lost_session_gives_back_the_bet_of_an_unsettled_hand() {
        let mut r = Rig::new(500);
        r.frame(0.1);
        r.host.stack(T, &cards("10h 9c 6d 7s 5c 8h 5h"));
        r.host.handle(0.0, 2, T, &Intent::Arrive { casino: 7, min: 5, max: 100, chips: 300 }, &lookup);
        r.wait(10);
        r.press(BlackjackInput::Deal);
        assert_eq!(r.chips(), 495);
        r.app.world_mut().resource_mut::<Tables>().on = false;
        r.frame(0.1);
        assert_eq!(r.chips(), 500, "the bet is back");
        assert!(r.s().leaving.is_some());
        assert_eq!(r.s().status.as_deref(), Some("The connection to the table was lost."));
        // The table was reset with the refund, so closing the menu gives nothing back twice.
        assert_eq!(r.s().table.phase, Phase::Betting);
        assert!(r.s().table.hands.is_empty());
    }

    #[test]
    fn a_table_turned_away_or_never_answering_closes_the_menu() {
        let mut r = Rig::new(500);
        r.app.world_mut().resource_mut::<BlackjackNet>().refused = Some(Why::Full);
        r.frame(0.1);
        assert!(r.s().leaving.is_some());
        assert_eq!(r.s().status.as_deref(), Some("The table is full."));
        // The host never tells the table.
        let mut r = Rig::new(500);
        r.app.world_mut().resource_mut::<BlackjackNet>().out.clear();
        for _ in 0..3 {
            r.wait(4);
            r.app.update();
        }
        assert!(r.s().leaving.is_some(), "no word from the host in {TABLE_WAIT_SECONDS} s");
        assert_eq!(r.s().status.as_deref(), Some("The host did not answer for the table."));
    }

    #[test]
    fn an_older_hosts_settled_roster_answers_arrive_without_paying_again() {
        use crate::coop_tables::blackjack::{pump, Tell};

        let mut first = Rig::new(200);
        first.frame(0.1);
        first.host.stack(T, &cards("Ah 9c Kd 7s"));
        first.wait(10);
        first.press(BlackjackInput::Deal);
        assert_eq!(first.chips(), 208);
        let mut reply = first.host.table(T).unwrap().view();
        let mut net = first.app.world_mut().remove_resource::<BlackjackNet>().unwrap();
        net.leave();
        net.out.clear(); // The stream refused Leave.

        let mut r = Rig::new(100);
        net.arrive(T, 7, 5, 100, 100);
        r.app.insert_resource(net).init_resource::<Time<Real>>().add_systems(Update, pump.before(follow));
        r.app.update();
        let tell = |r: &mut Rig, v: &View| {
            let blob = Tell::State(v.clone()).encode().unwrap();
            r.app.world_mut().resource_mut::<Tables>().actions_in.push((0, T, crate::coop_tables::game::BLACKJACK, blob));
            r.app.update();
        };
        // The older host refreshes the chips but keeps the same settled steps.
        reply.seats[0].chips = 100;
        tell(&mut r, &reply);
        r.wait(TABLE_WAIT_SECONDS as u64 + 1);
        r.app.update();
        assert!(r.s().leaving.is_none());
        assert!(r.s().between_hands());
        reply.seats[0].bet = 10;
        tell(&mut r, &reply);
        assert_eq!(r.s().coop.as_ref().unwrap().view.as_ref(), Some(&reply));
        assert_eq!(r.s().table.rounds, 0);
        assert_eq!(r.chips(), 100);

        // Even the same cards in a fresh round must be played once.
        reply.round += 1;
        reply.seats[0].bet = 5;
        reply.seats[0].chips = 108;
        tell(&mut r, &reply);
        tell(&mut r, &reply);
        assert_eq!(r.s().table.rounds, 1);
        assert_eq!(r.chips(), 108);
    }

    #[test]
    fn a_player_with_too_few_chips_can_only_watch() {
        let mut r = Rig::new(3);
        r.frame(0.1);
        r.frame(0.1);
        r.wait(10);
        r.press(BlackjackInput::Deal);
        assert!(r.s().leaving.is_none(), "the menu stays open: it can still watch");
        assert_eq!(r.chips(), 3);
        assert_eq!(r.s().coop.as_ref().unwrap().mode(), Some(SeatMode::Watching));
    }

    #[test]
    fn a_fast_peers_next_deal_waits_for_the_previous_result_on_the_slower_screen() {
        let mut r = Rig::new(500);
        r.frame(0.1);
        r.host.stack(T, &cards("10h 9c 6d 7s 8h"));
        r.host.handle(0.0, 2, T, &Intent::Arrive { casino: 7, min: 5, max: 100, chips: 300 }, &lookup);
        r.wait(10);
        r.press(BlackjackInput::Deal);
        r.wait(10);
        r.press(BlackjackInput::Play(Action::Stay));
        r.other(Intent::Act { action: Action::Stay, chips: 295 });
        // The local screen follows the settlement. A peer at 3x can deal again while
        // this 1x screen is still presenting the last hand.
        r.frame(0.1);
        assert_eq!(r.s().table.phase, Phase::Over);
        let settled_chips = r.chips();
        let busy_until = r.s().busy_until;
        let fast_wait = CasinoSpeed::X3.scale(busy_until - r.t);
        r.frame(fast_wait);
        r.host.stack(T, &cards("10h 9c 6d 7s 5c 8h"));
        r.other(Intent::Deal { chips: 300 });
        assert_eq!(r.host.table(T).unwrap().view().round, 2);
        r.frame(0.01);
        assert_eq!(r.s().table.rounds, 1, "the new deal must not sweep the old cards away yet");
        assert_eq!(r.chips(), settled_chips);

        r.frame(busy_until - r.t - 0.01);
        assert!(r.s().status.is_some(), "the previous result reached the screen");
        r.frame(0.02);
        assert_eq!(r.s().coop.as_ref().unwrap().round, 2);
        assert_eq!(r.chips(), settled_chips - 5, "the next stake is taken once");
        assert_eq!(r.s().table.rounds, 2, "both hands were played here");
        assert_eq!(r.s().table.phase, Phase::Playing);
        assert_eq!(r.chips() as u32 + r.s().table.staked(), r.s().chips + r.s().table.staked(), "the carried chips are what the menu counts");
    }

    fn rig_with_a_second_hand_queued() -> Rig {
        let mut r = Rig::new(500);
        r.frame(0.1);
        r.host.stack(T, &cards("10h 9c 6d 7s 8h"));
        r.host.handle(0.0, 2, T, &Intent::Arrive { casino: 7, min: 5, max: 100, chips: 300 }, &lookup);
        r.wait(10);
        r.press(BlackjackInput::Deal);
        r.wait(10);
        r.press(BlackjackInput::Play(Action::Stay));
        r.other(Intent::Act { action: Action::Stay, chips: 295 });
        r.frame(0.1);
        assert_eq!(r.s().table.phase, Phase::Over);
        assert!(r.t < r.s().busy_until);
        // The faster peer deals again while this screen still shows the last result: 17
        // here, the dealer 6 + 8 and then a 5.
        r.host.stack(T, &cards("10h 9c 6d 7s 5c 8h 5h"));
        r.other(Intent::Deal { chips: 300 });
        r
    }

    fn two_naturals() -> Rig {
        let mut r = Rig::new(500);
        r.frame(0.1);
        r.other(Intent::Arrive { casino: 7, min: 5, max: 100, chips: 300 });
        // Both seats have blackjack against 16. Let the fast peer deal again
        // before this screen follows either settlement.
        r.host.stack(T, &cards("Ah Ac 9d Kh Kc 7s"));
        r.other(Intent::Deal { chips: 300 });
        r.wait(2);
        r.host.stack(T, &cards("As Ad 9h Ks Kd 7c"));
        r.other(Intent::Deal { chips: 308 });
        assert_eq!(r.host.table(T).unwrap().seat_of(ME).unwrap().chips, 516);
        r
    }

    #[test]
    fn a_received_settlement_survives_session_end_and_menu_close_once() {
        // The link went away, the host ended the lobby with the link still up,
        // or the menu closed directly.
        for link in [Some(false), Some(true), None] {
            let mut r = two_naturals();
            r.frame(0.01);
            assert_eq!(r.chips(), 508);
            assert!(r.s().coop.as_ref().unwrap().held);
            if let Some(on) = link {
                r.app.init_resource::<Time<Real>>().add_systems(PreUpdate, crate::coop_tables::blackjack::pump);
                let mut tables = r.app.world_mut().resource_mut::<Tables>();
                tables.on = on;
                tables.over = true;
                r.frame(0.01);
                assert!(r.s().leaving.is_some());
                assert_eq!((r.s().earnings, r.chips()), (16, 516));
            }
            r.app.add_systems(PreUpdate, close);
            r.app.update();
            assert_eq!(r.chips(), 516);
            let world = r.app.world();
            let stats = world.resource::<BlackjackStats>();
            assert_eq!((stats.rounds, stats.net), (2, 16));
            let game = &world.resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(game.misc_stat(fnv_game::misc_stats::BLACKJACK_GAMES_PLAYED), 2.0);
            assert!(world.resource::<BlackjackNet>().queue.is_empty());
        }
    }

    #[test]
    fn a_ban_ends_play_even_if_another_settlement_has_arrived() {
        let mut r = two_naturals();
        r.s().max_winnings = 5;
        r.frame(0.01);
        assert!(r.s().banned_at.is_some());
        assert!(r.host.table(T).unwrap().seat_of(ME).is_none());
        assert!(!r.s().coop.as_ref().unwrap().held);
        r.wait(10);
        r.frame(0.01);
        r.frame(0.01);
        assert_eq!((r.s().table.rounds, r.chips()), (1, 508));
        assert_eq!(r.app.world().resource::<BlackjackStats>().banned, 1);
    }

    #[test]
    fn a_queued_loss_still_counts_when_the_session_ends_after_exit() {
        let mut r = rig_with_a_second_hand_queued();
        let chips = r.chips();
        r.app.world_mut().write_message(BlackjackInput::Exit);
        r.frame(0.01);
        r.frame(0.01);
        r.other(Intent::Act { action: Action::Stay, chips: 295 });
        // The settlement followed by a roster without this seat is still queued.
        assert!(r.host.table(T).unwrap().seat_of(ME).is_none());
        assert_eq!(r.chips(), chips);
        r.app.world_mut().resource_mut::<Tables>().over = true;
        r.frame(0.01);
        assert_eq!(r.chips(), chips - 5, "17 loses to 19");
        assert_eq!(r.s().table.rounds, 2);
    }

    #[test]
    fn host_exits_as_the_queued_hand_starts() {
        let mut r = rig_with_a_second_hand_queued();
        r.app.world_mut().resource_mut::<Tables>().host = true;
        let settled_chips = r.chips();
        r.frame(0.01);
        r.wait(10);
        r.frame(0.01); // Clear the previous result in step, after follow.
        assert!(r.s().coop.as_ref().unwrap().held);
        assert!(!r.s().between_hands(), "a queued deal already owns the next stake");
        r.press(BlackjackInput::Exit);
        assert_eq!(r.s().table.phase, Phase::Playing);
        assert_eq!(r.app.world().resource::<BlackjackNet>().at, Some(T));
        r.other(Intent::Act { action: Action::Stay, chips: 295 });
        r.frame(0.01);
        assert_eq!(r.s().table.phase, Phase::Over);
        assert_eq!(r.chips(), settled_chips - 5);
        assert!(r.app.world().resource::<BlackjackNet>().at.is_none());
        r.wait(10);
        r.frame(0.01);
        assert!(r.s().leaving.is_some());
    }

    #[test]
    fn exiting_with_the_next_hand_dealt_already_plays_that_hand_out_first() {
        let mut r = rig_with_a_second_hand_queued();
        let settled_chips = r.chips();
        r.app.world_mut().write_message(BlackjackInput::Exit);
        r.frame(0.01);
        assert!(r.t < r.s().busy_until, "the result is still shown");
        r.frame(0.01);
        assert!(r.host.table(T).unwrap().seat_of(ME).unwrap().leaving, "the host knows, and the hand stays in play");
        assert_eq!(r.app.world().resource::<BlackjackNet>().at, Some(T));
        assert_eq!((r.chips(), r.s().table.rounds), (settled_chips, 1));
        r.other(Intent::Act { action: Action::Stay, chips: 295 });
        assert!(r.host.table(T).unwrap().seat_of(ME).is_none(), "gone from the host's table with the round");
        // The result is over: the hand dealt meanwhile is played here, then the menu closes.
        r.wait(10);
        r.frame(0.01);
        assert!(r.s().leaving.is_none(), "not before that hand");
        r.frame(0.01);
        assert_eq!((r.s().table.rounds, r.s().table.phase), (2, Phase::Over));
        assert_eq!(r.chips(), settled_chips - 5, "17 loses to 19: the stake is paid");
        assert!(r.s().coop.as_ref().unwrap().view.as_ref().unwrap().seat(ME).is_some(), "the panel still shows this seat's result");
        assert!(r.app.world().resource::<BlackjackNet>().at.is_none());
        r.wait(10);
        r.frame(0.01);
        assert!(r.s().leaving.is_some());
    }

    #[test]
    fn the_host_getting_up_in_a_hand_stays_for_settlement_while_the_guest_plays_on() {
        let mut r = Rig::new(500);
        // Use the real pump for the host's own menu, including its local delivery of tells.
        r.app.init_resource::<Time<Real>>().add_systems(Update, crate::coop_tables::blackjack::pump.before(follow));
        r.s().coop = Some(Coop::new(T, 0));
        {
            let mut tables = r.app.world_mut().resource_mut::<Tables>();
            tables.me = Some(0);
            tables.host = true;
        }
        r.app.update();
        let send = |app: &mut App, i: Intent| {
            app.world_mut().resource_mut::<Tables>().actions_in.push((2, T, crate::coop_tables::game::BLACKJACK, i.encode()));
        };
        send(&mut r.app, Intent::Arrive { casino: 7, min: 5, max: 100, chips: 300 });
        r.app.update();
        {
            let mut net = r.app.world_mut().resource_mut::<BlackjackNet>();
            net.host.stack(T, &cards("10h 9c 7s 9d 8c 8h 3d"));
            net.ask(Intent::Deal { chips: 500 });
        }
        r.app.update();
        assert_eq!(r.chips(), 495);
        r.app.world_mut().write_message(BlackjackInput::Exit);
        r.app.update();
        r.app.update();
        r.app.update();
        assert!(r.s().table.waiting);
        assert_eq!(r.app.world().resource::<BlackjackNet>().at, Some(T));
        send(&mut r.app, Intent::Act { action: Action::Stay, chips: 295 });
        r.app.update();
        assert_eq!(r.chips(), 505, "19 beats 18");
        let net = r.app.world().resource::<BlackjackNet>();
        assert!(net.at.is_none());
        let table = net.host.table(T).unwrap();
        assert!(table.seat_of(0).is_none());
        assert_eq!(table.seat_of(2).unwrap().chips, 295);
        r.wait(20);
        r.app.update();
        assert!(r.s().leaving.is_some());
        assert_eq!(r.chips(), 505);
    }

    #[test]
    fn a_guest_exiting_on_its_turn_is_paid_once_and_the_menu_closes() {
        let mut r = Rig::new(500);
        r.frame(0.1);
        r.frame(0.1);
        r.host.stack(T, &cards("10h 7s 9c 8h 3d"));
        r.wait(10);
        r.press(BlackjackInput::Deal);
        assert_eq!(r.chips(), 495);
        r.wait(10);
        r.press(BlackjackInput::Exit);
        assert_eq!(r.app.world().resource::<BlackjackNet>().at, Some(T));
        assert!(!r.s().betting());
        r.frame(0.1);
        assert_eq!(r.s().table.phase, Phase::Over);
        assert!(r.s().betting());
        assert!(r.app.world().resource::<BlackjackNet>().at.is_none());
        r.wait(10);
        r.frame(0.1);
        assert_eq!(r.chips(), 505, "19 beats 18");
        assert!(r.s().leaving.is_some());
        r.frame(LEAVE_SECONDS + 0.1);
        assert!(matches!(r.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing)));
    }

    #[test]
    fn later_rosters_cannot_turn_a_departing_guests_loss_into_a_refund() {
        use crate::coop_tables::blackjack::{pump, Tell, QUEUE_MAX};

        let mut r = Rig::new(200);
        r.frame(0.1);
        r.other(Intent::Arrive { casino: 7, min: 5, max: 100, chips: 200 });
        r.host.stack(T, &cards("9c 10h 8h 6d 7s 5c 5h"));
        r.wait(10);
        r.press(BlackjackInput::Deal);
        r.wait(10);
        r.press(BlackjackInput::Play(Action::Stay));
        r.wait(10);
        r.press(BlackjackInput::Exit);
        r.app.update();
        assert!(r.s().table.waiting);
        assert_eq!(r.chips(), 195);

        // Hold the result (15 loses to 18), removal and later activity for one pump.
        r.host.handle(r.t, 2, T, &Intent::Act { action: Action::Stay, chips: 195 }, &lookup);
        let mut backlog = r.host.tells();
        for bet in 6..6 + QUEUE_MAX as u32 {
            r.host.handle(r.t, 2, T, &Intent::Seat { bet, chips: 195 }, &lookup);
            backlog.extend(r.host.tells());
        }
        for _ in 0..QUEUE_MAX {
            let chips = r.host.table(T).unwrap().seat_of(2).unwrap().chips;
            r.host.stack(T, &cards("Ah 9c Kd 7s"));
            r.host.handle(r.t, 2, T, &Intent::Deal { chips }, &lookup);
            backlog.extend(r.host.tells());
        }
        r.app.init_resource::<Time<Real>>().add_systems(Update, pump.before(follow));
        {
            let mut tables = r.app.world_mut().resource_mut::<Tables>();
            for (id, view) in backlog {
                tables.actions_in.push((0, id, crate::coop_tables::game::BLACKJACK, Tell::State(view).encode().unwrap()));
            }
        }
        r.app.update();
        assert_eq!(r.chips(), 195);
        assert_eq!(r.s().table.phase, Phase::Over);
        assert!(r.app.world().resource::<BlackjackNet>().at.is_none());
    }

    #[test]
    fn a_guest_removed_without_its_settlement_gets_the_stake_back() {
        let mut r = Rig::new(500);
        r.frame(0.1);
        r.frame(0.1);
        r.host.stack(T, &cards("10h 7s 9c 8h 3d"));
        r.wait(10);
        r.press(BlackjackInput::Deal);
        assert_eq!(r.chips(), 495);
        r.wait(10);
        r.press(BlackjackInput::Exit);
        // Lose the settlement, leaving only the updated roster.
        r.app.world_mut().resource_mut::<BlackjackNet>().queue.remove(0);
        r.frame(0.1);
        assert_eq!(r.s().table.phase, Phase::Betting);
        assert_eq!(r.chips(), 500);
        assert!(r.s().leaving.is_some());
    }

    #[test]
    fn leaving_is_told_to_the_host_as_the_menu_starts_to_go() {
        let mut r = Rig::new(500);
        r.frame(0.1);
        r.frame(0.1);
        r.wait(10);
        r.press(BlackjackInput::Exit);
        assert!(r.s().leaving.is_some());
        assert!(r.host.table(T).is_none() || r.host.table(T).unwrap().seat_of(ME).is_none(), "got up at once");
    }

    #[test]
    fn a_run_of_bet_changes_is_one_ask() {
        let mut net = BlackjackNet::default();
        net.arrive(T, 7, 5, 100, 50);
        for b in [5, 6, 7, 8] {
            net.ask(Intent::Seat { bet: b, chips: 50 });
        }
        net.ask(Intent::Deal { chips: 50 });
        let seats: Vec<_> = net.out.iter().filter(|(_, i)| matches!(i, Intent::Seat { .. })).collect();
        assert_eq!(seats.len(), 1);
        assert!(matches!(seats[0].1, Intent::Seat { bet: 8, .. }), "the last one");
    }
}
