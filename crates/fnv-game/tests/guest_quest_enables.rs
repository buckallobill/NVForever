//! Synthetic quest and activation consumers exercising the placed-enable guard.
use crate::common::{group, record, script, sub, tes4, top, u32s, unit, z};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{menus, Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};

const QUEST: FormId = FormId(0x800);
const QUEST_SCRIPT: u32 = 0x801;
const ACTIVATE_SCRIPT: u32 = 0x802;
const MARKER: u32 = 0x803;
const ACTIVATOR: u32 = 0x804;
const CELL: u32 = 0x805;
const INITIALLY_OFF: FormId = FormId(0x810);
const INITIALLY_ON: FormId = FormId(0x811);
const ACTIVATION_TARGET: FormId = FormId(0x812);
const BLOCK_TARGET: FormId = FormId(0x813);
const CALLBACK_TARGET: FormId = FormId(0x814);

fn source_script(id: u32, kind: u16, name: &str, blocks: &str) -> Vec<u8> {
    let mut fields = vec![sub(b"EDID", z(name))];
    fields.extend(unit(kind, &script(&[(0, None, Vec::new())]), &[], &[]));
    fields.push(sub(b"SCTX", format!("scn {name}\nstring_var sourceMarker\n{blocks}\n").into_bytes()));
    record(b"SCPT", 0, id, &fields)
}

fn with_game(run: impl FnOnce(&mut Game<'_>)) {
    let quest_script = source_script(QUEST_SCRIPT, 1, "TestPeriodicEnables", r#"
Begin GameMode
  TestActivatorRef.Activate player 1
  TestInitiallyOff.EnableAlt 0
  TestInitiallyOn.DisableAlt 0
End
Begin MenuMode 1007
  TestInitiallyOff.EnableAlt 0
  TestInitiallyOn.DisableAlt 0
End
Begin MenuMode 1013
  TestInitiallyOff.EnableAlt 0
  TestInitiallyOn.DisableAlt 0
End"#);
    let activation_script = source_script(ACTIVATE_SCRIPT, 0, "TestActivationEnable", r#"
Begin OnActivate
  TestBlockTarget.Enable 0
End"#);
    let quest = record(b"QUST", 0, QUEST.0, &[
        sub(b"EDID", z("TestEnableQuest")),
        sub(b"SCRI", u32s(&[QUEST_SCRIPT])),
    ]);
    let activators = [
        record(b"ACTI", 0, MARKER, &[sub(b"EDID", z("TestMarker"))]),
        record(b"ACTI", 0, ACTIVATOR, &[
            sub(b"EDID", z("TestActivator")),
            sub(b"SCRI", u32s(&[ACTIVATE_SCRIPT])),
        ]),
    ].concat();
    let refs = [
        (INITIALLY_OFF, "TestInitiallyOff", MARKER, true),
        (INITIALLY_ON, "TestInitiallyOn", MARKER, false),
        (ACTIVATION_TARGET, "TestActivatorRef", ACTIVATOR, false),
        (BLOCK_TARGET, "TestBlockTarget", MARKER, true),
        (CALLBACK_TARGET, "TestCallbackTarget", MARKER, true),
    ].into_iter().flat_map(|(id, name, base, disabled)| {
        let flags = if disabled { fnv_sim::refs::FLAG_INITIALLY_DISABLED } else { 0 };
        record(b"REFR", flags, id.0, &[
            sub(b"EDID", z(name)),
            sub(b"NAME", u32s(&[base])),
            sub(b"DATA", vec![0; 24]),
        ])
    }).collect::<Vec<_>>();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestEnableCell"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    let cells = group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()));
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let bytes = [
        tes4(),
        top(b"NPC_", &player),
        top(b"ACTI", &activators),
        top(b"CELL", &cells),
        top(b"QUST", &quest),
        top(b"SCPT", &[quest_script, activation_script].concat()),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "TestQuestEnables.esp".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let functions = schemas.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
    for id in [QUEST_SCRIPT, ACTIVATE_SCRIPT] {
        let key = data.script(FormId(id)).unwrap().key();
        assert!(data.source_units.iter().any(|source| source.key == key && source.error.is_none()));
    }
    let world = World::new(&forms, &refs, Default::default());
    let mut game = fnv_extender::new_game(&data, world, GameConfig { strict: true, ..Default::default() });
    game.quest(QUEST).running = true;
    game.quest(QUEST).delay = Some(0.001);
    run(&mut game);
}

#[test]
fn side_menu_quest_enables_follow_the_host_on_a_guest() {
    for loading in [false, true] {
        for (coop, guest) in [(true, true), (true, false), (false, false)] {
            with_game(|g| {
                g.coop_game = coop;
                g.coop_guest = guest;
                g.world_logic_off = guest;
                if loading {
                    g.loading = true;
                    g.tick();
                    g.loading = false;
                } else {
                    g.page_tick(menus::START);
                }
                assert_eq!(g.world.is_enabled(INITIALLY_OFF).unwrap(), !guest);
                assert_eq!(g.world.is_enabled(INITIALLY_ON).unwrap(), guest);
                assert!(!g.guest_quest_pass);
            });
        }
    }
}

#[test]
fn scripted_activation_callbacks_run_before_the_guest_quest_guard_resumes() {
    for veto in [false, true] {
        with_game(|g| {
            g.coop_game = true;
            g.coop_guest = true;
            g.world_logic_off = true;
            let vote = if veto { "SetFunctionValue 0" } else { "" };
            g.run_query(&format!(r#"
Begin Function {{}}
  SetEventHandlerAlt "ShowOff:OnPreScriptedActivate" (Begin Function {{ref actor, int blockFlag, int allowed}}
    TestCallbackTarget.EnableAlt 0
    {vote}
  End)
End"#), Default::default()).unwrap();

            g.tick();

            assert!(g.world.is_enabled(CALLBACK_TARGET).unwrap(), "the preactivation handler can enable a placed ref");
            assert_eq!(g.world.is_enabled(BLOCK_TARGET).unwrap(), !veto, "only an allowed activation runs its reference block");
            assert!(!g.world.is_enabled(INITIALLY_OFF).unwrap(), "the quest cannot enable a placed ref after Activate");
            assert!(g.world.is_enabled(INITIALLY_ON).unwrap(), "the quest cannot disable a placed ref after Activate");
            assert!(!g.guest_quest_pass);
        });
    }
}
