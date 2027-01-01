//! Roulette (docs/spec-notes/roulette.md): a casino's roulette table, activated by the
//! player, runs `ShowRouletteMenuParams <casino> 1 200 0`; when the player carries the
//! casino's chips and is not banned there (`fnv_game::casino::opening`) the roulette menu
//! opens, else a line says why. In the menu a marker moves over the bet points of the felt
//! (the mouse, or the arrow keys); Place Bet puts the current bet there, Remove Bet takes
//! the bet there back, Increase and Decrease Bet change the current bet; Finish Bet spins
//! the wheel: the chips staked are taken, the ball comes to rest in a pocket, winning bets
//! are paid (`fnv_game::roulette::Table`), the net goes to the player's earnings at the
//! casino and its winnings level (`fnv_game::casino::add_earnings`). At the casino's max
//! winnings the player is banned: the menu closes after the spin.
//!
//! The first time the menu opens the help message `HelpRoulette` comes up over it, as
//! lockpicking's (`nvf_play::lockpick::help`).
//!
//! It is a `PlayState::Menu`: the world and the game clock stand still. To scripts it is
//! menu [`fnv_game::roulette::MENU_CODE`]. What is on the screen besides the table
//! (`screen`) follows `menus\roulette_menu.xml`; the table, the wheel, the chips and the
//! marker are the game's models drawn by the engine (nvforever `roulette_view.rs`) into
//! [`RouletteView`].
//!
//! Keys [documented: the menu file's `_PCButton_W/F/S/Q/E/R`]: W places a bet, F removes
//! one, S finishes betting (spins), Q and E decrease and increase the bet, R leaves (Esc
//! and Tab too [design]); the arrow keys move the marker [design]. The buttons can be
//! clicked; a click on the felt places a bet where the pointer is [design].
//!
//! Test aid `NVF_PLAY_TEST_ROULETTE=<seconds>:<step>[,…]`: `chips:<n>[:<casino hex>]` gives
//! the player that many of the casino's chips (The Tops' when left out), `open[:<casino
//! hex>]` as if the table's script asked (min 1, max 200), `seed:<n>` (before `open`),
//! `bet:<n>` sets the current bet, `at:<point>` moves the marker to a bet point (`D12`,
//! `S08` …, roulette.md §3), `place`, `remove`, `pocket:<n>` makes the next spin's pocket
//! (37 for 00), `spin`, `help` closes the help message, `exit` leaves. At exit, when the
//! menu was asked for: "roulette summary: …".

pub mod screen;

use nvf_play::casino_speed::CasinoSpeed;
use crate::coop_tables::roulette::{self as shared, Intent, RouletteNet, Why};
use crate::coop_tables::Tables;
use nvf_play::lockpick::Help;
use nvf_play::pause::{AidTime, Paused};
use nvf_play::script::ScriptState;
use nvf_play::sfx::{PlaySound, RatedSound};
use nvf_play::sim::SimState;
use nvf_play::{PlaySet, PlayState};
use bevy::prelude::*;
use nvf_play::ui_pointer::{Button, PointerState};
use fnv_game::casino;
use fnv_util::words::{tr, trf};
use fnv_game::roulette::{self as rules, Refusal, Table};
use fnv_sim::FormId;
use rand_chacha::ChaCha8Rng;
use rand_core::SeedableRng;

/// The menu code scripts see.
pub const MENU_ROULETTE: u16 = rules::MENU_CODE;
/// The Tops' casino record, the test aid's default [observed: FalloutNV.esm CSNO
/// `TheTopsCasinoData`].
pub const THE_TOPS: u32 = 0x0014_4C3F;
/// How long a spin lasts: the table model's `Spin_1`–`Spin_3` sequences (9.83 s each)
/// [observed: the file's sequences]; the engine plays one of them.
pub const SPIN_SECONDS: f32 = 9.833_334;
/// How long the result stays on the screen before the next bets [design].
pub const RESULT_SECONDS: f32 = 3.0;
/// How long a request waits for the player to be back in the world, seconds [design].
pub const REQUEST_WAIT: f32 = 3.0;
/// The first bet point the marker stands on: 17 [design].
pub const FIRST_POINT: &str = "D12";

/// The roulette sounds [observed: FalloutNV.esm SOUN `GAMERouletteSpin` 0x001519E2,
/// `…InvalidBet` 0x001519E3, `…ValidBet` 0x001519E4, `…Win` 0x001519E5, `…DecreaseBet`
/// 0x001519E6, `…IncreaseBet` 0x001519E7; design: which event each is for].
pub mod sounds {
    use fnv_sim::FormId;
    pub const SPIN: FormId = FormId(0x0015_19E2);
    pub const INVALID: FormId = FormId(0x0015_19E3);
    pub const VALID: FormId = FormId(0x0015_19E4);
    pub const WIN: FormId = FormId(0x0015_19E5);
    pub const DECREASE: FormId = FormId(0x0015_19E6);
    pub const INCREASE: FormId = FormId(0x0015_19E7);
}

/// The table's picture, drawn by the engine (nvforever `roulette_view.rs`) while the menu
/// is open; `screen` shows it behind the menu's text.
#[derive(Resource, Clone, Debug)]
pub struct RouletteView {
    /// The picture of the table drawn alone; `None` when the game's own camera shows the
    /// table where it stands in the world (the room is the backdrop).
    pub image: Option<Handle<Image>>,
}

/// The bet point under the mouse pointer, as the engine finds it on the felt (nvforever
/// `roulette_view.rs`), when the pointer last moved over the table; `None` off the felt.
#[derive(Resource, Default, Clone, Debug, PartialEq)]
pub struct RoulettePointer {
    pub point: Option<String>,
    /// Bumped each time the pointer moves onto another point.
    pub moves: u32,
}

/// The open roulette menu, if any.
#[derive(Resource, Default)]
pub struct RouletteScreen(pub Option<Session>);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Betting,
    /// The wheel turns: since (aid seconds), the spin sequence (1 to 3), the pocket the
    /// ball comes to rest in.
    Spinning { since: f32, clip: u8, pocket: u8 },
    /// The bets are paid; the result shows until `until` (aid seconds); the spin's start,
    /// sequence and pocket kept, its end held on the screen.
    Paid { until: f32, since: f32, clip: u8, pocket: u8 },
}

pub struct Session {
    pub casino: FormId,
    pub casino_name: String,
    pub chip: FormId,
    /// The roulette table's model (CSNO MOD4), under `meshes\`.
    pub model: Option<String>,
    pub max_winnings: u32,
    pub table: Table,
    /// The current bet (what Place Bet puts down).
    pub bet: u32,
    /// The bet point the marker stands on.
    pub cursor: String,
    pub phase: Phase,
    /// The chips the player carries (less nothing: bets are taken as the wheel spins).
    pub chips: u32,
    pub earnings: i64,
    /// The status lines at the top left (roulette.md §5).
    pub status: Option<[String; 2]>,
    pub help: Option<Help>,
    /// The last spin's pocket, for the wheel's resting place.
    pub last: Option<u8>,
    /// Banned by the last spin: the menu closes when its result has shown.
    pub banned: bool,
    /// The test aid's pocket for the next spin.
    forced: Option<u8>,
    rng: ChaCha8Rng,
    /// The table in the world the menu is at ([`world_table`]): the menu's table and
    /// camera stand where it does, the room around it the backdrop (nvforever
    /// `roulette_view.rs`).
    pub table_ref: Option<FormId>,
    /// Keep the preference for solo play if the shared wheel goes away mid-spin.
    local_speed: CasinoSpeed,
    /// Pace fixed at the start of the spin, through its result.
    pub speed: CasinoSpeed,
    /// At a wheel the players of a co-op session share (docs/spec-notes/
    /// coop-shared-tables.md §9): the host throws the ball, this game pays its own bets.
    pub coop: Option<Coop>,
    /// The player's Luck level, read as the menu opens (casino-luck.md §4): it only opens the
    /// line of a win with "You feel lucky.".
    luck: u8,
}

/// What a menu at a shared wheel keeps.
#[derive(Debug, Clone, PartialEq)]
pub struct Coop {
    /// The wheel's name in the session.
    pub id: u32,
    /// The last round followed, including a spin already under way on arrival.
    pub seen: Option<u32>,
    /// Watching without a stake, so the host can reopen betting before our animation ends.
    pub watching: bool,
    /// Finish Bet pressed: waiting for the others' bets and the host's ball (until the
    /// bets change, the spin comes, or the host turns out not to hold it: `ask_dropped`).
    pub asked: Option<f32>,
    /// The round of betting whose bets were last checked against the host's.
    pub synced: Option<u32>,
    /// The others at the wheel: id, name, bets (bet points) and whether they have finished.
    pub others: Vec<OtherBets>,
    /// "Waiting for other bets... (names)" while this player has finished and others
    /// with bets have not.
    pub wait_line: Option<String>,
}

/// Another player's bets at this wheel, as the host tells them.
#[derive(Debug, Clone, PartialEq)]
pub struct OtherBets {
    pub player: u8,
    pub name: String,
    pub bets: Vec<(String, u32)>,
    pub done: bool,
}

impl Session {
    /// Whether the current bet can go where the marker is.
    pub fn can_place(&self) -> bool {
        self.phase == Phase::Betting && self.shared_spot_available() && self.table.can_place(&self.cursor, self.bet, self.chips).is_ok()
    }

    fn shared_spot_available(&self) -> bool {
        self.coop.is_none() || self.table.bets.len() < shared::MAX_BETS || self.table.on(&self.cursor) != 0
    }

    /// The chips not on the table: while betting the bets are not taken yet; once the
    /// wheel turns they have left the inventory.
    pub fn free_chips(&self) -> u32 {
        if self.phase == Phase::Betting {
            self.chips.saturating_sub(self.table.total())
        } else {
            self.chips
        }
    }

    /// At a shared wheel: it, and what the others have on it.
    pub fn table_line(&self) -> Option<String> {
        let c = self.coop.as_ref()?;
        let mut parts = vec![tr("Shared wheel").to_string()];
        for o in &c.others {
            let total: u32 = o.bets.iter().map(|b| b.1).sum();
            parts.push(if total > 0 { trf("{name} has {total} on the table", &[("name", &o.name), ("total", &total)]) } else { trf("{name} has no bets", &[("name", &o.name)]) });
        }
        Some(parts.join(", "))
    }

    /// What opens the line of a win. A shared wheel says nothing of Luck, as the other shared
    /// tables (casino-luck.md §4).
    fn feel(&self) -> Option<casino::Feel> {
        rules::feel(self.luck).filter(|_| self.coop.is_none())
    }

    /// Whether Finish Bet may be pressed: bets down, and not finished already at a shared wheel.
    pub fn can_finish(&self) -> bool {
        !self.table.bets.is_empty() && self.coop.as_ref().is_none_or(|c| c.asked.is_none())
    }

    /// The "Bet:" and "Payout:" lines for the bet point under the marker.
    pub fn bet_lines(&self) -> [String; 2] {
        match rules::spot(&self.cursor) {
            Some(s) => [trf("Bet: {bet}", &[("bet", &s.label_with(&|w| tr(w)))]), trf("Payout: {n} to 1", &[("n", &s.payout())])],
            None => [tr("Bet:").into(), tr("Payout:").into()],
        }
    }
}

/// A command for the open menu.
#[derive(Message, Clone, Debug, PartialEq)]
pub enum RouletteInput {
    /// Move the marker to a bet point (the pointer, the test aid).
    At(String),
    /// Move the marker to the next point that way (`dx`, `dy` along the felt).
    Step(f32, f32),
    Place,
    Remove,
    Spin,
    Increase,
    Decrease,
    /// Test aid: the current bet.
    Bet(u32),
    /// Test aid: the next spin's pocket.
    Pocket(u8),
    CloseHelp,
    Exit,
}

#[derive(Resource, Default, Debug)]
struct RouletteStats {
    asked: u32,
    opened: u32,
    refused: u32,
    placed: u32,
    refused_bets: u32,
    spins: u32,
    won: u64,
    lost: u64,
    bans: u32,
}

/// `NVF_PLAY_TEST_ROULETTE`.
#[derive(Resource, Default)]
struct RouletteAid {
    steps: Vec<(f32, AidStep)>,
    seed: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
enum AidStep {
    /// Casino, least bet, most bet.
    Open(u32, u32, u32),
    Chips(u32, u32),
    Seed(u64),
    Input(RouletteInput),
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

fn parse_aid(v: &str) -> Result<Vec<(f32, AidStep)>, String> {
    nvf_play::timed(v)?
        .into_iter()
        .map(|(t, what)| {
            let (op, arg) = what.split_once(':').unwrap_or((what, ""));
            let num = |name: &str, s: &str| s.trim().parse::<u64>().map_err(|_| format!("{what:?}: expected {op}:<{name}>"));
            let step = match op {
                "open" if arg.is_empty() => AidStep::Open(THE_TOPS, 1, 200),
                "open" => {
                    let mut parts = arg.split(':');
                    let casino = hex(parts.next().unwrap_or("")).ok_or_else(|| format!("{what:?}: expected open:<casino hex>[:<min>:<max>]"))?;
                    match (parts.next(), parts.next(), parts.next()) {
                        (None, _, _) => AidStep::Open(casino, 1, 200),
                        (Some(lo), Some(hi), None) => AidStep::Open(casino, num("min", lo)? as u32, num("max", hi)? as u32),
                        _ => return Err(format!("{what:?}: expected open:<casino hex>[:<min>:<max>]")),
                    }
                }
                "chips" => {
                    let (n, casino) = arg.split_once(':').unwrap_or((arg, ""));
                    let casino = if casino.is_empty() { THE_TOPS } else { hex(casino).ok_or_else(|| format!("{what:?}: expected chips:<n>:<casino hex>"))? };
                    AidStep::Chips(num("n", n)? as u32, casino)
                }
                "seed" => AidStep::Seed(num("n", arg)?),
                "bet" => AidStep::Input(RouletteInput::Bet(num("n", arg)? as u32)),
                "at" if rules::spot(arg).is_some() => AidStep::Input(RouletteInput::At(arg.trim().to_ascii_uppercase())),
                "at" => return Err(format!("{what:?}: no bet point {arg:?}")),
                "pocket" if num("n", arg)? < rules::POCKETS as u64 => AidStep::Input(RouletteInput::Pocket(num("n", arg)? as u8)),
                "pocket" => return Err(format!("{what:?}: pockets are 0 to 37 (37: 00)")),
                "place" => AidStep::Input(RouletteInput::Place),
                "remove" => AidStep::Input(RouletteInput::Remove),
                "spin" => AidStep::Input(RouletteInput::Spin),
                "help" => AidStep::Input(RouletteInput::CloseHelp),
                "exit" => AidStep::Input(RouletteInput::Exit),
                _ => return Err(format!("{what:?}: expected open, chips:, seed:, bet:, at:, place, remove, pocket:, spin, help or exit")),
            };
            Ok((t, step))
        })
        .collect()
}

pub struct RoulettePlugin;

impl Plugin for RoulettePlugin {
    fn build(&self, app: &mut App) {
        let steps = match std::env::var("NVF_PLAY_TEST_ROULETTE").map(|v| parse_aid(&v)) {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                warn!("NVF_PLAY_TEST_ROULETTE: {e}");
                Vec::new()
            }
            Err(_) => Vec::new(),
        };
        app.init_resource::<RouletteScreen>()
            .init_resource::<RouletteStats>()
            .init_resource::<RoulettePointer>()
            .init_resource::<RouletteNet>()
            .insert_resource(RouletteAid { steps, seed: None })
            .add_message::<RouletteInput>()
            .add_systems(
                Update,
                (crate::coop_tables::roulette::pump, run_aid, open, (keys, buttons, pointer, follow, resync, apply, step).chain().run_if(in_state(PlayState::Menu)), screen::draw)
                    .chain()
                    .after(nvf_play::menu::open_menus)
                    .in_set(PlaySet::Ui),
            )
            .add_systems(OnExit(PlayState::Menu), close)
            .add_systems(Last, report);
    }
}

/// How many of `item` the player carries.
fn carried(sim: &SimState, item: FormId) -> u32 {
    sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map_or(0, |inv| inv.count(item)).max(0) as u32
}

fn run_aid(
    time: AidTime,
    mut aid: ResMut<RouletteAid>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    mut input: MessageWriter<RouletteInput>,
) {
    if aid.steps.is_empty() {
        return;
    }
    let Some(now) = time.world_secs() else { return };
    // Steps wait for the scripts (the casino records are theirs).
    if script.as_ref().and_then(|s| s.rt.as_ref()).is_none() {
        return;
    }
    let mut due: Vec<(f32, AidStep)> = aid.steps.iter().filter(|(t, _)| *t <= now).cloned().collect();
    due.sort_by(|a, b| a.0.total_cmp(&b.0));
    aid.steps.retain(|(t, _)| *t > now);
    for (_, step) in due {
        info!("test aid NVF_PLAY_TEST_ROULETTE: {step:?}");
        match step {
            AidStep::Open(c, min, max) => {
                let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else {
                    warn!("roulette: scripts are not running; the test aid cannot open the table");
                    continue;
                };
                rt.game.roulette_requests.push(rules::RouletteRequest { casino: FormId(c), min_bet: min, max_bet: max, max_winnings: 0, table: None });
            }
            AidStep::Chips(n, c) => {
                let chip = script.as_ref().and_then(|s| s.rt.as_ref()).and_then(|rt| fnv_game::casino::chip(&rt.game, FormId(c)));
                match chip {
                    Some(chip) if n > 0 => match sim.world.add_item(FormId::PLAYER_REF, chip, n as i32) {
                        Ok(_) => info!("roulette: the player is given {n} chips {chip} ({} carried)", carried(&sim, chip)),
                        Err(e) => warn!("roulette: chips not given: {e:?}"),
                    },
                    _ => warn!("roulette: no chip for casino {c:08X} ({} casinos known)", script.as_ref().and_then(|s| s.rt.as_ref()).map_or(0, |rt| rt.game.data.casinos.len())),
                }
            }
            AidStep::Seed(s) => aid.seed = Some(s),
            AidStep::Input(i) => {
                input.write(i);
            }
        }
    }
}

/// A seed: different every time unless the test aid fixed it.
fn seed(aid: &RouletteAid, casino: FormId, now: f32) -> u64 {
    aid.seed.unwrap_or_else(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
        t ^ ((casino.0 as u64) << 20) ^ now.to_bits() as u64
    })
}

/// Menu resources, shared wheel and local settings read when opening roulette.
type RouletteExtras<'w> = (ResMut<'w, RouletteStats>, Option<ResMut<'w, nvf_play::corner_messages::CornerMessages>>, Res<'w, nvf_play::bindings::Bindings>, Option<Res<'w, nvf_play::PlayWorld>>, Option<Res<'w, Tables>>, ResMut<'w, RouletteNet>, Option<Res<'w, nvf_play::tweaks::TweakSettings>>);

#[allow(clippy::too_many_arguments)]
fn open(
    state: Res<State<PlayState>>,
    mut next: ResMut<NextState<PlayState>>,
    mut screen: ResMut<RouletteScreen>,
    paused: Res<Paused>,
    mut sim: ResMut<SimState>,
    script: Option<ResMut<ScriptState>>,
    aid: Res<RouletteAid>,
    time: AidTime,
    (mut stats, mut corner, bindings, play, tables, mut net, tweaks): RouletteExtras,
    mut waiting: Local<Option<(rules::RouletteRequest, f32)>>,
) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    let now = time.elapsed_secs();
    if let Some(asked) = rt.game.roulette_requests.pop() {
        rt.game.roulette_requests.clear();
        stats.asked += 1;
        *waiting = Some((asked, now));
    }
    let Some((asked, since)) = *waiting else { return };
    // A request made while another menu closes waits for the world a moment [design].
    if *state.get() != PlayState::Playing || screen.0.is_some() || paused.0 {
        if now - since > REQUEST_WAIT {
            info!("roulette: request for {} dropped, the player is not in the world", asked.casino);
            *waiting = None;
        }
        return;
    }
    *waiting = None;
    let Some(def) = rt.game.data.casinos.get(&asked.casino).cloned() else {
        warn!("roulette: {} is not a casino", asked.casino);
        return;
    };
    let max = casino::max_winnings(&rt.game, asked.casino, asked.max_winnings);
    // A script's SetCasinoChip first (`fnv_game::casino::chip`).
    let def_chip = casino::chip(&rt.game, asked.casino);
    let chips = def_chip.map_or(0, |c| carried(&sim, c));
    if let Err(why) = casino::opening(&rt.game, asked.casino, chips, max) {
        stats.refused += 1;
        let line = casino::closed_line(why, &def.name);
        info!("roulette: {} {} refused ({why:?}, {chips} chips): on screen: {line:?}", asked.casino, def.name);
        if let Some(c) = corner.as_deref_mut() {
            c.push(line.into());
        }
        return;
    }
    let Some(chip) = def_chip else { return };
    stats.opened += 1;
    let table = Table::new(asked.min_bet, asked.max_bet);
    let earnings = rt.game.player.casino_earnings.get(&asked.casino).copied().unwrap_or(0);
    rt.game.open_menu(MENU_ROULETTE);
    let help = rules::first_help(&mut rt.game).map(|(title, text)| Help::new(&rt.game, title, &text, &bindings));
    let casino_speed = tweaks.as_deref().map_or_else(CasinoSpeed::default, |t| t.casino_speed);
    info!(
        "roulette: open {} ({}): bets {} to {}, {chips} chips carried, earnings {earnings} of {max}, table {}{}, casino speed {}",
        def.name,
        asked.casino,
        table.min_bet,
        table.max_bet,
        def.roulette_model.as_deref().unwrap_or("(none)"),
        if help.is_some() { "; help message shown (first use)" } else { "" },
        casino_speed.name()
    );
    let bet = table.clamp_bet(5);
    let table_ref = world_table(&sim, play.as_deref(), asked.table, def.roulette_model.as_deref(), "roulette");
    match table_ref {
        Some(t) => info!("roulette: at the table {t} in the world (asked by {:?})", asked.table),
        None => info!("roulette: no table of {} near in the world; the menu draws its table alone", def.roulette_model.as_deref().unwrap_or("(no model)")),
    }
    let luck = nvf_play::script::with_world(rt, &mut sim, |rt| casino::player_luck_level(&mut rt.game));
    info!("roulette: played at Luck {luck} (casino-luck.md)");
    // In a co-op session the wheel is shared with the others at it (module notes).
    let coop = Tables::in_session(tables.as_deref()).then(|| {
        let id = asked.table.map_or(asked.casino.0, |t| t.0);
        net.arrive(id, asked.casino.0, table.min_bet.min(shared::BET_MAX), table.max_bet.clamp(table.min_bet.min(shared::BET_MAX), shared::BET_MAX));
        info!("roulette: at the shared wheel {id:08X}");
        Coop { id, seen: None, watching: false, asked: None, synced: None, others: Vec::new(), wait_line: None }
    });
    screen.0 = Some(Session {
        casino: asked.casino,
        casino_name: def.name.clone(),
        chip,
        model: def.roulette_model.clone(),
        max_winnings: max,
        table,
        bet,
        cursor: FIRST_POINT.into(),
        phase: Phase::Betting,
        chips,
        earnings,
        status: None,
        help,
        last: None,
        banned: false,
        forced: None,
        rng: ChaCha8Rng::seed_from_u64(seed(&aid, asked.casino, now)),
        table_ref,
        local_speed: casino_speed,
        speed: casino_speed,
        coop,
        luck,
    });
    next.set(PlayState::Menu);
}

/// How far from the asking reference (or the player) the table in the world may be, game
/// units [design].
pub const TABLE_REACH: f32 = 400.0;

/// A model path as the plugins and the casino records give it, for comparing.
pub fn same_model(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.replace('/', "\\").to_ascii_lowercase();
        s.strip_prefix("meshes\\").map(str::to_string).unwrap_or(s)
    };
    norm(a) == norm(b)
}

/// The table in the world a casino menu is at: the nearest reference of a table model in
/// the player's cell (the casino's menu `model`, or one whose path names the `game`: the
/// world's tables are the clutter models, `clutter\casino\roulettetable01.nif`, not the
/// menu's [observed: FalloutNV.esm ACTI `RouletteTableUltraLuxe`]), within [`TABLE_REACH`]
/// of the reference whose script asked (the activated table), else of the player. None
/// when there is none (the menu then draws its table alone).
pub fn world_table(sim: &SimState, play: Option<&nvf_play::PlayWorld>, asked: Option<FormId>, model: Option<&str>, game: &str) -> Option<FormId> {
    let play = play?;
    let model = model.unwrap_or("");
    let pose = |id: FormId| sim.world.peek(id).map(|r| (r.pos, r.cell)).or_else(|| sim.refs.get(id).map(|r| (r.pos, r.stored_in)));
    let (from, cell) = asked.and_then(pose).filter(|p| p.1.is_some()).or_else(|| pose(FormId::PLAYER_REF))?;
    let near = |p: [f32; 3]| (0..3).map(|i| (p[i] - from[i]).powi(2)).sum::<f32>().sqrt();
    let mut best: Option<(f32, FormId)> = None;
    for id in sim.refs.by_cell.get(&cell?).into_iter().flatten() {
        if !sim.present(id.0) {
            continue;
        }
        let Some((p, _)) = pose(*id) else { continue };
        let d = near(p);
        if d > TABLE_REACH || best.is_some_and(|b| b.0 <= d) {
            continue;
        }
        let Some(base) = sim.world.peek(*id).map(|r| r.base).or_else(|| sim.base_of(id.0)) else { continue };
        if nvf_play::dropped::model_path(&play.0, base, 0).is_some_and(|m| same_model(&m, model) || table_model(&m, game)) {
            best = Some((d, *id));
        }
    }
    best.map(|b| b.1)
}

/// The table references standing where `table` does (within [`TWIN_REACH`], itself first):
/// a casino can place a static table under the activator [observed: FalloutNV.esm
/// `VVBlackjackTableSTATIC` 0x00162079 at Vikki and Vance's 0x000A58D6]; all are hidden
/// while the menu's table stands in for them.
pub fn table_twins(sim: &SimState, play: Option<&nvf_play::PlayWorld>, table: FormId, game: &str) -> Vec<FormId> {
    let mut out = vec![table];
    let Some(play) = play else { return out };
    let pose = |id: FormId| sim.world.peek(id).map(|r| (r.pos, r.cell)).or_else(|| sim.refs.get(id).map(|r| (r.pos, r.stored_in)));
    let Some((at, Some(cell))) = pose(table) else { return out };
    for id in sim.refs.by_cell.get(&cell).into_iter().flatten() {
        let Some((p, _)) = pose(*id).filter(|_| *id != table) else { continue };
        if (0..3).map(|i| (p[i] - at[i]).powi(2)).sum::<f32>().sqrt() > TWIN_REACH {
            continue;
        }
        let Some(base) = sim.world.peek(*id).map(|r| r.base).or_else(|| sim.base_of(id.0)) else { continue };
        if nvf_play::dropped::model_path(&play.0, base, 0).is_some_and(|m| table_model(&m, game)) {
            out.push(*id);
        }
    }
    out
}

/// Whether a world model is a table of `game`: its path names the game and a table; a
/// blackjack table may be a card table [observed: FalloutNV.esm ACTI
/// `BlackjackTableUltraLuxe`: `clutter\casino\CardTable01.NIF`].
pub fn table_model(path: &str, game: &str) -> bool {
    let m = path.to_ascii_lowercase();
    m.contains("table") && (m.contains(game) || (game == "blackjack" && m.contains("cardtable")))
}

/// How near another table reference must stand to be the same table, game units [design].
pub const TWIN_REACH: f32 = 30.0;
/// How near the table an actor stands to be in the menu camera's way, game units: the
/// croupier behind the wheel, players leaning on the rail [design: the table's camera
/// flies low over the felt and the wheel; an Ultra-Luxe croupier's arm filled the left of
/// the view, 2026-11-04].
pub const STAFF_REACH: f32 = 160.0;

/// What stands at a table (not the table, not the player): the actors and the furniture
/// (stools, chairs) the menu's camera, low over the felt, would look through while the
/// table is drawn in the world; the engine keeps the small ones and the actors [design].
pub fn table_staff(sim: &SimState, table: FormId) -> Vec<FormId> {
    let pose = |id: FormId| sim.world.peek(id).map(|r| (r.pos, r.cell)).or_else(|| sim.refs.get(id).map(|r| (r.pos, r.stored_in)));
    let Some((at, Some(cell))) = pose(table) else { return Vec::new() };
    sim.refs
        .by_cell
        .get(&cell)
        .into_iter()
        .flatten()
        .copied()
        .filter(|id| *id != FormId::PLAYER_REF && *id != table)
        .filter(|id| pose(*id).is_some_and(|(p, _)| (0..3).map(|i| (p[i] - at[i]).powi(2)).sum::<f32>().sqrt() <= STAFF_REACH))
        .collect()
}

/// The keys.
fn keys(keys: nvf_play::pad::ActionButtons<KeyCode>, mouse: nvf_play::pad::ActionButtons<MouseButton>, screen: Res<RouletteScreen>, pointer: Res<RoulettePointer>, over_button: Query<&PointerState, With<Button>>, mut out: MessageWriter<RouletteInput>) {
    let keys = keys.snapshot();
    let mouse = mouse.snapshot();
    let Some(s) = screen.0.as_ref() else { return };
    if s.help.is_some() {
        if keys.any_just_pressed([KeyCode::KeyE, KeyCode::Escape, KeyCode::Tab, KeyCode::Enter]) {
            out.write(RouletteInput::CloseHelp);
        }
        return;
    }
    if keys.any_just_pressed([KeyCode::KeyR, KeyCode::Escape, KeyCode::Tab]) {
        out.write(RouletteInput::Exit);
        return;
    }
    let pairs = [
        (KeyCode::KeyW, RouletteInput::Place),
        (KeyCode::KeyF, RouletteInput::Remove),
        (KeyCode::KeyS, RouletteInput::Spin),
        (KeyCode::KeyQ, RouletteInput::Decrease),
        (KeyCode::KeyE, RouletteInput::Increase),
        (KeyCode::ArrowLeft, RouletteInput::Step(-1.0, 0.0)),
        (KeyCode::ArrowRight, RouletteInput::Step(1.0, 0.0)),
        (KeyCode::ArrowUp, RouletteInput::Step(0.0, 1.0)),
        (KeyCode::ArrowDown, RouletteInput::Step(0.0, -1.0)),
    ];
    for (k, i) in pairs {
        if keys.just_pressed(k) {
            out.write(i);
        }
    }
    // A click on the felt places the bet there; the mouse wheel changes the bet [design].
    let on_button = over_button.iter().any(|i| *i != PointerState::None);
    if mouse.just_pressed(MouseButton::Left) && !on_button && pointer.point.is_some() {
        out.write(RouletteInput::Place);
    }
    if mouse.just_pressed(MouseButton::Right) && !on_button && pointer.point.is_some() {
        out.write(RouletteInput::Remove);
    }
}

fn buttons(
    screen: Res<RouletteScreen>,
    pressed: Query<(&PointerState, &screen::RouletteButton), Changed<PointerState>>,
    help_close: Query<(&PointerState, &nvf_play::lockpick::screen::LockButton), Changed<PointerState>>,
    mut out: MessageWriter<RouletteInput>,
) {
    if screen.0.is_none() {
        return;
    }
    for (i, b) in &pressed {
        if *i == PointerState::Pressed {
            out.write(b.0.clone());
        }
    }
    // The help box's Close (lockpicking's box, `nvf_play::lockpick::help`).
    if help_close.iter().any(|(i, _)| *i == PointerState::Pressed) {
        out.write(RouletteInput::CloseHelp);
    }
}

/// The marker follows the pointer over the felt.
fn pointer(pointer: Res<RoulettePointer>, mut seen: Local<u32>, mut out: MessageWriter<RouletteInput>) {
    if pointer.moves == *seen {
        return;
    }
    *seen = pointer.moves;
    if let Some(p) = &pointer.point {
        out.write(RouletteInput::At(p.clone()));
    }
}

fn refusal_line(r: Refusal) -> &'static str {
    // [hypothesis: the original's words are not in the plugins; these are NVForever's],
    // in the chosen language (`lang/*.toml`, #3146)
    match r {
        Refusal::NoSpot => tr("No bet can go there."),
        Refusal::Chips => tr("You do not have enough chips."),
        Refusal::Limit => tr("That is over the table's limit."),
        Refusal::NoBet => tr("There is no bet there."),
        Refusal::NoBets => tr("Place a bet first."),
    }
}

#[allow(clippy::too_many_arguments)]
fn apply(mut input: MessageReader<RouletteInput>, mut screen: ResMut<RouletteScreen>, mut sim: ResMut<SimState>, time: AidTime, mut stats: ResMut<RouletteStats>, mut next: ResMut<NextState<PlayState>>, (mut sounds, mut rated): (MessageWriter<PlaySound>, MessageWriter<RatedSound>), mut net: ResMut<RouletteNet>) {
    let now = time.elapsed_secs();
    if net.closing.is_some() {
        input.clear();
        // follow starts any locked spin before this point. Let step pay it
        // and show its result before the menu is torn down.
        if screen.0.as_ref().is_some_and(|s| s.phase == Phase::Betting) && net.leave_complete(now, ASK_AGAIN) {
            info!("roulette: closed (the player left the shared wheel)");
            next.set(PlayState::Playing);
        }
        return;
    }
    let mut play = |sound| {
        sounds.write(PlaySound { sound, at: None });
    };
    for cmd in input.read() {
        let Some(s) = screen.0.as_mut() else { return };
        match cmd.clone() {
            RouletteInput::CloseHelp => {
                if s.help.take().is_some() {
                    info!("roulette: help message closed");
                }
            }
            _ if s.help.is_some() => {}
            RouletteInput::Exit => {
                if s.phase == Phase::Betting {
                    if s.coop.is_some() {
                        net.begin_leave(now);
                        if net.closing.is_some() {
                            return;
                        }
                    }
                    info!("roulette: closed (the player left; {} chips on the table taken back)", s.table.total());
                    next.set(PlayState::Playing);
                }
            }
            RouletteInput::Pocket(p) => {
                s.forced = Some(p);
                net.force = Some(p);
            }
            _ if s.phase != Phase::Betting => {}
            RouletteInput::At(p) => {
                if rules::spot(&p).is_some() && s.cursor != p {
                    s.cursor = p;
                }
            }
            RouletteInput::Step(dx, dy) => {
                if let Some(p) = rules::neighbour(&s.cursor, dx, dy) {
                    s.cursor = p;
                }
            }
            RouletteInput::Bet(b) => s.bet = s.table.clamp_bet(b),
            RouletteInput::Increase | RouletteInput::Decrease => {
                let up = *cmd == RouletteInput::Increase;
                let b = s.table.step_bet(s.bet, up);
                if b != s.bet {
                    s.bet = b;
                    play(if up { sounds::INCREASE } else { sounds::DECREASE });
                }
            }
            RouletteInput::Place if !s.shared_spot_available() => {
                s.status = Some([refusal_line(Refusal::Limit).into(), String::new()]);
                play(sounds::INVALID);
            }
            RouletteInput::Place => match s.table.place(&s.cursor.clone(), s.bet, s.chips) {
                Ok(on) => {
                    stats.placed += 1;
                    info!("roulette: {} on {} ({}): {on} there, {} on the table", s.bet, s.cursor, rules::spot(&s.cursor).map(|x| x.label()).unwrap_or_default(), s.table.total());
                    tell_bets(s, &mut net);
                    play(sounds::VALID);
                }
                Err(r) => {
                    stats.refused_bets += 1;
                    info!("roulette: {} on {} refused: {r:?}", s.bet, s.cursor);
                    s.status = Some([refusal_line(r).into(), String::new()]);
                    play(sounds::INVALID);
                }
            },
            RouletteInput::Remove => match s.table.remove(&s.cursor.clone()) {
                Ok(back) => {
                    info!("roulette: the bet on {} taken back ({back}), {} on the table", s.cursor, s.table.total());
                    tell_bets(s, &mut net);
                    play(sounds::DECREASE);
                }
                Err(_) => play(sounds::INVALID),
            },
            RouletteInput::Spin => {
                if s.table.bets.is_empty() {
                    s.status = Some([refusal_line(Refusal::NoBets).into(), String::new()]);
                    play(sounds::INVALID);
                    continue;
                }
                // At a shared wheel the host throws the ball for everyone with bets down;
                // this game plays the spin when it is told (`follow`).
                if let Some(c) = s.coop.as_mut() {
                    let Some(round) = net.betting_round(c.seen) else { continue };
                    if c.asked.is_none() {
                        c.asked = Some(now);
                        net.ask(Intent::Spin(round));
                        info!("roulette: spin asked of the host ({} bets down)", s.table.bets.len());
                    }
                    continue;
                }
                let pocket = s.forced.take().unwrap_or_else(|| rules::spin(&mut s.rng));
                let clip = (rand_core::RngCore::next_u32(&mut s.rng) % 3 + 1) as u8;
                if begin_spin(s, &mut sim, now, pocket, clip, &mut stats) {
                    rated.write(s.speed.sound(sounds::SPIN));
                }
            }
        }
    }
}

/// Tell the host the bets this player has down (only at a shared wheel).
fn tell_bets(s: &mut Session, net: &mut RouletteNet) {
    let bets = wire_bets(s);
    if let Some(c) = s.coop.as_mut() {
        // New bets take Finish Bet back (the host does the same).
        c.asked = None;
        if let Some(round) = net.betting_round(c.seen) {
            net.ask(Intent::Bets(round, bets));
        }
    }
}

/// The ball is thrown: the chips staked leave the inventory as the wheel turns, the wheel
/// plays its sequence and the ball stops in `pocket`. False when the stake could not be
/// taken (nothing starts).
fn begin_spin(s: &mut Session, sim: &mut SimState, now: f32, pocket: u8, clip: u8, stats: &mut RouletteStats) -> bool {
    let staked = s.table.total();
    if staked > 0 {
        // remove_item takes up to the requested count. Check the same
        // removable units before debiting, while we hold the world exclusively.
        let available = sim.world.peek(FormId::PLAYER_REF).and_then(|p| p.inventory.as_ref()).map_or(0, |inv| inv.free_count(s.chip));
        if (available.max(0) as u32) < staked {
            s.chips = carried(sim, s.chip);
            return false;
        }
        if let Err(e) = sim.world.remove_item(FormId::PLAYER_REF, s.chip, staked as i32) {
            warn!("roulette: the stake of {staked} chips not taken: {e:?}");
            return false;
        }
        s.chips = carried(sim, s.chip);
    }
    s.status = None;
    s.speed = if s.coop.is_some() { CasinoSpeed::X1 } else { s.local_speed };
    s.phase = Phase::Spinning { since: now, clip, pocket };
    stats.spins += 1;
    info!("roulette: spin (Spin_{clip}): {staked} chips on {} bets; the ball will stop in {}; casino speed {}, the spin takes {:.2}s", s.table.bets.len(), rules::pocket_name(pocket), s.speed.name(), s.speed.scale(SPIN_SECONDS));
    true
}

/// At a shared wheel: what the host tells. A spin thrown by anyone is played here, with
/// this player's own bets (none: it watches); a wheel that turns this player away leaves
/// the menu playing alone as in single player.
#[allow(clippy::too_many_arguments)]
fn follow(mut net: ResMut<RouletteNet>, mut screen: ResMut<RouletteScreen>, mut sim: ResMut<SimState>, time: AidTime, mut stats: ResMut<RouletteStats>, mut rated: MessageWriter<RatedSound>, mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>, tables: Option<Res<Tables>>) {
    let Some(s) = screen.0.as_mut() else { return };
    if s.coop.is_none() {
        return;
    }
    if !Tables::in_session(tables.as_deref()) {
        // The session ended under the menu: the wheel is the player's own again.
        s.coop = None;
        return;
    }
    if let Some(why) = net.refused {
        info!("roulette: turned away from the shared wheel ({why:?}): playing alone");
        if let Some(c) = corner.as_deref_mut() {
            c.push(
                match why {
                    Why::Full => tr("The table is full."),
                    Why::Closed => tr("That table is closed."),
                }
                .into(),
            );
        }
        s.coop = None;
        return;
    }
    let me = tables.as_deref().and_then(|t| t.me).unwrap_or(0);
    let Some(c) = s.coop.as_mut() else { return };
    let Some(v) = net.menu_view(c.seen) else { return };
    // A wheel that turns has taken it: its seats are cleared for the next round then.
    let held = v.phase != shared::Phase::Betting || v.seats.iter().any(|x| x.player == me && x.done);
    if ask_dropped(c, held, time.elapsed_secs()) {
        info!("roulette: the host does not hold this player's Finish Bet: it can be pressed again");
    }
    let others: Vec<OtherBets> = v
        .seats
        .iter()
        .filter(|x| x.player != me)
        .map(|x| OtherBets { player: x.player, name: tables.as_deref().map(|t| t.name(x.player)).unwrap_or_default(), bets: x.bets.iter().filter_map(|&(i, a)| shared::point_of(i).map(|p| (p, a))).collect(), done: x.done })
        .collect();
    if c.others != others {
        c.others = others;
    }
    let waiting: Vec<&str> = c.others.iter().filter(|o| !o.bets.is_empty() && !o.done).map(|o| o.name.as_str()).collect();
    let line = (c.asked.is_some() && !waiting.is_empty() && v.phase == shared::Phase::Betting).then(|| trf("Waiting for other bets... ({names})", &[("names", &waiting.join(", "))]));
    if c.wait_line != line {
        c.wait_line = line;
    }
    if c.seen.is_some_and(|seen| v.round <= seen) {
        return;
    }
    // A watcher can be a whole spin behind. Never skip a bettor's settlement.
    if c.watching {
        if let Phase::Spinning { pocket, .. } | Phase::Paid { pocket, .. } = s.phase {
            s.last = Some(pocket);
            s.phase = Phase::Betting;
        }
        c.watching = false;
    }
    match v.phase {
        shared::Phase::Spinning if s.phase == Phase::Betting => {
            // A newly opened menu has sent no bets yet.
            let seat = v.seats.iter().find(|x| c.seen.is_some() && x.player == me && x.in_spin);
            c.seen = Some(v.round);
            c.asked = None;
            c.wait_line = None;
            c.watching = seat.is_none();
            // The local slip may already include a change the host missed.
            s.table.bets.clear();
            if let Some(seat) = seat {
                for &(index, amount) in &seat.bets {
                    if let Some(spot) = shared::point_of(index).and_then(|p| rules::spot(&p)) {
                        s.table.bets.push((spot, amount));
                    }
                }
                if s.table.total() > s.chips {
                    s.table.bets.clear();
                    c.watching = true;
                }
            }
            let (pocket, clip) = (v.pocket, v.clip);
            let others = v.seats.iter().filter(|x| x.player != me && x.in_spin).count();
            let now = time.elapsed_secs();
            info!("roulette: the host throws the ball ({others} other players in): it will stop in {}", rules::pocket_name(pocket));
            if !begin_spin(s, &mut sim, now, pocket, clip, &mut stats) {
                if let Some(c) = s.coop.as_mut() {
                    c.watching = true;
                }
                s.table.bets.clear();
                begin_spin(s, &mut sim, now, pocket, clip, &mut stats);
            }
            rated.write(s.speed.sound(sounds::SPIN));
        }
        shared::Phase::Betting if v.seats.iter().any(|x| x.player == me) => betting_again(c, v.round),
        shared::Phase::Betting => {}
        // A spin told while the last one is still being paid waits for the wheel.
        shared::Phase::Spinning => {}
    }
}

/// The host's wheel is back to betting at `round` without this player's spin having been
/// thrown: the Finish Bet asked just before (the wheel was still paying the last spin, where
/// the host drops it) is not waiting for anything any more, so the player can ask again
/// (a spin that was thrown clears it where it begins).
fn betting_again(c: &mut Coop, round: u32) {
    c.seen = Some(round);
    c.asked = None;
    c.wait_line = None;
}

/// How long a Finish Bet is waited on before the host is taken to have dropped it (seconds)
/// [design: as long as a choice at the shared poker table].
const ASK_AGAIN: f32 = 1.5;

/// Finish Bet was asked [`ASK_AGAIN`] ago and the host does not hold it (`held`: its seat for
/// this player says finished): it was dropped, so the player can press again, and the bets
/// are checked against the host's once more ([`resync`]), as they may have been dropped too.
/// One the host holds waits for the others' bets as long as it takes.
fn ask_dropped(c: &mut Coop, held: bool, now: f32) -> bool {
    if held || c.asked.is_none_or(|t| now - t <= ASK_AGAIN) {
        return false;
    }
    c.asked = None;
    c.synced = None;
    true
}

/// The bets as the host takes them (a bet point's index, its stake): at most
/// [`shared::MAX_BETS`].
fn wire_bets(s: &Session) -> Vec<shared::Bet> {
    s.table.bets.iter().filter_map(|(sp, a)| shared::point_index(&sp.point).map(|i| (i, (*a).min(shared::BET_MAX)))).take(shared::MAX_BETS).collect()
}

/// The host drops bets told while it spins (or over its limits): at each new round of
/// betting, when its seat for this player does not hold what this menu holds, they are told
/// again (and Finish Bet is back for the player to press).
fn resync(mut net: ResMut<RouletteNet>, mut screen: ResMut<RouletteScreen>, tables: Option<Res<Tables>>) {
    let Some(s) = screen.0.as_mut() else { return };
    // Our animation may be behind the host. These chips belong to the
    // previous spin until step has paid it and cleared the slip.
    if s.phase != Phase::Betting {
        return;
    }
    let me = tables.as_deref().and_then(|t| t.me).unwrap_or(0);
    let mine = wire_bets(s);
    let Some(c) = s.coop.as_mut() else { return };
    let Some(round) = net.betting_round(c.seen).filter(|&r| c.synced != Some(r)) else { return };
    c.synced = Some(round);
    let held = net.view.as_ref().and_then(|v| v.seats.iter().find(|x| x.player == me));
    if held.is_some_and(|seat| seat.bets != mine) {
        c.asked = None;
        net.ask(Intent::Bets(round, mine));
    }
}

/// The spin's end: the bets paid, the earnings counted; the result shown, then the next
/// bets (or, banned, the menu closes).
#[allow(clippy::too_many_arguments)]
fn step(time: AidTime, mut screen: ResMut<RouletteScreen>, mut next: ResMut<NextState<PlayState>>, mut sim: ResMut<SimState>, script: Option<ResMut<ScriptState>>, mut stats: ResMut<RouletteStats>, mut rated: MessageWriter<RatedSound>) {
    let Some(s) = screen.0.as_mut() else { return };
    let now = time.elapsed_secs();
    match s.phase {
        Phase::Spinning { since, clip, pocket } if now - since >= s.speed.scale(SPIN_SECONDS) => {
            let staked = s.table.total();
            let (paid, net) = s.table.settle(pocket);
            let back: u32 = paid.iter().map(|p| p.back).sum();
            if back > 0 {
                if let Err(e) = sim.world.add_item(FormId::PLAYER_REF, s.chip, back as i32) {
                    warn!("roulette: winnings of {back} chips not given: {e:?}");
                }
                rated.write(s.speed.sound(sounds::WIN));
            }
            s.chips = carried(&sim, s.chip);
            if net >= 0 {
                stats.won += net as u64;
            } else {
                stats.lost += (-net) as u64;
            }
            if let Some(rt) = script.and_then(|x| x.into_inner().rt.as_mut()).filter(|_| staked > 0) {
                s.earnings = casino::add_earnings(&mut rt.game, s.casino, net, s.max_winnings);
                rt.game.count_stat(fnv_game::misc_stats::ROULETTE_GAMES_PLAYED, 1.0);
                // No Casino Bans: never banned at the max winnings [design: docs/design/tweaks.md].
                if casino::bans_at_max(&rt.game.tweaks, s.earnings, s.max_winnings) {
                    s.banned = true;
                    stats.bans += 1;
                }
            }
            let name = format!("{} {}", rules::pocket_name(pocket), rules::colour(pocket).name());
            let result = match net {
                _ if staked == 0 => String::new(),
                n if n > 0 => casino::with_feel(s.feel(), trf("You win {n} chips.", &[("n", &n)])),
                0 if back > 0 => tr("You break even.").to_string(),
                n => trf("You lose {n} chips.", &[("n", &-n)]),
            };
            info!(
                "roulette: the ball stops in {name}: {} of {} bets win, {back} chips back of {staked}, net {net}; earnings {} of {} (level {}){}; {:.2}s after the spin",
                paid.iter().filter(|p| p.back > 0).count(),
                paid.len(),
                s.earnings,
                s.max_winnings,
                casino::winnings_level(s.earnings, s.max_winnings),
                if s.banned { "; banned" } else { "" },
                now - since
            );
            // The log's line names the pocket in English; the screen's in the chosen language.
            let shown = format!("{} {}", rules::pocket_name(pocket), tr(rules::colour(pocket).name()));
            s.status = Some([shown, if s.banned { trf("{result} You have been banned from {casino}.", &[("result", &result), ("casino", &s.casino_name)]) } else { result }]);
            s.last = Some(pocket);
            s.phase = Phase::Paid { until: now + s.speed.scale(RESULT_SECONDS), since, clip, pocket };
        }
        Phase::Paid { until, .. } if now >= until => {
            if s.banned {
                info!("roulette: closed (banned at {})", s.casino_name);
                next.set(PlayState::Playing);
                return;
            }
            s.phase = Phase::Betting;
            s.bet = s.table.clamp_bet(s.bet.min(s.chips.max(1)));
            if s.chips == 0 {
                info!("roulette: closed (no chips left)");
                next.set(PlayState::Playing);
            }
        }
        _ => {}
    }
}

fn close(mut screen: ResMut<RouletteScreen>, script: Option<ResMut<ScriptState>>, mut net: ResMut<RouletteNet>) {
    let Some(s) = screen.0.take() else { return };
    if s.coop.is_some() {
        net.leave();
    }
    if let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) {
        if rt.game.menu == Some(MENU_ROULETTE) {
            rt.game.close_menu();
        }
    }
}

fn report(mut exit: MessageReader<AppExit>, stats: Res<RouletteStats>) {
    if exit.read().next().is_none() || stats.asked == 0 {
        return;
    }
    let s = &*stats;
    info!(
        "roulette summary: {} asked, {} opened ({} refused); {} bets placed, {} refused; {} spins, {} chips won, {} lost; {} bans",
        s.asked, s.opened, s.refused, s.placed, s.refused_bets, s.spins, s.won, s.lost, s.bans
    );
}

/// [design, #2403] Synthetic logical/ineffective states for detector regressions.
#[cfg(any(test, feature = "report-test-support"))]
#[doc(hidden)]
pub fn report_progress_fixture(step: usize) -> RouletteScreen {
    let mut table = Table::default();
    if step >= 3 {
        table.bets.push((rules::spot("S01").unwrap(), 1));
    }
    RouletteScreen(Some(Session {
        casino: FormId(42),
        casino_name: String::new(),
        chip: FormId(43),
        model: None,
        max_winnings: 1000,
        table,
        bet: if step >= 1 { 2 } else { 1 },
        cursor: if step >= 2 { "S01".into() } else { "S02".into() },
        phase: if step >= 4 { Phase::Spinning { since: step as f32, clip: 1, pocket: 1 } } else { Phase::Betting },
        chips: 100,
        earnings: 0,
        status: None,
        help: None,
        last: None,
        banned: false,
        forced: None,
        rng: ChaCha8Rng::seed_from_u64(step as u64),
        table_ref: None,
        local_speed: CasinoSpeed::default(),
        speed: CasinoSpeed::default(),
        coop: None,
        luck: 5,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fast_guest_plays_and_pays_the_shared_spin_once_at_the_hosts_pace() {
        let mut r = Rig::new();
        r.app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, FormId(43), 100).unwrap();
        let bets = Intent::Bets(0, wire_bets(r.s()));
        r.host.handle(0.0, ME, WHEEL, &bets, &|_| true, None);
        r.host.handle(0.0, ME, WHEEL, &Intent::Spin(0), &|_| true, Some(rules::DOUBLE_ZERO));
        r.tell();
        r.frame(0.0);
        assert_eq!((r.s().local_speed, r.s().speed, r.s().chips), (CasinoSpeed::X3, CasinoSpeed::X1, 95));
        let heard: Vec<_> = r.app.world_mut().resource_mut::<bevy::ecs::message::Messages<RatedSound>>().drain().map(|s| (s.sound, s.rate)).collect();
        assert_eq!(heard, [(sounds::SPIN, 1.0)]);
        r.frame(4.0);
        assert!(matches!(r.s().phase, Phase::Spinning { .. }));
        r.frame(SPIN_SECONDS - 4.0);
        assert_eq!((r.s().last, r.s().chips), (Some(rules::DOUBLE_ZERO), 275));
        r.frame(RESULT_SECONDS - 0.1);
        assert!(matches!(r.s().phase, Phase::Paid { .. }));
        r.host.tick(shared::ROUND_SECONDS);
        r.tell();
        r.frame(0.2);
        assert_eq!(r.s().phase, Phase::Betting);
        assert_eq!((r.s().table.spins, r.s().chips), (1, 275));
    }

    #[test]
    fn a_finish_bet_the_host_dropped_while_spinning_can_be_asked_again() {
        let mut c = Coop { id: 1, seen: Some(3), watching: false, asked: Some(10.0), synced: None, others: Vec::new(), wait_line: Some("Waiting for other bets...".into()) };
        // The host's wheel comes back to betting at round 4 and never threw this player's ball.
        betting_again(&mut c, 4);
        assert_eq!((c.seen, c.asked, c.wait_line.clone()), (Some(4), None, None));
    }
    use fnv_game::casino::Closed;

    const WHEEL: u32 = 0x1234;
    const ME: u8 = 1;

    /// A guest's menu (player 1) at a shared wheel with 5 on S01, and the host's wheels.
    struct Rig {
        app: App,
        host: shared::RouletteHost,
        t: f32,
    }

    impl Rig {
        fn new() -> Rig {
            let mut table = Table::new(1, 100);
            table.place("S01", 5, 100).unwrap();
            let s = Session {
                casino: FormId(7),
                casino_name: String::new(),
                chip: FormId(43),
                model: None,
                max_winnings: 1000,
                table,
                bet: 5,
                cursor: "S01".into(),
                phase: Phase::Betting,
                chips: 100,
                earnings: 0,
                status: None,
                help: None,
                last: None,
                banned: false,
                forced: None,
                rng: ChaCha8Rng::seed_from_u64(1),
                table_ref: None,
                local_speed: CasinoSpeed::X3,
                speed: CasinoSpeed::X3,
                coop: Some(Coop { id: WHEEL, seen: Some(0), watching: false, asked: None, synced: Some(0), others: Vec::new(), wait_line: None }),
                luck: 5,
            };
            let mut tables = Tables { on: true, me: Some(ME), host: false, ..Default::default() };
            tables.names.insert(0, "Host".into());
            tables.names.insert(ME, "Guest".into());
            let mut net = RouletteNet::default();
            net.arrive(WHEEL, 7, 1, 100);
            let mut app = App::new();
            app.init_resource::<Time>()
                .init_resource::<nvf_play::pause::PlayClock>()
                .init_resource::<RouletteStats>()
                .init_resource::<NextState<PlayState>>()
                .insert_resource(net)
                .insert_resource(tables)
                .insert_resource(RouletteScreen(Some(s)))
                .insert_resource(nvf_play::sim::test_world::sim(vec![nvf_play::sim::test_world::item_base(43)], Vec::new()))
                .add_message::<PlaySound>()
                .add_message::<RatedSound>()
                .add_message::<RouletteInput>()
                .add_systems(Update, (follow, resync, apply, step).chain());
            let mut r = Rig { app, host: shared::RouletteHost::default(), t: 0.0 };
            r.link();
            r
        }

        fn frame(&mut self, secs: f32) {
            self.t += secs;
            self.app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(secs));
            self.app.update();
        }

        /// What the menu asked goes to the host, and the wheel, if it changed, is told.
        fn link(&mut self) {
            for (table, intent) in self.asks() {
                assert_eq!(self.host.handle(self.t, ME, table, &intent, &|id| id == 7, None), None);
            }
            self.tell();
        }

        fn tell(&mut self) {
            for (_, v) in self.host.tells() {
                self.app.world_mut().resource_mut::<RouletteNet>().view = Some(v);
            }
        }

        /// What the menu asked, taken off its way to the host.
        fn asks(&mut self) -> Vec<(u32, Intent)> {
            self.app.world_mut().resource_mut::<RouletteNet>().take_out()
        }

        fn receive(&mut self, view: shared::View) {
            let blob = shared::Tell::State(view).encode().unwrap();
            self.app.world_mut().resource_mut::<Tables>().actions_in.push((0, WHEEL, crate::coop_tables::game::ROULETTE, blob));
        }

        fn exiting(&self) -> bool {
            matches!(self.app.world().resource::<NextState<PlayState>>(), NextState::Pending(PlayState::Playing))
        }

        fn s(&self) -> &Session {
            self.app.world().resource::<RouletteScreen>().0.as_ref().unwrap()
        }
    }

    #[test]
    fn a_guest_arriving_during_a_spin_watches_for_free_then_can_bet() {
        let mut r = Rig::new();
        let known = |id| id == 7;
        // The first view to reach the menu is a live spin. Its local five never got in.
        r.app.world_mut().resource_mut::<RouletteScreen>().0.as_mut().unwrap().coop.as_mut().unwrap().seen = None;
        r.host.handle(0.0, ME, WHEEL, &Intent::Leave, &known, None);
        let arrive = Intent::Arrive { visit: 1, casino: 7, min: 1, max: 100 };
        r.host.handle(0.0, 0, WHEEL, &arrive, &known, None);
        r.host.handle(0.0, 0, WHEEL, &Intent::Bets(0, vec![(0, 10)]), &known, None);
        r.host.handle(0.0, 0, WHEEL, &Intent::Spin(0), &known, Some(17));
        r.host.handle(1.0, ME, WHEEL, &arrive, &known, None);
        r.tell();
        r.frame(0.1);
        assert!(matches!(r.s().phase, Phase::Spinning { pocket: 17, .. }));
        assert_eq!((r.s().table.total(), r.s().chips), (0, 100));
        assert!(!r.s().can_place());
        r.frame(0.1);
        assert_eq!(r.app.world().resource::<RouletteStats>().spins, 1);
        r.host.tick(shared::ROUND_SECONDS);
        r.tell();
        r.app.world_mut().write_message(RouletteInput::Place);
        r.frame(0.1);
        assert_eq!((r.s().last, r.s().phase), (Some(17), Phase::Betting));
        assert_eq!((r.s().table.total(), r.s().chips), (5, 100));
        r.link();
        let view = r.host.view(WHEEL).unwrap();
        assert_eq!(view.seats.iter().find(|s| s.player == ME).unwrap().bets, wire_bets(r.s()));
    }

    #[test]
    fn a_locked_slip_cannot_win_on_a_partial_inventory_debit() {
        let mut r = Rig::new();
        let mut sim = nvf_play::sim::test_world::sim(vec![nvf_play::sim::test_world::item_base(43)], Vec::new());
        sim.world.add_item(FormId::PLAYER_REF, FormId(43), 100).unwrap();
        r.app.insert_resource(sim);
        let bets = wire_bets(r.s());
        r.host.handle(0.0, ME, WHEEL, &Intent::Bets(0, bets), &|_| true, None);
        r.host.handle(0.0, ME, WHEEL, &Intent::Spin(0), &|_| true, Some(rules::DOUBLE_ZERO));
        r.app.world_mut().resource_mut::<SimState>().world.remove_item(FormId::PLAYER_REF, FormId(43), 97).unwrap();
        r.tell();
        r.frame(0.1);
        assert_eq!((r.s().table.total(), r.s().chips), (0, 3));
        assert!(r.s().coop.as_ref().unwrap().watching);
        assert!(matches!(r.s().phase, Phase::Spinning { .. }));
        r.frame(SPIN_SECONDS + 0.1);
        assert_eq!(carried(r.app.world().resource::<SimState>(), FormId(43)), 3);
        assert!(matches!(r.s().phase, Phase::Paid { .. }));
        assert_eq!(r.app.world().resource::<RouletteStats>().won, 0);
    }

    #[test]
    fn a_short_solo_stake_stays_editable_until_covered() {
        let mut r = Rig::new();
        let mut sim = nvf_play::sim::test_world::sim(vec![nvf_play::sim::test_world::item_base(43)], Vec::new());
        sim.world.add_item(FormId::PLAYER_REF, FormId(43), 3).unwrap();
        r.app.insert_resource(sim);
        r.app.world_mut().resource_mut::<RouletteScreen>().0.as_mut().unwrap().coop = None;
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(0.1);
        assert_eq!((r.s().phase, r.s().table.total(), r.s().chips), (Phase::Betting, 5, 3));
        assert_eq!(carried(r.app.world().resource::<SimState>(), FormId(43)), 3);
        r.app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, FormId(43), 4).unwrap();
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(0.1);
        assert!(matches!(r.s().phase, Phase::Spinning { .. }));
        assert_eq!(r.s().chips, 2);
    }

    #[test]
    fn a_delayed_edit_and_finish_cannot_stake_the_next_round() {
        let mut r = Rig::new();
        let slip = wire_bets(r.s());
        r.host.handle(0.0, ME, WHEEL, &Intent::Bets(0, slip.clone()), &|_| true, None);
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(0.1);
        let finish = r.asks().pop().unwrap().1;
        r.host.handle(0.0, ME, WHEEL, &finish, &|_| true, Some(17));
        // The menu still sees round zero. Hold both messages until the wheel reopens.
        r.app.world_mut().write_message(RouletteInput::Place);
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(0.1);
        let delayed = r.asks();
        assert_eq!(delayed, [(WHEEL, Intent::Bets(0, wire_bets(r.s()))), (WHEEL, Intent::Spin(0))]);
        r.host.tick(shared::ROUND_SECONDS);
        for (table, intent) in &delayed {
            let decoded = Intent::decode(&intent.encode()).unwrap();
            r.host.handle(shared::ROUND_SECONDS, ME, *table, &decoded, &|_| true, None);
        }
        let v = r.host.view(WHEEL).unwrap();
        assert_eq!((v.phase, v.round), (shared::Phase::Betting, 2));
        assert!(v.seats[0].bets.is_empty());
        // A stale Finish alone must not finish a valid new slip either.
        r.host.handle(14.0, ME, WHEEL, &Intent::Bets(2, slip), &|_| true, None);
        r.host.handle(14.0, ME, WHEEL, &delayed[1].1, &|_| true, None);
        assert_eq!(r.host.view(WHEEL).unwrap().phase, shared::Phase::Betting);
        r.host.handle(14.0, ME, WHEEL, &Intent::Spin(2), &|_| true, None);
        assert_eq!(r.host.view(WHEEL).unwrap().round, 3);
    }

    #[test]
    fn a_local_edit_waits_for_a_current_betting_view() {
        let mut r = Rig::new();
        let slip = wire_bets(r.s());
        r.host.handle(0.0, ME, WHEEL, &Intent::Bets(0, slip), &|_| true, None);
        r.host.handle(0.0, ME, WHEEL, &Intent::Spin(0), &|_| true, Some(17));
        r.tell();
        // The local result has finished showing, but the host still shows the spin.
        let s = r.app.world_mut().resource_mut::<RouletteScreen>().into_inner().0.as_mut().unwrap();
        s.table.bets.clear();
        s.coop.as_mut().unwrap().seen = Some(1);
        r.app.world_mut().write_message(RouletteInput::Place);
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(0.1);
        assert!(r.asks().is_empty());
        r.host.tick(shared::ROUND_SECONDS);
        r.tell();
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(0.1);
        assert_eq!(r.asks(), [(WHEEL, Intent::Bets(2, wire_bets(r.s()))), (WHEEL, Intent::Spin(2))]);
    }

    #[test]
    fn exit_cancels_an_unsent_slip_and_finish() {
        let mut r = Rig::new();
        for cmd in [RouletteInput::Place, RouletteInput::Spin, RouletteInput::Exit] {
            r.app.world_mut().write_message(cmd);
        }
        r.frame(0.1);
        assert_eq!(r.asks(), [(WHEEL, Intent::Leave)]);
        assert!(r.exiting());
    }

    #[test]
    fn exit_waits_for_cancellation_even_without_finish() {
        let mut r = Rig::new();
        r.app.init_resource::<Time<Real>>().add_systems(Update, shared::pump.before(follow));
        r.app.world_mut().write_message(RouletteInput::Place);
        r.frame(0.1);
        let slip = r.asks().pop().unwrap().1;
        r.host.handle(0.0, ME, WHEEL, &slip, &|_| true, None);
        r.app.world_mut().write_message(RouletteInput::Exit);
        r.frame(0.1);
        assert!(!r.exiting());
        assert_eq!(r.asks(), [(WHEEL, Intent::Leave)]); // dropped by the rate guard
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(ASK_AGAIN + 0.1);
        let retry = r.asks();
        assert_eq!(retry, [(WHEEL, Intent::Leave)]);
        r.host.handle(r.t, ME, WHEEL, &retry[0].1, &|_| true, None);
        let cancelled = r.host.tells().pop().unwrap().1;
        assert!(cancelled.seats.is_empty());
        r.receive(cancelled);
        r.frame(0.1);
        assert!(r.exiting());
        assert_eq!(r.app.world().resource::<RouletteStats>().spins, 0);
    }

    #[test]
    fn exit_pays_a_locked_slip_once_before_close_on_either_side_of_the_broadcast() {
        for (same_pump, pocket, balance) in [(true, rules::DOUBLE_ZERO, 275), (false, 17, 95)] {
            let mut r = Rig::new();
            let mut sim = nvf_play::sim::test_world::sim(vec![nvf_play::sim::test_world::item_base(43)], Vec::new());
            sim.world.add_item(FormId::PLAYER_REF, FormId(43), 100).unwrap();
            r.app.init_resource::<Time<Real>>().insert_resource(sim)
                .add_systems(Update, shared::pump.before(follow));
            for cmd in [RouletteInput::Remove, RouletteInput::Place, RouletteInput::Spin] {
                r.app.world_mut().write_message(cmd);
            }
            r.frame(0.1);
            for (table, intent) in r.asks() {
                r.host.handle(0.0, ME, table, &intent, &|_| true, Some(pocket));
            }
            let mut updates = if same_pump { Vec::new() } else { r.host.tells() };
            // Escape before any reply, with another local edit still unsent.
            r.app.world_mut().write_message(RouletteInput::Place);
            r.app.world_mut().write_message(RouletteInput::Exit);
            r.frame(0.1);
            assert!(!r.exiting());
            let leave = r.asks();
            assert_eq!(leave, [(WHEEL, Intent::Leave)]);
            r.host.handle(0.0, ME, WHEEL, &leave[0].1, &|_| true, None);
            updates.extend(r.host.tells());
            let spin = updates.remove(0).1;
            assert!(spin.seats.iter().any(|seat| seat.player == ME && seat.in_spin));
            r.receive(spin.clone());
            r.receive(spin);
            r.host.tick(shared::ROUND_SECONDS);
            let removed = r.host.tells().pop().unwrap().1;
            assert!(removed.seats.is_empty());
            if same_pump {
                r.receive(removed);
            } // Otherwise the result alone should suffice while removal is in flight.
            r.frame(0.1);
            assert!(!r.exiting());
            assert_eq!((r.s().chips, r.s().table.total()), (95, 5));
            r.frame(SPIN_SECONDS + 0.1);
            assert_eq!(carried(r.app.world().resource::<SimState>(), FormId(43)), balance);
            r.frame(RESULT_SECONDS + 0.1);
            r.frame(0.1);
            assert!(r.exiting());
            assert_eq!(r.app.world().resource::<RouletteStats>().spins, 1);
            assert_eq!(r.s().chips, balance);
            assert!(r.app.world().resource::<Tables>().actions_out.is_empty());
        }
    }

    #[test]
    fn a_change_in_flight_cannot_change_the_bet_the_host_spun() {
        let mut r = Rig::new();
        let mut sim = nvf_play::sim::test_world::sim(vec![nvf_play::sim::test_world::item_base(43)], Vec::new());
        sim.world.add_item(FormId::PLAYER_REF, FormId(43), 100).unwrap();
        r.app.insert_resource(sim);
        let locked = wire_bets(r.s());
        r.host.handle(0.0, ME, WHEEL, &Intent::Bets(0, locked), &|_| true, None);
        r.host.handle(0.0, ME, WHEEL, &Intent::Spin(0), &|_| true, Some(rules::DOUBLE_ZERO));
        r.app.world_mut().write_message(RouletteInput::Place);
        r.frame(0.1);
        assert_eq!(r.s().table.total(), 10);
        r.link();
        r.frame(0.1);
        assert_eq!((r.s().table.total(), r.s().chips), (5, 95));
        r.frame(SPIN_SECONDS + 0.1);
        assert_eq!(r.s().chips, 275);
    }

    #[test]
    fn the_shared_slip_cannot_show_a_spot_that_will_not_fit() {
        let mut r = Rig::new();
        let world = r.app.world_mut();
        let s = world.resource_mut::<RouletteScreen>().into_inner().0.as_mut().unwrap();
        s.table.bets.clear();
        let points = rules::points();
        for point in &points[..shared::MAX_BETS] {
            s.table.place(point, 1, 100).unwrap();
        }
        s.cursor = points[shared::MAX_BETS].clone();
        assert!(!s.can_place());
        world.write_message(RouletteInput::Place);
        r.frame(0.1);
        assert_eq!(r.s().table.bets.len(), shared::MAX_BETS);
    }

    #[test]
    fn a_finish_bet_the_host_dropped_can_be_pressed_again_and_the_bets_are_told_again() {
        let mut r = Rig::new();
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(0.1);
        assert_eq!(r.asks(), vec![(WHEEL, Intent::Spin(0))], "asked, and lost before the host took it");
        r.frame(1.0);
        assert!(!r.s().can_finish(), "still waited on");
        assert!(r.asks().is_empty());
        r.frame(1.0);
        assert!(r.s().can_finish(), "the host does not hold it: Finish Bet is back");
        // The host never heard this player's bets either: they go out again.
        r.link();
        assert_eq!(r.host.view(WHEEL).unwrap().seats[0].bets, wire_bets(r.s()));
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(0.1);
        r.link();
        assert_eq!(r.host.view(WHEEL).unwrap().phase, shared::Phase::Spinning, "the second press throws the ball");
    }

    #[test]
    fn reopening_betting_does_not_send_an_unpaid_spin_as_new_bets() {
        let mut r = Rig::new();
        let locked = wire_bets(r.s());
        r.host.handle(0.0, ME, WHEEL, &Intent::Bets(0, locked), &|_| true, None);
        r.host.handle(0.0, ME, WHEEL, &Intent::Spin(0), &|_| true, Some(17));
        r.host.tick(shared::ROUND_SECONDS);
        r.tell();
        let s = r.app.world_mut().resource_mut::<RouletteScreen>().into_inner().0.as_mut().unwrap();
        s.phase = Phase::Spinning { since: 0.0, pocket: 17, clip: 1 };
        s.coop.as_mut().unwrap().seen = Some(1);
        r.frame(0.1);
        assert!(r.asks().is_empty());
        assert_eq!(r.s().table.total(), 5);
    }

    #[test]
    fn a_finish_bet_the_host_holds_waits_for_the_others() {
        let mut r = Rig::new();
        // Another player has a bet down and has not finished.
        r.host.handle(r.t, 0, WHEEL, &Intent::Arrive { visit: 1, casino: 7, min: 1, max: 100 }, &|id| id == 7, None);
        r.host.handle(r.t, 0, WHEEL, &Intent::Bets(0, vec![(0, 10)]), &|id| id == 7, None);
        let mine = wire_bets(r.s());
        r.host.handle(r.t, ME, WHEEL, &Intent::Bets(0, mine), &|id| id == 7, None);
        r.tell();
        r.app.world_mut().write_message(RouletteInput::Spin);
        r.frame(0.1);
        r.link();
        for _ in 0..10 {
            r.frame(1.0);
        }
        assert!(!r.s().can_finish(), "the host holds it: no second ask");
        assert!(r.s().coop.as_ref().unwrap().wait_line.is_some(), "the player is told who is waited for");
        assert!(r.asks().is_empty());
    }

    #[test]
    fn two_bet_rounds_in_one_update_pay_in_order() {
        let mut r = Rig::new();
        let mut sim = nvf_play::sim::test_world::sim(vec![nvf_play::sim::test_world::item_base(43)], Vec::new());
        sim.world.add_item(FormId::PLAYER_REF, FormId(43), 100).unwrap();
        r.app.init_resource::<Time<Real>>().insert_resource(sim)
            .add_systems(Update, shared::pump.before(follow));
        let bets = wire_bets(r.s());
        for (now, pocket) in [(0.0, rules::DOUBLE_ZERO), (shared::ROUND_SECONDS, 17)] {
            let round = r.host.view(WHEEL).unwrap().round;
            r.host.handle(now, ME, WHEEL, &Intent::Bets(round, bets.clone()), &|_| true, None);
            r.host.handle(now, ME, WHEEL, &Intent::Spin(round), &|_| true, Some(pocket));
            let spin = r.host.view(WHEEL).unwrap();
            r.host.tick(now + shared::ROUND_SECONDS);
            for v in [spin.clone(), spin, r.host.view(WHEEL).unwrap()] {
                let blob = shared::Tell::State(v).encode().unwrap();
                r.app.world_mut().resource_mut::<Tables>().actions_in.push((0, WHEEL, crate::coop_tables::game::ROULETTE, blob));
            }
        }
        for balance in [275, 270] {
            r.frame(0.1);
            r.frame(SPIN_SECONDS + 0.1);
            assert_eq!(r.s().chips, balance);
            r.frame(RESULT_SECONDS + 0.1);
        }
        r.frame(0.1);
        assert_eq!(r.app.world().resource::<RouletteStats>().spins, 2);
    }

    #[test]
    fn a_spin_and_reopened_betting_in_one_batch_still_cost_the_bettor_once() {
        let mut r = Rig::new();
        let mut sim = nvf_play::sim::test_world::sim(vec![nvf_play::sim::test_world::item_base(43)], Vec::new());
        sim.world.add_item(FormId::PLAYER_REF, FormId(43), 100).unwrap();
        r.app.init_resource::<Time<Real>>().insert_resource(sim).add_systems(Update, shared::pump.before(follow));
        let bets = wire_bets(r.s());
        r.host.handle(0.0, ME, WHEEL, &Intent::Bets(0, bets), &|_| true, None);
        r.host.handle(0.0, ME, WHEEL, &Intent::Spin(0), &|_| true, Some(17));
        let spin = r.host.view(WHEEL).unwrap();
        r.host.tick(shared::ROUND_SECONDS);
        for v in [spin.clone(), spin, r.host.view(WHEEL).unwrap()] {
            let blob = shared::Tell::State(v).encode().unwrap();
            r.app.world_mut().resource_mut::<Tables>().actions_in.push((0, WHEEL, crate::coop_tables::game::ROULETTE, blob));
        }
        r.frame(0.1);
        assert!(matches!(r.s().phase, Phase::Spinning { pocket: 17, .. }));
        assert_eq!(r.s().chips, 95);
        r.frame(0.1);
        assert_eq!(r.app.world().resource::<RouletteStats>().spins, 1);
    }

    #[test]
    fn a_shared_wheel_says_nothing_of_luck() {
        let mut r = Rig::new();
        let mut screen = r.app.world_mut().resource_mut::<RouletteScreen>();
        let s = screen.0.as_mut().unwrap();
        s.luck = 10;
        assert_eq!(s.feel(), None);
        s.coop = None;
        assert_eq!(s.feel(), Some(casino::Feel::Lucky));
    }

    #[test]
    fn the_aid_reads_its_steps() {
        let s = parse_aid("1:chips:500,2:open,3:bet:25,4:at:d12,5:place,6:pocket:37,7:spin,8:exit,9:open:00140521,10:chips:9:140521").unwrap();
        assert_eq!(s[0], (1.0, AidStep::Chips(500, THE_TOPS)));
        assert_eq!(s[1], (2.0, AidStep::Open(THE_TOPS, 1, 200)));
        assert_eq!(s[2], (3.0, AidStep::Input(RouletteInput::Bet(25))));
        assert_eq!(s[3], (4.0, AidStep::Input(RouletteInput::At("D12".into()))));
        assert_eq!(s[5], (6.0, AidStep::Input(RouletteInput::Pocket(37))));
        assert_eq!(s[8], (9.0, AidStep::Open(0x0014_0521, 1, 200)));
        assert_eq!(s[9], (10.0, AidStep::Chips(9, 0x0014_0521)));
        assert!(parse_aid("1:at:Z9").is_err());
        assert!(parse_aid("1:pocket:38").is_err());
        assert!(parse_aid("1:deal").is_err());
    }

    /// A spin of the wheel on `pocket`, started at 0, at `speed`: the screen, stepped to `until`.
    fn spun(speed: CasinoSpeed, pocket: u8, until: f32) -> RouletteScreen {
        spun_sounds(speed, pocket, until).0
    }

    /// As `spun`, with the sounds the step asked for.
    fn spun_sounds(speed: CasinoSpeed, pocket: u8, until: f32) -> (RouletteScreen, Vec<RatedSound>) {
        let chip = FormId(0x300);
        let mut table = Table::new(1, 100);
        table.bets.push((rules::spot("S01").unwrap(), 5));
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<nvf_play::pause::PlayClock>()
            .init_resource::<RouletteStats>()
            .init_resource::<NextState<PlayState>>()
            .insert_resource(nvf_play::sim::test_world::sim(vec![nvf_play::sim::test_world::item_base(0x300)], Vec::new()))
            .insert_resource(RouletteScreen(Some(Session {
                casino: FormId(42),
                casino_name: String::new(),
                chip,
                model: None,
                max_winnings: 0,
                table,
                bet: 5,
                cursor: FIRST_POINT.into(),
                phase: Phase::Spinning { since: 0.0, clip: 1, pocket },
                chips: 100,
                earnings: 0,
                status: None,
                help: None,
                last: None,
                banned: false,
                forced: None,
                rng: ChaCha8Rng::seed_from_u64(1),
                table_ref: None,
                coop: None,
                luck: 5,
                local_speed: speed,
                speed,
            })))
            .add_message::<PlaySound>()
            .add_message::<RatedSound>()
            .add_systems(Update, step);
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(until));
        app.update();
        let sounds = app.world_mut().resource_mut::<bevy::ecs::message::Messages<RatedSound>>().drain().collect();
        (std::mem::take(app.world_mut().resource_mut::<RouletteScreen>().into_inner()), sounds)
    }

    #[test]
    fn casino_speed_ends_the_spin_and_the_result_sooner_with_the_same_pocket() {
        // 4 s in: the original's spin (9.83 s) is still turning, at 3x (3.28 s) it is over.
        let slow = spun(CasinoSpeed::X1, 17, 4.0);
        let fast = spun(CasinoSpeed::X3, 17, 4.0);
        assert!(matches!(slow.0.as_ref().unwrap().phase, Phase::Spinning { .. }));
        let Some(Session { phase: Phase::Paid { until, pocket, .. }, last, .. }) = fast.0 else { panic!("the fast spin is paid by 4 s") };
        assert_eq!((pocket, last), (17, Some(17)), "the pocket is the spin's own");
        // The result shows a third as long: 1 s, not 3 s.
        assert!((until - (4.0 + CasinoSpeed::X3.scale(RESULT_SECONDS))).abs() < 1e-4, "until {until}");
        // The same pocket pays the same whatever the speed once both are over.
        let (a, b) = (spun(CasinoSpeed::X1, 17, 10.0).0.unwrap(), spun(CasinoSpeed::X3, 17, 10.0).0.unwrap());
        assert_eq!((a.chips, a.status), (b.chips, b.status));
    }

    #[test]
    fn the_result_sound_plays_at_the_scaled_end_of_the_spin_at_the_speeds_rate() {
        // A pocket the 5 chips on S01 win on, found by trying them.
        let pocket = (0..38).find(|&p| !spun_sounds(CasinoSpeed::X1, p, 10.0).1.is_empty()).expect("a pocket pays");
        for speed in CasinoSpeed::ALL {
            let end = speed.scale(SPIN_SECONDS);
            let (_, before) = spun_sounds(speed, pocket, end - 0.05);
            let (_, after) = spun_sounds(speed, pocket, end + 0.05);
            assert!(before.is_empty(), "{speed:?}: not before the scaled end ({end} s)");
            assert_eq!(after.len(), 1, "{speed:?}");
            assert_eq!((after[0].sound, after[0].rate), (sounds::WIN, speed.factor()), "{speed:?}");
        }
        // At 3x the sound comes a third as soon as at 1x.
        assert!((CasinoSpeed::X3.scale(SPIN_SECONDS) - SPIN_SECONDS / 3.0).abs() < 1e-5);
    }

    #[test]
    fn the_aid_opens_a_wheel_with_its_limits() {
        let s = parse_aid("1:open:00144C3F:5:50,2:open:140521,3:open").unwrap();
        assert_eq!(s[0], (1.0, AidStep::Open(0x0014_4C3F, 5, 50)));
        assert_eq!(s[1], (2.0, AidStep::Open(0x0014_0521, 1, 200)));
        assert_eq!(s[2], (3.0, AidStep::Open(THE_TOPS, 1, 200)));
        assert!(parse_aid("1:open:00144C3F:5").is_err());
        assert!(parse_aid("1:open:00144C3F:5:x").is_err());
        assert!(parse_aid("1:open:00144C3F:5:50:9").is_err());
    }

    #[test]
    fn closed_lines_say_why() {
        assert!(casino::closed_line(Closed::NoChips, "The Kegs").contains("The Kegs chips"));
        assert!(casino::closed_line(Closed::Banned, "The Kegs").contains("banned"));
    }
}
