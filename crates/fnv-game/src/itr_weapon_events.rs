use crate::Game;
use fnv_script::vm::XVal;
use fnv_sim::{forms::ItemKind, inventory::Pick, FormId};

impl Game<'_> {
    /// Whether a host needs to lend the live world to the weapon event callbacks.
    pub fn has_itr_weapon_listeners(&self) -> bool {
        !self.other.itr.dispatching_weapon_event
            && (self.handled("itr:onpreweaponswitch") || self.handled("itr:onweapondrop"))
    }

    fn itr_weapon(&self, item: FormId) -> bool {
        self.world.resolve_item(item).is_some_and(|def| def.kind == ItemKind::Weapon)
    }

    fn itr_equipped_weapon(&self, actor: FormId) -> Option<FormId> {
        self.world.peek(actor)?.inventory.as_ref()?.equipped_iter().find(|&item| self.itr_weapon(item))
    }

    fn itr_weapon_switch(&mut self, actor: FormId, old: Option<FormId>, new: Option<FormId>) {
        self.other.itr.dispatching_weapon_event = true;
        self.dispatch_event("ITR:OnPreWeaponSwitch", vec![
            XVal::Ref(actor.0), XVal::Ref(old.map_or(0, |r| r.0)), XVal::Ref(new.map_or(0, |r| r.0)),
        ], None);
        self.other.itr.dispatching_weapon_event = false;
    }

    /// Notify before an eligible equip. The caller still performs and validates the equip.
    pub fn itr_before_weapon_equip(&mut self, actor: FormId, item: FormId, pick: Pick, scripted: bool) -> bool {
        if self.other.itr.dispatching_weapon_event || !self.handled("itr:onpreweaponswitch") || !self.itr_weapon(item)
            || self.world.inventory_mut(actor).is_err()
        {
            return false;
        }
        let old = self.itr_equipped_weapon(actor);
        if old == Some(item) {
            return false;
        }
        let allowed = if scripted { self.world.equip_scripted_check(actor, item) } else { self.world.equip_check(actor, item, pick) };
        if allowed.is_ok() {
            self.itr_weapon_switch(actor, old, Some(item));
        }
        allowed.is_ok()
    }

    /// Notify before an eligible explicit removal from the weapon slot.
    pub fn itr_before_weapon_unequip(&mut self, actor: FormId, item: FormId) {
        if !self.other.itr.dispatching_weapon_event && self.handled("itr:onpreweaponswitch")
            && self.itr_equipped_weapon(actor) == Some(item) && self.world.unequip_check(actor, item).is_ok()
        {
            self.itr_weapon_switch(actor, Some(item), None);
        }
    }

    /// The host has selected the actor's held weapon for a physical drop.
    pub fn itr_before_weapon_drop(&mut self, actor: FormId, item: FormId) {
        if self.other.itr.dispatching_weapon_event || !self.handled("itr:onweapondrop") || !self.itr_weapon(item) {
            return;
        }
        self.other.itr.dispatching_weapon_event = true;
        self.dispatch_event("ITR:OnWeaponDrop", vec![XVal::Ref(actor.0), XVal::Ref(item.0)], None);
        self.other.itr.dispatching_weapon_event = false;
    }

    /// A scripted or inventory-selected drop can take spare units before the equipped one.
    pub fn itr_before_weapon_stack_drop(&mut self, actor: FormId, item: FormId, count: i32, pick: Pick) {
        if self.handled("itr:onweapondrop") && self.itr_weapon(item)
            && self.world.peek(actor).and_then(|state| state.inventory.as_ref())
                .is_some_and(|inv| inv.take_would_unequip(item, count, pick))
        {
            self.itr_before_weapon_drop(actor, item);
        }
    }
}
