//! #6511: NVForever's own words on the Pip-Boy, the Load and Save pages and Photo Mode in the
//! language chosen; the load order's settings first; the names the log, the test aids and the
//! files know things by in English always. The language and the settings are the process's, so
//! this is a test program of its own with one test. No game data.

use fnv_save::{SaveHeader, SaveKind};
use fnv_sim::settings::Setting;
use fnv_util::words;
use nvf_play::photo_lights::{shown_label, CameraHold, PhotoLights, Row};
use nvf_play::photo_mode::{Setting as PhotoSetting, Tab};
use nvf_play::pipboy::data::marker::Words as Box;
use nvf_play::pipboy::{item_mod, labels, Page};
use nvf_play::save_words;
use std::path::Path;

const HOLD: CameraHold = CameraHold { heading: 0.0, pitch: 0.0, dist: 0.0, pan: [0.0; 3], free_at: None };

/// What each of the places shows now.
fn screen() -> Vec<String> {
    let mut out: Vec<String> = Page::ALL.iter().flat_map(|p| std::iter::once(p.title()).chain(p.tabs())).map(String::from).collect();
    out.extend(["sInventoryEquip", "sTravel", "sStatsCrippled", "sInventoryDamage"].map(|n| labels::built_in_label(n).to_string()));
    out.extend([Box::SET_QUESTION, Box::YES, Box::LEAVE].map(|w| Box::shown(w).to_string()));
    out.extend(item_mod::effect_text(Some("Increase Rate of Fire"), 0.2));
    let mut h = SaveHeader::new(SaveKind::Quick);
    (h.player_name, h.level, h.play_seconds, h.saved_unix) = ("Courier".into(), 7, 3.0 * 3600.0 + 7.0 * 60.0, 1000);
    out.extend(save_words::details("Save 3", &h, 1000 + 5 * 60));
    let mut lights = PhotoLights::default();
    out.push(lights.shown(Row::Light));
    lights.add([0.0; 3], HOLD);
    out.extend([Row::Light, Row::On, Row::Kind, Row::Edit].map(|r| lights.shown(r)));
    out.extend([Row::Add, Row::Kind].map(|r| shown_label(r).to_string()));
    out.extend([Tab::Camera, Tab::Save].map(|t| t.label().to_string()));
    out
}

/// What the log, the test aids and the settings file say.
fn kept() -> Vec<String> {
    let mut lights = PhotoLights::default();
    lights.add([0.0; 3], HOLD);
    let mut out: Vec<String> = Page::ALL.iter().flat_map(|p| (0..5).map(|t| p.log_name(t))).collect();
    out.extend(Row::ALL.iter().flat_map(|&r| [r.key().to_string(), r.label().to_string(), lights.text(r)]));
    out.extend(PhotoSetting::ALL.iter().flat_map(|&s| [s.key().to_string(), s.label().to_string()]));
    out.push(save_words::kind_logged(SaveKind::Quick).into());
    out
}

#[test]
fn own_words_show_in_the_language_chosen_and_names_stay() {
    let problems = words::load(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang")]);
    assert!(problems.is_empty(), "{problems:?}");
    let english = screen();
    let names = kept();
    let want = [
        "STATS", "Status", "S.P.E.C.I.A.L.", "Skills", "Perks", "General", "ITEMS", "Weapons", "Apparel", "Aid", "Misc", "Ammo", "DATA", "Local Map", "World Map", "Quests", "Misc",
        "Radio", "Equip", "Travel", "Crippled", "DAM", "Put your marker on the map here?", "Yes", "Keep", "Rate of fire + 20%", "Courier, level 7",
    ];
    assert_eq!(english[..want.len()], want);
    assert_eq!(english[want.len() + 1..], [
        "Played 3 h 07 min", "Save 3: saved 5 min ago (quick)", "None", "1 of 1", "On", "Spot", "Editing", "Add Light", "Type", "CAMERA", "SAVE",
    ]);

    let shipped: Vec<&str> = words::languages().into_iter().map(|(id, _)| id).filter(|id| *id != words::ENGLISH).collect();
    assert!(shipped.len() >= 8, "{shipped:?}");
    // The words with no line of their own yet stay English everywhere: the seven attributes'
    // name, and those whose English is another word's line.
    let unlined = ["S.P.E.C.I.A.L.", "Keep", "Type"];
    for id in &shipped {
        assert!(words::set_language(id));
        let now = screen();
        assert_eq!(now.len(), english.len());
        for (was, is) in english.iter().zip(&now) {
            if unlined.contains(&was.as_str()) {
                assert_eq!(was, is, "{id}");
            } else {
                // A word may be spelled alike ("Status", "Radio"), but only where its line says so.
                assert!(was != is || words::has_line(was), "{id}: {was:?} is still English");
            }
        }
        assert!(now.iter().any(|l| l.starts_with("Save 3: ")), "{id}: a save's name is its file's");
        assert!(now.iter().any(|l| l.contains("Courier")), "{id}");
        assert_eq!(kept(), names, "{id}");
    }

    assert!(words::set_language("de"));
    let german = screen();
    for line in ["WERTE", "Fertigkeiten", "Weltkarte", "Ausrüsten", "Feuerrate + 20%", "Courier, Stufe 7", "Gespielt: 3 Std. 07 Min.", "Save 3: gespeichert vor 5 Min. (schnell)", "1 von 1", "Strahler", "KAMERA"] {
        assert!(german.iter().any(|l| l == line), "{line:?} in {german:?}");
    }

    // The no-bottle refusal: our sentence in the language, the records' names as they are, and
    // the log's in English.
    let bottles = |n: &[&str]| nvf_play::pipboy::data::travel::bottle_refusal(&n.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
    assert_eq!(bottles(&["Fizz"]), ("Schnellreise kostet dieses Getränk: Fizz.".into(), "Fast travel needs a Fizz.".into()));
    assert_eq!(
        bottles(&["Fizz", "Pop", "Zing"]),
        ("Schnellreise kostet eines dieser Getränke: Fizz, Pop oder Zing.".into(), "Fast travel needs one of these: Fizz, Pop or Zing.".into())
    );

    // The load order's own words win in every language, and only where it has them.
    labels::set(&[("sStatsSkills", "Xyzzy"), ("sInventoryEquip", "Plugh"), ("sYes", "Frotz")].map(|(k, v)| (k.to_ascii_lowercase(), Setting::Str(v.into()))).into());
    for (id, perks) in [("de", "Extras"), ("ru", "Способности"), ("en", "Perks")] {
        assert!(words::set_language(id));
        assert_eq!((Page::Stats.tabs()[2], Page::Stats.tabs()[3]), ("Xyzzy", perks));
        assert_eq!((labels::built_in_label("sInventoryEquip"), Box::shown(Box::YES)), ("Plugh", "Frotz"));
    }
    assert_eq!(kept(), names);
}
