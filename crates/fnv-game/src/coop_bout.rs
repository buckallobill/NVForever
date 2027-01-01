//! Arena fights in co-op: whoever signs up is the player of that fight, and nobody else.
//!
//! - The Thorn's fights are one script's work [observed: FalloutNV.esm, SCPT 0x00134FF0,
//!   `fnvtool script decompile`]. Red Lucy's line marks in her quest that the player fights;
//!   while that mark stands, an object in the pit moves "the player" into the cage a moment
//!   later, trigger volumes wait for the player, and the beasts are set on the player.
//! - In co-op a guest's talk runs in the host's world, where "the player" is the host's: a
//!   guest that signed up sent the host into the cage from wherever it was, and stayed behind
//!   itself [observed: a two-player game of NVForever, 2026-12-31; the original has no co-op].
//! - **The rule** [design]: while a guest's fight is on, "the player" in the arena's own scripts
//!   is that guest's actor. Its steps set the arena's triggers off and the host's do not. The
//!   move into the cage takes the fighter alone, whoever it is: the others may watch.
//! - **A lost fight.** Alone, dying loads a save from before the sign-up. A guest that dies
//!   comes back beside the host, or may leave for good, and the pit's doors would stay locked
//!   with the fight on. So the fight is then called off [design]: the arena's variables, its
//!   doors and its beasts are as they were before the guest signed up, and whom its scripts
//!   restrained (the host's companions) is free again, unless restrained before.
//! - **The fight's factions.** The scripts put the fighter and the beasts into two factions and
//!   take "the player" out in the last beast's death [observed: FalloutNV.esm, SCPT 0x00134FF0
//!   and 0x001347D1, `fnvtool script decompile`]. A kill of another player's is a run about that
//!   player, so the fighter would stay in. So however the fight ends, the fighter and the beasts
//!   are then in those factions only as before the sign-up [design].
//! - **What counts** is read from the scripts ([`find_arenas`]), so a mod's arena built the same
//!   way counts too.

use crate::functions::actor::{faction_rank, restore_faction};
use crate::game::{event, Game, InstKey};
use crate::GameData;
use fnv_script::ir::{Arg, Expr, Op, Stmt, Token, VarRef, VarSlot};
use fnv_script::unit::RefSlot;
use fnv_script::vm::Value;
use fnv_sim::FormId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A fighter back up this far (units) from where it fell has respawned elsewhere [design].
const RESPAWNED: f32 = 512.0;
/// Seconds a fighter that got up is watched for that jump [design]: its own game says it is
/// up a moment before it says where [observed: a two-player game of NVForever, 2026-12-31].
const WATCHED: f64 = 10.0;
/// Seconds of game time a fighter may be missing before its fight is called off: a dropped
/// connection comes back in less [design].
const MISSING: f64 = 20.0;

/// An arena of the load order ([`find_arenas`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arena {
    /// The quest variable that says the player fights, and its value then.
    pub quest: FormId,
    pub var: u16,
    pub on: i32,
    /// The lines that sign the player up.
    pub lines: BTreeSet<FormId>,
    /// The objects' scripts that ask the variable.
    pub scripts: BTreeSet<FormId>,
    /// Triggers of the player's that lock one of the arena's doors behind it.
    pub seals: BTreeSet<FormId>,
    /// Triggers that change the fight without asking whether the player is in it (they bring
    /// the beasts of a bet on, or take them back): alone, the player cannot be there then.
    pub closed: BTreeSet<FormId>,
    /// What those scripts and lines lock, and the quest's variables they set.
    pub doors: BTreeSet<FormId>,
    pub vars: BTreeSet<u16>,
    /// Whom they restrain, but for the player, and the factions they put somebody in.
    pub holds: BTreeSet<FormId>,
    pub factions: BTreeSet<FormId>,
}

/// A guest's fight that is on ([`Game::bout`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bout {
    pub quest: FormId,
    pub var: u16,
    /// The guest's actor.
    pub fighter: FormId,
    before: Before,
    /// Where the fighter went down.
    #[serde(skip)]
    fell: Option<((FormId, [f32; 3]), f64)>,
    /// Since when it is missing (`Game::time`).
    #[serde(skip)]
    missing: Option<f64>,
}

/// The arena before the sign-up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Before {
    vars: Vec<(u16, Value)>,
    doors: Vec<Door>,
    /// The beasts: the actors the quest's variables name once signed up.
    beasts: Vec<(FormId, Option<FormId>, [f32; 3])>,
    /// Those of [`Arena::holds`] that were restrained already.
    #[serde(default)]
    held: Vec<FormId>,
    /// Each actor's rank in one of [`Arena::factions`] where a script had changed it.
    #[serde(default)]
    ranks: Vec<(FormId, FormId, i8)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Door {
    door: FormId,
    /// `None`: it has no lock.
    lock: Option<(bool, u8)>,
    open: bool,
}

/// What a script does that tells an arena.
#[derive(Default)]
struct Reads {
    /// The quest variables set, with the number where it is one.
    sets: Vec<(FormId, u16, Option<i32>)>,
    asks: BTreeSet<(FormId, u16)>,
    locks: BTreeSet<FormId>,
    holds: BTreeSet<FormId>,
    factions: BTreeSet<FormId>,
    fights_player: bool,
    /// The `quest.variable == n` that hold where a GameMode block moves the player.
    moves_when: BTreeSet<(FormId, u16, i32)>,
}

struct Reader<'d, 'a> {
    data: &'d GameData,
    unit: &'a crate::data::Compiled,
    ops: [u16; 5],
    out: Reads,
}

impl Reader<'_, '_> {
    fn form(&self, r: fnv_script::ir::RefIndex) -> Option<FormId> {
        match self.unit.unit.slot(r) {
            Some(RefSlot::Form(f)) => Some(FormId(f)),
            _ => None,
        }
    }

    fn quest_var(&self, v: &VarRef) -> Option<(FormId, u16)> {
        let (Some(q), VarSlot::Local { index, .. }) = (v.on.and_then(|r| self.form(r)), v.var) else { return None };
        self.data.is_quest(q).then_some((q, index))
    }

    fn expr(&mut self, e: &Expr) {
        for t in &e.0 {
            if let Token::Var { var } = t {
                let q = self.quest_var(var);
                self.out.asks.extend(q);
            }
        }
    }

    /// The `quest.variable == n` (n not 0) that `e` holding means: with no `||` in it, each
    /// comparison it has is one it needs.
    fn holds(&self, e: &Expr) -> Vec<(FormId, u16, i32)> {
        if e.0.iter().any(|t| matches!(t, Token::Op { op: Op::Or })) {
            return Vec::new();
        }
        e.0.windows(3)
            .filter_map(|w| match w {
                [Token::Var { var }, Token::Num { value, .. }, Token::Op { op: Op::Eq }] if *value != 0.0 => self.quest_var(var).map(|(q, v)| (q, v, *value as i32)),
                _ => None,
            })
            .collect()
    }

    fn body(&mut self, stmts: &[Stmt], game_mode: bool, when: &mut Vec<(FormId, u16, i32)>) {
        let [move_to, start_combat, lock, restrain, join] = self.ops;
        for s in stmts {
            match s {
                Stmt::Set { target, expr } => {
                    self.expr(expr);
                    if let Some((q, v)) = self.quest_var(target) {
                        let n = match expr.0.as_slice() {
                            [Token::Num { value, .. }] => Some(*value as i32),
                            _ => None,
                        };
                        self.out.sets.push((q, v, n));
                    }
                }
                Stmt::If { arms, otherwise } => {
                    for a in arms {
                        self.expr(&a.cond);
                        let n = when.len();
                        when.extend(self.holds(&a.cond));
                        self.body(&a.body, game_mode, when);
                        when.truncate(n);
                    }
                    self.body(otherwise.as_deref().unwrap_or_default(), game_mode, when);
                }
                Stmt::Call { call } => {
                    let on = call.on.and_then(|r| self.form(r));
                    let first = call.args.first().and_then(|a| if let Arg::Ref(r) = a { self.form(*r) } else { None });
                    if call.opcode == move_to && on == Some(FormId::PLAYER_REF) && game_mode {
                        self.out.moves_when.extend(when.iter().copied());
                    } else if call.opcode == start_combat && first == Some(FormId::PLAYER_REF) {
                        self.out.fights_player = true;
                    } else if call.opcode == lock {
                        self.out.locks.extend(on);
                    } else if call.opcode == restrain && !matches!(call.args.first(), Some(Arg::Int(0))) {
                        self.out.holds.extend(on.filter(|&r| r != FormId::PLAYER_REF));
                    } else if call.opcode == join {
                        self.out.factions.extend(first);
                    }
                }
                _ => {}
            }
        }
    }
}

fn reads(data: &GameData, unit: &crate::data::Compiled, ops: [u16; 5]) -> Reads {
    let mut r = Reader { data, unit, ops, out: Reads::default() };
    r.body(&unit.program.top, false, &mut Vec::new());
    for b in &unit.program.blocks {
        r.body(&b.body, b.event == event::GAME_MODE, &mut Vec::new());
    }
    r.out
}

/// The load order's arenas: an object's script whose GameMode block moves the player where a
/// quest's variable has a value that a line's own script gives it, and that starts a fight
/// with the player [hypothesis, fit to the data: the Thorn is the one in the official masters].
fn find_arenas(data: &GameData) -> Vec<Arena> {
    let op = |n: &str| data.table.by_name(n);
    let (Some(m), Some(c), Some(l), Some(r), Some(f)) = (op("MoveTo"), op("StartCombat"), op("Lock"), op("SetRestrained"), op("AddToFaction")) else { return Vec::new() };
    let ops = [m, c, l, r, f];
    let quests: BTreeSet<FormId> = data.quests.values().filter_map(|q| q.script).collect();
    let scripts: BTreeMap<FormId, Reads> = data.scripts.keys().filter(|s| !quests.contains(s)).filter_map(|&s| Some((s, reads(data, data.enabled_script(s)?, ops)))).collect();
    let kept: BTreeSet<(FormId, u16, i32)> = scripts.values().filter(|r| r.fights_player).flat_map(|r| r.moves_when.iter().copied()).collect();
    if kept.is_empty() {
        return Vec::new();
    }
    let lines: Vec<(FormId, Reads)> = data.infos.iter().flat_map(|(&i, d)| d.begin.into_iter().chain(d.end).map(move |u| (i, u))).map(|(i, u)| (i, reads(data, data.unit(u), ops))).collect();
    let mut out = Vec::new();
    for (quest, var, on) in kept {
        let signs: BTreeSet<FormId> = lines.iter().filter(|(_, r)| r.sets.contains(&(quest, var, Some(on)))).map(|l| l.0).collect();
        if signs.is_empty() {
            continue;
        }
        let own: BTreeSet<FormId> = scripts.iter().filter(|(_, r)| r.asks.contains(&(quest, var))).map(|s| *s.0).collect();
        let all = || own.iter().map(|s| &scripts[s]).chain(lines.iter().filter(|(i, _)| signs.contains(i)).map(|l| &l.1));
        let doors: BTreeSet<FormId> = all().flat_map(|r| r.locks.iter().copied()).collect();
        let holds = all().flat_map(|r| r.holds.iter().copied()).collect();
        let factions = all().flat_map(|r| r.factions.iter().copied()).collect();
        let vars: BTreeSet<u16> = all().flat_map(|r| &r.sets).filter(|s| s.0 == quest).map(|s| s.1).collect();
        let trigger = |s: &FormId| data.enabled_script(*s).is_some_and(|u| u.has_block(event::ON_TRIGGER_ENTER));
        let other = || scripts.iter().filter(|(s, _)| !own.contains(s) && trigger(s));
        let seals = other().filter(|(_, r)| r.sets.is_empty() && !r.locks.is_disjoint(&doors)).map(|s| *s.0).collect();
        let touches = |r: &Reads| r.asks.iter().copied().chain(r.sets.iter().map(|s| (s.0, s.1))).any(|(q, v)| q == quest && vars.contains(&v));
        let closed = other().filter(|(_, r)| touches(r)).map(|s| *s.0).collect();
        out.push(Arena { quest, var, on, lines: signs, scripts: own, seals, closed, doors, vars, holds, factions });
    }
    out
}

impl Game<'_> {
    /// The load order's arenas ([`find_arenas`]), found once.
    pub fn arenas(&self) -> &[Arena] {
        self.arenas.get_or_init(|| find_arenas(self.data))
    }

    fn arena_on(&self, a: &Arena) -> bool {
        self.var(InstKey::Quest { quest: a.quest }, a.var).num() as i32 == a.on
    }

    fn arena_of(&self, b: &Bout) -> Option<&Arena> {
        self.arenas().iter().find(|a| (a.quest, a.var) == (b.quest, b.var))
    }

    fn bout_arena(&self) -> Option<&Arena> {
        self.arena_of(self.bout.as_ref()?)
    }

    /// The guest who is the player in `script` now: its fight is on and this is one of that
    /// arena's scripts.
    pub(crate) fn bout_player(&self, script: FormId) -> Option<FormId> {
        let b = self.bout.as_ref()?;
        self.bout_arena().is_some_and(|a| a.scripts.contains(&script) && self.arena_on(a)).then_some(b.fighter)
    }

    /// Who "the player" is while `script` runs for `subject`, when that is not the host's own:
    /// the fighter, except in a run about another player (one that hits somebody in the
    /// audience is still the one who did).
    pub(crate) fn bout_stands_in(&self, script: FormId, subject: Option<Value>) -> Option<FormId> {
        self.bout_player(script).filter(|g| subject.and_then(|v| v.as_form()).is_none_or(|s| s == g.0 || !self.is_coop_player(FormId(s))))
    }

    /// Whether a guest's step into trigger `t` is the player's: the fighter's in its arena,
    /// and any guest's where a door is locked behind whoever leaves.
    pub(crate) fn bout_admits(&self, t: FormId, actor: FormId) -> bool {
        !self.coop_guest
            && self.is_coop_actor(actor)
            && self.ref_script(t).is_some_and(|s| self.bout_player(s) == Some(actor) || self.arenas().iter().any(|a| a.seals.contains(&s)))
    }

    /// Whether `player` stepping into trigger `t` is nobody to it: a guest's fight is on, and
    /// it is another player's or the trigger would spoil it ([`Arena::closed`]).
    pub(crate) fn bout_shuts_out(&self, t: FormId, player: FormId) -> bool {
        let (Some(b), true) = (&self.bout, self.is_coop_player(player)) else { return false };
        let (Some(a), Some(s)) = (self.bout_arena(), self.ref_script(t)) else { return false };
        self.arena_on(a) && (a.closed.contains(&s) || (b.fighter != player && a.scripts.contains(&s)))
    }

    /// Whether `script` is an arena's in a co-op game: its move of the player is the fighter's
    /// alone, not the party's.
    pub(crate) fn bout_moves_alone(&self, script: FormId) -> bool {
        !self.coop_actors.is_empty() && self.arenas().iter().any(|a| a.scripts.contains(&script))
    }

    /// Before a guest's pick of `info` runs: the arena as it is, when that line signs it up.
    pub(crate) fn bout_before(&self, info: FormId) -> Option<Bout> {
        let a = self.arenas().iter().find(|a| a.lines.contains(&info) && !self.arena_on(a))?;
        let key = InstKey::Quest { quest: a.quest };
        let doors = a.doors.iter().map(|&door| Door { door, lock: self.world.lock_of(door).map(|l| (l.locked, l.level)), open: self.world.peek(door).is_some_and(|s| s.open) }).collect();
        let held = a.holds.iter().copied().filter(|r| self.extra.get(r).is_some_and(|e| e.restrained)).collect();
        // Everybody's: who the beasts are is known only after the pick.
        let ranks = self.extra.iter().flat_map(|(&r, e)| a.factions.iter().filter_map(move |&f| e.factions.get(&f).map(|&rank| (r, f, rank)))).collect();
        let before = Before { vars: a.vars.iter().map(|&v| (v, self.var(key, v))).collect(), doors, beasts: Vec::new(), held, ranks };
        Some(Bout { quest: a.quest, var: a.var, fighter: FormId::PLAYER_REF, before, fell: None, missing: None })
    }

    /// After that pick: the guest whose actor is `fighter` is the player of the fight it began.
    pub(crate) fn bout_signed(&mut self, bout: Option<Bout>, fighter: Option<FormId>) {
        let (Some(mut b), Some(fighter)) = (bout, fighter) else { return };
        let Some(a) = self.arenas().iter().find(|a| (a.quest, a.var) == (b.quest, b.var) && self.arena_on(a)) else { return };
        let actor = |f: FormId| self.world.placed.get(f).is_some_and(|p| &p.sig == b"ACHR" || &p.sig == b"ACRE");
        let named: BTreeSet<FormId> = a.vars.iter().filter_map(|&v| self.var(InstKey::Quest { quest: a.quest }, v).as_form()).map(FormId).filter(|&f| actor(f)).collect();
        b.before.beasts = named
            .into_iter()
            .filter_map(|f| {
                let p = self.world.placed.get(f)?;
                let (cell, pos) = self.world.peek(f).map_or((p.cell, p.pos), |s| (s.cell, s.pos));
                Some((f, cell, pos))
            })
            .collect();
        b.fighter = fighter;
        tracing::info!("co-op: {} signed up for the fight of {}: it is the player there", self.data.name(fighter), self.data.name(b.quest));
        self.bout = Some(b);
    }

    /// Once a frame: a guest's fight that is over is forgotten, and one whose fighter died and
    /// came back elsewhere, or left the game, is called off (module notes).
    pub(crate) fn tick_bout(&mut self) {
        if self.coop_guest {
            // The world is the host's, and so is its fight.
            self.bout = None;
        }
        let Some(b) = &self.bout else { return };
        let on = self.bout_arena().is_some_and(|a| self.arena_on(a));
        let (g, fell, missing) = (b.fighter, b.fell, b.missing);
        if !on {
            let Some(b) = self.bout.take() else { return };
            tracing::info!("co-op: the fight of {} is over", self.data.name(b.quest));
            self.bout_factions_back(&b, false);
            return;
        }
        let here = self.is_coop_actor(g);
        let at = self.space_pos(g).filter(|_| here);
        // Its game says it is up before it says where: the stand-in gets up where it fell and
        // jumps later, behind a loading screen perhaps. So it is watched for a while.
        let up = here && !self.is_dead(g) && self.world.is_enabled(g).unwrap_or(true);
        let why = match (fell, at) {
            (Some(((space, from), _)), Some((now, pos))) if up => {
                let away = space != now || (0..3).map(|i| (pos[i] - from[i]).powi(2)).sum::<f32>() > RESPAWNED * RESPAWNED;
                away.then_some("the fighter died")
            }
            _ => missing.is_some_and(|t| self.time - t > MISSING).then_some("the fighter left the game"),
        };
        if let Some(why) = why {
            self.call_off(why);
            return;
        }
        let fell = match (fell, at) {
            (None, Some(at)) if self.is_dead(g) => Some((at, 0.0)),
            // Down again before the watch was over.
            (Some((from, _)), _) if here && self.is_dead(g) => Some((from, 0.0)),
            // Up: from where it is now, as it may walk on.
            (Some((_, t)), Some(at)) if up => Some((at, t + self.cfg.frame_seconds)).filter(|f| f.1 < WATCHED),
            _ => fell,
        };
        let missing = if here { None } else { missing.or(Some(self.time)) };
        if let Some(b) = &mut self.bout {
            (b.fell, b.missing) = (fell, missing);
        }
    }

    /// The fight `b` has ended: its fighter and its beasts are in the arena's factions as they
    /// were before the sign-up. After a fight that was fought out, one the scripts took out of
    /// a faction themselves stays out.
    fn bout_factions_back(&mut self, b: &Bout, called_off: bool) {
        let Some(factions) = self.arena_of(b).map(|a| a.factions.clone()) else { return };
        for r in std::iter::once(b.fighter).chain(b.before.beasts.iter().map(|x| x.0)) {
            for &f in &factions {
                if called_off || faction_rank(self, r, f) >= 0 {
                    let before = b.before.ranks.iter().find(|x| (x.0, x.1) == (r, f)).map(|x| x.2);
                    restore_faction(self, r, f, before);
                }
            }
        }
    }

    /// End the guest's fight as if it had never signed up.
    fn call_off(&mut self, why: &str) {
        let Some(b) = self.bout.take() else { return };
        tracing::info!("co-op: the fight of {} is called off: {why}", self.data.name(b.quest));
        self.bout_factions_back(&b, true);
        let holds = self.arena_of(&b).map(|a| a.holds.clone()).unwrap_or_default();
        for r in holds.iter().filter(|r| !b.before.held.contains(r)) {
            if let Some(e) = self.extra.get_mut(r) {
                e.restrained = false;
            }
        }
        let key = InstKey::Quest { quest: b.quest };
        for (v, value) in b.before.vars {
            self.instances.entry(key).or_default().vars.insert(v, value);
        }
        for (r, cell, pos) in b.before.beasts {
            self.stop_combat(r);
            if self.is_dead(r) {
                self.resurrect(r, false);
            }
            crate::functions::refs::put_ref(self, r, cell, pos, None);
        }
        for d in b.before.doors {
            let done = match d.lock {
                Some((true, level)) => self.world.lock(d.door, Some(level)),
                _ => self.world.unlock(d.door),
            };
            if let Err(e) = done {
                tracing::warn!("co-op: {}'s lock could not be put back: {e}", self.data.name(d.door));
            }
            if let Err(e) = self.set_ref_open(d.door, d.open) {
                tracing::warn!("co-op: {} could not be put back: {e}", self.data.name(d.door));
            }
        }
    }
}
