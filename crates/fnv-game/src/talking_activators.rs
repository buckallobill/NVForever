//! Talking activators: radios with lines, intercoms, loudspeakers (TACT records,
//! docs/spec-notes/talking-activators.md).
//!
//! - **Talking to one.** The default action of a talking activator is a conversation
//!   with it, as an actor's is [hypothesis: the masters' intercom scripts end their
//!   OnActivate block with `Activate` after SetTalkingActivatorActor, so the default
//!   action is what starts the talk, observed: e.g. the Tops' presidential intercom,
//!   VMS18's waiter intercom, Repcon's]. The simulation answers it with
//!   `Outcome::Talk` (`fnv_sim::World::activate`).
//! - **Who speaks.** The actor SetTalkingActivatorActor gave the activator (kept on the
//!   activator's reference, `RefExtra::talking_actor`) speaks through it: its lines,
//!   chosen with it as the speaker, in its voice; without one, or when that actor is dead,
//!   the activator speaks for itself, in its own voice type (TACT VNAM), except that a
//!   script's `StartConversation player` (a force greet) finding no line of the activator's own then says
//!   the dead actor's lines through it, and from then on the player's own talk to it too
//!   (`RefExtra::dead_voice`, cleared when a script sets another actor or none, kept for the same one) [design: Hoover Dam's control panel, whose lines are
//!   all Yes Man's, would otherwise never open, and No Gods, No Masters would stay at
//!   stage 10; whether the original does is
//!   observer check 5689-dead-talking-actor] [documented:
//!   catalogue SetTalkingActivatorActor, "makes a talking activator use the dialogue of
//!   a given actor; with no actor it reverts to normal behaviour"; hypothesis: the dead
//!   actor's case, which some scripts avoid by testing GetDead first, observed]. The
//!   activator must be there; the actor need not be (Benny talks from his suite).
//! - **No talking actor set yet.** A talking activator that no SetTalkingActivatorActor
//!   has reached speaks for the one actor the load order's scripts give it, when they
//!   name exactly one: its base's own script on itself, or any script on it by name
//!   [hypothesis, issue #2454: the Hidden Valley intercom's lines are all Ramos's, and
//!   after McNamara sends the player out the inner door's script (SCPT 000E3665) has it
//!   start a conversation; on the routes into the bunker that never touch the intercom
//!   (sneaking in) neither its OnActivate (SCPT 000A418A) nor Veronica's trigger (SCPT
//!   0015B6D5) has set Ramos, and without a line the controls that line 0016329B took
//!   never come back; observer check 185].
//! - **IsActorTalkingThroughActivator** is 1 on that actor while its lines are chosen,
//!   while the conversation through the activator runs, and while it says a line through
//!   the activator outside one (Say or SayTo on the activator, a conversation between
//!   actors through it), its result scripts included [documented: catalogue,
//!   "returns true if the actor is speaking via an activator; the actor must first be
//!   registered through the talking-activator setter"; GECK wiki
//!   IsActorTalkingThroughActivator: it tests whether the actor "is currently talking
//!   through an Activator", and "only returns true when the actor is actually in dialogue
//!   through the activator"; the 92 conditions of the masters' lines use it so, observed;
//!   hypothesis: that it holds during the conversation and the line, #2768]. The wiki's
//!   note that it is false when the talking actor was set by script is not followed: the
//!   masters' intercom lines whose actor only scripts set (Ramos's, Benny's) test it == 1
//!   [observed: docs/spec-notes/talking-activators.md §1].
//!   Outside one it is 0 with the actor set [observed: capture ac6]. The catalogue's
//!   note that IsTalkingActivatorActor is false "if the talking actor was assigned by
//!   script" does not hold: it read 1 after SetTalkingActivatorActor [observed: ac6].
//! - **Talking to one as an actor.** An actor's Say To Dialogue package or conversation
//!   aimed at a talking activator with a talking actor talks to that actor: the lines'
//!   conditions run on the target test it ([`Game::conditions_target`]), and the
//!   activator's replies are its lines [hypothesis, issue #3020: TTW's Dad at Vault 101's
//!   diner intercom, whose CG02IntercomConv lines test GetIsID CG02Jonas on the target].
//! - The engine looks at the activator, not at the far-away actor, while the
//!   conversation runs (`Conversation::through`).
//! - **A Goodbye greeting** through one opens a conversation, as a force greet's does
//!   (docs/spec-notes/dialogue.md §5), and the line ends it [owner statement 2026-10-22,
//!   of Chris Haversam's greeting that lets the player in, from the REPCONN intercom (INFO 000CD87E):
//!   "even if the line has a goodbye it still draws into dialogue"]. Said at the player
//!   without one, it was said where Chris is, upstairs in another cell, out of hearing;
//!   the player tried again, and the new conversation cut the silent line before its end
//!   script unlocked the door beside the intercom.

use crate::data::{GameData, UnitId};
use crate::functions::{base_of, yes, Args, Ctx};
use crate::game::Game;
use fnv_script::vm::Value;
use fnv_sim::FormId;
use std::collections::{BTreeSet, HashMap};

/// The actors the load order's `SetTalkingActivatorActor` calls name, by what they are
/// called on ([`Game::scripted_talking_actor`]).
#[derive(Default)]
pub(crate) struct TalkingActorCalls {
    /// On a reference by name.
    on_ref: HashMap<FormId, BTreeSet<FormId>>,
    /// On the script's own reference, by the unit that calls.
    on_self: HashMap<UnitId, BTreeSet<FormId>>,
}

/// Read every compiled unit for its `SetTalkingActivatorActor` calls
/// ([`GameData::talking_actor_calls`] keeps the answer).
pub(crate) fn talking_actor_calls(data: &GameData) -> TalkingActorCalls {
    const SET_TALKING_ACTIVATOR_ACTOR: u16 = 0x1171;
    #[cfg(test)]
    tests::SCANS.set(tests::SCANS.get() + 1);
    let mut out = TalkingActorCalls::default();
    for (id, c) in data.units.iter().enumerate() {
        let form = |i: fnv_script::ir::RefIndex| match c.unit.slot(i) {
            Some(fnv_script::unit::RefSlot::Form(f)) => Some(FormId(f)),
            _ => None,
        };
        c.program.walk(&mut |st| {
            let fnv_script::ir::Stmt::Call { call } = st else { return };
            if call.opcode != SET_TALKING_ACTIVATOR_ACTOR {
                return;
            }
            // A call that clears the actor or names it by a variable names none.
            let Some(fnv_script::ir::Arg::Ref(actor)) = call.args.first() else { return };
            let Some(actor) = form(*actor) else { return };
            if let Some(on) = call.on {
                if let Some(r) = form(on) {
                    out.on_ref.entry(r).or_default().insert(actor);
                }
            } else {
                out.on_self.entry(id).or_default().insert(actor);
            }
        });
    }
    out
}

impl Game<'_> {
    /// Whether `r` is a placed talking activator (base TACT).
    pub fn is_talking_activator(&self, r: FormId) -> bool {
        base_of(self, r).and_then(|b| self.data.sig(b)).is_some_and(|s| &s == b"TACT")
    }

    /// Who speaks when the player talks to `r`, and through which activator (module
    /// notes): an actor is itself; a talking activator its talking actor while that one
    /// lives, else (no SetTalkingActivatorActor has reached it) the one actor its
    /// scripts name ([`Game::scripted_talking_actor`]) while that one lives, else itself.
    /// A script that clears the actor gets the activator's own voice back.
    pub fn talker(&self, r: FormId) -> (FormId, Option<FormId>) {
        if !self.is_talking_activator(r) {
            return (r, None);
        }
        // Set by script (cleared included: the activator's own voice, documented
        // "reverts to normal behaviour"), else what its scripts name.
        let actor = match self.extra.get(&r).filter(|e| e.talking_actor_set || e.talking_actor.is_some()) {
            Some(e) => e.talking_actor,
            None => self.scripted_talking_actor(r),
        };
        let actor = actor.filter(|&a| !self.is_dead(a));
        (actor.unwrap_or(r), Some(r))
    }

    /// The talking actor a script gave the talking activator `r` when it is dead: the one
    /// [`Game::talker`] passed over for the activator's own voice. `None` when `r` is no
    /// talking activator, no `SetTalkingActivatorActor` reached it (the actor its scripts
    /// name is a guess, not a given), or that actor lives.
    pub fn dead_talking_actor(&self, r: FormId) -> Option<FormId> {
        if !self.is_talking_activator(r) {
            return None;
        }
        let e = self.extra.get(&r).filter(|e| e.talking_actor_set || e.talking_actor.is_some())?;
        e.talking_actor.filter(|&a| self.is_dead(a))
    }

    /// Who a line's conditions run on the target test when `r` is the listener: a talking
    /// activator's talking actor while one speaks for it ([`Game::talker`]), else `r`
    /// (module notes, "Talking to one"). An actor talking to an intercom talks to the
    /// actor on the other end: Dad's Dialogue package aimed at Vault 101's diner intercom
    /// (CG02DadTalkToJonasOnIntercom, TTW) says CG02IntercomConv, whose first line tests
    /// GetIsID CG02Jonas on the target [observed: `fnvtool dialogue lines`; hypothesis:
    /// the original makes the talking actor the other party, issue #3020; documented:
    /// SetTalkingActivatorActor "makes a talking activator use the dialogue of a given
    /// actor"].
    pub fn conditions_target(&self, r: FormId) -> FormId {
        if !self.is_talking_activator(r) {
            return r;
        }
        self.talker(r).0
    }

    /// The talking actor the load order's scripts give the talking activator `r`, when
    /// they name exactly one: the `SetTalkingActivatorActor` calls of its base's own
    /// script (on itself) and the calls of any script on `r` by name (module notes,
    /// "No talking actor set yet"). `None` when no script names one, or several do.
    ///
    /// The scripts are read once (`GameData::talking_actor_calls`): in co-op every
    /// actor's AI step asks who speaks through the activator a player is talking to
    /// ([`Game::in_player_conversation`]), and each answer read them all again (#8609).
    pub fn scripted_talking_actor(&self, r: FormId) -> Option<FormId> {
        let calls = self.data.talking_actor_calls();
        let own = base_of(self, r).and_then(|b| self.data.script_of_base(b)).and_then(|s| self.data.scripts.get(&s));
        let mut named = calls.on_ref.get(&r).into_iter().chain(own.and_then(|u| calls.on_self.get(u))).flatten();
        let actor = *named.next()?;
        named.all(|a| *a == actor).then_some(actor)
    }

    /// The activator `actor` talks through now, if any (module notes): while its line is
    /// chosen or its end script runs (`Game::talking_through`), while it says a line
    /// through one outside the conversation with the player (`Speech::through`: Say or
    /// SayTo on the activator, a conversation between actors through it; its begin script
    /// runs then), and in the conversation with the player through one.
    pub fn talking_through(&self, actor: FormId) -> Option<FormId> {
        if let Some((a, t)) = self.talking_through {
            if a == actor {
                return Some(t);
            }
        }
        if let Some(t) = self.speech.iter().find(|s| s.speaker == actor).and_then(|s| s.through) {
            return Some(t);
        }
        self.dialogue.as_ref().filter(|c| c.actor == actor).and_then(|c| c.through)
    }

    /// Where the conversation with the player is heard and looked at: the activator it
    /// goes through, else its actor.
    pub fn dialogue_place(&self) -> Option<FormId> {
        self.dialogue.as_ref().map(|c| c.through.unwrap_or(c.actor))
    }
}

/// `IsActorTalkingThroughActivator` on the calling actor (module notes).
pub fn is_actor_talking_through_activator(g: &mut Game, ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    yes(g.talking_through(r).is_some())
}

/// `activator.IsTalkingActivatorActor actor`: 1 when `actor` is the activator's talking
/// actor [documented: catalogue summary], set by script too [observed: capture ac6, 0
/// before, 1 after SetTalkingActivatorActor, 0 once cleared].
pub fn is_talking_activator_actor(g: &mut Game, ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let r = ctx.subject()?;
    let actor = a.form(0)?;
    yes(g.extra.get(&r).and_then(|e| e.talking_actor) == Some(actor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{group, le16, record, script, st, sub, tes4, top, u32s, unit, z};
    use crate::GameConfig;
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    std::thread_local! {
        /// How often this thread read the load order's scripts for who speaks.
        pub(super) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A panel no script names an actor for, and one whose own script names `SPEAKER`.
    const PANEL: FormId = FormId(0x910);
    const LINKED: FormId = FormId(0x911);
    const SPEAKER: FormId = FormId(0x920);

    fn with_panels(run: impl FnOnce(&mut Game)) {
        let set = st(0x1171, &[le16(1), vec![b'r'], le16(1)].concat());
        let code = script(&[(0x02, None, set)]);
        let scpt = record(b"SCPT", 0, 0x930, &[vec![sub(b"EDID", z("PanelScript"))], unit(0, &code, &[], &[SPEAKER.0])].concat());
        let bases = [record(b"TACT", 0, 0x901, &[]), record(b"TACT", 0, 0x902, &[sub(b"SCRI", u32s(&[0x930]))])].concat();
        let place = |id: FormId, base| record(b"REFR", 0x400, id.0, &[sub(b"NAME", u32s(&[base])), sub(b"DATA", vec![0; 24])]);
        let npc = record(b"NPC_", 0, 0x904, &[sub(b"EDID", z("PanelSpeaker"))]);
        let actor = record(b"ACHR", 0x400, SPEAKER.0, &[sub(b"NAME", u32s(&[0x904])), sub(b"DATA", vec![0; 24])]);
        let refs = [place(PANEL, 0x901), place(LINKED, 0x902), actor].concat();
        let cell = 0x903u32.to_le_bytes();
        let room = record(b"CELL", 0, 0x903, &[sub(b"DATA", vec![1])]);
        let cells = [room, group(cell, 6, &group(cell, 8, &refs))].concat();
        let bytes = [tes4(), top(b"NPC_", &npc), top(b"SCPT", &scpt), top(b"TACT", &bases), top(b"CELL", &cells)].concat();
        let plugins = [Plugin::parse(&bytes, "Panels.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
        let json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let placed = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &json, &placed);
        let world = World::new(&forms, &placed, SimConfig::default());
        let mut g = Game::new(&data, world, GameConfig::default());
        g.coop_game = true;
        SCANS.set(0);
        run(&mut g);
    }

    /// The host talks to a panel that speaks for itself while the others' AI steps ask
    /// whether that talk holds them: the scripts are read once, not three times an actor.
    #[test]
    fn a_co_op_talk_through_a_panel_reads_the_scripts_once() {
        with_panels(|g| {
            g.dialogue = Some(crate::dialogue::Conversation { actor: PANEL, through: Some(PANEL), line: None, choices: vec![], topic_list: false, lines: 0, then: None, ending: false });
            g.coop_talking.insert(PANEL);
            for id in 0xa00..0xa20 {
                assert!(!g.in_player_conversation(FormId(id)));
            }
            assert!(g.in_player_conversation(PANEL));
            assert!(!g.in_another_players_talk(PANEL));
            assert_eq!(SCANS.get(), 1);
        });
    }

    /// Another player's talk through a panel holds the actor its script names; that
    /// actor's death and what a script sets later still count.
    #[test]
    fn another_players_talk_through_a_panel_follows_the_actor_it_speaks_for() {
        with_panels(|g| {
            g.coop_talking.insert(LINKED);
            for _ in 0..32 {
                assert!(g.in_player_conversation(SPEAKER));
            }
            g.extra.entry(SPEAKER).or_default().dead = true;
            assert!(!g.in_player_conversation(SPEAKER));
            assert!(g.in_player_conversation(LINKED));
            g.extra.entry(SPEAKER).or_default().dead = false;
            assert!(g.in_player_conversation(SPEAKER));
            g.extra.entry(LINKED).or_default().talking_actor_set = true;
            assert!(!g.in_player_conversation(SPEAKER), "cleared by a script");
            assert_eq!(SCANS.get(), 1);
        });
    }
}
