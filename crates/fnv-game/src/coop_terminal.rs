//! Co-op: what a guest's choice in a terminal does to the world
//! (`docs/design/coop-quest-sync.md` §9) [design: NVForever's own; the original has one player].
//!
//! A terminal's item runs a result script (`crate::terminal::choose`). Most of those change the
//! world, not the player: they unlock a linked door, open a safe, switch turrets off, move a
//! quest [observed: FalloutNV.esm and the add-on masters, TERM result scripts, read with
//! `fnvtool script decode`: 384 items in 236 terminals, 64 of them call Unlock]. A guest's game ran the
//! script in its own copy of the world only, so the host never heard of it, and the host's
//! state then took the change back.
//!
//! - **The guest runs the item as it always did** (its notes, items, messages, the menu) and
//!   also tells the host which item it chose ([`Request::TerminalChoice`]), with the items and the
//!   character it had before the script ran.
//! - **The host runs that item's result script in its own world** ([`Game::coop_terminal_choose`])
//!   after its own checks: the script named is always one the terminal lists. What it changes
//!   reaches every player as any change of the host's world does.
//! - **What the script does to its user stays with the guest** ([`Game::terminal_users_own`]):
//!   the guest's own run gave the note, the experience, the perk or the menu. The script's own
//!   calls for those do nothing on the host. The guest's items stand in the player's place
//!   (`Game::party_swap`), so an item the script asks for or takes is the guest's, and the change
//!   is dropped here. A script this one sets off (a stage's, an activated object's) is not
//!   filtered: that is the host's story, as when the host's player sets it off. A stage's script
//!   finds the host's own perks, karma and reputation ([`Game::terminal_stage`]) and pays every
//!   player;
//!   the items it gives go to the guests as hand-outs (`crate::coop_rewards`), and the host's
//!   items stay as they are.
//! - **Stage rewards.** Only the host awards nested script XP and direct stage cap grants
//!   on a shared choice. The guest still tracks transfers and quest notices (coop-quest-sync.md §9).
//!
//! Not tied to Party mode: it holds for every guest. With Party mode on, an item that changes a
//! story quest is not run by the guest at all but by the host in its place
//! (`crate::coop_party_menu`, [`Request::Terminal`]): that one is not told here.
//!
//! **Known gaps**: an actor told to attack "the player" attacks the host's; a guest's own quest variables can list an item the host's
//! world does not, which the host then refuses (logged).

use crate::actor_values::KARMA;
use crate::coop_party::{Refusal, Request, TALK_REACH};
use crate::functions::actor::{actor_value, shift_base};
use crate::functions::Ctx;
use crate::game::{Game, RunCtx};
use crate::terminal::{self, Access};
use crate::trace::EventKind;
use fnv_script::vm::ArgValue;
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};

/// Eight inventory chunks of 100 kinds on the Party stream [design].
pub const ITEMS_MAX: usize = 800;

/// A guest's choice in a terminal, as the host is told of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalPick {
    /// The placed terminal.
    pub reference: FormId,
    /// The menu the item is in: the terminal's own form, or a sub menu's.
    pub menu: FormId,
    /// Original TERM slot, independent of rows removed during play.
    pub item: usize,
    /// The guest holds the terminal's password note: the host cannot see the guest's notes, so
    /// the guest's word stands, for a terminal that has such a note.
    pub password: bool,
}

/// The host's own character, aside while a guest's stands in its place (`Game::party_swap`).
#[derive(Debug, Clone, Default)]
pub(crate) struct HostSelf {
    perks: BTreeMap<FormId, u8>,
    perk_order: Vec<FormId>,
    reputation: BTreeMap<FormId, [f64; 2]>,
    reputation_hidden: BTreeMap<FormId, [f64; 2]>,
    /// The karma the stages gave: `Game::party_swap` takes it back from the host with the rest.
    karma: f64,
    /// A stage ran, so the host's character may have changed.
    staged: bool,
}

/// Functions that act on the user or the screen of the game that runs them: RewardXP, AddNote,
/// RemoveNote, AddAchievement, ModPCMiscStat, SetReputation, AddReputation, RemoveReputation,
/// AddReputationExact, RewardKarma, ShowMap, ShowMessage, PlaySound, Autosave,
/// IncrementScriptedChallenge, DisablePlayerControls, EnablePlayerControls, ShowBarterMenu,
/// ShowCaravanMenu and ForceTerminalBack (`crate::functions`).
/// Also implicit player mutations (see the handlers in `crate::functions`):
/// ResetXP, SetPlayerTagSkill, SetHardcore, EnableFastTravel, UnlockChallenge,
/// RemoveRecurringFromChallenge, SetInCharGen, SetPCCanUsePowerArmor,
/// ShowAllMapMarkers, WakeUpPC, SetPCSleepHours, SetPCYoung, SetPCToddler,
/// SetNoActivationSound, AddCardToPlayer, AddTopic, SetPCEnemyOfFaction
/// and ClearFactionPlayerEnemyFlag.
const USERS_OWN: &[u16] = &[
    0x126D, 0x11CD, 0x124B, 0x1111, 0x125E, 0x126C, 0x10E7, 0x1229, 0x11F8, 0x10AE, 0x10BD,
    0x11E6, 0x1202, 0x11FC, 0x125B, 0x1058, 0x10C6, 0x11C9,
    0x1177, 0x117C, 0x117D, 0x114A, 0x1137, 0x1238, 0x1239, 0x123A, 0x123B, 0x1204, 0x1055, 0x1059, 0x1026, 0x115E, 0x1275, 0x1061, 0x1060, 0x1173, 0x125A, 0x1223,
];
const START_CONVERSATION: u16 = 0x1056;
/// The calls on the player that do run on the host: questions, and the item changes, which are
/// made on the guest's items while they stand in the player's place.
const ON_PLAYER_RUNS: [&str; 5] = ["get", "is", "has", "additem", "removeitem"];

impl Game<'_> {
    // ---- the guest -----------------------------------------------------------------

    /// This guest chose row `row` of `menu` at terminal `reference`: the host is told, with
    /// the items and the character as they are now, before the item's script runs here.
    pub(crate) fn coop_ask_terminal(&mut self, reference: FormId, menu: FormId, row: usize) -> bool {
        let Some(item) = terminal::original_slot(self, menu, row) else { return false };
        if u8::try_from(item).is_err() {
            return false;
        }
        let mut items: Vec<(FormId, i32)> =
            self.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map(|i| i.iter().filter(|(_, n)| *n > 0).collect()).unwrap_or_default();
        if items.len() > ITEMS_MAX {
            tracing::info!("co-op terminal: {} item kinds exceed the snapshot limit of {ITEMS_MAX}, keeping the choice local", items.len());
            return false;
        }
        items.sort_by_key(|(i, _)| i.0);
        let told = self.party_my_traits();
        let password = crate::functions::base_of(self, reference).is_some_and(|b| terminal::has_password(self, b));
        self.party.out.push(Request::TerminalChoice { pick: TerminalPick { reference, menu, item, password }, items, told });
        true
    }

    // ---- the host ------------------------------------------------------------------

    /// Guest `guest` (its actor here `at`, its items `items`) chose `pick`: the item's result
    /// script runs in this world. Refused unless the terminal is placed, there and within
    /// [`TALK_REACH`] of the guest, open to it, the menu is the terminal's own or a sub menu it
    /// leads to, and the item has a script and is listed now with the guest in the player's
    /// place.
    pub fn coop_terminal_choose(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, pick: TerminalPick) -> Result<(), Refusal> {
        let TerminalPick { reference, menu, item, password } = pick;
        let entered = self.party.terminal_child.get(&guest).map(|&(r, _)| r);
        if let Err(reason) = self.party_reach(guest, at, reference, TALK_REACH) {
            if entered == Some(reference) {
                self.party.terminal_child.remove(&guest);
            }
            return Err(reason);
        }
        let base = crate::functions::base_of(self, reference).filter(|b| self.data.terminals.contains_key(b)).ok_or(Refusal::NotAvailable)?;
        let open = terminal::locked(self, reference) == 0
            || self.terminals.access.get(&reference) == Some(&Access::Hacked)
            || (password && terminal::password_note(self, base).is_some());
        if !self.present(reference) || !open {
            return Err(Refusal::NotAvailable);
        }
        let item = match self.other.jg9.terminal_slots.get(&menu) {
            Some(slots) => slots.iter().position(|&slot| slot == Some(item)).ok_or(Refusal::NotAvailable)?,
            None => item,
        };
        let selected = terminal::item(self, menu, item).ok_or(Refusal::NotAvailable)?;
        let unit = selected.unit.ok_or(Refusal::NotAvailable)?;
        let key = self.data.unit(unit).shared_key().clone();
        self.party.acting_at = at;
        let p = &self.player;
        self.party.host_self = Some(HostSelf {
            perks: p.perks.clone(),
            perk_order: p.perk_order.clone(),
            reputation: p.reputation.clone(),
            reputation_hidden: p.reputation_hidden.clone(),
            ..HostSelf::default()
        });
        let told = self.party.changed.len();
        let known = self.party.traits.contains_key(&guest);
        let (ran, ..) = self.party_swap(guest, items, None, |g| {
            // The guest's notes are not known here: its game listed the item with them.
            if !g.terminal_leads_to(guest, reference, base, menu) || !terminal::listed(g, reference, menu, item, true) {
                return false;
            }
            g.emit(EventKind::ResultScript { unit: key.to_string(), on: Some(reference) });
            g.party.terminal_unit = Some(key);
            g.run_result(unit, RunCtx { self_ref: Some(reference), action_ref: Some(FormId::PLAYER_REF), quest: None });
            g.party.terminal_unit = None;
            if entered.is_some_and(|r| r != reference) {
                g.party.terminal_child.remove(&guest);
            }
            if let Some(child) = selected.submenu {
                let (_, menus) = g.party.terminal_child.entry(guest).or_insert_with(|| (reference, BTreeSet::new()));
                menus.insert(child);
            }
            true
        });
        self.party.acting_at = None;
        // The guest's own run changed its character: nothing is sent to it (#8660's changes).
        self.party.changed.truncate(told);
        // With what the stages changed.
        if let Some(own) = self.party.host_self.take().filter(|own| own.staged) {
            self.player.perks = own.perks;
            self.player.perk_order = own.perk_order;
            // Shared faction standing: the host's reputations stayed in place.
            if !self.coop_standing.on {
                self.player.reputation = own.reputation;
                self.player.reputation_hidden = own.reputation_hidden;
            }
            if known && own.karma != 0.0 {
                let _ = shift_base(self, FormId::PLAYER_REF, KARMA, own.karma);
            }
        }
        ran.then_some(()).ok_or(Refusal::NotAvailable)
    }

    /// `SetStage` from a script. From a guest's terminal script the stage is the host's story: it
    /// runs with the host's own perks, skills, karma and reputation back in place, so what it changes of
    /// them stays. The items are the guest's still: the host's never change.
    pub(crate) fn terminal_stage(&mut self, quest: FormId, stage: i32) -> bool {
        let Some(unit) = self.party.terminal_unit.take() else { return self.set_stage(quest, stage) };
        self.swap_host_self();
        let (acting, stats) = (self.party.acting.take(), self.party.stats.take());
        let body = std::mem::take(&mut self.party.body);
        self.party.terminal_staging = true;
        let karma = actor_value(self, FormId::PLAYER_REF, KARMA).unwrap_or(0.0);
        let set = self.set_stage(quest, stage);
        let gained = actor_value(self, FormId::PLAYER_REF, KARMA).unwrap_or(karma) - karma;
        if let Some(own) = self.party.host_self.as_mut() {
            own.karma += gained;
            own.staged = true;
        }
        self.party.terminal_staging = false;
        self.party.acting = acting;
        self.party.stats = stats;
        self.party.body = body;
        self.swap_host_self();
        self.party.terminal_unit = Some(unit);
        set
    }

    fn swap_host_self(&mut self) {
        let Some(own) = self.party.host_self.as_mut() else { return };
        std::mem::swap(&mut own.perks, &mut self.player.perks);
        std::mem::swap(&mut own.perk_order, &mut self.player.perk_order);
        // Shared faction standing never puts the guest's reputations in place (`Game::party_swap`).
        if !self.coop_standing.on {
            std::mem::swap(&mut own.reputation, &mut self.player.reputation);
            std::mem::swap(&mut own.reputation_hidden, &mut self.player.reputation_hidden);
        }
    }

    /// Search from the terminal and every menu entered here, even after spending a pass.
    fn terminal_leads_to(&mut self, guest: u8, reference: FormId, base: FormId, menu: FormId) -> bool {
        let mut seen = BTreeSet::from([base]);
        if let Some((_, menus)) = self.party.terminal_child.get(&guest).filter(|(r, _)| *r == reference) {
            seen.extend(menus);
        }
        let mut todo: Vec<_> = seen.iter().copied().collect();
        while let Some(t) = todo.pop() {
            if t == menu {
                return true;
            }
            for i in 0..terminal::item_count(self, t) {
                let Some(link) = terminal::item(self, t, i) else { continue };
                let Some(child) = link.submenu else { continue };
                if !seen.contains(&child) && terminal::listed(self, reference, t, i, true) {
                    seen.insert(child);
                    todo.push(child);
                }
            }
        }
        false
    }

    /// Whether this call is a guest's terminal script acting on its user, which the guest's own
    /// game did (module notes): it does nothing here.
    pub(crate) fn terminal_users_own(&self, ctx: &Ctx, args: &[ArgValue]) -> bool {
        if self.party.terminal_unit.as_ref().is_none_or(|u| *u != ctx.unit) {
            return false;
        }
        if USERS_OWN.contains(&ctx.opcode) || crate::coop_party::SCREEN_MENUS.contains(&ctx.opcode) {
            return true;
        }
        if ctx.opcode == START_CONVERSATION {
            return args.first().and_then(|a| a.value()).and_then(|v| v.as_form()) == Some(FormId::PLAYER_REF.0);
        }
        ctx.on == Some(FormId::PLAYER_REF)
            && self.data.table.get(ctx.opcode).is_none_or(|f| {
                let name = f.name.to_ascii_lowercase();
                !ON_PLAYER_RUNS.iter().any(|p| name.starts_with(p))
            })
    }
}
