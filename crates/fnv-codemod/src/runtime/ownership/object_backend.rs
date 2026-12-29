use super::*;
use crate::phase2d::{ObjectBackend, ObjectSpec, StreamAction};

pub(in crate::runtime) struct StreamBackend(
    pub(in crate::runtime) std::sync::Weak<Mutex<ScopeState>>,
);

impl ObjectBackend for StreamBackend {
    fn move_rig(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        pos: [f32; 3],
        rot: [f32; 4],
        scale: f32,
    ) -> bool {
        let Some(scope) = self.0.upgrade() else {
            return false;
        };
        let Ok(state) = scope.try_lock() else {
            return false;
        };
        if state.handles.get(owner, token, HandleKind::SkinnedRig).is_err() {
            return false;
        }
        if let Some(scene) = state.phase3b() {
            scene.direct_transform(owner, token);
        }
        let Some(host) = &state.phase3e else {
            return false;
        };
        host.apply_actions(&[Phase3eAction::Command {
            owner: owner.clone(),
            command: Phase3eCommand::SetRigTransform {
                token,
                pos,
                rot,
                scale,
            },
        }]);
        true
    }
    fn stream(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        spec: &ObjectSpec,
        action: StreamAction,
    ) -> Option<HandleToken> {
        // Guest commits lock the scope before the bridge. Never wait in reverse order.
        let load = action != StreamAction::Park;
        let scope = self.0.upgrade()?;
        let mut state = scope.try_lock().ok()?;
        if state.open.contains_key(owner) {
            return None;
        }
        let resource = state
            .handles
            .get(owner, token, spec.handle_kind())
            .ok()?
            .resource;
        let release = || ScopeEvent::HandlesReleased {
            owner: owner.clone(),
            released: vec![(token, resource)],
        };
        match spec {
            ObjectSpec::Rig(spec) => {
                let host = state.phase3e.clone()?;
                if !load {
                    host.apply_actions(&[Phase3eAction::Scope(release())]);
                } else {
                    let token = if action == StreamAction::Restore {
                        state.handles.renew_rig(owner, token)?
                    } else {
                        token
                    };
                    host.apply_actions(&[Phase3eAction::Command {
                        owner: owner.clone(),
                        command: Phase3eCommand::SpawnSkinnedRig {
                            token,
                            spec: spec.clone(),
                            nif: None,
                        },
                    }]);
                    return Some(token);
                }
            }
            ObjectSpec::Mesh(spec) => {
                state.phase2a.as_ref()?.apply_action(if load {
                    Phase2aAction::Command(Phase2aCommand::SpawnMeshInstance {
                        owner: owner.clone(),
                        token,
                        spec: spec.clone(),
                    })
                } else {
                    Phase2aAction::Scope(release())
                });
            }
            ObjectSpec::WorldRef { alias, spec } => {
                state.phase2c.as_ref()?.apply_actions(&[if load {
                    Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                        owner: owner.clone(),
                        token,
                        ref_id: *alias,
                        spec: *spec,
                    })
                } else {
                    Phase2cAction::Scope(release())
                }]);
            }
        }
        Some(token)
    }
}
