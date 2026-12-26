//! Resolved rig snapshots on the reliable seat stream. Guest inputs use tags
//! 1..3 and 5. The host seat guard rejects this tag and guests require sender 0.
use super::*;
use crate::vehicle_replica::VehicleReplica;
use fnv_phys::rig_collision::{Geometry, Primitive};
use nvf_play::codemod_p2a::fnv_codemod::{
    phase2d::MAX_RIG_SHAPES, phase3e::MAX_GLOBAL_SKINNED_RIGS,
};
use nvf_play::coop_tables::{R, W};

pub(super) use nvf_play::coop_vehicle_seats::RIG_COLLISION as TAG;

#[derive(Default)]
pub(super) struct SyncState {
    space: u32,
    applied: bool,
    sent: BTreeSet<u32>,
    remote: BTreeMap<u32, Replica>,
}

#[derive(Default)]
struct Replica {
    at: f64,
    parts: Vec<(Primitive, VehicleReplica)>,
}

fn encode(space: u32, id: u32, parts: &[Primitive], peers: &HashMap<u8, u32>) -> Vec<u8> {
    let mut w = W::default();
    w.u8(TAG).u32(space).u32(id).u8(parts.len() as u8);
    let Some(first) = parts.first() else {
        return w.0;
    };
    w.u8(u8::from(first.actors) | (u8::from(first.world) << 1))
        .u8(first.ignore.len() as u8);
    for &actor in first.ignore.iter() {
        let peer = if actor == PLAYER_REF {
            0
        } else {
            peers
                .iter()
                .find_map(|(&pid, &form)| (actor == form).then_some(pid))
                .unwrap_or(u8::MAX)
        };
        w.u8(peer).u32(actor);
    }
    for p in parts {
        for x in p.pos.into_iter().chain(p.rot) {
            w.f32(x);
        }
        match p.geometry {
            Geometry::Sphere(r) => {
                w.u8(0).f32(r);
            }
            Geometry::Capsule(r, h) => {
                w.u8(1).f32(r).f32(h);
            }
            Geometry::Box([x, y, z]) => {
                w.u8(2).f32(x).f32(y).f32(z);
            }
        }
    }
    w.0
}

fn length(r: &mut R<'_>) -> Option<f32> {
    let v = r.f32()?;
    (0.01..=4096.).contains(&v).then_some(v)
}

fn decode(
    space: u32,
    blob: &[u8],
    local: u8,
    peers: &HashMap<u8, u32>,
) -> Option<(u32, Vec<Primitive>)> {
    let mut r = R(blob);
    if r.u8()? != TAG {
        return None;
    }
    let packet_space = r.u32()?;
    let id = r.u32()?;
    if id == 0 { return None; }
    if packet_space != space {
        return Some((id, vec![]));
    }
    let count = r.u8()? as usize;
    if count == 0 {
        return r.done().then_some((id, vec![]));
    }
    let mask = r.u8()?;
    let n = r.u8()?;
    if count > MAX_RIG_SHAPES || !(1..=3).contains(&mask) || n > 64 {
        return None;
    }
    let mut ids = vec![];
    for _ in 0..n {
        let peer = r.u8()?;
        let actor = r.u32()?;
        ids.push(match peer {
            u8::MAX if actor != PLAYER_REF && actor != 0 => actor,
            u8::MAX => return None,
            p if p == local => PLAYER_REF,
            p => peers
                .get(&p)
                .copied()
                .unwrap_or(nvf_play::coop_downed::PUPPET_BASE + u32::from(p)),
        });
    }
    let ignore: Arc<[u32]> = ids.into();
    let mut parts = vec![];
    for _ in 0..count {
        let pos = [r.f32()?, r.f32()?, r.f32()?];
        let q = Quat::from_xyzw(r.f32()?, r.f32()?, r.f32()?, r.f32()?);
        if pos.iter().any(|v| !v.is_finite() || v.abs() > 2_000_000.) || !(0.5..=1.5).contains(&q.length_squared()) {
            return None;
        }
        let geometry = match r.u8()? {
            0 => Geometry::Sphere(length(&mut r)?),
            1 => Geometry::Capsule(length(&mut r)?, length(&mut r)?),
            2 => Geometry::Box([length(&mut r)?, length(&mut r)?, length(&mut r)?]),
            _ => return None,
        };
        parts.push(Primitive {
            rig: id,
            geometry,
            pos,
            rot: q.normalize().to_array(),
            actors: mask & 1 != 0,
            world: mask & 2 != 0,
            ignore: ignore.clone(),
        });
    }
    r.done().then_some((id, parts))
}

impl SyncState {
    pub(super) fn has_sent(&self) -> bool { !self.sent.is_empty() }
    pub(super) fn needs_sync(&self) -> bool { self.applied || !self.remote.is_empty() }

    pub(super) fn reset(&mut self) {
        self.remote.clear();
        self.sent.clear();
    }

    // Guest physics must work even without a local mod host or animation plugin.
    pub(super) fn apply_remote(&mut self, world: &mut PassengerWorldParams, now: f64) {
        let Some(phys) = world.phys.as_deref_mut() else { return };
        self.set_space(world.rig_location.as_deref().map_or(0, |l| l.interior.unwrap_or(l.world)));
        let samples = self.frame(now);
        self.applied = !samples.is_empty();
        phys.world.sync_rig_colliders(samples.into_iter().map(|mut part| {
            if part.ignore.contains(&PLAYER_REF) {
                for actor in Arc::make_mut(&mut part.ignore) {
                    if *actor == PLAYER_REF { *actor = 0; }
                }
            }
            part
        }));
    }
    pub(super) fn set_space(&mut self, space: u32) {
        if self.space != space {
            self.remote.clear();
            self.space = space;
        }
    }
    pub(super) fn send(
        &mut self,
        bridge: Option<&Phase2dBridge>,
        tables: &mut Tables,
        peers: &HashMap<u8, u32>,
    ) {
        let mut stale = std::mem::take(&mut self.sent);
        for (id, parts) in bridge.filter(|b| b.colliders_active()).map(Phase2dBridge::rig_snapshots).unwrap_or_default() {
            stale.remove(&id);
            self.sent.insert(id);
            tables.send(
                game::EVERYONE,
                game::VEHICLE_SEATS,
                encode(self.space, id, &parts, peers),
            );
        }
        for id in stale {
            tables.send(
                game::EVERYONE,
                game::VEHICLE_SEATS,
                encode(self.space, id, &[], peers),
            );
        }
    }
    pub(super) fn receive(&mut self, blob: &[u8], now: f64, local: u8, peers: &HashMap<u8, u32>) {
        let Some((id, parts)) = decode(self.space, blob, local, peers) else {
            return;
        };
        if parts.is_empty() {
            self.remote.remove(&id);
            return;
        }
        if self.remote.len() >= MAX_GLOBAL_SKINNED_RIGS && !self.remote.contains_key(&id) {
            return;
        }
        let rig = self.remote.entry(id).or_default();
        rig.at = now;
        rig.parts.truncate(parts.len());
        for (i, p) in parts.into_iter().enumerate() {
            if i == rig.parts.len() {
                rig.parts.push((p.clone(), Default::default()));
            }
            let (prev, history) = &mut rig.parts[i];
            if prev.geometry != p.geometry {
                *history = Default::default();
            }
            history.push(now, p.pos, p.rot, 0.);
            *prev = p;
        }
    }
    pub(super) fn frame(&mut self, now: f64) -> Vec<Primitive> {
        self.remote.retain(|_, rig| now - rig.at < 1.);
        self.remote
            .values()
            .flat_map(|rig| &rig.parts)
            .filter_map(|(p, h)| {
                let sample = h.sample(now)?;
                Some(Primitive {
                    pos: sample.pos.to_array(),
                    rot: sample.rot.to_array(),
                    ..p.clone()
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rig_collision_wire_bounds_mapping_and_cleanup() {
        let mut ids = vec![PLAYER_REF, 77];
        ids.resize(64, 123);
        let p = Primitive {
            rig: 9,
            geometry: Geometry::Box([1., 2., 3.]),
            pos: [4., 5., 6.],
            rot: Quat::IDENTITY.to_array(),
            actors: true,
            world: true,
            ignore: ids.into(),
        };
        let blob = encode(0, 9, &vec![p; MAX_RIG_SHAPES], &HashMap::from([(2, 77)]));
        assert!(blob.len() <= nvf_coop::action::BLOB_MAX);
        assert!(SeatWireMsg::decode(&blob).is_none());
        let peers = HashMap::from([(0, 88)]);
        assert!(decode(0, &blob[0..blob.len() - 1], 2, &peers).is_none());
        let mut state = SyncState::default();
        state.receive(&blob, 1., 2, &peers);
        let frame = state.frame(1.);
        assert!(decode(1, &blob, 2, &peers).unwrap().1.is_empty());
        assert_eq!(frame.len(), MAX_RIG_SHAPES);
        assert!(frame.iter().all(|p| p.rig == 9));
        assert_eq!(&frame[0].ignore[..2], &[88, PLAYER_REF]);
        state.receive(&encode(0, 9, &[], &peers), 1.1, 2, &peers);
        assert!(state.frame(1.1).is_empty());
        state.receive(&blob, 2., 2, &peers);
        assert!(state.frame(3.1).is_empty());
    }
}
