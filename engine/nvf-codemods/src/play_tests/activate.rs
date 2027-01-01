use crate::codemod_p3b::Phase3bBridge;
use crate::hooks_impl::world_hooks_from_p3b;
use bevy::prelude::*;
use fnv_script::vm::XVal;
use nvf_play::{
    activate::{
        test_support::{observe_pick, query, scene, set_ray_target, CHEST_REF},
        Target, Targeted,
    },
    player::Player,
    script::ScriptState,
    Location, PlayState,
};

#[test]
fn a_mod_sees_its_own_prompt_outside_menus_and_game_scripts_do_not() {
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::phase3b::{Interaction, Phase3bHost};

    let mut app = scene(&[]);
    app.insert_resource(ScriptState::over_no_plugins());
    app.insert_resource(State::new(PlayState::Playing));
    app.insert_resource(Location {
        world: 0,
        interior: None,
    });
    let bridge = Phase3bBridge::new();
    let owner = OwnerScope::new(
        SessionEpoch(1),
        "demo",
        InstanceGeneration(1),
        TierKind::Gameplay,
    );
    let id = bridge
        .register_interactable(
            &owner,
            Interaction {
                key: "switch".into(),
                label: "Switch".into(),
                action: "Press".into(),
                world: 0,
                interior: None,
                rig: None,
                position: [60.0, 0.0, 100.0],
                radius: 10.0,
            },
        )
        .unwrap();
    app.insert_resource(world_hooks_from_p3b(bridge));
    let ask = |app: &mut App, menu| {
        let ctx = fnv_game::functions::Ctx {
            unit: "mod".into(),
            opcode: 0,
            on: None,
            self_ref: None,
            action_ref: None,
            quest: None,
            inst: None,
            in_condition: false,
        };
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut script.rt.as_mut().unwrap().game;
        game.menu = menu;
        game.invoke_gameplay_extender("GetIsActivationPromptShown", &ctx, &[])
            .unwrap()
            .unwrap()
    };
    // Grab and release handlers can already run between picking and activation.
    observe_pick(&mut app, |script, target| {
        let senses = &script.rt.as_ref().unwrap().game.senses;
        assert_eq!(
            senses.any_prompt_shown,
            Some(target.0.as_ref().is_some_and(Targeted::prompted))
        );
    });
    app.update();
    let target = &app.world().resource::<Target>().0;
    assert_eq!(target.as_ref().map(|t| t.form_id), Some(id));
    assert_eq!(ask(&mut app, None), XVal::Num(1.0));
    let native = "SetFunctionValue (GetIsActivationPromptShown)";
    assert_eq!(query(&mut app, native), XVal::Num(0.0));
    let menu = Some(fnv_game::game::menus::INVENTORY);
    assert_eq!(ask(&mut app, menu), XVal::Num(0.0));
    assert_eq!(ask(&mut app, None), XVal::Num(1.0));
    set_ray_target(&mut app, None, Some(CHEST_REF));
    app.update();
    assert_eq!(ask(&mut app, None), XVal::Num(1.0));
    assert_eq!(query(&mut app, native), XVal::Num(1.0));
    set_ray_target(&mut app, Some(CHEST_REF), None);
    app.world_mut().resource_mut::<Player>().heading += std::f32::consts::PI;
    app.update();
    assert_eq!(ask(&mut app, None), XVal::Num(0.0));
}

#[test]
fn a_mod_crosshair_handler_reads_the_new_pick_before_activation() {
    use fnv_game::functions::{codemod::Runtime, Ctx};
    use std::sync::{Arc, Mutex};

    struct Probe(Mutex<Vec<XVal>>);
    impl Runtime for Probe {
        fn call(
            &self,
            game: &mut fnv_game::Game<'_>,
            _: &str,
            ctx: &Ctx,
            _: Vec<XVal>,
        ) -> Result<XVal, String> {
            // script.call with nil uses the local player even inside a reference event.
            let local = Ctx {
                on: None,
                self_ref: None,
                ..ctx.clone()
            };
            let shown = game
                .invoke_gameplay_extender("GetIsActivationPromptShown", &local, &[])
                .unwrap()?;
            self.0.lock().unwrap().push(shown);
            Ok(XVal::Num(0.0))
        }
    }

    let mut app = scene(&[]);
    let probe = Arc::new(Probe(Mutex::new(Vec::new())));
    let mut script = ScriptState::over_no_plugins();
    script.rt.as_mut().unwrap().game.set_code_mod_runtime(Some(probe.clone()));
    app.insert_resource(script);
    app.insert_resource(State::new(PlayState::Playing));
    app.insert_resource(world_hooks_from_p3b(Phase3bBridge::new()));
    query(&mut app, r#"SetEventHandler "OnCrosshairOn" "Demo_Prompt""#);
    query(&mut app, r#"SetEventHandler "OnCrosshairOff" "Demo_Prompt""#);
    app.update();
    set_ray_target(&mut app, None, Some(CHEST_REF));
    app.update();
    set_ray_target(&mut app, Some(CHEST_REF), None);
    app.update();
    assert_eq!(*probe.0.lock().unwrap(), [XVal::Num(1.0), XVal::Num(0.0)]);
}

#[test]
fn quest_hooks_alone_leave_the_native_pick_in_effect_until_activation() {
    let mut app = scene(&[(CHEST_REF, 60.0)]);
    let quests = crate::codemod_p2c1::Phase2c1Bridge::new();
    app.insert_resource(crate::hooks_impl::world_hooks_from_p2c1(quests))
        .insert_resource(ScriptState::over_no_plugins())
        .insert_resource(State::new(PlayState::Playing));
    observe_pick(&mut app, |script, _| {
        let senses = &script.rt.as_ref().unwrap().game.senses;
        assert_eq!(senses.activation_prompt_shown, Some(true));
        assert_eq!(senses.any_prompt_shown, None);
    });
    app.update();
}
