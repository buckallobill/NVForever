//! Targeting, activation and visual sync in a small Bevy app over a hand-built
//! simulation (forms and references in memory) and physics world (no game data).

mod itr_pre_pickup;

use super::*;
use super::test_support::*;
pub(crate) use super::test_support::{base, item, placed, scene};
use bevy::camera::primitives::Aabb;
use bevy::ecs::message::Messages;
use fnv_collide::{CollisionObject, Shape};
use fnv_phys::RefPose;
use fnv_sim::forms::ItemKind;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use fnv_world::{Cell, WorldIndex};

mod codemod_companion_tests;
mod creature_onactivate_tests;
mod crosshair_bars_tests;
mod crosshair_barricade_tests;
mod crosshair_bed_item_tests;
mod crosshair_hologram_tests;
mod crosshair_prompt_tests;
mod crosshair_sleeper_tests;
mod crosshair_static_name_tests;
mod crosshair_water_tests;
mod handler_activation_tests;
mod nothing_happens_tests;
mod open_water_tests;
mod perk_choice_tests;
mod recipe_activation_tests;
mod reticle_limb_tests;
mod sip_pace_tests;

/// A render entity of `form_id`: a box of half size 2 centred at game point `at`.
fn visual(app: &mut App, form_id: u32, at: [f32; 3]) -> Entity {
    let aabb = Aabb { center: Vec3::ZERO.into(), half_extents: Vec3::splat(2.0).into() };
    let gt = GlobalTransform::from_translation(space::to_bevy(at));
    app.world_mut().spawn((RefVisual(form_id), aabb, gt, InheritedVisibility::VISIBLE, Visibility::Inherited)).id()
}

fn press_e(app: &mut App) {
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
    app.update();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release(KeyCode::KeyE);
    keys.clear();
}

fn target(app: &App) -> Option<(u32, Source)> {
    app.world().resource::<Target>().0.as_ref().map(|t| (t.form_id, t.source))
}

fn drain<M: Message>(app: &mut App) -> Vec<M> {
    app.world_mut().resource_mut::<Messages<M>>().drain().collect()
}

#[test]
fn a_restored_change_still_reaches_the_drawn_world() {
    let mut app = scene(&[]);
    let stim = visual(&mut app, STIM_REF, [60.0, 0.0, 100.0]);
    app.update();
    assert_eq!(app.world().get::<Visibility>(stim), Some(&Visibility::Inherited));
    app.world_mut().resource_mut::<SimState>().world.activate(FormId::PLAYER_REF, FormId(STIM_REF)).unwrap();
    app.world_mut().resource_mut::<Messages<RefChanged>>().write(RefChanged::restored(STIM_REF));
    app.update();
    assert_eq!(app.world().get::<Visibility>(stim), Some(&Visibility::Hidden));
}

#[test]
fn describe_by_type_lock_and_destination() {
    let sim = sim();
    let ix = index();
    assert_eq!(describe(&sim, ix, STIM_REF), Some(("Stimlet".into(), Action::Take { count: 3 })));
    assert_eq!(describe(&sim, ix, CHEST_REF), Some(("Chest".into(), Action::Open)));
    assert_eq!(describe(&sim, ix, SAFE_REF), Some(("Chest".into(), Action::Locked { level: 50 })));
    assert_eq!(describe(&sim, ix, DOOR_REF), Some(("Door".into(), Action::Travel { to: Some("Ned Merrill's House".into()) })));
    assert_eq!(describe(&sim, ix, TRIGGER_REF), None, "unnamed activators are not offered");
    // With an Activation Prompt it is offered, by the prompt alone (#2160).
    assert_eq!(describe(&sim, ix, 0x777C), Some((String::new(), Action::Activate)));
    let t = Targeted { form_id: 0x777C, name: String::new(), action: Action::Activate, distance: 50.0, source: pick::Source::Bounds, crime: false, empty: false, through: None };
    let p = crate::reticle::Prompt::of(&t, &sim);
    assert_eq!((p.action.as_str(), p.name.as_str()), ("Activate", ""));
    assert_eq!(describe(&sim, ix, 0x7779), None, "nor an unnamed door leading nowhere (#1598)");
    assert!(
        matches!(describe(&sim, ix, 0x777A), Some((_, Action::Travel { .. }))),
        "an unnamed teleport door is still offered: a quest may send the player through it"
    );
    assert_eq!(describe(&sim, ix, 0x777B).map(|(_, a)| a), Some(Action::Open), "an unnamed door with a prompt is still offered");
    // A primitive is a trigger volume even when its activator has a name (level-design.md
    // §4.1): the same activator placed as an object is offered.
    assert_eq!(describe(&sim, ix, LEVER_REF), Some(("Lever".into(), Action::Activate)));
    assert_eq!(describe(&sim, ix, LEVER_TRIGGER_REF), None, "primitives are not offered");
    assert_eq!(describe(&sim, ix, 0x999), None);
}

#[test]
fn inaccessible_doors_and_activation_prompts() {
    // docs/spec-notes/cells-refs.md §2, §3.
    let sim = sim();
    let ix = index();
    assert_eq!(describe(&sim, ix, 0x7777), Some(("Door".into(), Action::Inaccessible)));
    assert_eq!(Action::Inaccessible.label(), "Inaccessible");
    assert_eq!(crate::reticle::activation_prompt(&sim, 0x7778).as_deref(), Some("Search Footlocker"));
    assert_eq!(crate::reticle::activation_prompt(&sim, CHEST_REF), None);
}

#[test]
fn the_key_unlocks() {
    let mut sim = sim();
    sim.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    assert_eq!(describe(&sim, index(), SAFE_REF).unwrap().1, Action::Unlock);
}

#[test]
fn an_empty_chest_is_marked_empty_until_it_holds_something() {
    let mut app = scene(&[(CHEST_REF, 100.0)]);
    app.update();
    let empty = |app: &App| app.world().resource::<Target>().0.as_ref().map(|t| t.empty);
    assert_eq!(empty(&app), Some(true));
    app.world_mut().resource_mut::<SimState>().world.add_item(FormId(CHEST_REF), FormId(STIMPAK), 1).unwrap();
    app.update();
    assert_eq!(empty(&app), Some(false));
    // A locked chest is not looked into.
    let mut sim = sim();
    assert!(!holds_nothing(None, &mut sim, SAFE_REF, &Action::Locked { level: 50 }));
    assert!(sim.world.peek(FormId(SAFE_REF)).is_none(), "not materialised");
}

#[test]
fn a_light_that_cannot_be_carried_leaves_its_holder_empty() {
    // #9520: the store keeps such a LIGH's signature alone.
    const LAMP: u32 = 0x1A0;
    let from = sim();
    let mut forms = FormStore::default();
    forms.bases = from.forms.bases.clone();
    forms.sigs = from.forms.sigs.clone();
    forms.sigs.insert(FormId(LAMP), *b"LIGH");
    let forms: &'static FormStore = Box::leak(Box::new(forms));
    let mut sim = SimState { forms, refs: from.refs, world: World::new(forms, from.refs, SimConfig::default()) };
    sim.world.inventory_mut(FormId(CHEST_REF)).unwrap().add(FormId(LAMP), 1);
    assert!(holds_nothing(None, &mut sim, CHEST_REF, &Action::Open));
    // A form with no record is listed by its FormID, so it counts.
    sim.world.inventory_mut(FormId(CHEST_REF)).unwrap().add(FormId(0xABC), 1);
    assert!(!holds_nothing(None, &mut sim, CHEST_REF, &Action::Open));
}

#[test]
fn a_body_whose_weapon_lies_beside_it_is_not_empty() {
    // The chest stands in for a body that dropped its only item as it died (#1032): its
    // loot menu lists the dropped reference, so the prompt is not "[Empty]".
    let mut sim = sim();
    sim.world.add_item(FormId(CHEST_REF), FormId(STIMPAK), 1).unwrap();
    let r = sim.world.drop_item(FormId(CHEST_REF), FormId(STIMPAK), 1).unwrap()[0];
    assert!(holds_nothing(None, &mut sim, CHEST_REF, &Action::Open), "nothing linked yet");
    sim.world.get(r).unwrap().dropped_by = Some(FormId(CHEST_REF));
    assert!(!holds_nothing(None, &mut sim, CHEST_REF, &Action::Open));
    // Picked up from the ground: empty again.
    sim.world.activate(FormId::PLAYER_REF, r).unwrap();
    assert!(holds_nothing(None, &mut sim, CHEST_REF, &Action::Open));
}

#[test]
fn the_key_plays_the_unlock_sound() {
    let mut app = scene(&[(SAFE_REF, 50.0)]);
    app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    app.update();
    press_e(&mut app);
    let sounds = drain::<crate::ui_sounds::UiSound>(&mut app);
    assert_eq!(sounds.iter().map(|s| (s.menu, s.event)).collect::<Vec<_>>(), vec![(crate::ui_sounds::UiMenu::Lockpick, crate::ui_sounds::UiEvent::Unlocked)]);
    assert_eq!(drain::<OpenContainer>(&mut app).iter().map(|m| m.container).collect::<Vec<_>>(), vec![SAFE_REF]);
    // Opened again, it is no longer locked: no sound.
    press_e(&mut app);
    assert!(drain::<crate::ui_sounds::UiSound>(&mut app).is_empty());
}

/// Co-op hears of a lock its key opened, with the key (#10433), and only then: not of one
/// that is open already, nor of one that stays locked.
#[test]
fn co_op_hears_which_key_opened_a_lock() {
    use crate::lockpick::KeyUsed;
    let mut app = scene(&[(SAFE_REF, 50.0)]);
    app.update();
    press_e(&mut app);
    assert!(drain::<KeyUsed>(&mut app).is_empty(), "no key carried: still locked");
    drain::<crate::lockpick::OpenLockpick>(&mut app);
    app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    press_e(&mut app);
    assert_eq!(drain::<KeyUsed>(&mut app), vec![KeyUsed { reference: SAFE_REF, key: KEY }]);
    press_e(&mut app);
    assert!(drain::<KeyUsed>(&mut app).is_empty(), "open already");
}

#[test]
fn take_an_item_by_its_bounds_then_open_the_chest_behind_it() {
    let mut app = scene(&[(CHEST_REF, 100.0)]);
    let stim = visual(&mut app, STIM_REF, [60.0, 0.0, 100.0]);
    app.update();
    // The stimpak has no collision; its render box is nearer than the chest's collision.
    assert_eq!(target(&app), Some((STIM_REF, Source::Bounds)));
    let d = app.world().resource::<Target>().0.as_ref().unwrap().distance;
    assert!((d - 58.0).abs() < 1e-3, "{d}");
    press_e(&mut app);
    assert_eq!(drain::<RefChanged>(&mut app).iter().map(|m| m.form_id).collect::<Vec<_>>(), vec![STIM_REF]);
    assert_eq!(app.world().get::<Visibility>(stim), Some(&Visibility::Hidden));
    let sim = app.world().resource::<SimState>();
    assert!(!sim.present(STIM_REF));
    assert_eq!(sim.world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap().count(FormId(STIMPAK)), 3);
    // Taken: the chest (by its collision, the player's capsule ignored) is next.
    app.update();
    assert_eq!(target(&app), Some((CHEST_REF, Source::Collision)));
    press_e(&mut app);
    assert_eq!(drain::<OpenContainer>(&mut app).iter().map(|m| m.container).collect::<Vec<_>>(), vec![CHEST_REF]);
    // The stimpak's cell streams in again: its new render entity starts hidden.
    let again = visual(&mut app, STIM_REF, [60.0, 0.0, 100.0]);
    let chest = visual(&mut app, CHEST_REF, [100.0, 0.0, 100.0]);
    app.update();
    assert_eq!(app.world().get::<Visibility>(again), Some(&Visibility::Hidden));
    assert_eq!(app.world().get::<Visibility>(chest), Some(&Visibility::Inherited));
}

#[test]
fn walls_and_reach_limit_the_bounds() {
    // A wall (a non-activatable reference) in front of the item hides it.
    let mut app = scene(&[(0x999, 40.0)]);
    visual(&mut app, STIM_REF, [60.0, 0.0, 100.0]);
    app.update();
    assert_eq!(target(&app), None);
    // Out of reach.
    let mut app = scene(&[]);
    visual(&mut app, STIM_REF, [pick::REACH + 10.0, 0.0, 100.0]);
    app.update();
    assert_eq!(target(&app), None);
}

#[test]
fn a_door_sends_travel_and_a_locked_chest_to_the_lockpicking_menu() {
    let mut app = scene(&[(DOOR_REF, 50.0)]);
    app.update();
    assert_eq!(target(&app), Some((DOOR_REF, Source::Collision)));
    press_e(&mut app);
    let t: Vec<Travel> = drain::<TravelRequest>(&mut app).into_iter().map(|r| r.0).collect();
    assert_eq!(t.len(), 1);
    assert_eq!((t[0].interior, t[0].feet, t[0].heading_deg), (Some(CELL_INT), [10.0, 20.0, 30.0], 90.0));
    let p = app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).unwrap().clone();
    assert_eq!((p.cell, p.pos), (Some(FormId(CELL_INT)), [10.0, 20.0, 30.0]));

    let mut app = scene(&[(SAFE_REF, 50.0)]);
    press_e(&mut app);
    assert!(drain::<OpenContainer>(&mut app).is_empty());
    // Without its key: the lockpicking menu is asked for (it opens or says why not).
    let asked: Vec<u32> = drain::<crate::lockpick::OpenLockpick>(&mut app).into_iter().map(|o| o.reference).collect();
    assert_eq!(asked, vec![SAFE_REF]);
}

#[test]
fn a_key_locked_load_door_sends_no_open_sound() {
    // A load door locked to need a key, tried without it: the lockpicking menu is asked
    // for (it says the lock needs a key) and the door's open sound is not (#6980).
    let mut app = scene(&[(DOOR_REF, 50.0)]);
    app.world_mut().resource_mut::<SimState>().world.lock(FormId(DOOR_REF), Some(255)).unwrap();
    app.update();
    press_e(&mut app);
    assert!(drain::<TravelRequest>(&mut app).is_empty());
    assert_eq!(drain::<crate::lockpick::OpenLockpick>(&mut app).into_iter().map(|o| o.reference).collect::<Vec<_>>(), vec![DOOR_REF]);
    assert!(drain::<crate::world_sounds::Activated>(&mut app).is_empty());
    // Unlocked, it takes the player through with its open sound.
    app.world_mut().resource_mut::<SimState>().world.unlock(FormId(DOOR_REF)).unwrap();
    press_e(&mut app);
    assert_eq!(drain::<TravelRequest>(&mut app).len(), 1);
    assert_eq!(drain::<crate::world_sounds::Activated>(&mut app).into_iter().map(|a| a.reference).collect::<Vec<_>>(), vec![DOOR_REF]);
}

#[test]
fn no_target_no_activation() {
    let mut app = scene(&[]);
    press_e(&mut app);
    assert_eq!(target(&app), None);
    assert!(drain::<RefChanged>(&mut app).is_empty());
    assert!(app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).is_none(), "nothing materialised");
}

#[test]
fn a_dropped_item_is_targeted_by_its_collision_and_taken_back() {
    let mut app = scene(&[]);
    // The player (facing east) carries 3 stimpaks and drops 2: one created reference.
    let dropped = {
        let mut sim = app.world_mut().resource_mut::<SimState>();
        let p = FormId::PLAYER_REF;
        sim.world.add_item(p, FormId(STIMPAK), 3).unwrap();
        sim.world.get(p).unwrap().rot[2] = std::f32::consts::FRAC_PI_2;
        let refs = sim.world.drop_item(p, FormId(STIMPAK), 2).unwrap();
        assert_eq!(refs.len(), 1);
        // Where it came to rest: in front of the eye.
        sim.world.get(refs[0]).unwrap().pos = [60.0, 0.0, 100.0];
        refs[0].0
    };
    {
        let mut phys = app.world_mut().resource_mut::<PhysState>();
        let pose = RefPose { form_id: dropped, position: [60.0, 0.0, 100.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 };
        phys.world.add_ref(&pose, &[boxed(5.0)]);
    }
    app.update();
    assert_eq!(target(&app), Some((dropped, Source::Collision)));
    assert_eq!(app.world().resource::<Target>().0.as_ref().unwrap().action, Action::Take { count: 2 });
    press_e(&mut app);
    assert_eq!(drain::<RefChanged>(&mut app).iter().map(|m| m.form_id).collect::<Vec<_>>(), vec![dropped]);
    let d = play_data(index());
    let mut phys = app.world_mut().remove_resource::<PhysState>().unwrap();
    let sim = app.world().resource::<SimState>();
    // The player's own activation takes the whole stack back [hypothesis, World::activate].
    assert_eq!(sim.world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap().count(FormId(STIMPAK)), 3);
    assert!(!sim.present(dropped));
    // RefChanged removes its collision (Part P's handler).
    phys.sync_ref(&crate::phys::LoadCtx { d: &d, sim, data: None }, dropped);
    assert!(!phys.has_collision(dropped));
}

#[test]
fn activating_furniture_asks_to_use_it_and_says_nothing() {
    let mut app = scene(&[(CHAIR_REF, 80.0), (CHEST_REF, 150.0)]);
    app.update();
    assert_eq!(target(&app), Some((CHAIR_REF, Source::Collision)));
    assert_eq!(describe(app.world().resource::<SimState>(), index(), CHAIR_REF), Some(("Chair".into(), Action::Activate)));
    press_e(&mut app);
    let asked = drain::<crate::furniture::UseFurniture>(&mut app);
    assert_eq!(asked.iter().map(|m| m.reference).collect::<Vec<_>>(), vec![CHAIR_REF]);
    // No "nothing happens" line, and nothing else was activated.
    assert_eq!(app.world().resource::<HudMessage>().text, "");
    assert!(drain::<OpenContainer>(&mut app).is_empty());
}

/// The playtest's "cannot open containers" (2026-10-11): E opens a container, and E also
/// closes the container menu; the press that opens it must not close it in the same frame.
#[test]
fn e_on_a_chest_opens_the_container_menu_and_it_stays_open() {
    let mut app = scene(&[(CHEST_REF, 100.0)]);
    // `scene` runs targeting and activation; here the menus follow them, as in play.
    app.world_mut().resource_mut::<Schedules>().remove(Update);
    app.add_plugins(bevy::state::app::StatesPlugin).init_state::<PlayState>();
    crate::menu::add_open_and_keys(&mut app, (find_target, activate).chain());
    app.update();
    assert_eq!(target(&app), Some((CHEST_REF, Source::Collision)));
    press_e(&mut app);
    let open = |app: &App| app.world().resource::<crate::menu::ActiveMenu>().0.as_ref().map(|m| m.mode);
    assert_eq!(open(&app), Some(crate::menu::model::Mode::Container(FormId(CHEST_REF))));
    app.update();
    assert_eq!(*app.world().resource::<State<PlayState>>().get(), PlayState::Menu);
    assert!(open(&app).is_some(), "the menu stays open after the press that opened it");
    // The next press of E closes it.
    press_e(&mut app);
    app.update();
    assert_eq!(*app.world().resource::<State<PlayState>>().get(), PlayState::Playing);
}

#[test]
fn a_water_prompt_carries_its_h2o() {
    assert_eq!(water_label("Faucet", Some(-15.0)), "Faucet (H2O -15)");
    assert_eq!(water_label("Faucet", Some(0.2)), "Faucet");
    assert_eq!(water_label("Faucet", None), "Faucet");
}


#[test]
fn switching_cancels_a_holdable_activate_tap_before_it_can_take_the_item() {
    use crate::{bindings::{Bindings, InputDevice}, grab::{Candidate, GrabState}};
    use bevy::input::{gamepad::{RawGamepadButtonChangedEvent, RawGamepadEvent}, keyboard::{Key, KeyboardInput}, ButtonState};
    let mut app = scene(&[]);
    app.add_plugins((MinimalPlugins, bevy::input::InputPlugin, crate::pad::InputSwitchPlugin));
    app.init_resource::<GrabState>();
    visual(&mut app, STIM_REF, [60.0, 0.0, 100.0]);
    app.world_mut().resource_mut::<GrabState>().candidate = Some(Candidate {
        on: fnv_phys::GripOn::Ref(STIM_REF), at: [60.0, 0.0, 100.0], distance: 60.0,
    });
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    let e = KeyboardInput { key_code: KeyCode::KeyE, logical_key: Key::Character("e".into()), state: ButtonState::Pressed, text: None, repeat: false, window: Entity::PLACEHOLDER };
    app.world_mut().write_message(e.clone());
    app.update();
    assert!(app.world().resource::<GrabState>().tap.is_some());
    app.world_mut().write_message(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(pad, GamepadButton::North, 1.0)));
    app.update();
    assert_eq!(app.world().resource::<Bindings>().device, InputDevice::KeyboardMouse);
    crate::bindings::set_device(app.world_mut(), InputDevice::Controller);
    assert_eq!(app.world().resource::<Bindings>().device, InputDevice::Controller);
    assert!(app.world().resource::<GrabState>().tap.is_none());
    assert!(drain::<RefChanged>(&mut app).is_empty());
    app.world_mut().write_message(KeyboardInput { state: ButtonState::Released, ..e });
    app.update();
    assert!(app.world().resource::<ButtonInput<KeyCode>>().just_released(KeyCode::KeyE));
    assert!(drain::<RefChanged>(&mut app).is_empty());
    assert_eq!(app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).and_then(|r| r.inventory.as_ref()).map_or(0, |i| i.count(FormId(STIMPAK))), 0);
}


/// A door standing open in its place with its lock on (an older save's, #11173) says Close,
/// as E does (`World::activate`); shut, it says Locked.
#[test]
fn a_door_standing_open_says_close_whatever_its_lock() {
    let mut sim = sim();
    let door = FormId(DOOR_DEST);
    sim.world.lock(door, Some(75)).unwrap();
    assert_eq!(describe(&sim, index(), DOOR_DEST).unwrap().1, Action::Locked { level: 75 });
    sim.world.get(door).unwrap().open = true;
    assert_eq!(describe(&sim, index(), DOOR_DEST).unwrap().1, Action::Close);
    sim.world.activate(FormId::PLAYER_REF, door).unwrap();
    assert_eq!(describe(&sim, index(), DOOR_DEST).unwrap().1, Action::Open);
}

/// [design, #2538] Both HUD states use the same partner lock as activation.
#[test]
fn load_door_lock_prompt_uses_partner_level_and_key() {
    let mut sim = sim();
    for id in [FormId(DOOR), FormId(HIDDEN_DOOR)] {
        assert_eq!(sim.forms.get(id).unwrap().sig, *b"DOOR");
        assert_eq!(sim.forms.sig(id), Some(*b"DOOR"));
    }
    sim.world.lock(FormId(DOOR_DEST), Some(255)).unwrap();
    assert_eq!(describe(&sim, index(), DOOR_REF).unwrap().1, Action::Locked { level: 255 });
    assert_eq!(describe(&sim, index(), DOOR_REF).unwrap().1.label(), "Locked (Requires Key)");
    sim.world.get(FormId(DOOR_DEST)).unwrap().lock.as_mut().unwrap().key = Some(FormId(KEY));
    sim.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    assert_eq!(describe(&sim, index(), DOOR_REF).unwrap().1, Action::Unlock);
    sim.world.unlock(FormId(DOOR_REF)).unwrap();
    assert!(matches!(describe(&sim, index(), DOOR_REF).unwrap().1, Action::Travel { .. }));
}

#[test]
fn restored_unloaded_changes_are_summarised_while_live_and_drawn_changes_log_individually() {
    assert!(!log_ref_change_individually(true, 0), "restored unloaded refs go to the single summary line");
    assert!(log_ref_change_individually(true, 1), "restored drawn refs keep per-ref info");
    assert!(log_ref_change_individually(false, 0), "live refs keep per-ref info even when 0 entities updated");
    assert!(log_ref_change_individually(false, 3), "live drawn refs keep per-ref info");

    // End-to-end: a batch mixing restored undrawn refs, restored drawn refs, and live
    // changes still updates every drawn entity cleanly.
    let mut app = scene(&[]);
    let stim = visual(&mut app, STIM_REF, [60.0, 0.0, 100.0]);
    app.update();
    assert_eq!(app.world().get::<Visibility>(stim), Some(&Visibility::Inherited));
    app.world_mut().resource_mut::<SimState>().world.activate(FormId::PLAYER_REF, FormId(STIM_REF)).unwrap();
    let mut msgs = app.world_mut().resource_mut::<Messages<RefChanged>>();
    msgs.write(RefChanged::restored(STIM_REF));
    msgs.write(RefChanged::restored(0x0099_0001));
    msgs.write(RefChanged::restored(0x0099_0002));
    msgs.write(RefChanged::new(0x0099_0003));
    app.update();
    assert_eq!(app.world().get::<Visibility>(stim), Some(&Visibility::Hidden));
}

/// jojokengly's review of #8889: E on a code mod's own prompt (a mod vehicle's seat, no
/// reference behind it) activates nothing and shows no "reference not found" line.
#[test]
fn e_on_a_mods_own_prompt_activates_nothing() {
    let mut app = scene(&[]);
    app.insert_resource(crate::script::ScriptState::over_no_plugins());
    let mods_prompt = |mut target: ResMut<Target>| {
        target.0 = Some(Targeted {
            form_id: 0,
            name: "Test Car".into(),
            action: Action::Custom("Drive".into()),
            distance: 40.0,
            source: Source::Mod,
            crime: false,
            empty: false,
            through: None,
        });
    };
    app.add_systems(Update, mods_prompt.after(find_target).before(activate));
    press_e(&mut app);
    let script = app.world().resource::<crate::script::ScriptState>();
    let senses = &script.rt.as_ref().unwrap().game.senses;
    assert_eq!(senses.any_prompt_shown, Some(true));
    assert_eq!(senses.activation_prompt_shown, Some(false));
    assert_eq!(app.world().resource::<HudMessage>().text, "");
    assert!(drain::<RefChanged>(&mut app).is_empty());
    assert!(drain::<crate::world_sounds::Activated>(&mut app).is_empty());
}
