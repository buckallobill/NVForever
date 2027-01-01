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
//!   when it leaves"]. An add-on checkpoint's gear stays too while that checkpoint holds the
//!   guest's own items: a load there must not leave it with nothing (`Game::coop_check_in`).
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

/// A guest can save before checkout. Only story changes that predate these
/// stacks can be charged to them. Claims are settled later, at save time.
#[derive(Debug, Clone)]
pub struct Deposit {
    pub(crate) container: FormId,
    range: std::ops::Range<usize>,
    items: Vec<(FormId, Extra, i32)>,
    hand_outs: Vec<HandOut>,
}

impl Deposit {
    fn take(held: &mut [(FormId, i32, Extra)], item: FormId, extra: Extra, limit: i32) -> i32 {
        // Use the same condition, magazine, mod and owner preferences as a
        // carried stack. Equal groups may have merged when unequipped.
        let mut inventory = fnv_sim::inventory::Inventory::default();
        for &(base, count, data) in held.iter() {
            if base == item && count > 0 {
                inventory.add_extra(base, count, data);
            }
        }
        let mut took = 0;
        for (data, mut count) in inventory.take_like(item, limit, extra) {
            for stack in held.iter_mut().filter(|s| s.0 == item && s.2 == data) {
                let used = count.min(stack.1);
                stack.1 -= used;
                took += used;
                count -= used;
            }
        }
        took
    }
}

/// The host's story's net changes to the guest's player (see the module notes).
#[derive(Debug, Clone, Default)]
pub struct CoopStory {
    /// What the host's quests handed out and this guest took, in order.
    pub hand_outs: Vec<HandOut>,
    /// Direct grants in a shared terminal stage. Their inventory changes
    /// are already in `items`, with the exact condition needed for undo.
    pub terminal_grants: Vec<(HandOut, Extra)>,
    /// Items by base form and extra data (not equipped), net count added (taken: < 0).
    pub items: Vec<(FormId, Extra, i32)>,
    /// Live checkpoint deposits in order, omitted from saves.
    pub deposits: Vec<Deposit>,
    /// Perks changed, with the rank the player had before the first change.
    pub perks: BTreeMap<FormId, u8>,
    /// Spells added (true) or removed (false), net.
    pub spells: BTreeMap<FormId, bool>,
    /// Items the story put on the player (equipped, maybe locked on) that the guest
    /// carried before: only taken off and unlocked in the guest's save ([`CoopStory::story_gear`]).
    pub unequip: BTreeSet<FormId>,
    /// Hand-outs the host's story locked on this guest ([`Game::coop_wear_hand_outs`]):
    /// taken off and unlocked in the guest's save, also one it keeps. Its own world locks
    /// it on again if its story does. An add-on checkpoint's gear is not listed: the
    /// checkpoint's rules decide on it.
    pub locked: BTreeSet<FormId>,
    /// Test aid: the console's lines count as the story's.
    pub console_counts: bool,
    /// The items the guest was told its own save leaves out ([`CoopStory::untold`]).
    pub told: BTreeSet<FormId>,
    /// Whether what Doc Mitchell gives was seen to in this run (`crate::coop_opening`):
    /// given, or found not to be owed.
    pub opening_kit: bool,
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

/// The player's items now, by base form and extra data (not equipped).
pub fn player_groups(g: &Game) -> Vec<(FormId, Extra, i32)> {
    let mut out: Vec<(FormId, Extra, i32)> = Vec::new();
    if let Some(inv) = g.world.peek(FormId::PLAYER_REF).and_then(|r| r.inventory.as_ref()) {
        for (item, extra, n) in inv.groups() {
            add_group(&mut out, item, Extra { equipped: false, ..extra }, n);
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
        self.items.is_empty() && self.perks.is_empty() && self.spells.is_empty() && self.unequip.is_empty() && self.locked.is_empty() && self.hand_outs.is_empty()
    }

    /// The items of `taken` ([`Undone::items`]) the guest was not told of yet; they count
    /// as told from here on.
    pub fn untold(&mut self, taken: &[(FormId, i32)]) -> Vec<(FormId, i32)> {
        taken.iter().copied().filter(|&(item, _)| self.told.insert(item)).collect()
    }

    pub(crate) fn record_deposit(&mut self, container: FormId, start: usize, held: &[(FormId, i32, Extra)]) {
        let forms: BTreeSet<_> = held[start..].iter().map(|g| g.0).collect();
        let items: Vec<_> = self.items.iter().copied().filter(|g| forms.contains(&g.0)).collect();
        let hand_outs: Vec<_> = self.hand_outs.iter().copied().filter(|h| h.kind == HandOutKind::Item && forms.contains(&h.item)).collect();
        if !items.is_empty() || !hand_outs.is_empty() {
            self.deposits.push(Deposit { container, range: start..held.len(), items, hand_outs });
        }
    }

    /// Record a hand-out this guest took.
    pub fn record_hand_out(&mut self, h: HandOut) {
        self.hand_outs.push(h);
    }

    /// `count` of a handed-out item was taken back already: its record goes, or the guest's
    /// save would give up as many of its own of that item.
    pub fn forget_hand_out(&mut self, item: FormId, count: i32) {
        if let Some(i) = self.hand_outs.iter().rposition(|h| h.kind == HandOutKind::Item && h.item == item && h.count == count) {
            self.hand_outs.remove(i);
        }
    }

    /// `n` of `item` went back while the guest is still here (`crate::coop_loans`): the
    /// newest hand-outs of it are not to be undone again.
    pub fn returned(&mut self, item: FormId, mut n: i32) {
        for h in self.hand_outs.iter_mut().rev().filter(|h| h.kind == HandOutKind::Item && h.item == item) {
            let c = h.count.min(n);
            h.count -= c;
            n -= c;
        }
        self.hand_outs.retain(|h| h.kind != HandOutKind::Item || h.count > 0);
        // A gift matched to a local terminal grant is in the net change
        // instead. Retire only the positive change, never create a refund.
        if n > 0 {
            for (h, extra) in self.terminal_grants.iter_mut().rev().filter(|(h, _)| h.item == item) {
                if let Some((_, _, net)) = self.items.iter_mut().find(|(i, e, _)| *i == item && *e == *extra) {
                    let c = n.min(h.count).min((*net).max(0));
                    *net -= c;
                    h.count -= c;
                    n -= c;
                }
            }
            self.terminal_grants.retain(|(h, _)| h.count > 0);
            self.items.retain(|g| g.2 != 0);
        }
    }

    /// This record with the hand-outs `earned` returns true for left out (they stay in
    /// the character), and the items among the rest turned into given items, so
    /// [`CoopStory::undo_on`] takes those back like the story's own. Notes and cards stay
    /// hand-outs: they are not inventory.
    pub fn with_hand_outs_settled(&self, earned: impl Fn(&HandOut) -> bool) -> CoopStory {
        let mut s = self.clone();
        s.hand_outs.clear();
        // A local AddItem can cover some or all of the host's Gift.
        // Keep only the claimed part of a positive net change. Never create a refund.
        for (h, extra) in std::mem::take(&mut s.terminal_grants) {
            if !earned(&h) {
                continue;
            }
            if let Some((_, _, n)) = s.items.iter_mut().find(|(i, e, _)| *i == h.item && *e == extra) {
                *n -= h.count.min((*n).max(0));
            }
        }
        s.items.retain(|g| g.2 != 0);
        for h in &self.hand_outs {
            if earned(h) {
                continue;
            }
            match h.kind {
                HandOutKind::Item => add_group(&mut s.items, h.item, Extra::default(), h.count),
                HandOutKind::Note | HandOutKind::Card => s.hand_outs.push(*h),
            }
        }
        for d in &mut s.deposits {
            for h in d.hand_outs.drain(..).filter(|h| !earned(h)) {
                add_group(&mut d.items, h.item, Extra::default(), h.count);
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
        for d in &mut s.deposits {
            d.items.retain(|&(item, _, n)| n <= 0 || !keep(item));
        }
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
            let off: BTreeSet<FormId> = given.filter(|i| r.equip_locks.contains_key(i)).chain(self.unequip.iter().copied()).chain(self.locked.iter().copied()).collect();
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
            if !self.locked.is_empty() {
                done.push(format!("{} locked hand-outs taken off", self.locked.len()));
            }
        }
        if let Some(inv) = s.sim.refs.get_mut(&p).and_then(|r| r.inventory.as_mut()) {
            for &(item, extra, n) in &self.items {
                if n > 0 {
                    // Each deposit sees the cumulative debt at its check-in.
                    // Charge it once, even across several lockers of the same form.
                    let mut took = 0;
                    for d in &self.deposits {
                        let Some(&(_, _, due)) = d.items.iter().find(|g| g.0 == item && g.1 == extra) else { continue };
                        if due.min(n) <= took {
                            continue;
                        }
                        if let Some(held) = s.coop_checked.get_mut(&d.container).and_then(|h| h.get_mut(d.range.clone())) {
                            took += Deposit::take(held, item, extra, due.min(n) - took);
                        }
                    }
                    if took < n {
                        took += inv.take_like(item, n - took, extra).iter().map(|g| g.1).sum::<i32>();
                    }
                    if took > 0 {
                        // Not lent any more either (`crate::coop_loans`).
                        crate::coop_loans::settle(&mut s.player.coop_loans.lent, crate::coop_loans::Loan { item, count: took, quest: None }, true);
                        undone.took(item, took);
                        done.push(format!("{took} x {item} given by the story taken back"));
                    }
                } else if n < 0 {
                    inv.add_extra(item, -n, extra);
                    done.push(format!("{} x {item} the story took given back", -n));
                }
            }
        }
        // Keep the empty hold. Remove spent groups only after using all ranges.
        for d in &self.deposits {
            if let Some(held) = s.coop_checked.get_mut(&d.container) {
                held.retain(|g| g.1 > 0);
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
                HandOutKind::Item => {}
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
