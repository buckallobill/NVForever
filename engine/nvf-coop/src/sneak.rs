//! What the host's NPCs know of one guest's player, for that guest's sneak word and its
//! sneak attacks (#8176; `docs/design/coop-net-core.md`, feature `8176` revision `1`,
//! optional): an unreliable kind-32 extension packet from the host to each guest, the
//! newest wins.
//!
//! A guest's game runs no detection of its own: its NPCs are copies of the host's, their
//! AI off, and an actor whose AI is off detects no one (`nvforever` `detection.rs`). The
//! host measures every guest's stand-in as it measures its own player, so it is the host
//! that knows who fights a guest, who searches for it and who has it in the Detected
//! band; this lane carries that to the guest [design].
//!
//! - [`SneakView`]: the first NPC fighting the guest, the first searching for it, and the
//!   NPCs with the guest in their Detected band (at most [`DETECTORS_MAX`]), with a
//!   wrapping sequence number.
//! - [`encode`] / [`decode`]: the bounded body (after the kind-32 envelope).
//! - [`Receiver`]: takes only a newer view than the last, so a late packet never
//!   overwrites a newer one.

use std::time::{Duration, Instant};

/// The most detectors a [`SneakView`] carries: past them the rest are left out (the
/// view still says Detected; a sneak attack on one left out counts it unseen) [design: a
/// crowd's worth; the body stays under 300 bytes].
pub const DETECTORS_MAX: usize = 64;

/// Bytes before the detectors: `seq` (`u16`), `fighting`, `searching` (`u32` each) and
/// the detectors' count (`u8`).
const HEAD: usize = 11;

/// A receiver that heard nothing this long takes the next view whatever its number (the
/// host started again) [design].
pub const RESYNC: Duration = Duration::from_secs(5);

/// How often the host sends each guest its view [design: four times a second, as often
/// as the host measures detection; a lost packet is made good a quarter second later].
pub const EVERY: Duration = Duration::from_millis(250);

/// One guest's player as the host's NPCs know it, the inputs of the sneak word (HIDDEN,
/// DETECTED, CAUTION, DANGER) and of a sneak attack's "unseen".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SneakView {
    pub seq: u16,
    /// An NPC in Combat with the guest's player as its target (its reference), 0: none.
    pub fighting: u32,
    /// An NPC searching for the guest's player (Alert or Lost), 0: none.
    pub searching: u32,
    /// The NPCs with the guest's player in their Detected band, the most sure first.
    pub detected_by: Vec<u32>,
}

/// The body: `seq`, `fighting`, `searching` (little-endian), the count, then each
/// detector. Past [`DETECTORS_MAX`] the rest are left out.
pub fn encode(v: &SneakView) -> Vec<u8> {
    let n = v.detected_by.len().min(DETECTORS_MAX);
    let mut b = Vec::with_capacity(HEAD + 4 * n);
    b.extend_from_slice(&v.seq.to_le_bytes());
    b.extend_from_slice(&v.fighting.to_le_bytes());
    b.extend_from_slice(&v.searching.to_le_bytes());
    b.push(n as u8);
    for d in &v.detected_by[..n] {
        b.extend_from_slice(&d.to_le_bytes());
    }
    b
}

/// A body as [`encode`] wrote it; `None` for a count past [`DETECTORS_MAX`] or a length
/// that does not match it.
pub fn decode(b: &[u8]) -> Option<SneakView> {
    let head = b.get(..HEAD)?;
    let n = usize::from(head[10]);
    if n > DETECTORS_MAX || b.len() != HEAD + 4 * n {
        return None;
    }
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Some(SneakView {
        seq: u16::from_le_bytes([head[0], head[1]]),
        fighting: u32_at(2),
        searching: u32_at(6),
        detected_by: (0..n).map(|k| u32_at(HEAD + 4 * k)).collect(),
    })
}

/// Numbers the host's views (one run for all its guests).
#[derive(Debug, Default)]
pub struct Sender {
    seq: u16,
}

impl Sender {
    /// The next number.
    pub fn number(&mut self) -> u16 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }
}

/// A guest's newest view taken from the host.
#[derive(Debug, Default)]
pub struct Receiver {
    last: Option<(u16, Instant)>,
}

impl Receiver {
    /// Whether `seq` is taken: the first, one after a silence of [`RESYNC`], or newer
    /// than the newest taken.
    pub fn take(&mut self, seq: u16, now: Instant) -> bool {
        if let Some((last, at)) = self.last {
            if now.saturating_duration_since(at) < RESYNC && !crate::item_use::newer(seq, last) {
                return false;
            }
        }
        self.last = Some((seq, now));
        true
    }

    /// Start again (a new host, or a new welcome).
    pub fn clear(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_round_trips_and_its_detectors_are_bounded() {
        let v = SneakView { seq: 9, fighting: 0x0010_4F0A, searching: 0, detected_by: vec![0x0010_4F0A, 0x0001_2345] };
        assert_eq!(decode(&encode(&v)), Some(v));
        let empty = SneakView::default();
        assert_eq!(encode(&empty).len(), HEAD);
        assert_eq!(decode(&encode(&empty)), Some(empty));
        // A crowd past the bound: the first ones go.
        let crowd = SneakView { detected_by: (1..=100).collect(), ..SneakView::default() };
        let got = decode(&encode(&crowd)).unwrap();
        assert_eq!(got.detected_by, (1..=DETECTORS_MAX as u32).collect::<Vec<_>>());
    }

    #[test]
    fn a_body_that_lies_about_its_count_does_not_parse() {
        let mut b = encode(&SneakView { detected_by: vec![1, 2], ..SneakView::default() });
        assert!(decode(&b[..b.len() - 1]).is_none(), "short");
        b.push(0);
        assert!(decode(&b).is_none(), "long");
        let mut over = vec![0u8; HEAD + 4 * (DETECTORS_MAX + 1)];
        over[10] = (DETECTORS_MAX + 1) as u8;
        assert!(decode(&over).is_none(), "over the bound");
        assert!(decode(&[0u8; HEAD - 1]).is_none());
    }

    #[test]
    fn a_late_view_never_replaces_a_newer_one() {
        let now = Instant::now();
        let mut r = Receiver::default();
        assert!(r.take(10, now));
        assert!(!r.take(9, now), "older");
        assert!(!r.take(10, now), "the same");
        assert!(r.take(11, now));
        assert!(r.take(2, now + RESYNC), "after a silence, whatever its number");
        r.clear();
        assert!(r.take(1, now + RESYNC));
        // Wrapping.
        let mut w = Receiver::default();
        assert!(w.take(u16::MAX, now) && w.take(0, now));
    }
}
