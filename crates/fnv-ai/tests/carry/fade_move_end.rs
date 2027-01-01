//! #11207: a package whose end script resets the AI and sends the actor off with a fade (the
//! Strip's casino-door walkers). Synthetic data: the runner runs to MarkA, and the end script
//! of its package moves it to MarkB, in the other cell, from where it runs back.

use super::*;
use fnv_game::data::Compiled;
use fnv_script::compile::{compile, env::LoadOrderIndex};
use fnv_script::unit::{Header, PackageEvent, ScriptKind, ScriptUnit, UnitOwner};

const RUNNER: FormId = FormId(R_RUN);

/// The fixture with `source` as the end script of the runner's package.
fn with_end_script(source: &str) -> Fixture {
    let mut f = fixture();
    let bytes = plugin_bytes();
    let plugins = vec![Plugin::parse(&bytes, "Carry.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let names = LoadOrderIndex::build(&lo, &[]);
    let c = compile(source, &f.data.table, &names.env(0), None);
    assert_eq!(c.errors().count(), 0, "{:?}", c.diags);
    let decoded = fnv_script::decode(&c.bytes, &f.data.table);
    assert_eq!(decoded.report.raw_total(), 0);
    let unit = ScriptUnit {
        plugin: "Carry.esm".into(), owner: UnitOwner::Package { form: P_RUN, event: PackageEvent::End }, kind: ScriptKind::Object,
        header: Header { ref_count: c.refs.len() as u32, compiled_size: c.bytes.len() as u32, variable_count: c.variables.len() as u32, flags: 0 },
        variables: c.variables, refs: c.refs, has_scda: true, bytes: c.bytes, source: Some(source.into()),
    };
    let index = f.data.units.len();
    let compiled = Compiled::new(unit, decoded.program, 0);
    f.data.unit_by_key.insert(compiled.key(), index);
    f.data.units.push(compiled);
    f.data.packages.insert(FormId(P_RUN), [None, Some(index), None]);
    f
}

fn ends(s: &Sim) -> f64 {
    f64::from(s.game.world.global(FormId(0x807)).unwrap())
}

fn begun(s: &Sim) -> usize {
    s.events(R_RUN).iter().filter(|e| matches!(e, AiEvent::Package { package: Some(p) } if p.0 == P_RUN)).count()
}

/// Half a second, the script moves taken in before the AI runs, as in the game.
fn frame(s: &mut Sim) {
    s.game.tick();
    s.ai.moved_by_scripts(&mut s.game);
    s.ai.update(&mut s.game, &s.nav, 0.5);
}

/// Steps to the frame the runner waits for its fade in.
fn to_the_fade(s: &mut Sim) {
    for _ in 0..60 {
        if s.game.script_looks.fade_moves.contains_key(&RUNNER) {
            return;
        }
        frame(s);
    }
    panic!("the end script asks for the move: {:?}", s.events(R_RUN));
}

#[test]
fn a_package_that_sends_its_actor_off_with_a_fade_ends_once_and_begins_again_after_the_move() {
    let f = with_end_script("set TestGlobal to TestGlobal + 1\nRunnerRef.ResetAI\nRunnerRef.MoveToMarkerWithFade MarkB");
    let mut s = sim(&f, &[R_RUN]);
    let before = ends(&s);
    to_the_fade(&mut s);
    assert_eq!((ends(&s) - before, begun(&s)), (1.0, 1));
    // It waits at the package's end.
    let mut frames = 0;
    while s.game.script_looks.fade_moves.contains_key(&RUNNER) {
        assert_eq!((ends(&s) - before, begun(&s)), (1.0, 1), "frame {frames} of the wait");
        assert_eq!(s.game.cell_of(RUNNER), Some(FormId(CELL_A)));
        frame(&mut s);
        frames += 1;
    }
    assert!(frames >= 3, "{frames}");
    // Moved: the package begins again from there, and ends again once it is back at MarkA.
    assert_eq!(s.game.cell_of(RUNNER), Some(FormId(CELL_B)));
    (0..2).for_each(|_| frame(&mut s));
    assert_eq!((ends(&s) - before, begun(&s)), (1.0, 2), "{:?}", s.events(R_RUN));
    assert_eq!(s.ai.agents[&RUNNER].activity, Activity::Travelling);
    to_the_fade(&mut s);
    assert_eq!((ends(&s) - before, begun(&s)), (2.0, 2));
}
