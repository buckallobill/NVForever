//! The host's actors' stealth fields on their own negotiated lane (#9147,
//! `docs/design/coop-net-core.md`, feature `9147` revision `1`, optional): the host's world
//! runs its actors' scripts and the spells they add, so only the host's game knows which
//! of them are cloaked (a Stealth Boy's Chameleon, the Chupacabra nightkin by Novac) and
//! which effect shaders scripts play on them (`PlayMagicShaderVisuals`). A guest draws them
//! from this snapshot instead of from its own game.
//!
//! - [`Cloaked`]: one actor: its reference, its Chameleon (0 to 255, whole points), and the
//!   effect shaders scripts play on it (EFSH form ids, at most [`SHADERS_MAX`]).
//! - [`Fields`]: one snapshot: a wrapping sequence number and every actor of the guest's
//!   area with a field or a script shader (at most [`ACTORS_MAX`], by reference). An actor
//!   not in it has none: an empty snapshot says no actor there is cloaked.
//! - [`encode`] / [`decode`]: the bounded body inside the kind-32 extension envelope.
//! - [`Receiver`]: keeps only snapshots newer than the last taken ([`crate::item_use::newer`]).
//!
//! Host to guest only: the guard refuses one from a guest (`Reason::HostOnly`). A guest
//! without the lane never hears it and draws the actors from its own game, as before.
//! Everything here is `[design]`: co-op is NVForever's own.

use std::time::{Duration, Instant};

/// Actors in one snapshot at most: the nearest to the guest are kept [design].
pub const ACTORS_MAX: usize = 32;
/// Script-played effect shaders kept per actor at most [design].
pub const SHADERS_MAX: usize = 4;
/// The longest body: `seq` (2), count (1), and per actor reference (4), Chameleon (1),
/// shader count (1) and its shaders (4 each). Within the lane's 1024 bytes.
pub const BODY_MAX: usize = 3 + ACTORS_MAX * (6 + 4 * SHADERS_MAX);
const _: () = assert!(BODY_MAX <= 1024);

/// A host silent this long on the lane starts a new sequence run [design].
pub const RESYNC: Duration = Duration::from_secs(5);

/// One of the host's actors with a stealth field or a script-played effect shader.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cloaked {
    pub reference: u32,
    /// Its Chameleon actor value as the host's game holds it, whole points, capped at 255.
    /// The field is drawn at 1 or more (`stealth_field.rs`).
    pub chameleon: u8,
    /// The EFSH records scripts play on it, in the order they play.
    pub shaders: Vec<u32>,
}

/// The host's snapshot for one guest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fields {
    pub seq: u16,
    /// By reference, strictly increasing.
    pub actors: Vec<Cloaked>,
}

/// The message body; `None` over the bounds or when the actors are not strictly in
/// reference order (a reference twice).
pub fn encode(f: &Fields) -> Option<Vec<u8>> {
    if f.actors.len() > ACTORS_MAX || f.actors.windows(2).any(|w| w[0].reference >= w[1].reference) || f.actors.iter().any(|a| a.shaders.len() > SHADERS_MAX) {
        return None;
    }
    let mut b = Vec::with_capacity(BODY_MAX);
    b.extend_from_slice(&f.seq.to_le_bytes());
    b.push(f.actors.len() as u8);
    for a in &f.actors {
        b.extend_from_slice(&a.reference.to_le_bytes());
        b.push(a.chameleon);
        b.push(a.shaders.len() as u8);
        for s in &a.shaders {
            b.extend_from_slice(&s.to_le_bytes());
        }
    }
    Some(b)
}

/// A body as [`encode`] wrote it: `None` for one over the bounds, out of order, cut short or
/// with bytes left over.
pub fn decode(b: &[u8]) -> Option<Fields> {
    let mut r = b;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (head, rest) = (r.get(..n)?, r.get(n..)?);
        r = rest;
        Some(head)
    };
    let seq = u16::from_le_bytes(take(2)?.try_into().ok()?);
    let count = usize::from(take(1)?[0]);
    if count > ACTORS_MAX {
        return None;
    }
    let mut actors: Vec<Cloaked> = Vec::with_capacity(count);
    for _ in 0..count {
        let reference = u32::from_le_bytes(take(4)?.try_into().ok()?);
        if actors.last().is_some_and(|l| l.reference >= reference) {
            return None;
        }
        let chameleon = take(1)?[0];
        let n = usize::from(take(1)?[0]);
        if n > SHADERS_MAX {
            return None;
        }
        let shaders = (0..n).map(|_| Some(u32::from_le_bytes(take(4)?.try_into().ok()?))).collect::<Option<Vec<_>>>()?;
        actors.push(Cloaked { reference, chameleon, shaders });
    }
    if !r.is_empty() {
        return None;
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
        let actors = (0..ACTORS_MAX as u32).map(|i| Cloaked { reference: 0x000B_9A2D + i, chameleon: 255, shaders: vec![0x0012_3456 + i; SHADERS_MAX] }).collect();
        Fields { seq: 0xBEEF, actors }
    }

    #[test]
    fn round_trips_and_bounds() {
        let one = Fields { seq: 7, actors: vec![Cloaked { reference: 0x000B_9A2D, chameleon: 75, shaders: vec![0x0015_8A64] }] };
        assert_eq!(decode(&encode(&one).unwrap()), Some(one));
        let none = Fields { seq: u16::MAX, actors: Vec::new() };
        assert_eq!(decode(&encode(&none).unwrap()), Some(none));
        let f = full();
        let bytes = encode(&f).unwrap();
        assert_eq!(bytes.len(), BODY_MAX);
        assert_eq!(decode(&bytes), Some(f.clone()));

        let mut over = f.clone();
        over.actors.push(Cloaked { reference: u32::MAX, ..Default::default() });
        assert!(encode(&over).is_none(), "too many actors");
        let mut shaders = one_actor();
        shaders.actors[0].shaders = vec![1; SHADERS_MAX + 1];
        assert!(encode(&shaders).is_none(), "too many shaders");
        let mut twice = full();
        twice.actors[1].reference = twice.actors[0].reference;
        assert!(encode(&twice).is_none(), "a reference twice");

        assert!(decode(&[]).is_none());
        assert!(decode(&bytes[..bytes.len() - 1]).is_none(), "cut short");
        let mut long = bytes.clone();
        long.push(0);
        assert!(decode(&long).is_none(), "bytes left over");
        assert!(decode(&[0, 0, ACTORS_MAX as u8 + 1]).is_none(), "count over the bound");
        assert!(decode(&[0, 0, 1, 1, 0, 0, 0, 9, SHADERS_MAX as u8 + 1]).is_none(), "shaders over the bound");
        assert!(decode(&[0, 0, 2, 5, 0, 0, 0, 1, 0, 5, 0, 0, 0, 1, 0]).is_none(), "out of order");
    }

    fn one_actor() -> Fields {
        Fields { seq: 1, actors: vec![Cloaked { reference: 1, chameleon: 1, shaders: Vec::new() }] }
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
