//! Guest-owned inventory. The host authorizes, the owner commits, the receipt
//! completes the call. Never replay a request on reset or infer success from a snapshot.
use super::*;
use fnv_codemod::phase3a::{Exchange, InventoryMessage as Msg};
use std::time::Duration;

/// How old a guest's list of what it carries may be.
const TIMEOUT: Duration = Duration::from_secs(15);
/// How long an exchange without an answer holds back the guest's next one. The exchange itself
/// stays open while the guest is there: it has paid by the time it answers, so giving up early
/// takes its payment for nothing. An answer nobody asked for is kept this long and [`TIMEOUT`].
const RECEIPT_WAIT: Duration = Duration::from_secs(60);
/// The most exchanges kept for one guest: one that never answers leaves the others their room.
const PER_GUEST: usize = 256 / nvf_coop::net::MAX_GUESTS;

/// Whether this packet asks a guest for an exchange of the mod `id`.
fn asks(wire: &CodemodWireMsg, id: &str) -> bool {
    let CodemodWireMsg::Inventory(bytes) = wire else { return false };
    matches!(Msg::decode(bytes), Some(Msg::Apply { owner, .. }) if owner == id)
}

pub(super) fn exchange_packet(wire: &CodemodWireMsg) -> bool {
    let CodemodWireMsg::Inventory(bytes) = wire else { return false };
    matches!(Msg::decode(bytes), Some(Msg::Apply { .. } | Msg::Receipt { .. }))
}

struct Ticket {
    owner: String,
    peer: u32,
    session: u64,
    /// When it was asked for; once it has a result, when that came.
    since: Instant,
    result: Option<Result<(), String>>,
}

#[derive(Default)]
pub(super) struct Transactions {
    pub(super) permissions: BTreeMap<String, (bool, bool)>,
    // Host state. Ticket numbers are never recycled during this bridge's lifetime.
    next: u32,
    guests: BTreeMap<u32, (u64, Instant, BTreeMap<u32, i32>)>,
    tickets: BTreeMap<u32, Ticket>,
    // Guest state. One ordered reliable stream from the host.
    session: Option<u64>,
    last_ticket: u32,
    last_snapshot: Option<(Instant, Vec<(u32, i32)>)>,
    next_sample: Option<Instant>,
}

impl Transactions {
    /// A mod gone: nobody asks for its exchanges any more.
    fn retire(&mut self, owner: &str) {
        self.tickets.retain(|ticket, t| {
            if t.owner == owner && t.result.is_none() {
                warn!("inventory ticket {ticket} mod={owner} gone before the answer, outcome unknown");
            }
            t.owner != owner
        });
    }

    pub(super) fn leave(&mut self, peer: u32) {
        self.guests.remove(&peer);
        for (ticket, t) in &mut self.tickets {
            if t.peer == peer && t.result.is_none() {
                warn!("inventory ticket {ticket} peer {peer} disconnected, outcome unknown");
                t.since = Instant::now();
                t.result = Some(Err("disconnected, outcome unknown".into()));
            }
        }
    }

    pub(super) fn disconnect(&mut self) {
        for peer in self.guests.keys().copied().collect::<Vec<_>>() {
            self.leave(peer);
        }
        self.session = None;
        self.last_ticket = 0;
        self.last_snapshot = None;
        self.next_sample = None;
    }

    fn accept(&mut self, session: u64, ticket: u32) -> bool {
        if self.session != Some(session) || ticket <= self.last_ticket {
            return false;
        }
        self.last_ticket = ticket;
        true
    }

    pub(super) fn status(&mut self, owner: &str, ticket: u32) -> Result<bool, String> {
        let t = self.tickets.get(&ticket).filter(|t| t.owner == owner)
            .ok_or("unknown inventory ticket")?;
        let result = match &t.result {
            Some(r) => r.clone().map(|()| true),
            None => return Ok(false),
        };
        self.tickets.remove(&ticket);
        result
    }
}

impl Phase3aInner {
    fn inventory_packet(&mut self, to: Option<u8>, msg: Msg) -> Result<(), String> {
        let bytes = msg.encode().ok_or("inventory message too large")?;
        self.push_outbound(OutboundPacket { to, reliable: true, wire: CodemodWireMsg::Inventory(bytes) })
            .then_some(())
            .ok_or_else(|| "guest inventory busy".into())
    }

    fn guest(&self, owner: &str, peer: u32) -> Result<&(u64, Instant, BTreeMap<u32, i32>), String> {
        if !self.connected || !self.is_host || peer == 0 || !self.peer_matches_local_mod(peer, owner)
            || !self.peers.iter().any(|p| p.peer_id == peer)
        {
            return Err("guest unavailable or mod mismatch".into());
        }
        self.transactions.guests.get(&peer).filter(|g| g.1.elapsed() < TIMEOUT)
            .ok_or_else(|| "waiting for inventory snapshot".into())
    }

    /// A mod gone: what it asked of a guest and is not sent yet stays unsent.
    pub(super) fn retire_exchanges(&mut self, owner: &str) {
        self.outbound.retain(|p| !asks(&p.wire, owner));
        self.transactions.retire(owner);
    }

    pub(super) fn count_for(&self, owner: &str, peer: u32, item: u32) -> Result<i32, String> {
        if !self.transactions.permissions.get(owner).is_some_and(|p| p.0) {
            return Err("guest inventory read denied".into());
        }
        Ok(self.guest(owner, peer)?.2.get(&item).copied().unwrap_or(0))
    }

    pub(super) fn submit(&mut self, owner: &str, peer: u32, exchange: Exchange) -> Result<u32, String> {
        exchange.validate()?;
        if !self.transactions.permissions.get(owner).is_some_and(|p| p.1) {
            return Err("guest inventory write denied".into());
        }
        let session = self.guest(owner, peer)?.0;
        let to = u8::try_from(peer).map_err(|_| "invalid peer")?;
        let tx = &mut self.transactions;
        if tx.tickets.values().filter(|t| t.peer == peer).count() >= PER_GUEST {
            tx.tickets.retain(|_, t| t.peer != peer || t.result.is_none() || t.since.elapsed() < RECEIPT_WAIT + TIMEOUT);
        }
        if tx.tickets.values().filter(|t| t.peer == peer).count() >= PER_GUEST || tx.tickets.values().any(|t|
            t.peer == peer && t.result.is_none() && t.since.elapsed() < RECEIPT_WAIT)
        {
            return Err("guest inventory busy".into());
        }
        let ticket = tx.next.checked_add(1).ok_or("ticket space exhausted")?;
        tx.next = ticket;
        info!("inventory request mod={owner} peer={peer} ticket={ticket} {exchange:?}");
        self.inventory_packet(Some(to), Msg::Apply { session, ticket, owner: owner.into(), exchange })?;
        self.transactions.tickets.insert(ticket, Ticket {
            owner: owner.into(), peer, session, since: Instant::now(), result: None,
        });
        Ok(ticket)
    }

    fn snapshot(&mut self, sim: &crate::sim::SimState, force: bool) {
        let now = Instant::now();
        if !force && self.transactions.next_sample.is_some_and(|at| at > now) {
            return;
        }
        self.transactions.next_sample = Some(now + Duration::from_millis(500));
        if !self.transactions.permissions.iter().any(|(id, &(read, write))|
            (read || write) && self.peer_matches_local_mod(0, id)) {
            return;
        }
        let Ok(inv) = sim.world.inspect_inventory(fnv_sim::FormId::PLAYER_REF) else { return };
        let counts: Vec<_> = inv.iter().map(|(id, n)| (id.0, n)).collect();
        if !force && self.transactions.last_snapshot.as_ref().is_some_and(|(at, old)|
            at.elapsed() < Duration::from_secs(5) && *old == counts) {
            return;
        }
        let session = *self.transactions.session.get_or_insert_with(Msg::session_id);
        if self.inventory_packet(None, Msg::Snapshot { session, counts: counts.clone() }).is_ok() {
            self.transactions.last_snapshot = Some((now, counts));
        }
    }
}

impl Phase3aBridge {
    pub fn publish_inventory(&self, sim: &crate::sim::SimState) {
        let mut inner = self.lock();
        if inner.is_client() {
            inner.snapshot(sim, false);
        }
    }

    /// The link had no room for this message. A guest's answer goes out again: it has paid. What
    /// the host asked for never left, so the mod is told so and may ask again.
    pub fn inventory_not_sent(&self, data: &[u8]) {
        let mut inner = self.lock();
        match Msg::decode(data) {
            Some(Msg::Apply { session, ticket, .. }) if inner.is_host => {
                if let Some(t) = inner.transactions.tickets.get_mut(&ticket)
                    .filter(|t| t.session == session && t.result.is_none())
                {
                    warn!("inventory ticket {ticket} mod={} peer {} could not be sent", t.owner, t.peer);
                    t.since = Instant::now();
                    t.result = Some(Err("inventory request could not be sent".into()));
                }
            }
            Some(Msg::Receipt { session, ticket, result })
                if inner.is_client() && inner.transactions.session == Some(session) =>
            {
                let _ = inner.inventory_packet(None, Msg::Receipt { session, ticket, result });
            }
            _ => {}
        }
    }

    pub fn receive_inventory(&self, sender: u8, data: &[u8], sim: &mut crate::sim::SimState) {
        let mut inner = self.lock();
        let peer = u32::from(sender);
        if !inner.connected || inner.is_host != (sender != 0)
            || (inner.is_host && !inner.peers.iter().any(|p| p.peer_id == peer))
        {
            return;
        }
        // A pair of full snapshots can exhaust the entire snapshot budget.
        // Reserve a separate bounded allowance for small receipts.
        let small = inner.is_host && data.len() <= 256;
        let parsed = if small { Msg::decode(data) } else { None };
        let bucket = if matches!(&parsed, Some(Msg::Receipt { .. })) {
            "__inventory_receipt__"
        } else {
            "__inventory__"
        };
        if !inner.check_inbound_rate(peer, bucket, data.len()) {
            return;
        }
        let message = if small { parsed } else { Msg::decode(data) };
        match message {
            Some(Msg::Snapshot { session, counts }) if inner.is_host => {
                if counts.iter().any(|&(id, n)| id == 0 || n < 0) { return; }
                let tx = &mut inner.transactions;
                if tx.guests.get(&peer).is_some_and(|g| g.0 != session) { tx.leave(peer); }
                tx.guests.insert(peer, (session, Instant::now(), counts.into_iter().collect()));
            }
            Some(Msg::Apply { session, ticket, owner, exchange }) if inner.is_client() => {
                // Even if the link is wedged, never spend without room for the answer.
                if inner.outbound.len() >= MAX_OUTBOUND_QUEUE
                    && inner.outbound.iter().all(|p| exchange_packet(&p.wire))
                {
                    warn!("no room for an inventory answer, not applying ticket {ticket}");
                    return;
                }
                if !inner.transactions.accept(session, ticket) { return; }
                // Refused is answered too: the host waits for as long as this guest is there.
                if !inner.peer_matches_local_mod(0, &owner)
                    || !inner.transactions.permissions.get(&owner).is_some_and(|p| p.1)
                {
                    let result = Err("guest inventory write denied".into());
                    let _ = inner.inventory_packet(None, Msg::Receipt { session, ticket, result });
                    return;
                }
                let result = exchange.apply(&mut sim.world);
                info!("inventory commit mod={owner} ticket={ticket} {exchange:?} result={result:?}");
                inner.snapshot(sim, true);
                let _ = inner.inventory_packet(None, Msg::Receipt { session, ticket, result });
            }
            Some(Msg::Receipt { session, ticket, result }) if inner.is_host => {
                if let Some(t) = inner.transactions.tickets.get_mut(&ticket)
                    .filter(|t| t.peer == peer && t.session == session && t.result.is_none())
                {
                    info!("inventory receipt mod={} peer={peer} ticket={ticket} result={result:?}", t.owner);
                    t.since = Instant::now();
                    t.result = Some(result);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reliable_exchange_commits_once_and_authenticates_receipt() {
        use crate::sim::test_world::{item_base, sim};
        use fnv_sim::FormId;
        let mut world = sim(vec![item_base(0x801), item_base(0x802)], vec![]);
        world.world.add_item(FormId::PLAYER_REF, FormId(0x801), 5).unwrap();
        let host = Phase3aBridge::new();
        let guest = Phase3aBridge::new();
        let peer = |peer_id| PeerInfo { peer_id, name: String::new(), is_host: peer_id == 0, ping_ms: 0 };
        for (bridge, id) in [(&host, 0), (&guest, 2)] {
            bridge.update_lobby_meta(true, id == 0, id, vec![peer(0), peer(2), peer(3)]);
            bridge.set_local_manifests(vec![LocalModManifest {
                mod_id: "test".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
            }]);
            bridge.set_inventory_permissions(BTreeMap::from([("test".into(), (true, true))]));
        }
        host.ingest_wire(2, true, guest.lock().handshake_wire());
        guest.ingest_wire(0, true, host.lock().handshake_wire());
        guest.publish_inventory(&world);
        for packet in guest.drain_outbound() {
            if let CodemodWireMsg::Inventory(data) = packet.wire {
                host.receive_inventory(2, &data, &mut world);
            }
        }
        assert_eq!(host.guest_count("test", 2, 0x801), Ok(5));
        let request = Exchange { take: vec![(0x801, 3)], give: vec![(0x802, 1)] };
        assert!(guest.guest_exchange("test", 2, request.clone()).is_err());
        // The mod list told to everybody at the start is not the exchange's.
        host.drain_outbound();
        let ticket = host.guest_exchange("test", 2, request).unwrap();
        for packet in host.drain_outbound() {
            assert_eq!(packet.to, Some(2));
            assert!(packet.reliable);
            if let CodemodWireMsg::Inventory(data) = packet.wire {
                guest.receive_inventory(0, &data, &mut world);
                guest.receive_inventory(0, &data, &mut world);
            }
        }
        let inv = world.world.inspect_inventory(FormId::PLAYER_REF).unwrap();
        assert_eq!((inv.count(FormId(0x801)), inv.count(FormId(0x802))), (2, 1));
        for packet in guest.drain_outbound() {
            if let CodemodWireMsg::Inventory(data) = packet.wire {
                host.receive_inventory(3, &data, &mut world);
                assert_eq!(host.exchange_status("test", ticket), Ok(false));
                host.receive_inventory(2, &data, &mut world);
            }
        }
        assert_eq!(host.exchange_status("test", ticket), Ok(true));
        assert!(host.exchange_status("test", ticket).is_err());
        assert_eq!(host.guest_count("test", 2, 0x801), Ok(2));

        // The local player spends stock after the snapshot. No partial grant.
        world.world.inventory_mut(FormId::PLAYER_REF).unwrap().remove(FormId(0x801), 1);
        let request = Exchange { take: vec![(0x801, 2)], give: vec![(0x802, 1)] };
        let ticket = host.guest_exchange("test", 2, request).unwrap();
        for packet in host.drain_outbound() {
            if let CodemodWireMsg::Inventory(data) = packet.wire {
                guest.receive_inventory(0, &data, &mut world);
            }
        }
        for packet in guest.drain_outbound() {
            if let CodemodWireMsg::Inventory(data) = packet.wire {
                host.receive_inventory(2, &data, &mut world);
            }
        }
        assert!(host.exchange_status("test", ticket).unwrap_err().contains("insufficient"));
        let inv = world.world.inspect_inventory(FormId::PLAYER_REF).unwrap();
        assert_eq!((inv.count(FormId(0x801)), inv.count(FormId(0x802))), (1, 1));

        // Lose the connection after commit but before acknowledgement.
        let request = Exchange { take: vec![(0x801, 1)], give: vec![(0x802, 1)] };
        let ticket = host.guest_exchange("test", 2, request).unwrap();
        let packet = host.drain_outbound().pop().unwrap();
        let CodemodWireMsg::Inventory(data) = packet.wire else { panic!("missing request") };
        guest.receive_inventory(0, &data, &mut world);
        let replies = guest.drain_outbound();
        host.on_peer_left(2);
        guest.on_disconnected();
        for packet in replies {
            if let CodemodWireMsg::Inventory(reply) = packet.wire {
                host.receive_inventory(2, &reply, &mut world);
            }
        }
        assert!(host.exchange_status("test", ticket).unwrap_err().contains("unknown"));
        assert!(host.guest_count("test", 2, 0x801).is_err());
        guest.update_lobby_meta(true, false, 2, vec![peer(0), peer(2)]);
        guest.ingest_wire(0, true, host.lock().handshake_wire());
        guest.publish_inventory(&world);
        guest.receive_inventory(0, &data, &mut world);
        let inv = world.world.inspect_inventory(FormId::PLAYER_REF).unwrap();
        assert_eq!((inv.count(FormId(0x801)), inv.count(FormId(0x802))), (0, 2));
    }

    #[test]
    fn receipt_survives_exhausted_snapshot_budget() {
        let host = Phase3aBridge::new();
        let peer = PeerInfo { peer_id: 2, name: String::new(), is_host: false, ping_ms: 0 };
        host.update_lobby_meta(true, true, 0, vec![peer]);
        let mut world = crate::sim::test_world::sim(vec![], vec![]);
        {
            let mut inner = host.lock();
            inner.transactions.tickets.insert(1, Ticket {
                owner: "test".into(), peer: 2, session: 7,
                since: Instant::now(), result: None,
            });
            assert!(inner.check_inbound_rate(2, "__inventory__", 65_536));
        }
        let reply = Msg::Receipt { session: 7, ticket: 1, result: Ok(()) };
        host.receive_inventory(2, &reply.encode().unwrap(), &mut world);
        assert_eq!(host.exchange_status("test", 1), Ok(true));
    }

    #[test]
    fn a_late_answer_still_counts_and_a_lost_one_does_not_block_the_guest() {
        let host = Phase3aBridge::new();
        let peer = PeerInfo { peer_id: 2, name: String::new(), is_host: false, ping_ms: 0 };
        host.update_lobby_meta(true, true, 0, vec![peer]);
        host.set_local_manifests(vec![LocalModManifest {
            mod_id: "test".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }]);
        host.set_inventory_permissions(BTreeMap::from([("test".into(), (true, true))]));
        let list = host.lock().handshake_wire();
        host.ingest_wire(2, true, list);
        host.lock().transactions.guests.insert(2, (7, Instant::now(), BTreeMap::new()));
        let buy = || host.guest_exchange("test", 2, Exchange { take: vec![(0x801, 1)], give: vec![(0x802, 1)] });
        let age = |ticket: u32, by: u64| {
            let mut inner = host.lock();
            let t = inner.transactions.tickets.get_mut(&ticket).unwrap();
            t.since = t.since.checked_sub(Duration::from_secs(by)).expect("the clock runs that long");
        };
        let ticket = buy().unwrap();
        age(ticket, 20);
        assert_eq!(host.exchange_status("test", ticket), Ok(false));
        assert!(buy().unwrap_err().contains("busy"));
        let mut world = crate::sim::test_world::sim(vec![], vec![]);
        let reply = Msg::Receipt { session: 7, ticket, result: Ok(()) };
        host.receive_inventory(2, &reply.encode().unwrap(), &mut world);
        assert_eq!(host.exchange_status("test", ticket), Ok(true));

        // Later than a minute: the next exchange goes ahead, and the answer still counts.
        let ticket = buy().unwrap();
        age(ticket, 60);
        assert_eq!(host.exchange_status("test", ticket), Ok(false));
        let next = buy().unwrap();
        age(ticket, 16);
        assert!(buy().unwrap_err().contains("busy"));
        let reply = Msg::Receipt { session: 7, ticket, result: Ok(()) };
        for _ in 0..2 {
            host.receive_inventory(2, &reply.encode().unwrap(), &mut world);
        }
        // A new request between the answer and the question does not lose the answer.
        assert!(buy().unwrap_err().contains("busy"));
        assert_eq!(host.exchange_status("test", ticket), Ok(true));
        assert!(host.exchange_status("test", ticket).is_err());
        // The wait ends with the guest, and with the mod.
        host.lock().transactions.leave(2);
        assert!(host.exchange_status("test", next).unwrap_err().contains("unknown"));
        host.lock().transactions.guests.insert(2, (8, Instant::now(), BTreeMap::new()));
        let ticket = buy().unwrap();
        host.lock().transactions.retire("other");
        assert_eq!(host.exchange_status("test", ticket), Ok(false));
        // Only the part of the mod that asked takes its exchanges along, and the unsent ask.
        use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
        let retire = |tier, reason| host.apply_actions(&[Phase3aAction::Scope(ScopeEvent::OwnerRetired {
            owner: OwnerScope::new(SessionEpoch(1), "test", InstanceGeneration(1), tier),
            reason, targets: vec![], released: vec![],
        })]);
        let waits = || host.lock().outbound.iter().any(|p| asks(&p.wire, "test"));
        retire(TierKind::Visual, fnv_codemod::RetireReason::VisualFault);
        retire(TierKind::Motion, fnv_codemod::RetireReason::MotionFault);
        assert_eq!(host.exchange_status("test", ticket), Ok(false));
        assert!(waits());
        retire(TierKind::Gameplay, fnv_codemod::RetireReason::Unload);
        assert!(host.exchange_status("test", ticket).is_err());
        assert!(!waits());
        assert!(buy().is_ok());
    }

    #[test]
    fn a_guest_that_never_answers_leaves_the_others_their_room() {
        let host = Phase3aBridge::new();
        let peer = |peer_id| PeerInfo { peer_id, name: String::new(), is_host: false, ping_ms: 0 };
        host.update_lobby_meta(true, true, 0, vec![peer(2), peer(3)]);
        host.set_local_manifests(vec![LocalModManifest {
            mod_id: "test".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }]);
        host.set_inventory_permissions(BTreeMap::from([("test".into(), (true, true))]));
        let long_ago = Instant::now().checked_sub(RECEIPT_WAIT).expect("the clock runs that long");
        for id in [2, 3] {
            let list = host.lock().handshake_wire();
            host.ingest_wire(id, true, list);
            host.lock().transactions.guests.insert(id.into(), (7, Instant::now(), BTreeMap::new()));
        }
        let ask = |peer| host.guest_exchange("test", peer, Exchange { take: vec![(0x801, 1)], give: vec![] });
        for _ in 0..PER_GUEST {
            let ticket = ask(2).unwrap();
            host.lock().transactions.tickets.get_mut(&ticket).unwrap().since = long_ago;
        }
        assert!(ask(2).unwrap_err().contains("busy"));
        let ticket = ask(3).unwrap();
        {
            let mut inner = host.lock();
            let t = inner.transactions.tickets.get_mut(&ticket).unwrap();
            t.result = Some(Ok(()));
            t.since = long_ago.checked_sub(TIMEOUT).expect("the clock runs that long");
        }
        // An answer nobody has asked for yet stays while its guest has room.
        assert!(ask(3).is_ok());
        assert_eq!(host.exchange_status("test", ticket), Ok(true));
    }

    #[test]
    fn a_full_queue_loses_no_exchange_and_says_when_it_takes_no_more() {
        let host = Phase3aBridge::new();
        let peer = PeerInfo { peer_id: 2, name: String::new(), is_host: false, ping_ms: 0 };
        host.update_lobby_meta(true, true, 0, vec![peer]);
        host.set_local_manifests(vec![LocalModManifest {
            mod_id: "test".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }]);
        host.set_inventory_permissions(BTreeMap::from([("test".into(), (true, true))]));
        let list = host.lock().handshake_wire();
        host.ingest_wire(2, true, list);
        host.lock().transactions.guests.insert(2, (7, Instant::now(), BTreeMap::new()));
        let ask = || host.guest_exchange("test", 2, Exchange { take: vec![(0x801, 1)], give: vec![] });
        ask().unwrap();
        for _ in 0..=MAX_OUTBOUND_QUEUE {
            let mut inner = host.lock();
            let wire = inner.handshake_wire();
            assert!(inner.push_outbound(OutboundPacket { to: None, reliable: true, wire }));
        }
        {
            let mut inner = host.lock();
            assert_eq!(inner.outbound.len(), MAX_OUTBOUND_QUEUE);
            assert!(inner.outbound.iter().any(|p| asks(&p.wire, "test")));
            let answer = Msg::Receipt { session: 7, ticket: 1, result: Ok(()) }.encode().unwrap();
            inner.outbound.clear();
            inner.outbound.extend((0..MAX_OUTBOUND_QUEUE).map(|_| OutboundPacket {
                to: None, reliable: true, wire: CodemodWireMsg::Inventory(answer.clone()),
            }));
            inner.transactions.tickets.clear();
        }
        // The mod hears it at once and has no ticket to wait for.
        assert!(ask().unwrap_err().contains("busy"));
        assert!(host.lock().transactions.tickets.is_empty());
        assert_eq!(host.lock().outbound.len(), MAX_OUTBOUND_QUEUE);
    }

    #[test]
    fn a_guest_without_the_mod_answers_that_it_refuses() {
        use crate::sim::test_world::{item_base, sim};
        use fnv_sim::FormId;
        let guest = Phase3aBridge::new();
        let peer = PeerInfo { peer_id: 0, name: String::new(), is_host: true, ping_ms: 0 };
        guest.update_lobby_meta(true, false, 2, vec![peer]);
        guest.lock().transactions.session = Some(7);
        guest.drain_outbound();
        let mut world = sim(vec![item_base(0x801), item_base(0x802)], vec![]);
        world.world.add_item(FormId::PLAYER_REF, FormId(0x801), 1).unwrap();
        let exchange = Exchange { take: vec![(0x801, 1)], give: vec![(0x802, 1)] };
        let ask = Msg::Apply { session: 7, ticket: 4, owner: "test".into(), exchange };
        for _ in 0..2 {
            guest.receive_inventory(0, &ask.encode().unwrap(), &mut world);
        }
        let answers: Vec<_> = guest.drain_outbound().into_iter().filter_map(|p| match p.wire {
            CodemodWireMsg::Inventory(data) => Msg::decode(&data),
            _ => None,
        }).collect();
        assert!(matches!(answers.as_slice(), [Msg::Receipt { session: 7, ticket: 4, result: Err(_) }]));
        let inv = world.world.inspect_inventory(FormId::PLAYER_REF).unwrap();
        assert_eq!((inv.count(FormId(0x801)), inv.count(FormId(0x802))), (1, 0));
    }

    #[test]
    fn a_full_link_repeats_the_answer_and_fails_the_request() {
        let guest = Phase3aBridge::new();
        guest.update_lobby_meta(true, false, 2, vec![]);
        guest.lock().transactions.session = Some(7);
        let answer = Msg::Receipt { session: 7, ticket: 1, result: Ok(()) }.encode().unwrap();
        guest.inventory_not_sent(&answer);
        assert!(matches!(guest.drain_outbound().as_slice(),
            [OutboundPacket { reliable: true, wire: CodemodWireMsg::Inventory(data), .. }] if *data == answer));
        // An answer of a session that is over is nobody's.
        guest.lock().transactions.session = Some(8);
        guest.inventory_not_sent(&answer);
        assert!(guest.drain_outbound().is_empty());

        let host = Phase3aBridge::new();
        host.update_lobby_meta(true, true, 0, vec![]);
        host.lock().transactions.tickets.insert(1, Ticket {
            owner: "test".into(), peer: 2, session: 7, since: Instant::now(), result: None,
        });
        let exchange = Exchange { take: vec![(0x801, 1)], give: vec![] };
        host.inventory_not_sent(&Msg::Apply { session: 7, ticket: 1, owner: "test".into(), exchange }.encode().unwrap());
        assert!(host.exchange_status("test", 1).unwrap_err().contains("not be sent"));
        assert!(host.drain_outbound().is_empty(), "never asked twice");
    }

    #[test]
    fn disconnect_invalidates_pending_and_replay_cannot_commit_twice() {
        let mut tx = Transactions { session: Some(7), ..Default::default() };
        assert!(tx.accept(7, 1));
        assert!(!tx.accept(7, 1));
        tx.tickets.insert(1, Ticket { owner: "test".into(), peer: 2, session: 7,
            since: Instant::now(), result: None });
        assert_eq!(tx.status("test", 1), Ok(false));
        tx.leave(2);
        assert!(tx.status("test", 1).is_err());
        tx.disconnect();
        tx.session = Some(8);
        assert!(!tx.accept(7, 2));
        assert!(tx.accept(8, 2));
    }
}
