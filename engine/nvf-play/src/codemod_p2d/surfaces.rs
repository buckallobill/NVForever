//! Surface states of code mod objects (`fnv_codemod::surface`): which persistent object is
//! behind which handle, what the renderer reads, and what a save and co-op take.

use super::*;
use fnv_codemod::surface::store::Place;
use fnv_codemod::surface::{
    Dirty, SpaceHit, SpaceRequest, SurfaceChange, SurfaceError, SurfaceErrorKind, SurfaceKey, SurfaceOp, SurfaceState,
    SurfaceTarget, WipeSpec,
};
use fnv_save::{SavedSurface, SavedSurfaceTarget, SurfacesSection, MAX_SAVED_SURFACES};
use std::collections::BTreeSet;

/// Bytes of all states in one save [design: a wiped object is a few KB, a scrubbed one at most
/// 256 KB, and a save should not grow by more than it was].
const MAX_SAVED_BYTES: usize = 4 * 1024 * 1024;

/// What the renderer needs of the surface states; cheap to clone.
#[derive(Resource, Clone)]
pub struct SurfaceBridge(Phase2dBridge);

impl From<Phase2dBridge> for SurfaceBridge {
    fn from(bridge: Phase2dBridge) -> Self {
        Self(bridge)
    }
}

impl SurfaceBridge {
    /// Whether any object has a state or lost one just now.
    pub fn active(&self) -> bool {
        self.0.surfaces_active()
    }

    pub fn state(&self, token: HandleToken) -> Option<Arc<SurfaceState>> {
        let st = self.0.lock();
        st.surfaces.get(&st.surface_place(token)).cloned()
    }

    /// What changed since the last call, once per handle.
    pub fn take_changes(&self) -> Vec<SurfaceChange> {
        self.0.with_surfaces(|st| st.surfaces.take_changes())
    }

    /// World points to turn into the model's rest space.
    pub fn take_space_requests(&self) -> Vec<SpaceRequest> {
        self.0.with_surfaces(|st| st.surfaces.take_requests())
    }

    /// The place of one of them, or why it is not on the model.
    pub fn answer_space(&self, id: u64, hit: Result<SpaceHit, String>) {
        self.0.with_surfaces(|st| st.surfaces.answer(id, hit));
    }
}

fn object_key(mod_id: &str, id: &str) -> SurfaceKey {
    SurfaceKey::Object(mod_id.to_owned(), id.to_owned())
}

impl Phase2dState {
    /// The persistent object `token` is; on a guest, the host's that it shows.
    fn surface_key(&self, token: HandleToken) -> Option<SurfaceKey> {
        if let Some(b) = self.bindings.get(&token) {
            let shown = !self.coop_guest_mode || self.guest_copies.contains(&token);
            return shown.then(|| object_key(&b.owner.mod_id, &b.object.persist_id));
        }
        let v = self.vehicles.get(&token)?;
        let id = if self.coop_guest_mode {
            &v.host_object.as_ref().filter(|_| v.coop_net.is_some())?.0
        } else {
            &v.object.as_ref()?.persist_id
        };
        Some(object_key(&v.owner.mod_id, id))
    }

    fn surface_place(&self, token: HandleToken) -> Place {
        self.surfaces.place(token, self.surface_key(token))
    }

    /// Every persistent object of this game, drawn or parked, its mod loaded or not.
    fn surface_objects(&self) -> BTreeSet<SurfaceKey> {
        self.bindings.values().map(|b| object_key(&b.owner.mod_id, &b.object.persist_id))
            .chain(self.vehicles.values().chain(&self.returning)
                .filter_map(|v| Some(object_key(&v.owner.mod_id, &v.object.as_ref()?.persist_id))))
            .chain(self.saved_vehicles.iter().filter_map(|s| Some(object_key(&s.mod_id, &s.object.as_ref()?.persist_id))))
            .collect()
    }

    fn knows_object(&self, key: &SurfaceKey) -> bool {
        if !self.coop_guest_mode {
            return self.surface_objects().contains(key);
        }
        let SurfaceKey::Object(mod_id, id) = key else { return false };
        self.surfaces.get(&Place::Key(key.clone())).is_some()
            || self.guest_data.contains_key(&(mod_id.clone(), id.clone()))
            || self.vehicles.keys().any(|&t| self.surface_key(t).as_ref() == Some(key))
    }

    /// Where a call on `target` goes. `spawning`: the same call sequence makes the object.
    fn surface_target(&self, owner: &OwnerScope, target: &SurfaceTarget, spawning: bool) -> Result<Place, SurfaceError> {
        match target {
            SurfaceTarget::Handle(token) => Ok(self.surface_place(*token)),
            SurfaceTarget::Persist(id) => {
                let key = object_key(&owner.mod_id, id);
                if spawning || self.knows_object(&key) {
                    Ok(Place::Key(key))
                } else {
                    Err(SurfaceError::new(SurfaceErrorKind::NotFound, format!("no persistent object '{id}'")))
                }
            }
            SurfaceTarget::Reference(_) | SurfaceTarget::Item(_) => {
                Err(SurfaceError::new(SurfaceErrorKind::Unavailable, "surfaces of placed objects and items are not there yet"))
            }
        }
    }

    pub(super) fn apply_surface(&mut self, owner: &OwnerScope, target: &SurfaceTarget, op: SurfaceOp) {
        match self.surface_target(owner, target, false) {
            Ok(place) => self.surfaces.write(owner, place, op),
            Err(e) => warn!("codemod[{}]: a surface write was dropped: {e}", owner.mod_id),
        }
    }

    pub(super) fn link_surfaces(&mut self) {
        let links = self.bindings.keys().chain(self.vehicles.keys())
            .filter_map(|&token| Some((token, self.surface_key(token)?)))
            .collect();
        let alive = if self.coop_guest_mode { BTreeSet::new() } else { self.surface_objects() };
        self.surfaces.set_links(links, &alive);
    }
}

impl Phase2dBridge {
    pub fn surfaces_active(&self) -> bool {
        self.inner.active.load(std::sync::atomic::Ordering::Acquire) & 8 != 0
    }

    /// Whether the persistent objects of this game are the host's.
    pub(crate) fn shows_host(&self) -> bool {
        self.lock().coop_guest_mode
    }

    pub(super) fn with_surfaces<R>(&self, f: impl FnOnce(&mut Phase2dState) -> R) -> R {
        let mut st = self.lock();
        let out = f(&mut st);
        self.publish_activity(&st);
        out
    }

    pub(super) fn check_surface_op(&self, owner: &OwnerScope, target: &SurfaceTarget, spawning: bool, staged: &[SurfaceOp], op: &SurfaceOp) -> Result<Option<u32>, SurfaceError> {
        self.with_surfaces(|st| {
            let place = st.surface_target(owner, target, spawning)?;
            if matches!(op, SurfaceOp::Mirror(_)) {
                let SurfaceTarget::Handle(token) = target else {
                    return Err("only a handle can show another object".to_string().into());
                };
                if st.surface_key(*token).is_some() {
                    return Err("a persistent object shows its own surface".to_string().into());
                }
            }
            st.surfaces.check(owner, &place, staged, op)
        })
    }

    pub(super) fn read_surface(&self, owner: &OwnerScope, target: &SurfaceTarget) -> Result<Option<Arc<SurfaceState>>, SurfaceError> {
        let st = self.lock();
        let place = st.surface_target(owner, target, false)?;
        Ok(st.surfaces.get(&place).cloned())
    }

    // ---- Saves -------------------------------------------------------------------------

    /// The states of this game's own persistent objects; on a guest, never the host's.
    pub fn build_surfaces_section(&self) -> Option<SurfacesSection> {
        if !self.surfaces_active() {
            return None;
        }
        let st = self.lock();
        let objects: BTreeSet<_> = if st.coop_guest_mode {
            st.own_at_join.as_ref()?.ids().map(|(mod_id, id)| object_key(mod_id, id)).collect()
        } else {
            st.surface_objects()
        };
        let (mut surfaces, mut bytes, mut left_out) = (Vec::new(), 0, 0);
        for (key, state) in st.surfaces.own().iter().filter(|(key, s)| !s.is_empty() && objects.contains(*key)) {
            let SurfaceKey::Object(mod_id, persist_id) = key else { continue };
            let state = state.pack();
            if surfaces.len() == MAX_SAVED_SURFACES || bytes + state.len() > MAX_SAVED_BYTES {
                left_out += 1;
                continue;
            }
            bytes += state.len();
            let target = SavedSurfaceTarget::Object { mod_id: mod_id.clone(), persist_id: persist_id.clone() };
            surfaces.push(SavedSurface { target, state });
        }
        if left_out > 0 {
            warn!("codemod[surface]: {left_out} objects' looks do not fit in the save");
        }
        (!surfaces.is_empty()).then_some(SurfacesSection { version: SurfacesSection::CURRENT_VERSION, surfaces })
    }

    /// After [`Self::restore_from_save`], whose objects these belong to.
    pub fn restore_surfaces(&self, section: Option<SurfacesSection>) {
        let mut states = BTreeMap::new();
        for saved in section.map(|s| s.surfaces).unwrap_or_default() {
            let SavedSurfaceTarget::Object { mod_id, persist_id } = saved.target else {
                warn!("codemod[surface]: a saved look of a kind this version does not know was dropped");
                continue;
            };
            match SurfaceState::unpack(&saved.state) {
                Ok(state) => drop(states.insert(SurfaceKey::Object(mod_id, persist_id), Arc::new(state))),
                Err(e) => warn!("codemod[surface]: the saved look of {mod_id}:{persist_id} was dropped: {e}"),
            }
        }
        self.with_surfaces(|st| st.surfaces.restore(states));
    }

    // ---- Co-op -------------------------------------------------------------------------

    /// The host's states of persistent objects.
    pub(crate) fn host_surfaces(&self) -> BTreeMap<SurfaceKey, Arc<SurfaceState>> {
        if self.surfaces_active() { self.lock().surfaces.own().clone() } else { BTreeMap::new() }
    }

    /// Host: do a guest's wipe, if the object is within `reach` of `feet`.
    pub(crate) fn wipe_for_guest(&self, key: SurfaceKey, wipe: WipeSpec, feet: [f32; 3], reach: f32) -> bool {
        self.with_surfaces(|st| {
            let SurfaceKey::Object(mod_id, id) = &key else { return false };
            let own = |o: &OwnerScope, object: &SavedObject| o.mod_id.as_ref() == mod_id && object.persist_id == *id;
            let pos = st.bindings.values().find(|b| b.loaded && own(&b.owner, &b.object)).map(|b| b.spec.pose().0)
                .or_else(|| st.vehicles.values()
                    .find(|v| !v.parked && v.object.as_ref().is_some_and(|o| own(&v.owner, o)))
                    .map(|v| v.last_state.pos));
            pos.is_some_and(|p| Vec3::from_array(p).distance_squared(Vec3::from_array(feet)) <= reach * reach)
                && st.surfaces.wipe_for_guest(key, wipe)
        })
    }

    pub(crate) fn receive_surface(&self, key: SurfaceKey, state: Option<Arc<SurfaceState>>, dirty: Dirty) {
        self.with_surfaces(|st| st.surfaces.receive(key, state, dirty));
    }

    pub(crate) fn take_surface_asks(&self) -> Vec<(SurfaceKey, WipeSpec)> {
        if self.surfaces_active() { self.with_surfaces(|st| st.surfaces.take_asks()) } else { Vec::new() }
    }
}

/// After the objects of this frame stand: which handle shows which state.
pub(super) fn link(bridge: Option<Res<Phase2dBridge>>) {
    if let Some(bridge) = bridge.filter(|b| b.surfaces_active()) {
        bridge.with_surfaces(Phase2dState::link_surfaces);
    }
}
