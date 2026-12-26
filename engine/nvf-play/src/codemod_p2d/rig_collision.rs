//! One complete set of resolved shapes per owned rig. The wire ID is independent
//! of handle tokens and is stable through edits.
use super::*;
use fnv_codemod::phase2d::{RigColliders, RigGeometry, MAX_RIG_SHAPES, MAX_SOLID_RIGS};
use fnv_phys::rig_collision::{Geometry, Primitive};

struct Entry {
    owner: OwnerScope,
    wire: u32,
    spec: RigColliders,
    frame: Vec<Primitive>,
}

#[derive(Default)]
pub(super) struct Registry {
    next: u32,
    local: BTreeMap<HandleToken, Entry>,
}

impl Registry {
    pub(super) fn active(&self) -> bool {
        !self.local.is_empty()
    }
    pub(super) fn tokens(&self, owner: &OwnerScope) -> Vec<HandleToken> {
        self.local
            .iter()
            .filter_map(|(&id, e)| (e.owner.mod_id == owner.mod_id).then_some(id))
            .collect()
    }
    pub(super) fn edit(
        &mut self,
        owner: OwnerScope,
        token: HandleToken,
        spec: Option<RigColliders>,
    ) {
        if self.local.get(&token).is_some_and(|e| e.owner != owner) {
            return;
        }
        let Some(spec) = spec else {
            self.release(token);
            return;
        };
        if !(1..=MAX_RIG_SHAPES).contains(&spec.shapes.len()) || spec.ignore.len() > 32 {
            return;
        }
        if let Some(e) = self.local.get_mut(&token) {
            e.spec = spec;
            e.frame.clear();
            return;
        }
        if self.tokens(&owner).len() >= MAX_SOLID_RIGS {
            return;
        }
        self.next = self.next.wrapping_add(1).max(1);
        self.local.insert(
            token,
            Entry {
                owner,
                wire: self.next,
                spec,
                frame: Vec::new(),
            },
        );
    }
    pub(super) fn release(&mut self, id: HandleToken) {
        self.local.remove(&id);
    }
    pub(super) fn retire(&mut self, owner: &OwnerScope) {
        self.local.retain(|_, e| &e.owner != owner);
    }
    pub(super) fn sample(
        &mut self,
        owner: &OwnerScope,
        token: HandleToken,
        seats: &attachments::Seats,
        pose: &mut impl FnMut(Option<&str>) -> Option<([f32; 3], [f32; 4])>,
    ) -> bool {
        let Some(e) = self.local.get_mut(&token).filter(|e| &e.owner == owner) else {
            return false;
        };
        let ignore: Arc<[u32]> = e
            .spec
            .ignore
            .iter()
            .copied()
            .chain(seats.rig_riders(token))
            .collect();
        e.frame.clear();
        for s in &e.spec.shapes {
            let Some((p, r)) = pose(s.bone.as_deref()) else {
                continue;
            };
            let q = Quat::from_array(r);
            let pos = Vec3::from_array(p) + q * Vec3::from_array(s.offset);
            let rot = (q * Quat::from_array(s.rot)).normalize();
            if !pos.is_finite() || !rot.is_finite() {
                continue;
            }
            let geometry = match s.geometry {
                RigGeometry::Sphere(r) => Geometry::Sphere(r),
                RigGeometry::Box(v) => Geometry::Box(v),
                RigGeometry::Capsule(r, h) => Geometry::Capsule(r, h),
            };
            e.frame.push(Primitive {
                rig: e.wire,
                pos: pos.to_array(),
                rot: rot.to_array(),
                geometry,
                ignore: ignore.clone(),
                actors: e.spec.actors,
                world: e.spec.world,
            });
        }
        !e.frame.is_empty()
    }
}

impl Phase2dBridge {
    pub fn begin_rig_frame(&self) {
        let mut st = self.lock();
        let st = &mut *st;
        for e in st.rig_collision.local.values_mut().chain(st.local_rig_collision.local.values_mut()) {
            e.frame.clear();
        }
    }

    pub fn rig_snapshots(&self) -> BTreeMap<u32, Vec<Primitive>> {
        let st = self.lock();
        st.rig_collision
            .local
            .values()
            .filter(|e| !e.frame.is_empty())
            .map(|e| (e.wire, e.frame.clone()))
            .collect()
    }

    /// The rigs only the own player bumps into, each kept whole; not one the player rides.
    pub fn sync_local_rig_colliders(&self, world: &mut fnv_phys::PhysWorld) {
        let st = self.lock();
        let rigs = st.local_rig_collision.local.values()
            .filter(|e| e.frame.first().is_some_and(|s| !s.ignore.contains(&PLAYER_REF)))
            .map(|e| (e.wire, e.frame.as_slice()));
        world.sync_local_rig_colliders(rigs);
    }

    pub fn sync_rig_colliders(&self, world: &mut fnv_phys::PhysWorld) {
        let st = self.lock();
        if st.coop_guest_mode { return; }
        let samples: Vec<_> = st.rig_collision.local.values()
            .flat_map(|e| e.frame.iter().cloned()).collect();
        drop(st);
        // The player controller has physics ID zero. Preserve FormIDs on the wire.
        world.sync_rig_colliders(samples.into_iter().map(|mut s| {
            if s.ignore.contains(&PLAYER_REF) {
                for id in Arc::make_mut(&mut s.ignore) {
                    if *id == PLAYER_REF {
                        *id = 0;
                    }
                }
            }
            s
        }));
    }
}
