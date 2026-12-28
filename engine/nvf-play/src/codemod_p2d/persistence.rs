use super::*;

/// A co-op guest's own objects as they were when it became one. From then on the live ones
/// take the host's poses and looks, and its mods may let go of them.
pub(super) struct OwnObjects {
    /// Records no mod has claimed.
    pub saved: Vec<SavedCodemodVehicle>,
    pub bound: Vec<SavedCodemodVehicle>,
    /// Vehicles, whose trunks are read by [`Phase2dBridge::keep_own_trunks`], or when a save
    /// is made before that.
    pub live: Vec<LiveVehicle>,
}

/// All that `v`'s trunk holds, as a save keeps it; `None` when it cannot be read. The save
/// itself bounds the stacks.
pub(super) fn trunk_items(v: &LiveVehicle, sim: &crate::sim::SimState) -> Option<Vec<SavedVehicleTrunkItem>> {
    // Also of a vehicle that has no trunk any more: what was saved with it stays with it.
    if !v.trunk_initialized {
        return Some(v.restored_trunk_items.clone());
    }
    let id = existing_trunk(v, sim)?;
    // Those set aside first: a save that is too full cuts the end.
    let stacks = saved_stacks(sim.world.inspect_inventory(id).ok()?);
    Some(v.trunk_aside.iter().cloned().chain(stacks).collect())
}

/// Put a saved stack into the trunk `fid`.
pub(super) fn fill(sim: &mut crate::sim::SimState, fid: FormId, it: &SavedVehicleTrunkItem) -> Result<(), fnv_sim::world::SimError> {
    let count = i32::try_from(it.count).unwrap_or(i32::MAX);
    sim.world.add_item_extra(fid, FormId(it.item), count, trunk_extra(it)).map(|_| ())
}

pub(super) fn trunk_extra(it: &SavedVehicleTrunkItem) -> fnv_sim::inventory::Extra {
    fnv_sim::inventory::Extra {
        condition: it.condition.filter(|c| c.is_finite()), owner: it.owner.map(FormId),
        mods: it.mods, magazine: it.magazine, ..Default::default()
    }
}

/// Add `count` units of `item` to a trunk as it is saved.
pub(super) fn put_back(rows: &mut Vec<SavedVehicleTrunkItem>, item: u32, count: u32) {
    let plain = SavedVehicleTrunkItem { item, count, ..Default::default() };
    match rows.iter_mut().find(|r| **r == SavedVehicleTrunkItem { count: r.count, ..plain }) {
        Some(r) => r.count = r.count.saturating_add(count).min(i32::MAX as u32),
        None => rows.push(plain),
    }
}

pub(super) fn saved_stacks(inv: &fnv_sim::Inventory) -> Vec<SavedVehicleTrunkItem> {
    inv.groups()
        .filter(|(id, _, n)| id.0 != 0 && *n > 0)
        .map(|(id, e, n)| SavedVehicleTrunkItem {
            item: id.0, count: n as u32, condition: e.condition,
            owner: e.owner.map(|id| id.0), mods: e.mods, magazine: e.magazine,
        })
        .collect()
}

impl Phase2dBridge {
    /// Read the trunks of a co-op guest's own vehicles while they are there: before those of
    /// the vehicles its mods let go of are cleaned up.
    pub(super) fn keep_own_trunks(&self, sim: &crate::sim::SimState) {
        let mut st = self.lock();
        let mut lost = false;
        for v in st.own_at_join.iter_mut().flat_map(|own| &mut own.live) {
            if v.trunk_initialized {
                // Once: a trunk that cannot be read now never can be.
                let items = trunk_items(v, sim);
                lost |= items.is_none();
                let aside = std::mem::take(&mut v.trunk_aside);
                v.restored_trunk_items = items.unwrap_or(aside);
                v.trunk_initialized = false;
            }
        }
        for v in std::mem::take(&mut st.returning) {
            let items = trunk_items(&v, sim);
            lost |= items.is_none();
            st.saved_vehicles.push(objects::vehicle_snapshot(&v, items.unwrap_or_else(|| v.trunk_aside.clone())));
        }
        st.lost_trunk |= lost;
    }
}

impl OwnObjects {
    /// The mod and id of each persistent one.
    pub fn ids(&self) -> impl Iterator<Item = (&str, &str)> {
        self.saved.iter().chain(&self.bound)
            .filter_map(|s| Some((s.mod_id.as_str(), s.object.as_ref()?)))
            .chain(self.live.iter().filter_map(|v| Some((&*v.owner.mod_id, v.object.as_ref()?))))
            .map(|(mod_id, object)| (mod_id, object.persist_id.as_str()))
    }
}

impl Phase2dState {
    /// What this game would save now, but for the trunks' contents.
    pub(super) fn own_objects(&self) -> OwnObjects {
        OwnObjects {
            saved: self.saved_vehicles.clone(),
            bound: self.bindings.values().map(objects::Binding::save).collect(),
            live: self.vehicles.values().chain(&self.returning).cloned().collect(),
        }
    }

    /// Co-op guest: a mod let go of `b`, one of the guest's own; it is back among the saved
    /// ones, as it was when the guest joined.
    pub(super) fn put_back(&mut self, b: &objects::Binding) {
        let joined = self.own_at_join.as_ref().and_then(|own| own.bound.iter().find(|s| b.is(s)).cloned());
        self.saved_vehicles.push(joined.unwrap_or_else(|| b.save()));
    }

    /// Co-op is over and the host's objects are gone: the guest's `own` are as they were.
    pub(super) fn bring_back(&mut self, own: Option<OwnObjects>) {
        for (token, mut v) in std::mem::take(&mut self.local_objects) {
            if let Some(shown) = self.vehicles.get(&token) {
                // The props are handles of the mod's, which it made and let go of meanwhile.
                v.props = shown.props.clone();
                if v.damage.dents != shown.damage.dents {
                    v.damage.revision = shown.damage.revision.wrapping_add(1);
                }
            }
            self.vehicles.insert(token, v);
        }
        for saved in own.iter().flat_map(|own| &own.bound) {
            if let Some(b) = self.bindings.values_mut().find(|b| b.is(saved)) {
                if b.save() != *saved && b.reclaim(saved) {
                    b.replace = b.loaded;
                }
            }
        }
    }

    /// Co-op guest: whether the host has a vehicle `id` of this mod.
    pub(super) fn host_vehicle(&self, owner: &OwnerScope, id: &str) -> bool {
        self.vehicles.values().any(|v| &v.owner == owner && v.coop_net.is_some()
            && v.host_object.as_ref().is_some_and(|(key, _)| key == id))
    }

    /// Co-op guest: whether a mod of it holds a copy of the host's object `id`.
    fn holds_copy(&self, owner: &OwnerScope, id: &str) -> bool {
        self.guest_copies.iter().any(|token| {
            let b = self.bindings.get(token).map(|b| (&b.owner, &b.object));
            b.or_else(|| self.vehicles.get(token).and_then(|v| Some((&v.owner, v.object.as_ref()?))))
                .is_some_and(|(o, object)| o.mod_id == owner.mod_id && object.persist_id == id)
        })
    }

    pub(super) fn spawn_vehicle(
        &mut self,
        owner: OwnerScope,
        token: HandleToken,
        key: String,
        pose: ([f32; 3], [f32; 4]),
        object: Option<SavedObject>,
    ) {
        let mod_id = owner.mod_id.to_string();
        let Some(spec) = self.defs.get(&(mod_id.clone(), key.clone())).cloned() else {
            self.finished_handles.push((owner, token));
            return;
        };
        if self.coop_guest_mode {
            if let Some(o) = object.as_ref() {
                // Adopt the live proxy atomically, preserving physics, pose, seats and damage.
                let old = self.vehicles.values().find(|v| v.coop_proxy && v.owner == owner
                    && v.vehicle_key == key && v.host_object.as_ref().is_some_and(|(id,_)| id == &o.persist_id))
                    .map(|v| v.token);
                if let Some(mut v) = old.and_then(|t| self.vehicles.remove(&t)) {
                    v.token = token;
                    v.coop_proxy = false;
                    v.object = object;
                    self.phys_to_token.insert(v.phys_id, token);
                    self.guest_copies.insert(token);
                    self.vehicles.insert(token, v);
                } else {
                    self.finished_handles.push((owner, token));
                }
                return;
            }
        }
        let phys_id = self.alloc_phys_id();
        let trunk_base = spec.trunk_capacity.map(|_| self.alloc_trunk_id());
        let mut v = LiveVehicle::fresh(owner, token, phys_id, trunk_base, key, spec, pose);
        v.object = object;
        let saved_index = if let Some(object) = &v.object {
            self.saved_vehicles.iter().position(|saved| {
                saved.mod_id == mod_id
                    && saved.object.as_ref().is_some_and(|old| old.persist_id == object.persist_id)
            })
        } else {
            // Legacy records have no instance ID. A spawn at exactly a record's saved
            // pose takes that one; any other takes the first of its definition.
            let same = |saved: &SavedCodemodVehicle| {
                saved.mod_id == mod_id && saved.object.is_none() && saved.vehicle_key == v.vehicle_key
            };
            self.saved_vehicles
                .iter()
                .position(|saved| same(saved) && saved.pos.iter().zip(v.last_state.pos).all(|(a, b)| (a - b).abs() < 1.0))
                .or_else(|| self.saved_vehicles.iter().position(same))
        };
        let claimed = saved_index.is_some();
        if let Some(idx) = saved_index {
            v.claimed_save = true;
            let saved = self.saved_vehicles.remove(idx);
            v.power_limit = saved
                .power_limit
                .filter(|n| (0.0..=1.0).contains(n))
                .unwrap_or(1.0);
            v.object = saved.object;
            v.parked = v.object.as_ref().is_some_and(|o| o.held);
            v.last_state.pos = saved.pos;
            v.last_state.rot = saved.rot;
            v.restored_trunk_items = saved.trunk_items;
            if let Some(kind) = saved.owner_kind {
                v.vehicle_owner =
                    crate::vehicle_custom::VehicleOwner::parse(&kind, saved.owner_id.unwrap_or(0));
            }
            v.engine_stage = saved
                .engine_stage
                .min(crate::vehicle_custom::ENGINE_STAGE_MAX);
            v.armor_tier = saved.armor_tier.min(crate::vehicle_custom::ARMOR_TIER_MAX);
            v.storage_tier = saved
                .storage_tier
                .min(crate::vehicle_custom::STORAGE_TIER_MAX);
            v.tuning_dirty = v.engine_stage > 0 || v.armor_tier > 0;
            if saved.bobblehead {
                v.bobble_asset = Some("assets/meshes/bobble_ranger.glb".to_owned());
                v.bobble_marker = Some("dash_bobble".to_owned());
            }
            v.damage = damage_from_saved(&saved.dents);
            if let Some(rgb) = saved.paint_rgb {
                if (crate::vehicle_custom::PAINT_STAGE_MIN..=crate::vehicle_custom::PAINT_STAGE_MAX)
                    .contains(&saved.paint_stage)
                {
                    v.paint = Some(crate::vehicle_custom::VehiclePaintSpec::new(
                        rgb,
                        saved.paint_stage,
                        saved.paint_material.as_deref(),
                        saved.paint_dir.as_deref(),
                    ));
                }
            }
        }
        if self.coop_guest_mode && claimed {
            // One of its own, which may stand for a vehicle of the host's from here on.
            self.local_objects.insert(token, v.clone());
        }
        self.phys_to_token.insert(phys_id, token);
        self.vehicles.insert(token, v);
    }

    /// Whether a mod may make the object `id`. A co-op guest's own do not count: its mods make
    /// copies of the host's.
    pub(super) fn check_spawn(&self, owner: &OwnerScope, id: &str) -> Result<(), String> {
        if self.coop_guest_mode {
            return if self.holds_copy(owner, id) {
                Err("duplicate persist_id".into())
            } else if !self.guest_data.contains_key(&(owner.mod_id.to_string(), id.to_owned())) && !self.host_vehicle(owner, id) {
                Err("no host object to mirror".into())
            } else if self.guest_copies.len() >= fnv_save::MAX_CODEMOD_SAVED_VEHICLES {
                Err("persistent object limit reached".into())
            } else {
                Ok(())
            };
        }
        if self
            .bindings
            .values()
            .any(|b| b.owner.mod_id == owner.mod_id && b.object.persist_id == id)
            || self.vehicles.values().chain(&self.returning).any(|v| {
                v.owner.mod_id == owner.mod_id
                    && v.object.as_ref().is_some_and(|o| o.persist_id == id)
            })
        {
            return Err("duplicate persist_id".into());
        }
        let claimed = self
            .vehicles
            .values()
            .chain(&self.returning)
            .filter(|v| v.object.is_some())
            .count();
        let others = self
            .saved_vehicles
            .iter()
            .filter(|s| {
                s.object
                    .as_ref()
                    .is_some_and(|o| s.mod_id != owner.mod_id.as_ref() || o.persist_id != id)
            })
            .count();
        if self.bindings.len() + claimed + others >= fnv_save::MAX_CODEMOD_SAVED_VEHICLES {
            return Err("persistent object save limit reached".into());
        }
        Ok(())
    }

    pub(super) fn reconcile_objects(
        &mut self,
        space: SavedObjectSpace,
        ready: impl Fn([f32; 3]) -> bool,
    ) -> Vec<(OwnerScope, ObjectStreamed)> {
        let mut transitions = Vec::new();
        self.stream_bindings(space, &ready);
        if self.coop_guest_mode {
            return transitions;
        }
        for v in self.vehicles.values_mut() {
            let Some(o) = &mut v.object else { continue };
            let home = *o.space.get_or_insert(space);
            let held = o.held;
            let parked =
                (held || (v.away.is_none() && !v.resident(home, space, &ready)))
                    && v.seats.iter().all(Option::is_none);
            if parked {
                v.pending_forces.clear();
                v.pending_torques.clear();
                v.controls = VehicleControls::default();
                v.remote_controls = None;
            }
            if parked == v.parked {
                continue;
            }
            v.parked = parked;
            if let Some(id) = v.body.filter(|_| parked) {
                for j in self.joints.values_mut() {
                    if j.body == Some(id) && j.touches(v.token) {
                        self.pending_despawn_joints.push((id, j.token));
                        j.body = None;
                    }
                }
                self.pending_despawn_phys.push((id, v.token, v.phys_id));
                v.body = None;
                v.last_state.linear_vel = [0.0; 3];
                v.last_state.angular_vel = [0.0; 3];
                v.last_state.speed_kmh = 0.0;
            }
            let Some(object) = &v.object else { continue };
            transitions.push((
                v.owner.clone(),
                ObjectStreamed {
                    persist_id: object.persist_id.clone(),
                    kind: fnv_codemod::owned_handles::HandleKind::Vehicle,
                    token: v.token,
                    loaded: !parked,
                },
            ));
        }
        transitions
    }
}
