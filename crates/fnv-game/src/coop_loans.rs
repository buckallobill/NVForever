//! What a quest lends in co-op, and takes back: a script that takes an item back from the
//! player who runs it takes it back from the others it was handed out to as well [design].
//!
//! The original has one player: a quest that lends gear asks for it with `RemoveItem`
//! [observed: FalloutNV.esm, the end script of INFO 0x0012519B takes back the armour and
//! the rifle of the Silver Rush guard job]. In co-op every player got a copy
//! (`crate::coop_rewards`, hand-outs), so every copy has to go.
//!
//! - **What is lent** ([`Loan`]): every item a hand-out gave, with its quest. Each player
//!   keeps its own list ([`CoopLoans::lent`]), saved with the character: a guest notes what
//!   it took ([`Game::take_coop_gift`]), the host what its own scripts gave it, a guest what
//!   its party-mode talk gave it (the host tells it, [`LoanNote::lent`]). The host also
//!   keeps what the other players were lent (`PlayerState::coop_lent`, saved with its
//!   world): only that is asked back, so a quest script that calls `RemoveItem` every frame
//!   sends one message and not one a frame.
//! - **What takes back**: a `RemoveItem` on the player in a result script of a quest or a
//!   line, or in a quest's or an object's script run (the runs that hand out), also when the
//!   player who runs it has none left: the count is what the script asked for. Items put in
//!   a container (`RemoveAllItems`), dropped, eaten or sold are not taken back. What a run
//!   gave and then took itself is neither lent nor taken.
//! - **From whom**: the host's script takes from every guest; a script the host runs for a
//!   guest (`crate::coop_party`) takes from the host and the other guests, and that guest's
//!   own change comes with its answer.
//! - **How much**: at most what was lent, and at most what the player still carries.
//!   The quest that lent an item may take it, whatever it is. Another quest may take a
//!   quest item only: FalloutNV.esm's other quests take quest items to move the story on
//!   (Lady Gibson's brain, the override chip, the thermite), but ordinary items as a payment
//!   or a use (two sensor modules to repair ED-E, a bobby pin to free Benny, outfits sold to
//!   Sarah Weintraub) [observed: the scripts' AddItem and RemoveItem calls]. Money, caps and
//!   casino chips are never lent, nor notes and Caravan cards, which are not carried.
//! - **Once**: each message has a number ([`LoanNote::id`]); one heard again does nothing.
//! - **At home** a claimed stage is replayed with its scripts (`crate::coop_joint`), whose
//!   `RemoveItem` would take a second time what was taken here: what a guest gave back is
//!   kept ([`CoopLoans::back`]) and left out there.

use crate::coop_rewards::{AWARDS_MAX, CAPS};
use crate::game::Game;
use fnv_sim::forms::ItemKind;
use fnv_sim::FormId;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// `count` of `item`, for `quest`: lent by it, or asked back by it (`None`: a script that
/// names no quest).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loan {
    pub item: FormId,
    pub count: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quest: Option<FormId>,
}

/// The host's word to its guests about a loan (nvf-coop `progress::Progress::Loan`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoanNote {
    /// Never 0, and never the same for two notes ([`crate::coop_rewards::RewardLedger::last_award`]).
    pub id: u64,
    pub loan: Loan,
    /// Lent: player `who` got it in its own talk, and it alone notes it. Else taken back:
    /// from everyone but `who`, whose script it was (0: the host).
    pub lent: bool,
    pub who: u8,
}

/// Adds `loan` to `list`.
pub fn lend(list: &mut Vec<Loan>, loan: Loan) {
    if loan.count <= 0 {
        return;
    }
    match list.iter_mut().find(|l| l.item == loan.item && l.quest == loan.quest) {
        Some(l) => l.count = l.count.saturating_add(loan.count),
        None => list.push(loan),
    }
}

/// Takes up to `loan.count` of `loan.item` off `list`: what `loan.quest` lent, then with
/// `any` what others did. How many.
pub fn settle(list: &mut Vec<Loan>, loan: Loan, any: bool) -> i32 {
    let mut left = loan.count.max(0);
    for same in [true, false] {
        for l in list.iter_mut().filter(|l| l.item == loan.item && (loan.quest.is_some() && l.quest == loan.quest) == same) {
            if same || any {
                let n = l.count.min(left);
                l.count -= n;
                left -= n;
            }
        }
    }
    list.retain(|l| l.count > 0);
    loan.count.max(0) - left
}

/// One character's loans (module notes).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CoopLoans {
    /// What it was lent and has not given back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lent: Vec<Loan>,
    /// What it gave back as a guest, for the replay in its own world.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub back: Vec<Loan>,
    /// The notes it heard, the newest [`AWARDS_MAX`].
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    heard: VecDeque<u64>,
}

impl CoopLoans {
    pub fn is_empty(&self) -> bool {
        self.lent.is_empty() && self.back.is_empty() && self.heard.is_empty()
    }

    /// Whether note `id` is new; it is not after this (0: no note, always new).
    fn hear(&mut self, id: u64) -> bool {
        if id == 0 {
            return true;
        }
        if self.heard.contains(&id) {
            return false;
        }
        self.heard.push_back(id);
        if self.heard.len() > AWARDS_MAX {
            self.heard.pop_front();
        }
        true
    }
}

impl Game<'_> {
    /// Whether `item` can be lent (module notes).
    fn coop_lendable(&self, item: FormId) -> bool {
        let kind = self.world.forms.item(item).map(|i| i.kind);
        item != CAPS && !matches!(kind, None | Some(ItemKind::CasinoChip | ItemKind::CaravanMoney | ItemKind::CaravanCard | ItemKind::Note))
    }

    /// A script's `RemoveItem` asked the player for `asked` of `item` and took `removed`.
    pub(crate) fn coop_item_taken(&mut self, item: FormId, asked: i32, removed: i32) {
        if item == CAPS || asked <= 0 {
            return;
        }
        if !self.coop_rewards.running() {
            // Its own game's script took it: not owed any more.
            if self.party.acting.is_none() {
                settle(&mut self.player.coop_loans.lent, Loan { item, count: removed, quest: None }, true);
            }
            return;
        }
        if !self.coop_lendable(item) {
            return;
        }
        self.coop_rewards.take_back(item, asked);
    }

    /// The host: a script run ended ([`crate::coop_rewards::RewardLedger::handed_out`],
    /// `close_script`): its hand-outs are noted as lent, and what it took is asked back.
    pub(crate) fn coop_settle_run(&mut self) {
        let Some(run) = self.coop_rewards.take_closed() else { return };
        let by = self.party.acting;
        for loan in run.taken {
            let any = self.world.is_quest_item(loan.item);
            let count = settle(&mut self.player.coop_lent, loan, any);
            if count > 0 {
                self.coop_rewards.tell_loan(run.after, Loan { count, ..loan }, false, by.unwrap_or(0));
            }
            match by {
                None => {
                    settle(&mut self.player.coop_loans.lent, loan, any);
                }
                // The host's own copy, once its items are back in the player's place.
                Some(_) => self.party.back.push(loan),
            }
        }
        for loan in run.lent {
            if let Some(guest) = by.filter(|_| self.coop_lendable(loan.item)) {
                lend(&mut self.player.coop_lent, loan);
                self.coop_rewards.tell_loan(run.after, loan, true, guest);
            }
        }
        for loan in run.shared {
            if self.coop_lendable(loan.item) {
                lend(&mut self.player.coop_lent, loan);
                lend(&mut self.player.coop_loans.lent, loan);
            }
        }
    }

    /// A guest: the host says its script lent this player `loan` in its own talk (the item
    /// comes with the talk's answer). Whether it was news.
    pub fn coop_note_loan(&mut self, id: u64, loan: Loan) -> bool {
        if !self.coop_lendable(loan.item) || !self.player.coop_loans.hear(id) {
            return false;
        }
        lend(&mut self.player.coop_loans.lent, loan);
        true
    }

    /// A quest takes `loan` back from this player, whoever ran its script (module notes).
    /// `id`: the note's (0: none). How many went.
    pub fn coop_take_back(&mut self, id: u64, loan: Loan) -> Result<i32, String> {
        let me = FormId::PLAYER_REF;
        let item = loan.item;
        if !self.player.coop_loans.hear(id) {
            return Ok(0);
        }
        let any = self.world.is_quest_item(item);
        let due = settle(&mut self.player.coop_loans.lent, loan, any);
        let n = due.min(self.world.item_count(me, item).unwrap_or(0));
        if n <= 0 {
            return Ok(0);
        }
        // Worn, and locked on maybe: taken off as UnequipItem does it.
        let worn = self.world.peek(me).and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.take_would_unequip(item, n, fnv_sim::inventory::Pick::ANY));
        if worn {
            crate::functions::items::take_off(self, me, item)?;
        }
        let n = self.world.remove_item(me, item, n).map_err(|e| e.to_string())?;
        if n > 0 {
            self.emit(crate::trace::EventKind::ItemRemoved { from: me, item, count: n, silent: false });
            self.sync_actor_effects(me);
            if self.coop_guest {
                lend(&mut self.player.coop_loans.back, Loan { count: n, ..loan });
                self.coop_story.returned(item, n);
                // A checkpoint's gear that is gone is not taken a second time
                // (`Game::follow_story_gear`).
                let mut left = n;
                for held in self.coop_checkpoint_gear.values_mut() {
                    for (_, c) in held.iter_mut().filter(|(i, _)| *i == item) {
                        let k = (*c).min(left);
                        *c -= k;
                        left -= k;
                    }
                    held.retain(|(_, c)| *c > 0);
                }
            }
        }
        Ok(n)
    }

    /// `count` of `item`, which the quests of checkpoint `container`'s add-on gave this
    /// player, went back to it (`Game::coop_check_out_at_way_out`, `coop_check_out_all`): no
    /// longer lent. Another quest's note of the same item stays.
    pub(crate) fn coop_gear_went_back(&mut self, container: FormId, item: FormId, count: i32) {
        let plugin = container.0 >> 24;
        let lent = &mut self.player.coop_loans.lent;
        let mut left = count;
        // A gift with no quest known is the add-on's by its item, as it was when it came.
        for l in lent.iter_mut().filter(|l| l.item == item && l.quest.unwrap_or(item).0 >> 24 == plugin) {
            let n = l.count.min(left);
            l.count -= n;
            left -= n;
        }
        lent.retain(|l| l.count > 0);
    }

    /// A guest's talk took `n` of `item` from it (the host's answer): no longer lent, and
    /// given back to the quests that lent it.
    pub(crate) fn coop_gave_back(&mut self, item: FormId, n: i32) {
        self.coop_story.returned(item, n);
        let loans = &mut self.player.coop_loans;
        let quests: Vec<Option<FormId>> = loans.lent.iter().filter(|l| l.item == item).map(|l| l.quest).collect();
        let mut left = n;
        for quest in quests {
            let count = settle(&mut loans.lent, Loan { item, count: left, quest }, quest.is_none());
            lend(&mut loans.back, Loan { item, count, quest });
            left -= count;
        }
    }

    /// Of the `count` of `item` a replayed script of `quest` takes, how many this character
    /// gave back already as a guest (module notes).
    pub(crate) fn coop_given_back_live(&mut self, item: FormId, count: i32, quest: Option<FormId>) -> i32 {
        settle(&mut self.player.coop_loans.back, Loan { item, count, quest }, false)
    }
}
