//! #6511: the labels NVForever gives the settings no plugin defines (`strings::BUILT_IN`) show
//! in the language chosen, a plugin's text and a script's stay, and a new language reaches the
//! labels a tree already holds and what is worked out from them. One test: the language is the
//! whole process's.

use fnv_ui::strings::{built_in, shown, GameStrings, Origin, BUILT_IN, OTHER_MEANING};
use fnv_ui::{MemSource, Source, Ui, Value};
use fnv_util::words;
use std::path::Path;

/// A menu's files over the game strings, as the game's own source reads them.
struct Files(MemSource, GameStrings);

impl Source for Files {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.read(path)
    }
    fn game_string(&self, name: &str) -> Option<String> {
        self.1.get(name)
    }
    fn game_string_is_built_in(&self, name: &str) -> bool {
        matches!(self.1.lookup(name), Some((_, Origin::BuiltIn)))
    }
}

const MENU: &str = r#"<menu name="M">
<text name="Plain"><string>&-sAccept;</string></text>
<text name="Unprefixed"><string>&sCancel;</string></text>
<text name="Copy"><string><copy src="sibling(Plain)" trait="string"/></string></text>
<text name="Longer"><string>&-sAccept; / &-sBack; (&-sTravel;)</string></text>
<text name="Operator"><string><copy>&-sTravel;</copy></string></text>
<text name="Plugin"><string>&-sBack;</string></text>
<text name="Script"><string>&-sAccept;</string></text>
<text name="Short"><string>&-sInventoryWeight;</string></text>
<text name="Literal"><string>Accept</string></text>
<rect name="State"><_on>&true;</_on></rect>
</menu>"#;

#[test]
fn our_labels_follow_the_language_and_everyone_elses_text_stays() {
    let problems = words::load(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang")]);
    assert!(problems.is_empty(), "{problems:?}");
    let languages: Vec<&str> = words::languages().into_iter().map(|(id, _)| id).filter(|id| *id != words::ENGLISH).collect();
    assert!(languages.len() >= 8, "{languages:?}");

    // English is the table's own text.
    for &(name, label, _) in BUILT_IN {
        assert_eq!(shown(name), Some(label), "{name}");
    }
    // Every other label has a line in every language, but the keys' letters, the marks and
    // the data's own name for the seven attributes.
    let same = |label: &str| label.trim().len() < 2 || (label.len() == 2 && label.ends_with(')')) || label == "S.P.E.C.I.A.L.";
    for id in &languages {
        assert!(words::set_language(id));
        for &(name, label, _) in BUILT_IN {
            let elsewhere = OTHER_MEANING.contains(&name);
            assert_eq!(words::has_line(label), !same(label), "{id}: {name} {label:?}");
            assert_eq!(shown(name), Some(if elsewhere { label } else { words::tr(label) }), "{id}: {name}");
        }
    }
    assert!(words::set_language("en"));
    for name in OTHER_MEANING {
        assert!(built_in(name).is_some(), "{name}");
    }

    // One tree through English, German, Russian and back.
    let src = Files(MemSource::default().with("m.xml", MENU), GameStrings::from_settings([("sBack", "Accept")]));
    let mut ui = Ui::new();
    ui.load_menu(&src, "m.xml").unwrap();
    ui.update();
    let script = ui.find_tile("M/Script").unwrap();
    ui.set_trait_str(script, "string", "Accept");
    let short = ui.find_tile("M/Short").unwrap();
    ui.shorten_label(short, "string", "W");
    let plugin = ui.find_tile("M/Plugin").unwrap();
    ui.shorten_label(plugin, "string", "B");
    let texts = |ui: &mut Ui| {
        ui.update();
        ["Plain", "Unprefixed", "Copy", "Longer", "Operator", "Plugin", "Script", "Short", "Literal"].map(|n| ui.get_string(&format!("M/{n}/string")).unwrap())
    };
    let english = ["Accept", "Cancel", "Accept", "Accept / Accept (Travel)", "Travel", "Accept", "Accept", "W", "Accept"];
    assert_eq!(texts(&mut ui), english);
    let before = ui.value_gen();
    assert!(words::set_language("de"));
    assert_eq!(texts(&mut ui), ["Annehmen", "Abbrechen", "Annehmen", "Annehmen / Accept (Reisen)", "Reisen", "Accept", "Accept", "Gw", "Accept"]);
    assert!(ui.value_gen() > before, "the drawn texts are out of date");
    assert_eq!(ui.get("M/State/_on"), Some(&Value::Sym("true".into())), "a symbol is no text");
    // Nothing more to do in the same language.
    let settled = ui.value_gen();
    assert_eq!(ui.update(), 0);
    assert_eq!(ui.value_gen(), settled);
    // A script's text written over a translated label stays from then on.
    let unprefixed = ui.find_tile("M/Unprefixed").unwrap();
    ui.set_trait_str(unprefixed, "string", "Mine");
    assert!(words::set_language("ru"));
    assert_eq!(texts(&mut ui), ["Принять", "Mine", "Принять", "Принять / Accept (Перейти)", "Перейти", "Accept", "Accept", "Вес", "Accept"]);
    assert!(words::set_language("en"));
    let mut back = english;
    (back[1], back[7]) = ("Mine", "Wg");
    assert_eq!(texts(&mut ui), back);

    // A tree made in one language and read first in another.
    assert!(words::set_language("de"));
    let mut ui = Ui::new();
    ui.load_menu(&src, "m.xml").unwrap();
    assert!(words::set_language("en"));
    assert_eq!(texts(&mut ui)[0], "Accept");
}
