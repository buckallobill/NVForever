//! The host's out-cold and compass-hidden actors on their own negotiated lane (#9276,
//! `docs/design/coop-net-core.md`, feature `9276` revision `1`, optional): the host's world
//! runs its actors' scripts, so only the host's game knows which of them a script set
//! unconscious (`SetUnconscious 1`: the Vault 22 Spore Carriers' ambush script, robots in
//! their pods, the scheduled sleepers) and which its compass gives no mark. A guest's game
//! runs neither for them: without this it drew those actors awake, fidgeting with their
//! calm idles, and marked them on its compass [observed: the issue's guest log].
//!
//! - [`Downed`]: one actor: its reference and its [`flag`]s.
//! - [`Fields`]: one snapshot: a wrapping sequence number and the host's actors near the
//!   guest with a flag (at most [`ACTORS_MAX`], strictly by reference). It does not say
//!   that an actor left out has no flag in the guest's game: one may be out of the guest's
//!   area or past the nearest [`ACTORS_MAX`]. The guest takes off only what an earlier
//!   snapshot put on, so an empty snapshot takes all of that off and nothing else.
//! - [`encode`] / [`decode`]: the bounded body inside the kind-32 extension envelope.
//! - [`Receiver`]: keeps only snapshots newer than the last taken ([`crate::item_use::newer`]).
//!
//! Host to guest only: the guard refuses one from a guest (`Reason::HostOnly`). A guest
//! without the lane never hears it and draws the actors from its own game, as before.
//! Everything here is `[design]`: co-op is NVForever's own.

use std::time::{Duration, Instant};

/// [`Downed::flags`] bits.
pub mod flag {
    /// SetUnconscious's flag is set on it in the host's game (GetUnconscious 1).
    pub const UNCONSCIOUS: u8 = 1;
    /// The host's compass gives it no mark (`fnv_game::Game::compass_shows` false while it
    /// lives and is present: it sneaks, say).
    pub const OFF_COMPASS: u8 = 2;
    /// Every bit known; a body with another is refused.
    pub const KNOWN: u8 = UNCONSCIOUS | OFF_COMPASS;
}

/// Actors in one snapshot at most: the nearest to the guest are kept [design].
pub const ACTORS_MAX: usize = 64;
/// The longest body: `seq` (2), count (1), and per actor reference (4) and flags (1).
/// Within the lane's 1024 bytes.
pub const BODY_MAX: usize = 3 + ACTORS_MAX * 5;
const _: () = assert!(BODY_MAX <= 1024);

/// A host silent this long on the lane starts a new sequence run [design].
pub const RESYNC: Duration = Duration::from_secs(5);

/// One of the host's actors with a [`flag`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Downed {
    pub reference: u32,
    /// [`flag`] bits, at least one.
    pub flags: u8,
}

impl Downed {
    pub fn has(&self, f: u8) -> bool {
        self.flags & f != 0
    }
}

/// The host's snapshot for one guest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fields {
    pub seq: u16,
    /// By reference, strictly increasing.
    pub actors: Vec<Downed>,
}

/// Whether an actor's flags are some of the known ones and not none.
fn flags_ok(flags: u8) -> bool {
    flags != 0 && flags & !flag::KNOWN == 0
}

/// The message body; `None` over the bounds, with an actor flagged nothing or with an
/// unknown bit, or when the actors are not strictly in reference order (a reference twice).
pub fn encode(f: &Fields) -> Option<Vec<u8>> {
    if f.actors.len() > ACTORS_MAX || f.actors.windows(2).any(|w| w[0].reference >= w[1].reference) || f.actors.iter().any(|a| !flags_ok(a.flags)) {
        return None;
    }
    let mut b = Vec::with_capacity(3 + f.actors.len() * 5);
    b.extend_from_slice(&f.seq.to_le_bytes());
    b.push(f.actors.len() as u8);
    for a in &f.actors {
        b.extend_from_slice(&a.reference.to_le_bytes());
        b.push(a.flags);
    }
    Some(b)
}

/// A body as [`encode`] wrote it: `None` for one over the bounds, out of order, with bad
/// flags, cut short or with bytes left over.
pub fn decode(b: &[u8]) -> Option<Fields> {
    let (head, mut rest) = (b.get(..3)?, b.get(3..)?);
    let seq = u16::from_le_bytes([head[0], head[1]]);
    let count = usize::from(head[2]);
    if count > ACTORS_MAX || rest.len() != count * 5 {
        return None;
    }
    let mut actors: Vec<Downed> = Vec::with_capacity(count);
    while let [a, b, c, d, flags, tail @ ..] = rest {
        let reference = u32::from_le_bytes([*a, *b, *c, *d]);
        if actors.last().is_some_and(|l| l.reference >= reference) || !flags_ok(*flags) {
            return None;
        }
        actors.push(Downed { reference, flags: *flags });
        rest = tail;
    }
    Some(Fields { seq, actors })
}

/// A guest's order check on the host's snapshots: only one newer than the last taken
/// (repeated UDP copies and late packets are dropped), or the first after [`RESYNC`].
#[derive(Default)]
pub struct Receiver {
    last: Option<(u16, Instant)>,
}

impl Receiver {
    /// Whether the snapshot numbered `seq` is taken.
    pub fn take(&mut self, seq: u16, now: Instant) -> bool {
        match &mut self.last {
            Some((last, at)) if now.saturating_duration_since(*at) < RESYNC => {
                if !crate::item_use::newer(seq, *last) {
                    return false;
                }
                *last = seq;
                *at = now;
                true
            }
            _ => {
                self.last = Some((seq, now));
                true
            }
        }
    }

    /// Start again (a new host run, a renegotiation).
    pub fn clear(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Fields {
        let actors = (0..ACTORS_MAX as u32).map(|i| Downed { reference: 0x000F_3D6D + i, flags: if i % 2 == 0 { flag::UNCONSCIOUS } else { flag::KNOWN } }).collect();
        Fields { seq: 0xBEEF, actors }
    }

    #[test]
    fn round_trips_and_bounds() {
        let one = Fields { seq: 7, actors: vec![Downed { reference: 0x000F_3D6D, flags: flag::UNCONSCIOUS | flag::OFF_COMPASS }] };
        assert_eq!(decode(&encode(&one).unwrap()), Some(one));
        let none = Fields { seq: u16::MAX, actors: Vec::new() };
        assert_eq!(decode(&encode(&none).unwrap()), Some(none));
        let f = full();
        let bytes = encode(&f).unwrap();
        assert_eq!(bytes.len(), BODY_MAX);
        assert_eq!(decode(&bytes), Some(f.clone()));

        let mut over = f.clone();
        over.actors.push(Downed { reference: u32::MAX, flags: flag::UNCONSCIOUS });
        assert!(encode(&over).is_none(), "too many actors");
        let mut twice = full();
        twice.actors[1].reference = twice.actors[0].reference;
        assert!(encode(&twice).is_none(), "a reference twice");
        for bad in [0, 4, 0x80] {
            let f = Fields { seq: 1, actors: vec![Downed { reference: 1, flags: bad }] };
            assert!(encode(&f).is_none(), "flags {bad:#x}");
        }

        assert!(decode(&[]).is_none());
        assert!(decode(&bytes[..bytes.len() - 1]).is_none(), "cut short");
        let mut long = bytes.clone();
        long.push(0);
        assert!(decode(&long).is_none(), "bytes left over");
        assert!(decode(&[0, 0, ACTORS_MAX as u8 + 1]).is_none(), "count over the bound");
        assert!(decode(&[0, 0, 1, 1, 0, 0, 0, 0]).is_none(), "flagged nothing");
        assert!(decode(&[0, 0, 1, 1, 0, 0, 0, 4]).is_none(), "an unknown bit");
        assert!(decode(&[0, 0, 2, 5, 0, 0, 0, 1, 5, 0, 0, 0, 1]).is_none(), "a reference twice");
        assert!(decode(&[0, 0, 2, 6, 0, 0, 0, 1, 5, 0, 0, 0, 1]).is_none(), "out of order");
    }

    #[test]
    fn receiver_takes_newer_only_and_resyncs() {
        let t = Instant::now();
        let mut r = Receiver::default();
        assert!(r.take(10, t));
        assert!(!r.take(10, t), "a repeated copy");
        assert!(!r.take(9, t), "late");
        assert!(r.take(11, t));
        assert!(r.take(3, t + RESYNC), "a new run after a silence");
        r.clear();
        assert!(r.take(1, t));
    }
}
