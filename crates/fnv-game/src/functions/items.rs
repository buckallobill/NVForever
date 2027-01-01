//! Inventory functions over the Layer 4 world, with the OnAdd / OnEquip / OnUnequip
//! events of scripted items.

use super::{none, yes, Args, Ctx};
use crate::game::{event, menus, Game, InstKey};
use crate::trace::EventKind;
use fnv_script::vm::{Value, XVal};
use fnv_sim::forms::ItemKind;
use fnv_sim::inventory::Extra;
use fnv_sim::world::EquipLock;
use fnv_sim::FormId;

#[cfg(test)]
#[path = "container_inventory_count_tests.rs"]
mod container_inventory_count_tests;

#[cfg(test)]
#[path = "coop_story_strip_tests.rs"]
mod coop_story_strip_tests;

/// The items an item parameter stands for: the form itself, or every member of a form
/// list [documented: GECK wiki AddItem and RemoveItem notes, a form list applies the
/// count to each item in it].
fn items(g: &Game, item: FormId) -> Vec<FormId> {
    if g.data.sig(item).as_ref() == Some(b"FLST") {
        super::refs::list_members(g, item)
    } else {
        vec![item]
    }
}

/// A hide-message flag argument: non-zero hides the on-screen "added"/"removed" line
/// [documented: GECK wiki AddItem SilentlyAdd, RemoveItem HideMessageFlag,
/// AddItemHealthPercent MessageHiddenFlag, RemoveAllItems hideMessages].
fn hide_flag(a: &Args, i: usize) -> bool {
    a.num_or(i, 0.0) != 0.0
}

pub(crate) fn handles_source(name: &str) -> bool {
    name.eq_ignore_ascii_case("DuplicateAllItems")
}

// Catalogue-unnumbered. FunctionTable::ext_name also maps the measured command
// (schemas/script/command_opcodes.json) to this same named handler.
pub(crate) fn call_source(
    g: &mut Game,
    ctx: &Ctx,
    receiver: Option<Value>,
    name: &str,
    values: &[XVal],
) -> Option<Result<XVal, String>> {
    if !handles_source(name) {
        return None;
    }
    Some((|| {
        let from = match receiver {
            Some(value) => value.as_form().map(FormId).ok_or("invalid calling reference")?,
            None => ctx.self_ref.ok_or("DuplicateAllItems requires a calling reference")?,
        };
        let [XVal::Ref(to)] = values else {
            return Err("DuplicateAllItems expects one target reference".into());
        };
        let to = FormId(*to);
        let to_player = to == FormId::PLAYER_REF;
        // As with AddItem, the player already received the items during live play.
        if g.coop_replaying && to_player {
            return Ok(XVal::Num(0.0));
        }
        no_hand_out(g, to_player, |g| {
            story_items(g, ctx, |g| {
                duplicate_all_items(g, from, to)?;
                none()
            })
        })?;
        Ok(XVal::Num(0.0))
    })())
}

/// Copy all items to the one named target [documented: GECK wiki DuplicateAllItems].
/// FNV 1.4.0.525 retained both inventories (docs/spec-notes/ext-showoff.md,
/// w6d9_33_container_removeall_duplicateall_showoff_and_reset). That probe measures
/// counts only. Preserve ownership and condition, include quest and non-playable
/// items, clear worn state and run OnAdd once per base as for RemoveAllItems
/// [hypothesis]. Keep the existing item identity and save representation [design]:
/// scripted base cloning and the wiki's FO3 reload bug are not established for FNV.
pub(super) fn duplicate_all_items(g: &mut Game, from: FormId, to: FormId) -> Result<(), String> {
    g.settle_actor_sources();
    // Snapshot before any writes, including when both references are the same.
    // A planted explosive is reserved for its pending blast (Extra::live) [design].
    let source = g.world.inventory_mut(from).map_err(|e| e.to_string())?;
    let stacks: Vec<_> = source.free_iter().collect();
    let groups: Vec<_> = source.groups().filter(|(_, extra, _)| !extra.live).collect();
    let target = g.world.inventory_mut(to).map_err(|e| e.to_string())?;
    for &(item, count) in &stacks {
        target.count(item).checked_add(count).ok_or("DuplicateAllItems count overflow")?;
    }
    if stacks.is_empty() {
        return Ok(());
    }
    if stacks.iter().any(|&(item, _)| g.world.resolve_item(item).is_none()) {
        return Err("DuplicateAllItems encountered an unresolved item".into());
    }
    for (item, mut extra, count) in groups {
        extra.equipped = false;
        g.world.add_item_extra(to, item, count, extra).map_err(|e| e.to_string())?;
    }
    // Let even a reentrant handler see the complete copy.
    for &(item, count) in &stacks {
        g.emit(EventKind::ItemAdded { to, item, count, silent: false });
    }
    for (item, _) in stacks {
        g.item_event(to, item, event::ON_ADD, Some(Value::Ref(to.0)));
    }
    mark_item_menu_refresh(g);
    Ok(())
}

/// `Container.AddItem item count [silent]`: leveled lists resolve as in Layer 4; OnAdd
/// runs on the item's script [documented: GECK wiki AddItem, once per item in the count;
/// here once per call, hypothesis]. A `count` of `0` adds nothing and is a silent no-op
/// [hypothesis: matching RemoveItem count 0, #1113]; negative counts still fail with
/// `BadCount`.
/// The condition AddItem gives a weapon or armour (see [`add_item`]).
pub const ADDED_CONDITION: f32 = 0.999;

pub fn add_item(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    // Muted while co-op replays claimed stages: given live already, or a scene for a
    // player who wasn't there (`crate::coop_joint`) [design].
    if g.coop_replaying && ctx.subject() == Ok(FormId::PLAYER_REF) {
        // Owed if a stage's script gives it and it was not given live (`Game::coop_owe`).
        if let (Ok(item), Ok(count)) = (a.form(0), a.int(1)) {
            g.coop_owe(crate::coop_joint::OwedLine::Add { item, count, silent: hide_flag(a, 2) });
        }
        return none();
    }
    story_items(g, ctx, |g| add_item_now(g, ctx, a, false))
}

// Resolve mutable form lists when the stage pays, just as for an ordinary AddItem.
pub(crate) fn add_owed_item(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    story_items(g, ctx, |g| add_item_now(g, ctx, a, true))
}

// Only the host pays direct stage caps. For ordinary grants either game
// can be first. Match units already received, once per occurrence,
// even if the player has since spent them or the script gives more later.
fn stage_grant(g: &mut Game, ctx: &Ctx, to: FormId, item: FormId, count: i32) -> (i32, Option<crate::coop_story::HandOut>) {
    use crate::coop_story::{HandOut, HandOutKind};
    let Some((q, stage)) = g.coop_rewards.stage else { return (count, None) };
    if to != FormId::PLAYER_REF || count <= 0 || g.coop_rewards.choice.unit.is_none() {
        return (count, None);
    }
    if item == crate::coop_rewards::CAPS {
        return (0, None);
    }
    if ctx.quest != Some(q) || g.coop_rewards.choice.transferring || !g.story_counts(ctx)
        || g.world.forms.leveled(item).is_some()
        || g.world.forms.item(item).is_some_and(|f| matches!(f.kind, ItemKind::Note | ItemKind::CaravanCard))
        || g.data.caravan_cards.contains_key(&item)
    {
        return (count, None);
    }
    let count = g.coop_rewards.choice.local_count((q, stage), item, count);
    (count, Some(HandOut { item, count, kind: HandOutKind::Item, quest: Some(q), stage: Some(stage) }))
}

fn add_item_now(g: &mut Game, ctx: &Ctx, a: &Args, owed: bool) -> Result<Value, String> {
    let to = ctx.subject()?;
    let count = a.int(1)?;
    if count == 0 {
        return none();
    }
    let silent = hide_flag(a, 2);
    for item in items(g, a.form(0)?) {
        if owed && item == crate::coop_rewards::CAPS {
            continue;
        }
        let (count, grant) = stage_grant(g, ctx, to, item, count);
        if count == 0 {
            // A received gift emitted the inventory change but never ran OnAdd.
            if grant.is_some() {
                g.item_event(to, item, event::ON_ADD, Some(Value::Ref(to.0)));
            }
            continue;
        }
        // A weapon or armour given by AddItem comes at 99.9% of its health [observed: the
        // peer's jip-fifth rows, a 10mm pistol 79.92 of 80, leather armour 149.85 of 150].
        let condition = g.data.sig(item).filter(|s| s == b"WEAP" || s == b"ARMO").map(|_| ADDED_CONDITION);
        let added = match condition {
            Some(c) => g.world.add_item_at_condition(to, item, count, Some(c)),
            None => g.world.add_item(to, item, count),
        }
        .map_err(|e| e.to_string())?;
        if let Some(h) = grant {
            g.coop_rewards.choice.granted(&h);
            g.coop_story.terminal_grants.push((h, Extra { condition, ..Extra::default() }));
        }
        for (i, n) in added {
            g.emit(EventKind::ItemAdded { to, item: i, count: n, silent });
            g.item_event(to, i, event::ON_ADD, Some(Value::Ref(to.0)));
        }
    }
    review_equipment(g, to);
    mark_item_menu_refresh(g);
    none()
}

/// Request a one-shot menu refresh when `AddItem` or `AddItemHealthPercent` runs while
/// an inventory, container, or barter menu is open, keeping `MenuModel` aligned with
/// `World` [design; Stewie's Tweaks 9.70 public changelog]; `RemoveItem` and `RemoveMe` too,
/// for a bought item whose OnAdd takes it away again (#10010) [design].
fn mark_item_menu_refresh(g: &mut Game) {
    if g.menu_open(menus::INVENTORY) || g.menu_open(menus::CONTAINER) || g.menu_open(menus::BARTER) {
        g.gaps.jip3.refresh_items_list = true;
    }
}

/// An actor given something by AddItem equips the best armour and weapon it has
/// (`fnv_sim::World::review_equipment`) [documented: GECK wiki AddItem notes], and by
/// AddItemHealthPercent too [hypothesis, #10225]: OnEquip and OnUnequip run for what changed (owner's playtest list 7 item 12: Trudy is given a
/// shotgun by VMS16 stage 70 and fought unarmed).
pub fn review_equipment(g: &mut Game, actor: FormId) {
    review_equipment_for(g, actor, "given an item");
}

/// A living actor whose inventory the player changed in the container menu (a
/// companion's trade screen: his outfit taken, armour given) reviews it as AddItem makes
/// him, once the menu closes: he wears the best armour and holds the best weapon he
/// carries (#6092: Boone, his Merc Grunt outfit taken, stayed unarmoured with armour in his
/// pack until a cell change). Whether the original reviews on every trade or only when
/// items are added is observer check 6092-companion-trade-rearm [hypothesis]; the review itself is AddItem's.
pub fn review_after_trade(g: &mut Game, actor: FormId) {
    if actor == FormId::PLAYER_REF || g.is_dead(actor) {
        return;
    }
    review_equipment_for(g, actor, "his inventory changed in the container menu");
}

fn review_equipment_for(g: &mut Game, actor: FormId, why: &str) {
    let changed = g.world.review_equipment(actor);
    if changed.is_empty() {
        return;
    }
    for (item, off) in changed {
        tracing::info!("equipment review: {} {actor} equips {} {item} ({why}){}", g.data.name(actor), g.data.name(item), if off.is_empty() { String::new() } else { format!(" in place of {}", off.iter().map(|o| g.data.name(*o)).collect::<Vec<_>>().join(", ")) });
        for u in off {
            g.item_event(actor, u, event::ON_UNEQUIP, Some(Value::Ref(actor.0)));
        }
        g.equip_events(actor, item, false);
    }
    g.sync_actor_effects(actor);
}

/// `Container.RemoveItem item count [hideMessage]`: the items are destroyed. The
/// opening's `player.RemoveItem` of the Pip-Boy 3000 and its glove passes 1 [observed:
/// FalloutNV.esm scripts, decompiled]. A count of 0 removes nothing and the script goes
/// on [observed: observer check 44, capture o5_00: `player.RemoveItem` of Stimpaks and
/// caps with 0 left both counts as they were and the next line ran]; Loyal's reward line
/// (INFO 0x0010A1BF) passes one when Nellis' arrays are not all fixed (#1113).
pub fn remove_item(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    story_items(g, ctx, |g| remove_item_now(g, ctx, a))
}

fn remove_item_now(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let from = ctx.subject()?;
    let count = a.int(1)?;
    if count == 0 {
        return none();
    }
    let silent = hide_flag(a, 2);
    let player = from == FormId::PLAYER_REF;
    for item in items(g, a.form(0)?) {
        // Given back already as a co-op guest, when a claimed stage replays (`crate::coop_loans`).
        let count = if player && g.coop_replaying && count > 0 { count - g.coop_given_back_live(item, count, ctx.quest) } else { count };
        if count == 0 {
            continue;
        }
        let n = g.world.remove_item(from, item, count).map_err(|e| e.to_string())?;
        if n > 0 {
            g.emit(EventKind::ItemRemoved { from, item, count: n, silent });
        }
        if player {
            g.coop_item_taken(item, count, n);
        }
    }
    mark_item_menu_refresh(g);
    none()
}

/// `Container.GetItemCount item`: how many are carried; for a form list, the sum over its
/// members [documented: GECK wiki GetItemCount notes]. Notes do not count ("does not
/// work with Notes" [documented: same notes]; observed 0 for a holotape just added,
/// capture `fa_batch3_actions`).
pub fn get_item_count(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let of = ctx.subject()?;
    let mut n = 0;
    for item in items(g, a.form(0)?) {
        if g.data.sig(item).as_ref() == Some(b"NOTE") {
            continue;
        }
        n += g.world.item_count(of, item).map_err(|e| e.to_string())?;
    }
    Ok(Value::Num(n as f64))
}

/// `RemoveAllItems [target] [retainOwnership] [hideMessages]`: into the target
/// container, or destroyed. Moved items keep their owner only with retainOwnership
/// non-zero [documented: GECK wiki RemoveAllItems] (`fnv_sim::World::transfer_all_owned`).
///
/// Moved items run their OnAdd in the target, once per stack as AddItem's once per call
/// [hypothesis: OnAdd "runs when the object is added to a container", GECK wiki OnAdd;
/// Ringo's Caravan Deck relies on it: its OnAdd moves the spare deck's 54 cards to the
/// player with RemoveAllItems and each card's OnAdd runs AddCardToPlayer, caravan.md §2].
pub fn remove_all_items(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    if guest_story_strip(g, ctx, a) {
        return none();
    }
    let to_player = a.opt_form(0) == Some(FormId::PLAYER_REF);
    // A personal hold has its own save record. Story undo must not debit the return.
    if g.coop_guest && to_player && ctx.subject().is_ok_and(|from| g.coop_checked.contains_key(&from)) {
        return remove_all_items_now(g, ctx, a);
    }
    no_hand_out(g, to_player, |g| story_items(g, ctx, |g| remove_all_items_now(g, ctx, a)))
}

/// Co-op: a guest's own script running a whole-gear strip (Dead Money's, Hidden Valley's) or
/// Dead Money's way out. The guest's gear goes to the same hold the host's word uses
/// (`Game::coop_check_in`), so whichever comes second takes nothing and gives nothing, and the
/// host's container is never touched. A link without weapon checks takes nothing. True when
/// this was such a call and is done.
///
/// Not counted as the host's story (`story_items`): the hold gives the gear back, and the
/// guest's save would give it back a second time for a story that took it [design].
fn guest_story_strip(g: &mut Game, ctx: &Ctx, a: &Args) -> bool {
    if !g.coop_guest {
        return false;
    }
    let (Ok(from), Some(to)) = (ctx.subject(), a.opt_form(0)) else { return false };
    if from == FormId::PLAYER_REF && to != from && g.is_strip_container(to) {
        let shares = g.coop_accepts_strip(to);
        if shares && !g.coop_skip_weapon_checks && !g.coop_checked.contains_key(&to) {
            g.coop_check_in(to, -1, None);
        }
        return true;
    }
    if to == FormId::PLAYER_REF && to != from && g.is_strip_container(from) {
        g.coop_check_out_at_way_out(from);
        return true;
    }
    false
}

/// Co-op: a container that gives the player everything it holds (a checkpoint giving the
/// player's own items back: Dead Money's SCPT 0x01013FB4, a casino's door) hands the
/// guests nothing (`crate::coop_rewards`): what it gives was the player's (
/// the way out of the Sierra Madre handed the host's own items out as NVDLC01MQ03's)
/// [design].
fn no_hand_out(g: &mut Game, to_player: bool, f: impl FnOnce(&mut Game) -> Result<Value, String>) -> Result<Value, String> {
    let on = g.coop_rewards.on;
    let transferring = g.coop_rewards.choice.transferring;
    if to_player {
        g.coop_rewards.on = false;
        g.coop_rewards.choice.transferring = true;
    }
    let r = f(g);
    g.coop_rewards.on = on;
    g.coop_rewards.choice.transferring = transferring;
    r
}

/// The Tops trigger (SCPT 0x001287E2) returns the player's locker 0x00127D84
/// with RemoveAllItems. Its typed companion returns can also target the player.
/// On a guest, consume only its personal check or strip and leave checkpoint lockers
/// alone, even if the host has already returned that player's gear.
fn guest_checkpoint_return(g: &mut Game, ctx: &Ctx, from: FormId) -> bool {
    if !g.coop_guest {
        return false;
    }
    if g.coop_checked.contains_key(&from) {
        let n = g.coop_check_out_at_way_out(from);
        if n > 0 {
            tracing::info!("co-op: the checkpoint {from} gives this player's own back by its own script: {n} item(s)");
        }
        return true;
    }
    g.is_strip_container(from) || ctx.self_ref.and_then(|r| g.ref_script(r)).is_some_and(|s| g.coop_services().checkpoints.contains(&s))
}

fn remove_all_items_now(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let from = ctx.subject()?;
    let silent = hide_flag(a, 2);
    let keep_owner = a.num_or(1, 0.0) != 0.0;
    let mut added = Vec::new();
    let stacks = match a.opt_form(0) {
        Some(to) => {
            if to == FormId::PLAYER_REF && guest_checkpoint_return(g, ctx, from) {
                return none();
            }
            let moved = g.world.transfer_all_owned(from, to, keep_owner).map_err(|e| e.to_string())?;
            // Dead Money's way out tells the guests even with no record of the strip: a host
            // that loaded a save since has none, and its guests still hold theirs.
            if to == FormId::PLAYER_REF && !g.coop_guest && (g.coop_checkpoint_holds.remove(&from) || (g.coop_effects.is_some() && g.coop_dead_money_strip() == Some(from))) {
                g.coop_checkpoints.push((from, -1, None, true));
            }
            // The host announces its player's strip into a container the scripts strip the player
            // into (`Game::is_strip_container`: Hidden Valley's and Dead Money's among them). Only
            // those give a guest's gear back when they are opened, so a call with a target the
            // scan cannot name (a mod's stash in a variable) takes no guest's gear.
            if from == FormId::PLAYER_REF && to != from && !g.coop_guest && g.coop_effects.is_some() && g.is_strip_container(to) {
                // An empty Valley locker starts no party. Still tell guests
                // when it opens, since their own script may have taken gear.
                if !moved.is_empty() || g.data.by_edid("HVStripContainer") != Some(to) {
                    g.coop_checkpoints.push((to, -1, None, false));
                }
                g.coop_checkpoint_holds.insert(to);
            }
            for &(item, count) in &moved {
                g.emit(EventKind::ItemAdded { to, item, count, silent });
                added.push((to, item));
            }
            moved
        }
        None => g.world.remove_all_items(from).map_err(|e| e.to_string())?,
    };
    for (item, count) in stacks {
        g.emit(EventKind::ItemRemoved { from, item, count, silent });
    }
    for (to, item) in added {
        g.item_event(to, item, event::ON_ADD, Some(Value::Ref(to.0)));
    }
    own_checkpoint_back(g, from, a.opt_form(0));
    none()
}

/// `actor.EquipItem item [NoUnequipFlag] [HideEquipMessage]`. EquipItem takes away a
/// NoEquip lock UnequipItem put on the item; with NoUnequipFlag 1 the item is locked on:
/// neither the actor nor the player's inventory can take it off, and nothing else goes
/// into its slot, until UnequipItem [documented: GECK wiki EquipItem]
/// (`fnv_sim::EquipLock`). A slot held by a locked item refuses the item [documented:
/// same page], silently as a non-aborting no-op [observed 2026-11-25: w6d7p2_28 &
/// w6d7p2_29].
pub fn equip_item(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let actor = ctx.subject()?;
    let item = a.form(0)?;
    // While co-op replays claimed stages: the EquipItem of an item the same stage owes
    // waits with it (`Game::coop_owe`); the player does not hold it yet.
    if g.coop_replaying && actor == FormId::PLAYER_REF {
        g.coop_owe(crate::coop_joint::OwedLine::Equip { item, no_unequip: hide_flag(a, 1), hidden: hide_flag(a, 2) });
    }
    if g.handled(crate::ext_state::nvse_showoff::ON_PRE_ACTIVATE_INVENTORY_ITEM_ALT)
        && g.world.item_count(actor, item).unwrap_or(0) > 0
        && !(crate::ext_calls::EXTENDER.pre_activate_inventory_item_alt)(g, actor, item, 0, true)
    {
        return none();
    }
    if g.world.equip_lock(actor, item) == Some(EquipLock::NoEquip) {
        g.world.lock_equip(actor, item, None).map_err(|e| e.to_string())?;
    }
    g.itr_before_weapon_equip(actor, item, fnv_sim::inventory::Pick::ANY, true);
    let e = match g.world.equip_scripted(actor, item) {
        Ok(e) => e,
        // These scripted EquipItem refusals continue the calling script [observed 2026-11-25:
        // w6d7p2_28_equip_pa_broken_unowned_settled & w6d7p2_29_equip_locks_settled].
        Err(fnv_sim::world::SimError::NoPowerArmorTraining(_)) => {
            super::player::refuse_power_armor(g);
            return none();
        }
        Err(
            fnv_sim::world::SimError::NotCarried { .. }
            | fnv_sim::world::SimError::EquipLocked { .. },
        ) => return none(),
        // Silent refusal for non-items or non-equippable forms [hypothesis].
        Err(fnv_sim::world::SimError::NotAnItem(_) | fnv_sim::world::SimError::NotEquippable(_)) => return none(),
        Err(e) => return Err(e.to_string()),
    };
    if !e.consumed && hide_flag(a, 1) {
        g.world.lock_equip(actor, item, Some(EquipLock::NoUnequip)).map_err(|e| e.to_string())?;
    }
    if !e.consumed && actor == FormId::PLAYER_REF {
        g.script_worn.insert(item, hide_flag(a, 1));
        // A script that puts a weapon in the player's hand is named in the log: after a
        // hotkey swap, a mod's equip handler putting the old weapon back reads as the
        // engine's own otherwise (#9038).
        if g.world.resolve_item(item).is_some_and(|it| it.kind == fnv_sim::forms::ItemKind::Weapon) {
            tracing::info!("script: {} equips {} ({item}) on the player (EquipItem), taking off {:?}", ctx.unit, g.data.name(item), e.unequipped);
        }
    }
    for u in e.unequipped {
        g.item_event(actor, u, event::ON_UNEQUIP, Some(Value::Ref(actor.0)));
    }
    // The actor's own OnActorEquip runs before the item counts as equipped, for an aid
    // item used up too (`Game::equip_events`).
    g.equip_events(actor, item, e.consumed);
    if e.consumed {
        // An aid item is consumed: it is used as from the inventory (Game::consume), with
        // potency and the addiction roll [documented: GECK wiki EquipItem, "the item is
        // treated as though it were used normally"].
        // The hide-equip-message flag also hides its "removed" line [hypothesis].
        g.emit(EventKind::ItemRemoved { from: actor, item, count: 1, silent: hide_flag(a, 2) });
        // A skill book is read (`crate::books`) [hypothesis: as from the inventory].
        if g.read_book(actor, item).is_none() {
            g.ingest(actor, item);
        }
    }
    // A worn enchantment takes hold at once (`crate::abilities`).
    g.sync_actor_effects(actor);
    none()
}

/// `actor.UnequipItem item [NoEquipFlag] [HideEquipMessage]`. UnequipItem takes away a
/// NoUnequip lock EquipItem put on; with NoEquipFlag 1 the item is locked off until
/// EquipItem [documented: GECK wiki UnequipItem] (`fnv_sim::EquipLock`). The page's note
/// that companions ignore the flag is not modelled: a fighting NPC takes up its best weapon
/// again (`crate::style_weapon`), but not one locked off.
/// HideEquipMessage has nothing to hide: the engine shows no equip lines.
pub fn unequip_item(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let actor = ctx.subject()?;
    let item = a.form(0)?;
    // Scripted UnequipItem dispatches ShowOff:OnPreActivateInventoryItemAlt (with
    // bEquipping = 1) and honors SetFunctionValue 0 veto [observed: 2026-11-24,
    // Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE 184, GSDocMitchellHouse
    // (0x00103DF9), 10 official base masters,
    // `tools/capture/nvse/catalogs/wave6d1_pre_activate_inv_alt_unequip.json` probes
    // `w6d1_15_pre_activate_inv_aid_and_unequip` and
    // `w6d1p3_15_unequip_alt_beq_and_veto`: `pre=1|veto(eq=1,n=1,bEq=1)|alw(eq=0,n=2,bEq=1)`;
    // no DLL, PDB, or third-party source consulted].
    if g.handled(crate::ext_state::nvse_showoff::ON_PRE_ACTIVATE_INVENTORY_ITEM_ALT)
        && g.world.get(actor).ok().and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.is_equipped(item))
        && !(crate::ext_calls::EXTENDER.pre_activate_inventory_item_alt)(g, actor, item, 0, true)
    {
        return none();
    }
    take_off(g, actor, item)?;
    if hide_flag(a, 1) {
        g.world.lock_equip(actor, item, Some(EquipLock::NoEquip)).map_err(|e| e.to_string())?;
    }
    g.sync_actor_effects(actor);
    none()
}

/// `actor` takes `item` off, locked on or not, with its events (UnequipItem; a co-op loan
/// taken back, `crate::coop_loans`). The caller syncs the actor's effects.
pub(crate) fn take_off(g: &mut Game, actor: FormId, item: FormId) -> Result<(), String> {
    if g.world.equip_lock(actor, item) == Some(EquipLock::NoUnequip) {
        g.world.lock_equip(actor, item, None).map_err(|e| e.to_string())?;
    }
    // xNVSE OnActorUnequip / OnUnequip fires PRE-unequip (`GetEquipped == 1`) with null
    // calling reference (`GetSelfAlt == 0`) [observed: `w6d1_08_on_actor_equip_unequip_aliases`].
    let was_equipped = g.world.get(actor).ok().and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.is_equipped(item));
    if was_equipped {
        g.dispatch_event("onactorunequip", vec![fnv_script::vm::XVal::Ref(actor.0), fnv_script::vm::XVal::Ref(item.0)], None);
    }
    g.itr_before_weapon_unequip(actor, item);
    if g.world.unequip(actor, item).map_err(|e| e.to_string())? {
        g.item_block_only(actor, item, event::ON_UNEQUIP, Some(Value::Ref(actor.0)));
        g.queue_code_mod_event(crate::code_mod::Event::Equip { actor, item, equipped: false });
    }
    if actor == FormId::PLAYER_REF {
        g.script_worn.remove(&item);
    }
    Ok(())
}

/// `actor.GetEquipped item`: 1 when the actor has the item equipped; for a form list,
/// when any member is [documented: GECK wiki GetEquipped notes]. An NPC has its outfit
/// and weapon equipped once it has been loaded (`fnv_sim::World::outfit`).
pub fn get_equipped(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let actor = ctx.subject()?;
    let mut wanted = items(g, a.form(0)?);
    if let Some(hit) = g.coop_perk_hit.filter(|h| ctx.in_condition && h.actor == actor) {
        if wanted.contains(&hit.weapon) {
            return yes(true);
        }
        // A mixed list can still match armour, but never a different stand-in weapon.
        wanted.retain(|&i| g.world.resolve_item(i).is_none_or(|f| f.kind != ItemKind::Weapon));
        if wanted.is_empty() {
            return yes(false);
        }
    }
    // A co-op guest's shot, run as the player's: the weapon it was fired with
    // is what the player has equipped as far as weapons go.
    if let Some(w) = g.shot_for_player.filter(|_| actor == FormId::PLAYER_REF) {
        if wanted.contains(&w) {
            return yes(true);
        }
        if wanted.iter().all(|&i| g.world.forms.item(i).is_some_and(|f| f.kind == fnv_sim::forms::ItemKind::Weapon)) {
            return yes(false);
        }
    }
    let s = g.world.get(actor).map_err(|e| e.to_string())?;
    yes(s.inventory.as_ref().is_some_and(|i| wanted.iter().any(|&w| i.is_equipped(w))))
}

/// The condition of the equipped weapon in percent [documented: GECK wiki
/// GetWeaponHealthPerc]: its stack's condition, 100 for an undamaged one or with no
/// weapon equipped [hypothesis for "no weapon": the capture saves never reached the
/// tutorial stage that fires below 25 although a new character starts unarmed,
/// layer5-captures.md §2 (CGTutorial stage 218 not done)].
pub fn get_weapon_health_perc(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let actor = ctx.subject()?;
    let forms = g.world.forms;
    let s = g.world.get(actor).map_err(|e| e.to_string())?;
    let cond = s.inventory.as_ref().and_then(|inv| {
        inv.groups()
            .find(|(item, e, _)| e.equipped && forms.item(*item).is_some_and(|i| i.kind == fnv_sim::forms::ItemKind::Weapon))
            .map(|(_, e, _)| e.condition.unwrap_or(1.0))
    });
    Ok(Value::Num(cond.unwrap_or(1.0) as f64 * 100.0))
}

/// `RemoveMe [container]`: the calling inventory item leaves the container holding it
/// (one of the stack); with a container, a copy goes there. It acts like a return
/// [documented: catalogue summary and notes of RemoveMe]. The item's script instance is
/// dropped when the holder has none of the item left (a later copy starts fresh
/// [hypothesis: a copy does not keep the variables, catalogue notes]). No "removed" line
/// shows [documented: GECK wiki RemoveMe, "does not display the "xxx has been removed."
/// message"; 88 of the shipped calls are in `OnAdd player` blocks]; nor an "added" line
/// for the copy [hypothesis: one silent move; capture asked].
pub fn remove_me(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let Some(key @ InstKey::Item { holder, item }) = ctx.inst else {
        return Err("RemoveMe outside the script of an inventory item".into());
    };
    let n = g.world.remove_item(holder, item, 1).map_err(|e| e.to_string())?;
    if n > 0 {
        g.emit(EventKind::ItemRemoved { from: holder, item, count: n, silent: true });
    }
    if let Some(to) = a.opt_form(0) {
        for (i, c) in g.world.add_item(to, item, 1).map_err(|e| e.to_string())? {
            g.emit(EventKind::ItemAdded { to, item: i, count: c, silent: true });
        }
    }
    if g.world.item_count(holder, item).unwrap_or(0) == 0 {
        g.scripted_item_removed(key);
    }
    mark_item_menu_refresh(g);
    g.request_return();
    none()
}

impl Game<'_> {
    /// The weapon `actor` has equipped ([`equipped_weapon`]).
    pub fn weapon_equipped(&mut self, actor: FormId) -> Option<FormId> {
        equipped_weapon(self, actor)
    }
}

/// The weapon an actor has equipped, if any (including `TempCloneForm` weapons).
pub fn equipped_weapon(g: &mut Game, actor: FormId) -> Option<FormId> {
    if let Some(hit) = g.coop_perk_hit.filter(|h| h.actor == actor) {
        return Some(hit.weapon);
    }
    let forms = g.world.forms;
    let clones = &g.clones;
    let s = g.world.get(actor).ok()?;
    let inv = s.inventory.as_ref()?;
    inv.equipped().into_iter().find(|&i| {
        let mut orig = i;
        for _ in 0..16 {
            let Some(&p) = clones.get(&orig) else { break };
            orig = p;
        }
        forms.item(orig).is_some_and(|it| it.kind == ItemKind::Weapon)
    })
}

/// Inventory form types by the codes RemoveAllTypedItems takes. 40 is the weapons
/// [documented: GECK wiki RemoveAllTypedItems example]; the other codes follow the
/// form type numbering published for this engine by the script extender community
/// [hypothesis: not checked against a source we can cite here; the shipped scripts pass
/// 24, 26, 31, 40, 41 and 47 together to empty an inventory, observed].
pub fn form_type_code(sig: &[u8; 4]) -> Option<i32> {
    Some(match sig {
        b"ARMO" => 24,
        b"BOOK" => 25,
        b"INGR" => 29,
        b"LIGH" => 30,
        b"MISC" => 31,
        b"WEAP" => 40,
        b"AMMO" => 41,
        b"KEYM" => 46,
        b"ALCH" => 47,
        b"NOTE" => 49,
        _ => return None,
    })
}

/// `container.RemoveAllTypedItems [target] [retainOwnership] [suppressMessages]
/// [typeCode] [exceptionList]` [documented: GECK wiki RemoveAllTypedItems]: the items
/// of the form type (all with no code or −1, none with 0) leave the container, except
/// non-playable biped items, members of the exception list and, from the player, quest
/// items. With a target they move there keeping their condition (and their owner with
/// the retain flag, otherwise the owner is cleared); without one they are destroyed.
pub fn remove_all_typed_items(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let to_player = a.opt_form(0) == Some(FormId::PLAYER_REF);
    if g.coop_guest && a.opt_form(0).is_some() && ctx.subject().is_ok_and(|from| from == FormId::PLAYER_REF || (to_player && g.coop_checked.contains_key(&from))) {
        return remove_all_typed_items_now(g, ctx, a);
    }
    no_hand_out(g, to_player, |g| story_items(g, ctx, |g| remove_all_typed_items_now(g, ctx, a)))
}

/// Co-op: what a guest's game may not move. A checkpoint's typed hand-over is the guest's
/// own and is held for it first ([`remove_all_typed_items_now`]); any other hand-over of
/// the guest's items, and anything of the host's companions (the Tops' frisking trigger
/// puts them into their own lockers, SCPT 0x001287E2), stays where it is: the containers
/// and the companions are the host's [design: a guest's line never takes a guest's or a
/// host companion's items into the host's containers]. A container giving things to the
/// player outside a checkpoint is not refused.
fn guest_hand_over_refused(g: &Game, from: FormId, to: Option<FormId>) -> bool {
    g.coop_guest && to != Some(FormId::PLAYER_REF) && (from == FormId::PLAYER_REF || to.is_some())
}

/// Co-op: a guest's own line can run a casino's weapon check with the host elsewhere (the
/// Tops greeter activates SCPT 0x001287E2). The guest holds its own weapons under
/// the locker reference (`Game::coop_check_in`). Both typed and untyped returns
/// use [`guest_checkpoint_return`] [observed: pair run n95o2, FalloutNV.esm].
/// Only the host records checkpoints for the guests (`Game::coop_checkpoints`).
fn remove_all_typed_items_now(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let from = ctx.subject()?;
    let to = a.opt_form(0);
    let code = a.num(3).map(|c| c as i32).unwrap_or(-1);
    let except_list = a.opt_form(4);
    if g.coop_guest {
        if let Some(container) = to.filter(|_| from == FormId::PLAYER_REF && code != 0) {
            if code == -1 && (g.coop_skip_weapon_checks || g.is_strip_container(container)) {
                return none();
            }
            if crate::coop::is_typed_weapon_check(code) && g.coop_weapons_checked(container) {
                return none();
            }
            g.coop_check_in(container, code, except_list);
            return none();
        }
        if to == Some(FormId::PLAYER_REF) && guest_checkpoint_return(g, ctx, from) {
            return none();
        }
    }
    if guest_hand_over_refused(g, from, to) {
        return none();
    }
    let weapon_target = to.filter(|_| from == FormId::PLAYER_REF && crate::coop::is_typed_weapon_check(code));
    let except = except_list.map(|l| super::refs::list_members(g, l)).unwrap_or_default();
    let how = RemoveAll { to, retain: a.num_or(1, 0.0) != 0.0, silent: hide_flag(a, 2), code, except, quest_items: false, unplayable: false };
    remove_all_inner(g, from, &how, weapon_target)?;
    if !g.coop_guest && code != 0 {
        // Co-op: the player's weapons put away (a checkpoint's container) are put away for
        // the guests too. Only weapons: code -1 (a mod's stash of everything) would read as
        // the story's strip ([`remove_all_items`]). The host's choice still counts for a
        // later entrant, even with an empty locker. Only a live party needs the event.
        if let Some(target) = weapon_target.filter(|&target| target != from && valid_locker(g, target) && !g.is_strip_container(target)) {
            g.coop_checkpoint_holds.insert(target);
            if g.coop_effects.is_some() {
                g.coop_checkpoints.push((target, code, except_list, false));
            }
        }
        // The checkpoint giving the player's things back by type, as the Fort's gate does
        // (`<container>.RemoveAllTypedItems player 1 1`, SCPT 0x00164763): the
        // guests get theirs back too.
        if to == Some(FormId::PLAYER_REF) && g.coop_checkpoint_holds.remove(&from) {
            g.coop_checkpoints.push((from, -1, None, true));
        }
    }
    own_checkpoint_back(g, from, to);
    none()
}

/// An empty check still counts, but opening a placed locker would roll its loot.
fn valid_locker(g: &Game, target: FormId) -> bool {
    match g.world.peek(target) {
        Some(state) => !state.deleted() && state.inventory.is_some(),
        None => g.world.placed.get(target).is_some_and(|p| g.world.forms.entries(p.base).is_some()),
    }
}

/// A checkpoint giving the player's things back in a game that is no guest's (its own world's
/// way out, as Dead Money's return trigger, SCPT 0x01013FB4, after a solo load that kept the
/// strip, `Game::coop_strip_kept_on_solo_load`): what this player handed over to it as a guest
/// is held by the game, not in the container, so it comes back with the container's own, and
/// nobody is soft-locked without their gear [design, owner 2026-12-09: strip kept on a solo
/// load only with shared progression at that quest state, so nobody is soft-locked].
fn own_checkpoint_back(g: &mut Game, from: FormId, to: Option<FormId>) {
    if to == Some(FormId::PLAYER_REF) && !g.coop_guest && g.coop_checked.contains_key(&from) {
        let n = g.coop_check_out(from);
        if n > 0 {
            tracing::info!("co-op: the checkpoint {from} gives this player's own back at its way out: {n} item(s)");
        }
    }
}

/// What RemoveAllTypedItems and ShowOff's RemoveAllItemsShowOff take: the target, the
/// owner kept, the messages hidden, the form type code (-1 any, 0 none), the exceptions,
/// and whether the player's quest items and non-playable biped items go too.
#[derive(Debug, Clone, Default)]
pub struct RemoveAll {
    pub to: Option<FormId>,
    pub retain: bool,
    pub silent: bool,
    pub code: i32,
    pub except: Vec<FormId>,
    pub quest_items: bool,
    pub unplayable: bool,
}

/// The items `how` picks leave `from` (module notes of [`remove_all_typed_items`]).
pub fn remove_all(g: &mut Game, from: FormId, how: &RemoveAll) -> Result<(), String> {
    remove_all_inner(g, from, how, None)
}

fn remove_all_inner(g: &mut Game, from: FormId, how: &RemoveAll, mut validate: Option<FormId>) -> Result<(), String> {
    let (to, retain, silent, code) = (how.to, how.retain, how.silent, how.code);
    if code == 0 {
        return Ok(());
    }
    let except = &how.except;
    let forms = g.world.forms;
    let stacks: Vec<(FormId, i32)> = {
        let s = g.world.get(from).map_err(|e| e.to_string())?;
        s.inventory.as_ref().map(|i| i.iter().collect()).unwrap_or_default()
    };
    for (item, n) in stacks {
        if g.world.resolve_item(item).is_none() {
            continue;
        }
        if (g.world.effective_non_playable_biped(item) && !how.unplayable) || except.contains(&item) {
            continue;
        }
        if from == FormId::PLAYER_REF && !how.quest_items && g.world.is_quest_item(item) {
            continue;
        }
        if code != -1 && forms.sig(g.unclone(item)).as_ref().and_then(form_type_code) != Some(code) {
            continue;
        }
        // Validate a weapon destination once, just before the first eligible stack leaves.
        if let Some(target) = validate.take() {
            g.world.inventory_mut(target).map_err(|e| e.to_string())?;
        }
        let groups = fnv_sim::inventory::unequipped(g.world.inventory_mut(from).map_err(|e| e.to_string())?.take(item, n));
        g.emit(EventKind::ItemRemoved { from, item, count: n, silent });
        if let Some(to) = to {
            for (mut extra, c) in groups {
                if !retain {
                    extra.owner = None;
                }
                g.world.add_item_extra(to, item, c, extra).map_err(|e| e.to_string())?;
            }
            g.emit(EventKind::ItemAdded { to, item, count: n, silent });
        }
    }
    Ok(())
}

/// `container.AddItemHealthPercent item count health [hidden]`: AddItem with the items
/// at that condition (a fraction, 0.85 for 85%) [documented: catalogue notes]. A
/// leveled list resolves as AddItem, its items at the given condition rather than the
/// list's own (`World::add_item_at_condition`). A `count` of `0` adds nothing and is a
/// silent no-op [hypothesis: matching RemoveItem count 0, #1113]; negative counts still
/// fail with `BadCount`. An actor given an item so reviews what it wears as after AddItem
/// ([`review_equipment`]) [hypothesis: the wiki writes the review for AddItem only; Tale of
/// Two Wastelands' DLC04NadineToCathDoor package takes Nadine's outfit and gives another
/// with this function, and no script equips it, observed; #10225].
pub fn add_item_health_percent(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    // Muted while co-op replays claimed stages, as [`add_item`] is: given live already
    // (`crate::coop_joint`) [design].
    if g.coop_replaying && ctx.subject() == Ok(FormId::PLAYER_REF) {
        if let (Ok(item), Ok(count), Ok(health)) = (a.form(0), a.int(1), a.num(2)) {
            g.coop_owe(crate::coop_joint::OwedLine::AddHealth { item, count, health, hidden: hide_flag(a, 3) });
        }
        return none();
    }
    story_items(g, ctx, |g| add_item_health_percent_now(g, ctx, a))
}

fn add_item_health_percent_now(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let to = ctx.subject()?;
    let item = a.form(0)?;
    let (count, grant) = stage_grant(g, ctx, to, item, a.int(1)?);
    if count == 0 {
        if grant.is_some() {
            g.item_event(to, item, event::ON_ADD, Some(Value::Ref(to.0)));
        }
        return none();
    }
    let health = a.num(2)?.clamp(0.0, 1.0) as f32;
    if g.world.forms.leveled(item).is_some() {
        let silent = hide_flag(a, 3);
        let added = g.world.add_item_at_condition(to, item, count, (health < 1.0).then_some(health)).map_err(|e| e.to_string())?;
        for (i, n) in added {
            g.emit(EventKind::ItemAdded { to, item: i, count: n, silent });
            g.item_event(to, i, event::ON_ADD, Some(Value::Ref(to.0)));
        }
        review_equipment(g, to);
        mark_item_menu_refresh(g);
        return none();
    }
    let extra = Extra { condition: (health < 1.0).then_some(health), ..Extra::default() };
    g.world.add_item_extra(to, item, count, extra).map_err(|e| e.to_string())?;
    if let Some(h) = grant {
        g.coop_rewards.choice.granted(&h);
        g.coop_story.terminal_grants.push((h, extra));
    }
    g.emit(EventKind::ItemAdded { to, item, count, silent: hide_flag(a, 3) });
    g.item_event(to, item, event::ON_ADD, Some(Value::Ref(to.0)));
    review_equipment(g, to);
    mark_item_menu_refresh(g);
    none()
}

fn set_weapon_condition(g: &mut Game, actor: FormId, f: impl Fn(f32) -> f32) -> Result<(), String> {
    let w = equipped_weapon(g, actor).ok_or("no weapon equipped")?;
    let inv = g.world.inventory_mut(actor).map_err(|e| e.to_string())?;
    inv.map_equipped(w, |e| {
        let c = f(e.condition.unwrap_or(1.0)).clamp(0.0, 1.0);
        Extra { condition: (c < 1.0).then_some(c), ..e }
    });
    Ok(())
}

/// `actor.ModWeaponHealthPerc amount`: the equipped weapon's condition changes by
/// `amount` percentage points [hypothesis: the unit of GetWeaponHealthPerc], within
/// 0–100.
pub fn mod_weapon_health_perc(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let actor = ctx.subject()?;
    let d = a.num(0)? as f32 / 100.0;
    set_weapon_condition(g, actor, |c| c + d)?;
    none()
}

/// `actor.SetWeaponHealthPerc percent`: the equipped weapon's condition.
pub fn set_weapon_health_perc(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let actor = ctx.subject()?;
    // Caps at (base_health - 1) / base_health (e.g. 79/80 = 98.75%, 199/200 = 99.50%,
    // 599/600 = 99.83%, 999/1000 = 99.90%) [observed: 2026-11-25, FNV 1.4.0.525 + JIP LN
    // 57.30, w6d9_41_weapon_health_perc_set_mod_and_unarmed_cap: s100=98.75;
    // w6d9p2_41_weapon_health_cap_formula: cap(80=98.75,200=99.50,600=99.83,1000=99.90)|mod(-40=10.00,-60=100.00)].
    // [design]: falls back to 0.9983 when base health is missing or <= 1.
    let cap = equipped_weapon(g, actor)
        .and_then(|w| match crate::live_reads::record_value(g, w, "DATA", "health") {
            Some(fnv_script::vm::XVal::Num(h)) => (h > 1.0).then_some(((h - 1.0) / h) as f32),
            _ => g.world.forms.item(g.unclone(w)).and_then(|i| i.health).filter(|&h| h > 1).map(|h| (h as f32 - 1.0) / h as f32),
        })
        .unwrap_or(0.9983);
    let v = (a.num(0)? as f32 / 100.0).min(cap);
    set_weapon_condition(g, actor, |_| v)?;
    none()
}

/// 1 when the actor's equipped weapon is in the list [documented: catalogue summary].
pub fn is_weapon_in_list(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let actor = ctx.subject()?;
    let list = a.form(0)?;
    let Some(w) = equipped_weapon(g, actor) else { return yes(false) };
    yes(super::refs::list_members(g, list).contains(&w))
}

/// 1 when the weapon (the subject itself when it is a weapon, else the subject's
/// equipped weapon [hypothesis for the second case]) uses the given skill (WEAP DNAM
/// skill) [documented: catalogue summary].
pub fn is_weapon_skill_type(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let skill = a.code(0)? as i64;
    let base = super::base_of(g, r);
    let w = match base.filter(|b| g.data.sig(*b).as_ref() == Some(b"WEAP")) {
        Some(b) => Some(b),
        None => equipped_weapon(g, r),
    };
    yes(w.and_then(|w| g.data.weapon_skills.get(&w)).copied() == Some(skill))
}

/// `ref.ResetInventory`: a fresh roll of the base's items replaces the inventory
/// [documented: catalogue summary].
pub fn reset_inventory(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    g.world.reset_inventory(r).map_err(|e| e.to_string())?;
    g.clear_npc_weapon_mods_roll(r);
    g.maybe_apply_npc_weapon_mods(r);
    none()
}

/// The number of distinct item entries the container holds (matching GetNumItems, not
/// the sum of item quantities) [documented: catalogue summary; observed: 2026-11-25,
/// FNV 1.4.0.525 + JIP LN 57.30, w6d9_32_container_invcount_numitems_invobj_and_allitems:
/// 0(cic=0,num=0)|1(cic=3,num=3) after adding 10 caps + 2 stimpaks + 5 pistols].
pub fn get_container_inventory_count(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let s = g.world.get(r).map_err(|e| e.to_string())?;
    Ok(Value::Num(s.inventory.as_ref().map(|i| i.iter().filter(|(_, n)| *n > 0).count() as f64).unwrap_or(0.0)))
}

/// `item.SetItemValue value`: the base item's value for every reference [documented:
/// catalogue summary]; kept with the form changes.
pub fn set_item_value(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let base = super::base_of(g, r).unwrap_or(r);
    g.forms.item_values.insert(base, a.int(0)?);
    none()
}

/// `SetQuestObject form flag`: the form's quest-item flag [documented: catalogue
/// summary]. It replaces the record's "Quest Item" header flag in the simulation
/// (`fnv_sim::World::set_quest_object`, the one source of truth, saved with the world):
/// quest items stay with the player in RemoveAllTypedItems and the player cannot drop
/// them by hand (a scripted `Drop` still can, as in the game). `FormChanges::quest_items`
/// is no longer written.
pub fn set_quest_object(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let f = a.form(0)?;
    g.world.set_quest_object(f, a.num_or(1, 1.0) != 0.0);
    none()
}

/// `AddItemToLeveledList list form level count health`: from now on `form` (an item or
/// a leveled list) is an entry of the leveled item list `list` at `level`, `count` at a
/// time; kept in the saved state and never taken back [documented: GECK wiki
/// AddItemToLeveledList] (`fnv_sim::World::add_to_leveled_list`). The health is a
/// percentage, 0–100 in New Vegas [documented: same page, "now accepts values from 0
/// to 100, rather than from 0 to 1"]: the items the entry gives have that condition
/// (`LeveledEntry::condition`); 100, or none given, is a whole item. The shipped calls
/// ask for 1 or 100 [observed: the 20 decoded calls of Honest Hearts and Old World
/// Blues]: 1 gives items at 1 % as the page reads [observed: capture `leveled_list_health`,
/// 2026-10-18: Vance's 9mm SMG drawn from a list entry added at 50 had 375 of 750 health,
/// at 1 had 7.5].
/// Level `0` is stored verbatim and integral levels convert into the 16-bit `LVLO` level
/// field by low-16-bit wrap (`(raw_level as i64) as u16`, e.g. `0 -> 0`, `1 -> 1`,
/// `65535 -> 0xFFFF`, `70000 -> 4464`) [observed: Fallout: New Vegas 1.4.0.525 + xNVSE
/// 6.4.9, 2026-11-24, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters,
/// isolated clean-room staging copy (read-only `PrintToConsole` probe; zero writes to game
/// install or Saves), `w4d_41_vanilla_player_and_lists`
/// (`tools/capture/nvse/catalogs/wave4d_extenders.json`, PR #3803 / #3802):
/// `PROBE|w4d_41_vanilla_player_and_lists|xp(0->25)|modAttr(5->7)|lvli(n0=4,l0=5:0,l1=6:1,l65k=7:-1,l70k=8:4464)|pkg(doc=14,pl=0)|rmMerch=ok`;
/// zero DLL, PDB, or third-party source consulted — `GetNumLevItems` on `0x00000AA1` grew
/// `4->5->6->7->8` and `GetNthLevItemLevel` read back `0`, `1`, `-1` (`0xFFFF`), and
/// `4464`]. Non-finite levels yield `0` [design]; count below `1` stays clamped to `1`
/// [hypothesis].
pub fn add_item_to_leveled_list(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let list = a.form(0)?;
    let item = a.form(1)?;
    let raw_level = a.num_or(2, 1.0);
    let level = if raw_level.is_finite() { (raw_level as i64) as u16 } else { 0 };
    let count = a.num_or(3, 1.0).clamp(1.0, u16::MAX as f64) as u16;
    let condition = a.num(4).ok().map(|h| (h / 100.0).clamp(0.0, 1.0) as f32).filter(|c| *c < 1.0);
    g.world.add_to_leveled_list(list, fnv_sim::forms::LeveledEntry { level, item, count, condition }).map_err(|e| e.to_string())?;
    none()
}

/// Run an item call, recording what it changed of the player's items as the host's story
/// when it counts (`crate::coop_story`).
fn story_items(g: &mut Game, ctx: &Ctx, f: impl FnOnce(&mut Game) -> Result<Value, String>) -> Result<Value, String> {
    // Any call may change the player's items (`container.RemoveAllItems player` gives
    // to it), so every one is watched while the story counts.
    if !g.story_counts(ctx) {
        return f(g);
    }
    let before = crate::coop_story::player_groups(g);
    let r = f(g);
    let after = crate::coop_story::player_groups(g);
    if before != after {
        g.coop_story.record_items(&before, &after);
        tracing::info!("co-op story: {} changed the player's items: {} kinds now recorded", ctx.unit, g.coop_story.items.len());
    }
    r
}

#[cfg(test)]
mod add_item_to_leveled_list_tests {
    use super::*;
    use crate::common::*;
    use crate::game::{GameConfig, RunCtx};
    use crate::GameData;
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_script::vm::XVal;
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    const ITEM_A: u32 = 0x801;
    const ITEM_B: u32 = 0x802;
    const LIST_ID: u32 = 0x810;

    #[test]
    fn a_local_weapon_check_cannot_take_more_after_a_party_check() {
        use fnv_script::vm::ArgValue;
        let f = fixture();
        let mut g = game(&f);
        g.coop_guest = true;
        let me = FormId::PLAYER_REF;
        let locker = FormId(0x915);
        let weapon = FormId(0x916);
        let exempt = FormId(0x917);
        g.form_lists.insert(exempt, vec![weapon]);
        g.world.add_item(me, weapon, 1).unwrap();
        assert_eq!(g.coop_check_in(locker, 40, Some(exempt)), 0);
        assert!(g.coop_checked[&locker].is_empty());
        assert!(g.coop_weapons_checked(locker));
        let ctx = Ctx { unit: "test".into(), opcode: 0, on: Some(me), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        let num = |v| ArgValue::Value(Value::Num(v));
        let args = [ArgValue::Value(Value::Ref(locker.0)), num(0.0), num(1.0), num(40.0)];
        remove_all_typed_items(&mut g, &ctx, &Args(&args)).unwrap();
        assert_eq!(g.world.item_count(me, weapon).unwrap(), 1);
        assert_eq!(g.coop_check_out(locker), 0);
        // A different type can lead the next local check without blocking weapons.
        g.world.add_item(me, FormId(ITEM_A), 2).unwrap();
        let misc = [ArgValue::Value(Value::Ref(locker.0)), num(0.0), num(1.0), num(31.0)];
        remove_all_typed_items(&mut g, &ctx, &Args(&misc)).unwrap();
        assert!(!g.coop_weapons_checked(locker), "the host's weapon check still applies");
        remove_all_typed_items(&mut g, &ctx, &Args(&args)).unwrap();
        assert_eq!(g.world.item_count(me, weapon).unwrap(), 0);
        assert!(g.coop_weapons_checked(locker));
        assert_eq!(g.coop_check_out(locker), 3);
    }

    #[test]
    fn no_type_on_a_link_without_weapon_checks_keeps_everything() {
        use fnv_script::vm::ArgValue;
        let f = fixture();
        let mut g = game(&f);
        g.coop_guest = true;
        g.coop_skip_weapon_checks = true;
        let ctx = Ctx { unit: "test".into(), opcode: 0, on: Some(FormId::PLAYER_REF), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        let args = [ArgValue::Value(Value::Ref(0x915))];
        g.world.add_item(FormId::PLAYER_REF, FormId(ITEM_A), 3).unwrap();
        remove_all_typed_items(&mut g, &ctx, &Args(&args)).unwrap();
        assert!(g.coop_checked.is_empty());
        assert_eq!(g.world.item_count(FormId::PLAYER_REF, FormId(ITEM_A)).unwrap(), 3);
    }

    struct Fixture {
        data: GameData,
        forms: FormStore,
        refs: RefTable,
    }

    fn fixture() -> Fixture {
        fixture_with_chip(ITEM_B)
    }

    fn fixture_with_chip(chip: u32) -> Fixture {
        let misc = [
            record(b"MISC", 0, ITEM_A, &[sub(b"EDID", z("OwnedCap"))]),
            record(b"MISC", 0, chip, &[sub(b"EDID", z("OwnedChip"))]),
        ]
        .concat();
        let lvlo = [1u16.to_le_bytes().to_vec(), vec![0; 2], ITEM_A.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), vec![0; 2]].concat();
        let lvli = record(b"LVLI", 0, LIST_ID, &[sub(b"EDID", z("OwnedLootList")), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", lvlo)]);
        let player = record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]);
        let weapon = record(b"WEAP", 0, 0x916, &[sub(b"EDID", z("TestWeapon")), sub(b"DATA", vec![0; 15])]);
        let box_id = 0x918u32;
        let box_base = record(b"CONT", 0, box_id, &[sub(b"EDID", z("LootBox")), sub(b"CNTO", u32s(&[LIST_ID, 1]))]);
        let locker = record(b"REFR", 0x400, 0x919, &[sub(b"NAME", u32s(&[box_id])), sub(b"DATA", vec![0; 24])]);
        let cell_id = 0x91Au32;
        let cell = [
            record(b"CELL", 0, cell_id, &[sub(b"EDID", z("LootRoom")), sub(b"DATA", vec![1])]),
            group(cell_id.to_le_bytes(), 6, &group(cell_id.to_le_bytes(), 8, &locker)),
        ]
        .concat();
        let bytes = [tes4(), top(b"NPC_", &player), top(b"MISC", &misc), top(b"LVLI", &lvli), top(b"WEAP", &weapon), top(b"CONT", &box_base), top(b"CELL", &cell)].concat();
        let plugins = [Plugin::parse(&bytes, "OwnedLvli.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
        Fixture { data, forms, refs }
    }

    fn game(f: &Fixture) -> Game<'_> {
        Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
    }

    #[test]
    fn an_invalid_weapon_locker_takes_nothing_and_announces_nothing() {
        use fnv_script::vm::ArgValue;
        let f = fixture();
        let mut g = game(&f);
        g.coop_effects = Some(Vec::new());
        let (me, weapon) = (FormId::PLAYER_REF, FormId(0x916));
        g.world.add_item(me, weapon, 1).unwrap();
        let ctx = Ctx { unit: "test".into(), opcode: 0, on: Some(me), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        let num = |v| ArgValue::Value(Value::Num(v));
        let args = [ArgValue::Value(Value::Ref(0xBAD)), num(0.0), num(1.0), num(40.0)];
        assert!(remove_all_typed_items(&mut g, &ctx, &Args(&args)).is_err());
        assert_eq!(g.world.item_count(me, weapon).unwrap(), 1);
        assert!(g.coop_checkpoints.is_empty() && g.coop_checkpoint_holds.is_empty());
    }

    #[test]
    fn a_failed_host_strip_does_not_queue_a_guest_checkpoint() {
        use fnv_script::vm::ArgValue;

        let f = fixture();
        let mut g = game(&f);
        g.coop_effects = Some(Vec::new());
        let target = FormId(0x0BAD);
        g.strip_containers = Some([target].into());
        let ctx = Ctx { unit: "test".into(), opcode: 0x10AD, on: Some(FormId::PLAYER_REF), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        let args = [ArgValue::Value(Value::Ref(target.0))];
        assert!(remove_all_items(&mut g, &ctx, &Args(&args)).is_err());
        assert!(g.coop_checkpoints.is_empty());
        assert!(!g.coop_checkpoint_holds.contains(&target));
    }

    #[test]
    fn empty_and_exempt_weapon_checks_leave_leveled_loot_unrolled() {
        use fnv_script::vm::ArgValue;
        let f = fixture();
        let (me, locker, weapon, exempt) = (FormId::PLAYER_REF, FormId(0x919), FormId(0x916), FormId(0x917));
        let ctx = Ctx { unit: "test".into(), opcode: 0, on: Some(me), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        let num = |v| ArgValue::Value(Value::Num(v));
        let args = |target: FormId| [ArgValue::Value(Value::Ref(target.0)), num(0.0), num(1.0), num(40.0), ArgValue::Value(Value::Ref(exempt.0))];
        for party in [false, true] {
            for carried in [0, 1] {
                let mut g = game(&f);
                g.coop_effects = party.then(Vec::new);
                g.form_lists.insert(exempt, vec![weapon]);
                if carried > 0 {
                    g.world.add_item(me, weapon, carried).unwrap();
                }
                assert!(g.world.peek(locker).is_none());
                remove_all_typed_items(&mut g, &ctx, &Args(&args(locker))).unwrap();
                assert!(g.world.peek(locker).is_none());
                assert!(g.coop_host_checked(locker));
                assert_eq!(g.coop_checkpoints.len(), usize::from(party));
                assert_eq!(g.world.item_count(me, weapon).unwrap(), carried);
                let invalid = FormId(0x0BAD);
                remove_all_typed_items(&mut g, &ctx, &Args(&args(invalid))).unwrap();
                assert!(!g.coop_host_checked(invalid));
                assert_eq!(g.coop_checkpoints.len(), usize::from(party));
                assert_eq!(g.world.item_count(locker, FormId(ITEM_A)).unwrap(), 1);
            }
        }
    }

    #[test]
    fn checkout_keeps_only_rejected_stacks_and_never_takes_quest_items() {
        let f = fixture();
        let mut g = game(&f);
        let (me, locker, item, quest) = (FormId::PLAYER_REF, FormId(0x915), FormId(ITEM_A), FormId(ITEM_B));
        g.coop_guest = true;
        g.world.add_item(me, item, 3).unwrap();
        g.world.add_item(me, quest, 1).unwrap();
        g.world.set_quest_object(quest, true);
        let strip = FormId(0x916);
        g.strip_containers = Some([strip].into());
        assert_eq!(g.coop_check_in(strip, 31, None), 0);
        assert!(!g.coop_checked.contains_key(&strip));
        assert_eq!(g.coop_check_in(locker, 31, None), 3);
        assert_eq!(g.world.item_count(me, quest).unwrap(), 1);
        let missing = (FormId(0x999), 2, fnv_sim::inventory::Extra { owner: Some(me), ..Default::default() });
        g.coop_checked.get_mut(&locker).unwrap().push(missing);
        assert_eq!(g.coop_check_out(locker), 3);
        assert_eq!(g.snapshot().coop_pending_returns, [missing]);
        assert!(!g.coop_checked.contains_key(&locker));
        assert!(g.coop_weapon_holds().is_empty());
        assert_eq!(g.coop_check_out(locker), 0);
        assert_eq!(g.world.item_count(me, item).unwrap(), 3);
        assert_eq!(g.coop_check_in(locker, 31, None), 3);
        assert_eq!(g.coop_weapon_holds(), [locker]);
        assert_eq!(g.coop_check_out_all(), 3);
        assert_eq!(g.coop_pending_returns, [missing]);
    }

    #[test]
    fn a_rejected_return_waits_for_a_load_with_the_form_and_comes_back_once() {
        let f = fixture();
        let (me, locker, item) = (FormId::PLAYER_REF, FormId(0x915), FormId(0x999));
        let extra = fnv_sim::inventory::Extra { owner: Some(me), ..Default::default() };
        let mut g = game(&f);
        g.coop_checked.insert(locker, vec![(item, 2, extra)]);
        let legacy = g.snapshot();
        assert_eq!(g.coop_check_out_on_leave(), (0, false));
        assert!(g.coop_checkpoint_gear.is_empty());
        assert!(g.coop_checked.is_empty() && g.coop_weapon_holds().is_empty());
        let save = game(&f).snapshot().with_character_of(&g.snapshot());
        let bytes = crate::snapshot_serde::snapshot_to_vec(&save).unwrap();
        let save = crate::snapshot_serde::snapshot_from_slice(&bytes).unwrap();
        for s in [legacy, save] {
            let world = World::restore(&f.forms, &f.refs, &s.sim).unwrap();
            let mut back = Game::restore(&f.data, world, g.cfg, &s).unwrap();
            assert!(back.coop_checked.is_empty() && back.coop_weapon_holds().is_empty());
            assert_eq!(back.coop_pending_returns, [(item, 2, extra)]);
            // An actual check with nothing to surrender still blocks a duplicate.
            assert_eq!(back.coop_check_in(locker, 31, None), 0);
            assert!(back.coop_checked[&locker].is_empty());
            let s = back.snapshot();
            let restored = fixture_with_chip(item.0);
            let world = World::restore(&restored.forms, &restored.refs, &s.sim).unwrap();
            let mut back = Game::restore(&restored.data, world, g.cfg, &s).unwrap();
            assert!(back.coop_pending_returns.is_empty() && back.coop_checked[&locker].is_empty());
            assert_eq!(back.coop_check_out_all(), 0);
            assert_eq!(back.world.item_count(me, item).unwrap(), 2);
            assert!(back.world.inventory_mut(me).unwrap().groups().any(|group| group == (item, extra, 2)));
            assert!(back.snapshot().coop_pending_returns.is_empty());
        }
    }

    #[test]
    fn a_personal_check_is_never_undone_as_story_loot() {
        use fnv_script::vm::ArgValue;
        let f = fixture();
        let (me, locker, item) = (FormId::PLAYER_REF, FormId(0x915), FormId(ITEM_A));
        let ctx = |on| Ctx { unit: "test".into(), opcode: 0, on: Some(on), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        let target = |id: FormId| ArgValue::Value(Value::Ref(id.0));
        let num = |v| ArgValue::Value(Value::Num(v));
        for mode in 0..3 {
            let mut g = game(&f);
            g.coop_guest = true;
            g.world.add_item(me, item, 3).unwrap();
            if mode == 0 {
                remove_all_typed_items(&mut g, &ctx(me), &Args(&[target(locker), num(0.0), num(1.0), num(31.0)])).unwrap();
                assert_eq!(g.coop_check_out(locker), 3);
            } else {
                assert_eq!(g.coop_check_in(locker, 31, None), 3);
                let args = [target(me)];
                if mode == 1 {
                    remove_all_items(&mut g, &ctx(locker), &Args(&args)).unwrap();
                } else {
                    remove_all_typed_items(&mut g, &ctx(locker), &Args(&args)).unwrap();
                }
            }
            assert_eq!(g.world.item_count(me, item).unwrap(), 3);
            let mut save = g.snapshot();
            g.coop_story_to_undo().undo_on(&mut save);
            assert_eq!(save.sim.refs[&me].inventory.as_ref().unwrap().count(item), 3);
        }
    }

    #[test]
    fn add_item_to_leveled_list_accepts_zero_and_wraps_u16_levels() {
        use fnv_script::vm::ArgValue;

        let f = fixture();
        let mut g = game(&f);
        let ctx = Ctx { unit: "test".into(), opcode: 0x1236, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        assert_eq!(g.world.leveled_list(FormId(LIST_ID)).unwrap().entries.len(), 1);

        // Matches w4d_41_vanilla_player_and_lists: 0, 1, 65535, and 70000 all append entries.
        for (level, count, health) in [(0.0, 1.0, 100.0), (1.0, 2.0, 50.0), (65535.0, 1.0, 100.0), (70000.0, 0.0, 100.0)] {
            let vals = [
                ArgValue::Value(Value::Ref(LIST_ID)),
                ArgValue::Value(Value::Ref(ITEM_B)),
                ArgValue::Value(Value::Num(level)),
                ArgValue::Value(Value::Num(count)),
                ArgValue::Value(Value::Num(health)),
            ];
            add_item_to_leveled_list(&mut g, &ctx, &Args(&vals)).unwrap();
        }
        // Non-finite level does not panic and maps to 0.
        let nan_vals = [
            ArgValue::Value(Value::Ref(LIST_ID)),
            ArgValue::Value(Value::Ref(ITEM_B)),
            ArgValue::Value(Value::Num(f64::NAN)),
            ArgValue::Value(Value::Num(1.0)),
        ];
        add_item_to_leveled_list(&mut g, &ctx, &Args(&nan_vals)).unwrap();

        let entries = g.world.leveled_list(FormId(LIST_ID)).unwrap().entries;
        assert_eq!(entries.len(), 6);
        assert_eq!(entries[1].level, 0, "level 0 stored verbatim");
        assert_eq!(entries[2].level, 1);
        assert_eq!(entries[2].count, 2);
        assert_eq!(entries[2].condition, Some(0.5));
        assert_eq!(entries[3].level, 65535);
        assert_eq!(entries[4].level, 70000u32 as u16, "70000 wraps into u16 (4464)");
        assert_eq!(entries[4].count, 1, "count below 1 stays clamped to 1");
        assert_eq!(entries[5].level, 0, "non-finite level maps to 0");

        // Verify GetNumLevItems / GetNthLevItemLevel readback through the script runtime.
        let num_items = g.run_query("Begin Function { }\nSetFunctionValue (GetNumLevItems OwnedLootList)\nEnd\n", RunCtx::default()).unwrap();
        assert_eq!(num_items, XVal::Num(6.0));
        let lv_zero = g.run_query("Begin Function { }\nSetFunctionValue (GetNthLevItemLevel OwnedLootList 1)\nEnd\n", RunCtx::default()).unwrap();
        assert_eq!(lv_zero, XVal::Num(0.0));
        let lv_wrap = g.run_query("Begin Function { }\nSetFunctionValue (GetNthLevItemLevel OwnedLootList 4)\nEnd\n", RunCtx::default()).unwrap();
        assert_eq!(lv_wrap, XVal::Num(4464.0));
    }
}

#[cfg(test)]
#[path = "weapon_health_cap_tests.rs"]
mod weapon_health_cap_tests;
