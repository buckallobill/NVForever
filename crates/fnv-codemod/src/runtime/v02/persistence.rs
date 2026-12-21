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
        if let Some((id, data)) = &object {
            validate_object(id, data.as_deref()).map_err(invalid_arg)?;
            if self.scope.state().pending_object(owner, id) {
                return Err(invalid_arg("duplicate persist_id".into()));
            }
            self.objects_host()?
                .validate_object_spawn(owner, id)
                .map_err(p2b_host_err)?;
        }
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
        self.v02_stage("objects", "vehicles.control", false)?;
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
        let token = self.check_handle(handle, owned_handles::HandleKind::Vehicle)?;
        let owner = &self.scope.owner;
        host.validate_object_write(owner, ObjectTarget::Handle(token))
            .map_err(p2b_host_err)?;
        self.scope
            .state()
            .record_phase2d_command(owner, Phase2dCommand::HoldObject { token, held });
        Ok(())
    }
}

impl objects::Host for Data {
    fn spawn_vehicle(
        &mut self,
        vehicle_key: String,
        pos: types::Vec3,
        rot: vehicles::Quat,
        persist_id: String,
        data: Option<String>,
    ) -> Result<modifier_types::OwnedHandle, types::Error> {
        self.stage_vehicle_spawn(vehicle_key, pos, rot, Some((persist_id, data)))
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
                    kind: modifier_types::HandleKind::Vehicle,
                },
            })
            .collect())
    }
}
