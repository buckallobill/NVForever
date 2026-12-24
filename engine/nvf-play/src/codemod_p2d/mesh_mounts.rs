//! Host mirror of live mesh seats. Only the engine that actually released a
//! seat may mark its unmount forced. A queued request alone never does so.
use super::{OwnerScope, Phase2dBridge};
use fnv_codemod::phase2d::{MeshMount, MountEvent};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Default)]
pub(super) struct Seats {
    pub live: BTreeMap<u32, (OwnerScope, MeshMount)>,
    pub events: BTreeMap<OwnerScope, VecDeque<MountEvent>>,
    pub pending: BTreeSet<(u32, u32)>,
}

impl Seats {
    pub fn release(&mut self, token: fnv_codemod::owned_handles::HandleToken) {
        let actors: Vec<_> = self.live.iter()
            .filter_map(|(&actor, (_, m))| (m.token == token).then_some(actor))
            .collect();
        for actor in actors {
            if let Some((owner, m)) = self.live.remove(&actor) {
                self.pending.remove(&(actor, m.generation));
                self.emit(owner, m, false, false);
            }
        }
    }

    pub fn retire(&mut self, owner: &OwnerScope) {
        self.events.remove(owner);
        self.live.retain(|_, (scope, _)| scope != owner);
        self.pending.retain(|(actor, _)| self.live.contains_key(actor));
    }

    fn emit(&mut self, owner: OwnerScope, mount: MeshMount, mounted: bool, forced: bool) {
        let queue = self.events.entry(owner).or_default();
        if queue.len() >= 256 {
            queue.pop_front();
        }
        queue.push_back(MountEvent { mount, mounted, forced });
    }
}

impl Phase2dBridge {
    pub(crate) fn sync_mesh_mounts(&self, current: BTreeMap<u32, (OwnerScope, MeshMount)>) {
        let mut st = self.lock();
        if st.coop_guest_mode {
            return;
        }
        let seats = &mut st.mesh;
        let old = std::mem::replace(&mut seats.live, current);
        for (&actor, (owner, m)) in &old {
            if seats.live.get(&actor).is_none_or(|(_, now)| now.generation != m.generation || now.token != m.token) {
                seats.pending.remove(&(actor, m.generation));
                seats.emit(owner.clone(), m.clone(), false, false);
            }
        }
        let added: Vec<_> = seats.live.iter().filter_map(|(actor, (owner, m))| {
            if old.get(actor).is_some_and(|(_, prev)| prev.generation == m.generation && prev.token == m.token) {
                return None;
            }
            Some((owner.clone(), m.clone()))
        }).collect();
        for (owner, m) in added {
            seats.emit(owner, m, true, false);
        }
    }

    pub(crate) fn blocks_actor_motion(&self, actor: u32) -> bool {
        let st = self.lock();
        st.doors.rider_frozen(actor) || st.mesh.live.contains_key(&actor)
    }

    /// Called with the actual live seat identity, immediately before removing it.
    pub fn mesh_exit_requested(&self, actor: u32, raw: u64, generation: u32) -> bool {
        let st = self.lock();
        !st.coop_guest_mode && st.mesh.pending.contains(&(actor, generation))
            && st.mesh.live.get(&actor).is_some_and(|(_, m)| m.generation == generation && m.token.get() == raw && !st.doors.frozen(m.token))
    }

    pub fn confirm_mesh_exit(&self, actor: u32, generation: u32) {
        let mut st = self.lock();
        if st.coop_guest_mode || !st.mesh.pending.remove(&(actor, generation)) {
            return;
        }
        if let Some((owner, m)) = st.mesh.live.remove(&actor) {
            st.mesh.emit(owner, m, false, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase2d::Phase2dHost;

    #[test]
    fn mesh_exit_is_owner_and_generation_checked_and_confirmed_once() {
        let bridge = Phase2dBridge::default();
        let owner = super::super::tests::owner("mesh");
        let other = super::super::tests::owner("other");
        let token = HandleToken::new(7).unwrap();
        let sync = |generation| bridge.sync_mesh_mounts(BTreeMap::from([(42, (owner.clone(), MeshMount {
            actor: 42, token, generation, persist_key: Some("object:mesh/a".into()),
        }))]));
        let request = |generation| bridge.apply_actions(&[fnv_codemod::phase2d::Phase2dAction::Command {
            owner: owner.clone(),
            command: fnv_codemod::phase2d::Phase2dCommand::ForceMeshExit { token, actor: 42, generation },
        }]);
        sync(1);
        sync(1);
        assert_eq!(bridge.take_mount_events(&owner).len(), 1);
        assert!(bridge.actor_ride(&other, 42).is_none());
        assert!(!bridge.can_force_dismount(&other, token, 42, 1));
        assert!(bridge.can_force_dismount(&owner, token, 42, 1));
        request(1);
        assert!(!bridge.can_force_dismount(&owner, token, 42, 1));
        sync(2);
        assert!(!bridge.mesh_exit_requested(42, 7, 1));
        assert!(!bridge.can_force_dismount(&owner, token, 42, 1));
        assert!(bridge.can_force_dismount(&owner, token, 42, 2));
        request(2);
        assert!(bridge.actor_ride(&owner, 42).is_some());
        assert!(bridge.blocks_actor_motion(42));
        bridge.confirm_mesh_exit(42, 2);
        bridge.confirm_mesh_exit(42, 2);
        assert!(bridge.actor_ride(&owner, 42).is_none());
        assert!(!bridge.blocks_actor_motion(42));
        let events = bridge.take_mount_events(&owner);
        assert_eq!(events.len(), 3);
        assert!(!events[0].forced && !events[0].mounted);
        assert!(events[1].mounted);
        assert!(events[2].forced && !events[2].mounted);
        bridge.set_coop_guest_mode(true);
        sync(3);
        assert!(!bridge.can_force_dismount(&owner, token, 42, 3));
    }
}
