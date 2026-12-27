//! What the host's story gives or takes from a co-op guest [design]: it belongs to that host's world, so it is undone when the
//! guest leaves and never written into the guest's own save.
//!
//! - **What counts.** While this game is a guest ([`Game::coop_guest`]), every change a
//!   script makes to the player's items (AddItem, RemoveItem, RemoveAllItems), perks
//!   (AddPerk, RemovePerk) and spells (AddSpell, RemoveSpell) is recorded here as a net
//!   change ([`CoopStory`]). So are the companion perks the host's companions give
//!   (nvf-play `coop_companions`). Dead Money's collar and jumpsuit, the gear
//!   it takes, Old World Blues' gown: all come from scripts [observed: DM SCPT
//!   0x0100C59E `player.RemoveAllItems`, OWB adds and equips the Patient Gown].
//! - **Hand-outs count too** ([`HandOut`]): what the host's quest scripts hand out and
//!   this guest took (`crate::coop_rewards::Gift`: items, notes, Caravan cards) is
//!   recorded with the quest and stage that gave it. It goes with the rest of the story
//!   when the guest leaves, unless this character claimed that stage with the host
//!   (`Game::coop_story_to_undo`): the guest's own save holds what its own game's story
//!   reaches, not what it merely saw in the host's quest log [design: only progress made together reaches the own save,
//!   docs/design/coop-shared-progress.md §2 "other story items are taken back
//!   when it leaves"].
//! - **What does not.** What the player picks up, buys, loots or is paid, its XP, and
//!   the rewards shared when the host finishes a quest (`crate::coop_rewards`): XP and
//!   caps are the character's (a quest the guest does not hold still pays it) [design: normal loot and rewards the guest earns stay]. The console's lines do not count either
//!   (the player's own), except under the test aid that makes them (`console_counts`).
//! - **Undoing it** ([`CoopStory::undo_on`]): the guest's own save is its game as it was
//!   when it joined with the character as it is now (`GameSnapshot::with_character_of`).
//!   Before that, the character has the story's changes taken back: items given are
//!   removed (up to what is still carried, the units most like the given ones first, so
//!   the guest's own modded or worn copy stays as it is, #9521), items taken are given back with their
//!   condition and mods, perks go back to the rank they had, spells added are removed and
//!   spells removed come back. Nothing is undone in the running game: the guest is still
//!   in the host's world [design].
//! - **Telling the guest** ([`Undone::items`], [`CoopStory::untold`]): what a save left
//!   behind is named to the player once per item, not at every autosave (nvf-play `save`)
//!   [design, #9521].
//! - Not kept in saves: a guest's game that loads starts with nothing recorded, and the
//!   save it loaded had none of it [design].

use crate::Game;
use fnv_sim::inventory::Extra;
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};

/// What a hand-out gave this guest (module notes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandOutKind {
    /// An item in the inventory.
    Item,
    /// A weapon marked with this hand-out's number for the visit.
    Weapon(u32),
    /// A note filed with the player's notes.
    Note,
    /// A Caravan card joined to the player's cards.
    Card,
}

/// One thing the host's quests handed this guest, with what gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandOut {
    pub item: FormId,
    pub count: i32,
    pub kind: HandOutKind,
    /// The quest whose script gave it, and the stage then (`crate::coop_rewards::Gift`).
    pub quest: Option<FormId>,
    pub stage: Option<i32>,
}

/// The host's story's net changes to the guest's player (see the module notes).
#[derive(Debug, Clone, Default)]
pub struct CoopStory {
    /// What the host's quests handed out and this guest took, in order.
    pub hand_outs: Vec<HandOut>,
    /// Items by base form and extra data (not equipped), net count added (taken: < 0).
    pub items: Vec<(FormId, Extra, i32)>,
    /// Perks changed, with the rank the player had before the first change.
    pub perks: BTreeMap<FormId, u8>,
    /// Spells added (true) or removed (false), net.
    pub spells: BTreeMap<FormId, bool>,
    /// Items the story put on the player (equipped, maybe locked on) that the guest
    /// carried before: only taken off and unlocked in the guest's save ([`CoopStory::story_gear`]).
    pub unequip: BTreeSet<FormId>,
    /// Test aid: the console's lines count as the story's.
    pub console_counts: bool,
    /// The items the guest was told its own save leaves out ([`CoopStory::untold`]).
    pub told: BTreeSet<FormId>,
}

/// What [`CoopStory::undo_on`] took back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Undone {
    /// Every change, for the log.
    pub log: Vec<String>,
    /// The items, notes and Caravan cards taken from the character, with how many.
    pub items: Vec<(FormId, i32)>,
}

impl Undone {
    fn took(&mut self, item: FormId, n: i32) {
        match self.items.iter_mut().find(|(i, _)| *i == item) {
            Some(g) => g.1 += n,
            None => self.items.push((item, n)),
        }
    }
}

/// Include numbered hand-outs until the save knows which stages were earned.
/// Local script gifts are already counted and never earn a refund.
pub fn player_groups(g: &Game) -> Vec<(FormId, Extra, i32)> {
    let mut out: Vec<(FormId, Extra, i32)> = Vec::new();
    if let Some(inv) = g.world.peek(FormId::PLAYER_REF).and_then(|r| r.inventory.as_ref()) {
        for (item, extra, n) in inv.groups().filter(|(_, e, _)| e.story_gift != u32::MAX) {
            add_group(&mut out, item, Extra { equipped: false, ..extra }, n);
        }
    }
    // The checkpoint goes into the save too. Moving even the guest's own
    // gear between it and the pack must count as neither a loss nor a gift.
    for &(item, n, extra) in g.coop_checked.values().flatten() {
        if extra.story_gift != u32::MAX {
            add_group(&mut out, item, extra, n);
        }
    }
    out
}

fn add_group(list: &mut Vec<(FormId, Extra, i32)>, item: FormId, extra: Extra, n: i32) {
    match list.iter_mut().find(|(i, e, _)| *i == item && *e == extra) {
        Some(g) => g.2 += n,
        None => list.push((item, extra, n)),
    }
    list.retain(|g| g.2 != 0);
}

impl CoopStory {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.perks.is_empty() && self.spells.is_empty() && self.unequip.is_empty() && self.hand_outs.is_empty()
    }

    /// The items of `taken` ([`Undone::items`]) the guest was not told of yet; they count
    /// as told from here on.
    pub fn untold(&mut self, taken: &[(FormId, i32)]) -> Vec<(FormId, i32)> {
        taken.iter().copied().filter(|&(item, _)| self.told.insert(item)).collect()
    }

    /// Record a hand-out this guest took.
    pub fn record_hand_out(&mut self, h: HandOut) {
        self.hand_outs.push(h);
    }

    /// Turn unearned items into gifts for [`CoopStory::undo_on`] to take back.
    /// Keep unearned notes and cards, and the counts of earned weapons a script
    /// may owe the guest.
    pub fn with_hand_outs_settled(&self, earned: impl Fn(&HandOut) -> bool) -> CoopStory {
        let mut s = self.clone();
        s.hand_outs.clear();
        // A script can owe a numbered weapon back only for an earned stage.
        // Clear its other changes before adding any take-backs: a leveled list
        // can give the same weapon several times under one mark.
        s.items.retain(|&(item, e, n)| {
            matches!(e.story_gift, 0 | u32::MAX)
                || (n < 0 && self.hand_outs.iter().any(|h| h.item == item && h.kind == HandOutKind::Weapon(e.story_gift) && earned(h)))
        });
        for h in &self.hand_outs {
            if earned(h) {
                if s.items.iter().any(|&(item, e, n)| n < 0 && item == h.item && h.kind == HandOutKind::Weapon(e.story_gift)) {
                    s.hand_outs.push(*h);
                }
                continue;
            }
            match h.kind {
                HandOutKind::Item => add_group(&mut s.items, h.item, Extra::default(), h.count),
                HandOutKind::Weapon(mark) => add_group(&mut s.items, h.item, Extra { story_gift: mark, ..Extra::default() }, h.count),
                HandOutKind::Note | HandOutKind::Card => s.hand_outs.push(*h),
            }
        }
        s
    }

    /// Record the change from `before` to `after` (the player's items around a script call).
    pub fn record_items(&mut self, before: &[(FormId, Extra, i32)], after: &[(FormId, Extra, i32)]) {
        for &(item, extra, n) in after {
            let was = before.iter().find(|(i, e, _)| *i == item && *e == extra).map_or(0, |g| g.2);
            if n != was {
                add_group(&mut self.items, item, extra, n - was);
            }
        }
        for &(item, extra, was) in before {
            if !after.iter().any(|(i, e, _)| *i == item && *e == extra) {
                add_group(&mut self.items, item, extra, -was);
            }
        }
    }

    /// Story gear put on the guest without a script function (scene-stalls'
    /// `Game::follow_story_gear`, the host's DLC outfit): `added` when this game gave the
    /// item (one is taken back in the guest's save), else the guest had one already and
    /// it is only taken off and unlocked there.
    pub fn story_gear(&mut self, item: FormId, added: bool) {
        if added {
            add_group(&mut self.items, item, Extra::default(), 1);
        }
        self.unequip.insert(item);
    }

    /// Record a perk change: `before` is the rank the player had just before it.
    pub fn record_perk(&mut self, perk: FormId, before: u8) {
        self.perks.entry(perk).or_insert(before);
    }

    /// Record a spell added (`added`) or removed.
    pub fn record_spell(&mut self, spell: FormId, added: bool) {
        match self.spells.get(&spell) {
            Some(&was) if was != added => {
                self.spells.remove(&spell);
            }
            _ => {
                self.spells.insert(spell, added);
            }
        }
    }

    /// This record without what `keep` keeps (P5: the unique rewards of quests the guest
    /// claimed a stage of, `crate::coop_uniques`): items given and perks and spells added
    /// that are kept are left out, so [`CoopStory::undo_on`] leaves them on the character.
    /// What the story took is still given back.
    pub fn without(&self, keep: impl Fn(FormId) -> bool) -> CoopStory {
        let mut s = self.clone();
        s.items.retain(|&(item, _, n)| n <= 0 || !keep(item));
        s.unequip.retain(|item| !keep(*item));
        s.perks.retain(|&perk, _| !keep(perk));
        s.spells.retain(|&spell, &mut added| !added || !keep(spell));
        s
    }

    /// Take the story's changes back from the player of `s` (a snapshot of the game as
    /// it is now; see the module notes). What was undone.
    pub fn undo_on(&self, s: &mut crate::game::GameSnapshot) -> Undone {
        let p = FormId::PLAYER_REF;
        let mut undone = Undone::default();
        let mut done = Vec::new();
        if let Some(r) = s.sim.refs.get_mut(&p) {
            // Story gear, and a given item locked on (only a script locks one), come off.
            // Another given item's worn units stay worn unless they are taken below: they
            // may be the guest's own (#9521).
            let given = self.items.iter().filter(|g| g.2 > 0).map(|g| g.0);
            let off: BTreeSet<FormId> = given.filter(|i| r.equip_locks.contains_key(i)).chain(self.unequip.iter().copied()).collect();
            for item in &off {
                r.equip_locks.remove(item);
                if let Some(inv) = r.inventory.as_mut() {
                    let n = inv.count(*item);
                    for (e, c) in inv.take(*item, n) {
                        inv.add_extra(*item, c, Extra { equipped: false, ..e });
                    }
                }
            }
            if !self.unequip.is_empty() {
                done.push(format!("{} story items taken off", self.unequip.len()));
            }
        }
        if let Some(inv) = s.sim.refs.get_mut(&p).and_then(|r| r.inventory.as_mut()) {
            for &(item, extra, n) in &self.items {
                if n > 0 {
                    // Given: take it back, only units with the same story mark.
                    let took: i32 = inv.take_like(item, n, extra).iter().map(|g| g.1).sum();
                    if took > 0 {
                        undone.took(item, took);
                        done.push(format!("{took} x {item} given by the story taken back"));
                    }
                } else if n < 0 {
                    let mut refund = -n;
                    let mark = extra.story_gift;
                    if !matches!(mark, 0 | u32::MAX) {
                        // The guest can take a confiscated weapon back by hand.
                        // Count by mark across refits and any refunds already made.
                        let given: i32 = self.hand_outs.iter().filter(|h| h.item == item && h.kind == HandOutKind::Weapon(mark)).map(|h| h.count).sum();
                        let carried: i32 = inv.groups().filter(|&(i, e, _)| i == item && e.story_gift == mark).map(|g| g.2).sum();
                        let held: i32 = s.coop_checked.values().flatten().filter(|&&(i, _, e)| i == item && e.story_gift == mark).map(|g| g.1).sum();
                        refund = refund.min(given - carried - held);
                    }
                    if refund > 0 {
                        inv.add_extra(item, refund, extra);
                        done.push(format!("{refund} x {item} the story took given back"));
                    }
                }
            }
        }
        for h in &self.hand_outs {
            match h.kind {
                HandOutKind::Note => {
                    if s.player.remove_note(h.item) {
                        undone.took(h.item, 1);
                        done.push(format!("note {} the story filed taken back", h.item));
                    }
                }
                HandOutKind::Card => {
                    for _ in 0..h.count.max(1) {
                        if let Some(i) = s.player.caravan.cards.iter().rposition(|c| *c == h.item) {
                            s.player.caravan.cards.remove(i);
                            undone.took(h.item, 1);
                            done.push(format!("Caravan card {} the story gave taken back", h.item));
                        }
                    }
                }
                HandOutKind::Item | HandOutKind::Weapon(_) => {}
            }
        }
        for (&perk, &before) in &self.perks {
            // A perk a script took and gave back (or gave at the rank it had) is as it was.
            if s.player.perks.get(&perk).copied().unwrap_or(0) == before {
                continue;
            }
            match before {
                0 => {
                    s.player.perks.remove(&perk);
                    s.player.perk_order.retain(|&held| held != perk);
                }
                r => {
                    s.player.perks.insert(perk, r);
                    // The story records ranks only. Keep an existing position, or append a restored perk.
                    if !s.player.perk_order.contains(&perk) {
                        s.player.perk_order.push(perk);
                    }
                }
            }
            done.push(format!("perk {perk} back to rank {before}"));
        }
        if let Some(x) = s.extra.get_mut(&p) {
            for (&spell, &added) in &self.spells {
                if added {
                    x.spells.retain(|&q| q != spell);
                } else if !x.spells.contains(&spell) {
                    x.spells.push(spell);
                }
            }
        }
        for (&spell, &added) in &self.spells {
            if added {
                s.effects.retain(|e| !(e.target == p && e.source == spell && e.worn.is_none()));
            }
            done.push(format!("spell {spell} {}", if added { "the story added removed" } else { "the story removed given back" }));
        }
        undone.log = done;
        undone
    }
}

/// Mark weapon gains while we still know which groups grew. A count at join
/// cannot tell a spent gift followed by a purchase from a gift still carried.
/// Script changes are netted first, so returning the guest's gear is no gift.
pub(crate) fn mark_weapons(world: &mut fnv_sim::World, items: &mut [(FormId, Extra, i32)], mark: u32) {
    for (item, extra, n) in items {
        if *n <= 0 || extra.live || extra.story_gift != 0 || world.forms.item(*item).is_none_or(|f| f.kind != fnv_sim::forms::ItemKind::Weapon) {
            continue;
        }
        if let Ok(inv) = world.inventory_mut(FormId::PLAYER_REF) {
            inv.mark_story_gift(*item, *extra, *n, mark);
            extra.story_gift = mark;
        }
    }
}

impl Game<'_> {
    /// Whether a script call in `ctx` on the player counts as the host's story (module notes).
    pub fn story_counts(&self, ctx: &crate::functions::Ctx) -> bool {
        // A guest's own purchase is its own (`Game::guest_service`).
        self.coop_guest && self.guest_service == 0 && (self.coop_story.console_counts || &*ctx.unit != "console")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_story_that_takes_and_gives_back_leaves_nothing() {
        let (gear, collar) = (FormId(0x10), FormId(0x20));
        let worn = Extra { condition: Some(0.5), ..Extra::default() };
        let mut s = CoopStory::default();
        // Dead Money takes the gear ...
        s.record_items(&[(gear, worn, 1)], &[]);
        // ... gives the collar ...
        s.record_items(&[], &[(collar, Extra::default(), 1)]);
        assert_eq!(s.items, vec![(gear, worn, -1), (collar, Extra::default(), 1)]);
        // ... and gives the gear back.
        s.record_items(&[(collar, Extra::default(), 1)], &[(collar, Extra::default(), 1), (gear, worn, 1)]);
        assert_eq!(s.items, vec![(collar, Extra::default(), 1)]);
        // A perk keeps the rank before its first change; a spell added then removed is gone.
        s.record_perk(FormId(0x30), 0);
        s.record_perk(FormId(0x30), 1);
        assert_eq!(s.perks[&FormId(0x30)], 0);
        s.record_spell(FormId(0x40), true);
        s.record_spell(FormId(0x40), false);
        assert!(s.spells.is_empty());
    }

    #[test]
    fn repeated_weapon_entries_in_one_hand_out_keep_the_full_take_back() {
        let item = FormId(0x10);
        let h = HandOut { item, count: 1, kind: HandOutKind::Weapon(1), quest: Some(FormId(0x20)), stage: Some(10) };
        let mut story = CoopStory::default();
        story.record_hand_out(h);
        story.record_hand_out(h);
        let gift = Extra { story_gift: 1, ..Extra::default() };
        let worn = Extra { condition: Some(0.5), ..gift };
        story.record_items(&[(item, worn, 1)], &[]);
        assert_eq!(story.with_hand_outs_settled(|_| false).items, [(item, gift, 2)]);
        assert_eq!(story.with_hand_outs_settled(|_| true).items, [(item, worn, -1)]);
        // The script returns both, including one the guest put away by hand.
        story.record_items(&[], &[(item, worn, 1), (item, gift, 1)]);
        assert!(story.with_hand_outs_settled(|_| true).items.is_empty());
        assert_eq!(story.with_hand_outs_settled(|_| false).items, [(item, gift, 2)]);
    }

    #[test]
    fn without_leaves_kept_gifts_out_but_still_gives_back_what_was_taken() {
        let (unique, other, taken, perk, spell) = (FormId(0x10), FormId(0x11), FormId(0x12), FormId(0x30), FormId(0x40));
        let mut s = CoopStory::default();
        s.record_items(&[(taken, Extra::default(), 1)], &[(unique, Extra::default(), 1), (other, Extra::default(), 2)]);
        s.record_perk(perk, 0);
        s.record_spell(spell, true);
        s.story_gear(unique, false);
        let keep = |f: FormId| f == unique || f == perk || f == spell || f == taken;
        let w = s.without(keep);
        // The kept unique, perk and spell are not undone; the other gift is, and the
        // item the story took comes back even though `keep` names it.
        assert_eq!(w.items, vec![(other, Extra::default(), 2), (taken, Extra::default(), -1)]);
        assert!(w.perks.is_empty() && w.spells.is_empty() && w.unequip.is_empty());
        // Keeping nothing is the record as it was.
        let all = s.without(|_| false);
        assert_eq!((all.items, all.perks, all.spells, all.unequip), (s.items.clone(), s.perks.clone(), s.spells.clone(), s.unequip.clone()));
    }
}
