//! Arbitrary and mutated bytes against every nvf-nat decoder a peer, a router or the
//! network reaches (#4948): STUN, the router's port-mapping answers, the hosted relay's
//! frames, and the relay server and client that take them. Each must never panic; valid
//! messages round-trip; a valid message with one byte changed is rejected or decodes to
//! what the changed bytes say.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use nvf_nat::hosted::{self, Op, ServerConfig, Side};
use nvf_nat::portmap;
use nvf_nat::stun;
use proptest::prelude::*;

fn addr() -> impl Strategy<Value = SocketAddr> {
    prop_oneof![
        (any::<[u8; 4]>(), any::<u16>()).prop_map(|(ip, p)| SocketAddr::from((Ipv4Addr::from(ip), p))),
        (any::<[u8; 16]>(), any::<u16>()).prop_map(|(ip, p)| SocketAddr::from((Ipv6Addr::from(ip), p))),
    ]
}

fn op() -> impl Strategy<Value = Op> {
    prop::sample::select(vec![Op::Bind, Op::Bound, Op::Refused, Op::Data, Op::Challenge])
}

/// A valid message with one byte replaced, or cut short, or with bytes added.
fn mutated(valid: Vec<u8>) -> impl Strategy<Value = Vec<u8>> {
    let n = valid.len();
    prop_oneof![
        (0..n.max(1), any::<u8>()).prop_map({
            let v = valid.clone();
            move |(i, b)| {
                let mut v = v.clone();
                if let Some(x) = v.get_mut(i) {
                    *x = b;
                }
                v
            }
        }),
        (0..=n).prop_map({
            let v = valid.clone();
            move |k| v[..k].to_vec()
        }),
        prop::collection::vec(any::<u8>(), 1..64).prop_map(move |tail| {
            let mut v = valid.clone();
            v.extend(tail);
            v
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn stun_takes_any_bytes(b in prop::collection::vec(any::<u8>(), 0..600)) {
        let _ = stun::is_stun(&b);
        let _ = stun::decode(&b);
    }

    /// Bytes that pass the header check (the magic cookie in place) with random attributes
    /// after it: the attribute walk is where lengths are read.
    #[test]
    fn stun_takes_any_attributes(kind in any::<u16>(), tx in any::<[u8; 12]>(), attrs in prop::collection::vec(any::<u8>(), 0..400)) {
        let mut b = Vec::new();
        b.extend_from_slice(&(kind & 0x3fff).to_be_bytes());
        b.extend_from_slice(&(attrs.len() as u16).to_be_bytes());
        b.extend_from_slice(&0x2112_A442u32.to_be_bytes());
        b.extend_from_slice(&tx);
        b.extend_from_slice(&attrs);
        let _ = stun::decode(&b);
    }

    #[test]
    fn stun_success_round_trips(tx in any::<[u8; 12]>(), mapped in addr()) {
        let m = stun::decode(&stun::binding_success(tx, mapped)).unwrap();
        prop_assert_eq!(m.tx, tx);
        prop_assert_eq!(m.mapped, Some(mapped));
        prop_assert_eq!(m.error, None);
    }

    /// A success answer carries a FINGERPRINT, so one changed byte is rejected [documented:
    /// RFC 8489 section 14.7; a CRC-32 catches every single-byte change], except a change to
    /// the FINGERPRINT's own type, which makes it an unknown attribute that is skipped: the
    /// message then decodes as it was.
    #[test]
    fn stun_success_with_a_changed_byte_is_rejected((tx, mapped, i, x) in (any::<[u8; 12]>(), addr(), any::<prop::sample::Index>(), 1u8..=255)) {
        let good = stun::binding_success(tx, mapped);
        let mut b = good.clone();
        let i = i.index(b.len());
        b[i] ^= x;
        match stun::decode(&b) {
            Err(_) => {}
            Ok(m) => prop_assert_eq!(Ok(m), stun::decode(&good), "byte {} changed", i),
        }
    }

    #[test]
    fn stun_gather_takes_any_answer(from in addr(), b in prop::collection::vec(any::<u8>(), 0..200), tx in any::<[u8; 12]>()) {
        let now = Instant::now();
        let server = SocketAddr::from(([192, 0, 2, 1], 3478));
        let mut g = stun::Gather::new(&[(server, tx)], now);
        let _ = g.poll(now);
        let _ = g.on_packet(from, &b);
        let _ = g.on_packet(server, &b);
        let _ = g.result();
    }

    #[test]
    fn portmap_takes_any_bytes(b in prop::collection::vec(any::<u8>(), 0..200)) {
        let _ = portmap::decode(&b);
    }

    #[test]
    fn portmap_mapper_takes_any_answer(b in prop::collection::vec(any::<u8>(), 0..200), nonce in any::<[u8; 12]>()) {
        let now = Instant::now();
        let gw = std::net::IpAddr::from([192, 168, 1, 1]);
        let mut m = portmap::Mapper::new(gw, std::net::IpAddr::from([192, 168, 1, 20]), 47000, nonce, now);
        let _ = m.poll(now);
        let from = m.gateway();
        let _ = m.on_packet(from, &b, now);
        let _ = m.outcome();
        let _ = m.release();
    }

    #[test]
    fn hosted_takes_any_bytes(b in prop::collection::vec(any::<u8>(), 0..200)) {
        let _ = hosted::decode(&b);
        let _ = hosted::peek_session(&b);
    }

    #[test]
    fn hosted_round_trips(op in op(), session in any::<[u8; 16]>(), host in any::<bool>(), body in prop::collection::vec(any::<u8>(), 0..300)) {
        let side = if host { Side::Host } else { Side::Guest };
        let b = hosted::encode(op, &session, side, &body);
        let f = hosted::decode(&b).unwrap();
        prop_assert_eq!(f.op, op);
        prop_assert_eq!(f.session, session);
        prop_assert_eq!(f.side, side);
        prop_assert_eq!(f.body, &body[..]);
    }

    /// The relay server never panics on what any address sends it, and what it sends back
    /// is bounded by what came in (no amplification beyond a fixed reply).
    #[test]
    fn hosted_server_takes_any_datagrams(packets in prop::collection::vec((0u8..4, prop::collection::vec(any::<u8>(), 0..120)), 1..24)) {
        let mut s = hosted::Server::new(ServerConfig::default());
        let t0 = Instant::now();
        for (k, (who, raw)) in packets.iter().enumerate() {
            let from = SocketAddr::from(([198, 51, 100, *who], 40000 + *who as u16));
            let now = t0 + Duration::from_millis(k as u64 * 50);
            let out = s.on_datagram(from, raw, now);
            let sent: usize = out.iter().map(|(_, b)| b.len()).sum();
            prop_assert!(sent <= raw.len() + 256, "{} bytes out for {} in", sent, raw.len());
            s.expire(now);
        }
        let _ = s.stats();
    }

    /// Valid relay frames, mutated, sent to the server and to a client.
    #[test]
    fn hosted_frames_mutated(raw in (op(), any::<[u8; 16]>(), prop::collection::vec(any::<u8>(), 0..64))
        .prop_flat_map(|(op, s, body)| mutated(hosted::encode(op, &s, Side::Guest, &body)))) {
        let mut s = hosted::Server::new(ServerConfig::default());
        let now = Instant::now();
        let _ = s.on_datagram(SocketAddr::from(([203, 0, 113, 5], 5000)), &raw, now);
        let relay = SocketAddr::from(([203, 0, 113, 1], 3479));
        let mut c = hosted::Client::new(relay, [7; 16], Side::Host);
        let _ = c.poll(now);
        let _ = c.on_datagram(&raw);
        let _ = c.refused();
    }
}
