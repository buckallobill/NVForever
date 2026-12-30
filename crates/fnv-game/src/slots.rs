//! Slot machines at the casinos (docs/spec-notes/slots.md): the reels laid out from the
//! casino record's reel stops, a spin, the payline's payout as the original pays it, and the
//! bet's limits. The casino record, the player's earnings and the
//! winnings levels are `crate::casino`'s; the engine draws the menu (nvf-minigames `slots`).

use crate::game::Game;
use fnv_sim::FormId;
use rand_chacha::ChaCha8Rng;
use rand_core::RngCore;

/// The help message shown the first time the menu opens (slots.md §5) [observed:
/// FalloutNV.esm MESG `HelpSlots`, flags Message Box and Auto Display].
pub const HELP_MESSAGE: FormId = FormId(0x0017_2096);
/// The menu's code to scripts (slots.md §1) [documented: GECK wiki MenuMode /
/// `fnv_ui::value::MENU_CLASSES`, `SlotMachineMenu = 1080`].
pub const MENU_CODE: u16 = 1080;
/// Symbols on a reel: 1 to 6 and W [documented: GECK wiki GetCasinoReelStops].
pub const SYMBOLS: usize = 7;
/// The winning symbol W, the seventh (index 6) [documented: same page].
pub const W: u8 = 6;
/// Stops on a reel [documented: "must equal 14", same page].
pub const STOPS: usize = 14;
/// Reels.
pub const REELS: usize = 3;
/// What three of each symbol 1 to 6 win, times the bet and on top of it [observed: the
/// original's spins and pictures of its reels, slots.md §3; its payout screen lists 80 and 160
/// for the last two, which it never paid].
pub const THREE_PAY: [u32; 6] = [10, 20, 30, 40, 60, 100];
/// What one, two and three W (cherries) on the line win, on whichever reels they are, times the
/// bet and on top of it [observed: the same].
pub const W_PAY: [u32; 3] = [2, 5, 10];
/// What the machine's payout list says three of each symbol 1 to 6 pay [observed: the payout
/// screen of `NV_SlotMachine-Minigame.NIF`]: its last two are not what the original pays
/// ([`THREE_PAY`]). Kept as the original shows it [design, slots.md §3].
pub const THREE_LISTED: [u32; 6] = [10, 20, 30, 40, 80, 160];
/// The symbols' names, by what their pictures show (slots.md §2) [observed: the CSNO ICON
/// order and the textures].
pub const NAMES: [&str; SYMBOLS] = ["Bell", "BAR", "Seven", "Lemon", "Grapes", "Orange", "Cherry"];
const PLURALS: [&str; SYMBOLS] = ["bells", "BARs", "sevens", "lemons", "grapes", "oranges", "cherries"];

/// A symbol's name in the plural ("oranges").
pub fn plural(symbol: u8) -> &'static str {
    PLURALS.get(symbol as usize).copied().unwrap_or("?")
}

/// The reel's stops, the symbol (0 to 6) at each, from the record's counts: dealt out in
/// turn, each symbol while it has stops left (slots.md §3) [hypothesis: the order is not
/// in the data]. Counts that do not add up to 14 are kept as they are (a reel of their
/// sum); none at all gives two of each [documented: the shipped records' 2 2 2 2 2 2 2].
pub fn reel(stops: &[u32; SYMBOLS]) -> Vec<u8> {
    let mut left = *stops;
    if left.iter().all(|&n| n == 0) {
        left = [2; SYMBOLS];
    }
    let mut out = Vec::new();
    while left.iter().any(|&n| n > 0) {
        for (s, n) in left.iter_mut().enumerate() {
            if *n > 0 {
                *n -= 1;
                out.push(s as u8);
            }
        }
    }
    out
}

/// The original's odds by Luck (casino-luck.md §5) [observed: the reels' stops in pictures;
/// hypothesis: the rule, which passed a test on 27,000 new spins]. Its reels show 7
/// symbols and 6 blanks, each as likely: how many of the 13 x 13 x 13 ways show one cherry,
/// two cherries and three of a kind.
const PLAIN: [f64; 3] = [3.0 * 12.0 * 12.0, 3.0 * 12.0, 7.0];
const WAYS: f64 = 13.0 * 13.0 * 13.0;
/// Below Luck 5 each level takes this share of the wins away.
const UNLUCKY: f64 = 0.1;
/// From Luck 5 a spin is dealt by Luck itself with chance ((Luck - 4) / 12)², always with these
/// shares of one cherry, two cherries and three of a kind; the rest is lost.
const DEALT: [f64; 3] = [0.62, 0.04, 0.14];
/// The part of those of which the machine says "You feel lucky.", from Luck 6.
const SAID: [f64; 3] = [0.60, 0.0, 0.13];

/// The chance that Luck deals the spin itself.
fn dealt(luck: u8) -> f64 {
    (f64::from(luck.clamp(4, 10) - 4) / 12.0).powi(2)
}

/// A line's kind, for the odds by Luck: nothing, one cherry, two cherries, three of a kind.
fn kind(line: [u8; REELS]) -> usize {
    match multiple(line) {
        0 => 0,
        m if m == W_PAY[0] => 1,
        m if m == W_PAY[1] => 2,
        _ => 3,
    }
}

/// [`kinds`] of the shipped reels, two stops of each symbol.
const SHIPPED: [u32; 4] = [1680, 864, 144, 56];

/// How many of the reels' stops, taken three at a time, show each kind of line.
fn kinds(reel: &[u8]) -> [u32; 4] {
    let mut n = [0; 4];
    for i in 0..reel.len().pow(REELS as u32) {
        n[kind(line_at(reel, stops_at(reel.len(), i)))] += 1;
    }
    n
}

/// The `i`th of the ways three reels of `n` stops can stand.
fn stops_at(n: usize, i: usize) -> [usize; REELS] {
    [i % n, i / n % n, i / n / n]
}

/// A number from 0 up to 1.
fn unit(rng: &mut ChaCha8Rng) -> f64 {
    f64::from(rng.next_u32()) / (f64::from(u32::MAX) + 1.0)
}

/// Each stop as likely.
fn any_stops(rng: &mut ChaCha8Rng, reel_len: usize) -> [usize; REELS] {
    let n = reel_len.max(1) as u32;
    [(); REELS].map(|()| (rng.next_u32() % n) as usize)
}

/// A spin at the original's plain odds (casino-luck.md §5, point 1), with no Luck in it
/// [design: a shared machine's, whose host does not know the player's Luck; alone,
/// [`spin_with_luck`]]. Not every stop as likely: these reels show no blanks, so cherries,
/// which pay on any reel, would come far more often than the original's.
pub fn spin(rng: &mut ChaCha8Rng, reel: &[u8]) -> [usize; REELS] {
    let roll = unit(rng);
    land(rng, reel, roll, PLAIN.map(|p| p / WAYS), |_, _| false).0
}

/// A spin at the player's Luck level (`crate::casino::luck_level`, casino-luck.md §5), and
/// whether a win of it opens with "You feel lucky.". The kind of line is drawn first, plainly
/// or by Luck, then one of the stops that show such a line, each as likely. A record with
/// other reel stops moves the odds by as much as its reels make a kind likelier or rarer than
/// the shipped reels [design: every shipped casino has two stops of each symbol].
pub fn spin_with_luck(rng: &mut ChaCha8Rng, reel: &[u8], luck: u8) -> ([usize; REELS], bool) {
    let (lucky, roll) = (unit(rng) < dealt(luck), unit(rng));
    let stands = 1.0 - UNLUCKY * f64::from(5 - luck.clamp(1, 5));
    let odds: [f64; 3] = std::array::from_fn(|k| if lucky { DEALT[k] } else { stands * PLAIN[k] / WAYS });
    land(rng, reel, roll, odds, |k, at| lucky && luck > 5 && at < SAID[k] / DEALT[k])
}

/// Where the reels stop for a `roll` from 0 up to 1 at these odds of one cherry, two cherries and
/// three of a kind, and what `said` answers for the kind won and where in its share the roll fell.
fn land(rng: &mut ChaCha8Rng, reel: &[u8], mut roll: f64, odds: [f64; 3], said: impl Fn(usize, f64) -> bool) -> ([usize; REELS], bool) {
    if reel.is_empty() {
        return ([0; REELS], false);
    }
    let n = reel.len();
    let (here, all) = (kinds(reel), n.pow(REELS as u32) as f64);
    let share = |k: usize| odds[k] * (f64::from(here[k + 1]) / all) / (f64::from(SHIPPED[k + 1]) / STOPS.pow(REELS as u32) as f64);
    // Reels with next to nothing but winning lines: no more than certain.
    roll *= (0..3).map(share).sum::<f64>().max(1.0);
    let (mut want, mut told) = (0, false);
    for k in 0..3 {
        if roll < share(k) {
            want = k + 1;
            told = said(k, roll / share(k));
            break;
        }
        roll -= share(k);
    }
    if here[want] == 0 {
        // Reels that always pay have no losing line to show.
        return (any_stops(rng, n), false);
    }
    let nth = rng.next_u32() % here[want];
    let mut showing = (0..n.pow(REELS as u32)).map(|i| stops_at(n, i)).filter(|&s| kind(line_at(reel, s)) == want);
    (showing.nth(nth as usize).unwrap_or([0; REELS]), told)
}

/// The payline's symbols with the reels stopped at `stops`.
pub fn line_at(reel: &[u8], stops: [usize; REELS]) -> [u8; REELS] {
    stops.map(|s| reel.get(s % reel.len().max(1)).copied().unwrap_or(0))
}

/// The stop on `reel` that shows `symbol`, the first one (for the test aid).
pub fn stop_of(reel: &[u8], symbol: u8) -> Option<usize> {
    reel.iter().position(|&s| s == symbol)
}

/// What a line wins, times the bet and on top of it: three of a symbol 1 to 6 its number, else
/// by the W on it, whichever reels they are on (slots.md §3); 0 for nothing.
pub fn multiple(line: [u8; REELS]) -> u32 {
    if line[0] == line[1] && line[1] == line[2] && line[0] != W {
        return THREE_PAY.get(line[0] as usize).copied().unwrap_or(0);
    }
    match cherries(line) {
        0 => 0,
        n => W_PAY[n - 1],
    }
}

/// What a spin changes the player's chips by: a win adds the bet times its number and the bet
/// stays the player's, a loss takes the bet [observed: slots.md §3].
pub fn net(bet: u32, multiple: u32) -> i64 {
    match multiple {
        0 => -i64::from(bet),
        m => i64::from(bet) * i64::from(m),
    }
}

/// How many W the line shows.
fn cherries(line: [u8; REELS]) -> usize {
    line.iter().filter(|&&s| s == W).count()
}

/// The line's win in words ("Three oranges", "One cherry"), none for a loss.
pub fn win_name(line: [u8; REELS]) -> Option<String> {
    win_words(line).map(str::to_string)
}

/// Three of a kind, each as one whole text, so a language file can have a line for it
/// (#3146: a text put together from "Three" and a plural cannot be translated).
const THREES: [&str; SYMBOLS] = ["Three bells", "Three BARs", "Three sevens", "Three lemons", "Three grapes", "Three oranges", "Three cherries"];

/// [`win_name`] as one of a fixed set of texts, each a key of the language files.
pub fn win_words(line: [u8; REELS]) -> Option<&'static str> {
    if multiple(line) == 0 {
        return None;
    }
    if line[0] == line[1] && line[1] == line[2] {
        return Some(THREES.get(line[0] as usize).copied().unwrap_or("?"));
    }
    Some(if cherries(line) == 1 { "One cherry" } else { "Two cherries" })
}

/// The payout list's rows, as the original's payout screen has them: the symbols each row shows
/// and the number beside it (slots.md §3), which for the last two threes is not what is paid.
pub fn payout_rows() -> Vec<(Vec<u8>, u32)> {
    let mut rows: Vec<(Vec<u8>, u32)> = (0..6u8).map(|s| (vec![s; 3], THREE_LISTED[s as usize])).collect();
    for (n, pay) in W_PAY.iter().enumerate() {
        rows.push((vec![W; n + 1], *pay));
    }
    rows
}

/// The machine's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub min_bet: u32,
    pub max_bet: u32,
}

impl Limits {
    pub fn new(min_bet: u32, max_bet: u32) -> Limits {
        let min_bet = min_bet.max(1);
        Limits { min_bet, max_bet: max_bet.max(min_bet) }
    }

    /// The largest bet with `chips` carried (the minimum when fewer).
    pub fn top(&self, chips: u32) -> u32 {
        self.max_bet.min(chips).max(self.min_bet)
    }

    pub fn clamp(&self, bet: u32, chips: u32) -> u32 {
        bet.clamp(self.min_bet, self.top(chips))
    }

    /// One step up or down: by 1 under 10, 5 under 50, 25 from there (as blackjack's,
    /// blackjack.md §5) [design].
    pub fn step(&self, bet: u32, up: bool, chips: u32) -> u32 {
        let step = |b: u32| if b < 10 { 1 } else if b < 50 { 5 } else { 25 };
        let next = if up { bet + step(bet) } else { bet.saturating_sub(step(bet.saturating_sub(1))) };
        self.clamp(next, chips)
    }
}

/// The help message to show as the menu opens, the first time only (as roulette's).
pub fn first_help(g: &mut Game) -> Option<(String, String)> {
    // The player's tweak: no first-time help [design: docs/design/tweaks.md].
    if g.player.slots_help_shown || g.tweaks.no_tutorials {
        return None;
    }
    let m = g.data.messages.get(&HELP_MESSAGE)?;
    let text = m.text.clone()?;
    g.player.slots_help_shown = true;
    Some((m.title.clone().unwrap_or_default(), text))
}

/// A win's celebration in seconds for a line paying `multiple` times the bet: 0 on a
/// loss, 0.8 s at 2 x growing with the prize to 3 s from about 90 x (three oranges) [design: length scales with the prize, up to 3 seconds, small wins get a short one;
/// the curve].
pub fn celebration(multiple: u32) -> f32 {
    if multiple == 0 {
        return 0.0;
    }
    (0.4 + 0.4 * (multiple as f32).log2()).clamp(0.8, 3.0)
}

/// A request from ShowSlotMachineMenuParams (slots.md §1); the engine opens the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotsRequest {
    pub casino: FormId,
    pub min_bet: u32,
    pub max_bet: u32,
    /// 0: the casino's own.
    pub max_winnings: u32,
    /// The reference whose script asked (the slot machine activated), if any: the engine
    /// seats the player at it.
    pub machine: Option<FormId>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand_core::SeedableRng;

    #[test]
    fn celebrations_grow_with_the_prize_to_three_seconds() {
        assert_eq!(celebration(0), 0.0);
        assert!((celebration(2) - 0.8).abs() < 1e-5);
        assert_eq!(celebration(100), 3.0);
        let mut last = 0.0;
        for m in [2, 5, 10, 20, 30, 40, 60] {
            let s = celebration(m);
            assert!(s > last && s <= 3.0, "{m}: {s}");
            last = s;
        }
    }

    #[test]
    fn the_record_stops_make_the_reel() {
        let r = reel(&[2; 7]);
        assert_eq!(r.len(), STOPS);
        assert_eq!(r, vec![0, 1, 2, 3, 4, 5, 6, 0, 1, 2, 3, 4, 5, 6]);
        let skew = reel(&[4, 1, 1, 1, 1, 3, 3]);
        assert_eq!(skew.len(), 14);
        assert_eq!(skew.iter().filter(|&&s| s == 0).count(), 4);
        assert_eq!(skew.iter().filter(|&&s| s == W).count(), 3);
        assert_eq!(reel(&[0; 7]).len(), 14);
        assert_eq!(stop_of(&r, 5), Some(5));
    }

    #[test]
    fn lines_pay_as_in_the_original() {
        assert_eq!(multiple([0, 0, 0]), 10);
        assert_eq!(multiple([1, 1, 1]), 20);
        assert_eq!(multiple([2, 2, 2]), 30);
        assert_eq!(multiple([3, 3, 3]), 40);
        assert_eq!(multiple([4, 4, 4]), 60);
        assert_eq!(multiple([5, 5, 5]), 100);
        assert_eq!(multiple([W, 0, 0]), 2);
        assert_eq!(multiple([W, W, 3]), 5);
        assert_eq!(multiple([W, W, W]), 10);
        // Cherries count on any reel.
        for (line, pays, name) in [([0, W, 1], 2, "One cherry"), ([0, 0, W], 2, "One cherry"), ([0, W, W], 5, "Two cherries"), ([W, 0, W], 5, "Two cherries")] {
            assert_eq!((multiple(line), win_words(line)), (pays, Some(name)), "{line:?}");
        }
        assert_eq!(multiple([0, 0, 1]), 0);
        assert_eq!(win_name([5, 5, 5]).as_deref(), Some("Three oranges"));
        assert_eq!(win_name([W, 2, 2]).as_deref(), Some("One cherry"));
        assert_eq!(win_name([W, W, W]).as_deref(), Some("Three cherries"));
        assert_eq!(win_name([1, 2, 3]), None);
        // Each three of a kind is the plural's own text (#3146).
        for s in 0..SYMBOLS as u8 {
            assert_eq!(win_words([s; 3]).map(str::to_string), Some(format!("Three {}", plural(s))));
        }
        // The list shows the original's numbers, two of them not what is paid (slots.md §3).
        assert_eq!(payout_rows().iter().map(|r| r.1).collect::<Vec<_>>(), [10, 20, 30, 40, 80, 160, 2, 5, 10]);
    }

    #[test]
    fn bets_step_within_the_limits_and_the_chips() {
        let l = Limits::new(1, 75);
        assert_eq!(l.step(1, true, 500), 2);
        assert_eq!(l.step(50, true, 500), 75);
        assert_eq!(l.step(75, true, 500), 75);
        assert_eq!(l.step(10, false, 500), 9);
        assert_eq!(l.step(45, true, 30), 30);
        assert_eq!(l.top(500), 75);
        assert_eq!(l.top(20), 20);
        assert_eq!(l.top(0), 1);
        assert_eq!(Limits::new(0, 0), Limits { min_bet: 1, max_bet: 1 });
    }

    /// Shares of losses, single cherries, two cherries and threes over `n` spins.
    fn shares(r: &[u8], luck: u8, n: usize) -> [f64; 4] {
        let mut rng = ChaCha8Rng::seed_from_u64(21);
        let mut c = [0.0; 4];
        for _ in 0..n {
            c[kind(line_at(r, spin_with_luck(&mut rng, r, luck).0))] += 1.0;
        }
        c.map(|x| x / n as f64)
    }

    #[test]
    fn luck_gives_the_originals_odds() {
        let r = reel(&[2; 7]);
        assert_eq!(kinds(&r), SHIPPED);
        // The original's spins at Luck 1 to 10 (casino-luck.md §2): all, one cherry, of these
        // with "You feel lucky.", two cherries, three of a kind, of these with it.
        let counts: [[u32; 6]; 10] = [
            [8_000, 950, 0, 85, 15, 0],
            [8_000, 1_150, 0, 91, 23, 0],
            [8_120, 1_249, 0, 123, 22, 0],
            [8_000, 1_369, 0, 126, 23, 0],
            [10_180, 2_092, 0, 200, 32, 0],
            [14_000, 2_967, 217, 231, 101, 51],
            [14_000, 3_188, 579, 262, 156, 100],
            [16_000, 3_935, 1_024, 313, 251, 185],
            [14_000, 3_787, 1_480, 275, 414, 349],
            [20_000, 5_962, 2_954, 441, 753, 657],
        ];
        let mut rng = ChaCha8Rng::seed_from_u64(10500);
        for (i, want) in counts.iter().enumerate() {
            let (luck, n) = (i as u8 + 1, 40_000);
            let mut got = [0.0; 6];
            for _ in 0..n {
                let (stops, said) = spin_with_luck(&mut rng, &r, luck);
                let k = kind(line_at(&r, stops));
                assert!(!said || luck > 5 && (k == 1 || k == 3));
                got[[0, 1, 3, 4][k]] += 1.0 / n as f64;
                if said {
                    got[[0, 2, 0, 5][k]] += 1.0 / n as f64;
                }
            }
            for (g, w) in got.iter().zip(want).skip(1) {
                assert!((g - f64::from(*w) / f64::from(want[0])).abs() < 0.013, "Luck {luck}: {got:?} against {want:?}");
            }
        }
    }

    #[test]
    fn a_records_reels_still_count() {
        // More cherries on the reels: more cherries on the line. None: none.
        let (plain, many, none) = (reel(&[2; 7]), reel(&[1, 2, 2, 2, 2, 1, 4]), reel(&[3, 3, 2, 2, 2, 2, 0]));
        let (p, m, z) = (shares(&plain, 5, 20_000), shares(&many, 5, 20_000), shares(&none, 5, 20_000));
        // Four stops instead of two: one cherry on 1,200 of the 2,744 ways instead of 864, two on 480
        // instead of 144.
        assert!((m[1] / p[1] - 1200.0 / 864.0).abs() < 0.1 && m[2] > 2.5 * p[2], "{m:?} {p:?}");
        assert_eq!((z[1], z[2]), (0.0, 0.0));
        // One symbol only: the line always pays. No reel at all: nothing to stop on.
        assert_eq!(shares(&[W; 14], 1, 500)[3], 1.0);
        assert_eq!(spin_with_luck(&mut ChaCha8Rng::seed_from_u64(1), &[], 5), ([0; REELS], false));
    }

    #[test]
    fn a_plain_spin_keeps_the_originals_odds() {
        // One cherry 19.7%, two 1.6%, three of a kind 0.3% (casino-luck.md §5), not the 31%, 5%
        // and 2% of reels without blanks on which each stop is as likely.
        let (r, mut rng, n) = (reel(&[2; 7]), ChaCha8Rng::seed_from_u64(5), 60_000);
        let (mut c, mut seen) = ([0.0; 4], [0u32; STOPS]);
        for _ in 0..n {
            let stops = spin(&mut rng, &r);
            c[kind(line_at(&r, stops))] += 1.0 / n as f64;
            stops.iter().for_each(|&s| seen[s] += 1);
        }
        for (got, want) in c.iter().skip(1).zip([0.1966, 0.0164, 0.0032]) {
            assert!((got - want).abs() < 0.006, "{c:?}");
        }
        assert!(seen.iter().all(|&n| n > 2000), "{seen:?}");
        assert_eq!(spin(&mut rng, &[]), [0; REELS]);
    }

    #[test]
    fn a_chip_bet_brings_back_what_it_did_in_the_original() {
        // The chips a spin at bet 1 leaves, on the average, at Luck 1, 5 and 10 (slots.md §3).
        let r = reel(&[2; 7]);
        for (luck, want) in [(1, 0.491), (5, 0.875), (10, 2.558)] {
            let (mut rng, n) = (ChaCha8Rng::seed_from_u64(10499), 100_000);
            let won: i64 = (0..n).map(|_| net(1, multiple(line_at(&r, spin_with_luck(&mut rng, &r, luck).0)))).sum();
            let back = 1.0 + won as f64 / n as f64;
            assert!((back - want).abs() < 0.15, "Luck {luck}: {back} against {want}");
        }
    }
}
