use super::*;
use crate::owned_handles::HandleKind;
use crate::phase2d::{
    self, ActorAnchor, AttachmentExit, AttachmentPatch, AttachmentSpec, Phase2dCommand, Phase2dHost,
};

fn vector(v: Option<types::Vec3>) -> Result<Option<[f32; 3]>, types::Error> {
    let v = v.map(from_wit_vec3);
    if let Some(x) = v {
        phase2a::validate_vec3(x, "attachment vector").map_err(invalid_arg)?;
        if x.iter().any(|n| n.abs() > 100_000.) {
            return Err(invalid_arg("attachment vector too large".into()));
        }
    }
    Ok(v)
}

fn patch(p: attachments::Patch) -> Result<AttachmentPatch, types::Error> {
    if p.camera_smoothing
        .is_some_and(|s| !(0.0..=10.0).contains(&s))
    {
        return Err(invalid_arg("camera_smoothing must be 0..10 seconds".into()));
    }
    Ok(AttachmentPatch {
        local_offset: vector(p.local_offset)?,
        actor_offset: vector(p.actor_offset)?,
        exit_offset: vector(p.exit_offset)?,
        first_person: p.first_person,
        camera_smoothing: p.camera_smoothing,
        local_rot: p
            .local_rot
            .map(|q| phase2d::validate_quat(from_wit_quat(q), "local_rot"))
            .transpose()
            .map_err(invalid_arg)?,
    })
}

impl Data {
    fn attachment_host(
        &self,
        allocating: bool,
    ) -> Result<std::sync::Arc<dyn Phase2dHost>, types::Error> {
        self.v02_stage("attachments", "actors.attach", allocating)?;
        self.scope
            .state()
            .phase2d()
            .filter(|h| h.attachment_authority())
            .ok_or_else(|| gameplay::error(ErrorCode::Denied, "attachments require the world host"))
    }

    fn anchor_token(&self, raw: u64, kind: HandleKind) -> Result<HandleToken, types::Error> {
        let missing = || gameplay::error(ErrorCode::NotFound, format!("unknown {kind} handle"));
        let token = HandleToken::new(raw).ok_or_else(missing)?;
        self.scope
            .state()
            .handles()
            .get(&self.scope.owner, token, kind)
            .map_err(|_| missing())?;
        Ok(token)
    }
}

impl attachments::Host for Data {
    fn attach_actor(&mut self, request: attachments::Spec) -> Result<u64, types::Error> {
        let host = self.attachment_host(true)?;
        let owner = &self.scope.owner;
        let actor = request.actor;
        if actor == 0
            || !(0.0..=std::f32::consts::PI).contains(&request.yaw_limit)
            || !(0.0..=std::f32::consts::FRAC_PI_2).contains(&request.pitch_limit)
            || request
                .fall_speed
                .is_some_and(|v| !v.is_finite() || v <= 0.)
            || request.pose.as_ref().is_some_and(|s| s.len() > 128)
        {
            return Err(invalid_arg(
                "invalid actor, pose or attachment limits".into(),
            ));
        }
        let anchor = match request.target {
            attachments::Anchor::Rig(r) => {
                if r.bone
                    .as_ref()
                    .is_some_and(|s| s.is_empty() || s.len() > 128)
                {
                    return Err(invalid_arg("invalid bone".into()));
                }
                ActorAnchor::Rig(self.anchor_token(r.token, HandleKind::SkinnedRig)?, r.bone)
            }
            attachments::Anchor::Vehicle(v) => {
                let id = self.check_handle(v.vehicle, HandleKind::Vehicle)?;
                host.validate_mount(owner, id, v.seat, actor)
                    .map_err(invalid_arg)?;
                ActorAnchor::Vehicle(id, v.seat)
            }
            attachments::Anchor::Reference(id) if id != 0 && id != actor => {
                ActorAnchor::Reference(id)
            }
            _ => return Err(invalid_arg("invalid anchor reference".into())),
        };
        let spec = AttachmentSpec {
            actor,
            anchor,
            options: patch(request.options)?,
            carry_velocity: request.carry_velocity,
            gunner: request.gunner,
            yaw_limit: request.yaw_limit,
            pitch_limit: request.pitch_limit,
            pose: request.pose,
            fall_speed: request.fall_speed,
        };
        self.check_bounded_handle_quota(HandleKind::Attachment, 32, "attachments")?;
        let mut state = self.scope.state();
        let token = state
            .insert_handle(
                owner,
                OwnedResource::new(HandleKind::Attachment, 0),
                BTreeSet::new(),
            )
            .map_err(scope_err)?;
        state.record_phase2d_command(owner, Phase2dCommand::AttachActor { token, spec });
        Ok(token.get())
    }

    fn update_attachment(
        &mut self,
        token: u64,
        options: attachments::Patch,
    ) -> Result<(), types::Error> {
        self.attachment_host(true)?;
        let token = self.anchor_token(token, HandleKind::Attachment)?;
        let patch = patch(options)?;
        self.scope.state().record_phase2d_command(
            &self.scope.owner,
            Phase2dCommand::UpdateAttachment { token, patch },
        );
        Ok(())
    }

    fn detach_actor(
        &mut self,
        token: u64,
        options: attachments::ExitOptions,
    ) -> Result<Option<types::Vec3>, types::Error> {
        let host = self.attachment_host(false)?;
        let token = self.anchor_token(token, HandleKind::Attachment)?;
        let exit = AttachmentExit {
            exit_offset: vector(options.exit_offset)?,
            safe_drop: options.safe_drop,
            impulse: vector(options.impulse)?,
        };
        let owner = &self.scope.owner;
        let landing = host.attachment_exit(owner, token, exit);
        let mut state = self.scope.state();
        state.record_phase2d_command(owner, Phase2dCommand::DetachActor { token, exit });
        state
            .release_handle(owner, token, HandleKind::Attachment)
            .map_err(|e| invalid_arg(e.to_string()))?;
        Ok(landing.map(to_wit_vec3))
    }

    fn take_events(&mut self) -> Result<Vec<attachments::Transition>, types::Error> {
        Ok(self
            .attachment_host(false)?
            .take_attachment_events(&self.scope.owner)
            .into_iter()
            .map(|e| attachments::Transition {
                actor: e.actor,
                attached: e.attached,
                position: to_wit_vec3(e.position),
                reason: e.reason.into(),
                pose: e.pose,
            })
            .collect())
    }
}
