//! Shared activation scene for engine and bridge tests.
use super::*;
use crate::phys::PhysState;
use crate::script::ScriptState;
use crate::PlayData;
use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_phys::{CharacterParams, PhysParams, PhysWorld, RefPose};
use fnv_script::vm::XVal;
use fnv_sim::forms::{ActorBase, BaseForm, Container, Door, Item, ItemKind};
use fnv_sim::refs::{Lock, PlacedRef, Teleport};
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use fnv_world::{Cell, WorldIndex};

pub(crate) const STIMPAK: u32 = 0x100;
pub(super) const KEY: u32 = 0x101;
pub(super) const MAGAZINE: u32 = 0x102;
const CHEST: u32 = 0x120;
pub(super) const DOOR: u32 = 0x130;
pub(super) const HIDDEN_DOOR: u32 = 0x131; // no FULL, as OffDoorHidden01 (#1598)
const TRIGGER: u32 = 0x140;
pub(super) const CHAIR: u32 = 0x150;
pub(super) const LEVER: u32 = 0x160; // a named activator with a model
pub(super) const BED: u32 = 0x152;
const SETTLER: u32 = 0x170; // an NPC
const NPC: u32 = 0x171; // a living NPC behind bars (#3233)
pub(super) const ROBOT: u32 = 0x172; // a creature with nothing to say (#3479)
const SKELETON: u32 = 0x180; // a named moveable static, as WWSkeletonOwen (#7011)
pub(super) const CELL_EXT: u32 = 0x200;
pub(super) const CELL_INT: u32 = 0x201;
pub(super) const WORLD: u32 = 0x3C;
pub(super) const STIM_REF: u32 = 0x301; // XCNT 3, no collision
pub const CHEST_REF: u32 = 0x302;
pub(super) const SAFE_REF: u32 = 0x303; // a chest locked at level 50 with KEY
pub(super) const DOOR_REF: u32 = 0x304; // -> DOOR_DEST in CELL_INT
pub(super) const DOOR_DEST: u32 = 0x305;
pub(super) const TRIGGER_REF: u32 = 0x306; // unnamed activator
pub(super) const CHAIR_REF: u32 = 0x307;
pub(super) const LEVER_REF: u32 = 0x308;
pub(super) const LEVER_TRIGGER_REF: u32 = 0x309; // LEVER placed as a box primitive (a trigger)
pub(super) const BED_REF: u32 = 0x30A;
const HOLOGRAM: u32 = 0x1F0; // a talking activator (TACT)
pub(super) const HOLOGRAM_REF: u32 = 0x3F0;
pub(super) const SETTLER_REF: u32 = 0x30B; // ACHR of SETTLER
pub(super) const NPC_REF: u32 = 0x30C; // a living NPC (ACHR of NPC)
pub(super) const ROBOT_REF: u32 = 0x30D; // ACRE of ROBOT
pub(super) const SKELETON_REF: u32 = 0x30E; // REFR of SKELETON

pub(crate) fn base(id: u32, name: Option<&str>, data: BaseData) -> BaseForm {
    BaseForm { id: FormId(id), sig: *b"MISC", edid: Some(format!("Edid{id:X}")), name: name.map(Into::into), script: None, prompt: None, voice_filter: false, data }
}

pub(crate) fn item(kind: ItemKind) -> BaseData {
    BaseData::Item(Item { kind, value: Some(1), money: None, auto_worth: None, weight: Some(0.5), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None })
}

pub(crate) fn placed(id: u32, base: u32, cell: u32) -> PlacedRef {
    PlacedRef {
        id: FormId(id),
        sig: *b"REFR",
        edid: None,
        base: FormId(base),
        cell: Some(FormId(cell)),
        stored_in: Some(FormId(cell)),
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
        activate_parents: Vec::new(),
        parent_activate_only: false, ignored_by_sandbox: false,
        prompt: None,
        radiation: None,
        radius: None,
        encounter_zone: None,
        level_modifier: None,
        map_marker: None,
        radio: None,
    }
}

pub(super) fn sim() -> SimState {
    let mut forms = FormStore::default();
    let magazine = base(MAGAZINE, Some("Magazine"), item(ItemKind::Misc));
    forms.sigs.insert(magazine.id, magazine.sig);
    forms.bases.insert(magazine.id, magazine);
    let chest = || BaseData::Container(Container { respawns: false, entries: Vec::new() });
    for mut b in [
        base(STIMPAK, Some("Stimlet"), item(ItemKind::Aid)),
        base(KEY, Some("Safe Key"), item(ItemKind::Key)),
        base(CHEST, Some("Chest"), chest()),
        base(DOOR, Some("Door"), BaseData::Door(Door { automatic: false, minimal_use: false })),
        base(HIDDEN_DOOR, None, BaseData::Door(Door { automatic: false, minimal_use: false })),
        base(TRIGGER, None, BaseData::Activator),
        base(CHAIR, Some("Chair"), BaseData::Furniture),
        base(LEVER, Some("Lever"), BaseData::Activator),
        base(BED, Some("Bed"), BaseData::Furniture),
        BaseForm { sig: *b"TACT", ..base(HOLOGRAM, Some("Hologram"), BaseData::Activator) },
        BaseForm { sig: *b"MSTT", ..base(SKELETON, Some("Test Bones"), BaseData::Static) },
        BaseForm { sig: *b"NPC_", ..base(SETTLER, Some("Settler"), BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })) },
        BaseForm { sig: *b"NPC_", ..base(NPC, Some("Rick Lancer"), BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })) },
        BaseForm { sig: *b"CREA", ..base(ROBOT, Some("Robot"), BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })) },
        base(FormId::PLAYER_BASE.0, Some("Courier"), BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
    ] {
        // [design, #2538] World::lock_source identifies doors through FormStore::sig.
        if matches!(b.data, BaseData::Door(_)) {
            b.sig = *b"DOOR";
            forms.sigs.insert(b.id, b.sig);
        }
        forms.bases.insert(b.id, b);
    }
    let mut refs = RefTable::default();
    let stim = PlacedRef { count: Some(3), ..placed(STIM_REF, STIMPAK, CELL_EXT) };
    let safe = PlacedRef { lock: Some(Lock { level: 50, key: Some(FormId(KEY)), leveled: false }), ..placed(SAFE_REF, CHEST, CELL_EXT) };
    let tp = Teleport { door: FormId(DOOR_DEST), pos: [10.0, 20.0, 30.0], rot: [0.0, 0.0, std::f32::consts::FRAC_PI_2], no_alarm: false };
    let door = PlacedRef { teleport: Some(tp), ..placed(DOOR_REF, DOOR, CELL_EXT) };
    // An inaccessible door (header bit 8) and a chest with an Activation Prompt (XATO).
    let sealed = PlacedRef { flags: fnv_sim::refs::INACCESSIBLE, ..placed(0x7777, DOOR, CELL_EXT) };
    let prompted = PlacedRef { prompt: Some("Search Footlocker".into()), ..placed(0x7778, CHEST, CELL_EXT) };
    // Nameless doors (#1598): one leading nowhere, one that teleports, one with a prompt.
    let hidden = placed(0x7779, HIDDEN_DOOR, CELL_EXT);
    let hidden_travel = PlacedRef { teleport: Some(tp), ..placed(0x777A, HIDDEN_DOOR, CELL_EXT) };
    let hidden_prompted = PlacedRef { prompt: Some("Enter Hatch".into()), ..placed(0x777B, HIDDEN_DOOR, CELL_EXT) };
    // A nameless activator with a prompt (#2160: Hoover Dam's control panel).
    let panel = PlacedRef { prompt: Some("Activate".into()), ..placed(0x777C, TRIGGER, CELL_EXT) };
    refs.refs.insert(panel.id, panel);
    let settler = PlacedRef { sig: *b"ACHR", ..placed(SETTLER_REF, SETTLER, CELL_EXT) };
    refs.refs.insert(settler.id, settler);
    let box_trigger = PlacedRef { primitive: Some(fnv_sim::refs::Primitive { sphere: false, bounds: [30.0, 25.0, 31.0] }), ..placed(LEVER_TRIGGER_REF, LEVER, CELL_EXT) };
    refs.refs.insert(FormId(ROBOT_REF), PlacedRef { sig: *b"ACRE", ..placed(ROBOT_REF, ROBOT, CELL_EXT) });
    refs.refs.insert(FormId(NPC_REF), PlacedRef { sig: *b"ACHR", ..placed(NPC_REF, NPC, CELL_EXT) });
    for r in [stim, safe, door, sealed, prompted, hidden, hidden_travel, hidden_prompted, box_trigger, placed(LEVER_REF, LEVER, CELL_EXT), placed(CHEST_REF, CHEST, CELL_EXT), placed(DOOR_DEST, DOOR, CELL_INT), placed(TRIGGER_REF, TRIGGER, CELL_EXT), placed(CHAIR_REF, CHAIR, CELL_EXT), placed(BED_REF, BED, CELL_EXT), placed(HOLOGRAM_REF, HOLOGRAM, CELL_EXT), placed(SKELETON_REF, SKELETON, CELL_EXT)] {
        refs.refs.insert(r.id, r);
    }
    let forms: &'static FormStore = Box::leak(Box::new(forms));
    let refs: &'static RefTable = Box::leak(Box::new(refs));
    SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) }
}

pub(super) fn index() -> &'static WorldIndex {
    let mut ix = WorldIndex::default();
    ix.cells.insert(CELL_EXT, Cell { form_id: CELL_EXT, world: Some(WORLD), grid: Some((0, 0)), ..Default::default() });
    let int = Cell { form_id: CELL_INT, name: Some("Ned Merrill's House".into()), ..Default::default() };
    ix.cells.insert(CELL_INT, int);
    Box::leak(Box::new(ix))
}

pub(super) fn play_data(index: &'static WorldIndex) -> PlayData {
    let lo: &'static fnv_esm::LoadOrder<'static> = Box::leak(Box::new(fnv_esm::LoadOrder::new(&[]).expect("empty load order")));
    let schema: &'static fnv_esm::Schema = Box::leak(Box::default());
    PlayData { lo, schema, index, world: WORLD, interior: None, eye: [0.0; 3], heading_deg: 0.0, pitch_deg: 0.0, auto_walk: 0.0, start_at_cell_spot: false, packages: false }
}

pub(super) fn boxed(half: f32) -> CollisionObject {
    CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Static,
        layer: layers::CLUTTER,
        mass: 10.0,
        friction: 0.5,
        restitution: 0.0,
        shape: Shape::Box { half_extents: [half; 3] }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    }
}

/// The player at the origin looking east (+x) at eye height 100; references with
/// collision boxes at the given x (half size 10, at eye height).
pub fn scene(colliding: &[(u32, f32)]) -> App {
    let mut world = PhysWorld::new(PhysParams::default());
    for &(id, x) in colliding {
        world.add_ref(&RefPose { form_id: id, position: [x, 0.0, 100.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, &[boxed(10.0)]);
    }
    let me = world.add_character(1, CharacterParams::default(), [0.0, 0.0, 0.0]);
    let mut phys = PhysState::default();
    (phys.world, phys.player) = (world.into(), Some(me));
    let mut app = App::new();
    app.insert_resource(sim())
        .insert_resource(PlayWorld(play_data(index())))
        .insert_resource(phys)
        .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 100.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<crate::bindings::Bindings>()
        .init_resource::<Target>()
        .init_resource::<HudMessage>()
        .init_resource::<crate::furniture::PlayerSeat>()
        .add_message::<TravelRequest>()
        .add_message::<OpenContainer>()
        .add_message::<RefChanged>()
        .add_message::<crate::furniture::UseFurniture>()
        .add_message::<crate::world_sounds::Activated>()
        .add_message::<crate::terminal::OpenTerminal>()
        .add_message::<crate::lockpick::OpenLockpick>()
        .add_message::<crate::lockpick::KeyUsed>()
        .add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<crate::pickpocket::Pickpocketed>()
        .add_message::<crate::minigame_hooks::BottleUsed>()
        .add_message::<crate::ui_sounds::UiSound>()
        .add_systems(Update, (find_target, activate, sync_visuals).chain());
    crate::visual_root_cache::install(&mut app);
    app
}

pub fn query(a: &mut App, body: &str) -> XVal {
    let mut script = a.world_mut().resource_mut::<ScriptState>();
    let g = &mut script.rt.as_mut().unwrap().game;
    let source = format!("Begin Function {{}}\n{body}\nEnd\n");
    let compiled = fnv_script::compile::compile_runtime(
        &source,
        &g.data.table,
        &fnv_game::game::GameEnv { g: &*g },
    );
    assert!(
        compiled.errors().next().is_none(),
        "physical-prompt-compile: {:?}",
        compiled.diags
    );
    g.run_query(&source, Default::default())
        .unwrap_or_else(|e| panic!("physical-prompt-source: {body}: {e}"))
}

pub fn set_ray_target(app: &mut App, old: Option<u32>, new: Option<u32>) {
    let mut phys = app.world_mut().resource_mut::<PhysState>();
    if let Some(old) = old {
        phys.world.remove_ref(old);
    }
    if let Some(new) = new {
        phys.world.add_ref(
            &RefPose { form_id: new, position: [60.0, 0.0, 100.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 },
            &[boxed(10.0)],
        );
    }
}

/// Observe the same pick that grab and release handlers see before activation.
#[cfg(feature = "test-support")]
pub fn observe_pick(app: &mut App, observe: fn(&ScriptState, &Target)) {
    let read = move |script: Res<ScriptState>, target: Res<Target>| observe(&script, &target);
    app.add_systems(Update, read.after(find_target).before(activate));
}
