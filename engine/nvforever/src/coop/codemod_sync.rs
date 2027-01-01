//! Code Mods 0.3 Pillar 1 (`coop-net`) live engine synchronization over `nvf-coop`.
//!
//! Bridges `nvf_coop::net::Link` with `nvf_codemods::codemod_p3a::Phase3aBridge`
//! and dispatches `EventV03` to loaded API 0.3 mods. Zero network traffic is
//! emitted when no `net.sync` mods are active.

use super::*;
use nvf_codemods::codemod_p3a::Phase3aBridge;
use nvf_codemods::codemods::host_api::phase3a::{EventV03, FriendlyFirePolicy, PeerInfo, PeerPose};
use nvf_coop::codemod_net::{encode_reliable_chunks, ChunkReassembler, CodemodWireMsg};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct CodemodSync {
    pub inbound_rel: Vec<(u8, Vec<u8>)>,
    pub inbound_unrel: Vec<(u8, Vec<u8>)>,
    pub rel_resets: Vec<u8>,
    pub(super) guest_friendly_fire: Option<bool>,
    reassembler: ChunkReassembler,
    stream_seq: u16,
    was_connected: bool,
    handshake_sent: bool,
    known_peers: BTreeSet<u32>,
}

fn peer_pose(id: u8, peer: &Peer, local_peer_id: u32, here: Place, now: f32) -> Option<PeerPose> {
    if u32::from(id) == local_peer_id || peer.lost || peer.newest()?.loading() {
        return None;
    }
    let (place, feet, yaw_rad) = peer.drawn_at(peer.drawn_time(now))?;
    (place == here).then_some(PeerPose {
        peer_id: u32::from(id),
        is_host: id == 0,
        feet,
        yaw_rad,
        // Only the host creates stand-ins. A puppet's drawing ID is not an actor.
        actor_ref: if local_peer_id == 0 {
            peer.actor.map(|r| r.0)
        } else {
            None
        },
    })
}

impl CodemodSync {
    // Observe the ordered stream here. World replication can be held for SoloBase
    // and may still have effects from the previous host run in its inbox.
    // The rule is kept whether or not a mod reads it: the host sends it once per stream,
    // and a mod turned on later needs it.
    pub(super) fn observe_guest_rule(&mut self, event: &Event) {
        use nvf_coop::repl::{unpack_effects, Effect};
        match event {
            Event::HostLost
            | Event::HostRestarting
            | Event::HostBack
            | Event::HostGone
            | Event::Welcomed(_)
            | Event::RelReset { .. } => {
                self.guest_friendly_fire = None;
            }
            Event::Reliable { id: 0, item } => {
                if let Some(effects) = unpack_effects(item) {
                    for effect in effects {
                        if let Effect::Rules { friendly_fire } = effect {
                            self.guest_friendly_fire = Some(friendly_fire);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

// The bridge is shared with newly created and restored runtimes, including on_init.
pub(super) fn publish_friendly_fire(
    coop: Res<Coop>,
    bridge: Option<Res<Phase3aBridge>>,
    lobby: Option<Res<nvf_play::lobby_settings::LobbySettings>>,
) {
    let Some(bridge) = bridge else { return };
    let policy = if coop.is_guest() {
        coop.codemod.guest_friendly_fire.map_or(FriendlyFirePolicy::WaitingForHost, FriendlyFirePolicy::Known)
    } else if coop.is_host() {
        FriendlyFirePolicy::Known(lobby.as_deref().map_or(coop.friendly_fire, |s| s.own_on("friendly-fire")))
    } else {
        FriendlyFirePolicy::Known(true)
    };
    bridge.set_friendly_fire_policy(policy);
}

pub(super) fn pump(
    time: Res<Time>,
    location: Option<Res<Location>>,
    mut coop: ResMut<Coop>,
    bridge: Option<Res<Phase3aBridge>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
) {
    let Some(bridge) = bridge else {
        coop.codemod.inbound_rel.clear();
        coop.codemod.inbound_unrel.clear();
        coop.codemod.rel_resets.clear();
        return;
    };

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
            coop.codemod.reassembler.clear();
            bridge.on_disconnected();
        }
        // Still drain any solo local pending events cleanly.
        let pending = bridge.drain_pending_events();
        dispatch_events(&pending, script.as_deref_mut(), sim.as_deref_mut());
        return;
    }

    let local_peer_id = if is_host {
        0u32
    } else {
        u32::from(guest_peer_id.expect("checked guest_peer_id"))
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

    bridge.update_lobby_meta(true, is_host, local_peer_id, peers.clone());

    // Same game-space pose and delay as the visible puppet. The local lobby
    // carries the ID/name mapping. Never share bodies from a different place.
    if let Some(loc) = location
        .as_deref()
        .filter(|_| !coop.host_lost && bridge.has_peer_pose_readers())
    {
        let here = place_of(loc);
        let now = time.elapsed_secs();
        let poses = coop
            .peers
            .iter()
            .filter_map(|(&id, peer)| peer_pose(id, peer, local_peer_id, here, now));
        bridge.update_peer_poses(poses);
    }

    let mut events_to_dispatch: Vec<EventV03> = Vec::new();

    if !coop.codemod.was_connected {
        coop.codemod.was_connected = true;
        coop.codemod.handshake_sent = false;
    }
    if !coop.codemod.handshake_sent
        && bridge.has_net_sync_mods()
        && (is_host || coop.link.as_ref().and_then(nvf_coop::net::Link::id).is_some())
    {
        bridge.send_handshake(None);
        coop.codemod.handshake_sent = true;
    }

    // Track peer joins and departures.
    let current_peer_ids: BTreeSet<u32> = peers
        .iter()
        .map(|p| p.peer_id)
        .filter(|&id| id != local_peer_id)
        .collect();
    for peer in &peers {
        if peer.peer_id != local_peer_id && coop.codemod.known_peers.insert(peer.peer_id) {
            events_to_dispatch.push(bridge.on_peer_joined(peer.clone()));
        }
    }
    let departed: Vec<u32> = coop
        .codemod
        .known_peers
        .difference(&current_peer_ids)
        .copied()
        .collect();
    for pid in departed {
        coop.codemod.known_peers.remove(&pid);
        if let Ok(pid_u8) = u8::try_from(pid) {
            coop.codemod.reassembler.reset_peer(pid_u8);
        }
        events_to_dispatch.push(bridge.on_peer_left(pid));
    }

    for peer_id in rel_resets {
        coop.codemod.reassembler.reset_peer(peer_id);
        bridge.on_rel_reset(peer_id);
    }

    let now = std::time::Instant::now();
    coop.codemod
        .reassembler
        .prune_stale(now, std::time::Duration::from_secs(15));

    for (sender, item) in inbound_rel {
        if let Some(wire) = coop.codemod.reassembler.push_item_at(sender, &item, now) {
            events_to_dispatch.extend(bridge.ingest_wire(sender, true, wire));
        }
    }
    for (sender, payload) in inbound_unrel {
        if let Some(wire) = CodemodWireMsg::decode_unreliable(&payload) {
            events_to_dispatch.extend(bridge.ingest_wire(sender, false, wire));
        }
    }

    bridge.tick(time.delta_secs());
    events_to_dispatch.extend(bridge.drain_pending_events());

    dispatch_events(
        &events_to_dispatch,
        script.as_deref_mut(),
        sim.as_deref_mut(),
    );

    // Flush outbound packets over the active nvf-coop Link.
    let outbound = bridge.drain_outbound();
    if !outbound.is_empty() {
        let mut seq = coop.codemod.stream_seq;
        if let Some(link) = coop.link.as_ref() {
            for pkt in outbound {
                if pkt.reliable {
                    seq = seq.wrapping_add(1);
                    if let Some(chunks) = encode_reliable_chunks(seq, &pkt.wire) {
                        for chunk in chunks {
                            let _ = link.send_reliable(pkt.to, chunk);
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
    for event in events {
        nvf_codemods::codemods::dispatch_event_v03(rt, sim, event.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_host_sees_a_guest_actor_in_peer_poses() {
        let here = Place::Interior(42);
        let mut peer = Peer::default();
        let state = PlayerState::at(here, [1.0, 2.0, 3.0], 0.5);
        peer.samples.push_back((0.0, state));
        let pose = |id, peer: &Peer, local| peer_pose(id, peer, local, here, 1.0);

        assert!(pose(0, &peer, 0).is_none());
        assert!(pose(1, &peer, 1).is_none());
        let host = pose(0, &peer, 1).unwrap();
        assert!(host.is_host);
        assert_eq!(host.actor_ref, None);
        assert_eq!(pose(1, &peer, 0).unwrap().actor_ref, None);

        let actor = FormId(0xFF00_0001);
        peer.actor = Some(actor);
        let guest = pose(1, &peer, 0).unwrap();
        assert!(!guest.is_host);
        assert_eq!(guest.actor_ref, Some(actor.0));
        assert_eq!(guest.feet, state.feet);
        assert_eq!(pose(1, &peer, 2).unwrap().actor_ref, None);
        assert!(peer_pose(1, &peer, 0, Place::Interior(43), 1.0).is_none());
        peer.lost = true;
        assert!(pose(1, &peer, 0).is_none());
    }

    #[test]
    fn peer_pose_follows_the_draw_clock_and_skips_loading() {
        let here = Place::Exterior(7);
        let mut peer = Peer::default();
        let mut state = PlayerState::at(here, [0.0; 3], 0.0);
        peer.heard(0.0, 1.0, 1, state);
        state.feet[0] = 10.0;
        peer.heard(0.2, 1.0, 2, state);
        peer.clock.ease(0.5);
        let now = 0.23;
        let (_, feet, yaw, _) = peer.pose(peer.drawn_time(now)).unwrap();
        let pose = peer_pose(1, &peer, 0, here, now).unwrap();
        assert_eq!((pose.feet, pose.yaw_rad), (feet, yaw));
        state.more |= net::more_flag::LOADING;
        peer.heard(0.3, 1.0, 3, state);
        assert!(peer_pose(1, &peer, 0, here, 0.3).is_none());
    }
}
