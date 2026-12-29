//! Host leases identify a boarding, never a local rig or actor handle. A guest
//! can stage a track, but only the host can enable it. No world-space samples.
use super::{HandleToken, OwnerScope, Phase2dBridge};
use crate::coop_vehicle_seats::WalkerGrant;
use crate::tick_interp::{Blend, TickTrack};
use bevy::prelude::Vec3;
use fnv_codemod::phase2d::WalkerPose;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub struct LocalPose(pub WalkerPose);

impl Blend for LocalPose {
    fn blend(&self, newer: &Self, f: f32) -> Self {
        let (a, b) = (self.0, newer.0);
        let turn = b.yaw - a.yaw;
        let feet = Vec3::from_array(a.feet).lerp(Vec3::from_array(b.feet), f);
        Self(WalkerPose {
            feet: feet.clamp(Vec3::splat(-8192.), Vec3::splat(8192.)).to_array(),
            yaw: a.yaw + turn.sin().atan2(turn.cos()) * f,
            ..(if f < 0.5 { a } else { b })
        })
    }

    fn jumped(&self, newer: &Self) -> bool {
        Vec3::from_array(self.0.feet).distance(Vec3::from_array(newer.0.feet)) > 64.
    }
}

struct Track {
    owner: OwnerScope,
    token: HandleToken,
    ticket: u32,
    samples: TickTrack<LocalPose>,
    age: f32,
    lease: f32,
}

#[derive(Default)]
pub(super) struct Registry {
    tracks: BTreeMap<u8, Track>,
    // The travel serial also changes on a trip within the same space.
    session: Option<(u8, u32, u64)>,
}

impl Registry {
    pub(super) fn active(&self) -> bool { !self.tracks.is_empty() }

    pub(super) fn edit(&mut self, owner: OwnerScope, token: HandleToken, peer: u8, ticket: u32, pose: Option<WalkerPose>) {
        if let Some(t) = self.tracks.get(&peer) {
            if t.owner != owner { return; }
            if t.token != token || t.ticket != ticket {
                // A release must name the old rig AND boarding. Never transfer a lease.
                if pose.is_none() || t.ticket == ticket { return; }
                self.tracks.remove(&peer);
            }
        }
        let Some(pose) = pose else { self.tracks.remove(&peer); return };
        if self.tracks.len() >= 16 && !self.tracks.contains_key(&peer) { return; }
        let t = self.tracks.entry(peer).or_insert_with(|| Track {
            owner, token, ticket, samples: TickTrack::default(), age: 0., lease: 0.,
        });
        t.samples.write(LocalPose(pose));
        t.age = 0.;
    }

    pub(super) fn forget(&mut self, peer: u8) {
        self.tracks.remove(&peer);
    }

    pub(super) fn release(&mut self, token: HandleToken) {
        self.tracks.retain(|_, t| t.token != token);
    }

    pub(super) fn retire(&mut self, owner: &OwnerScope) {
        self.tracks.retain(|_, t| &t.owner != owner);
    }

    pub(super) fn local_ticket(&self, owner: &OwnerScope, token: HandleToken) -> Option<u32> {
        let (me, _, _) = self.session?;
        let t = self.tracks.get(&me)?;
        (t.lease > 0. && &t.owner == owner && t.token == token).then_some(t.ticket)
    }
}

impl Phase2dBridge {
    pub fn walkers_active(&self) -> bool {
        self.inner.active.load(std::sync::atomic::Ordering::Acquire) & 64 != 0
    }

    pub fn sync_walkers(&self, session: Option<(u8, u32, u64)>, dt: f32, present: impl Fn(u8) -> bool) {
        if !self.walkers_active() { return; }
        let mut st = self.lock();
        let reg = &mut st.walkers;
        if session.is_none() || (reg.session.is_some() && reg.session != session) {
            *reg = Registry::default();
        } else {
            reg.session = session;
            reg.tracks.retain(|&peer, t| {
                t.age += dt;
                if t.lease > 0. && dt >= t.lease {
                    t.samples.reset();
                }
                t.lease = (t.lease - dt).max(0.);
                t.age < 0.75 && present(peer)
            });
        }
        self.publish_activity(&st);
    }

    pub fn grant_walker(&self, grant: WalkerGrant) {
        if !self.walkers_active() { return; }
        let mut st = self.lock();
        if !st.coop_guest_mode || st.walkers.session.is_none_or(|(_, space, _)| space != grant.space) { return; }
        let Some(t) = st.walkers.tracks.get_mut(&grant.peer) else { return };
        let matches = t.owner.mod_id.as_ref() == grant.owner.as_str() && t.ticket == grant.ticket;
        if grant.active && matches {
            t.lease = 1.;
        } else if (grant.active || matches) && t.lease > 0. {
            t.lease = 0.;
            t.samples.reset();
        }
    }

    pub fn walker_grants(&self) -> BTreeMap<u8, WalkerGrant> {
        let st = self.lock();
        let Some((_, space, _)) = st.walkers.session.filter(|_| !st.coop_guest_mode) else { return BTreeMap::new() };
        st.walkers.tracks.iter().map(|(&peer, t)| (peer, WalkerGrant {
            space, peer, ticket: t.ticket, owner: t.owner.mod_id.to_string(), active: true,
        })).collect()
    }

    /// Stamp after scripts with exactly the tick used for the rig's root.
    /// The callback only reads draw state and must not reenter this bridge.
    pub fn visit_walkers(&self, stamp: u64, mut draw: impl FnMut(u8, &OwnerScope, HandleToken, &TickTrack<LocalPose>)) {
        let mut st = self.lock();
        let guest = st.coop_guest_mode;
        let Some((me, _, _)) = st.walkers.session else { return };
        for (&peer, t) in &mut st.walkers.tracks {
            if peer == me || (guest && t.lease <= 0.) { continue; }
            t.samples.one_per_step(stamp);
            t.samples.commit_persistent(stamp);
            draw(peer, &t.owner, t.token, &t.samples);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{Phase2dAction, Phase2dCommand, Phase2dHost, tests::owner};
    use fnv_codemod::phase2d::SpaceEdit;

    fn write(b: &Phase2dBridge, who: &str, peer: u8, ticket: u32, x: Option<f32>) {
        b.apply_actions(&[Phase2dAction::Command {
            owner: owner(who),
            command: Phase2dCommand::Space {
                token: HandleToken::new(42).unwrap(),
                edit: SpaceEdit::Draw { peer, ticket, pose: x.map(|x| WalkerPose {
                    feet: [x, 0., 0.], yaw: if x == 0. { 3.1 } else { -3.1 }, crouched: x > 0., grounded: true,
                }) },
            },
        }]);
    }

    fn sample(b: &Phase2dBridge, tick: u64) -> Option<WalkerPose> {
        let mut pose = None;
        b.visit_walkers(tick, |_, _, _, t| pose = t.sample(tick as f64 - 0.5, 0.).map(|v| v.0));
        pose
    }

    #[test]
    fn observer_needs_the_host_and_blends_in_local_axes_across_north_wrap() {
        let host = Phase2dBridge::new();
        let guest = Phase2dBridge::new();
        guest.set_coop_guest_mode(true);
        for b in [&host, &guest] { write(b, "deck", 1, 5, Some(0.)); }
        host.sync_walkers(Some((0, 7, 0)), 0., |_| true);
        guest.sync_walkers(Some((2, 7, 0)), 0., |_| true);
        let grant = host.walker_grants()[&1].clone();
        assert!(guest.walker_grants().is_empty());
        for bad in [
            WalkerGrant { space: 8, ..grant.clone() },
            WalkerGrant { ticket: 6, ..grant.clone() },
            WalkerGrant { owner: "other".into(), ..grant.clone() },
        ] {
            guest.grant_walker(bad);
            assert!(sample(&guest, 1).is_none());
        }
        guest.grant_walker(grant.clone());
        for b in [&host, &guest] {
            assert_eq!(sample(b, 1).unwrap().feet[0], 0.);
            write(b, "deck", 1, 5, Some(4.));
            let got = sample(b, 2).unwrap();
            assert_eq!(got.feet[0], 2.);
            assert!(got.crouched && got.grounded && got.yaw.cos() < -0.999);
        }
        guest.grant_walker(WalkerGrant { active: false, ..grant.clone() });
        assert!(sample(&guest, 2).is_none());
        guest.grant_walker(grant.clone());
        assert!(sample(&guest, 2).is_none(), "a late refresh cannot replay a revoked pose");
        write(&guest, "deck", 1, 6, Some(16.));
        guest.grant_walker(grant.clone());
        assert!(sample(&guest, 3).is_none());
        guest.grant_walker(WalkerGrant { ticket: 6, ..grant.clone() });
        write(&guest, "deck", 1, 5, None);
        write(&guest, "other", 1, 6, None);
        assert_eq!(sample(&guest, 3).unwrap().feet[0], 16.);
        for _ in 0..2 {
            write(&guest, "deck", 1, 6, Some(16.));
            guest.sync_walkers(Some((2, 7, 0)), 0.51, |_| true);
        }
        assert!(sample(&guest, 4).is_none(), "local writes cannot renew the host lease");
        guest.sync_walkers(Some((2, 7, 1)), 0., |_| true);
        assert!(!guest.walkers_active());
        host.sync_walkers(Some((0, 7, 0)), 0., |_| false);
        assert!(!host.walkers_active());
    }

    #[test]
    fn a_transfer_needs_a_fresh_ticket_and_the_old_owner_cannot_remove_it() {
        let mut reg = Registry::default();
        let first = HandleToken::new(42).unwrap();
        let second = HandleToken::new(43).unwrap();
        let pose = Some(WalkerPose { feet: [1.; 3], yaw: 0., grounded: true, crouched: false });
        reg.edit(owner("deck"), first, 1, 2, pose);
        reg.edit(owner("deck"), second, 1, 2, pose);
        assert_eq!(reg.tracks[&1].token, first);
        reg.edit(owner("deck"), second, 1, 3, pose);
        reg.release(first);
        reg.retire(&owner("other"));
        assert_eq!(reg.tracks[&1].token, second);
        reg.retire(&owner("deck"));
        assert!(!reg.active());
        for peer in 0..20 { reg.edit(owner("deck"), first, peer, 4, pose); }
        assert_eq!(reg.tracks.len(), 16);
        reg.release(first);
        assert!(!reg.active());
    }

    #[test]
    fn host_itself_is_drawable_on_a_guest_and_restore_clears_both_sides() {
        let b = Phase2dBridge::new();
        b.set_coop_guest_mode(true);
        for peer in [0, 2] {
            write(&b, "deck", peer, 7, Some(4.));
            b.sync_walkers(Some((2, 7, 0)), 0., |_| true);
            b.grant_walker(WalkerGrant { space: 7, peer, ticket: 7, owner: "deck".into(), active: true });
        }
        let mut seen = Vec::new();
        b.visit_walkers(1, |peer, _, _, _| seen.push(peer));
        assert_eq!(seen, [0]);
        b.release_guest_rider(0, [100, 101]);
        assert!(sample(&b, 2).is_none());
        b.restore_from_save(None);
        assert!(!b.walkers_active());
        write(&b, "deck", 0, 7, Some(0.));
        b.sync_walkers(Some((2, 7, 0)), 0.76, |_| true);
        assert!(!b.walkers_active());
    }
}
