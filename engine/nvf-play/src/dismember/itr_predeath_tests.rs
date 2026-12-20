use super::*;
use crate::hitvol::PosedParts;
use crate::sim::test_world::{placed, sim};
use crate::PlaySet;
use fnv_combat::data::BodyPart;
use fnv_game::game::RunCtx;

const TARGET: FormId = FormId(0x801);

fn request_limb_kill(
    mut script: ResMut<ScriptState>,
    mut sim: ResMut<SimState>,
    mut issued: Local<bool>,
) {
    if std::mem::replace(&mut *issued, true) {
        return;
    }
    with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
        rt.game.run_source("KillActor Player 1", RunCtx { self_ref: Some(TARGET), ..RunCtx::default() }).unwrap();
    });
}

fn unpublish_actor(mut parts: ResMut<ActorParts>) {
    parts.by_ref.remove(&TARGET.0);
}

#[test]
fn itr_predeath_rechecks_the_part_at_consumption_before_overriding_a_veto() {
    for (flags, leaves_view, gone) in [
        (&[][..], false, None),
        (&["Severable"][..], false, Some(false)),
        (&["Explodable"][..], false, Some(true)),
        (&["Severable"][..], true, None),
    ] {
        let mut script = ScriptState::over_no_plugins();
        let rt = script.rt.as_mut().unwrap();
        rt.game.cfg.resolve_scripted_dismemberment = true;
        rt.game.run_source(r#"SetEventHandler "ITR:OnPreDeath" (Begin Function {ref target, ref killer}
PrintC "%i" target
SetFunctionValue 0
End)"#, RunCtx::default()).unwrap();
        let mut actor = placed(TARGET.0, FormId::PLAYER_BASE.0);
        actor.sig = *b"ACHR";
        let bptd = FormId(0x900);
        let mut combat_forms = fnv_combat::CombatForms::default();
        combat_forms.body_parts.insert(bptd, BodyPartData {
            edid: None, model: None, ragdoll: None,
            parts: vec![BodyPart {
                part_type: Some("Head 1".into()),
                flags: flags.iter().map(|flag| (*flag).into()).collect(),
                ..BodyPart::default()
            }],
        });
        let mut parts = ActorParts::default();
        parts.by_ref.insert(TARGET.0, PosedParts { data: bptd, segments: Vec::new(), weapon: None });
        let mut app = App::new();
        // Combat resolves in Activation, scripts request the kill later in Update,
        // and the renderer republishes the visible set in PostUpdate.
        app.insert_resource(script)
            .insert_resource(sim(vec![], vec![actor]))
            .insert_resource(Combat::from_forms(combat_forms))
            .insert_resource(parts)
            .init_resource::<Dismemberment>()
            .add_message::<Dismembered>()
            .configure_sets(Update, (PlaySet::Activation, PlaySet::Scripts).chain())
            .add_systems(Update, (resolve.in_set(PlaySet::Activation), request_limb_kill.in_set(PlaySet::Scripts)));
        if leaves_view {
            app.add_systems(PostUpdate, unpublish_actor);
        }
        app.update();

        let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
        assert_eq!(game.console_out, ["00000801"]);
        assert!(!game.is_dead(TARGET));
        assert!(game.knockout(TARGET).is_none());
        assert_eq!(game.pending_scripted_kills.len(), 1);

        app.update();
        let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
        assert_eq!(game.console_out, ["00000801"]);
        assert!(game.pending_scripted_kills.is_empty());
        assert_eq!(game.is_dead(TARGET), gone.is_some(), "{flags:?}, leaves view: {leaves_view}");
        assert_eq!(game.knockout(TARGET).is_some(), gone.is_none());
        assert_eq!(game.limbs_gone(TARGET), gone.map(|exploded| (1, exploded)).as_slice());
    }
}
