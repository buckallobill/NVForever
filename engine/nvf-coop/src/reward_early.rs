//! Optional early quest completion rewards on their own negotiated lane
//! (`docs/design/coop-net-core.md`, feature `8652` revision `2`, optional): when the host
//! completes a quest, the part of its reward already known goes immediately as three UDP
//! copies on the kind-32 extension lane so guests do not wait for the 60-frame reliable
//! reward window (`Progress::Reward`). The reliable path still sends the full amount after
//! the window closes, and the guest pays only the remainder.
//!
//! - [`RewardEarly`]: the completed quest FormID, the host's number for this award (its
//!   reliable `Progress::Reward` has the same), and the XP and caps known so far.
//! - [`encode`] / [`decode`]: the bounded 20-byte message body (after the kind-32 extension
//!   envelope).
//! - [`Receiver`]: bounded burst deduplication on `(quest, award)` within
//!   [`crate::net::COPY_WINDOW`], so the three UDP copies produce a single event.

use std::collections::VecDeque;
use std::time::Instant;

use crate::net::COPY_WINDOW;

/// Exact body length of an encoded [`RewardEarly`] inside a kind-32 extension envelope:
/// `quest` (`u32` LE), `award` (`u64` LE), `xp` (`u32` LE), `caps` (`u32` LE) [design].
pub const BODY_LEN: usize = 20;

/// Extension envelope payloads are capped at 1024 bytes (`docs/design/coop-net-core.md`).
const _: () = assert!(BODY_LEN <= 1024);

/// Maximum recent early rewards remembered for burst-copy deduplication [design].
const SEEN_MAX: usize = 64;

/// An early quest completion reward from the host on the optional kind-32 lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RewardEarly {
    pub quest: u32,
    pub award: u64,
    pub xp: u32,
    pub caps: u32,
}

/// Whether `r` is a valid early quest reward: names a quest and an award (both
/// non-zero) and carries non-zero XP or caps.
pub fn valid(r: &RewardEarly) -> bool {
    r.quest != 0 && r.award != 0 && (r.xp > 0 || r.caps > 0)
}

/// The message body: `quest`, `award`, `xp`, `caps` (all little-endian). `None` when
/// [`valid`] is false.
pub fn encode(r: &RewardEarly) -> Option<[u8; BODY_LEN]> {
    if !valid(r) {
        return None;
    }
    let mut out = [0u8; BODY_LEN];
    out[0..4].copy_from_slice(&r.quest.to_le_bytes());
    out[4..12].copy_from_slice(&r.award.to_le_bytes());
    out[12..16].copy_from_slice(&r.xp.to_le_bytes());
    out[16..20].copy_from_slice(&r.caps.to_le_bytes());
    Some(out)
}

/// A body as [`encode`] wrote it (`None` for any other length, or one not [`valid`]).
pub fn decode(b: &[u8]) -> Option<RewardEarly> {
    if b.len() != BODY_LEN {
        return None;
    }
    let r = RewardEarly {
        quest: u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        award: u64::from_le_bytes([b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11]]),
        xp: u32::from_le_bytes([b[12], b[13], b[14], b[15]]),
        caps: u32::from_le_bytes([b[16], b[17], b[18], b[19]]),
    };
    valid(&r).then_some(r)
}

/// Burst-copy deduplication on early rewards heard from the host: suppresses repeated UDP
/// copies for the same `(quest, award)` within [`COPY_WINDOW`].
#[derive(Default)]
pub struct Receiver {
    seen: VecDeque<(Instant, u32, u64)>,
}

impl Receiver {
    /// Whether `r` is the first copy seen for `(r.quest, r.award)` within [`COPY_WINDOW`].
    pub fn take(&mut self, r: &RewardEarly, now: Instant) -> bool {
        while self.seen.front().is_some_and(|(at, _, _)| now.saturating_duration_since(*at) >= COPY_WINDOW) {
            self.seen.pop_front();
        }
        if self.seen.iter().any(|&(_, q, a)| q == r.quest && a == r.award) {
            return false;
        }
        if self.seen.len() >= SEEN_MAX {
            self.seen.pop_front();
        }
        self.seen.push_back((now, r.quest, r.award));
        true
    }

    /// Forget all recent early rewards (e.g. renegotiation or moving host).
    pub fn clear(&mut self) {
        self.seen.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn round_trips_and_rejects_invalid_or_overlength() {
        for r in [
            RewardEarly { quest: 0x0010_4C1D, award: 100, xp: 250, caps: 50 },
            RewardEarly { quest: 1, award: 2, xp: 10, caps: 0 },
            RewardEarly { quest: 0xFFFF_FFFF, award: 3, xp: 0, caps: 1 },
            RewardEarly { quest: 42, award: u64::MAX, xp: u32::MAX, caps: u32::MAX },
        ] {
            let bytes = encode(&r).unwrap();
            assert_eq!(bytes.len(), BODY_LEN);
            assert!(bytes.len() < 1024);
            assert_eq!(decode(&bytes), Some(r));
        }
        // Invalid semantic values are rejected by both encode and decode.
        assert!(encode(&RewardEarly { quest: 0, award: 100, xp: 100, caps: 0 }).is_none());
        assert!(encode(&RewardEarly { quest: 1, award: 100, xp: 0, caps: 0 }).is_none());
        assert!(encode(&RewardEarly { quest: 1, award: 0, xp: 100, caps: 0 }).is_none());
        assert!(decode(&[0u8; BODY_LEN]).is_none());
        let mut zero_quest = encode(&RewardEarly { quest: 1, award: 10, xp: 50, caps: 0 }).unwrap();
        zero_quest[0..4].copy_from_slice(&0u32.to_le_bytes());
        assert!(decode(&zero_quest).is_none());
        let mut zero_award = encode(&RewardEarly { quest: 1, award: 10, xp: 50, caps: 0 }).unwrap();
        zero_award[4..12].fill(0);
        assert!(decode(&zero_award).is_none());
        let mut zero_pay = encode(&RewardEarly { quest: 1, award: 10, xp: 50, caps: 0 }).unwrap();
        zero_pay[12..20].fill(0);
        assert!(decode(&zero_pay).is_none());
        // Short, over-length, and > 1024 garbage bodies are rejected.
        assert!(decode(&[]).is_none());
        assert!(decode(&[1u8; BODY_LEN - 1]).is_none());
        assert!(decode(&[1u8; BODY_LEN + 1]).is_none());
        assert!(decode(&[0xFFu8; 1025]).is_none());
    }

    #[test]
    fn receiver_dedupes_copies_within_window_and_allows_new_award_or_after_window() {
        let t = Instant::now();
        let mut rx = Receiver::default();
        let r1 = RewardEarly { quest: 0x100, award: 100, xp: 200, caps: 0 };
        assert!(rx.take(&r1, t));
        assert!(!rx.take(&r1, t), "second UDP copy suppressed");
        assert!(!rx.take(&r1, t + Duration::from_millis(50)), "third UDP copy suppressed");
        // Another award or different quest passes immediately.
        assert!(rx.take(&RewardEarly { award: 200, ..r1 }, t));
        assert!(rx.take(&RewardEarly { quest: 0x200, ..r1 }, t));
        // After COPY_WINDOW or clear(), the same (quest, award) is accepted again.
        assert!(rx.take(&r1, t + COPY_WINDOW));
        rx.clear();
        assert!(rx.take(&r1, t + COPY_WINDOW));
    }
}
