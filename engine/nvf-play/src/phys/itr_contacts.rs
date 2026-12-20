use std::collections::BTreeSet;

use fnv_game::{itr_contacts::{Channel, Contact, Counterpart}, Game};
use fnv_phys::{contacts::ContactSide, Owner};
use fnv_sim::FormId;

use super::PhysState;

fn reference(owner: Owner) -> Option<FormId> {
    match owner {
        Owner::Terrain { .. } => None,
        Owner::Ref { form_id, .. } | Owner::Actor { form_id, .. } => Some(FormId(form_id)),
        Owner::Character { id: 0 } => Some(FormId::PLAYER_REF),
        Owner::Character { id } => Some(FormId(id)),
    }
}

fn counterpart(side: ContactSide) -> Option<Counterpart> {
    let reference = reference(side.owner);
    if let Some(collider) = side.static_collider {
        Some(Counterpart::Static { collider, reference })
    } else {
        reference.map(Counterpart::Reference)
    }
}

pub(crate) fn collect(
    game: &Game<'_>,
    phys: &mut PhysState,
    triggers: &BTreeSet<(FormId, FormId)>,
) -> Option<BTreeSet<Contact>> {
    let watches = game.itr_contact_watches()?;
    let watched = |r| watches.contains(&r) && game.present(r);
    if !watches.iter().copied().any(watched) {
        return Some(BTreeSet::new());
    }
    phys.world.update_queries();
    let mut contacts = BTreeSet::new();
    let mut add = |a: Counterpart, b: Counterpart, channel| {
        let (ar, br) = (a.reference(), b.reference());
        if ar == br {
            return;
        }
        if let Some(watched) = ar.filter(|r| watches.contains(r)) {
            contacts.insert(Contact { watched, other: b, channel });
        }
        if let Some(watched) = br.filter(|r| watches.contains(r)) {
            contacts.insert(Contact { watched, other: a, channel });
        }
    };
    let mut contact = |a: ContactSide, b: ContactSide, channel| {
        if let (Some(a), Some(b)) = (counterpart(a), counterpart(b)) {
            add(a, b, channel);
        }
    };

    phys.world.visit_rigid_contacts(|a, b| contact(a, b, Channel::RigidBody));
    for c in phys.player.iter().chain(phys.npcs.values().map(|b| &b.ch)) {
        let owner = Owner::Character { id: c.id };
        let a = ContactSide { owner, static_collider: None };
        let watch_character = reference(owner).is_some_and(watched);
        phys.world.visit_character_contacts(c, |other| watch_character || reference(other).is_some_and(watched), |other, corpse| {
            let channel = if corpse { Channel::DeadActorProximity } else { Channel::CharacterProxy };
            contact(a, other, channel);
        });
    }
    for &(trigger, actor) in triggers {
        add(Counterpart::Reference(trigger), Counterpart::Reference(actor), Channel::Phantom);
    }
    Some(contacts)
}

#[cfg(test)]
mod tests;
