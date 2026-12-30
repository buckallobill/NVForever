//! Which players are cloaked, on its own negotiated lane (#10905,
//! `docs/design/coop-net-core.md`, feature `10905` revision `1`, optional). Each player's own
//! game alone knows its Stealth Boy, so each tells its own: a guest the host, the host every
//! guest, and the host passes a guest's on to the other guests as it takes it. The host's
//! enemies then measure a cloaked guest as they do the cloaked host, and everyone draws it.
//!
//! - [`Cloak`]: one player's Chameleon and Invisibility, whole points, with a wrapping number.
//! - [`encode`] / [`decode`]: the 5-byte body inside the kind-32 extension envelope.
//!
//! Told at once when it changes ([`crate::net::COPIES`] copies) and again now and then while
//! cloaked, so a lost packet and a player who joins later catch up; late and repeated ones
//! are dropped ([`crate::item_use::Receiver`]). A guest may only tell its own (the guard).
//! A build without the lane neither tells nor is told: its player counts as not cloaked, as
//! before. It is no bit of the player's state, since an older build refuses a whole state
//! with a bit it does not know. Everything here is `[design]`: co-op is NVForever's own.

/// The length of a body: player (1), number (2), Chameleon (1), Invisibility (1).
pub const BODY_LEN: usize = 5;

/// One player's cloak, as its own game has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cloak {
    pub player: u8,
    pub seq: u16,
    /// The Chameleon and Invisibility actor values, whole points, capped at 255.
    pub chameleon: u8,
    pub invisibility: u8,
}

impl Cloak {
    /// Whether either is 1 or more: what the host's detection asks of its own player.
    pub fn on(&self) -> bool {
        self.chameleon > 0 || self.invisibility > 0
    }
}

pub fn encode(c: &Cloak) -> [u8; BODY_LEN] {
    let seq = c.seq.to_le_bytes();
    [c.player, seq[0], seq[1], c.chameleon, c.invisibility]
}

/// A body as [`encode`] wrote it (`None` for any other length).
pub fn decode(b: &[u8]) -> Option<Cloak> {
    let &[player, s0, s1, chameleon, invisibility] = b else { return None };
    Some(Cloak { player, seq: u16::from_le_bytes([s0, s1]), chameleon, invisibility })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_bounds() {
        let c = Cloak { player: 3, seq: 0xABCD, chameleon: 75, invisibility: 1 };
        assert_eq!(decode(&encode(&c)), Some(c));
        assert!(decode(&encode(&c)[..4]).is_none());
        assert!(decode(&[0; 6]).is_none());
        assert!(c.on() && !Cloak { player: 3, ..Cloak::default() }.on());
    }
}
