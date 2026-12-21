use super::*;
use crate::phase2d::{validate_object, ObjectTarget, Phase2dCommand, Phase2dHost};

impl Data {
    pub(super) fn stage_vehicle_spawn(
        &self,
        vehicle_key: String,
        pos: types::Vec3,
        rot: vehicles::Quat,
        object: Option<(String, Option<String>)>,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.v02_stage("vehicles", "vehicles.control", true)?;
        crate::phase2d::validate_key(&vehicle_key, "vehicle-key").map_err(invalid_arg)?;
        let pos = from_wit_vec3(pos);
        phase2a::validate_vec3(pos, "pos").map_err(invalid_arg)?;
        let rot = crate::phase2d::validate_quat(from_wit_quat(rot), "rot").map_err(invalid_arg)?;
        let owner = &self.scope.owner;
        let (token, handle) = self.mint_bounded_handle(
            owned_handles::HandleKind::Vehicle,
            0,
            crate::phase2d::MAX_VEHICLES_PER_MOD,
            "vehicles",
        )?;
        let command = match object {
            Some((persist_id, data)) => Phase2dCommand::SpawnPersistentVehicle {
                token,
                vehicle_key,
                pos,
                rot,
                persist_id,
                data,
            },
            None => Phase2dCommand::SpawnVehicle {
                token,
                vehicle_key,
                pos,
                rot,
            },
        };
        self.scope.state().record_phase2d_command(owner, command);
        Ok(handle)
    }

    fn objects_host(&self) -> Result<std::sync::Arc<dyn Phase2dHost>, types::Error> {
        let permission = ["vehicles.control", "vfx.draw", "content.define", "anim.rig"]
            .into_iter()
            .find(|p| self.check_permission(p).is_ok())
            .ok_or_else(|| gameplay::error(ErrorCode::Denied, "object capability required"))?;
        self.v02_stage("objects", permission, false)?;
        self.scope
            .state()
            .phase2d()
            .ok_or_else(|| invalid_arg("objects unavailable".into()))
    }

    fn hold_object(
        &self,
        handle: modifier_types::OwnedHandle,
        held: bool,
    ) -> Result<(), types::Error> {
        let host = self.objects_host()?;
        let token = self.check_handle(handle, handle.kind.into())?;
        let owner = &self.scope.owner;
        host.validate_object_write(owner, ObjectTarget::Handle(token))
            .map_err(p2b_host_err)?;
        self.scope
            .state()
            .record_phase2d_command(owner, Phase2dCommand::HoldObject { token, held });
        Ok(())
    }
}

impl Data {
    fn mount_token(
        &self,
        h: modifier_types::OwnedHandle,
        write: bool,
    ) -> Result<owned_handles::HandleToken, types::Error> {
        use owned_handles::HandleKind;
        let kind = h.kind.into();
        match kind {
            HandleKind::Vehicle => self.v02_stage("vehicles", "vehicles.control", write)?,
            HandleKind::SkinnedRig => self.v03_stage("anim-ik", "anim.rig", write)?,
            _ => return Err(invalid_arg("expected vehicle or skinned rig".into())),
        }
        self.check_handle(h, kind)
    }
}

impl objects::Host for Data {
    fn set_door_travel(
        &mut self,
        h: modifier_types::OwnedHandle,
        p: objects::DoorPolicy,
    ) -> Result<(), types::Error> {
        let token = self.mount_token(h, true)?;
        if !p.reach.is_finite() || p.reach <= 0.0 {
            return Err(invalid_arg("positive finite reach required".into()));
        }
        self.scope.state().record_phase2d_command(
            &self.scope.owner,
            Phase2dCommand::DoorPolicy {
                token,
                enabled: p.enabled,
                reach: p.reach,
            },
        );
        Ok(())
    }
    fn get_door_travel(
        &mut self,
        h: modifier_types::OwnedHandle,
    ) -> Result<objects::DoorPolicy, types::Error> {
        let token = self.mount_token(h, false)?;
        let pending = self
            .scope
            .state()
            .pending_door_policy(&self.scope.owner, token);
        let (enabled, reach) = match pending {
            Some(policy) => policy,
            None => self.objects_host()?.door_policy(token),
        };
        Ok(objects::DoorPolicy { enabled, reach })
    }
    fn set_rider(
        &mut self,
        h: modifier_types::OwnedHandle,
        actor: u32,
        offset: Option<types::Vec3>,
    ) -> Result<(), types::Error> {
        let token = self.mount_token(h, true)?;
        phase2b::validate_ref_id(actor, "actor").map_err(invalid_arg)?;
        let offset = offset.map(from_wit_vec3);
        if let Some(o) = offset {
            phase2a::validate_vec3(o, "seat_offset").map_err(invalid_arg)?;
        }
        self.scope.state().record_phase2d_command(
            &self.scope.owner,
            Phase2dCommand::Rider {
                token,
                actor,
                offset,
            },
        );
        Ok(())
    }
    fn spawn(
        &mut self,
        spec: objects::ObjectSpec,
        persist_id: String,
        data: Option<String>,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        use crate::phase2d::ObjectSpec;
        use objects::ObjectSpec as W;
        use owned_handles::HandleKind;
        let owner = &self.scope.owner;
        let host = self.objects_host()?;
        validate_object(&persist_id, data.as_deref()).map_err(invalid_arg)?;
        if self.scope.state().pending_object(owner, &persist_id) {
            return Err(invalid_arg("duplicate persist_id".into()));
        }
        host.validate_object_spawn(owner, &persist_id)
            .map_err(p2b_host_err)?;
        let kind = match &spec {
            W::Vehicle(_) => "vehicle",
            W::Mesh(_) => "mesh",
            W::WorldRef(_) => "world_ref",
            W::SkinnedRig(_) => "skinned_rig",
        };
        if host
            .object_kind(owner, &persist_id)
            .is_some_and(|old| old != kind)
        {
            return Err(invalid_arg("persist_id belongs to a different kind".into()));
        }
        let (token, spec) = match spec {
            W::Vehicle(v) => {
                return self.stage_vehicle_spawn(v.key, v.pos, v.rot, Some((persist_id, data)))
            }
            W::SkinnedRig(r) => {
                self.v03_stage("anim-ik", "anim.rig", true)?;
                let spec =
                    crate::phase3e::validate_skinned_rig_spec(&crate::phase3e::SkinnedRigSpec {
                        asset_path: r.asset_path,
                        pos: from_wit_vec3(r.pos),
                        rot: from_wit_quat(r.rot),
                        scale: r.scale,
                        initial_clip: r.initial_clip,
                        looping: r.looping,
                        speed: r.speed,
                    })
                    .map_err(invalid_arg)?;
                (self.mint_rig()?, ObjectSpec::Rig(spec))
            }
            W::Mesh(m) => {
                self.v02_stage("vfx-render", "vfx.draw", true)?;
                let spec = from_wit_mesh_spec(m);
                phase2a::validate_mesh_instance_spec(&spec).map_err(invalid_arg)?;
                (
                    self.mint_handle(HandleKind::MeshInstance)?.0,
                    ObjectSpec::Mesh(spec),
                )
            }
            W::WorldRef(r) => {
                self.v02_stage("content", "content.define", true)?;
                let spec = phase2c::SpawnRefSpec {
                    base: r.base,
                    cell: r.cell,
                    position: from_wit_vec3(r.position),
                    rotation: from_wit_vec3(r.rotation),
                    scale: r.scale,
                };
                phase2c::validate_spawn_ref_spec(&spec).map_err(invalid_arg)?;
                self.check_bounded_handle_quota(
                    HandleKind::WorldReference,
                    256,
                    "content world-reference",
                )?;
                let alias = self
                    .phase2c_host()
                    .ok_or_else(|| invalid_arg("content unavailable".into()))?
                    .allocate_world_ref(spec.base)
                    .map_err(p2b_host_err)?;
                (
                    self.mint_bounded_handle(
                        HandleKind::WorldReference,
                        u64::from(alias),
                        256,
                        "content world-reference",
                    )?
                    .0,
                    ObjectSpec::WorldRef { alias, spec },
                )
            }
        };
        let kind = spec.handle_kind().into();
        self.scope.state().record_phase2d_command(
            owner,
            Phase2dCommand::BindObject {
                token,
                persist_id,
                data,
                spec,
            },
        );
        Ok(modifier_types::OwnedHandle {
            token: token.get(),
            kind,
        })
    }

    fn set_definition(
        &mut self,
        persist_id: String,
        asset_path: String,
    ) -> Result<(), types::Error> {
        self.v03_stage("anim-ik", "anim.rig", true)?;
        phase2a::validate_asset_path(&asset_path, &[".glb", ".gltf"], false, "asset-path")
            .map_err(invalid_arg)?;
        let owner = &self.scope.owner;
        let host = self.objects_host()?;
        host.validate_object_write(owner, ObjectTarget::Id(&persist_id))
            .map_err(p2b_host_err)?;
        if host.object_kind(owner, &persist_id) != Some("skinned_rig") {
            return Err(invalid_arg("expected a persistent skinned rig".into()));
        }
        self.scope.state().record_phase2d_command(
            owner,
            Phase2dCommand::SetObjectDefinition {
                persist_id,
                asset_path,
            },
        );
        Ok(())
    }

    fn spawn_vehicle(
        &mut self,
        vehicle_key: String,
        pos: types::Vec3,
        rot: vehicles::Quat,
        persist_id: String,
        data: Option<String>,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.spawn(
            objects::ObjectSpec::Vehicle(objects::VehicleSpec {
                key: vehicle_key,
                pos,
                rot,
            }),
            persist_id,
            data,
        )
    }

    fn park(&mut self, handle: modifier_types::OwnedHandle) -> Result<(), types::Error> {
        self.hold_object(handle, true)
    }

    fn restore(&mut self, handle: modifier_types::OwnedHandle) -> Result<(), types::Error> {
        self.hold_object(handle, false)
    }

    fn get_data(&mut self, id: String) -> Result<Option<String>, types::Error> {
        let host = self.objects_host()?;
        validate_object(&id, None).map_err(invalid_arg)?;
        Ok(host.object_data(&self.scope.owner, &id))
    }

    fn set_data(&mut self, persist_id: String, data: String) -> Result<(), types::Error> {
        let host = self.objects_host()?;
        validate_object(&persist_id, Some(&data)).map_err(invalid_arg)?;
        let owner = &self.scope.owner;
        host.validate_object_write(owner, ObjectTarget::Id(&persist_id))
            .map_err(p2b_host_err)?;
        self.scope
            .state()
            .record_phase2d_command(owner, Phase2dCommand::SetObjectData { persist_id, data });
        Ok(())
    }

    fn list_parked(&mut self) -> Result<Vec<objects::ParkedObject>, types::Error> {
        Ok(self
            .objects_host()?
            .parked_objects(&self.scope.owner)
            .into_iter()
            .map(|o| objects::ParkedObject {
                persist_id: o.persist_id,
                kind: o.kind.into(),
                scale: o.scale,
                definition: o.definition,
                pos: to_wit_vec3(o.pos),
                rot: to_wit_quat(o.rot),
            })
            .collect())
    }

    fn take_events(&mut self) -> Result<Vec<objects::ObjectStreamed>, types::Error> {
        Ok(self
            .objects_host()?
            .take_object_events(&self.scope.owner)
            .into_iter()
            .map(|e| objects::ObjectStreamed {
                persist_id: e.persist_id,
                loaded: e.loaded,
                handle: modifier_types::OwnedHandle {
                    token: e.token.get(),
                    kind: e.kind.into(),
                },
            })
            .collect())
    }
}
