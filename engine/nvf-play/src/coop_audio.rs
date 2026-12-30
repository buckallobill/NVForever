//! Music and radio on one timeline in co-op (#5462). Without it each game picks its own
//! songs, and host and guest hear different ones, or the same one at different points.
//!
//! - **The host's clock.** The host sends its real-time clock and a seed for the
//!   session every [`CLOCK_EVERY`] seconds ([`game::AUDIO`], table 0, feature 5462); a
//!   guest keeps the difference to its own ([`SharedAudio::now`]): the largest heard, as a
//!   message that came late (a long frame, a queue) can only make it smaller [design;
//!   observed 2026-11-07: while loading, the guest's offsets varied by 3 s].
//! - **Location music** (`crate::music`): in a session a marker's set is the one the
//!   seed and the marker pick, not a random one, so every player in the marker hears the
//!   same set, and a set or music type starts where the shared clock is in its files
//!   (the clock modulo the first file's length), so they hear it at the same point
//!   [design]. Battle music, a script's music, the death sting and incidental phrases
//!   stay each game's own (each player's own fight, script and death).
//! - **Stations** (`crate::radio`): the host's game says the programmes. Each time one of
//!   its stations starts a line or a part of one, and every [`LINE_EVERY`] seconds while
//!   it says it, it sends the station, topic, line, part and how far into the part it is;
//!   a guest puts that line on the air there, joining it at the point it has reached, and
//!   picks no lines of its own (its scripts' radio conversations are left to the host)
//!   [design]. The stations a guest hears go to the host every [`HEARD_EVERY`] seconds,
//!   and the host runs their programmes too, heard by it or not, so a station only a
//!   guest hears is still the host's. The stations that do not broadcast now and play
//!   their loop instead go to the guests as they change and every [`LINE_EVERY`] seconds.
//! - **Another player's Pip-Boy radio** is heard from that player's body, as a radio's
//!   mono song file panned where they stand ([`pipboy_gain`]): full within
//!   [`PIPBOY_NEAR`] units, falling to a faint -20 dB at [`PIPBOY_FAINT`] (about 15 m),
//!   silent past [`PIPBOY_SILENT`] [design, #5462]. It is not heard while this
//!   player's own Pip-Boy plays the same station (one sound, not two). Its loudness
//!   follows the radio volume as every radio sound does (`SoundCategory::Radio`). Each
//!   player sends its Pip-Boy station when it changes and every [`HEARD_EVERY`] seconds.
//! - Log: `co-op audio: the host's clock is <s> s (<offset> s off)` when a guest first
//!   takes it or it moves more than [`CLOCK_SLACK`], `co-op radio: <station> from the
//!   host: <info> part <n> at <s> s`, `co-op radio: <name>'s Pip-Boy plays <station>`.

use crate::coop_tables::{game, Tables, R, W};
use crate::PlaySet;
use bevy::prelude::*;
use std::collections::{BTreeSet, HashMap};

/// Seconds between two of the host's clock messages.
pub const CLOCK_EVERY: f64 = 2.0;
/// Seconds between two sendings of the line a station is saying.
pub const LINE_EVERY: f64 = 5.0;
/// Seconds between two sendings of the stations heard and the Pip-Boy station.
pub const HEARD_EVERY: f64 = 3.0;
/// A line's start moving by no more than this (s) is the same line.
pub const LINE_SLACK: f64 = 0.1;
/// A guest's copy of the clock is raised to the largest offset of this window (s), also
/// downwards, so a guest whose clock runs fast is corrected.
const WINDOW: f64 = 30.0;
/// A guest moves its copy of the host's clock when a message puts it later by more than
/// this (s); a message that arrived late puts it earlier, and is not taken.
pub const CLOCK_SLACK: f64 = 0.05;
/// Three messages in a row this much earlier (s) are a new clock (a host that restarted).
const RESET: f64 = 5.0;
/// A move of the clock's copy by more than this (s) starts the music again at its point
/// [design: a quarter second out is heard as an echo between two players side by side].
pub const RESYNC: f64 = 0.25;
/// Another player's Pip-Boy: full level within this many units, -20 dB at
/// [`PIPBOY_FAINT`], fading to nothing at [`PIPBOY_SILENT`] [design].
pub const PIPBOY_NEAR: f32 = 150.0;
pub const PIPBOY_FAINT: f32 = 1000.0;
pub const PIPBOY_SILENT: f32 = 1100.0;
/// The height above the feet another player's Pip-Boy sounds from (the forearm).
pub const PIPBOY_HEIGHT: f32 = 90.0;

/// A line a station of the host is saying.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostLine {
    pub topic: u32,
    pub info: u32,
    pub part: u8,
    /// The host's clock when the part started.
    pub started: f64,
}

#[derive(Debug, Clone, PartialEq)]
enum Message {
    Clock { seconds: f64, seed: u64 },
    Line { station: u32, line: HostLine },
    Heard(Vec<u32>),
    PipBoy(Option<u32>),
    /// The placed stations the host's world has enabled, by reference.
    Stations(Vec<u32>),
    /// The host's stations that play their loop, not a programme, by station base.
    Quiet(Vec<u32>),
}

impl Message {
    fn encode(&self) -> Vec<u8> {
        let mut w = W(Vec::new());
        match self {
            Message::Clock { seconds, seed } => {
                w.u8(0).bytes(&seconds.to_le_bytes()).bytes(&seed.to_le_bytes());
            }
            Message::Line { station, line } => {
                w.u8(1).u32(*station).u32(line.topic).u32(line.info).u8(line.part).bytes(&line.started.to_le_bytes());
            }
            Message::Heard(list) => {
                w.u8(2).u16(list.len() as u16);
                for s in list {
                    w.u32(*s);
                }
            }
            Message::PipBoy(s) => {
                w.u8(3).u32(s.unwrap_or(0));
            }
            Message::Stations(list) => {
                w.u8(4).u16(list.len() as u16);
                for s in list {
                    w.u32(*s);
                }
            }
            Message::Quiet(list) => {
                w.u8(5).u16(list.len() as u16);
                for s in list {
                    w.u32(*s);
                }
            }
        }
        w.0
    }

    fn decode(b: &[u8]) -> Option<Message> {
        fn f64_of(r: &mut R) -> Option<f64> {
            // A clock that is not a number is refused, not kept for the session.
            Some(f64::from_le_bytes(r.bytes()?.try_into().ok()?)).filter(|v| v.is_finite())
        }
        let mut r = R(b);
        Some(match r.u8()? {
            0 => {
                let seconds = f64_of(&mut r)?;
                let seed = u64::from_le_bytes(r.bytes()?.try_into().ok()?);
                Message::Clock { seconds, seed }
            }
            1 => {
                let station = r.u32()?;
                let (topic, info, part) = (r.u32()?, r.u32()?, r.u8()?);
                let started = f64_of(&mut r)?;
                Message::Line { station, line: HostLine { topic, info, part, started } }
            }
            2 => {
                let n = r.u16()?;
                Message::Heard((0..n).map(|_| r.u32()).collect::<Option<Vec<_>>>()?)
            }
            3 => Message::PipBoy(Some(r.u32()?).filter(|&s| s != 0)),
            kind @ (4 | 5) => {
                let n = r.u16()?;
                // The count is the host's to keep short: more than a layout holds is refused.
                if usize::from(n) > STATIONS_MAX {
                    return None;
                }
                let list = (0..n).map(|_| r.u32()).collect::<Option<Vec<_>>>()?;
                if kind == 4 {
                    Message::Stations(list)
                } else {
                    Message::Quiet(list)
                }
            }
            _ => return None,
        })
    }
}

/// The most stations a guest says it hears at once [design: a radio each in view, with room].
pub const HEARD_MAX: usize = 32;

/// The most placed stations the host lists as enabled [design].
pub const STATIONS_MAX: usize = 128;

/// At most `max` of `list`, for a message that the other side refuses past that: a load
/// order with more enabled stations (a radio mod) than the wire allows keeps working with the
/// first ones, where the whole message would be dropped as too long.
fn capped(list: impl IntoIterator<Item = u32>, max: usize) -> Vec<u32> {
    list.into_iter().take(max).collect()
}

/// Whether an audio action's blob is a guest's [`Message::Heard`]: only the host reads it, so
/// the host does not pass it on to the other guests.
pub fn is_heard(blob: &[u8]) -> bool {
    matches!(Message::decode(blob), Some(Message::Heard(_)))
}

/// Whether the host's guard takes `blob` from a guest: a Pip-Boy station, or the stations
/// it hears (at most [`HEARD_MAX`], no longer than the layout says). The clock and the
/// stations' lines come from the host alone [design].
pub fn guest_may_send(blob: &[u8]) -> bool {
    match Message::decode(blob) {
        Some(Message::PipBoy(_)) => blob.len() == 5,
        Some(Message::Heard(list)) => list.len() <= HEARD_MAX && blob.len() == 3 + 4 * list.len(),
        _ => false,
    }
}

/// The shared timeline, read and written by `crate::music` and `crate::radio`.
#[derive(Resource, Debug, Default)]
pub struct SharedAudio {
    /// A co-op session is on.
    pub on: bool,
    /// This game hosts it: its programmes are the ones heard.
    pub host: bool,
    /// The host's clock less this game's real clock; 0 on the host; `None` until heard.
    offset: Option<f64>,
    /// The session's seed for the music's picks.
    pub seed: Option<u64>,
    /// Counts the times this game's copy of the clock moved by more than [`RESYNC`] since the
    /// last count, in one step or several: music
    /// started at an older count starts again at the clock's point (`crate::music`).
    pub epoch: u32,
    /// The lines the host's stations are saying, by station base (guests).
    pub lines: HashMap<u32, HostLine>,
    /// Stations the other games hear, by station base, and until when (host's clock).
    pub asked: HashMap<u32, f64>,
    /// The other players' Pip-Boy stations, by player.
    pub pipboys: HashMap<u8, u32>,
    /// Written by `crate::radio` on the host: lines to send.
    pub lines_out: Vec<(u32, HostLine)>,
    /// Written by `crate::radio`: the stations this game hears and its Pip-Boy station.
    pub heard: BTreeSet<u32>,
    pub pipboy: Option<u32>,
    /// The placed stations (by reference) the host's world has enabled (guests; `None` until
    /// the host has said).
    pub host_stations: Option<BTreeSet<u32>>,
    /// Written by `crate::radio` on the host: the placed stations enabled in its world.
    pub stations_out: Option<Vec<u32>>,
    /// The host's stations that play their loop now, by station base (guests).
    pub quiet: BTreeSet<u32>,
    /// Written by `crate::radio` on the host: the stations that play their loop now.
    pub quiet_out: Option<BTreeSet<u32>>,
}

impl HostLine {
    /// The same line and part, started at the same point within [`LINE_SLACK`] (the
    /// host rebuilds `started` from two clocks each frame, so it wobbles in its last bits).
    pub fn same_as(&self, o: &HostLine) -> bool {
        (self.topic, self.info, self.part) == (o.topic, o.info, o.part) && (self.started - o.started).abs() <= LINE_SLACK
    }
}

impl SharedAudio {
    #[cfg(feature = "test-support")]
    pub(crate) fn set_guest_clock(&mut self, offset: f64) {
        self.offset = Some(offset);
    }

    /// The shared clock at this game's real time `local`, in a session once known.
    pub fn now(&self, local: f64) -> Option<f64> {
        self.offset.filter(|_| self.on).map(|o| local + o)
    }

    /// Player `from`'s Pip-Boy station (None: off), under the id the session gave it (the
    /// one `crate::coop_mates::Mate` carries); true when it changed.
    pub fn set_pipboy(&mut self, from: u8, station: Option<u32>) -> bool {
        let old = self.pipboys.get(&from).copied();
        match station {
            Some(s) => self.pipboys.insert(from, s),
            None => self.pipboys.remove(&from),
        };
        old != station
    }

    /// Whether this game takes its stations' lines from the host.
    pub fn follows_host(&self) -> bool {
        self.on && !self.host
    }

    /// The set a marker plays in a session: one of `count`, the same in every game.
    pub fn pick(&self, marker: u32, relation: Option<i64>, count: usize) -> Option<usize> {
        let seed = self.seed.filter(|_| self.on)?;
        (count > 0).then(|| {
            let mut h = seed ^ (u64::from(marker) << 8) ^ relation.unwrap_or(0) as u64;
            h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            h ^= h >> 31;
            (h % count as u64) as usize
        })
    }
}

/// Another player's Pip-Boy heard `d` units away: linear gain (see the module notes).
pub fn pipboy_gain(d: f32) -> f32 {
    if d <= PIPBOY_NEAR {
        1.0
    } else if d <= PIPBOY_FAINT {
        10f32.powf(-((d - PIPBOY_NEAR) / (PIPBOY_FAINT - PIPBOY_NEAR)))
    } else if d < PIPBOY_SILENT {
        0.1 * (PIPBOY_SILENT - d) / (PIPBOY_SILENT - PIPBOY_FAINT)
    } else {
        0.0
    }
}

pub struct CoopAudioPlugin;

impl Plugin for CoopAudioPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SharedAudio>().add_systems(Update, exchange.in_set(PlaySet::Ui));
    }
}

#[derive(Default)]
struct Sent {
    clock: f64,
    heard: f64,
    pipboy: f64,
    /// The largest offset heard in the window now running, and when it began.
    window_max: Option<f64>,
    window_at: f64,
    lines: HashMap<u32, (HostLine, f64)>,
    last_heard: Option<BTreeSet<u32>>,
    last_pipboy: Option<Option<u32>>,
    stations: f64,
    last_stations: Option<Vec<u32>>,
    quiet: f64,
    last_quiet: Option<BTreeSet<u32>>,
    /// The offset at the last [`SharedAudio::epoch`].
    epoch_offset: Option<f64>,
    /// Clock messages in a row far below the offset kept.
    lower: u32,
}

/// Whether the clock's copy at `offset` is more than [`RESYNC`] from where it was at the last
/// epoch, `at`, which then moves there: small corrections one way add up.
fn new_epoch(at: &mut Option<f64>, offset: f64) -> bool {
    let moved = at.is_none_or(|o| (o - offset).abs() > RESYNC);
    if moved {
        *at = Some(offset);
    }
    moved
}

/// Send this game's side and take the others'.
fn exchange(time: Res<Time<Real>>, mut tables: Option<ResMut<Tables>>, mut shared: ResMut<SharedAudio>, mut sent: Local<Sent>) {
    let local = time.elapsed_secs_f64();
    let Some(tables) = tables.as_deref_mut().filter(|t| t.on && t.radio_sync) else {
        if shared.on {
            *shared = SharedAudio::default();
            *sent = Sent::default();
        }
        return;
    };
    let shared = &mut *shared;
    if !shared.on {
        shared.on = true;
        info!("co-op audio: on, {}", if tables.host { "the host's timeline" } else { "following the host's timeline" });
    }
    shared.host = tables.host;
    if shared.host {
        shared.offset = Some(0.0);
        let seed = *shared.seed.get_or_insert_with(|| {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
            t | 1
        });
        if local - sent.clock >= CLOCK_EVERY {
            sent.clock = local;
            tables.send(0, game::AUDIO, Message::Clock { seconds: local, seed }.encode());
        }
        for (station, line) in std::mem::take(&mut shared.lines_out) {
            let again = sent.lines.get(&station).is_none_or(|(l, at)| !l.same_as(&line) || local - at >= LINE_EVERY);
            if again {
                sent.lines.insert(station, (line, local));
                tables.send(0, game::AUDIO, Message::Line { station, line }.encode());
            }
        }
        shared.asked.retain(|_, until| *until > local);
        if let Some(list) = shared.stations_out.take() {
            if sent.last_stations.as_ref() != Some(&list) || local - sent.stations >= LINE_EVERY {
                sent.stations = local;
                tables.send(0, game::AUDIO, Message::Stations(capped(list.iter().copied(), STATIONS_MAX)).encode());
                sent.last_stations = Some(list);
            }
        }
        if let Some(list) = shared.quiet_out.take() {
            if sent.last_quiet.as_ref() != Some(&list) || local - sent.quiet >= LINE_EVERY {
                sent.quiet = local;
                tables.send(0, game::AUDIO, Message::Quiet(capped(list.iter().copied(), STATIONS_MAX)).encode());
                sent.last_quiet = Some(list);
            }
        }
    } else {
        shared.lines_out.clear();
        shared.stations_out = None;
        shared.quiet_out = None;
    }
    // The two go on their own timers, so a flapping heard set cannot cost the Pip-Boy
    // change its place in the host's rate limit.
    if !shared.host && (sent.last_heard.as_ref() != Some(&shared.heard) || local - sent.heard >= HEARD_EVERY) {
        sent.heard = local;
        tables.send(0, game::AUDIO, Message::Heard(capped(shared.heard.iter().copied(), HEARD_MAX)).encode());
        sent.last_heard = Some(shared.heard.clone());
    }
    if sent.last_pipboy != Some(shared.pipboy) || local - sent.pipboy >= HEARD_EVERY {
        sent.pipboy = local;
        tables.send(0, game::AUDIO, Message::PipBoy(shared.pipboy).encode());
        sent.last_pipboy = Some(shared.pipboy);
    }
    for (from, _, blob) in tables.take_actions(game::AUDIO) {
        let Some(m) = Message::decode(&blob) else {
            warn_once!("co-op audio: a message not understood");
            continue;
        };
        match m {
            Message::Clock { seconds, seed } if !shared.host && from == 0 => {
                // A message that came late makes the offset smaller: the largest one heard
                // is the truest. One far smaller several times over is a new host clock.
                let mut offset = seconds - local;
                let take = match shared.offset {
                    None => true,
                    Some(o) if offset > o + CLOCK_SLACK => true,
                    Some(o) if offset < o - RESET => {
                        sent.lower += 1;
                        sent.lower >= 3
                    }
                    Some(o) => {
                        sent.lower = 0;
                        // A guest whose clock runs fast sees the offset shrink slowly: the
                        // largest of each window is taken when it is lower by more than the slack.
                        if sent.window_max.is_none() {
                            sent.window_at = local;
                        }
                        let w = sent.window_max.map_or(offset, |m| m.max(offset));
                        sent.window_max = Some(w);
                        if local - sent.window_at >= WINDOW {
                            sent.window_max = None;
                            w < o - CLOCK_SLACK && {
                                offset = w;
                                true
                            }
                        } else {
                            false
                        }
                    }
                };
                if take {
                    sent.lower = 0;
                    sent.window_max = None;
                    if new_epoch(&mut sent.epoch_offset, offset) {
                        shared.epoch += 1;
                    }
                    info!("co-op audio: the host's clock is {seconds:.2} s ({:+.2} s off)", shared.offset.map_or(0.0, |o| offset - o));
                    shared.offset = Some(offset);
                }
                shared.seed = Some(seed);
            }
            Message::Line { station, line } if !shared.host && from == 0 => {
                if shared.lines.get(&station) != Some(&line) {
                    debug!("co-op radio: {station:08X} from the host: {:08X} part {} from {:.1}", line.info, line.part, line.started);
                }
                // The host sends the new line before its updated quiet list.
                shared.quiet.remove(&station);
                shared.lines.insert(station, line);
            }
            Message::Stations(list) if !shared.host && from == 0 => {
                let set: BTreeSet<u32> = list.into_iter().collect();
                if shared.host_stations.as_ref() != Some(&set) {
                    info!("co-op radio: the host's world has {} stations enabled", set.len());
                    shared.host_stations = Some(set);
                }
            }
            Message::Quiet(list) if !shared.host && from == 0 => {
                shared.quiet = list.into_iter().collect();
                shared.lines.retain(|station, _| !shared.quiet.contains(station));
            }
            Message::Heard(list) if shared.host => {
                for s in list {
                    shared.asked.insert(s, local + 2.0 * HEARD_EVERY);
                }
            }
            Message::PipBoy(s) => {
                let changed = shared.set_pipboy(from, s);
                if changed {
                    info!("co-op radio: {}'s Pip-Boy {}", tables.name(from), s.map_or("is off".to_string(), |s| format!("plays {s:08X}")));
                }
            }
            _ => {}
        }
    }
    // A player who left plays nothing.
    shared.pipboys.retain(|id, _| tables.names.contains_key(id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_enabled_stations_go_and_come_back_and_a_guest_cannot_say_them() {
        let m = Message::Stations(vec![0x1000, 0x2000]);
        assert_eq!(Message::decode(&m.encode()), Some(m.clone()));
        assert!(!guest_may_send(&m.encode()), "the host's world is the host's to say");
        let q = Message::Quiet(vec![0x1000]);
        assert_eq!(Message::decode(&q.encode()), Some(q.clone()));
        assert!(!guest_may_send(&q.encode()), "so are the stations at their loop");
        for kind in [4, 5] {
            let mut long = vec![kind];
            long.extend((STATIONS_MAX as u16 + 1).to_le_bytes());
            long.extend(std::iter::repeat_n(1u8, 4 * (STATIONS_MAX + 1)));
            assert_eq!(Message::decode(&long), None, "a list longer than the layout holds");
        }
    }

    #[test]
    fn small_clock_corrections_add_up_to_a_new_epoch() {
        let mut at = None;
        assert!(new_epoch(&mut at, 10.0), "the first offset");
        let moved: Vec<bool> = (1..=5).map(|i| new_epoch(&mut at, 10.0 + 0.06 * f64::from(i))).collect();
        assert_eq!(moved, [false, false, false, false, true], "0.30 s off the point the music started at");
        assert!(!new_epoch(&mut at, 10.32));
        assert!(new_epoch(&mut at, 10.0), "back the other way");
    }

    #[test]
    fn messages_go_and_come_back() {
        for m in [
            Message::Clock { seconds: 1234.5, seed: 77 },
            Message::Line { station: 0x0010_1234, line: HostLine { topic: 1, info: 2, part: 3, started: 99.25 } },
            Message::Heard(vec![5, 6, 7]),
            Message::PipBoy(Some(0x0012_3456)),
            Message::PipBoy(None),
        ] {
            assert_eq!(Message::decode(&m.encode()), Some(m));
        }
        assert_eq!(Message::decode(&[9]), None);
    }

    #[test]
    fn the_host_takes_only_a_guests_own_station_messages() {
        assert!(guest_may_send(&Message::PipBoy(Some(7)).encode()));
        assert!(guest_may_send(&Message::PipBoy(None).encode()));
        assert!(guest_may_send(&Message::Heard(vec![1, 2]).encode()));
        assert!(!guest_may_send(&Message::Heard((0..HEARD_MAX as u32 + 1).collect()).encode()));
        assert!(!guest_may_send(&Message::Clock { seconds: 1.0, seed: 2 }.encode()), "the clock is the host's");
        let line = Message::Line { station: 1, line: HostLine { topic: 1, info: 2, part: 0, started: 1.0 } };
        assert!(!guest_may_send(&line.encode()), "so are the lines");
        let mut long = Message::PipBoy(Some(7)).encode();
        long.push(0);
        assert!(!guest_may_send(&long), "trailing bytes");
        assert!(!guest_may_send(&[]));
    }

    #[test]
    fn a_clock_that_is_not_a_number_is_refused() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(Message::decode(&Message::Clock { seconds: bad, seed: 1 }.encode()), None);
            let line = Message::Line { station: 1, line: HostLine { topic: 1, info: 2, part: 0, started: bad } };
            assert_eq!(Message::decode(&line.encode()), None);
        }
        // A list that says more stations than the blob holds.
        assert_eq!(Message::decode(&[2, 0xFF, 0xFF, 1, 0, 0, 0]), None);
        assert!(!guest_may_send(&[2, 0xFF, 0xFF, 1, 0, 0, 0]));
    }

    #[test]
    fn three_players_each_keep_their_own_pipboy() {
        let mut a = SharedAudio { on: true, ..default() };
        assert!(a.set_pipboy(0, Some(10)));
        assert!(a.set_pipboy(1, Some(11)));
        assert!(a.set_pipboy(2, Some(12)));
        assert!(!a.set_pipboy(1, Some(11)), "the same station again is no change");
        assert_eq!([0, 1, 2].map(|id| a.pipboys[&id]), [10, 11, 12], "each under its own id");
        assert!(a.set_pipboy(1, None));
        assert_eq!(a.pipboys.get(&1), None);
        assert_eq!((a.pipboys[&0], a.pipboys[&2]), (10, 12), "the others are untouched");
        assert!(!a.set_pipboy(1, None), "off again is no change");
    }

    #[test]
    fn a_wobble_in_a_lines_start_is_the_same_line() {
        let a = HostLine { topic: 1, info: 2, part: 0, started: 100.0 };
        assert!(a.same_as(&HostLine { started: 100.0 + 1e-9, ..a }));
        assert!(!a.same_as(&HostLine { started: 100.5, ..a }), "a real move");
        assert!(!a.same_as(&HostLine { part: 1, ..a }), "another part");
    }

    #[test]
    fn another_pipboy_is_faint_at_fifteen_metres() {
        assert_eq!(pipboy_gain(100.0), 1.0);
        assert!((pipboy_gain(PIPBOY_FAINT) - 0.1).abs() < 1e-4);
        assert!(pipboy_gain(1050.0) > 0.0 && pipboy_gain(1050.0) < 0.1);
        assert_eq!(pipboy_gain(1200.0), 0.0);
        assert!(pipboy_gain(500.0) < pipboy_gain(300.0));
    }

    /// More stations or heard stations than the wire allows are cut at the send, so the
    /// message still decodes where the whole one would be refused.
    #[test]
    fn long_station_and_heard_lists_are_cut_to_what_the_wire_takes() {
        let many: Vec<u32> = (1..=STATIONS_MAX as u32 + 40).collect();
        let stations = Message::Stations(capped(many.iter().copied(), STATIONS_MAX));
        assert_eq!(Message::decode(&stations.encode()), Some(stations), "the cut list decodes");
        let heard = Message::Heard(capped(many.iter().copied(), HEARD_MAX));
        assert!(guest_may_send(&heard.encode()), "the guard takes the cut list");
        assert!(!guest_may_send(&Message::Heard(many.clone()).encode()), "the whole one it refuses");
        assert_eq!(capped(many.iter().copied(), HEARD_MAX).len(), HEARD_MAX);
        assert_eq!(capped([5, 6], HEARD_MAX), vec![5, 6], "a short list is whole");
    }

    /// Only a guest's Heard is kept from the other guests; its Pip-Boy station is not.
    #[test]
    fn a_heard_list_is_not_for_the_other_guests() {
        assert!(is_heard(&Message::Heard(vec![1, 2]).encode()));
        assert!(!is_heard(&Message::PipBoy(Some(7)).encode()));
        assert!(!is_heard(&Message::Clock { seconds: 1.0, seed: 2 }.encode()));
        assert!(!is_heard(&[]));
    }

    #[test]
    fn every_game_picks_the_same_set() {
        let a = SharedAudio { on: true, seed: Some(42), ..default() };
        let b = SharedAudio { on: true, seed: Some(42), ..default() };
        assert_eq!(a.pick(0x0011_2233, None, 4), b.pick(0x0011_2233, None, 4));
        assert!(a.pick(1, None, 3).is_some_and(|i| i < 3));
        let by_seed: BTreeSet<_> = (1..=16u64).map(|n| SharedAudio { on: true, seed: Some(n * 1_000_000_007), ..default() }.pick(0x0011_2233, None, 4)).collect();
        assert!(by_seed.len() > 1, "another session's seed picks another set: {by_seed:?}");
        assert_eq!(SharedAudio::default().pick(1, None, 3), None);
    }
}
