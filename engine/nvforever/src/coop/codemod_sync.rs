//! Code Mods 0.3 Pillar 1 (`coop-net`) live engine synchronization over `nvf-coop`.
//!
//! Bridges `nvf_coop::net::Link` with `nvf_play::codemod_p3a::Phase3aBridge`
//! and dispatches `EventV03` to loaded API 0.3 mods. Host ride limits also
//! travel on this stream for API 0.2 vehicles.

use super::*;
use nvf_play::codemods::host_api::phase3a::{EventV03, PeerInfo};
use nvf_coop::codemod_net::{encode_reliable_chunks, ChunkReassembler, CodemodWireMsg};
use nvf_play::codemod_p3a::Phase3aBridge;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct CodemodSync {
    // None separates the old stream's last chunks from the new stream's first.
    inbound_rel: Vec<(u8, Option<Vec<u8>>)>,
    pub inbound_unrel: Vec<(u8, Vec<u8>)>,
    pub rel_resets: Vec<u8>,
    reassembler: ChunkReassembler,
    stream_seq: u16,
    was_connected: bool,
    handshake_sent: bool,
    known_peers: BTreeSet<u32>,
    left: BTreeSet<u8>,
    ride_power: Vec<(String, f32)>,
}

impl CodemodSync {
    // The final roster can already have somebody else in this slot. Drop only
    // data received before Left, keeping the new player's first handshake.
    pub(super) fn peer_left(&mut self, peer: u8) {
        self.inbound_rel.retain(|(from, _)| *from != peer);
        self.inbound_unrel.retain(|(from, _)| *from != peer);
        self.rel_resets.retain(|id| *id != peer);
        self.reassembler.reset_peer(peer);
        self.left.insert(peer);
    }

    pub(super) fn reset_stream(&mut self, peer: u8) {
        self.rel_resets.push(peer);
        self.inbound_rel.push((peer, None));
        self.inbound_unrel.retain(|(sender, _)| *sender != peer);
    }

    pub(super) fn reliable(&mut self, peer: u8, item: Vec<u8>) {
        self.inbound_rel.push((peer, Some(item)));
    }
}

pub(super) fn pump(
    (time, real): (Res<Time>, Res<Time<Real>>),
    mut coop: ResMut<Coop>,
    (bridge, empty, corner): (Option<Res<Phase3aBridge>>, Local<Phase3aBridge>, Option<ResMut<nvf_play::corner_messages::CornerMessages>>),
    rides: Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
    mut reach: nvf_play::script::ScriptReach,
) {
    // Even with discovery disabled, compare the other side's list with an empty
    // one. Keep this bridge local to the transport. It has no mods or permissions.
    let loaded = bridge.is_some();
    let left = std::mem::take(&mut coop.codemod.left);
    if !loaded && coop.link.is_none() && !coop.codemod.was_connected {
        coop.codemod.inbound_rel.clear();
        coop.codemod.inbound_unrel.clear();
        coop.codemod.rel_resets.clear();
        return;
    }
    let bridge = bridge.as_deref().unwrap_or(&empty);

    let inbound_rel = std::mem::take(&mut coop.codemod.inbound_rel);
    let inbound_unrel = std::mem::take(&mut coop.codemod.inbound_unrel);
    let rel_resets = std::mem::take(&mut coop.codemod.rel_resets);

    let is_host = coop.is_host();
    let guest_peer_id = coop.link.as_ref().and_then(nvf_coop::net::Link::id);
    // Treat a guest as connected only once Welcomed (`link.id().is_some()`), so we
    // never misreport `local_peer_id == 0` or skip host `pid == 0` before handshake.
    let connected = coop.link.is_some() && (is_host || guest_peer_id.is_some());
    if !connected {
        if coop.codemod.was_connected {
            coop.codemod.was_connected = false;
            coop.codemod.handshake_sent = false;
            coop.codemod.known_peers.clear();
            coop.codemod.ride_power.clear();
            if let Some(rides) = &rides { rides.receive_ride_power(Vec::new()); }
            coop.codemod.reassembler.clear();
            bridge.on_disconnected();
        }
        // Still drain any solo local pending events cleanly.
        let pending = bridge.drain_pending_events();
        dispatch_events(&pending, script.as_deref_mut(), sim.as_deref_mut(), &mut reach);
        return;
    }

    let local_peer_id = if is_host {
        0u32
    } else {
        let Some(id) = guest_peer_id else { return };
        u32::from(id)
    };
    let rtts: HashMap<u8, u32> = coop
        .link
        .as_ref()
        .map(|l| {
            l.paths()
                .into_iter()
                .filter_map(|(id, _, rtt)| rtt.map(|d| (id, d.as_millis().min(u32::MAX as u128) as u32)))
                .collect()
        })
        .unwrap_or_default();

    let mut peers = Vec::with_capacity(coop.peers.len() + 1);
    peers.push(PeerInfo {
        peer_id: local_peer_id,
        name: coop.name.clone(),
        is_host,
        ping_ms: 0,
    });
    for (&pid, peer) in &coop.peers {
        let pid_u32 = u32::from(pid);
        if pid_u32 == local_peer_id {
            continue;
        }
        peers.push(PeerInfo {
            peer_id: pid_u32,
            name: peer.name.clone(),
            is_host: pid == 0,
            ping_ms: rtts.get(&pid).copied().unwrap_or(0),
        });
    }

    let mut events_to_dispatch: Vec<EventV03> = Vec::new();
    for id in left {
        let pid = u32::from(id);
        let known = coop.codemod.known_peers.remove(&pid);
        let event = bridge.on_peer_left(pid);
        if known {
            events_to_dispatch.push(event);
        }
    }
    bridge.update_lobby_meta(true, is_host, local_peer_id, peers.clone());

    if !coop.codemod.was_connected {
        coop.codemod.was_connected = true;
        coop.codemod.handshake_sent = false;
    }
    if !coop.codemod.handshake_sent {
        bridge.send_handshake(None);
        coop.codemod.handshake_sent = true;
    }

    let mut refresh_power = false;
    let reset_power = !rel_resets.is_empty();
    // Track peer joins and departures.
    let current_peer_ids: BTreeSet<u32> = peers
        .iter()
        .map(|p| p.peer_id)
        .filter(|&id| id != local_peer_id)
        .collect();
    for peer in &peers {
        if peer.peer_id != local_peer_id && coop.codemod.known_peers.insert(peer.peer_id) {
            refresh_power = true;
            events_to_dispatch.push(bridge.on_peer_joined(peer.clone()));
        }
    }
    let departed: Vec<u32> = coop
        .codemod
        .known_peers
        .difference(&current_peer_ids)
        .copied()
        .collect();
    for &pid in &departed {
        coop.codemod.known_peers.remove(&pid);
        if let Ok(pid_u8) = u8::try_from(pid) {
            coop.codemod.reassembler.reset_peer(pid_u8);
        }
        events_to_dispatch.push(bridge.on_peer_left(pid));
    }

    let now = std::time::Instant::now();
    coop.codemod
        .reassembler
        .prune_stale(now, std::time::Duration::from_secs(15));

    for (sender, item) in inbound_rel.into_iter().filter(|(from, _)| !departed.contains(&u32::from(*from))) {
        let Some(item) = item else {
            coop.codemod.reassembler.reset_peer(sender);
            bridge.on_rel_reset(sender);
            continue;
        };
        if let Some(wire) = coop.codemod.reassembler.push_item_at(sender, &item, now) {
            if !loaded && !matches!(&wire, CodemodWireMsg::ManifestHandshake { .. }) {
                continue;
            }
            match wire {
                CodemodWireMsg::Inventory(data) => {
                    if let Some(sim) = sim.as_deref_mut() {
                        bridge.receive_inventory(sender, &data, sim);
                    }
                }
                CodemodWireMsg::RidePower(limits) => {
                    if !is_host && sender == 0 {
                        if let Some(rides) = &rides { rides.receive_ride_power(limits); }
                    }
                }
                other => events_to_dispatch.extend(bridge.ingest_wire(sender, true, other)),
            }
        }
    }
    for (sender, payload) in inbound_unrel.into_iter().filter(|_| loaded) {
        if let Some(wire) = CodemodWireMsg::decode_unreliable(&payload) {
            events_to_dispatch.extend(bridge.ingest_wire(sender, false, wire));
        }
    }

    if let Some(mut corner) = corner {
        for text in bridge.take_mod_sync_warnings(corner.remaining_capacity()) {
            info!("co-op: {text}");
            corner.push(nvf_play::script_events::Note { text, seconds: Some(5.0), ..default() });
        }
    }

    if let Some(sim) = sim.as_deref().filter(|_| loaded) {
        bridge.publish_inventory(sim);
    }
    // One long frame (a load) is not the host's silence.
    bridge.tick_clocks(time.delta_secs(), real.delta_secs().min(1.0));
    events_to_dispatch.extend(bridge.drain_pending_events());

    dispatch_events(
        &events_to_dispatch,
        script.as_deref_mut(),
        sim.as_deref_mut(),
        &mut reach,
    );

    // Flush outbound packets over the active nvf-coop Link.
    let mut outbound = bridge.drain_outbound();
    if is_host {
        if let Some(rides) = &rides {
            let limits = rides.ride_power_snapshot();
            if reset_power || limits != coop.codemod.ride_power || (refresh_power && !limits.is_empty()) {
                coop.codemod.ride_power.clone_from(&limits);
                outbound.push(nvf_play::codemod_p3a::OutboundPacket {
                    to: None, reliable: true, wire: CodemodWireMsg::RidePower(limits),
                });
            }
        }
    }
    if !outbound.is_empty() {
        let mut seq = coop.codemod.stream_seq;
        if let Some(link) = coop.link.as_ref() {
            for pkt in outbound {
                if pkt.reliable {
                    seq = seq.wrapping_add(1);
                    if let Some(chunks) = encode_reliable_chunks(seq, &pkt.wire) {
                        // Without one chunk the rest is nothing.
                        let sent = chunks.into_iter().all(|chunk| link.send_reliable(pkt.to, chunk));
                        if let (false, CodemodWireMsg::Inventory(data)) = (sent, &pkt.wire) {
                            bridge.inventory_not_sent(data);
                        }
                    }
                } else if let Some(raw) = pkt.wire.encode_unreliable() {
                    let _ = link.send_codemod_unreliable(pkt.to, raw);
                }
            }
        }
        coop.codemod.stream_seq = seq;
    }
}

fn dispatch_events(
    events: &[EventV03],
    script: Option<&mut nvf_play::script::ScriptState>,
    sim: Option<&mut nvf_play::sim::SimState>,
    reach: &mut nvf_play::script::ScriptReach<'_>,
) {
    if events.is_empty() {
        return;
    }
    let (Some(script), Some(sim)) = (script, sim) else {
        return;
    };
    let Some(rt) = script.rt.as_mut() else {
        return;
    };
    nvf_play::codemods::dispatch_events_v03(rt, sim, reach, events);
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    #[test]
    fn mixed_pair_split_host_without_mods_gets_a_corner_message() {
        use nvf_play::corner_messages::CornerMessages;
        use nvf_coop::codemod_net::ModManifestWire;

        let mut coop = Coop::new("Host".into());
        coop.host_local(None).unwrap();
        coop.peers.entry(1).or_default();
        let list = CodemodWireMsg::ManifestHandshake { mods: vec![ModManifestWire {
            mod_id: "ride".into(), version: "1".into(), api: "0.4".into(), sha256: [7; 32],
        }] };
        for seq in [1, 2] {
            for chunk in encode_reliable_chunks(seq, &list).unwrap() {
                coop.codemod.reliable(1, chunk);
            }
        }
        let mut app = App::new();
        app.insert_resource(coop)
            .init_resource::<Time>()
            .init_resource::<Time<Real>>()
            .init_resource::<CornerMessages>()
            .add_systems(Update, pump);
        {
            let mut corner = app.world_mut().resource_mut::<CornerMessages>();
            for i in 0..corner.remaining_capacity() {
                assert!(corner.push(nvf_play::script_events::Note::from(format!("Busy {i}"))));
            }
        }
        app.update();
        app.world_mut().resource_mut::<CornerMessages>().clear();
        app.update();
        let coop = app.world().resource::<Coop>();
        assert!(coop.is_host() && coop.codemod.handshake_sent);
        assert!(!app.world().contains_resource::<Phase3aBridge>());
        let mut corner = app.world_mut().resource_mut::<CornerMessages>();
        assert_eq!(corner.waiting(), 1);
        corner.step(0.0);
        let text = &corner.showing().unwrap().text;
        assert!(text.contains("You aren't running ride") && text.contains("Player 2"));

        // The slot never looked empty to pump. The next occupant has the
        // same mismatch and must get a fresh comparison.
        corner.clear();
        {
            let mut coop = app.world_mut().resource_mut::<Coop>();
            coop.codemod.peer_left(1);
            for chunk in encode_reliable_chunks(1, &list).unwrap() {
                coop.codemod.reliable(1, chunk);
            }
        }
        app.update();
        assert_eq!(app.world().resource::<CornerMessages>().waiting(), 1);
    }

    #[test]
    fn a_reset_splits_chunks_and_forgets_only_that_senders_old_datagrams() {
        let mut sync = CodemodSync::default();
        sync.reliable(0, vec![1]);
        sync.inbound_unrel.extend([(0, vec![100]), (2, vec![3])]);
        sync.reset_stream(0);
        sync.reliable(0, vec![2]);
        sync.inbound_unrel.push((0, vec![4]));
        assert_eq!(sync.inbound_rel, [(0, Some(vec![1])), (0, None), (0, Some(vec![2]))]);
        assert_eq!(sync.inbound_unrel, [(2, vec![3]), (0, vec![4])]);
    }
}
