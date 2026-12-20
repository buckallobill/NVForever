//! Transition delivery for the ITR physics contact events.

use std::collections::BTreeSet;

use fnv_script::vm::XVal;
use fnv_sim::FormId;

use crate::Game;

const BEGIN: &str = "ITR:OnContactBegin";
const END: &str = "ITR:OnContactEnd";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Channel {
    RigidBody = 0,
    CharacterProxy = 1,
    Phantom = 2,
    DeadActorProximity = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Counterpart {
    Reference(FormId),
    Static { collider: (u32, u32), reference: Option<FormId> },
}

impl Counterpart {
    pub fn reference(self) -> Option<FormId> {
        match self {
            Self::Reference(r) => Some(r),
            Self::Static { reference, .. } => reference,
        }
    }

    fn script_ref(self) -> u32 {
        match self {
            Self::Reference(r) => r.0,
            Self::Static { .. } => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Contact {
    pub watched: FormId,
    pub other: Counterpart,
    pub channel: Channel,
}

impl Game<'_> {
    /// Skip physics collection when no contact events could be delivered.
    pub fn itr_contact_watches(&self) -> Option<&BTreeSet<FormId>> {
        let watches = &self.other.itr.contact_watch;
        (!watches.is_empty() && (self.handled("itr:oncontactbegin") || self.handled("itr:oncontactend")))
            .then_some(watches)
    }

    /// Replace the physics snapshot and send each transition once. A removed watch or
    /// disabled watched reference retires its pairs without dispatching a callback.
    pub fn update_itr_contacts(&mut self, mut now: BTreeSet<Contact>) {
        let Some(watches) = self.itr_contact_watches() else {
            self.other.itr.active_contacts.clear();
            return;
        };
        let watched = |r| watches.contains(&r) && self.present(r);
        now.retain(|c| watched(c.watched) && c.other.reference().is_none_or(|r| self.present(r)));
        let before = &self.other.itr.active_contacts;
        let edges: Vec<_> = before.difference(&now).map(|&c| (END, c))
            .chain(now.difference(before).map(|&c| (BEGIN, c))).collect();
        self.other.itr.active_contacts = now;
        for (event, c) in edges {
            let itr = &self.other.itr;
            if !itr.contact_watch.contains(&c.watched) || !self.present(c.watched)
                || (event == BEGIN && (!itr.active_contacts.contains(&c) || c.other.reference().is_some_and(|r| !self.present(r))))
            {
                continue;
            }
            self.dispatch_event(event, vec![XVal::Ref(c.other.script_ref()), XVal::Num(c.channel as u8 as f64)], Some(c.watched));
        }
    }
}
