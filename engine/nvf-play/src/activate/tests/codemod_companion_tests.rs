//! #9728: a Code Mod companion keeps the regular companion wheel. E opens the wheel even
//! when a programmatic dialogue root is registered for the companion, and the wheel's Talk
//! opens that root instead of the authored GREETING topic. An ordinary NPC with a dialogue
//! root still opens it on E.
use super::*;
use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2c::{DialogueChoice, DialogueTarget, Phase2cAction, Phase2cCommand, Phase2cHost};
use fnv_phys::HitVolume;

const GREETING: &str = "Hello from the mod";

/// A living actor's hit capsule of `form_id` standing at `x` on the view line (front at
/// x - 20).
fn actor_at(app: &mut App, form_id: u32, x: f32) {
    let v = HitVolume { feet: [x, 0.0, 0.0], radius: 20.0, height: 130.0, dead: false };
    app.world_mut().resource_mut::<PhysState>().world.set_actor_volume(form_id, v);
}

/// The bridge with a Code Mods 0.2 programmatic dialogue root registered for `actor_ref`.
fn root_bridge(actor_ref: u32) -> crate::codemod_p2c::Phase2cBridge {
    let bridge = crate::codemod_p2c::Phase2cBridge::default();
    let owner = OwnerScope::new(SessionEpoch(1), "test-mod".to_owned(), InstanceGeneration(1), TierKind::Gameplay);
    bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::RegisterDialogueRoot {
        owner,
        token: HandleToken::new(1).unwrap(),
        target: DialogueTarget::ActorRef(actor_ref),
        node_id: "root".into(),
        greeting: GREETING.into(),
        choices: vec![DialogueChoice { id: "bye".into(), text: "Bye".into(), check: None, goodbye: true }],
    })]);
    bridge
}

/// The scripts running in `app`, with `NPC_REF` the player's teammate.
fn npc_ref_is_a_teammate(app: &mut App) {
    let mut script = crate::script::ScriptState::over_no_plugins();
    script.rt.as_mut().unwrap().game.extra.entry(FormId(NPC_REF)).or_default().teammate = true;
    app.insert_resource(script);
}

#[test]
fn e_on_a_code_mod_companion_opens_the_wheel_not_its_dialogue_root() {
    let mut app = scene(&[]);
    npc_ref_is_a_teammate(&mut app);
    app.insert_resource(root_bridge(NPC_REF));
    actor_at(&mut app, NPC_REF, 120.0);
    app.update();
    press_e(&mut app);
    let script = app.world().resource::<crate::script::ScriptState>();
    let game = &script.rt.as_ref().unwrap().game;
    assert_eq!(game.companions.wheel, Some(FormId(NPC_REF)), "E opens the companion wheel");
    assert!(game.dialogue.is_none(), "no authored conversation starts");
    assert!(
        app.world().resource::<crate::codemod_p2c::Phase2cBridge>().active_dialogue().is_none(),
        "the dialogue root waits for the wheel's Talk"
    );
}

#[test]
fn an_ordinary_npcs_dialogue_root_still_opens_on_e() {
    let mut app = scene(&[]);
    app.insert_resource(crate::script::ScriptState::over_no_plugins());
    app.insert_resource(root_bridge(NPC_REF));
    actor_at(&mut app, NPC_REF, 120.0);
    app.update();
    press_e(&mut app);
    let bridge = app.world().resource::<crate::codemod_p2c::Phase2cBridge>();
    let active = bridge.active_dialogue().expect("the Code Mod dialogue root opens");
    assert_eq!(active.node_id, "root");
    assert_eq!(active.line_text.as_deref(), Some(GREETING));
    assert_eq!(active.speaker_name, "Rick Lancer");
    let script = app.world().resource::<crate::script::ScriptState>();
    assert_eq!(script.rt.as_ref().unwrap().game.companions.wheel, None, "no companion wheel for an ordinary NPC");
}
