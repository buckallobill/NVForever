use super::*;
use fnv_esm::{Plugin, raw::{Subrecord, write_subrecords}};

const SAFE: u32 = 0x301;
const RESPAWNING: u32 = 0x302;
const CORPSE: u32 = 0x303;
const LIVING_ACTOR: u32 = 0x304;
const ACTOR_BASE: u32 = 0x803;
const KEEPSAKE: u32 = 0x804;
const BASE_INI: &str = "NVSE/Plugins/nvse_stewie_tweaks.ini";
const MODULAR_INI: &str = "NVSE/Plugins/Tweaks/INIs/Warning.ini";
const SUBTITLE: &str = "ContainerMenu/NOGLOW_BRANCH/CM_Subtitle";

fn record(sig: [u8; 4], id: u32, fields: &[([u8; 4], &[u8])]) -> Vec<u8> {
    let fields: Vec<_> = fields.iter().map(|&(sig, data)| Subrecord { sig, data: data.to_vec(), extended: false }).collect();
    let body = write_subrecords(&fields);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}

fn group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
}

fn scene(files: &[(&str, &str)]) -> App {
    let containers = [
        record(*b"CONT", 0x801, &[(*b"FULL", b"Safe box\0"), (*b"DATA", &[0; 5])]),
        record(*b"CONT", 0x802, &[(*b"FULL", b"Respawning box\0"), (*b"DATA", &[2, 0, 0, 0, 0])]),
    ].concat();
    let placed = |sig, id, base: u32, name| record(sig, id, &[(*b"EDID", name), (*b"NAME", &base.to_le_bytes()), (*b"DATA", &[0; 24])]);
    let refs = [
        placed(*b"REFR", SAFE, 0x801, b"SafeBoxRef\0"),
        placed(*b"REFR", RESPAWNING, 0x802, b"RespawningBoxRef\0"),
        placed(*b"ACHR", CORPSE, ACTOR_BASE, b"CorpseRef\0"),
        placed(*b"ACHR", LIVING_ACTOR, ACTOR_BASE, b"LivingActorRef\0"),
    ].concat();
    let cell_id = 0x200u32;
    let cell = [
        record(*b"CELL", cell_id, &[(*b"DATA", &[1])]),
        group(cell_id.to_le_bytes(), 6, &group(cell_id.to_le_bytes(), 8, &refs)),
    ].concat();
    let inventory = [KEEPSAKE.to_le_bytes(), 1i32.to_le_bytes()].concat();
    let actors = [
        record(*b"NPC_", FormId::PLAYER_BASE.0, &[]),
        record(*b"NPC_", ACTOR_BASE, &[(*b"FULL", b"Test actor\0"), (*b"CNTO", &inventory)]),
    ].concat();
    let item = record(*b"MISC", KEEPSAKE, &[(*b"FULL", b"Keepsake\0"), (*b"DATA", &[0; 8])]);
    let header = [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x805u32.to_le_bytes()].concat();
    let bytes = [
        record(*b"TES4", 0, &[(*b"HEDR", &header)]),
        group(*b"NPC_", 0, &actors),
        group(*b"MISC", 0, &item),
        group(*b"CONT", 0, &containers),
        group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell))),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "RespawnWarning.esm".into()).unwrap()];
    let mut script = crate::script::ScriptState::over_plugins(&plugins);
    let game = &mut script.rt.as_mut().unwrap().game;
    for &(path, text) in files {
        assert!(game.mod_files.write_bytes(path, text.as_bytes()));
    }
    let forms = game.world.forms;
    let refs = game.world.placed;
    let sim = SimState { forms, refs, world: std::mem::replace(&mut game.world, fnv_sim::World::new(forms, refs, Default::default())) };
    let mut app = App::new();
    app.insert_resource(script).insert_resource(sim)
        .insert_resource(State::new(PlayState::Playing)).init_resource::<NextState<PlayState>>()
        .init_resource::<ActiveMenu>().init_resource::<FreshMenu>()
        .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>().add_message::<OpenBarter>()
        .add_systems(Update, open_menus);
    app
}

fn set_respawns(app: &mut App, receiver: &str, enabled: bool) {
    app.world_mut().resource_scope(|world, mut script: Mut<crate::script::ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            let source = format!("Begin Function {{}}\n{receiver}.SetContainerRespawns {}\nSetFunctionValue ({receiver}.GetContainerRespawns)\nEnd\n", u8::from(enabled));
            assert_eq!(rt.game.run_query(&source, Default::default()).unwrap(), fnv_script::vm::XVal::Num(f64::from(enabled)));
        });
    });
}

fn current(app: &App) -> &MenuModel {
    app.world().resource::<ActiveMenu>().0.as_ref().unwrap()
}

fn open(app: &mut App, container: u32, expected: Option<&str>) {
    app.world_mut().resource_mut::<ActiveMenu>().0 = None;
    app.world_mut().write_message(OpenContainer { container });
    app.update();
    assert_subtitle(current(app), container, expected);
}

fn assert_subtitle(model: &MenuModel, container: u32, expected: Option<&str>) {
    assert_eq!(model.mode, Mode::Container(FormId(container)));
    assert_eq!(note(model).as_deref(), expected);
    let layout = fnv_ui::MemSource::default().with("container.xml",
        r#"<menu name="ContainerMenu"><rect name="NOGLOW_BRANCH"><text name="CM_Subtitle"/></rect></menu>"#);
    let mut ui = fnv_ui::Ui::new();
    ui.load_menu(&layout, "container.xml").unwrap();
    let snapshot = crate::tiles::container_menu::Snapshot::of(model, None, note(model), Default::default());
    crate::tiles::container_menu::write(&mut ui, &snapshot, &mut Default::default());
    let tile = ui.find_tile(SUBTITLE).unwrap();
    assert_eq!(ui.tile(tile).get("string").map(fnv_ui::Value::text).as_deref(), Some(expected.unwrap_or(" ")));
}

#[test]
fn container_respawn_warning_uses_the_effective_flag_at_each_open() {
    let warning = "Keep your items somewhere else.";
    let ini = format!("[Tweaks]\nbContainerRespawnsMessage=1\n[Container Respawn Warning]\nsWarningText={warning}");
    let mut app = scene(&[(BASE_INI, &ini)]);
    open(&mut app, SAFE, None);
    set_respawns(&mut app, "SafeBoxRef", true);
    open(&mut app, SAFE, Some(warning));
    set_respawns(&mut app, "SafeBoxRef", false);
    assert_eq!(note(current(&app)).as_deref(), Some(warning), "the open menu keeps its note");
    open(&mut app, SAFE, None);
    open(&mut app, RESPAWNING, Some(warning));
    set_respawns(&mut app, "RespawningBoxRef", false);
    open(&mut app, RESPAWNING, None);
}

#[test]
fn container_respawn_warning_merges_stewie_inis_for_both_renderers() {
    let ini = "[Tweaks]\nbContainerRespawnsMessage=0\n[Container Respawn Warning]\nsWarningText=Base warning";
    open(&mut scene(&[(BASE_INI, ini)]), RESPAWNING, None);
    let modular = "[Tweaks]\nbContainerRespawnsMessage=1\n[Container Respawn Warning]\nsWarningText =  \" Modular warning. \" ; comment";
    let mut app = scene(&[(BASE_INI, ini), (MODULAR_INI, modular)]);
    app.init_resource::<Assets<Image>>()
        .init_resource::<crate::pad::PadGlyphs>()
        .init_resource::<ButtonInput<MouseButton>>()
        .add_message::<MenuInput>()
        .add_systems(Update, draw.after(open_menus));
    open(&mut app, RESPAWNING, Some("Modular warning."));
    let world = app.world_mut();
    assert!(world.query::<&Text>().iter(world).any(|text| text.0 == "Modular warning."));
    assert!(!world.query::<&Text>().iter(world).any(|text| text.0 == "Base warning"));
}

#[test]
fn container_respawn_warning_defaults_to_the_existing_note() {
    for ini in [
        None,
        Some("[Container Respawn Warning]\nsWarningText=Ignored without an enable toggle"),
        Some("[Tweaks]\nbContainerRespawnsMessage=1"),
        Some("[Tweaks]\nbContainerRespawnsMessage=maybe\n[Container Respawn Warning]\nsWarningText=Ignored with an invalid enable toggle"),
        Some("[Tweaks]\nbContainerRespawnsMessage=1\n[Container Respawn Warning]\nsWarningText =   ; blank"),
        Some("[Tweaks]\nbContainerRespawnsMessage=1\n[Container Respawn Warning]\nsWarningText = \" \""),
    ] {
        let files: Vec<_> = ini.map(|text| (BASE_INI, text)).into_iter().collect();
        let mut app = scene(&files);
        open(&mut app, SAFE, None);
        open(&mut app, RESPAWNING, Some(RESPAWN_NOTE));
        set_respawns(&mut app, "SafeBoxRef", true);
        open(&mut app, SAFE, Some(RESPAWN_NOTE));
    }
}

#[test]
fn container_respawn_warning_preserves_literal_quotes() {
    for (value, expected) in [
        (r#""Safe warning.""#, "Safe warning."),
        (r#""foo" "bar""#, r#""foo" "bar""#),
        (r#""""#, RESPAWN_NOTE),
        (r#""   ""#, RESPAWN_NOTE),
        ("\"", "\""),
        (r#""unclosed ; comment"#, r#""unclosed ; comment"#),
        (r#""Safe warning." ; comment"#, "Safe warning."),
        ("Safe warning. ; comment", "Safe warning."),
        (r#""Safe; warning." ; comment"#, "Safe; warning."),
    ] {
        let ini = format!("[Tweaks]\nbContainerRespawnsMessage=1\n[Container Respawn Warning]\nsWarningText = {value}");
        open(&mut scene(&[(BASE_INI, &ini)]), RESPAWNING, Some(expected));
    }
}

#[test]
fn container_respawn_warning_leaves_actor_subtitles_to_their_open_mode() {
    let ini = "[Tweaks]\nbContainerRespawnsMessage=1\n[Container Respawn Warning]\nsWarningText=Custom warning.";
    let mut app = scene(&[(BASE_INI, ini)]);
    {
        let mut script = app.world_mut().resource_mut::<crate::script::ScriptState>();
        let game = &mut script.rt.as_mut().unwrap().game;
        game.extra.entry(FormId(CORPSE)).or_default().dead = true;
        assert!(game.is_dead(FormId(CORPSE)));
        assert!(!game.is_dead(FormId(LIVING_ACTOR)));
    }
    open(&mut app, CORPSE, None);
    assert!(current(&app).respawn_warning.is_none());

    app.world_mut().resource_mut::<ActiveMenu>().0 = None;
    app.world_mut().write_message(crate::pickpocket::OpenPickpocket { victim: LIVING_ACTOR });
    app.update();
    let model = current(&app);
    assert!(model.respawn_warning.is_none());
    assert_eq!(model.focus, Side::Container);
    let row = model.selected_row(Side::Container).unwrap();
    assert_eq!(row.name, "Keepsake");
    let chance = model.steal.as_ref().unwrap().chance(row, 1);
    assert_subtitle(model, LIVING_ACTOR, Some(&format!("Chance to steal Keepsake: {chance}%")));
}
