//! What a story quest puts in each player's hands, in a co-op guest's game (#10012,
//! docs/design/coop-quest-sync.md §8, "Quest panels, terminals and quest weapons").
//!
//! A guest's game leaves the story's quests and the world's scripts to the host
//! (`Game::world_logic_off`), so a quest that works through something a *player* holds did
//! nothing for a guest. Three patterns, all found in the scripts' programs, never by name:
//!
//! - **A quest weapon's procedure** ([`QuestTools::procedures`]): the weapon's OnFire block
//!   starts a quest whose script goes on with the shot, with objects both place in the world
//!   (Euclid's C-Finder, WEAP `0x0014EB3C`, script SCPT `0x00168A8C`, which starts QUST
//!   `0x0016AEFF`) [observed: FalloutNV.esm]. It follows the crosshair and the place of the
//!   player who fired, so it runs in that player's game: the procedure's quest and the objects
//!   it places run there, reading every other story quest as the host has it. Its explosion
//!   goes off in the host's world ([`Game::explode_for_guest`]), whose actors it hits.
//! - **A quest's supply** ([`Supply`]): the quest's GameMode gives the player an item when the
//!   player has none left of it (QUST `0x000E282D` and its AMMO `0x0016AEF9`: one, on another
//!   day than the last strike, between two hours) [observed]. The host's quest counts the
//!   host's items only, so a guest was given one when the host was, whatever it carried. Each
//!   guest now asks the same question of its own items ([`Game::guest_supplies`]) and the
//!   host's supply is the host's alone.
//! - **A held item's quest** ([`QuestTools::item_quests`]): the quest's script is what makes an
//!   item work while the player has it. It asks only about the player, one question being how
//!   many of an item they have, and then casts something on them (ClassicPack.esm's QUST
//!   `0x00174095`, the Vault 13 canteen; LonesomeRoad.esm's `0x0100CDCE`, the auto-inject
//!   stimpaks and the Snakebit Tourniquet; no other quest of the ten masters) [observed: the
//!   490 quest scripts of FNV 1.4.0.525 and its add-ons, read with `fnvtool script decode
//!   --all`, 2027-01-01]. Nothing in it is the story's, so each player's game runs it for its
//!   own player, at the quest's own delay and once per hour that player waits [design].
//!
//! A game alone and a host run their quests as before.

use crate::data::{Compiled, GameData, UnitId};
use crate::game::{event, Game, InstKey, RunCtx};
use fnv_script::ir::{Arg, Expr, Stmt, Token, VarSlot};
use fnv_script::unit::RefSlot;
use fnv_script::vm::Value;
use fnv_script::Call;
use fnv_sim::FormId;
use std::collections::BTreeSet;

const START_QUEST: u16 = 0x1036;
const ADD_ITEM: u16 = 0x1002;
const GET_ITEM_COUNT: u16 = 0x102F;
const CAST_IMMEDIATE_ON_SELF: u16 = 0x11D9;
const REMOVE_ITEM: u16 = 0x1052;
const SHOW_MESSAGE: u16 = 0x1059;
const PLAY_SOUND: u16 = 0x1026;
const MOD_PC_MISC_STAT: u16 = 0x1137;
const GET_PLAYER_CONTROLS_DISABLED: u16 = 0x1062;

/// Seconds an object a guest's quest weapon placed runs its script in the guest's game
/// [design: more than such a procedure takes; it deletes its objects when it is over].
pub const PROCEDURE_RUN: f32 = 60.0;
/// Seconds between a guest's looks at the quests' supplies [design: the quests' own delay,
/// `crate::quest::DEFAULT_QUEST_DELAY`].
const SUPPLY_EVERY: f64 = 5.0;
/// How far from a guest the host sets off a blast of its quest weapon, game units [design: the
/// longest reach a crosshair function is given in the data, with room].
pub const BLAST_REACH: f32 = 25_000.0;

/// A quest's GameMode, cut down to what gives the player an item the player has run out of.
#[derive(Debug)]
pub struct Supply {
    pub quest: FormId,
    pub unit: UnitId,
    /// The `If` chains around the gifts: every condition, and the gifts' bodies alone.
    body: Vec<Stmt>,
    pub items: BTreeSet<FormId>,
}

/// The module notes' patterns in one load order.
#[derive(Debug, Default)]
pub struct QuestTools {
    /// Quests a weapon's OnFire starts.
    pub procedures: BTreeSet<FormId>,
    /// The scripts of those weapons, quests and the objects they place.
    pub scripts: BTreeSet<FormId>,
    /// The explosions those scripts place.
    pub blasts: BTreeSet<FormId>,
    pub supplies: Vec<Supply>,
    /// Quests that only make an item the player holds work (module notes).
    pub item_quests: BTreeSet<FormId>,
}

fn form(u: &Compiled, r: fnv_script::ir::RefIndex) -> Option<FormId> {
    match u.unit.slot(r) {
        Some(RefSlot::Form(f)) => Some(FormId(f)),
        _ => None,
    }
}

fn forms(u: &Compiled) -> impl Iterator<Item = FormId> + '_ {
    u.unit.refs.iter().filter_map(|s| if let RefSlot::Form(f) = s { Some(FormId(*f)) } else { None })
}

fn first_form(u: &Compiled, c: &Call) -> Option<FormId> {
    if let Some(Arg::Ref(r)) = c.args.first() { form(u, *r) } else { None }
}

/// Whether `c` is called on the player.
fn of_player(u: &Compiled, c: &Call) -> bool {
    c.on.and_then(|r| form(u, r)) == Some(FormId::PLAYER_REF)
}

/// `player.<op> <form>`: the form.
fn on_player(u: &Compiled, c: &Call, op: u16) -> Option<FormId> {
    (c.opcode == op && of_player(u, c)).then(|| first_form(u, c)).flatten()
}

impl QuestTools {
    pub fn find(data: &GameData) -> QuestTools {
        let mut out = QuestTools::default();
        // Weapons whose OnFire starts a quest with a script.
        for (&item, &script) in &data.form_script {
            if data.sig(item) != Some(*b"WEAP") {
                continue;
            }
            let Some(unit) = data.enabled_script(script) else { continue };
            for b in unit.program.blocks.iter().filter(|b| b.event == event::ON_FIRE) {
                walk(&b.body, &mut |s| {
                    let Stmt::Call { call } = s else { return };
                    let q = (call.opcode == START_QUEST).then(|| first_form(unit, call)).flatten();
                    if let Some(q) = q.filter(|q| data.quests.get(q).is_some_and(|d| d.script.is_some())) {
                        out.procedures.insert(q);
                        out.scripts.insert(script);
                    }
                });
            }
        }
        // The quests' scripts, and those of the objects either names that name the quest too.
        for q in out.procedures.clone() {
            let quest_script = data.quests.get(&q).and_then(|d| d.script);
            let of: Vec<FormId> = out.scripts.iter().copied().filter(|s| data.enabled_script(*s).is_some_and(|u| forms(u).any(|f| f == q))).chain(quest_script).collect();
            out.scripts.extend(quest_script);
            for u in of.iter().filter_map(|s| data.enabled_script(*s)) {
                for s in forms(u).filter(|f| !data.is_quest(*f)).filter_map(|f| data.form_script.get(&f)) {
                    if data.enabled_script(*s).is_some_and(|c| forms(c).any(|f| f == q)) {
                        out.scripts.insert(*s);
                    }
                }
            }
        }
        for u in out.scripts.iter().filter_map(|s| data.enabled_script(*s)) {
            out.blasts.extend(forms(u).filter(|f| data.sig(*f) == Some(*b"EXPL")));
        }
        for (&quest, def) in &data.quests {
            let Some(script) = def.script.filter(|s| data.enabled_script(*s).is_some()) else { continue };
            let Some(&unit) = data.scripts.get(&script) else { continue };
            out.supplies.extend(supply(data.unit(unit), quest, unit));
            if works_held_item(data.unit(unit)) {
                out.item_quests.insert(quest);
            }
        }
        out.supplies.sort_by_key(|s| s.quest);
        out
    }
}

/// Every statement of `body`, nested ones too.
fn walk<'s>(body: &'s [Stmt], f: &mut impl FnMut(&'s Stmt)) {
    for s in body {
        f(s);
        match s {
            Stmt::If { arms, otherwise } => {
                arms.iter().for_each(|a| walk(&a.body, f));
                if let Some(o) = otherwise {
                    walk(o, f);
                }
            }
            Stmt::While { body, .. } | Stmt::ForEach { body, .. } => walk(body, f),
            _ => {}
        }
    }
}

/// Whether a quest's script `u` only makes an item the player holds work (module notes): it has
/// GameMode blocks alone, and in them nothing but `If` chains around what [`works`] allows, a
/// cast on the player among it. It keeps and reads no variable, so it has no part in a quest's
/// progress [design].
fn works_held_item(u: &Compiled) -> bool {
    let p = &u.program;
    let mut casts = false;
    for b in &p.blocks {
        walk(&b.body, &mut |s| casts |= matches!(s, Stmt::Call { call } if call.opcode == CAST_IMMEDIATE_ON_SELF));
    }
    casts && p.top.is_empty() && p.blocks.iter().all(|b| b.event == event::GAME_MODE && works(u, &b.body, false))
}

/// Whether every statement of `body` is an `If` that asks only about the player or, where one
/// around it asked how many of an item the player has (`held`), a call that changes the player
/// alone: a cast on them, an item taken from them, a message, a sound, their misc stats.
fn works(u: &Compiled, body: &[Stmt], held: bool) -> bool {
    body.iter().all(|s| match s {
        Stmt::If { arms, otherwise } => {
            arms.iter().all(|a| asks_player(u, &a.cond).is_some_and(|counts| works(u, &a.body, held || counts)))
                && otherwise.as_ref().is_none_or(|o| works(u, o, held))
        }
        Stmt::Call { call } if held && fixed_args(u, call) => match call.opcode {
            CAST_IMMEDIATE_ON_SELF | REMOVE_ITEM => of_player(u, call),
            SHOW_MESSAGE | PLAY_SOUND | MOD_PC_MISC_STAT => call.on.is_none(),
            _ => false,
        },
        _ => false,
    })
}

/// Whether the condition `e` asks how many of an item the player has; `None` when it asks about
/// anything but the player.
fn asks_player(u: &Compiled, e: &Expr) -> Option<bool> {
    let mut counts = false;
    for t in &e.0 {
        match t {
            Token::Num { .. } | Token::Op { .. } => {}
            Token::Call { call } if fixed_args(u, call) && (of_player(u, call) || (call.on.is_none() && call.opcode == GET_PLAYER_CONTROLS_DISABLED)) => {
                counts |= call.opcode == GET_ITEM_COUNT;
            }
            _ => return None,
        }
    }
    Some(counts)
}

/// Whether the arguments of `c` are written out in the script: no variable among them.
fn fixed_args(u: &Compiled, c: &Call) -> bool {
    c.args.iter().all(|a| match a {
        Arg::Ref(r) => form(u, *r).is_some(),
        Arg::FormatVars(v) => v.is_empty(),
        Arg::Var(_) | Arg::Raw(_) => false,
        _ => true,
    })
}

/// The supply in quest `quest`'s GameMode blocks, if its program has one that a guest can ask
/// by itself: plain `If` chains whose conditions ask how many the player has of the very item
/// their body gives, and nothing else in that body. Left out [design]: a script that jumps or
/// returns early (a gate this would not see), and a chain whose conditions read a variable the
/// same script changes under an `If` (a one-time gate, over before a guest looks).
fn supply(u: &Compiled, quest: FormId, unit: UnitId) -> Option<Supply> {
    let blocks: Vec<_> = u.program.blocks.iter().filter(|b| b.event == event::GAME_MODE).collect();
    let mut plain = true;
    let mut changed: BTreeSet<u16> = BTreeSet::new();
    for b in &blocks {
        walk(&b.body, &mut |s| plain &= matches!(s, Stmt::Set { .. } | Stmt::If { .. } | Stmt::Call { .. }));
        for s in &b.body {
            if let Stmt::If { .. } = s {
                walk(std::slice::from_ref(s), &mut |s| {
                    if let Stmt::Set { target, .. } = s {
                        changed.extend(own_var(u, quest, target));
                    }
                });
            }
        }
    }
    if !plain {
        return None;
    }
    let mut p = Pruner { u, quest, changed, items: BTreeSet::new() };
    let body: Vec<Stmt> = blocks.iter().flat_map(|b| p.prune(&b.body, &BTreeSet::new())).collect();
    (!p.items.is_empty()).then_some(Supply { quest, unit, body, items: p.items })
}

/// The variable of `quest`'s own script `v` names, by either spelling.
fn own_var(u: &Compiled, quest: FormId, v: &fnv_script::VarRef) -> Option<u16> {
    match (v.on, v.var) {
        (None, VarSlot::Local { index, .. }) => Some(index),
        (Some(r), VarSlot::Local { index, .. }) if form(u, r) == Some(quest) => Some(index),
        _ => None,
    }
}

struct Pruner<'u> {
    u: &'u Compiled,
    quest: FormId,
    changed: BTreeSet<u16>,
    items: BTreeSet<FormId>,
}

impl Pruner<'_> {
    /// The items `e` counts on the player; `None` when it reads a variable of a one-time gate.
    fn counts(&self, e: &Expr) -> Option<BTreeSet<FormId>> {
        let mut out = BTreeSet::new();
        for t in &e.0 {
            match t {
                Token::Var { var } if own_var(self.u, self.quest, var).is_some_and(|v| self.changed.contains(&v)) => return None,
                Token::Call { call } => out.extend(on_player(self.u, call, GET_ITEM_COUNT)),
                Token::X { .. } | Token::Raw { .. } => return None,
                _ => {}
            }
        }
        Some(out)
    }

    /// The items `body` gives the player, when that is all it does.
    fn gifts(&self, body: &[Stmt]) -> Option<BTreeSet<FormId>> {
        let given = |s: &Stmt| match s {
            Stmt::Call { call } => on_player(self.u, call, ADD_ITEM),
            Stmt::Set { target, expr } if target.on.is_none() => match &expr.0[..] {
                [Token::Call { call }] => on_player(self.u, call, ADD_ITEM),
                _ => None,
            },
            _ => None,
        };
        let all: Option<BTreeSet<FormId>> = body.iter().map(given).collect();
        all.filter(|a| !a.is_empty())
    }

    /// The `If` chains of `body` that lead to a gift of an item `counted` by them.
    fn prune(&mut self, body: &[Stmt], counted: &BTreeSet<FormId>) -> Vec<Stmt> {
        let mut out = Vec::new();
        for s in body {
            let Stmt::If { arms, .. } = s else { continue };
            // An arm runs only past the conditions before it: one unreadable ends the chain.
            let Some(counts) = arms.iter().map(|a| self.counts(&a.cond)).collect::<Option<Vec<_>>>() else { continue };
            let mut kept = false;
            let arms = arms
                .iter()
                .zip(counts)
                .map(|(a, mut c)| {
                    c.extend(counted);
                    let body = match self.gifts(&a.body) {
                        Some(g) if g.is_subset(&c) => {
                            self.items.extend(g);
                            a.body.clone()
                        }
                        _ => self.prune(&a.body, &c),
                    };
                    kept |= !body.is_empty();
                    fnv_script::ir::Arm { cond: a.cond.clone(), body }
                })
                .collect();
            if kept {
                out.push(Stmt::If { arms, otherwise: None });
            }
        }
        out
    }
}

impl Game<'_> {
    /// Whether `inst` runs a script of a quest weapon's procedure in a guest's game, for the
    /// guest itself (module notes).
    pub(crate) fn guest_tool(&self, inst: Option<InstKey>) -> bool {
        if !self.coop_guest {
            return false;
        }
        let tools = self.data.quest_tools();
        match inst {
            Some(InstKey::Item { holder: FormId::PLAYER_REF, item }) => self.data.script_of_base(item).is_some_and(|s| tools.scripts.contains(&s)),
            Some(InstKey::Ref { reference }) => self.ref_script(reference).is_some_and(|s| tools.scripts.contains(&s)),
            Some(InstKey::Quest { quest }) => tools.procedures.contains(&quest),
            _ => false,
        }
    }

    /// Whether what `inst` reads of the story is the host's as it stands, a quest the host has
    /// nothing of included: a quest weapon's procedure, a supply's question and a terminal's
    /// menu in Party mode ([`Game::reads_host`]).
    pub(crate) fn reads_host_only(&self, inst: Option<InstKey>) -> bool {
        self.coop_guest && !self.coop_host_story.quests.is_empty() && (self.reads_host || self.guest_tool(inst))
    }

    /// Variable `index` of quest `quest` as a script running as `inst` reads it from the host's
    /// story; `None`: it reads this game's own.
    pub(crate) fn host_quest_var(&self, inst: Option<InstKey>, quest: FormId, index: u16) -> Option<Value> {
        let story = self.host_story(inst)?;
        let only = self.reads_host_only(inst);
        // A quest weapon's procedure runs here, and what it wrote in another quest is this
        // player's (the day of its last strike).
        if only && (self.data.quest_tools().procedures.contains(&quest) || self.guest_tool_wrote.contains(&(quest, index))) {
            return None;
        }
        story.vars.get(&(quest, index)).copied().or_else(|| only.then_some(Value::ZERO))
    }

    /// Run `f` with the story read as the host has it, whatever script or condition asks.
    pub(crate) fn with_host_reads<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let was = std::mem::replace(&mut self.reads_host, self.coop_guest);
        let r = f(self);
        self.reads_host = was;
        r
    }

    /// A script running as `inst` made `reference`: one of a guest's quest weapon runs here.
    pub(crate) fn guest_tool_made(&mut self, inst: Option<InstKey>, reference: FormId) {
        if self.guest_tool(inst) && self.guest_tool(Some(InstKey::Ref { reference })) {
            self.guest_own_refs.insert(reference, PROCEDURE_RUN);
        }
    }

    /// Whether `r`'s OnLoad block runs in a guest's game: an object its quest weapon placed.
    pub(crate) fn guest_tool_loads(&self, r: FormId) -> bool {
        self.coop_guest && r.is_dynamic() && self.guest_own_refs.contains_key(&r)
    }

    /// A guest's: ask the story quests' supplies for this player (module notes), every
    /// [`SUPPLY_EVERY`] seconds.
    pub(crate) fn guest_supplies(&mut self, dt: f64) {
        if !self.coop_guest || !self.world_logic_off || self.toggles.scripts_off || self.paused() || self.coop_host_story.quests.is_empty() {
            return;
        }
        self.supply_since += dt;
        if self.supply_since < SUPPLY_EVERY {
            return;
        }
        self.supply_since = 0.0;
        let data = self.data;
        for s in &data.quest_tools().supplies {
            if !self.story_quest(s.quest) || !self.coop_host_story.quests.get(&s.quest).is_some_and(|q| q.running) {
                continue;
            }
            // The guest's own, not the host's story, which would take it back.
            self.guest_service += 1;
            let key = InstKey::Quest { quest: s.quest };
            self.with_host_reads(|g| g.run_supply(data.unit(s.unit), &s.body, key, RunCtx { quest: Some(s.quest), ..Default::default() }));
            self.guest_service -= 1;
        }
    }

    /// Whether `quest` is a story quest that runs in this guest's game all the same, because all
    /// it does is make an item this player holds work (module notes).
    pub(crate) fn guest_item_quest(&self, quest: FormId) -> bool {
        self.world_logic_off && self.story_quest(quest) && self.data.quest_tools().item_quests.contains(&quest)
    }

    /// Whether `quest` is of the story the host runs for its guests ([`Game::story_plugins`]).
    pub(crate) fn story_quest(&self, quest: FormId) -> bool {
        self.story_plugins.contains(&((quest.0 >> 24) as u8))
    }

    /// A guest's: the host's world could not set off its quest weapon's `explosion`: it is seen
    /// and heard in this game alone, without damage [design].
    pub fn explode_alone(&mut self, explosion: FormId, at: [f32; 3]) {
        if !self.coop_guest || !self.data.quest_tools().blasts.contains(&explosion) {
            return;
        }
        if self.world.peek(FormId::PLAYER_REF).is_some() && at.iter().all(|v| v.is_finite()) {
            self.combat_requests.push(crate::combat::CombatRequest::ShowBlast { explosion, at });
        }
    }

    /// Guest `guest`'s quest weapon sets off `explosion` at `at`: it goes off in this, the
    /// host's, world as one a script placed. Refused (`false`) for an explosion no such weapon
    /// makes, out of the guest's reach, or when the host's player is in another space, whose
    /// world is not simulated here.
    pub fn explode_for_guest(&mut self, guest: u8, explosion: FormId, at: [f32; 3]) -> bool {
        let here = self.space_pos(FormId::PLAYER_REF).map(|(space, _)| space);
        let Some(&(space, feet)) = self.party.spots.get(&guest) else { return false };
        let near = crate::coop_party::within(Some((space, feet)), Some((space, at)), BLAST_REACH);
        if self.loading || !near || here != Some(space) || !self.data.quest_tools().blasts.contains(&explosion) {
            return false;
        }
        let Some(cell) = self.world.peek(FormId::PLAYER_REF).map(|s| s.cell) else { return false };
        crate::functions::objects::place_blast(self, explosion, cell, at, None).is_ok()
    }
}
