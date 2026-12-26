//! Ash and goo piles on a synthetic plugin (no game data): a weapon's critical effect
//! goes on with On Death only when the hit kills, AttachAshPile places the pile at the
//! actor linked to it, counts Disintegrations for the player's kills, places one pile
//! only, and ResurrectActor takes it away. docs/spec-notes/ash-piles.md.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::ash_piles::CritEffect;
use fnv_game::functions::Ctx;
use fnv_game::game::{ActMode, Game, GameConfig};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::vm::{ArgValue, Value};
use fnv_script::FunctionTable;
use fnv_sim::world::Outcome;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const ASH: u32 = 0x1B;
const GOO: u32 = 0x22;
const RAIDER: u32 = 0x400;
const RAIDER_REF: FormId = FormId(0x401);
const DISINTEGRATE_FX: u32 = 0x850;
const DISINTEGRATE: u32 = 0x860;
const ATTACH_ASH_PILE: u16 = 0x1211;
const P: FormId = FormId::PLAYER_REF;

fn f32b(v: f32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// MGEF DATA (72 bytes): Value Modifier of Perception, flags Hostile | Detrimental | No
/// Death Dispel (as the shipped Disintegration's).
fn mgef(fid: u32) -> Vec<u8> {
    let flags = 1 | 4 | (1 << 28);
    let data = [u32s(&[flags]), f32b(0.0), u32s(&[0]), (-1i32).to_le_bytes().to_vec(), (-1i32).to_le_bytes().to_vec(), vec![0; 4], vec![0; 4], f32b(1.0), vec![0; 24], vec![0; 8], u32s(&[0]), 6i32.to_le_bytes().to_vec()].concat();
    record(b"MGEF", 0, fid, &[sub(b"EDID", z("Disintegration")), sub(b"DATA", data)])
}

fn spel(fid: u32) -> Vec<u8> {
    let subs = vec![
        sub(b"EDID", z("DisintegrationFXSpell")),
        sub(b"SPIT", [u32s(&[0, 0, 0]), vec![0; 4]].concat()),
        sub(b"EFID", DISINTEGRATE_FX.to_le_bytes().to_vec()),
        sub(b"EFIT", [u32s(&[1, 0, 4, 0]), 6i32.to_le_bytes().to_vec()].concat()),
    ];
    record(b"SPEL", 0, fid, &subs)
}

fn acti(fid: u32, edid: &str, name: &str, model: &str) -> Vec<u8> {
    record(b"ACTI", 0, fid, &[sub(b"EDID", z(edid)), sub(b"FULL", z(name)), sub(b"MODL", z(model))])
}

fn npc(fid: u32, edid: &str) -> Vec<u8> {
    record(b"NPC_", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())])
}

fn plugin_bytes() -> Vec<u8> {
    let actis = [acti(ASH, "DefaultAshPile1", "Ash Pile", "Effects\\AshPile01.NIF"), acti(GOO, "DefaultAshPile2", "Goo Pile", "Effects\\GooPile01.NIF")].concat();
    let npcs = [npc(0x7, "Player"), npc(RAIDER, "Raider")].concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let data = [f32b(100.0), f32b(200.0), f32b(10.0), f32b(0.0), f32b(0.0), f32b(1.5)].concat();
    let refs = record(b"ACHR", 0, RAIDER_REF.0, &[sub(b"NAME", RAIDER.to_le_bytes().to_vec()), sub(b"DATA", data)]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    [
        tes4(),
        top(b"ACTI", &actis),
        top(b"NPC_", &npcs),
        top(b"MGEF", &mgef(DISINTEGRATE_FX)),
        top(b"SPEL", &spel(DISINTEGRATE)),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Piles.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    g
}

fn call(g: &mut Game, on: FormId, op: u16, args: &[ArgValue]) {
    let ctx = Ctx { unit: "test".into(), opcode: op, on: Some(on), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    let before = g.events.len();
    g.call_function(&ctx, args);
    for e in &g.events[before..] {
        if let EventKind::CallFailed { name, error, .. } | EventKind::Unhandled { name, unit: error, .. } = &e.kind {
            panic!("0x{op:04X} {name}: {error}");
        }
    }
}

fn num(v: f64) -> ArgValue {
    ArgValue::Value(Value::Num(v))
}

#[test]
fn on_death_crit_effects_need_a_kill() {
    let f = fixture();
    let mut g = game(&f);
    let spell = FormId(DISINTEGRATE);
    assert_eq!(g.apply_crit_effect(RAIDER_REF, spell, true, false, Some(P)), CritEffect::NotKilled);
    assert_eq!(g.apply_crit_effect(P, spell, false, false, None), CritEffect::NotApplied);
    assert!(g.kill(RAIDER_REF, Some(P)));
    let CritEffect::Applied(ids) = g.apply_crit_effect(RAIDER_REF, spell, true, true, Some(P)) else { panic!("not applied") };
    assert_eq!(ids.len(), 1);
    // Applied after the death: No Death Dispel keeps it on the corpse.
    assert!(g.effects.iter().any(|e| e.target == RAIDER_REF && e.source == spell));
    // An effect for the living is not given to a corpse.
    assert_eq!(g.apply_crit_effect(RAIDER_REF, spell, false, false, Some(P)), CritEffect::NotApplied);
}

#[test]
fn attach_ash_pile_places_one_linked_pile() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.kill(RAIDER_REF, Some(P)));
    call(&mut g, RAIDER_REF, ATTACH_ASH_PILE, &[num(2.0)]);
    let pile = g.extra[&RAIDER_REF].ash_pile.expect("a pile");
    let s = g.world.peek(pile).unwrap();
    assert_eq!(s.base, FormId(GOO));
    assert_eq!(s.pos, [100.0, 200.0, 10.0]);
    assert_eq!(s.rot, [0.0, 0.0, 1.5]);
    assert_eq!(g.ash_pile_source(pile), Some(RAIDER_REF));
    assert_eq!(g.misc_stat(fnv_game::misc_stats::DISINTEGRATIONS), 1.0);
    // A second call leaves the one pile.
    call(&mut g, RAIDER_REF, ATTACH_ASH_PILE, &[]);
    assert_eq!(g.extra[&RAIDER_REF].ash_pile, Some(pile));
    assert_eq!(g.misc_stat(fnv_game::misc_stats::DISINTEGRATIONS), 1.0);
    // Brought back to life, the actor's pile goes.
    g.resurrect(RAIDER_REF, false);
    assert!(g.world.peek(pile).unwrap().deleted());
    assert_eq!(g.extra[&RAIDER_REF].ash_pile, None);
}

/// #6104: the goo a death plays until stopped stops when the actor is brought back; a
/// shader on someone else plays on, and one played on the living actor after it stays.
#[test]
fn resurrect_stops_the_death_shaders_played_on_the_body() {
    let f = fixture();
    let mut g = game(&f);
    let (goo1, goo2, other) = (FormId(0x0009BA49), FormId(0x0009BA4A), FormId(0x0009BA4B));
    assert!(g.kill(RAIDER_REF, Some(P)));
    assert!(g.script_looks.play(RAIDER_REF, goo1, None, |_| None));
    assert!(g.script_looks.play(RAIDER_REF, goo2, None, |_| None));
    assert!(g.script_looks.play(P, other, None, |_| None));
    g.resurrect(RAIDER_REF, false);
    let on = |g: &Game, r: FormId| g.script_looks.shaders.iter().filter(|p| p.on == r).map(|p| p.shader).collect::<Vec<_>>();
    assert!(on(&g, RAIDER_REF).is_empty());
    assert_eq!(on(&g, P), [other]);
    // Alive: ResurrectActor on a living actor only heals; a shader played meanwhile stays.
    assert!(g.script_looks.play(RAIDER_REF, goo1, None, |_| None));
    g.resurrect(RAIDER_REF, false);
    assert_eq!(on(&g, RAIDER_REF), [goo1]);
}

/// #1615: every activation of a pile opens the inventory of the body it came from, the
/// player's own (once, by the shared default action) and a script's; a pile taken away by
/// ResurrectActor opens nothing.
#[test]
fn activating_a_pile_opens_the_body_it_came_from() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.kill(RAIDER_REF, Some(P)));
    let pile = g.attach_ash_pile(RAIDER_REF, 1).unwrap();
    let from = g.events.len();
    let done = g.default_activation_by_hand(pile).unwrap().expect("not refused");
    assert_eq!(done.activation.outcome, Outcome::OpenedContainer { container: RAIDER_REF });
    assert_eq!(done.activated_event, from);
    let activated = |g: &Game| g.events.iter().filter(|e| matches!(e.kind, EventKind::Activated { reference, .. } if reference == pile)).count();
    assert_eq!(activated(&g), 1);
    assert_eq!(g.activating(P), Some(pile));
    let v = g.activate(P, pile, ActMode::Default).unwrap();
    assert_eq!(v.pointer("/result").and_then(Json::as_str), Some("opened_container"));
    assert_eq!(activated(&g), 2);
    g.resurrect(RAIDER_REF, false);
    let v = g.activate(P, pile, ActMode::Hand).unwrap();
    assert_ne!(v.pointer("/result").and_then(Json::as_str), Some("opened_container"));
}

#[test]
fn the_default_pile_is_ash() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(g.ash_pile_base(1), FormId(ASH));
    assert_eq!(g.ash_pile_base(7), FormId(ASH));
    assert_eq!(g.ash_pile_base(2), FormId(GOO));
    // Killed by someone else: no Disintegration for the player.
    assert!(g.kill(RAIDER_REF, None));
    call(&mut g, RAIDER_REF, ATTACH_ASH_PILE, &[]);
    let pile = g.extra[&RAIDER_REF].ash_pile.unwrap();
    assert_eq!(g.world.peek(pile).unwrap().base, FormId(ASH));
    assert_eq!(g.misc_stat(fnv_game::misc_stats::DISINTEGRATIONS), 0.0);
}

const SET_CRITICAL_STAGE: u16 = 0x1212;

/// Co-op: the host's critical stage and pile link reach a guest's game under the host's
/// numbers, and the guest's body is culled and its pile searches that body, as on the host.
#[test]
fn a_guest_follows_the_hosts_critical_stage_and_pile_link() {
    use fnv_game::ash_piles::{CriticalMark, PileLink};
    let f = fixture();
    let mut host = game(&f);
    assert!(host.kill(RAIDER_REF, Some(P)));
    call(&mut host, RAIDER_REF, ATTACH_ASH_PILE, &[num(1.0)]);
    call(&mut host, RAIDER_REF, SET_CRITICAL_STAGE, &[num(4.0)]);
    let pile = host.extra[&RAIDER_REF].ash_pile.unwrap();
    assert!(host.culled(RAIDER_REF));
    // What the host sends: the actor's stage and the pile's source, nothing else.
    let marks = host.critical_marks();
    assert!(marks.contains(&CriticalMark { reference: RAIDER_REF, stage: 4, source: None }));
    assert!(marks.contains(&CriticalMark { reference: pile, stage: 0, source: Some(RAIDER_REF) }));
    assert_eq!(marks.len(), 2);

    // The guest has the pile under the host's number (the stream's `Exists`), the raider as
    // its plugin places it, and has not culled it.
    let mut guest = game(&f);
    assert!(!guest.culled(RAIDER_REF));
    assert_eq!(guest.follow_ash_pile(pile, RAIDER_REF), PileLink::Wait, "the pile is not made here yet");
    guest.world.place_as(pile, FormId(ASH), Some(FormId(CELL)), [100.0, 200.0, 10.0], [0.0; 3]).unwrap();
    assert_eq!(guest.ash_pile_source(pile), None, "made, not yet linked: searching it opens nothing");
    assert!(guest.follow_critical_stage(RAIDER_REF, 4));
    assert!(!guest.follow_critical_stage(RAIDER_REF, 4), "the same stage again changes nothing");
    assert_eq!(guest.script_looks.critical_changed, vec![RAIDER_REF], "the engine is told to hide the body once");
    assert!(guest.culled(RAIDER_REF));
    assert_eq!(guest.follow_ash_pile(pile, RAIDER_REF), PileLink::Linked(true));
    assert_eq!(guest.follow_ash_pile(pile, RAIDER_REF), PileLink::Linked(false));
    assert_eq!(guest.ash_pile_source(pile), Some(RAIDER_REF));
    assert_eq!(guest.extra[&RAIDER_REF].ash_pile, Some(pile));
    // Activating it searches the raider's body, as on the host.
    let done = guest.default_activation_by_hand(pile).unwrap().expect("not refused");
    assert_eq!(done.activation.outcome, Outcome::OpenedContainer { container: RAIDER_REF });

    // The host brings the actor back: stage none, the pile goes with it.
    host.resurrect(RAIDER_REF, false);
    assert!(host.critical_marks().is_empty(), "the index drops both references");
    assert!(guest.script_looks.play(RAIDER_REF, FormId(0x850), None, |_| None));
    assert!(guest.follow_critical_stage(RAIDER_REF, 0));
    assert!(!guest.culled(RAIDER_REF));
    assert!(guest.script_looks.shaders.is_empty(), "an indefinite dissolve must not hide the resurrected actor");
    assert!(guest.world.peek(pile).unwrap().deleted());
    assert_eq!(guest.follow_ash_pile(pile, RAIDER_REF), PileLink::Wait, "no link to a pile that is gone");
    assert_eq!(guest.extra[&RAIDER_REF].ash_pile, None);
    assert!(!guest.follow_critical_stage(RAIDER_REF, 0), "none again changes nothing");
}

/// Piles never resolve to a body they do not belong to: a link from a number this world
/// cannot hold, or to something that is not a pile, is refused, and a guest's own pile
/// (numbered above the host's) is not touched by the host's.
#[test]
fn a_pile_link_across_id_spaces_names_only_its_own_body() {
    use fnv_game::ash_piles::PileLink;
    const GUEST_PILE: FormId = FormId(0xFF80_0000);
    const HOST_PILE: FormId = FormId(0xFF00_0123);
    let f = fixture();
    let mut guest = game(&f);
    let at = |g: &mut Game, id: FormId, base: u32| g.world.place_as(id, FormId(base), Some(FormId(CELL)), [0.0; 3], [0.0; 3]).unwrap();
    at(&mut guest, HOST_PILE, ASH);
    at(&mut guest, GUEST_PILE, GOO);
    // The guest's own pile of its own body.
    guest.extra.entry(GUEST_PILE).or_default().ash_pile_source = Some(P);
    guest.extra.entry(P).or_default().ash_pile = Some(GUEST_PILE);
    // The host's, of the raider.
    assert_eq!(guest.follow_ash_pile(HOST_PILE, RAIDER_REF), PileLink::Linked(true));
    assert_eq!(guest.ash_pile_source(HOST_PILE), Some(RAIDER_REF));
    assert_eq!(guest.ash_pile_source(GUEST_PILE), Some(P), "the guest's own pile still names its own body");
    assert_eq!(guest.extra[&P].ash_pile, Some(GUEST_PILE));
    assert_eq!(guest.extra[&RAIDER_REF].ash_pile, Some(HOST_PILE));
    // Not a created reference, itself, or a reference that is not a pile: refused.
    assert!(matches!(guest.follow_ash_pile(RAIDER_REF, P), PileLink::Refused(_)));
    assert!(matches!(guest.follow_ash_pile(HOST_PILE, HOST_PILE), PileLink::Refused(_)));
    let not_a_pile = FormId(0xFF00_0200);
    at(&mut guest, not_a_pile, RAIDER);
    assert!(matches!(guest.follow_ash_pile(not_a_pile, RAIDER_REF), PileLink::Refused(_)));
    assert_eq!(guest.ash_pile_source(not_a_pile), None);
    // A source this world does not have yet: wait, and no link made.
    let later = FormId(0xFF00_0300);
    at(&mut guest, later, ASH);
    assert_eq!(guest.follow_ash_pile(later, FormId(0xFF00_0999)), PileLink::Wait);
    assert_eq!(guest.ash_pile_source(later), None);
}

#[test]
fn a_reset_does_not_remove_a_guest_pile_through_a_placed_actor() {
    let f = fixture();
    let mut guest = game(&f);
    let own = FormId(0xFF80_0000);
    guest.world.place_as(own, FormId(GOO), Some(FormId(CELL)), [0.0; 3], [0.0; 3]).unwrap();
    guest.extra.entry(own).or_default().ash_pile_source = Some(RAIDER_REF);
    guest.extra.entry(RAIDER_REF).or_default().ash_pile = Some(own);
    assert!(guest.follow_critical_stage(RAIDER_REF, 4));
    assert_eq!(guest.put_back_critical_marks(own), [RAIDER_REF]);
    assert!(!guest.culled(RAIDER_REF));
    assert!(!guest.world.peek(own).unwrap().deleted());
    assert_eq!(guest.ash_pile_source(own), Some(RAIDER_REF));
    assert_eq!(guest.extra[&RAIDER_REF].ash_pile, Some(own));
}

/// The host loaded a save from before the kill: its stream starts again and says nothing of
/// the stage or the pile, so the guest puts both back first. When the host still has them
/// (a lost link), they come again and hold as before.
#[test]
fn a_stream_started_again_puts_the_hosts_stages_and_piles_back() {
    use fnv_game::ash_piles::PileLink;
    const OWN: FormId = FormId(0xFF80_0000);
    let (pile, bare_pile, own_pile) = (FormId(0xFF00_0040), FormId(0xFF00_0041), FormId(0xFF80_0001));
    let f = fixture();
    let mut guest = game(&f);
    for (id, base) in [(pile, ASH), (bare_pile, GOO), (own_pile, ASH)] {
        guest.world.place_as(id, FormId(base), Some(FormId(CELL)), [0.0; 3], [0.0; 3]).unwrap();
    }
    assert!(guest.follow_critical_stage(RAIDER_REF, 4));
    assert_eq!(guest.follow_ash_pile(pile, RAIDER_REF), PileLink::Linked(true));
    // A pile of an actor in no stage, and one of this game's own.
    guest.extra.entry(bare_pile).or_default().ash_pile_source = Some(P);
    guest.extra.entry(P).or_default().ash_pile = Some(bare_pile);
    guest.extra.entry(own_pile).or_default().ash_pile_source = Some(FormId(0x999));
    assert!(guest.script_looks.play(RAIDER_REF, FormId(0x850), None, |_| None));

    let changed = guest.put_back_critical_marks(OWN);
    assert_eq!(changed, vec![RAIDER_REF, pile, bare_pile]);
    assert!(!guest.culled(RAIDER_REF), "the living enemy is seen again");
    assert!(guest.script_looks.shaders.is_empty());
    for gone in [pile, bare_pile] {
        assert!(guest.world.peek(gone).unwrap().deleted());
        assert_eq!(guest.ash_pile_source(gone), None);
    }
    assert_eq!((guest.extra[&RAIDER_REF].ash_pile, guest.extra[&P].ash_pile), (None, None));
    assert!(!guest.world.peek(own_pile).unwrap().deleted() && guest.ash_pile_source(own_pile).is_some());
    assert!(guest.put_back_critical_marks(OWN).is_empty(), "once");

    // The host still has both: the link can come before the word that the pile is there.
    assert!(guest.follow_critical_stage(RAIDER_REF, 4));
    assert_eq!(guest.follow_ash_pile(pile, RAIDER_REF), PileLink::Wait);
    guest.world.set_deleted(pile, false).unwrap();
    assert_eq!(guest.follow_ash_pile(pile, RAIDER_REF), PileLink::Linked(true));
    assert!(guest.culled(RAIDER_REF));
    assert_eq!(guest.ash_pile_source(pile), Some(RAIDER_REF));
}

/// A shader heard for an actor whose stage was over before it got here stops all the same.
#[test]
fn a_stage_that_is_over_stops_its_shaders_though_it_never_got_here() {
    let f = fixture();
    let mut guest = game(&f);
    assert!(guest.script_looks.play(RAIDER_REF, FormId(0x850), None, |_| None));
    assert!(!guest.follow_critical_stage(RAIDER_REF, 0));
    assert!(guest.script_looks.shaders.is_empty());
}

#[test]
fn a_guest_can_search_a_goo_pile_when_the_dynamic_body_arrives_last() {
    use fnv_game::ash_piles::PileLink;
    let f = fixture();
    let mut guest = game(&f);
    let (pile, body) = (FormId(0xFF00_0040), FormId(0xFF00_0001));
    guest.world.place_as(pile, FormId(GOO), Some(FormId(CELL)), [0.0; 3], [0.0; 3]).unwrap();
    assert_eq!(guest.follow_ash_pile(pile, body), PileLink::Wait);
    guest.world.place_as(body, FormId(RAIDER), Some(FormId(CELL)), [0.0; 3], [0.0; 3]).unwrap();
    assert!(guest.follow_critical_stage(body, 1));
    assert!(!guest.culled(body));
    assert!(guest.follow_critical_stage(body, 2));
    assert!(guest.culled(body));
    assert_eq!(guest.follow_ash_pile(pile, body), PileLink::Linked(true));
    let done = guest.default_activation_by_hand(pile).unwrap().unwrap();
    assert_eq!(done.activation.outcome, Outcome::OpenedContainer { container: body });
}

/// The host gave a pile's number to another reference: the pile goes with its link from
/// both ends, and the body it was of can have a new pile. Another pile keeps its link.
#[test]
fn a_piles_number_given_to_another_reference_takes_its_link_away() {
    use fnv_game::ash_piles::PileLink;
    let f = fixture();
    let mut guest = game(&f);
    let (pile, other) = (FormId(0xFF00_0001), FormId(0xFF00_0002));
    for (id, base) in [(pile, ASH), (other, GOO)] {
        guest.world.place_as(id, FormId(base), Some(FormId(CELL)), [0.0; 3], [0.0; 3]).unwrap();
    }
    assert_eq!(guest.follow_ash_pile(pile, RAIDER_REF), PileLink::Linked(true));
    guest.extra.entry(other).or_default().ash_pile_source = Some(P);
    guest.extra.entry(P).or_default().ash_pile = Some(other);
    assert!(guest.free_created_number(pile));
    assert!(guest.world.peek(pile).is_none());
    assert_eq!((guest.ash_pile_source(pile), guest.extra[&RAIDER_REF].ash_pile), (None, None));
    assert_eq!((guest.ash_pile_source(other), guest.extra[&P].ash_pile), (Some(P), Some(other)));
    assert!(!guest.free_created_number(pile), "once");
    assert!(!guest.free_created_number(RAIDER_REF), "a placed reference keeps its number");
}

const PLAY_MAGIC_SHADER_VISUALS: u16 = 0x1123;
const STOP_MAGIC_SHADER_VISUALS: u16 = 0x1125;

fn form(id: u32) -> ArgValue {
    ArgValue::Value(Value::Ref(id))
}

/// Co-op: the disintegration shaders a host's script plays on an actor in a critical stage
/// go to the guests (play with its time, and stop); a shader on an actor in no stage does
/// not (it is the host's own, as before).
#[test]
fn shaders_on_an_actor_in_a_critical_stage_go_to_the_guests() {
    use fnv_game::sound::CoopEffect;
    const SHADER: u32 = 0x000B_DA31;
    let f = fixture();
    let mut g = game(&f);
    g.coop_effects = Some(Vec::new());
    call(&mut g, RAIDER_REF, PLAY_MAGIC_SHADER_VISUALS, &[form(SHADER)]);
    assert!(g.coop_effects.as_ref().unwrap().is_empty(), "no stage, nothing sent");
    assert!(g.kill(RAIDER_REF, Some(P)));
    call(&mut g, RAIDER_REF, SET_CRITICAL_STAGE, &[num(3.0)]);
    call(&mut g, RAIDER_REF, PLAY_MAGIC_SHADER_VISUALS, &[form(SHADER), num(1.8)]);
    call(&mut g, RAIDER_REF, PLAY_MAGIC_SHADER_VISUALS, &[form(SHADER)]);
    call(&mut g, RAIDER_REF, STOP_MAGIC_SHADER_VISUALS, &[form(SHADER)]);
    assert_eq!(
        g.coop_effects.take().unwrap(),
        vec![
            CoopEffect::Shader { on: RAIDER_REF, shader: FormId(SHADER), millis: 1800 },
            CoopEffect::Shader { on: RAIDER_REF, shader: FormId(SHADER), millis: 0 },
            CoopEffect::ShaderStop { on: RAIDER_REF, shader: FormId(SHADER) },
        ]
    );
}
