//! Gameplay instance only. Scope commit delivers writes to the play thread.
use super::{denied, failed, from_vec3, invalid_arg, moving_spaces as api, to_vec3, types, Data, HandleKind, HandleToken};
use crate::phase2d::{Phase2dCommand, SpaceBox, SpaceEdit};

fn bounded(v: types::Vec3, limit: f32) -> Result<[f32; 3], types::Error> {
    let p = from_vec3(v);
    if p.iter().all(|x| x.abs() <= limit) { Ok(p) } else { Err(invalid_arg("invalid space vector")) }
}

impl Data {
    fn walk_rig(&self, raw: u64) -> Result<HandleToken, types::Error> {
        self.v04_claim_stage("moving-spaces", "world.walk")?;
        self.check_permission("anim.rig")?;
        let token = HandleToken::new(raw).ok_or_else(|| invalid_arg("invalid rig"))?;
        let state = self.scope.state();
        if state.phase2d().is_none() { return Err(failed("space bridge unavailable")); }
        state.handles().get(&self.scope.owner, token, HandleKind::SkinnedRig)
            .map_err(|_| denied("need an owned skinned rig"))?;
        Ok(token)
    }

    fn walk_edit(&self, token: HandleToken, edit: SpaceEdit) {
        self.scope.state().record_phase2d_command(&self.scope.owner, Phase2dCommand::Space { token, edit });
    }
}

impl api::Host for Data {
    fn draw_walker(&mut self, rig: u64, peer: u8, ticket: u32, pose: Option<api::WalkerPose>) -> Result<(), types::Error> {
        let token = self.walk_rig(rig)?;
        self.check_permission("net.sync")?;
        if peer == u8::MAX || ticket == 0 {
            return Err(invalid_arg("expected peer 0..254 and nonzero boarding ticket"));
        }
        let pose = match pose {
            Some(p) if p.yaw.abs() <= 100. => Some(crate::phase2d::WalkerPose {
                feet: bounded(p.feet, 8192.)?, yaw: p.yaw, grounded: p.grounded, crouched: p.crouched,
            }),
            Some(_) => return Err(invalid_arg("invalid walker heading")),
            None => None,
        };
        self.walk_edit(token, SpaceEdit::Draw { peer, ticket, pose });
        Ok(())
    }

    fn enter_space(&mut self, rig: u64, boxes: Vec<api::Solid>, feet: types::Vec3, yaw: f32) -> Result<(), types::Error> {
        let token = self.walk_rig(rig)?;
        if !(1..=48).contains(&boxes.len()) || !yaw.is_finite() || yaw.abs() > 100.0 {
            return Err(invalid_arg("expected 1..48 boxes and finite heading"));
        }
        let mut parts = Vec::with_capacity(boxes.len());
        for b in boxes {
            let half = bounded(b.half, 4096.)?;
            if half.iter().any(|&x| x < 0.1) || b.gate > 8 { return Err(invalid_arg("bad space box")); }
            parts.push(SpaceBox { center: bounded(b.center, 4096.)?, half, gate: b.gate });
        }
        self.walk_edit(token, SpaceEdit::Enter(parts, bounded(feet, 4096.)?, yaw));
        Ok(())
    }

    fn drive_space(&mut self, rig: u64, velocity: types::Vec3, omega: types::Vec3, closed: u8) -> Result<(), types::Error> {
        let token = self.walk_rig(rig)?;
        self.walk_edit(token, SpaceEdit::Drive(bounded(velocity, 5000.)?, bounded(omega, 10.)?, closed));
        Ok(())
    }

    fn leave_space(&mut self, rig: u64, outside: Option<types::Vec3>, airborne: bool) -> Result<(), types::Error> {
        let token = self.walk_rig(rig)?;
        self.walk_edit(token, SpaceEdit::Leave(outside.map(|p| bounded(p, 4096.)).transpose()?, airborne));
        Ok(())
    }

    fn space_state(&mut self, rig: u64) -> Result<Option<api::Walker>, types::Error> {
        let token = self.walk_rig(rig)?;
        let bridge = self.scope.state().phase2d().ok_or_else(|| failed("space bridge unavailable"))?;
        Ok(bridge.space_state(&self.scope.owner, token).map(|w| api::Walker {
            feet: to_vec3(w.feet), yaw: w.yaw, grounded: w.grounded, crouched: w.crouched, closed: w.closed,
        }))
    }
}
