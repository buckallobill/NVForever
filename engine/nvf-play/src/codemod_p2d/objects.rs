//! Persistent bindings for non-physics objects. Only committed handles enter this table.
use super::*;
use fnv_save::SavedObjectKind as Kind;

pub(super) struct Binding {
    pub gameplay_owner: crate::vehicle_custom::VehicleOwner,
    pub owner: OwnerScope,
    pub object: SavedObject,
    pub spec: ObjectSpec,
    pub loaded: bool,
    pub announced: bool,
    pub replace: bool,
    pub restore_values: bool,
}

pub(super) trait Adapter {
    fn pose(&self) -> ([f32; 3], [f32; 4]);
    fn kind(&self) -> Kind;
    fn resident(
        &self,
        home: SavedObjectSpace,
        space: SavedObjectSpace,
        ready: &impl Fn([f32; 3]) -> bool,
    ) -> bool {
        home == space && ready(self.pose().0)
    }
    fn capture(&self, owner: &OwnerScope, object: &SavedObject) -> SavedCodemodVehicle {
        let (pos, rot) = self.pose();
        let mut object = object.clone();
        object.kind = self.kind();
        SavedCodemodVehicle {
            vehicle_key: kind_name(&object.kind).into(),
            object: Some(object),
            mod_id: owner.mod_id.to_string(),
            pos,
            rot,
            ..Default::default()
        }
    }
}

impl Adapter for LiveVehicle {
    fn pose(&self) -> ([f32; 3], [f32; 4]) {
        (self.last_state.pos, self.last_state.rot)
    }
    fn kind(&self) -> Kind {
        Kind::Vehicle
    }
    fn capture(&self, _: &OwnerScope, _: &SavedObject) -> SavedCodemodVehicle {
        vehicle_snapshot(self, self.restored_trunk_items.clone())
    }
}

impl Adapter for fnv_codemod::phase3e::SkinnedRigSpec {
    fn pose(&self) -> ([f32; 3], [f32; 4]) {
        (self.pos, self.rot)
    }
    fn kind(&self) -> Kind {
        Kind::SkinnedRig {
            asset_path: self.asset_path.clone(),
            scale: self.scale,
        }
    }
}
impl Adapter for fnv_codemod::phase2a::MeshInstanceSpec {
    fn pose(&self) -> ([f32; 3], [f32; 4]) {
        (self.transform.translation, self.transform.rotation)
    }
    fn kind(&self) -> Kind {
        Kind::Mesh {
            asset: self.asset.clone(),
            scale: self.transform.scale,
        }
    }
}
impl Adapter for fnv_codemod::phase2c::SpawnRefSpec {
    fn pose(&self) -> ([f32; 3], [f32; 4]) {
        let [x, y, z] = self.rotation;
        (
            self.position,
            Quat::from_euler(EulerRot::XYZ, x, y, z).to_array(),
        )
    }
    fn kind(&self) -> Kind {
        Kind::WorldRef {
            base: self.base,
            cell: self.cell,
            rotation: self.rotation,
            scale: self.scale,
        }
    }
}

pub(super) fn kind_name(kind: &Kind) -> &'static str {
    match kind {
        Kind::Vehicle => "vehicle",
        Kind::WorldRef { .. } => "world_ref",
        Kind::Mesh { .. } => "mesh",
        Kind::SkinnedRig { .. } => "skinned_rig",
    }
}

pub(super) fn parked(s: &SavedCodemodVehicle) -> Option<ParkedObject> {
    let o = s.object.as_ref()?;
    let (definition, scale) = match &o.kind {
        Kind::Vehicle => (s.vehicle_key.clone(), 1.0),
        Kind::SkinnedRig { asset_path, scale } => (asset_path.clone(), *scale),
        Kind::Mesh { asset, scale } => (asset.clone(), *scale),
        Kind::WorldRef { base, scale, .. } => (base.to_string(), *scale),
    };
    Some(ParkedObject {
        kind: kind_name(&o.kind),
        definition,
        scale,
        pos: s.pos,
        rot: s.rot,
        persist_id: o.persist_id.clone(),
    })
}

impl Adapter for ObjectSpec {
    fn pose(&self) -> ([f32; 3], [f32; 4]) {
        match self {
            Self::Rig(s) => s.pose(),
            Self::Mesh(s) => s.pose(),
            Self::WorldRef { spec, .. } => spec.pose(),
        }
    }
    fn kind(&self) -> Kind {
        match self {
            Self::Rig(s) => s.kind(),
            Self::Mesh(s) => s.kind(),
            Self::WorldRef { spec, .. } => spec.kind(),
        }
    }
}

impl Binding {
    /// Whether `saved` is this object's record.
    pub fn is(&self, saved: &SavedCodemodVehicle) -> bool {
        saved.mod_id == self.owner.mod_id.as_ref()
            && saved.object.as_ref().is_some_and(|o| o.persist_id == self.object.persist_id)
    }

    pub fn save(&self) -> SavedCodemodVehicle {
        let mut saved = self.spec.capture(&self.owner, &self.object);
        if self.gameplay_owner != crate::vehicle_custom::VehicleOwner::None {
            let (kind, id) = self.gameplay_owner.as_parts();
            saved.owner_kind = Some(kind.into());
            saved.owner_id = Some(id);
        }
        saved
    }

    pub(super) fn reclaim(&mut self, saved: &SavedCodemodVehicle) -> bool {
        let Some(o) = &saved.object else { return false };
        let valid = match (&mut self.spec, &o.kind) {
            (ObjectSpec::Rig(r), Kind::SkinnedRig { asset_path, scale }) => {
                r.pos = saved.pos;
                r.rot = saved.rot;
                r.scale = *scale;
                r.asset_path.clone_from(asset_path);
                fnv_codemod::phase3e::validate_skinned_rig_spec(r).is_ok()
            }
            (ObjectSpec::Mesh(m), Kind::Mesh { asset, scale }) => {
                m.transform.translation = saved.pos;
                m.transform.rotation = saved.rot;
                m.transform.scale = *scale;
                m.asset.clone_from(asset);
                fnv_codemod::phase2a::validate_mesh_instance_spec(m).is_ok()
            }
            (
                ObjectSpec::WorldRef { spec, .. },
                Kind::WorldRef {
                    base,
                    cell,
                    rotation,
                    scale,
                },
            ) => {
                spec.position = saved.pos;
                spec.rotation = *rotation;
                spec.scale = *scale;
                spec.base = *base;
                spec.cell = *cell;
                fnv_codemod::phase2c::validate_spawn_ref_spec(spec).is_ok()
            }
            _ => false,
        };
        if valid {
            self.gameplay_owner = saved.owner_kind.as_deref().map_or_else(Default::default, |k|
                crate::vehicle_custom::VehicleOwner::parse(k, saved.owner_id.unwrap_or(0)));
            self.object = o.clone();
        }
        valid
    }
}

impl Phase2dBridge {
    /// Read the saved switch for a named vehicle or ride mesh on the authority.
    pub fn object_headlight_mode(&self, token: HandleToken) -> Option<u8> {
        let st = self.lock();
        if st.coop_guest_mode {
            return None;
        }
        st.vehicles.get(&token).and_then(|v| v.object.as_ref())
            .or_else(|| st.bindings.get(&token).map(|b| &b.object))
            .map(|o| o.headlight_mode)
    }

    /// Record only a switch setting, without the frame's brake/reverse lamps.
    pub fn set_object_headlight_mode(&self, token: HandleToken, mode: u8) {
        let mut st = self.lock();
        if st.coop_guest_mode || mode > 2 {
            return;
        }
        if let Some(object) = st.vehicles.get_mut(&token).and_then(|v| v.object.as_mut()) {
            object.headlight_mode = mode;
        } else if let Some(binding) = st.bindings.get_mut(&token) {
            binding.object.headlight_mode = mode;
        }
    }

    pub(crate) fn coop_object_owners(&self) -> BTreeMap<(String, String), crate::vehicle_custom::VehicleOwner> {
        let st = self.lock();
        st.bindings.values().filter(|b| b.gameplay_owner != crate::vehicle_custom::VehicleOwner::None)
            .map(|b| ((b.owner.mod_id.to_string(), b.object.persist_id.clone()), b.gameplay_owner)).collect()
    }

    pub(crate) fn receive_object_owner(&self, mod_id: String, id: String, owner: crate::vehicle_custom::VehicleOwner) {
        let mut st = self.lock();
        if !st.coop_guest_mode { return; }
        let key = (mod_id, id);
        if owner == crate::vehicle_custom::VehicleOwner::None {
            st.guest_owners.remove(&key);
        } else if st.guest_owners.len() < fnv_save::MAX_CODEMOD_SAVED_VEHICLES || st.guest_owners.contains_key(&key) {
            st.guest_owners.insert(key, owner);
        }
    }

    pub(crate) fn coop_object_data(&self) -> BTreeMap<(String, String), String> {
        let st = self.lock();
        if st.coop_guest_mode { return BTreeMap::new(); }
        st.bindings
            .values()
            .filter(|b| b.loaded)
            .filter_map(|b| {
                let text = b.object.data.as_ref().filter(|s| s.len() <= 256)?;
                Some((
                    (b.owner.mod_id.to_string(), b.object.persist_id.clone()),
                    text.clone(),
                ))
            })
            .collect()
    }

    pub(crate) fn receive_object_data(&self, mod_id: String, id: String, data: Option<String>) {
        let mut st = self.lock();
        if !st.coop_guest_mode {
            return;
        }
        let key = (mod_id, id);
        if let Some(text) = data {
            if text.len() <= 256
                && (st.guest_data.len() < fnv_save::MAX_CODEMOD_SAVED_VEHICLES
                    || st.guest_data.contains_key(&key))
            {
                st.guest_data.insert(key, text);
            }
        } else {
            st.guest_data.remove(&key);
        }
    }
}

impl Phase2dState {
    pub(super) fn bind(
        &mut self,
        owner: OwnerScope,
        token: HandleToken,
        persist_id: String,
        data: Option<String>,
        spec: ObjectSpec,
    ) {
        if self.check_spawn(&owner, &persist_id).is_err()
            || fnv_codemod::phase2d::validate_object(&persist_id, data.as_deref()).is_err()
            || (self.coop_guest_mode && (!matches!(&spec, ObjectSpec::Mesh(_))
                || !self.guest_data.contains_key(&(owner.mod_id.to_string(), persist_id.clone()))))
        {
            self.finished_handles.push((owner, token));
            return;
        }
        let object = SavedObject {
            kind: spec.kind(),
            actor_values: BTreeMap::new(),
            persist_id,
            data,
            headlight_mode: 0,
            held: false,
            space: None,
        };
        let mut b = Binding {
            gameplay_owner: Default::default(),
            owner,
            object,
            spec,
            loaded: false,
            announced: false,
            replace: false,
            restore_values: false,
        };
        if self.coop_guest_mode {
            self.guest_copies.insert(token);
            self.bindings.insert(token, b);
            return;
        }
        if let Some(i) = self.saved_vehicles.iter().position(|s| {
            s.mod_id == b.owner.mod_id.as_ref()
                && s.object
                    .as_ref()
                    .is_some_and(|o| o.persist_id == b.object.persist_id)
        }) {
            if !b.reclaim(&self.saved_vehicles[i]) {
                self.finished_handles.push((b.owner, token));
                return;
            }
            self.saved_vehicles.remove(i);
        }
        self.bindings.insert(token, b);
    }

    pub(super) fn stream_bindings(
        &mut self,
        space: SavedObjectSpace,
        ready: &impl Fn([f32; 3]) -> bool,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let mut changes = Vec::new();
        for (&token, b) in &mut self.bindings {
            if self.doors.frozen(token) { continue; }
            // A guest's own object is out of the host's world, but for a rig the player rides.
            let own = self.coop_guest_mode && !self.guest_copies.contains(&token);
            let home = if own { b.object.space.unwrap_or(space) } else { *b.object.space.get_or_insert(space) };
            // The seat channel needs a local root before it can assign a guest passenger.
            let guest_mount = match &b.spec {
                ObjectSpec::Rig(_) => self.doors.local_rider(token),
                ObjectSpec::Mesh(_) => !own && self.doors.policy(token).0
                    && self.guest_data.contains_key(&(b.owner.mod_id.to_string(), b.object.persist_id.clone())),
                ObjectSpec::WorldRef { .. } => false,
            };
            // A guest's copy of the host's mount is posed by the host and has no collider of its
            // own: it is drawn wherever its rider is, with or without physics loaded there. With
            // no rider it goes as any object does, or one whose removal was missed would stay.
            let resident = match self.guest_positions.get(&token) {
                Some(&(pos, ridden)) => home == space && (ridden || ready(pos)),
                None => b.spec.resident(home, space, ready),
            };
            let wanted = (!self.coop_guest_mode || guest_mount) && !b.object.held && resident;
            let mut next = token;
            if b.loaded && (!wanted || b.replace) {
                if backend
                    .stream(&b.owner, token, &b.spec, StreamAction::Park)
                    .is_none()
                {
                    continue;
                }
                b.loaded = false;
            } else if !b.loaded && wanted {
                let action = if b.announced {
                    StreamAction::Restore
                } else {
                    StreamAction::Spawn
                };
                let Some(new) = backend.stream(&b.owner, token, &b.spec, action) else {
                    continue;
                };
                next = new;
                b.loaded = true;
                b.restore_values = !b.object.actor_values.is_empty();
                b.replace = false;
            } else if b.announced {
                continue;
            }
            b.announced = true;
            changes.push((
                token,
                b.owner.clone(),
                ObjectStreamed {
                    kind: b.spec.handle_kind(),
                    persist_id: b.object.persist_id.clone(),
                    token: next,
                    loaded: b.loaded,
                },
            ));
        }
        for (old, owner, event) in changes {
            if let Some(mount) = self.guest_positions.remove(&old) {
                self.guest_positions.insert(event.token, mount);
            }
            if self.guest_copies.remove(&old) { self.guest_copies.insert(event.token); }
            if old != event.token {
                if let Some(binding) = self.bindings.remove(&old) {
                    self.doors.renew(old,event.token);
                    for body in Arc::make_mut(&mut self.body_props).values_mut().filter(|body| body.parent == old) {
                        body.parent = event.token;
                    }
                    self.bindings.insert(event.token, binding);
                }
            }
            if self.object_events.len() >= 512 {
                self.object_events.pop_front();
            }
            self.object_events.push_back((owner, event));
        }
    }

    pub(super) fn retire_bindings(&mut self, owner: &OwnerScope, reload: bool) {
        self.object_events.retain(|(o, _)| o != owner);
        let gone: Vec<HandleToken> = self.bindings.iter().filter(|(_, b)| &b.owner == owner).map(|(&t, _)| t).collect();
        for token in gone {
            let Some(b) = self.bindings.remove(&token) else { continue };
            self.guest_positions.remove(&token);
            let copy = self.guest_copies.remove(&token);
            if self.coop_guest_mode {
                if !copy {
                    self.put_back(&b);
                }
            } else if reload {
                self.saved_vehicles.push(b.save());
            }
        }
        if reload && !self.coop_guest_mode {
            let loaded: std::collections::BTreeSet<_> = self.vehicles.values()
                .filter(|v| &v.owner == owner && v.object.is_none() && !v.coop_proxy && !v.restored_trunk_items.is_empty())
                .map(|v| v.vehicle_key.as_str()).collect();
            for v in self.vehicles.values().filter(|v| &v.owner == owner) {
                if let Some(object) = &v.object {
                    self.saved_vehicles.push(v.capture(owner, object));
                } else if !v.coop_proxy && (v.claimed_save && v.trunk_base.is_some() || loaded.contains(v.vehicle_key.as_str())) {
                    // No id: the next one of its kind takes it back, as after a load. An empty one goes
                    // along if another has cargo, or it would take that one's: they claim in order.
                    self.saved_vehicles.push(vehicle_snapshot(v, v.restored_trunk_items.clone()));
                }
            }
        }
    }
}

pub(super) fn vehicle_snapshot(
    v: &LiveVehicle,
    trunk_items: Vec<SavedVehicleTrunkItem>,
) -> SavedCodemodVehicle {
    let (owner_kind, owner_id) = match v.vehicle_owner {
        crate::vehicle_custom::VehicleOwner::None => (None, None),
        other => {
            let (k, id) = other.as_parts();
            (Some(k.to_owned()), (id != 0).then_some(id))
        }
    };
    SavedCodemodVehicle {
        object: v.object.clone(),
        mod_id: v.owner.mod_id.to_string(),
        vehicle_key: v.vehicle_key.clone(),
        pos: v.last_state.pos,
        rot: v.last_state.rot,
        trunk_items,
        owner_kind,
        owner_id,
        power_limit: (v.power_limit != 1.0).then_some(v.power_limit),
        engine_stage: v.engine_stage,
        bobblehead: v.bobble_asset.is_some(),
        armor_tier: v.armor_tier,
        storage_tier: v.storage_tier,
        paint_rgb: v.paint.as_ref().map(|p| p.rgb),
        paint_stage: v.paint.as_ref().map_or(0, |p| p.stage),
        paint_material: v.paint.as_ref().map(|p| p.material.clone()),
        paint_dir: v.paint.as_ref().map(|p| p.dir.clone()),
        dents: saved_dents(&v.damage),
    }
}
