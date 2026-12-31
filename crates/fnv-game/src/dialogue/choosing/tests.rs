//! The choice of a line against a plain one that asks every condition of every line: the
//! same line, reasons, random draws, trace and references brought into being.

use super::super::{is_own_speaker_condition, Blocked, Says, VOICE_GATE_FUNCTIONS};
use super::*;
use crate::cond::{combine_results, Cmp, CondResult, Operand, RunOn};
use crate::data::{info_flag, ActorDef, InfoDef};
use crate::ext_state::nvse_one111::ListKey;
use crate::game::GameConfig;
use crate::quest::QuestDef;
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Entry, Item, ItemKind};
use fnv_sim::refs::PlacedRef;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};

const CELL: FormId = FormId(0x9001);
const ITEM: u32 = 0x9030;
/// A man, a woman and a creature, and the reference of each. The man's voice lacks Allow
/// Default Dialog; the creature has the woman as its template for its traits.
const BASES: [u32; 3] = [0x9010, 0x9011, 0x9012];
const REFS: [u32; 3] = [0x9110, 0x9111, 0x9112];
const VOICES: [u32; 2] = [0x9201, 0x9202];
const FACTIONS: [u32; 2] = [0x9301, 0x9302];
const RACES: [u32; 2] = [0x9401, 0x9402];
const CLASSES: [u32; 2] = [0x9501, 0x9502];
/// Lists of voices and of actors.
const LISTS: [u32; 2] = [0x9601, 0x9602];
const QUESTS: [u32; 4] = [0x9701, 0x9702, 0x9703, 0x9704];
const TOPICS: [u32; 2] = [0x9801, 0x9802];
const FIRST_LINE: u32 = 0xA000;

fn placed(id: u32, sig: &[u8; 4], base: u32) -> PlacedRef {
    PlacedRef {
        id: FormId(id),
        sig: *sig,
        edid: None,
        base: FormId(base),
        cell: Some(CELL),
        stored_in: Some(CELL),
        plugin: 0,
        flags: 0,
        in_persistent_group: false,
        pos: [0.0; 3],
        rot: [0.0; 3],
        scale: None,
        count: None,
        ammo: None,
        health: None,
        owner: None,
        lock: None,
        teleport: None,
        enable_parent: None,
        linked: None,
        patrol_idle: None,
        patrol_topic: None,
        merchant_container: None,
        marker_reputation: None,
        open_by_default: false,
        primitive: None,
        activate_parents: vec![],
        parent_activate_only: false,
        ignored_by_sandbox: false,
        prompt: None,
        radiation: None,
        radius: None,
        encounter_zone: None,
        level_modifier: None,
        map_marker: None,
        radio: None,
    }
}

fn base(id: u32, sig: &[u8; 4], data: BaseData) -> BaseForm {
    BaseForm { id: FormId(id), sig: *sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data }
}

fn env() -> (GameData, FormStore, RefTable) {
    let lo = LoadOrder::new(&[]).unwrap();
    let schema = Schema::default();
    let mut forms = FormStore::build(&lo, &schema);
    let mut refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, FunctionTable::default(), &serde_json::json!({}), &refs);
    forms.bases.insert(FormId(ITEM), base(ITEM, b"MISC", BaseData::Item(Item::minimal(ItemKind::Misc, Some(1), Some(1.0)))));
    data.sigs.insert(FormId(ITEM), *b"MISC");
    for (k, (&id, &at)) in BASES.iter().zip(&REFS).enumerate() {
        let sig = if k == 2 { b"CREA" } else { b"NPC_" };
        forms.bases.insert(FormId(id), base(id, sig, BaseData::Actor(ActorBase { entries: vec![Entry::new(FormId(ITEM), 1)], attributes: Some([5; 7]) })));
        data.sigs.insert(FormId(id), *sig);
        data.actors.insert(
            FormId(id),
            ActorDef {
                sig: *sig,
                factions: vec![(FormId(FACTIONS[k % 2]), k as i8)],
                voice: Some(FormId(VOICES[k % 2])),
                female: k == 1,
                race: Some(FormId(RACES[k % 2])),
                class: Some(FormId(CLASSES[k % 2])),
                creature_type: (k == 2).then_some(1),
                attributes: Some([5; 7]),
                template: (k == 2).then_some(FormId(BASES[1])),
                template_traits: k == 2,
                ..Default::default()
            },
        );
        refs.refs.insert(FormId(at), placed(at, if k == 2 { b"ACRE" } else { b"ACHR" }, id));
    }
    refs.by_cell.insert(CELL, REFS.map(FormId).to_vec());
    data.voices_without_default.insert(FormId(VOICES[0]));
    data.child_races.insert(FormId(RACES[1]));
    data.form_lists.insert(FormId(LISTS[0]), vec![FormId(VOICES[1])]);
    data.form_lists.insert(FormId(LISTS[1]), vec![FormId(BASES[0]), FormId(BASES[2])]);
    (data, forms, refs)
}

fn below(rng: &mut ChaCha8Rng, n: u32) -> u32 {
    rng.next_u32() % n
}

fn pick(rng: &mut ChaCha8Rng, from: &[u32]) -> u32 {
    from[below(rng, from.len() as u32) as usize]
}

fn form(rng: &mut ChaCha8Rng, from: &[u32]) -> Vec<ArgValue> {
    vec![ArgValue::Value(Value::Ref(pick(rng, from)))]
}

/// A condition on one of the functions remembered.
fn settled_condition(rng: &mut ChaCha8Rng) -> (u16, Vec<ArgValue>) {
    match below(rng, 16) {
        0..=3 => (0x1AB, form(rng, &[VOICES[0], VOICES[1], LISTS[0]])),
        4..=6 => (0x48, form(rng, &[BASES[0], BASES[1], BASES[2], REFS[0]])),
        7 | 8 => (0x47, form(rng, &FACTIONS)),
        9 => (0x45, form(rng, &RACES)),
        10 => (0x44, form(rng, &CLASSES)),
        11 => (0x174, form(rng, &LISTS)),
        12 => (0x46, vec![ArgValue::Enum(below(rng, 2) as u16)]),
        13 => (0x1B6, vec![ArgValue::Enum(below(rng, 2) as u16)]),
        14 => (0x2E, vec![]),
        _ => (pick(rng, &[0x40, 0x16D]) as u16, vec![]),
    }
}

/// A condition on any function: remembered ones, a random percent, ones that bring the
/// reference into being or its effects up to date, one nobody knows, and parameters that
/// are null or of the wrong kind.
fn condition(rng: &mut ChaCha8Rng) -> Condition {
    let (function, params) = match below(rng, 24) {
        0 | 1 => (0x4D, vec![]),
        2 => (0x0E, vec![ArgValue::Enum(crate::actor_values::INTELLIGENCE)]),
        3 => (pick(rng, &[0xB6, 0x2F]) as u16, form(rng, &[ITEM])),
        4 => (0xE00, vec![]),
        5 => (pick(rng, &[0x48, 0x1AB, 0x47]) as u16, vec![ArgValue::Value(Value::Ref(0))]),
        6 => (pick(rng, &[0x1AB, 0x47, 0x46]) as u16, vec![]),
        7 => (0x3A, form(rng, &QUESTS)),
        _ => settled_condition(rng),
    };
    let run_on = match below(rng, 14) {
        0 | 1 => RunOn::Target,
        2 => RunOn::Reference(Some(pick(rng, &REFS))),
        3 => RunOn::Reference(None),
        4 => RunOn::CombatTarget,
        5 => RunOn::LinkedReference,
        _ => RunOn::Subject,
    };
    let (cmp, rhs) = match function {
        0x4D => (Cmp::Lt, 50.0),
        _ if below(rng, 4) == 0 => (Cmp::Eq, 0.0),
        _ => (Cmp::Ne, 0.0),
    };
    let rhs = if below(rng, 20) == 0 { Operand::Global(None) } else { Operand::Value(rhs) };
    Condition { cmp, or: below(rng, 3) != 0, run_on, function, params, rhs }
}

fn conditions(rng: &mut ChaCha8Rng, up_to: u32) -> Vec<Condition> {
    (0..below(rng, up_to + 1)).map(|_| condition(rng)).collect()
}

/// New topics, lines and quests in `data`.
fn write_dialogue(data: &mut GameData, rng: &mut ChaCha8Rng) {
    data.infos.clear();
    data.topics.clear();
    data.topic_quest_order.clear();
    for q in QUESTS {
        // One quest in three asks nothing but who speaks, as most of the game's do.
        let conditions = if below(rng, 3) == 0 {
            (0..1 + below(rng, 4)).map(|_| settled_condition(rng)).map(|(function, params)| Condition { cmp: Cmp::Eq, or: true, run_on: RunOn::Subject, function, params, rhs: Operand::Value(1.0) }).collect()
        } else {
            conditions(rng, 3)
        };
        data.quests.insert(FormId(q), QuestDef { form: FormId(q), priority: 50 + below(rng, 2) as u8, conditions, ..Default::default() });
    }
    let mut next = FIRST_LINE;
    for t in TOPICS {
        let mut lines = Vec::new();
        for _ in 0..below(rng, 30) {
            let mut flags = 0;
            for (flag, one_in) in [(info_flag::RANDOM, 2), (info_flag::RANDOM_END, 6), (info_flag::SAY_ONCE_A_DAY, 8), (info_flag::LOW_INTELLIGENCE, 25), (info_flag::HIGH_INTELLIGENCE, 25)] {
                if below(rng, one_in) == 0 {
                    flags |= flag;
                }
            }
            // Now and then a quest nobody defines.
            let quest = (below(rng, 12) != 0).then(|| FormId(pick(rng, &[QUESTS[0], QUESTS[1], QUESTS[2], QUESTS[3], QUESTS[0], QUESTS[1], 0x97FF])));
            let speaker = (below(rng, 4) == 0).then(|| FormId(pick(rng, &[BASES[0], BASES[1], BASES[2], REFS[0]])));
            let def = InfoDef { quest, speaker, conditions: conditions(rng, 3), topic: Some(FormId(t)), say_once: below(rng, 6) == 0, flags, ..Default::default() };
            data.infos.insert(FormId(next), def);
            lines.push(FormId(next));
            next += 1;
        }
        data.topics.insert(FormId(t), lines);
        data.topic_quest_order.insert(FormId(t), QUESTS.iter().enumerate().map(|(k, q)| (FormId(*q), (k * 3) % 4)).collect());
    }
}

/// A game over `data`; those made with the same `seed` are the same.
fn game<'a>(data: &'a GameData, forms: &'a FormStore, refs: &'a RefTable, seed: u64) -> Game<'a> {
    let mut g = Game::new(data, World::new(forms, refs, SimConfig::default()), GameConfig { seed, ..Default::default() });
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    for q in QUESTS {
        g.quests.entry(FormId(q)).or_default().running = below(&mut rng, 5) != 0;
    }
    g
}

/// Things happen between two choices, the same for the same `rng`.
fn pass_time(g: &mut Game, rng: &mut ChaCha8Rng) {
    let info = FormId(FIRST_LINE + below(rng, 60));
    let who = FormId(pick(rng, &REFS));
    match below(rng, 6) {
        0 | 1 => {
            g.said.insert((who, info));
        }
        2 => {
            let hours = -20.0 * f64::from(below(rng, 2));
            g.said_day.entry(who).or_default().insert(info, hours);
        }
        3 => g.extra.entry(who).or_default().dead = true,
        4 => {
            let q = FormId(pick(rng, &QUESTS));
            let running = below(rng, 2) == 0;
            g.quests.entry(q).or_default().running = running;
        }
        _ => {
            g.edit_info(info, |d| d.conditions.clear());
        }
    }
}

/// What a choice may leave behind.
fn assert_same(a: &Game, b: &Game, at: &str) {
    assert!(a.rng == b.rng, "{at}: other random draws");
    assert_eq!(a.events, b.events, "{at}");
    assert_eq!((&a.unhandled, &a.unhandled_by, &a.stubbed), (&b.unhandled, &b.unhandled_by, &b.stubbed), "{at}");
    let known = |g: &Game| g.world.changed().map(|(id, _)| id).collect::<Vec<_>>();
    assert_eq!(known(a), known(b), "{at}: other references brought into being");
    assert_eq!((a.condition_target, a.listen_boost_on), (b.condition_target, b.listen_boost_on), "{at}");
}

// ---- the plain choice ------------------------------------------------------------------

fn plain_refuses(g: &Game, def: &InfoDef, speaker: FormId) -> bool {
    let quest_names = def.quest.and_then(|q| g.data.quests.get(&q)).is_some_and(|q| q.conditions.iter().any(is_own_speaker_condition));
    def.speaker.is_some_and(|s| !def.conditions.iter().any(is_own_speaker_condition) && !quest_names && s != speaker && Some(s) != base_of(g, speaker))
}

fn plain_verdict(g: &mut Game, speaker: FormId, listener: Option<FormId>, info: FormId, says: Says) -> Result<Vec<CondResult>, Blocked> {
    let data = g.data;
    let dv = g.dialogue_view();
    let Some(def) = dv.info(&info) else { return Err(Blocked::NotALine) };
    let listener = listener.map(|l| g.conditions_target(l));
    if def.say_once && g.said_once(info) {
        return Err(Blocked::SaidOnce);
    }
    let (low, high) = (def.has(info_flag::LOW_INTELLIGENCE), def.has(info_flag::HIGH_INTELLIGENCE));
    if (low || high) && g.player_dim() != low {
        return Err(Blocked::Intelligence { low });
    }
    if def.has(info_flag::SAY_ONCE_A_DAY) {
        if let Some(&at) = g.said_day.get(&speaker).and_then(|m| m.get(&info)) {
            let ago = g.game_hours() - at;
            if ago < g.say_once_a_day_hours() {
                return Err(Blocked::SaidToday { hours_ago: ago });
            }
        }
    }
    if let Some(s) = def.speaker.filter(|_| says == Says::Actor && plain_refuses(g, def, speaker)) {
        return Err(Blocked::Speaker(s));
    }
    if let Some(q) = def.quest {
        if !data.quests.contains_key(&q) || !g.quests.get(&q).is_some_and(|s| s.running) {
            return Err(Blocked::QuestNotRunning(q));
        }
        let conds = g.condition_list(ListKey::Three(q, -1, 0), &data.quests[&q].conditions);
        if !conds.is_empty() {
            let r = g.eval_conditions(&conds, Some(speaker), listener, &format!("QUST {q} dialogue"));
            if !combine_results(&r) {
                return Err(Blocked::QuestConditions(q, r));
            }
        }
    }
    if says != Says::Station && speaker != FormId::PLAYER_REF && def.speaker.is_none() && g.voice_without_default(speaker) {
        let gate = |c: &Condition| VOICE_GATE_FUNCTIONS.contains(&c.function);
        let quest_gates = def.quest.and_then(|q| data.quests.get(&q)).is_some_and(|q| q.conditions.iter().any(gate));
        if !quest_gates && !def.conditions.iter().any(gate) {
            return Err(Blocked::VoiceType);
        }
    }
    let conds = g.condition_list(ListKey::One(info), &def.conditions);
    let label = format!("INFO {info}");
    let r = if listener == Some(FormId::PLAYER_REF) {
        g.with_listen_boost(|g| g.eval_conditions(&conds, Some(speaker), listener, &label))
    } else {
        g.eval_conditions(&conds, Some(speaker), listener, &label)
    };
    if combine_results(&r) {
        Ok(r)
    } else {
        Err(Blocked::Conditions(r))
    }
}

fn plain_select(g: &mut Game, speaker: FormId, listener: Option<FormId>, topic: FormId, says: Says) -> Option<FormId> {
    let lines = g.data.lines_tried(topic);
    let dv = g.dialogue_view();
    let listener = listener.map(|l| g.conditions_target(l));
    let flag = |i: &FormId, f: u16| dv.info(i).is_some_and(|d| d.has(f));
    let mut at = 0;
    while at < lines.len() {
        let mut end = at + 1;
        if flag(&lines[at], info_flag::RANDOM) {
            while end < lines.len() && flag(&lines[end], info_flag::RANDOM) && !flag(&lines[end - 1], info_flag::RANDOM_END) {
                end += 1;
            }
        }
        let mut sayable = Vec::new();
        for &i in &lines[at..end] {
            if plain_verdict(g, speaker, listener, i, says).is_ok() {
                sayable.push(i);
            }
        }
        match sayable.len() {
            0 => {}
            1 => return Some(sayable[0]),
            n => return Some(sayable[g.rng.next_u32() as usize % n]),
        }
        at = end;
    }
    None
}

fn plain_choose(g: &mut Game, speaker: FormId, listener: Option<FormId>, topic: FormId, in_stead: bool) -> Option<FormId> {
    let lines = g.data.lines_tried(topic);
    let dv = g.dialogue_view();
    let none = !lines.is_empty() && lines.iter().all(|i| dv.info(i).is_some_and(|d| plain_refuses(g, d, speaker)));
    plain_select(g, speaker, listener, topic, if in_stead && none { Says::InStead } else { Says::Actor })
}

/// Who speaks to whom about what.
fn asked(rng: &mut ChaCha8Rng) -> (FormId, Option<FormId>, FormId) {
    let player = FormId::PLAYER_REF.0;
    let speaker = FormId(pick(rng, &[REFS[0], REFS[1], REFS[2], REFS[0], REFS[1], player]));
    let listener = [None, Some(FormId(player)), Some(FormId(REFS[1]))][below(rng, 3) as usize];
    (speaker, listener, FormId(pick(rng, &TOPICS)))
}

// ---- tests -----------------------------------------------------------------------------

#[test]
fn a_choice_is_the_one_every_condition_asked_gives() {
    let (mut data, forms, refs) = env();
    let mut rng = ChaCha8Rng::seed_from_u64(0x11E5);
    let (mut said, mut silent, mut drew) = (0, 0, 0);
    for round in 0..250 {
        write_dialogue(&mut data, &mut rng);
        let (mut new, mut plain) = (game(&data, &forms, &refs, round), game(&data, &forms, &refs, round));
        for step in 0..8 {
            let (speaker, listener, topic) = asked(&mut rng);
            let in_stead = below(&mut rng, 2) == 0;
            let at = format!("round {round} step {step}: {speaker} to {listener:?} on {topic}");
            let before = plain.rng.clone();
            let line = plain_choose(&mut plain, speaker, listener, topic, in_stead);
            assert_eq!(new.choose_said_line(speaker, listener, topic, in_stead), line, "{at}");
            assert_same(&new, &plain, &at);
            said += u32::from(line.is_some());
            silent += u32::from(line.is_none());
            drew += u32::from(plain.rng != before);
            let mut again = rng.clone();
            pass_time(&mut new, &mut again);
            pass_time(&mut plain, &mut rng);
        }
    }
    assert!(said > 100 && silent > 100 && drew > 100, "said {said}, silent {silent}, drew {drew}");
}

/// The reasons `line_verdict` gives, and those a choice goes by (without their conditions).
#[test]
fn the_reasons_are_the_same() {
    let (mut data, forms, refs) = env();
    let mut rng = ChaCha8Rng::seed_from_u64(0x2EA5);
    for round in 0..120 {
        write_dialogue(&mut data, &mut rng);
        let mut games = [0, 1, 2].map(|_| game(&data, &forms, &refs, round));
        for _ in 0..4 {
            let mut again = [rng.clone(), rng.clone()];
            pass_time(&mut games[0], &mut again[0]);
            pass_time(&mut games[1], &mut again[1]);
            pass_time(&mut games[2], &mut rng);
        }
        let [plain, asked_alone, choosing] = &mut games;
        let (speaker, listener, topic) = asked(&mut rng);
        let says = [Says::Actor, Says::InStead, Says::Station][below(&mut rng, 3) as usize];
        let mut now = Choosing::default();
        for info in data.lines_tried(topic).into_iter().chain([FormId(0xFFFF)]) {
            let at = format!("round {round}: {speaker} to {listener:?}, {info}");
            let want = plain_verdict(plain, speaker, listener, info, says);
            assert_eq!(asked_alone.line_verdict(speaker, listener, info, says), want, "{at}");
            assert_same(asked_alone, plain, &at);
            let got = choosing.line_rules(speaker, listener, info, says, false, Some(&mut now));
            let bare = match want {
                Ok(_) => Ok(Vec::new()),
                Err(Blocked::QuestConditions(q, _)) => Err(Blocked::QuestConditions(q, Vec::new())),
                Err(Blocked::Conditions(_)) => Err(Blocked::Conditions(Vec::new())),
                Err(other) => Err(other),
            };
            assert_eq!(got, bare, "{at}");
            assert_same(choosing, plain, &at);
        }
    }
}

/// Every function remembered gives the value the condition gives, and leaves nothing behind.
#[test]
fn a_settled_function_only_reads() {
    let (data, forms, refs) = env();
    let mut rng = ChaCha8Rng::seed_from_u64(0x5E77);
    let mut g = game(&data, &forms, &refs, 1);
    let fresh = game(&data, &forms, &refs, 1);
    let mut now = Choosing::default();
    let label = || "test".to_string();
    for _ in 0..2000 {
        let (function, params) = settled_condition(&mut rng);
        let c = Condition { cmp: Cmp::Eq, or: false, run_on: RunOn::Subject, function, params, rhs: Operand::Value(1.0) };
        let on = FormId(pick(&mut rng, &[REFS[0], REFS[1], REFS[2], FormId::PLAYER_REF.0, 0xDEAD]));
        let param = settled(&c).expect("a function remembered");
        let value = g.condition_value(&c, Some(on), "test");
        assert_eq!(g.settled_value(&c, on, param, &label, &mut now), value, "{c:?} on {on}");
        assert_eq!(g.settled_value(&c, on, param, &label, &mut Choosing::default()), value, "{c:?} on {on}");
    }
    assert_same(&g, &fresh, "settled functions");
}

/// A function that is not one of them ends what is remembered; a random percent does not,
/// but its quest is asked again for the next line.
#[test]
fn anything_else_that_runs_ends_what_is_remembered() {
    let (data, forms, refs) = env();
    let mut g = game(&data, &forms, &refs, 1);
    let ask = |function, params| Condition { cmp: Cmp::Ge, or: false, run_on: RunOn::Subject, function, params, rhs: Operand::Value(0.0) };
    let who = ask(GET_IS_VOICE_TYPE, vec![ArgValue::Value(Value::Ref(VOICES[0]))]);
    let sex = ask(0x46, vec![ArgValue::Enum(0)]);
    let percent = ask(GET_RANDOM_PERCENT, vec![]);
    let equipped = ask(0xB6, vec![ArgValue::Value(Value::Ref(ITEM))]);
    let (speaker, label) = (Some(FormId(REFS[0])), || "test".to_string());
    let mut now = Choosing::default();
    let answer = g.settle_conditions(&[who.clone(), sex.clone()], speaker, None, &label, &mut now);
    assert_eq!(answer, Answer { passed: true, settled: true });
    assert_eq!((now.who.len(), now.values.len()), (1, 1));
    let answer = g.settle_conditions(&[who.clone(), percent], speaker, None, &label, &mut now);
    assert_eq!(answer, Answer { passed: true, settled: false });
    assert_eq!((now.who.len(), now.values.len()), (1, 1));
    let answer = g.settle_conditions(&[who, sex, equipped], speaker, None, &label, &mut now);
    assert_eq!(answer, Answer { passed: true, settled: false });
    assert_eq!((now.who.len(), now.values.len()), (0, 0));
}

/// The kept order goes with the data it was read from.
#[test]
fn other_data_is_sorted_anew() {
    let (mut data, forms, refs) = env();
    write_dialogue(&mut data, &mut ChaCha8Rng::seed_from_u64(3));
    data.topics.insert(FormId(TOPICS[0]), vec![FormId(FIRST_LINE), FormId(FIRST_LINE + 1)]);
    let (mut other, _, _) = env();
    other.topics.insert(FormId(TOPICS[0]), vec![FormId(FIRST_LINE + 5)]);
    let mut g = game(&data, &forms, &refs, 1);
    for _ in 0..2 {
        assert_eq!(g.tried(FormId(TOPICS[0]))[..], data.lines_tried(FormId(TOPICS[0]))[..]);
    }
    g.data = &other;
    assert_eq!(g.tried(FormId(TOPICS[0]))[..], [FormId(FIRST_LINE + 5)]);
}
