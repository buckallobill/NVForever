//! Mods that show the corner messages in tiles of their own: `ShowOff:OnShowCornerMessage`
//! and a moved `HUDMainMenu/Messages` (docs/spec-notes/ext-showoff.md), and the words every
//! kind of corner-message handler is given, on a synthetic plugin and menu written for the test.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_extender::traits::*;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::script_input::KeyCodeWords;
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use fnv_ui::MemSource;

const KEYS_MESSAGE: u32 = 0x331;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let npcs = top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]));
    let keys = top(b"MESG", &record(b"MESG", 0, KEYS_MESSAGE, &[sub(b"EDID", z("TestKeysMessage")), sub(b"DESC", z("Press &sUActnVats; now")), sub(b"DNAM", u32s(&[0]))]));
    let plugins = vec![Plugin::parse(&[tes4(), npcs, keys].concat(), "Empty.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&p).unwrap(), &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..GameConfig::default() });
    let src = MemSource::default().with(
        "menus\\hud.xml",
        r#"<menu name="HUDMainMenu"> <rect name="Messages"> <locus> 1 </locus> </rect>
             <text name="Mine"> <string> none </string> <filename> none </filename> <user0> 0 </user0> <user1> 0 </user1> </text> </menu>"#,
    );
    g.ui_tree.load_menu(&src, "menus\\hud.xml").unwrap();
    g.ui_tree.update();
    g.ui_files = Some(Box::new(src));
    g
}

/// The three kinds of corner-message handler, each printing the text it is given.
const PRINTERS: [&str; 3] = [
    r#"SetShowOffOnCornerMessageEventHandler 1 (Begin Function {string_var text, int kind, string_var icon, string_var sound, float seconds}
PrintC "set %z" text
End)"#,
    r#"SetEventHandler "ITR:OnCornerMessage" (Begin Function {string_var text, int type, string_var icon, string_var sound, float seconds, int meta}
PrintC "itr %z" text
End)"#,
    r#"SetEventHandlerAlt "ShowOff:OnShowCornerMessage" (Begin Function {string_var text, string_var icon, string_var sound, float seconds}
PrintC "event %z" text
End)"#,
];

/// #11134: every kind of handler is given a message's words with the codes replaced, as the
/// corner shows them, inside the call that shows the message.
#[test]
fn the_handlers_get_the_bound_keys_not_their_codes() {
    let f = fixture();
    let mut g = game(&f);
    for handler in PRINTERS {
        g.run_source(handler, RunCtx::default()).unwrap();
    }
    let show = |g: &mut Game| {
        g.console_out.clear();
        g.run_source("ShowMessage TestKeysMessage\nPrintC \"after the call\"", RunCtx::default()).unwrap();
        g.console_out.clone()
    };
    // The engine gives the words of the keys bound now; here two made-up sets.
    g.input.key_words = Some(KeyCodeWords::new(|text| text.replace("&sUActnVats;", "V")));
    assert_eq!(show(&mut g), ["set Press V now", "itr Press V now", "event Press V now", "after the call"]);
    g.input.key_words = Some(KeyCodeWords::new(|text| text.replace("&sUActnVats;", "Left Ctrl")));
    assert_eq!(show(&mut g), ["set Press Left Ctrl now", "itr Press Left Ctrl now", "event Press Left Ctrl now", "after the call"]);

    // A text that is no record's (MessageEx, a line of the engine's) has its player codes
    // replaced here too; a code that names nothing stays.
    g.player.name = Some("Sample".into());
    g.console_out.clear();
    g.notify_corner_message("&PCName;: &sUActnVats; &NoSuchCode; & on", "", 2.0);
    assert_eq!(g.console_out[0], "set Sample: Left Ctrl &NoSuchCode; & on");

    // Without the engine (a headless run) the key codes stay as written.
    g.input.key_words = None;
    assert_eq!(show(&mut g)[0], "set Press &sUActnVats; now");
}

const HANDLER: &str = r#"
SetEventHandlerAlt "ShowOff:OnShowCornerMessage" (Begin Function { string_var sText, string_var sIcon, string_var sSound, float fTime }
    SetUIString "HUDMainMenu/Mine/string" $sText
    SetUIString "HUDMainMenu/Mine/filename" $sIcon
    SetUIFloat "HUDMainMenu/Mine/user0" fTime
    SetUIFloat "HUDMainMenu/Mine/user1" ((GetUIFloat "HUDMainMenu/Mine/user1") + 1)
End)
"#;

/// A listener gets each corner message once: one a script shows (MessageEx, MessageExAlt)
/// and one NVForever shows itself (a challenge, "Game saved"), with the default icon's path
/// for a message without one.
#[test]
fn a_mod_is_told_of_every_corner_message() {
    let f = fixture();
    let mut g = game(&f);
    let told = |g: &Game| {
        let get = |t: &str| g.ui_tree.get_string(&format!("HUDMainMenu/Mine/{t}")).unwrap_or_default();
        (get("string"), get("filename"), g.ui_tree.get_float("HUDMainMenu/Mine/user0"), g.ui_tree.get_float("HUDMainMenu/Mine/user1"))
    };
    let default = "Interface\\Icons\\Message Icons\\glow_message_vaultboy_neutral.dds".to_string();
    // Nothing listens yet: nothing is kept for later.
    g.notify_corner_message("Too early", "", 2.0);
    g.run_source(HANDLER, RunCtx::default()).unwrap();
    g.tick();
    assert_eq!(told(&g).3, Some(0.0));

    g.notify_corner_message("Trail Walker 3000/10000", "", 2.0);
    g.tick();
    g.tick();
    assert_eq!(told(&g), ("Trail Walker 3000/10000".into(), default.clone(), Some(2.0), Some(1.0)));
    g.notify_corner_message("With icon", "icons\\own.dds", 4.0);
    g.tick();
    assert_eq!(told(&g), ("With icon".into(), "icons\\own.dds".into(), Some(4.0), Some(2.0)));
    g.run_source("MessageEx \"From a script\"", RunCtx::default()).unwrap();
    g.tick();
    assert_eq!((told(&g).0, told(&g).3), ("From a script".to_string(), Some(3.0)));
    g.run_source("MessageExAlt 5 \"Styled\"", RunCtx::default()).unwrap();
    g.tick();
    assert_eq!(told(&g), ("Styled".into(), default, Some(5.0), Some(4.0)));
}
