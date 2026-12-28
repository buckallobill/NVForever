//! Live engine bridge for Code Mods 0.3 Pillar 1 (Phase 3A):
//! Co-op & Multiplayer Mod Sync (`coop-net` / `net.sync`) over `nvf-coop`.

mod inventory;
use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase3a::{
    EventV03, LobbyStatus, LocalModManifest, ModRateBucket, ModSyncEntry, ModSyncStatus, PeerInfo,
    Phase3aAction, Phase3aCommand, Phase3aHost, ReplicatedEntityKind, ReplicatedEntityState,
    MAX_REPLICATED_ENTITIES_PER_MOD, MAX_REPLICATED_ENTRIES_PER_MOD, MAX_UNRELIABLE_PAYLOAD_BYTES,
};
use fnv_codemod::ScopeEvent;
use nvf_coop::codemod_net::{CodemodWireMsg, ModManifestWire, CODEMOD_REL_MAX_MSG};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

/// Maximum outbound packets buffered before dropping oldest (prevents unbounded growth).
const MAX_OUTBOUND_QUEUE: usize = 1024;
/// Interpolation response speed on clients (exponential smoothing factor per second).
const INTERP_SPEED: f32 = 12.0;
/// Maximum dead-reckoning extrapolation horizon on clients (seconds).
const MAX_EXTRAP_SECS: f32 = 0.25;

/// An outbound wire packet ready for `nvf_coop::net::Link`.
#[derive(Clone, Debug, PartialEq)]
pub struct OutboundPacket {
    /// `None` = broadcast (host) or host (guest); `Some(id)` = targeted guest (host).
    pub to: Option<u8>,
    pub reliable: bool,
    pub wire: CodemodWireMsg,
}

/// An update farther than this from where a guest draws the entity is a move, not motion:
/// it is shown there at once. A car at 100 mph whose update is half a second late is 22 m on.
const SNAP_DISTANCE: f32 = 30.0 * crate::vehicle_hits::UNITS_PER_METRE;

#[derive(Clone, Debug)]
struct InterpolatedEntity {
    owner_mod: String,
    entity_key: String,
    kind: ReplicatedEntityKind,
    /// Authoritative target pose (or local authoritative pose on host).
    target_pos: [f32; 3],
    target_rot: [f32; 4],
    vel: [f32; 3],
    /// Smoothed client display pose (equals target on host).
    current_pos: [f32; 3],
    current_rot: [f32; 4],
    meta: Vec<u8>,
    seq: u32,
    since_update: f32,
}

impl InterpolatedEntity {
    fn to_state(&self, is_client: bool) -> ReplicatedEntityState {
        let (pos, rot) = if is_client {
            (self.current_pos, self.current_rot)
        } else {
            (self.target_pos, self.target_rot)
        };
        ReplicatedEntityState {
            entity_key: self.entity_key.clone(),
            owner_mod: self.owner_mod.clone(),
            kind: self.kind,
            pos,
            rot,
            vel: self.vel,
            meta: self.meta.clone(),
            seq: self.seq,
        }
    }
}

/// What one update says of an entity.
#[derive(Clone)]
struct EntityPose {
    pos: [f32; 3],
    rot: [f32; 4],
    vel: [f32; 3],
    meta: Vec<u8>,
    seq: u32,
}

impl EntityPose {
    /// Whether it was sent after `seq`, the counter's wrap included.
    fn after(&self, seq: u32) -> bool {
        Self::newer(self.seq, seq)
    }

    fn newer(seq: u32, previous: u32) -> bool {
        (1..1 << 31).contains(&seq.wrapping_sub(previous))
    }
}

/// Seconds an update waits for its entity's registration.
const EARLY_KEPT: f32 = 5.0;
/// How long a host has to say again what it has, on a new stream (seconds) [design].
const SAID_AGAIN: f32 = 5.0;

/// Client: what the host has not said again since its stream broke, each with how long it still
/// may (seconds): another break does not give it longer. It says everything it has on the new
/// stream; what it took away meanwhile it cannot say.
#[derive(Default)]
struct Unsaid {
    state: BTreeMap<(String, String, String), f32>,
    entities: BTreeMap<(String, String), f32>,
}

#[derive(Default)]
struct Phase3aInner {
    transactions: inventory::Transactions,
    connected: bool,
    is_host: bool,
    local_peer_id: u32,
    peers: Vec<PeerInfo>,
    local_manifests: Vec<LocalModManifest>,
    /// Peer manifests received during handshake, keyed by peer_id.
    peer_manifests: BTreeMap<u32, Vec<ModManifestWire>>,
    /// How the mods compare, from the two above alone: emptied whenever either changes.
    mod_sync: std::sync::OnceLock<Vec<ModSyncEntry>>,
    sync_changed: bool,
    sync_warnings: BTreeSet<(u32, String)>,
    /// Replicated KV tables: `(mod_id, table_key, entry_key) -> value`.
    replicated_state: BTreeMap<(String, String, String), Vec<u8>>,
    /// Replicated entities: `(mod_id, entity_key) -> InterpolatedEntity`.
    entities: BTreeMap<(String, String), InterpolatedEntity>,
    /// Client: the newest update of an entity whose registration has not come yet (it is sent
    /// unreliably and can overtake it), with its age in seconds.
    early: BTreeMap<(String, String), (EntityPose, f32)>,
    unsaid: Unsaid,
    /// Handle token -> `(mod_id, entity_key)` for host-owned entities.
    entity_tokens: BTreeMap<HandleToken, (String, String)>,
    /// Handle token -> owning `OwnerScope` for finished-handle reclamation.
    entity_owners: BTreeMap<HandleToken, OwnerScope>,
    /// Handles retired/evicted externally awaiting `ScopeState::drain_finished_handles`.
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    /// Inbound per-`(peer_id, mod_id)` rate/bandwidth limiter.
    inbound_limiter: BTreeMap<(u32, String), ModRateBucket>,
    /// Outbound wire packets awaiting transmission by `coop::codemod_sync`.
    outbound: VecDeque<OutboundPacket>,
    /// Pending local events (e.g. from local host mutations or loopback).
    pending_events: VecDeque<EventV03>,
    /// Monotonic sequence counter for host entity updates.
    next_entity_seq: u32,
}

fn sanitize_quat(q: [f32; 4]) -> [f32; 4] {
    if !q.iter().all(|v| v.is_finite()) {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let len_sq = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if !len_sq.is_finite() || len_sq < 1e-12 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let inv = 1.0 / len_sq.sqrt();
    [q[0] * inv, q[1] * inv, q[2] * inv, q[3] * inv]
}

fn slerp_quat(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let a = sanitize_quat(a);
    let mut b = sanitize_quat(b);
    let t = t.clamp(0.0, 1.0);
    let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if dot < 0.0 {
        dot = -dot;
        b = [-b[0], -b[1], -b[2], -b[3]];
    }
    if dot > 0.9995 {
        let out = [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ];
        return sanitize_quat(out);
    }
    let theta_0 = dot.clamp(-1.0, 1.0).acos();
    let theta = theta_0 * t;
    let sin_theta = theta.sin();
    let sin_theta_0 = theta_0.sin();
    if sin_theta_0.abs() < 1e-6 {
        return b;
    }
    let s0 = theta.cos() - dot * sin_theta / sin_theta_0;
    let s1 = sin_theta / sin_theta_0;
    sanitize_quat([
        s0 * a[0] + s1 * b[0],
        s0 * a[1] + s1 * b[1],
        s0 * a[2] + s1 * b[2],
        s0 * a[3] + s1 * b[3],
    ])
}

fn lerp_vec3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn hex_sha256(bytes: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

impl Phase3aInner {
    /// False when it could not be taken: the queue holds nothing but exchanges.
    fn push_outbound(&mut self, pkt: OutboundPacket) -> bool {
        if self.outbound.len() >= MAX_OUTBOUND_QUEUE {
            // Snapshots can be refreshed. An exchange has no other copy.
            let Some(index) = self.outbound.iter().position(|p| !inventory::exchange_packet(&p.wire)) else {
                warn!("outbound queue contains only exchanges, refusing packet");
                return false;
            };
            self.outbound.remove(index);
        }
        self.outbound.push_back(pkt);
        true
    }

    /// Take away what the host had time to say again and did not.
    fn drop_unsaid(&mut self, dt: f32) {
        let Self { unsaid, replicated_state, entities, early, pending_events, .. } = self;
        unsaid.state.retain(|key, left| {
            *left -= dt;
            if *left > 0.0 {
                return true;
            }
            replicated_state.remove(key);
            let (target_mod_id, table_key, entry_key) = key.clone();
            pending_events.push_back(EventV03::ReplicatedStateChanged { target_mod_id, table_key, entry_key, value: None });
            false
        });
        unsaid.entities.retain(|key, left| {
            *left -= dt;
            if *left > 0.0 {
                return true;
            }
            early.remove(key);
            if entities.remove(key).is_some() {
                let (target_mod_id, entity_key) = key.clone();
                pending_events.push_back(EventV03::ReplicatedEntityUpdated { target_mod_id, entity_key, removed: true, state: None });
            }
            false
        });
    }

    fn is_client(&self) -> bool {
        self.connected && !self.is_host
    }

    /// Whether an entity of `mod_id` can be made. A full mod gives up one the host has not said
    /// again yet, which may be sold.
    fn room_for_entity(&mut self, mod_id: &str, events: &mut Vec<EventV03>) -> bool {
        if self.count_mod_entities(mod_id) < MAX_REPLICATED_ENTITIES_PER_MOD {
            return true;
        }
        let Some(old) = self.unsaid.entities.keys().find(|k| k.0 == mod_id).cloned() else { return false };
        self.unsaid.entities.remove(&old);
        self.early.remove(&old);
        if self.entities.remove(&old).is_some() {
            events.push(EventV03::ReplicatedEntityUpdated {
                target_mod_id: old.0, entity_key: old.1, removed: true, state: None,
            });
        }
        true
    }

    /// Whether the table entry `key` can be set, as [`Self::room_for_entity`].
    fn room_for_replay(&mut self, key: &(String, String, String), events: &mut Vec<EventV03>) -> bool {
        if self.replicated_state.contains_key(key) || self.count_mod_state(&key.0) < MAX_REPLICATED_ENTRIES_PER_MOD {
            return true;
        }
        let Some(old) = self.unsaid.state.keys().find(|k| k.0 == key.0).cloned() else { return false };
        self.unsaid.state.remove(&old);
        self.replicated_state.remove(&old);
        events.push(EventV03::ReplicatedStateChanged {
            target_mod_id: old.0, table_key: old.1, entry_key: old.2, value: None,
        });
        true
    }

    fn count_mod_state(&self, mod_id: &str) -> usize {
        self.replicated_state
            .keys()
            .filter(|(m, _, _)| m == mod_id)
            .count()
    }

    fn count_mod_entities(&self, mod_id: &str) -> usize {
        self.entities.keys().filter(|(m, _)| m == mod_id).count()
    }

    fn invalidate_mod_sync(&mut self) {
        self.mod_sync = Default::default();
        self.sync_changed = true;
    }

    fn compute_mod_sync(&self) -> Vec<ModSyncEntry> {
        let mut out = Vec::new();
        let local_by_id: BTreeMap<&str, &LocalModManifest> = self
            .local_manifests
            .iter()
            .map(|m| (m.mod_id.as_str(), m))
            .collect();

        for (&peer_id, remote_mods) in &self.peer_manifests {
            let remote_by_id: BTreeMap<&str, &ModManifestWire> = remote_mods
                .iter()
                .map(|m| (m.mod_id.as_str(), m))
                .collect();

            for (mod_id, local) in &local_by_id {
                match remote_by_id.get(mod_id) {
                    Some(remote) => {
                        let status = if remote.version == local.version
                            && remote.sha256 == local.sha256
                        {
                            ModSyncStatus::Matching
                        } else {
                            ModSyncStatus::VersionMismatch
                        };
                        out.push(ModSyncEntry {
                            peer_id,
                            mod_id: (*mod_id).to_owned(),
                            version: remote.version.clone(),
                            sha256: hex_sha256(&remote.sha256),
                            status,
                        });
                    }
                    None => {
                        out.push(ModSyncEntry {
                            peer_id,
                            mod_id: (*mod_id).to_owned(),
                            version: String::new(),
                            sha256: String::new(),
                            status: ModSyncStatus::Missing,
                        });
                    }
                }
            }
            for (mod_id, remote) in &remote_by_id {
                if !local_by_id.contains_key(mod_id) {
                    out.push(ModSyncEntry {
                        peer_id,
                        mod_id: (*mod_id).to_owned(),
                        version: remote.version.clone(),
                        sha256: hex_sha256(&remote.sha256),
                        status: ModSyncStatus::Missing,
                    });
                }
            }
        }
        out
    }

    fn handshake_wire(&self) -> CodemodWireMsg {
        CodemodWireMsg::ManifestHandshake {
            mods: self
                .local_manifests
                .iter()
                .map(|m| ModManifestWire {
                    mod_id: m.mod_id.clone(),
                    version: m.version.clone(),
                    api: m.api.clone(),
                    sha256: m.sha256,
                })
                .collect(),
        }
    }

    fn peer_matches_local_mod(&self, peer_id: u32, mod_id: &str) -> bool {
        let Some(local) = self.local_manifests.iter().find(|m| m.mod_id == mod_id) else {
            return false;
        };
        let Some(remote_mods) = self.peer_manifests.get(&peer_id) else {
            return false;
        };
        remote_mods
            .iter()
            .any(|r| r.mod_id == local.mod_id && r.version == local.version && r.sha256 == local.sha256)
    }

    fn is_known_local_mod(&self, mod_id: &str) -> bool {
        self.local_manifests.iter().any(|m| m.mod_id == mod_id)
    }

    fn check_inbound_rate(&mut self, peer_key: u32, mod_id: &str, bytes: usize) -> bool {
        // Never allocate a fresh rate-limit bucket for an arbitrary peer-supplied `mod_id`
        // that is not loaded locally; bucket unknown IDs under a single sentinel per peer
        // so a malicious peer cannot grow `inbound_limiter` without bound.
        let bucket_key = match mod_id {
            "__handshake__" | "__invalid__" | "__unknown__"
            | "__inventory__" | "__inventory_receipt__" => mod_id,
            other if self.is_known_local_mod(other) => other,
            _ => "__unknown__",
        };
        let now = Instant::now();
        let bucket = self
            .inbound_limiter
            .entry((peer_key, bucket_key.to_owned()))
            .or_insert_with(|| ModRateBucket::new(now));
        bucket.try_consume(now, bytes)
    }

    fn enqueue_full_snapshot_for(&mut self, peer_id: u8) {
        if !self.is_host {
            return;
        }
        // A join, a new stream and a changed list can come in one frame. Only the last of them
        // needs an answer: twice everything does not fit into the stream.
        self.outbound.retain(|packet| packet.to != Some(peer_id) || !matches!(packet.wire,
            CodemodWireMsg::StateSnapshot { .. } | CodemodWireMsg::StateSet { .. } | CodemodWireMsg::EntityUpdate { .. }));
        // Group replicated KV state by mod_id.
        let mut by_mod: BTreeMap<String, Vec<(String, String, Vec<u8>)>> = BTreeMap::new();
        for ((m, t, k), v) in &self.replicated_state {
            by_mod
                .entry(m.clone())
                .or_default()
                .push((t.clone(), k.clone(), v.clone()));
        }
        // Pack as many entries as fit strictly within CODEMOD_REL_MAX_MSG into the
        // initial clearing StateSnapshot, and stream any overflow entries as reliable
        // StateSet packets so >32 KiB tables (up to 256 x 4 KiB) never drop silently.
        const SNAPSHOT_BUDGET: usize = CODEMOD_REL_MAX_MSG - 512;
        for (mod_id, entries) in by_mod {
            let mut initial = Vec::new();
            let mut overflow = Vec::new();
            let mut est_bytes = 16usize.saturating_add(mod_id.len());
            for (t, k, v) in entries {
                let entry_bytes = 6usize
                    .saturating_add(t.len())
                    .saturating_add(k.len())
                    .saturating_add(v.len());
                if overflow.is_empty() && est_bytes.saturating_add(entry_bytes) <= SNAPSHOT_BUDGET {
                    est_bytes = est_bytes.saturating_add(entry_bytes);
                    initial.push((t, k, v));
                } else {
                    overflow.push((t, k, v));
                }
            }
            self.push_outbound(OutboundPacket {
                to: Some(peer_id),
                reliable: true,
                wire: CodemodWireMsg::StateSnapshot {
                    mod_id: mod_id.clone(),
                    entries: initial,
                },
            });
            for (table_key, entry_key, value) in overflow {
                self.push_outbound(OutboundPacket {
                    to: Some(peer_id),
                    reliable: true,
                    wire: CodemodWireMsg::StateSet {
                        mod_id: mod_id.clone(),
                        table_key,
                        entry_key,
                        value,
                    },
                });
            }
        }
        // Send every replicated entity as a reliable EntityUpdate.
        let entity_wires: Vec<CodemodWireMsg> = self
            .entities
            .values()
            .map(|e| CodemodWireMsg::EntityUpdate {
                mod_id: e.owner_mod.clone(),
                entity_key: e.entity_key.clone(),
                kind: e.kind.to_wire(),
                pos: e.target_pos,
                rot: e.target_rot,
                vel: e.vel,
                meta: e.meta.clone(),
                seq: e.seq,
            })
            .collect();
        for wire in entity_wires {
            self.push_outbound(OutboundPacket {
                to: Some(peer_id),
                reliable: true,
                wire,
            });
        }
    }

    /// `mod_id` is gone here or at the host: nothing of it is waited for.
    fn forget_unconfirmed(&mut self, mod_id: &str) {
        self.unsaid.state.retain(|(id, _, _), _| id != mod_id);
        self.unsaid.entities.retain(|(id, _), _| id != mod_id);
    }

    fn retire_mod(&mut self, mod_id: &str) {
        self.forget_unconfirmed(mod_id);
        let state_keys: Vec<_> = self
            .replicated_state
            .keys()
            .filter(|(m, _, _)| m == mod_id)
            .cloned()
            .collect();
        for key in state_keys {
            self.replicated_state.remove(&key);
        }
        self.early.retain(|(m, _), _| m != mod_id);
        let ent_keys: Vec<_> = self
            .entities
            .keys()
            .filter(|(m, _)| m == mod_id)
            .cloned()
            .collect();
        for key in ent_keys {
            self.entities.remove(&key);
        }
        let retired_tokens: Vec<HandleToken> = self
            .entity_tokens
            .iter()
            .filter(|(_, (m, _))| m == mod_id)
            .map(|(&tok, _)| tok)
            .collect();
        for tok in retired_tokens {
            self.entity_tokens.remove(&tok);
            self.entity_owners.remove(&tok);
        }
        if self.connected && self.is_host {
            self.push_outbound(OutboundPacket {
                to: None,
                reliable: true,
                wire: CodemodWireMsg::ModRetired {
                    mod_id: mod_id.to_owned(),
                },
            });
        }
    }
}

/// Shared Bevy resource & `fnv_codemod::phase3a::Phase3aHost` bridge.
#[derive(Clone, Default, Resource)]
pub struct Phase3aBridge {
    inner: Arc<Mutex<Phase3aInner>>,
}

impl Phase3aBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Phase3aInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Compare per-object replicated values in unattended diagnostics without logging payloads.
    pub fn object_state_fingerprints(&self, owner: &str, id: &str) -> Vec<(String, u32)> {
        self.lock().replicated_state.iter()
            .filter(|((m, _, key), _)| m == owner && key == id)
            .map(|((_, table, _), raw)| {
                let hash = raw.iter().fold(2166136261_u32, |h, b| (h ^ u32::from(*b)).wrapping_mul(16777619));
                (table.clone(), hash)
            }).collect()
    }

    /// Only compare accepted lists, after the whole receive batch. Live enable can
    /// send an empty list and the real one together. Silence is not an empty list.
    pub fn take_mod_sync_warnings(&self, room: usize) -> Vec<String> {
        use fnv_util::words::{tr, trf};

        let mut inner = self.lock();
        if room == 0 || !std::mem::take(&mut inner.sync_changed) {
            return Vec::new();
        }
        // Keep deduplication across a reliable stream reset until a new list arrives.
        // Leaving a lobby or a player slot clears that history explicitly.
        let mut current = BTreeSet::new();
        current.extend(inner.sync_warnings.iter()
            .filter(|(peer, _)| !inner.peer_manifests.contains_key(peer)).cloned());
        let entries = inner.mod_sync.get_or_init(|| inner.compute_mod_sync());
        for row in entries {
            let id = &row.mod_id;
            if row.status == ModSyncStatus::Matching || fnv_codemod::validate_id(id).is_err() {
                continue;
            }
            let peer = if row.peer_id == 0 {
                tr("The host").to_owned()
            } else {
                trf("Player {n}", &[("n", &(row.peer_id + 1))])
            };
            // Never display a peer-supplied name or free-form version string.
            let local = inner.local_manifests.iter().find(|m| m.mod_id == *id);
            let args: &[(&str, &dyn std::fmt::Display)] = &[("peer", &peer), ("id", id)];
            let message = match local {
                None => trf("You aren't running {id}. {peer} can't sync it.", args),
                Some(_) if row.status == ModSyncStatus::Missing =>
                    trf("{peer} isn't running {id}. It won't sync.", args),
                Some(m) if m.version == row.version =>
                    trf("{peer} has different files for {id}. It won't sync.", args),
                Some(_) => trf("{peer} has a different version of {id}. It won't sync.", args),
            };
            current.insert((row.peer_id, message));
        }
        // A full corner queue must not mark unseen warnings as delivered. On
        // retry use the latest manifests, so an already fixed pair stays quiet.
        let mut notices = Vec::new();
        let mut deferred = false;
        current.retain(|entry| {
            if inner.sync_warnings.contains(entry) {
                return true;
            }
            if notices.len() == room {
                deferred = true;
                return false;
            }
            notices.push(entry.1.clone());
            true
        });
        inner.sync_changed = deferred;
        inner.sync_warnings = current;
        notices
    }

    pub fn has_net_sync_mods(&self) -> bool {
        !self.lock().local_manifests.is_empty()
    }

    pub(crate) fn set_inventory_permissions(&self, permissions: BTreeMap<String, (bool, bool)>) {
        self.lock().transactions.permissions = permissions;
    }

    pub fn set_local_manifests(&self, manifests: Vec<LocalModManifest>) {
        let mut inner = self.lock();
        if inner.local_manifests == manifests {
            return;
        }
        let had_none = inner.local_manifests.is_empty();
        // Keep retirements ahead of the list, and new registrations behind it.
        let first_new = inner.outbound.iter().position(|packet| {
            let id = match &packet.wire {
                CodemodWireMsg::EntityUpdate { mod_id, .. }
                | CodemodWireMsg::StateSet { mod_id, .. }
                | CodemodWireMsg::StateSnapshot { mod_id, .. }
                | CodemodWireMsg::ChannelMsg { mod_id, .. } => mod_id,
                _ => return false,
            };
            manifests.iter().any(|m| &m.mod_id == id && !inner.local_manifests.contains(m))
        });
        inner.local_manifests = manifests;
        inner.invalidate_mod_sync();
        if !inner.connected {
            return;
        }
        let pending = first_new.map(|i| inner.outbound.split_off(i)).unwrap_or_default();
        // The others hear of it at once, of the last one gone too. A first list goes after an
        // empty one: the host tells a player whose list changed everything again.
        let list = inner.handshake_wire();
        let first = had_none.then(|| CodemodWireMsg::ManifestHandshake { mods: Vec::new() });
        for wire in first.into_iter().chain([list]) {
            inner.push_outbound(OutboundPacket { to: None, reliable: true, wire });
        }
        for packet in pending {
            inner.push_outbound(packet);
        }
    }

    pub fn local_manifests(&self) -> Vec<LocalModManifest> {
        self.lock().local_manifests.clone()
    }

    /// Update lobby connectivity, host status, local peer ID, and peer list.
    pub fn update_lobby_meta(
        &self,
        connected: bool,
        is_host: bool,
        local_peer_id: u32,
        peers: Vec<PeerInfo>,
    ) {
        let mut inner = self.lock();
        inner.connected = connected;
        inner.is_host = is_host;
        inner.local_peer_id = local_peer_id;
        inner.peers = peers;
    }

    /// Queue a manifest handshake to `to` (`None` = broadcast / host).
    pub fn send_handshake(&self, to: Option<u8>) {
        let mut inner = self.lock();
        if !inner.connected {
            return;
        }
        let wire = inner.handshake_wire();
        inner.push_outbound(OutboundPacket {
            to,
            reliable: true,
            wire,
        });
    }

    /// Called when a peer joins the lobby: sends handshake + (if host) full
    /// replicated state/entity snapshot, and emits `EventV03::PeerJoined`.
    pub fn on_peer_joined(&self, peer: PeerInfo) -> EventV03 {
        let mut inner = self.lock();
        if let Ok(peer_u8) = u8::try_from(peer.peer_id) {
            // A host may already have sent its initial list before this guest arrived.
            let wire = inner.handshake_wire();
            inner.push_outbound(OutboundPacket { to: Some(peer_u8), reliable: true, wire });
            if inner.is_host {
                inner.enqueue_full_snapshot_for(peer_u8);
            }
        }
        EventV03::PeerJoined { peer }
    }

    /// Called when a peer's reliable stream resets: re-sends manifest handshake
    /// and (when host) re-enqueues the full replicated state & entity snapshot.
    pub fn on_rel_reset(&self, peer_id: u8) {
        let mut inner = self.lock();
        if !inner.connected {
            return;
        }
        // Wait for the other side's list on the new stream.
        inner.peer_manifests.remove(&u32::from(peer_id));
        inner.invalidate_mod_sync();
        inner.early.clear();
        // Nothing vanishes for a moment that the host still has: a rider would fall.
        if inner.is_client() && peer_id == 0 {
            let Phase3aInner { unsaid, replicated_state, entities, .. } = &mut *inner;
            for key in replicated_state.keys() {
                unsaid.state.entry(key.clone()).or_insert(SAID_AGAIN);
            }
            for key in entities.keys() {
                unsaid.entities.entry(key.clone()).or_insert(SAID_AGAIN);
            }
        }
        let wire = inner.handshake_wire();
        let to = inner.is_host.then_some(peer_id);
        inner.push_outbound(OutboundPacket { to, reliable: true, wire });
        if inner.is_host {
            inner.enqueue_full_snapshot_for(peer_id);
        }
    }

    /// Called when a peer leaves the lobby.
    pub fn on_peer_left(&self, peer_id: u32) -> EventV03 {
        let mut inner = self.lock();
        inner.transactions.leave(peer_id);
        inner.outbound.retain(|packet| {
            packet.to.map(u32::from) != Some(peer_id)
                || !matches!(&packet.wire, CodemodWireMsg::Inventory(_))
        });
        inner.peer_manifests.remove(&peer_id);
        inner.invalidate_mod_sync();
        inner.sync_warnings.retain(|(peer, _)| *peer != peer_id);
        inner.peers.retain(|p| p.peer_id != peer_id);
        inner.inbound_limiter.retain(|(p, _), _| *p != peer_id);
        EventV03::PeerLeft { peer_id }
    }

    /// Called when leaving a lobby or when the host is gone: resets peer state
    /// and (on clients) clears host-replicated tables/entities cleanly.
    pub fn on_disconnected(&self) {
        let mut inner = self.lock();
        let was_client = inner.connected && !inner.is_host;
        inner.transactions.disconnect();
        inner.connected = false;
        inner.is_host = false;
        inner.local_peer_id = 0;
        inner.peers.clear();
        inner.peer_manifests.clear();
        inner.invalidate_mod_sync();
        inner.sync_warnings.clear();
        inner.inbound_limiter.clear();
        inner.outbound.clear();
        inner.early.clear();
        inner.unsaid = Unsaid::default();
        if was_client {
            inner.replicated_state.clear();
            inner.entities.clear();
            for (tok, owner) in std::mem::take(&mut inner.entity_owners) {
                inner.finished_handles.push((owner, tok));
            }
            inner.entity_tokens.clear();
        }
    }

    /// Advance client-side smooth entity interpolation (`lerp` pos + `slerp` quat
    /// + bounded velocity extrapolation). No-op on host or solo.
    pub fn tick(&self, dt: f32) {
        self.tick_clocks(dt, dt);
    }

    /// [`Self::tick`], what the host may still say again aged by `elapsed` real seconds: the
    /// game's time stops or slows down.
    pub fn tick_clocks(&self, dt: f32, elapsed: f32) {
        let mut inner = self.lock();
        if !inner.is_client() {
            return;
        }
        if elapsed.is_finite() && elapsed > 0.0 {
            inner.drop_unsaid(elapsed);
        }
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.25);
        inner.early.retain(|_, (_, age)| {
            *age += dt;
            *age < EARLY_KEPT
        });
        let alpha = 1.0 - (-INTERP_SPEED * dt).exp();
        for ent in inner.entities.values_mut() {
            ent.since_update = (ent.since_update + dt).min(MAX_EXTRAP_SECS);
            let extrap = [
                ent.target_pos[0] + ent.vel[0] * ent.since_update,
                ent.target_pos[1] + ent.vel[1] * ent.since_update,
                ent.target_pos[2] + ent.vel[2] * ent.since_update,
            ];
            let safe_extrap = if extrap.iter().all(|v| v.is_finite()) {
                extrap
            } else {
                ent.target_pos
            };
            ent.current_pos = lerp_vec3(ent.current_pos, safe_extrap, alpha);
            ent.current_rot = slerp_quat(ent.current_rot, ent.target_rot, alpha);
        }
    }

    /// Drain outbound packets to transmit over `nvf_coop::net::Link`.
    pub fn drain_outbound(&self) -> Vec<OutboundPacket> {
        self.lock().outbound.drain(..).collect()
    }

    /// Drain locally queued `EventV03`s.
    pub fn drain_pending_events(&self) -> Vec<EventV03> {
        self.lock().pending_events.drain(..).collect()
    }

    /// Process one decoded wire message received from transport peer `sender_peer`
    /// (`0` = host when received by a guest; `1..=255` = guest ID when received by host).
    /// Returns any `EventV03`s to dispatch to local API 0.3 mods.
    pub fn ingest_wire(
        &self,
        sender_peer: u8,
        reliable: bool,
        wire: CodemodWireMsg,
    ) -> Vec<EventV03> {
        let mut inner = self.lock();
        let mut events = Vec::new();
        let authoritative_sender = u32::from(sender_peer);

        // Unreliable channel strictly allows only ChannelMsg (<= 1200B) and EntityUpdate.
        if !reliable {
            match &wire {
                CodemodWireMsg::ChannelMsg { payload, .. }
                    if payload.len() <= MAX_UNRELIABLE_PAYLOAD_BYTES => {}
                CodemodWireMsg::EntityUpdate { .. } => {}
                _ => return events,
            }
        }

        // Enforce inbound per-(peer, mod_id) rate & bandwidth budget:
        // - On host: ALL guest-to-host packets are rate-limited by `(authoritative_sender, mod_id)`.
        // - On client: `ChannelMsg` is rate-limited by `(wire_sender, mod_id)` so one relayed guest
        //   cannot starve another guest or the host; `ManifestHandshake` is limited on peer 0;
        //   authoritative host replication packets (`State*`, `Entity*`, `ModRetired`) from host
        //   peer 0 are exempt from the 64 KiB/s channel bucket (bounded by 256 state / 128 entity
        //   caps and host outbound rate limiting) so >64 KiB join/RelReset snapshots never drop.
        let rate_check: Option<(u32, &str, usize)> = if inner.is_host {
            let (rate_mod, rate_bytes): (&str, usize) = match &wire {
                CodemodWireMsg::ManifestHandshake { mods } => {
                    ("__handshake__", mods.len() * 64 + 16)
                }
                CodemodWireMsg::ChannelMsg {
                    mod_id,
                    channel,
                    payload,
                    ..
                } => (mod_id.as_str(), channel.len().saturating_add(payload.len())),
                CodemodWireMsg::StateSet {
                    mod_id,
                    table_key,
                    entry_key,
                    value,
                } => (
                    mod_id.as_str(),
                    table_key
                        .len()
                        .saturating_add(entry_key.len())
                        .saturating_add(value.len()),
                ),
                CodemodWireMsg::StateDelete {
                    mod_id,
                    table_key,
                    entry_key,
                } => (mod_id.as_str(), table_key.len().saturating_add(entry_key.len())),
                CodemodWireMsg::StateSnapshot { mod_id, entries } => {
                    let b: usize = entries
                        .iter()
                        .map(|(t, k, v)| t.len() + k.len() + v.len())
                        .sum();
                    (mod_id.as_str(), b.min(65_536))
                }
                CodemodWireMsg::EntityUpdate {
                    mod_id,
                    entity_key,
                    meta,
                    ..
                } => (
                    mod_id.as_str(),
                    40usize
                        .saturating_add(entity_key.len())
                        .saturating_add(meta.len()),
                ),
                CodemodWireMsg::EntityRemove { mod_id, entity_key } => {
                    (mod_id.as_str(), entity_key.len().saturating_add(16))
                }
                CodemodWireMsg::Inventory(_) | CodemodWireMsg::RidePower(_) => return events,
                CodemodWireMsg::ModRetired { mod_id } => (mod_id.as_str(), 16),
            };
            Some((authoritative_sender, rate_mod, rate_bytes))
        } else {
            match &wire {
                CodemodWireMsg::ChannelMsg {
                    mod_id,
                    channel,
                    sender_peer: wire_sender,
                    payload,
                    ..
                } => Some((
                    *wire_sender,
                    mod_id.as_str(),
                    channel.len().saturating_add(payload.len()),
                )),
                CodemodWireMsg::ManifestHandshake { mods } => {
                    Some((authoritative_sender, "__handshake__", mods.len() * 64 + 16))
                }
                CodemodWireMsg::StateSet { .. }
                | CodemodWireMsg::StateDelete { .. }
                | CodemodWireMsg::StateSnapshot { .. }
                | CodemodWireMsg::EntityUpdate { .. }
                | CodemodWireMsg::EntityRemove { .. }
                | CodemodWireMsg::ModRetired { .. }
                    if sender_peer == 0 =>
                {
                    None
                }
                _ => Some((authoritative_sender, "__invalid__", 64)),
            }
        };
        if let Some((peer_key, rate_mod, rate_bytes)) = rate_check {
            if !inner.check_inbound_rate(peer_key, rate_mod, rate_bytes) {
                return events;
            }
        }

        match wire {
            CodemodWireMsg::Inventory(_) | CodemodWireMsg::RidePower(_) => return events,
            CodemodWireMsg::ManifestHandshake { mods } => {
                let changed = inner.peer_manifests.get(&authoritative_sender).is_some_and(|old| *old != mods);
                inner.peer_manifests.insert(authoritative_sender, mods);
                inner.invalidate_mod_sync();
                // What it refused while its mods were others.
                if let Some(peer) = u8::try_from(authoritative_sender).ok().filter(|_| changed && inner.is_host) {
                    inner.enqueue_full_snapshot_for(peer);
                }
            }
            CodemodWireMsg::ChannelMsg {
                mod_id,
                channel,
                target_peer,
                sender_peer: wire_sender,
                payload,
            } => {
                if !inner.peer_matches_local_mod(authoritative_sender, &mod_id) {
                    return events;
                }
                if inner.is_host {
                    // Anti-spoof: ALWAYS overwrite sender_peer with the transport peer ID!
                    let stamped_sender = authoritative_sender;
                    match target_peer {
                        None => {
                            // Broadcast from guest: deliver locally to host AND relay to matching guests.
                            events.push(EventV03::NetMessage {
                                target_mod_id: mod_id.clone(),
                                sender_peer: stamped_sender,
                                channel: channel.clone(),
                                payload: payload.clone(),
                                reliable,
                            });
                            let relay_peers: Vec<u8> = inner
                                .peers
                                .iter()
                                .filter_map(|p| u8::try_from(p.peer_id).ok())
                                .filter(|&pid| {
                                    pid != 0
                                        && pid != sender_peer
                                        && inner.peer_matches_local_mod(u32::from(pid), &mod_id)
                                })
                                .collect();
                            for pid in relay_peers {
                                inner.push_outbound(OutboundPacket {
                                    to: Some(pid),
                                    reliable,
                                    wire: CodemodWireMsg::ChannelMsg {
                                        mod_id: mod_id.clone(),
                                        channel: channel.clone(),
                                        target_peer: Some(pid),
                                        sender_peer: stamped_sender,
                                        payload: payload.clone(),
                                    },
                                });
                            }
                        }
                        Some(0) => {
                            // Targeted to host.
                            events.push(EventV03::NetMessage {
                                target_mod_id: mod_id,
                                sender_peer: stamped_sender,
                                channel,
                                payload,
                                reliable,
                            });
                        }
                        Some(dst) => {
                            // Relay to another guest only if its manifest also matches `mod_id`.
                            if inner.peers.iter().any(|p| p.peer_id == u32::from(dst))
                                && inner.peer_matches_local_mod(u32::from(dst), &mod_id)
                            {
                                inner.push_outbound(OutboundPacket {
                                    to: Some(dst),
                                    reliable,
                                    wire: CodemodWireMsg::ChannelMsg {
                                        mod_id,
                                        channel,
                                        target_peer: Some(dst),
                                        sender_peer: stamped_sender,
                                        payload,
                                    },
                                });
                            }
                        }
                    }
                } else {
                    // Client receiving from host: host already stamped authoritative `wire_sender`
                    // (0 for host-originated, or guest peer_id for relayed messages).
                    events.push(EventV03::NetMessage {
                        target_mod_id: mod_id,
                        sender_peer: wire_sender,
                        channel,
                        payload,
                        reliable,
                    });
                }
            }
            CodemodWireMsg::StateSet {
                mod_id,
                table_key,
                entry_key,
                value,
            } => {
                // Strictly host-authoritative and manifest-matched.
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                let key = (mod_id.clone(), table_key.clone(), entry_key.clone());
                if !inner.room_for_replay(&key, &mut events) {
                    return events;
                }
                inner.unsaid.state.remove(&key);
                inner.replicated_state.insert(key, value.clone());
                events.push(EventV03::ReplicatedStateChanged {
                    target_mod_id: mod_id,
                    table_key,
                    entry_key,
                    value: Some(value),
                });
            }
            CodemodWireMsg::StateDelete {
                mod_id,
                table_key,
                entry_key,
            } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                let key = (mod_id.clone(), table_key.clone(), entry_key.clone());
                inner.unsaid.state.remove(&key);
                if inner.replicated_state.remove(&key).is_some() {
                    events.push(EventV03::ReplicatedStateChanged {
                        target_mod_id: mod_id,
                        table_key,
                        entry_key,
                        value: None,
                    });
                }
            }
            CodemodWireMsg::StateSnapshot { mod_id, entries } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                // This can be the first page of a longer table, after a break or a changed list:
                // what is not said again yet stays readable until it is, or its time is up.
                let Phase3aInner { replicated_state, unsaid, .. } = &mut *inner;
                for key in replicated_state.keys().filter(|k| k.0 == mod_id) {
                    unsaid.state.entry(key.clone()).or_insert(SAID_AGAIN);
                }
                for (table_key, entry_key, value) in
                    entries.into_iter().take(MAX_REPLICATED_ENTRIES_PER_MOD)
                {
                    let key = (mod_id.clone(), table_key.clone(), entry_key.clone());
                    if !inner.room_for_replay(&key, &mut events) {
                        continue;
                    }
                    inner.unsaid.state.remove(&key);
                    inner.replicated_state.insert(key, value.clone());
                    events.push(EventV03::ReplicatedStateChanged {
                        target_mod_id: mod_id.clone(),
                        table_key,
                        entry_key,
                        value: Some(value),
                    });
                }
            }
            CodemodWireMsg::EntityUpdate {
                mod_id,
                entity_key,
                kind,
                pos,
                rot,
                vel,
                meta,
                seq,
            } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                let Some(kind) = ReplicatedEntityKind::from_wire(kind) else {
                    return events;
                };
                let rot = sanitize_quat(rot);
                let key = (mod_id.clone(), entity_key.clone());
                // Its registration, or what a host says again on a new stream, is reliable and sets
                // where it is: a restarted host counts from the start again. An unreliable pose
                // can come before that, and after its removal: it waits.
                let recovering = inner.unsaid.entities.contains_key(&key);
                let mut said = EntityPose { pos, rot, vel, meta, seq };
                if recovering || !inner.entities.contains_key(&key) {
                    if !reliable {
                        let waiting = inner.early.keys().filter(|(m, _)| *m == mod_id).count();
                        let newer = match inner.early.get(&key) {
                            Some((kept, _)) => said.after(kept.seq),
                            None => waiting < MAX_REPLICATED_ENTITIES_PER_MOD,
                        };
                        if newer {
                            inner.early.insert(key, (said, 0.0));
                        }
                        return events;
                    }
                    if !recovering && !inner.room_for_entity(&mod_id, &mut events) {
                        return events;
                    }
                    inner.unsaid.entities.remove(&key);
                    if let Some((early, _)) = inner.early.remove(&key).filter(|(early, _)| early.after(said.seq)) {
                        said = early;
                    }
                }
                let EntityPose { pos, rot, vel, meta, seq } = said;
                if let Some(existing) = inner.entities.get_mut(&key) {
                    if !recovering && seq != existing.seq && !EntityPose::newer(seq, existing.seq) {
                        return events;
                    }
                    existing.kind = kind;
                    existing.target_pos = pos;
                    existing.target_rot = rot;
                    let gap: f32 = (0..3).map(|i| (pos[i] - existing.current_pos[i]).powi(2)).sum();
                    if gap > SNAP_DISTANCE * SNAP_DISTANCE {
                        existing.current_pos = pos;
                        existing.current_rot = rot;
                    }
                    existing.vel = vel;
                    existing.meta = meta;
                    existing.seq = seq;
                    existing.since_update = 0.0;
                } else {
                    inner.entities.insert(
                        key.clone(),
                        InterpolatedEntity {
                            owner_mod: mod_id.clone(),
                            entity_key: entity_key.clone(),
                            kind,
                            target_pos: pos,
                            target_rot: rot,
                            vel,
                            current_pos: pos,
                            current_rot: rot,
                            meta,
                            seq,
                            since_update: 0.0,
                        },
                    );
                }
                if let Some(ent) = inner.entities.get(&key) {
                    events.push(EventV03::ReplicatedEntityUpdated {
                        target_mod_id: mod_id,
                        entity_key,
                        removed: false,
                        state: Some(ent.to_state(true)),
                    });
                }
            }
            CodemodWireMsg::EntityRemove { mod_id, entity_key } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                let key = (mod_id.clone(), entity_key.clone());
                inner.unsaid.entities.remove(&key);
                inner.early.remove(&key);
                if inner.entities.remove(&key).is_some() {
                    events.push(EventV03::ReplicatedEntityUpdated {
                        target_mod_id: mod_id,
                        entity_key,
                        removed: true,
                        state: None,
                    });
                }
            }
            CodemodWireMsg::ModRetired { mod_id } => {
                if inner.is_host
                    || sender_peer != 0
                    || !inner.peer_matches_local_mod(0, &mod_id)
                {
                    return events;
                }
                inner.forget_unconfirmed(&mod_id);
                let removed_state: Vec<_> = inner
                    .replicated_state
                    .keys()
                    .filter(|(m, _, _)| m == &mod_id)
                    .cloned()
                    .collect();
                for k in removed_state {
                    inner.replicated_state.remove(&k);
                    events.push(EventV03::ReplicatedStateChanged {
                        target_mod_id: k.0,
                        table_key: k.1,
                        entry_key: k.2,
                        value: None,
                    });
                }
                let removed_ents: Vec<_> = inner
                    .entities
                    .keys()
                    .filter(|(m, _)| m == &mod_id)
                    .cloned()
                    .collect();
                for k in removed_ents {
                    inner.entities.remove(&k);
                    events.push(EventV03::ReplicatedEntityUpdated {
                        target_mod_id: k.0,
                        entity_key: k.1,
                        removed: true,
                        state: None,
                    });
                }
            }
        }
        events
    }
}

impl Phase3aHost for Phase3aBridge {
    fn guest_count(&self, owner: &str, peer: u32, item: u32) -> Result<i32, String> {
        self.lock().count_for(owner, peer, item)
    }

    fn guest_exchange(&self, owner: &str, peer: u32, exchange: fnv_codemod::phase3a::Exchange) -> Result<u32, String> {
        self.lock().submit(owner, peer, exchange)
    }

    fn exchange_status(&self, owner: &str, ticket: u32) -> Result<bool, String> {
        self.lock().transactions.status(owner, ticket)
    }

    fn apply_actions(&self, actions: &[Phase3aAction]) {
        let mut inner = self.lock();
        for action in actions {
            match action {
                Phase3aAction::Command { owner, command } => {
                    let mod_id = owner.mod_id.to_string();
                    match command {
                        Phase3aCommand::SendToPeer {
                            peer_id,
                            channel,
                            payload,
                            reliable,
                        } => {
                            if !inner.connected {
                                continue;
                            }
                            let Ok(dst) = u8::try_from(*peer_id) else {
                                continue;
                            };
                            let sender = inner.local_peer_id;
                            if inner.is_host && dst == 0 {
                                inner.pending_events.push_back(EventV03::NetMessage {
                                    target_mod_id: mod_id,
                                    sender_peer: sender,
                                    channel: channel.clone(),
                                    payload: payload.clone(),
                                    reliable: *reliable,
                                });
                            } else {
                                let to = if inner.is_host { Some(dst) } else { None };
                                inner.push_outbound(OutboundPacket {
                                    to,
                                    reliable: *reliable,
                                    wire: CodemodWireMsg::ChannelMsg {
                                        mod_id,
                                        channel: channel.clone(),
                                        target_peer: Some(dst),
                                        sender_peer: sender,
                                        payload: payload.clone(),
                                    },
                                });
                            }
                        }
                        Phase3aCommand::SendToHost {
                            channel,
                            payload,
                            reliable,
                        } => {
                            if !inner.connected {
                                continue;
                            }
                            let sender = inner.local_peer_id;
                            if inner.is_host {
                                inner.pending_events.push_back(EventV03::NetMessage {
                                    target_mod_id: mod_id,
                                    sender_peer: sender,
                                    channel: channel.clone(),
                                    payload: payload.clone(),
                                    reliable: *reliable,
                                });
                            } else {
                                inner.push_outbound(OutboundPacket {
                                    to: None,
                                    reliable: *reliable,
                                    wire: CodemodWireMsg::ChannelMsg {
                                        mod_id,
                                        channel: channel.clone(),
                                        target_peer: Some(0),
                                        sender_peer: sender,
                                        payload: payload.clone(),
                                    },
                                });
                            }
                        }
                        Phase3aCommand::Broadcast {
                            channel,
                            payload,
                            reliable,
                        } => {
                            if !inner.connected {
                                continue;
                            }
                            let sender = inner.local_peer_id;
                            inner.push_outbound(OutboundPacket {
                                to: None,
                                reliable: *reliable,
                                wire: CodemodWireMsg::ChannelMsg {
                                    mod_id,
                                    channel: channel.clone(),
                                    target_peer: None,
                                    sender_peer: sender,
                                    payload: payload.clone(),
                                },
                            });
                        }
                        Phase3aCommand::SetReplicatedState {
                            table_key,
                            entry_key,
                            value,
                        } => {
                            if inner.is_client() {
                                continue;
                            }
                            let key = (mod_id.clone(), table_key.clone(), entry_key.clone());
                            if !inner.replicated_state.contains_key(&key)
                                && inner.count_mod_state(&mod_id) >= MAX_REPLICATED_ENTRIES_PER_MOD
                            {
                                continue;
                            }
                            inner.replicated_state.insert(key, value.clone());
                            if inner.connected {
                                inner.push_outbound(OutboundPacket {
                                    to: None,
                                    reliable: true,
                                    wire: CodemodWireMsg::StateSet {
                                        mod_id,
                                        table_key: table_key.clone(),
                                        entry_key: entry_key.clone(),
                                        value: value.clone(),
                                    },
                                });
                            }
                        }
                        Phase3aCommand::DeleteReplicatedState {
                            table_key,
                            entry_key,
                        } => {
                            if inner.is_client() {
                                continue;
                            }
                            let key = (mod_id.clone(), table_key.clone(), entry_key.clone());
                            if inner.replicated_state.remove(&key).is_some() && inner.connected {
                                inner.push_outbound(OutboundPacket {
                                    to: None,
                                    reliable: true,
                                    wire: CodemodWireMsg::StateDelete {
                                        mod_id,
                                        table_key: table_key.clone(),
                                        entry_key: entry_key.clone(),
                                    },
                                });
                            }
                        }
                        Phase3aCommand::RegisterReplicatedEntity { token, spec } => {
                            if inner.is_client() {
                                continue;
                            }
                            inner.next_entity_seq = inner.next_entity_seq.wrapping_add(1).max(1);
                            let seq = inner.next_entity_seq;
                            let rot = sanitize_quat(spec.rot);
                            let key = (mod_id.clone(), spec.entity_key.clone());
                            inner.entities.insert(
                                key.clone(),
                                InterpolatedEntity {
                                    owner_mod: mod_id.clone(),
                                    entity_key: spec.entity_key.clone(),
                                    kind: spec.kind,
                                    target_pos: spec.pos,
                                    target_rot: rot,
                                    vel: spec.vel,
                                    current_pos: spec.pos,
                                    current_rot: rot,
                                    meta: spec.meta.clone(),
                                    seq,
                                    since_update: 0.0,
                                },
                            );
                            inner.entity_tokens.insert(*token, key);
                            inner.entity_owners.insert(*token, owner.clone());
                            if inner.connected {
                                inner.push_outbound(OutboundPacket {
                                    to: None,
                                    reliable: true,
                                    wire: CodemodWireMsg::EntityUpdate {
                                        mod_id,
                                        entity_key: spec.entity_key.clone(),
                                        kind: spec.kind.to_wire(),
                                        pos: spec.pos,
                                        rot,
                                        vel: spec.vel,
                                        meta: spec.meta.clone(),
                                        seq,
                                    },
                                });
                            }
                        }
                        Phase3aCommand::UpdateReplicatedEntity {
                            token,
                            pos,
                            rot,
                            vel,
                            meta,
                        } => {
                            if inner.is_client() {
                                continue;
                            }
                            let Some(key) = inner.entity_tokens.get(token).cloned() else {
                                continue;
                            };
                            inner.next_entity_seq = inner.next_entity_seq.wrapping_add(1).max(1);
                            let seq = inner.next_entity_seq;
                            let rot = sanitize_quat(*rot);
                            let wire_opt = if let Some(ent) = inner.entities.get_mut(&key) {
                                ent.target_pos = *pos;
                                ent.target_rot = rot;
                                ent.current_pos = *pos;
                                ent.current_rot = rot;
                                ent.vel = *vel;
                                if let Some(m) = meta {
                                    ent.meta = m.clone();
                                }
                                ent.seq = seq;
                                ent.since_update = 0.0;
                                Some(CodemodWireMsg::EntityUpdate {
                                    mod_id: ent.owner_mod.clone(),
                                    entity_key: ent.entity_key.clone(),
                                    kind: ent.kind.to_wire(),
                                    pos: ent.target_pos,
                                    rot: ent.target_rot,
                                    vel: ent.vel,
                                    meta: ent.meta.clone(),
                                    seq,
                                })
                            } else {
                                None
                            };
                            if inner.connected {
                                if let Some(wire) = wire_opt {
                                    let reliable = wire.encode_unreliable().is_none();
                                    inner.push_outbound(OutboundPacket {
                                        to: None,
                                        reliable,
                                        wire,
                                    });
                                }
                            }
                        }
                        Phase3aCommand::RemoveReplicatedEntity { token } => {
                            if inner.is_client() {
                                continue;
                            }
                            if let Some((m, entity_key)) = inner.entity_tokens.remove(token) {
                                inner.entity_owners.remove(token);
                                inner.entities.remove(&(m.clone(), entity_key.clone()));
                                if inner.connected {
                                    inner.push_outbound(OutboundPacket {
                                        to: None,
                                        reliable: true,
                                        wire: CodemodWireMsg::EntityRemove {
                                            mod_id: m,
                                            entity_key,
                                        },
                                    });
                                }
                            }
                        }
                    }
                }
                Phase3aAction::Scope(event) => match event {
                    ScopeEvent::HandlesReleased { released, .. } => {
                        for (token, _) in released {
                            if let Some((m, entity_key)) = inner.entity_tokens.remove(token) {
                                inner.entity_owners.remove(token);
                                inner.entities.remove(&(m.clone(), entity_key.clone()));
                                if inner.connected && inner.is_host {
                                    inner.push_outbound(OutboundPacket {
                                        to: None,
                                        reliable: true,
                                        wire: CodemodWireMsg::EntityRemove {
                                            mod_id: m,
                                            entity_key,
                                        },
                                    });
                                }
                            }
                        }
                    }
                    ScopeEvent::OwnerRetired { owner, .. } => {
                        // The picture or motion part of a mod can go while the part that asked
                        // for a payment still waits for the answer.
                        if owner.tier == fnv_codemod::modifiers::TierKind::Gameplay {
                            inner.retire_exchanges(&owner.mod_id);
                        }
                        inner.retire_mod(&owner.mod_id);
                    }
                    ScopeEvent::LayersCleared { .. } => {}
                },
            }
        }
    }

    fn lobby_status(&self) -> LobbyStatus {
        let inner = self.lock();
        LobbyStatus {
            connected: inner.connected,
            is_host: inner.is_host,
            local_peer_id: inner.local_peer_id,
            peers: inner.peers.clone(),
            mod_sync: inner.mod_sync.get_or_init(|| inner.compute_mod_sync()).clone(),
        }
    }

    fn is_authoritative_host(&self) -> bool {
        let inner = self.lock();
        !inner.connected || inner.is_host
    }

    fn get_replicated_state(
        &self,
        mod_id: &str,
        table_key: &str,
        entry_key: &str,
    ) -> Option<Vec<u8>> {
        self.lock()
            .replicated_state
            .get(&(mod_id.to_owned(), table_key.to_owned(), entry_key.to_owned()))
            .cloned()
    }

    fn list_replicated_keys(&self, mod_id: &str, table_key: &str) -> Vec<String> {
        self.lock()
            .replicated_state
            .keys()
            .filter(|(m, t, _)| m == mod_id && t == table_key)
            .map(|(_, _, k)| k.clone())
            .collect()
    }

    fn replicated_state_count(&self, mod_id: &str) -> usize {
        self.lock().count_mod_state(mod_id)
    }

    fn get_replicated_entity(
        &self,
        mod_id: &str,
        entity_key: &str,
    ) -> Option<ReplicatedEntityState> {
        let inner = self.lock();
        let is_client = inner.is_client();
        inner
            .entities
            .get(&(mod_id.to_owned(), entity_key.to_owned()))
            .map(|e| e.to_state(is_client))
    }

    fn list_replicated_entities(&self, mod_id: &str) -> Vec<ReplicatedEntityState> {
        let inner = self.lock();
        let is_client = inner.is_client();
        inner
            .entities
            .values()
            .filter(|e| e.owner_mod == mod_id)
            .map(|e| e.to_state(is_client))
            .collect()
    }

    fn has_replicated_entity_key(&self, mod_id: &str, entity_key: &str) -> bool {
        self.lock()
            .entities
            .contains_key(&(mod_id.to_owned(), entity_key.to_owned()))
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::phase3a::ReplicatedEntitySpec;
    use nvf_coop::codemod_net::{encode_reliable_chunks, is_codemod_item, ChunkReassembler};
    use nvf_coop::net::{Event, Session};
    use nvf_coop::seam::{SharedSecret, Transport};
    use std::collections::HashMap;
    use std::io;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Mutex as StdMutex;
    use std::time::{Duration, Instant};

    type LoopbackQueues = HashMap<SocketAddr, VecDeque<(Vec<u8>, SocketAddr)>>;

    /// In-memory loopback `nvf_coop::seam::Transport` connecting host & client sessions.
    #[derive(Clone, Default)]
    struct LoopbackHub {
        queues: Arc<StdMutex<LoopbackQueues>>,
    }

    struct LoopbackSocket {
        addr: SocketAddr,
        hub: LoopbackHub,
    }

    impl LoopbackHub {
        fn bind(&self, port: u16) -> LoopbackSocket {
            let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
            self.queues.lock().unwrap().entry(addr).or_default();
            LoopbackSocket {
                addr,
                hub: self.clone(),
            }
        }
    }

    impl Transport for LoopbackSocket {
        fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
            if let Some(q) = self.hub.queues.lock().unwrap().get_mut(&to) {
                q.push_back((buf.to_vec(), self.addr));
            }
            Ok(buf.len())
        }

        fn recv_from(&mut self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
            let mut queues = self.hub.queues.lock().unwrap();
            let Some((pkt, from)) = queues.get_mut(&self.addr).and_then(VecDeque::pop_front) else {
                return Ok(None);
            };
            let n = pkt.len().min(buf.len());
            buf[..n].copy_from_slice(&pkt[..n]);
            Ok(Some((n, from)))
        }

        fn local_addr(&self) -> io::Result<SocketAddr> {
            Ok(self.addr)
        }
    }

    fn flush_bridge_to_session(bridge: &Phase3aBridge, session: &mut Session, stream_seq: &mut u16) {
        for pkt in bridge.drain_outbound() {
            if pkt.reliable {
                *stream_seq = stream_seq.wrapping_add(1);
                if let Some(chunks) = encode_reliable_chunks(*stream_seq, &pkt.wire) {
                    for c in chunks {
                        let _ = session.send_reliable(pkt.to, c);
                    }
                }
            } else if let Some(raw) = pkt.wire.encode_unreliable() {
                let _ = session.send_codemod_unreliable(pkt.to, raw);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pump_sessions(
        host: &mut Session,
        client: &mut Session,
        host_bridge: &Phase3aBridge,
        client_bridge: &Phase3aBridge,
        host_reasm: &mut ChunkReassembler,
        client_reasm: &mut ChunkReassembler,
        stream_seq: &mut u16,
        clock: &mut Instant,
        steps: usize,
    ) -> (Vec<EventV03>, Vec<EventV03>) {
        let mut host_events = Vec::new();
        let mut client_events = Vec::new();
        for _ in 0..steps {
            flush_bridge_to_session(host_bridge, host, stream_seq);
            flush_bridge_to_session(client_bridge, client, stream_seq);
            *clock += Duration::from_millis(20);
            host.tick(*clock);
            client.tick(*clock);

            for ev in host.take_events() {
                match ev {
                    Event::Joined { id, name } => {
                        host_bridge.update_lobby_meta(
                            true,
                            true,
                            0,
                            vec![
                                PeerInfo {
                                    peer_id: 0,
                                    name: "Host".into(),
                                    is_host: true,
                                    ping_ms: 0,
                                },
                                PeerInfo {
                                    peer_id: u32::from(id),
                                    name: name.clone(),
                                    is_host: false,
                                    ping_ms: 1,
                                },
                            ],
                        );
                        host_events.push(host_bridge.on_peer_joined(PeerInfo {
                            peer_id: u32::from(id),
                            name,
                            is_host: false,
                            ping_ms: 1,
                        }));
                    }
                    Event::Reliable { id, item } if is_codemod_item(&item) => {
                        if let Some(wire) = host_reasm.push_item(id, &item) {
                            host_events.extend(host_bridge.ingest_wire(id, true, wire));
                        }
                    }
                    Event::CodemodUnreliable { id, payload } => {
                        if let Some(wire) = CodemodWireMsg::decode(&payload) {
                            host_events.extend(host_bridge.ingest_wire(id, false, wire));
                        }
                    }
                    _ => {}
                }
            }
            for ev in client.take_events() {
                match ev {
                    Event::Welcomed(my_id) => {
                        client_bridge.update_lobby_meta(
                            true,
                            false,
                            u32::from(my_id),
                            vec![
                                PeerInfo {
                                    peer_id: 0,
                                    name: "Host".into(),
                                    is_host: true,
                                    ping_ms: 1,
                                },
                                PeerInfo {
                                    peer_id: u32::from(my_id),
                                    name: "Client".into(),
                                    is_host: false,
                                    ping_ms: 0,
                                },
                            ],
                        );
                        client_bridge.send_handshake(None);
                    }
                    Event::Reliable { id, item } if is_codemod_item(&item) => {
                        if let Some(wire) = client_reasm.push_item(id, &item) {
                            client_events.extend(client_bridge.ingest_wire(id, true, wire));
                        }
                    }
                    Event::CodemodUnreliable { id, payload } => {
                        if let Some(wire) = CodemodWireMsg::decode(&payload) {
                            client_events.extend(client_bridge.ingest_wire(id, false, wire));
                        }
                    }
                    _ => {}
                }
            }
            host_events.extend(host_bridge.drain_pending_events());
            client_events.extend(client_bridge.drain_pending_events());
        }
        (host_events, client_events)
    }

    #[test]
    fn two_peer_nvf_coop_loopback_end_to_end() {
        let hub = LoopbackHub::default();
        let host_sock = hub.bind(41000);
        let client_sock = hub.bind(41001);
        let host_addr = host_sock.local_addr().unwrap();

        let secret = SharedSecret::new(0xC0DE_0301).unwrap();
        let mut host = Session::host_on(Box::new(host_sock), Box::new(secret));
        let mut client = Session::join_on(
            Box::new(client_sock),
            Box::new(secret),
            &[host_addr],
            0,
            "Client",
            12345,
        );

        let host_bridge = Phase3aBridge::new();
        let client_bridge = Phase3aBridge::new();

        // Register manifests: "coop-demo" matches, "extra-host" missing on client, "ver-mod" mismatches.
        host_bridge.set_local_manifests(vec![
            LocalModManifest {
                mod_id: "coop-demo".into(),
                version: "1.0.0".into(),
                api: "0.3".into(),
                sha256: [0x11; 32],
            },
            LocalModManifest {
                mod_id: "ver-mod".into(),
                version: "1.0.0".into(),
                api: "0.3".into(),
                sha256: [0x22; 32],
            },
            LocalModManifest {
                mod_id: "extra-host".into(),
                version: "1.0.0".into(),
                api: "0.3".into(),
                sha256: [0x33; 32],
            },
        ]);
        client_bridge.set_local_manifests(vec![
            LocalModManifest {
                mod_id: "coop-demo".into(),
                version: "1.0.0".into(),
                api: "0.3".into(),
                sha256: [0x11; 32],
            },
            LocalModManifest {
                mod_id: "ver-mod".into(),
                version: "2.0.0".into(),
                api: "0.3".into(),
                sha256: [0x99; 32],
            },
        ]);

        // Host pre-populates replicated state before client joins (tests full join snapshot!).
        let owner = OwnerScope {
            session: SessionEpoch(1),
            mod_id: Arc::from("coop-demo"),
            tier: TierKind::Gameplay,
            generation: InstanceGeneration(1),
            worker: 0,
        };
        host_bridge.update_lobby_meta(true, true, 0, vec![]);
        host_bridge.apply_actions(&[Phase3aAction::Command {
            owner: owner.clone(),
            command: Phase3aCommand::SetReplicatedState {
                table_key: "weather".into(),
                entry_key: "preset".into(),
                value: b"radstorm".to_vec(),
            },
        }]);

        let mut host_reasm = ChunkReassembler::default();
        let mut client_reasm = ChunkReassembler::default();
        let mut stream_seq = 0u16;
        let mut clock = Instant::now();

        // 1. Handshake + join snapshot!
        let (h_ev, c_ev) = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            25,
        );
        assert!(h_ev.iter().any(|e| matches!(e, EventV03::PeerJoined { .. })));
        assert!(c_ev.iter().any(|e| matches!(
            e,
            EventV03::ReplicatedStateChanged { table_key, entry_key, value: Some(v), .. }
            if table_key == "weather" && entry_key == "preset" && v == b"radstorm"
        )));
        assert_eq!(
            client_bridge.get_replicated_state("coop-demo", "weather", "preset"),
            Some(b"radstorm".to_vec())
        );

        // Verify manifest handshake status on host: Matching, VersionMismatch, Missing!
        let host_status = host_bridge.lobby_status();
        assert!(host_status.connected && host_status.is_host);
        // The comparison is kept between reads and made again after each change.
        assert_eq!(host_status.mod_sync, host_bridge.lock().compute_mod_sync());
        let find_sync = |id: &str| {
            host_status
                .mod_sync
                .iter()
                .find(|e| e.mod_id == id)
                .map(|e| e.status)
        };
        assert_eq!(find_sync("coop-demo"), Some(ModSyncStatus::Matching));
        assert_eq!(find_sync("ver-mod"), Some(ModSyncStatus::VersionMismatch));
        assert_eq!(find_sync("extra-host"), Some(ModSyncStatus::Missing));

        // 2. Large reliable (8192B multi-chunk) + unreliable channel delivery with anti-spoof!
        let big_payload = vec![0x5Au8; 8192];
        client_bridge.apply_actions(&[
            Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::SendToHost {
                    channel: "bulk".into(),
                    payload: big_payload.clone(),
                    reliable: true,
                },
            },
            Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::SendToHost {
                    channel: "telemetry".into(),
                    payload: b"ping-unrel".to_vec(),
                    reliable: false,
                },
            },
        ]);
        // Also verify guest cannot spoof sender_peer on wire: ingest_wire stamps transport peer ID!
        let spoofed = host_bridge.ingest_wire(
            1,
            false,
            CodemodWireMsg::ChannelMsg {
                mod_id: "coop-demo".into(),
                channel: "spoof".into(),
                target_peer: Some(0),
                sender_peer: 0, // guest tried to claim host peer 0!
                payload: b"fake".to_vec(),
            },
        );
        assert!(matches!(
            spoofed.as_slice(),
            [EventV03::NetMessage { sender_peer: 1, channel, .. }] if channel == "spoof"
        ));
        // And guest StateSet wire injection is strictly ignored by host!
        let _ = host_bridge.ingest_wire(
            1,
            true,
            CodemodWireMsg::StateSet {
                mod_id: "coop-demo".into(),
                table_key: "weather".into(),
                entry_key: "preset".into(),
                value: b"hacked".to_vec(),
            },
        );
        assert_eq!(
            host_bridge.get_replicated_state("coop-demo", "weather", "preset"),
            Some(b"radstorm".to_vec())
        );

        let (h_ev2, _) = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            25,
        );
        assert!(h_ev2.iter().any(|e| matches!(
            e,
            EventV03::NetMessage { sender_peer: 1, channel, payload, reliable: true, .. }
            if channel == "bulk" && payload == &big_payload
        )));
        assert!(h_ev2.iter().any(|e| matches!(
            e,
            EventV03::NetMessage { sender_peer: 1, channel, payload, reliable: false, .. }
            if channel == "telemetry" && payload == b"ping-unrel"
        )));

        // 3. Replicated entity sync + smooth client interpolation + OwnerRetired cleanup!
        let token = HandleToken::new(1).unwrap();
        host_bridge.apply_actions(&[Phase3aAction::Command {
            owner: owner.clone(),
            command: Phase3aCommand::RegisterReplicatedEntity {
                token,
                spec: ReplicatedEntitySpec {
                    entity_key: "buggy-1".into(),
                    kind: ReplicatedEntityKind::Vehicle,
                    pos: [0.0, 0.0, 0.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                    vel: [10.0, 0.0, 0.0],
                    meta: b"v1".to_vec(),
                },
            },
        }]);
        let _ = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            15,
        );
        host_bridge.apply_actions(&[Phase3aAction::Command {
            owner: owner.clone(),
            command: Phase3aCommand::UpdateReplicatedEntity {
                token,
                pos: [100.0, 0.0, 0.0],
                rot: [0.0, 0.0, 0.70710677, 0.70710677],
                vel: [10.0, 0.0, 0.0],
                meta: Some(b"v2".to_vec()),
            },
        }]);
        let _ = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            15,
        );
        // Tick client interpolation smoothly toward target [100, 0, 0].
        client_bridge.tick(0.05);
        let mid = client_bridge
            .get_replicated_entity("coop-demo", "buggy-1")
            .expect("client has replicated entity");
        assert!(mid.pos[0] > 10.0 && mid.pos[0] < 99.0, "interpolated mid pos: {:?}", mid.pos);
        assert!(mid.rot.iter().all(|v| v.is_finite()));
        assert_eq!(mid.meta, b"v2");

        // OwnerRetired on host broadcasts ModRetired -> client cleans up both state & entity!
        host_bridge.apply_actions(&[Phase3aAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner.clone(),
            reason: fnv_codemod::RetireReason::Unload,
            targets: vec![],
            released: vec![],
        })]);
        let (_, c_ev3) = pump_sessions(
            &mut host,
            &mut client,
            &host_bridge,
            &client_bridge,
            &mut host_reasm,
            &mut client_reasm,
            &mut stream_seq,
            &mut clock,
            15,
        );
        assert!(c_ev3.iter().any(|e| matches!(
            e,
            EventV03::ReplicatedEntityUpdated { entity_key, removed: true, .. }
            if entity_key == "buggy-1"
        )));
        assert!(client_bridge.get_replicated_entity("coop-demo", "buggy-1").is_none());
        assert!(client_bridge
            .get_replicated_state("coop-demo", "weather", "preset")
            .is_none());

        // Disconnect clears client lobby state cleanly.
        client_bridge.on_disconnected();
        assert!(!client_bridge.lobby_status().connected);
    }

    #[test]
    fn phase3a_r1_security_snapshot_pagination_rel_reset_and_loopback() {
        let host_bridge = Phase3aBridge::new();
        let client_bridge = Phase3aBridge::new();
        let manifest_ok = LocalModManifest {
            mod_id: "coop-demo".into(),
            version: "1.0.0".into(),
            api: "0.3".into(),
            sha256: [0x42; 32],
        };
        let manifest_other = LocalModManifest {
            mod_id: "other-mod".into(),
            version: "1.0.0".into(),
            api: "0.3".into(),
            sha256: [0x77; 32],
        };
        host_bridge.set_local_manifests(vec![manifest_ok.clone(), manifest_other.clone()]);
        client_bridge.set_local_manifests(vec![manifest_ok.clone()]);

        host_bridge.update_lobby_meta(
            true,
            true,
            0,
            vec![
                PeerInfo { peer_id: 0, name: "Host".into(), is_host: true, ping_ms: 0 },
                PeerInfo { peer_id: 1, name: "P1".into(), is_host: false, ping_ms: 1 },
                PeerInfo { peer_id: 2, name: "P2".into(), is_host: false, ping_ms: 1 },
            ],
        );
        client_bridge.update_lobby_meta(
            true,
            false,
            1,
            vec![
                PeerInfo { peer_id: 0, name: "Host".into(), is_host: true, ping_ms: 1 },
                PeerInfo { peer_id: 1, name: "P1".into(), is_host: false, ping_ms: 0 },
            ],
        );

        // Finding #1: Before handshake, client rejects StateSet & host rejects ChannelMsg.
        assert!(client_bridge
            .ingest_wire(
                0,
                true,
                CodemodWireMsg::StateSet {
                    mod_id: "coop-demo".into(),
                    table_key: "t".into(),
                    entry_key: "k".into(),
                    value: b"v".to_vec(),
                },
            )
            .is_empty());
        assert!(host_bridge
            .ingest_wire(
                1,
                true,
                CodemodWireMsg::ChannelMsg {
                    mod_id: "coop-demo".into(),
                    channel: "c".into(),
                    target_peer: Some(0),
                    sender_peer: 1,
                    payload: b"early".to_vec(),
                },
            )
            .is_empty());

        // Exchange matching handshakes for peer 1 (coop-demo matches; peer 2 has NO manifest -> never relayed!).
        let _ = host_bridge.ingest_wire(
            1,
            true,
            CodemodWireMsg::ManifestHandshake {
                mods: vec![ModManifestWire {
                    mod_id: "coop-demo".into(),
                    version: "1.0.0".into(),
                    api: "0.3".into(),
                    sha256: [0x42; 32],
                }],
            },
        );
        let _ = client_bridge.ingest_wire(
            0,
            true,
            CodemodWireMsg::ManifestHandshake {
                mods: vec![ModManifestWire {
                    mod_id: "coop-demo".into(),
                    version: "1.0.0".into(),
                    api: "0.3".into(),
                    sha256: [0x42; 32],
                }],
            },
        );

        // Finding #1: Unreliable StateSet / ModRetired must be rejected in ingest_wire!
        assert!(client_bridge
            .ingest_wire(
                0,
                false,
                CodemodWireMsg::StateSet {
                    mod_id: "coop-demo".into(),
                    table_key: "t".into(),
                    entry_key: "k".into(),
                    value: b"forged-unrel".to_vec(),
                },
            )
            .is_empty());

        // Finding #1: Host broadcast relay skips peer 2 (no matching manifest) and rejects mismatched mod_id.
        let _ = host_bridge.drain_outbound();
        let evs = host_bridge.ingest_wire(
            1,
            true,
            CodemodWireMsg::ChannelMsg {
                mod_id: "coop-demo".into(),
                channel: "c".into(),
                target_peer: None,
                sender_peer: 1,
                payload: b"ok".to_vec(),
            },
        );
        assert_eq!(evs.len(), 1);
        assert!(host_bridge.drain_outbound().is_empty(), "peer 2 without matching manifest must not receive relay");

        // Finding #1: Inbound per-(peer, mod) rate limiter drops flood cleanly.
        let mut accepted = 0usize;
        for _ in 0..80 {
            let e = host_bridge.ingest_wire(
                1,
                false,
                CodemodWireMsg::ChannelMsg {
                    mod_id: "coop-demo".into(),
                    channel: "spam".into(),
                    target_peer: Some(0),
                    sender_peer: 1,
                    payload: b"x".to_vec(),
                },
            );
            accepted += e.len();
        }
        assert!(accepted <= 64, "inbound rate limiter must cap flood at <= 64 msgs/s, got {accepted}");

        // Finding #4 & #6 & R2: >75 KiB replicated state (26 x 3000B = 78 KiB) AND 80 replicated
        // entities sync 100% intact on client join / on_rel_reset without hitting the 64 KiB/s
        // channel rate limiter!
        let owner = OwnerScope {
            session: SessionEpoch(1),
            mod_id: Arc::from("coop-demo"),
            tier: TierKind::Gameplay,
            generation: InstanceGeneration(1),
            worker: 0,
        };
        for i in 0..26 {
            host_bridge.apply_actions(&[Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::SetReplicatedState {
                    table_key: "big".into(),
                    entry_key: format!("entry-{i:02}"),
                    value: vec![i as u8; 3000],
                },
            }]);
        }
        for i in 1..=80u64 {
            host_bridge.apply_actions(&[Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::RegisterReplicatedEntity {
                    token: HandleToken::new(100 + i).unwrap(),
                    spec: ReplicatedEntitySpec {
                        entity_key: format!("ent-{i:03}"),
                        kind: ReplicatedEntityKind::Prop,
                        pos: [i as f32, 0.0, 0.0],
                        rot: [0.0, 0.0, 0.0, 1.0],
                        vel: [0.0; 3],
                        meta: b"ok".to_vec(),
                    },
                },
            }]);
        }
        let _ = host_bridge.drain_outbound();
        host_bridge.on_rel_reset(1);
        let reset_pkts = host_bridge.drain_outbound();
        assert!(reset_pkts.len() >= 95, "78 KiB KV + 80 entities must split cleanly");
        for pkt in reset_pkts {
            assert!(pkt.wire.encode().is_some(), "every paginated snapshot packet must encode");
            let _ = client_bridge.ingest_wire(0, true, pkt.wire);
        }
        for i in 0..26 {
            assert_eq!(
                client_bridge.get_replicated_state("coop-demo", "big", &format!("entry-{i:02}")),
                Some(vec![i as u8; 3000]),
                "78 KiB overflow entry {i} must arrive intact"
            );
        }
        for i in 1..=80u64 {
            assert!(
                client_bridge
                    .get_replicated_entity("coop-demo", &format!("ent-{i:03}"))
                    .is_some(),
                "replicated entity {i} of 80 must arrive intact"
            );
        }

        // R2: Client ChannelMsg rate limiting isolates distinct wire_sender peers so a flood
        // from relayed peer 2 cannot starve peer 3 or host peer 0!
        let mut p2_accepted = 0usize;
        for _ in 0..80 {
            let e = client_bridge.ingest_wire(
                0,
                false,
                CodemodWireMsg::ChannelMsg {
                    mod_id: "coop-demo".into(),
                    channel: "spam".into(),
                    target_peer: Some(1),
                    sender_peer: 2,
                    payload: b"flood".to_vec(),
                },
            );
            p2_accepted += e.len();
        }
        assert!(p2_accepted <= 64, "peer 2 flood must be capped at <= 64, got {p2_accepted}");
        let p3_ev = client_bridge.ingest_wire(
            0,
            false,
            CodemodWireMsg::ChannelMsg {
                mod_id: "coop-demo".into(),
                channel: "chat".into(),
                target_peer: Some(1),
                sender_peer: 3,
                payload: b"hello-from-p3".to_vec(),
            },
        );
        assert_eq!(p3_ev.len(), 1, "peer 3 must not be starved by peer 2 flood");
        let host_ev = client_bridge.ingest_wire(
            0,
            true,
            CodemodWireMsg::ChannelMsg {
                mod_id: "coop-demo".into(),
                channel: "chat".into(),
                target_peer: Some(1),
                sender_peer: 0,
                payload: b"hello-from-host".to_vec(),
            },
        );
        assert_eq!(host_ev.len(), 1, "host channel must not be starved by peer 2 flood");

        // Finding #6: Host SendToPeer(0) loops back via pending_events.
        host_bridge.apply_actions(&[Phase3aAction::Command {
            owner: owner.clone(),
            command: Phase3aCommand::SendToPeer {
                peer_id: 0,
                channel: "self".into(),
                payload: b"loop".to_vec(),
                reliable: true,
            },
        }]);
        let pending = host_bridge.drain_pending_events();
        assert!(pending.iter().any(|e| matches!(
            e,
            EventV03::NetMessage { sender_peer: 0, channel, payload, .. }
            if channel == "self" && payload == b"loop"
        )));

        // Finding #5: apply_actions enforces MAX_REPLICATED_ENTRIES_PER_MOD (256 cap).
        for i in 0..(MAX_REPLICATED_ENTRIES_PER_MOD + 20) {
            host_bridge.apply_actions(&[Phase3aAction::Command {
                owner: owner.clone(),
                command: Phase3aCommand::SetReplicatedState {
                    table_key: "cap".into(),
                    entry_key: format!("k{i}"),
                    value: b"1".to_vec(),
                },
            }]);
        }
        assert_eq!(host_bridge.replicated_state_count("coop-demo"), MAX_REPLICATED_ENTRIES_PER_MOD);

        // Maintainer review #3: peer flooding arbitrary fake mod_ids must NOT grow
        // `inbound_limiter` without bound (all unknown mod_ids collapse to `__unknown__`).
        let before_buckets = host_bridge.inner.lock().unwrap().inbound_limiter.len();
        for i in 0..250 {
            let _ = host_bridge.ingest_wire(
                1,
                false,
                CodemodWireMsg::ChannelMsg {
                    mod_id: format!("fake-mod-{i}"),
                    channel: "spam".into(),
                    target_peer: Some(0),
                    sender_peer: 1,
                    payload: b"x".to_vec(),
                },
            );
        }
        let after_buckets = host_bridge.inner.lock().unwrap().inbound_limiter.len();
        assert!(
            after_buckets <= before_buckets + 1,
            "unknown mod_ids must not allocate per-id inbound_limiter entries (before={before_buckets}, after={after_buckets})"
        );
    }

    #[test]
    fn a_full_stable_can_replace_a_sold_horse_on_replay() {
        let guest = Phase3aBridge::new();
        guest.set_local_manifests(vec![LocalModManifest {
            mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }]);
        guest.update_lobby_meta(true, false, 1, Vec::new());
        let list = guest.lock().handshake_wire();
        let horse = |key: &str, reliable: bool, seq: u32| {
            guest.ingest_wire(0, reliable, CodemodWireMsg::EntityUpdate {
                mod_id: "ride".into(), entity_key: key.into(), kind: ReplicatedEntityKind::Vehicle.to_wire(),
                pos: [0.; 3], rot: [0., 0., 0., 1.], vel: [0.; 3], meta: Vec::new(), seq,
            })
        };
        let there = |key: &str| guest.get_replicated_entity("ride", key).is_some();
        guest.ingest_wire(0, true, list.clone());
        for i in 0..MAX_REPLICATED_ENTITIES_PER_MOD {
            horse(&format!("old{i}"), true, 1);
        }
        guest.on_rel_reset(0);
        guest.ingest_wire(0, true, list);
        for i in 1..MAX_REPLICATED_ENTITIES_PER_MOD {
            horse(&format!("old{i}"), true, 1);
        }
        horse("new", true, 2);
        assert!(there("new") && !there("old0"));
        assert_eq!(guest.lock().count_mod_entities("ride"), MAX_REPLICATED_ENTITIES_PER_MOD);
    }

    #[test]
    fn what_the_host_does_not_say_again_after_a_break_goes_and_the_rest_stays() {
        let guest = Phase3aBridge::new();
        guest.set_local_manifests(vec![LocalModManifest {
            mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }]);
        guest.update_lobby_meta(true, false, 1, Vec::new());
        let list = guest.lock().handshake_wire();
        let horse = |key: &str, reliable: bool, seq: u32| {
            guest.ingest_wire(0, reliable, CodemodWireMsg::EntityUpdate {
                mod_id: "ride".into(), entity_key: key.into(), kind: ReplicatedEntityKind::Vehicle.to_wire(),
                pos: [0.; 3], rot: [0., 0., 0., 1.], vel: [0.; 3], meta: Vec::new(), seq,
            })
        };
        let entry = |key: &str| {
            guest.ingest_wire(0, true, CodemodWireMsg::StateSet {
                mod_id: "ride".into(), table_key: "t".into(), entry_key: key.into(), value: vec![1],
            })
        };
        let there = |key: &str| guest.get_replicated_entity("ride", key).is_some();
        guest.ingest_wire(0, true, list.clone());
        for key in ["kept", "sold"] {
            horse(key, true, 1);
            entry(key);
        }
        guest.on_rel_reset(0);
        guest.ingest_wire(0, true, list);
        horse("kept", true, 1);
        guest.ingest_wire(0, true, CodemodWireMsg::StateSnapshot {
            mod_id: "ride".into(), entries: vec![("t".into(), "kept".into(), vec![2])],
        });
        assert_eq!(guest.get_replicated_state("ride", "t", "sold"), Some(vec![1]));
        assert_eq!(guest.get_replicated_state("ride", "t", "kept"), Some(vec![2]));
        horse("sold", false, 2);
        for _ in 0..18 {
            guest.tick(0.25);
            assert!(there("kept") && there("sold"), "nothing vanishes at once");
        }
        for _ in 0..4 {
            guest.tick(0.25);
        }
        assert!(there("kept") && !there("sold"));
        assert_eq!(guest.replicated_state_count("ride"), 1);
        let told = guest.drain_pending_events();
        assert_eq!(told.len(), 2);
        assert!(told.iter().any(|e| matches!(e, EventV03::ReplicatedEntityUpdated { entity_key, removed: true, .. } if entity_key == "sold")));
        assert!(told.iter().any(|e| matches!(e, EventV03::ReplicatedStateChanged { entry_key, value: None, .. } if entry_key == "sold")));
    }

    #[test]
    fn a_join_and_a_new_stream_in_one_frame_send_everything_once() {
        let host = Phase3aBridge::new();
        host.set_local_manifests(vec![LocalModManifest {
            mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }]);
        host.update_lobby_meta(true, true, 0, Vec::new());
        host.drain_outbound();
        // Nine of these do not fit into the first page.
        for n in 0..9 {
            host.lock().replicated_state.insert(("ride".into(), "t".into(), n.to_string()), vec![1; 4096]);
        }
        host.on_peer_joined(PeerInfo { peer_id: 2, name: String::new(), is_host: false, ping_ms: 0 });
        host.on_peer_joined(PeerInfo { peer_id: 1, name: String::new(), is_host: false, ping_ms: 0 });
        host.on_rel_reset(1);
        let sent = host.drain_outbound();
        for peer in [1, 2] {
            let entries: usize = sent.iter().filter(|p| p.to == Some(peer)).map(|p| match &p.wire {
                CodemodWireMsg::StateSnapshot { entries, .. } => entries.len(),
                CodemodWireMsg::StateSet { .. } => 1,
                _ => 0,
            }).sum();
            assert_eq!(entries, 9, "{peer}");
        }
    }

    #[test]
    fn a_manifest_replay_keeps_the_second_page_readable() {
        let guest = Phase3aBridge::new();
        guest.set_local_manifests(vec![LocalModManifest {
            mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }]);
        guest.update_lobby_meta(true, false, 1, Vec::new());
        let list = guest.lock().handshake_wire();
        guest.ingest_wire(0, true, list);
        let set = |key: &str, n| CodemodWireMsg::StateSet {
            mod_id: "ride".into(), table_key: "t".into(), entry_key: key.into(), value: vec![n],
        };
        guest.ingest_wire(0, true, set("later", 1));
        guest.ingest_wire(0, true, set("gone", 1));
        let first = CodemodWireMsg::StateSnapshot {
            mod_id: "ride".into(), entries: vec![("t".into(), "first".into(), vec![2])],
        };
        guest.ingest_wire(0, true, first.clone());
        assert_eq!(guest.get_replicated_state("ride", "t", "later"), Some(vec![1]));
        guest.tick_clocks(0., 4.);
        guest.ingest_wire(0, true, first);
        guest.ingest_wire(0, true, set("later", 3));
        guest.tick_clocks(0., 1.);
        assert_eq!(guest.get_replicated_state("ride", "t", "later"), Some(vec![3]));
        assert_eq!(guest.get_replicated_state("ride", "t", "gone"), None);
    }

    #[test]
    fn a_second_reset_does_not_renew_the_first_deadline() {
        let guest = Phase3aBridge::new();
        guest.set_local_manifests(vec![LocalModManifest {
            mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }]);
        guest.update_lobby_meta(true, false, 1, Vec::new());
        let list = guest.lock().handshake_wire();
        let horse = |key: &str, reliable: bool, seq: u32| {
            guest.ingest_wire(0, reliable, CodemodWireMsg::EntityUpdate {
                mod_id: "ride".into(), entity_key: key.into(), kind: ReplicatedEntityKind::Vehicle.to_wire(),
                pos: [0.; 3], rot: [0., 0., 0., 1.], vel: [0.; 3], meta: Vec::new(), seq,
            })
        };
        let there = |key: &str| guest.get_replicated_entity("ride", key).is_some();
        guest.ingest_wire(0, true, list.clone());
        horse("sold", true, 1);
        guest.on_rel_reset(0);
        guest.tick_clocks(0., 4.);
        guest.ingest_wire(0, true, list);
        horse("new", true, 2);
        guest.on_rel_reset(0);
        guest.tick_clocks(0., 1.);
        assert!(!there("sold") && there("new"));
        guest.tick_clocks(0., 4.);
        assert!(!there("new"));
    }

    /// A horse taken through a gate slid to the other side for half a second on a guest,
    /// who sat behind its rider looking at empty sky.
    #[test]
    fn a_guest_shows_a_far_move_at_once_and_slides_through_a_fast_drive() {
        let m = crate::vehicle_hits::UNITS_PER_METRE;
        let guest = Phase3aBridge::new();
        guest.set_local_manifests(vec![LocalModManifest {
            mod_id: "ride".into(),
            version: "1".into(),
            api: "0.3".into(),
            sha256: [1; 32],
        }]);
        guest.update_lobby_meta(true, false, 1, Vec::new());
        guest.lock().peer_manifests.insert(
            0,
            vec![ModManifestWire { mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32] }],
        );
        let send = |seq: u32, pos: [f32; 3], rot: [f32; 4]| {
            guest.ingest_wire(0, true, CodemodWireMsg::EntityUpdate {
                mod_id: "ride".into(),
                entity_key: "horse".into(),
                kind: ReplicatedEntityKind::Vehicle.to_wire(),
                pos,
                rot,
                vel: [0.0; 3],
                meta: Vec::new(),
                seq,
            });
        };
        let drawn = || guest.get_replicated_entity("ride", "horse").expect("the entity is there");
        let turned = [0.0, 0.0, 1.0, 0.0];
        send(1, [0.0; 3], [0.0, 0.0, 0.0, 1.0]);

        // 100 mph and half a second without an update: the drawing still slides.
        send(2, [22.4 * m, 0.0, 0.0], turned);
        assert_eq!(drawn().pos, [0.0; 3]);
        assert_eq!(drawn().rot, [0.0, 0.0, 0.0, 1.0]);
        guest.tick(0.05);
        let x = drawn().pos[0];
        assert!(x > 0.0 && x < 22.4 * m, "on its way: {x}");

        // Through a gate: there at once.
        let beyond = [8288.0, 6896.0, 1019.0];
        send(3, beyond, turned);
        assert_eq!(drawn().pos, beyond);
        assert_eq!(drawn().rot, turned);

        let key = || ("ride".to_string(), "horse".to_string());
        let (mod_id, entity_key) = key();
        guest.ingest_wire(0, true, CodemodWireMsg::EntityRemove { mod_id, entity_key });
        let (mod_id, entity_key) = key();
        guest.ingest_wire(0, false, CodemodWireMsg::EntityUpdate {
            mod_id, entity_key, kind: ReplicatedEntityKind::Vehicle.to_wire(),
            pos: beyond, rot: turned, vel: [0.0; 3], meta: Vec::new(), seq: 4,
        });
        assert!(guest.get_replicated_entity("ride", "horse").is_none());

        // Registered again: a pose that came before that counts if it was sent after it.
        let update = |reliable: bool, x: f32, seq: u32| {
            let (mod_id, entity_key) = key();
            guest.ingest_wire(0, reliable, CodemodWireMsg::EntityUpdate {
                mod_id, entity_key, kind: ReplicatedEntityKind::Vehicle.to_wire(),
                pos: [x, 0.0, 0.0], rot: turned, vel: [0.0; 3], meta: Vec::new(), seq,
            });
        };
        let remove = || {
            let (mod_id, entity_key) = key();
            guest.ingest_wire(0, true, CodemodWireMsg::EntityRemove { mod_id, entity_key });
        };
        update(true, 10.0, 10);
        assert_eq!(drawn().pos[0], 10.0, "the old pose from before the removal is not it");
        remove();
        update(false, 13.0, 13);
        update(false, 12.0, 12);
        update(true, 11.0, 11);
        assert_eq!((drawn().pos[0], drawn().seq), (13.0, 13));
        remove();
        update(false, 2.0, 1);
        update(true, 1.0, u32::MAX);
        assert_eq!(drawn().pos[0], 2.0, "past the counter's wrap");
        update(false, 3.0, u32::MAX);
        assert_eq!(drawn().seq, 1, "one from before the wrap that comes late stays old");
        remove();
        update(true, 1.0, u32::MAX);
        update(false, 2.0, 1);
        assert_eq!(drawn().seq, 1, "the wrap after the registration");
        remove();
        update(false, 30.0, 30);
        for _ in 0..30 {
            guest.tick(0.25);
        }
        update(true, 29.0, 29);
        assert_eq!(drawn().pos[0], 29.0, "one kept too long is dropped");
    }

    #[test]
    fn a_restarted_hosts_registration_sets_a_new_baseline() {
        let guest = Phase3aBridge::new();
        guest.set_local_manifests(vec![LocalModManifest {
            mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }]);
        guest.update_lobby_meta(true, false, 1, Vec::new());
        let list = guest.lock().handshake_wire();
        let horse = |key: &str, reliable: bool, seq: u32| {
            guest.ingest_wire(0, reliable, CodemodWireMsg::EntityUpdate {
                mod_id: "ride".into(), entity_key: key.into(), kind: ReplicatedEntityKind::Vehicle.to_wire(),
                pos: [0.; 3], rot: [0., 0., 0., 1.], vel: [0.; 3], meta: Vec::new(), seq,
            })
        };
        guest.ingest_wire(0, true, list.clone());
        horse("same", true, 100);
        guest.on_rel_reset(0);
        guest.ingest_wire(0, true, list.clone());
        horse("same", true, 1);
        assert_eq!(guest.get_replicated_entity("ride", "same").unwrap().seq, 1);
        horse("same", false, 100);
        guest.on_rel_reset(0);
        guest.ingest_wire(0, true, list);
        horse("same", false, 2);
        horse("same", true, 1);
        assert_eq!(guest.get_replicated_entity("ride", "same").unwrap().seq, 2);
    }

    #[test]
    fn first_registration_on_live_enable_follows_the_new_host_list() {
        let host = Phase3aBridge::new();
        let guest = Phase3aBridge::new();
        let list = vec![LocalModManifest {
            mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32],
        }];
        guest.set_local_manifests(list.clone());
        guest.update_lobby_meta(true, false, 1, Vec::new());
        host.update_lobby_meta(true, true, 0, Vec::new());
        host.lock().push_outbound(OutboundPacket {
            to: None, reliable: true,
            wire: CodemodWireMsg::EntityUpdate {
                mod_id: "ride".into(), entity_key: "horse".into(),
                kind: ReplicatedEntityKind::Vehicle.to_wire(),
                pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0], vel: [0.0; 3], meta: vec![], seq: 1,
            },
        });
        host.set_local_manifests(list);
        for packet in host.drain_outbound() {
            guest.ingest_wire(0, packet.reliable, packet.wire);
        }
        assert!(guest.get_replicated_entity("ride", "horse").is_some());
    }

    #[test]
    fn mixed_pair_warns_both_sides_once_even_with_equal_version_strings() {
        let newer = vec![
            LocalModManifest { mod_id: "moto-armor".into(), version: "0.4.1".into(), api: "0.4".into(), sha256: [1; 32] },
            LocalModManifest { mod_id: "horse-test".into(), version: "0.3.1".into(), api: "0.4".into(), sha256: [2; 32] },
        ];
        let mut older = newer.clone();
        older[0].version = "0.4.0".into();
        older[0].sha256 = [3; 32];
        older[1].sha256 = [4; 32];
        for (mine, theirs) in [(&newer, &older), (&older, &newer)] {
            for (host, sender, who) in [(true, 1u8, "Player 2"), (false, 0, "The host")] {
                let b = Phase3aBridge::new();
                b.set_local_manifests(mine.clone());
                b.update_lobby_meta(true, host, u32::from(1 - sender), vec![]);
                assert!(b.take_mod_sync_warnings(64).is_empty(), "no list yet");
                let other = Phase3aBridge::new();
                other.set_local_manifests(theirs.clone());
                let wire = other.lock().handshake_wire();
                b.ingest_wire(sender, false, wire.clone());
                assert!(b.take_mod_sync_warnings(64).is_empty(), "unreliable list rejected");
                b.ingest_wire(sender, true, wire.clone());
                let notes = b.take_mod_sync_warnings(64);
                assert_eq!(notes.len(), 2);
                assert!(notes.iter().all(|s| s.contains(who) && s.contains("won't sync")));
                assert!(notes.iter().any(|s| s.contains("horse-test") && s.contains("different files")));
                assert!(notes.iter().any(|s| s.contains("moto-armor") && s.contains("different version")));
                assert!(b.lobby_status().connected);
                assert!(!b.lock().peer_matches_local_mod(u32::from(sender), "horse-test"));
                b.ingest_wire(sender, true, wire.clone());
                assert!(b.take_mod_sync_warnings(64).is_empty(), "duplicate");
                b.on_rel_reset(sender);
                assert!(b.take_mod_sync_warnings(64).is_empty());
                b.ingest_wire(sender, true, wire.clone());
                assert!(b.take_mod_sync_warnings(64).is_empty(), "same peer after stream reset");
                b.on_peer_left(u32::from(sender));
                assert!(b.take_mod_sync_warnings(64).is_empty());
                b.ingest_wire(sender, true, wire);
                assert_eq!(b.take_mod_sync_warnings(64).len(), 2, "new join");
                b.set_local_manifests(theirs.clone());
                assert!(b.take_mod_sync_warnings(64).is_empty());
                b.set_local_manifests(mine.clone());
                assert_eq!(b.take_mod_sync_warnings(64).len(), 2, "local change");
                b.on_disconnected();
                assert!(b.take_mod_sync_warnings(64).is_empty());
            }
        }
    }

    #[test]
    fn mixed_pair_names_the_missing_side_and_ignores_order() {
        let b = Phase3aBridge::new();
        let both = ["moto-armor", "horse-test"].map(|id| LocalModManifest {
            mod_id: id.into(), version: "1".into(), api: "0.4".into(), sha256: [1; 32],
        });
        b.set_local_manifests(both.to_vec());
        b.update_lobby_meta(true, false, 1, vec![]);
        let other = Phase3aBridge::new();
        let receive = |mods| {
            other.set_local_manifests(mods);
            b.ingest_wire(0, true, other.lock().handshake_wire());
        };
        receive(both.iter().rev().cloned().collect());
        assert!(b.take_mod_sync_warnings(64).is_empty());
        assert!(b.lobby_status().mod_sync.iter().all(|e| e.status == ModSyncStatus::Matching));
        for i in 0..2 {
            let one = vec![both[1 - i].clone()];
            receive(one.clone());
            let notes = b.take_mod_sync_warnings(64);
            assert_eq!(notes.len(), 1);
            assert!(notes[0].contains(&format!("The host isn't running {}", both[i].mod_id)));
            assert!(b.lock().peer_matches_local_mod(0, &both[1 - i].mod_id));
            b.set_local_manifests(one);
            assert!(b.take_mod_sync_warnings(64).is_empty());
            receive(both.to_vec());
            let notes = b.take_mod_sync_warnings(64);
            assert_eq!(notes.len(), 1);
            assert!(notes[0].contains(&both[i].mod_id) && notes[0].contains("You aren't running"));
            b.set_local_manifests(both.to_vec());
            assert!(b.take_mod_sync_warnings(64).is_empty());
        }
        b.on_rel_reset(0);
        assert!(b.take_mod_sync_warnings(64).is_empty(), "reset is not a missing mod");
        receive(vec![]);
        receive(both.to_vec());
        assert!(b.take_mod_sync_warnings(64).is_empty(), "only the final list counts");
    }

    #[test]
    fn mixed_pair_empty_list_reaches_both_players_even_after_reset() {
        for empty_is_host in [false, true] {
            let empty = Phase3aBridge::new();
            let loaded = Phase3aBridge::new();
            let (mine, other) = if empty_is_host { (0u8, 1u8) } else { (1, 0) };
            loaded.set_local_manifests(vec![LocalModManifest {
                mod_id: "ride".into(), version: "1".into(), api: "0.4".into(), sha256: [7; 32],
            }]);
            empty.update_lobby_meta(true, empty_is_host, u32::from(mine), vec![]);
            loaded.update_lobby_meta(true, !empty_is_host, u32::from(other), vec![]);
            empty.send_handshake(None);
            loaded.send_handshake(None);
            for (from, to, sender) in [(&empty, &loaded, mine), (&loaded, &empty, other)] {
                let packets = from.drain_outbound();
                assert_eq!(packets.len(), 1);
                for packet in packets {
                    let mut stream = ChunkReassembler::default();
                    for chunk in encode_reliable_chunks(1, &packet.wire).unwrap() {
                        if let Some(wire) = stream.push_item_at(sender, &chunk, Instant::now()) {
                            to.ingest_wire(sender, packet.reliable, wire);
                        }
                    }
                }
            }
            let here = empty.take_mod_sync_warnings(64);
            let there = loaded.take_mod_sync_warnings(64);
            assert_eq!((here.len(), there.len()), (1, 1));
            assert!(here[0].contains("You aren't running ride"));
            assert!(there[0].contains("isn't running ride"));
            assert!(empty.lobby_status().connected && loaded.lobby_status().connected);
            empty.on_rel_reset(other);
            assert!(empty.drain_outbound().iter().any(|p| matches!(&p.wire,
                CodemodWireMsg::ManifestHandshake { mods } if mods.is_empty())));
        }
    }

    #[test]
    fn mixed_pair_three_guests_keep_independent_warnings() {
        let host = Phase3aBridge::new();
        host.set_local_manifests(vec![LocalModManifest {
            mod_id: "ride".into(), version: "1".into(), api: "0.4".into(), sha256: [7; 32],
        }]);
        host.update_lobby_meta(true, true, 0, vec![]);
        let matching = host.lock().handshake_wire();
        let missing = CodemodWireMsg::ManifestHandshake { mods: vec![] };
        for sender in [3u8, 1, 2] {
            host.on_peer_joined(PeerInfo {
                peer_id: u32::from(sender), name: String::new(), is_host: false, ping_ms: 0,
            });
            host.ingest_wire(sender, true, if sender == 1 { matching.clone() } else { missing.clone() });
        }
        assert!(host.take_mod_sync_warnings(0).is_empty(), "HUD full");
        let mut warnings = host.take_mod_sync_warnings(1);
        assert_eq!(warnings.len(), 1);
        warnings.extend(host.take_mod_sync_warnings(1));
        assert_eq!(warnings.len(), 2);
        assert!(warnings.iter().any(|s| s.contains("Player 4")));
        assert!(warnings.iter().any(|s| s.contains("Player 3")));
        assert!(host.lock().peer_matches_local_mod(1, "ride"));
        host.on_peer_left(2);
        host.ingest_wire(3, true, missing);
        assert!(host.take_mod_sync_warnings(64).is_empty());
        host.on_disconnected();
        assert!(host.take_mod_sync_warnings(64).is_empty());
    }

    #[test]
    fn the_kept_mod_comparison_follows_every_change() {
        let bridge = Phase3aBridge::new();
        let mine = |version: &str| vec![LocalModManifest { mod_id: "ride".into(), version: version.into(), api: "0.3".into(), sha256: [1; 32] }];
        let theirs = |version: &str| CodemodWireMsg::ManifestHandshake {
            mods: vec![ModManifestWire { mod_id: "ride".into(), version: version.into(), api: "0.3".into(), sha256: [1; 32] }],
        };
        let status = |peer: u32| bridge.lobby_status().mod_sync.into_iter().find(|m| m.peer_id == peer).map(|m| m.status);
        bridge.set_local_manifests(mine("1"));
        bridge.update_lobby_meta(true, true, 0, Vec::new());
        assert_eq!(status(1), None);
        bridge.ingest_wire(1, true, theirs("1"));
        assert_eq!(status(1), Some(ModSyncStatus::Matching), "a peer's list came");
        bridge.ingest_wire(1, true, theirs("2"));
        assert_eq!(status(1), Some(ModSyncStatus::VersionMismatch), "another list from it");
        bridge.set_local_manifests(mine("2"));
        assert_eq!(status(1), Some(ModSyncStatus::Matching), "the mods here changed");
        bridge.on_peer_left(1);
        assert_eq!(status(1), None, "it left");
        bridge.ingest_wire(2, true, theirs("2"));
        assert_eq!(status(2), Some(ModSyncStatus::Matching));
        bridge.on_disconnected();
        assert_eq!(status(2), None, "the link is gone");
    }

    #[test]
    fn a_mod_switched_on_or_off_in_the_lobby_is_told_and_a_new_stream_starts_without_a_list() {
        let bridge = Phase3aBridge::new();
        let mine = || vec![LocalModManifest { mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32] }];
        let told = || bridge.drain_outbound().into_iter().filter_map(|p| match p.wire {
            CodemodWireMsg::ManifestHandshake { mods } => Some((p.to, mods.len())),
            _ => None,
        }).collect::<Vec<_>>();
        bridge.set_local_manifests(mine());
        assert!(told().is_empty(), "nobody is there");
        bridge.update_lobby_meta(true, true, 0, Vec::new());
        bridge.set_local_manifests(mine());
        assert!(told().is_empty(), "nothing changed");
        bridge.set_local_manifests(Vec::new());
        assert_eq!(told(), [(None, 0)]);
        bridge.set_local_manifests(mine());
        assert_eq!(told(), [(None, 0), (None, 1)]);
        let theirs = || CodemodWireMsg::ManifestHandshake {
            mods: vec![ModManifestWire { mod_id: "ride".into(), version: "1".into(), api: "0.3".into(), sha256: [1; 32] }],
        };
        bridge.ingest_wire(1, true, theirs());
        assert_eq!(bridge.lobby_status().mod_sync.len(), 1);
        bridge.on_rel_reset(1);
        assert!(bridge.lobby_status().mod_sync.is_empty(), "it may come back with other mods, or none");
        assert_eq!(told(), [(Some(1), 1)]);
    }
}
