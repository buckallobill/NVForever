//! A Mod Organizer 2 merge's files reach the mods' file commands: the host answers for files
//! no read root has on disk (`Roots::list`, `Roots::reader`, `Roots::lookup`) [observed:
//! Nuclear Sunset's MAPMO and Immersive Fast Travel Encounters read their `Config` INI files
//! from their own mod folders; with nothing found the HUD drew black and an error box opened].

use fnv_game::mod_files::{self, set_roots, Roots};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const INI: &str = r"config\lime\encounters.ini";

fn merged() {
    set_roots(Roots {
        list: Some(Arc::new(|pre: &str| {
            let all = [INI, r"config\lime\sleepencounters.ini", r"config\other.ini", r"meshes\x.nif"];
            all.iter().filter(|p| p.starts_with(&format!("{pre}\\"))).map(|p| p.to_string()).collect()
        })),
        reader: Some(Arc::new(|p: &str| p.eq_ignore_ascii_case(INI).then(|| b"[Main]\niChance=20\n".to_vec()))),
        lookup: Some(Arc::new(|p: &str| u8::from(p.eq_ignore_ascii_case(INI)))),
        ..Roots::default()
    });
}

#[test]
fn a_merges_files_are_listed_read_and_found() {
    merged();
    assert_eq!(mod_files::files_in(r"Config\Lime"), vec!["encounters.ini".to_string(), "sleepencounters.ini".to_string()]);
    assert_eq!(mod_files::files_under("config"), vec![r"lime\encounters.ini".to_string(), r"lime\sleepencounters.ini".to_string(), "other.ini".to_string()]);
    let entries = mod_files::entries_in("config");
    assert!(entries.contains(&"lime".to_string()) && entries.contains(&"other.ini".to_string()), "{entries:?}");
    assert_eq!(mod_files::read_loose(r"Config/Lime/Encounters.ini").as_deref(), Some(&b"[Main]\niChance=20\n"[..]));
    assert!(mod_files::exists(r"Config\Lime\Encounters.ini"));
}

#[test]
fn a_listing_with_archives_adds_their_files_of_the_kinds_asked() {
    merged();
    // As the host gives them: every path it knows, in no order, its loose ones among them.
    static SCANS: AtomicUsize = AtomicUsize::new(0);
    mod_files::set_archive_paths(Some(Arc::new(|keep: &dyn Fn(&str) -> bool| {
        SCANS.fetch_add(1, Ordering::SeqCst);
        let all = [r"config\lime\zeta.ini", INI, r"config\lime\readme.txt", r"config\lime\deep\a.ini", r"config\limestone\b.ini", r"config\packed\c.ini"];
        all.iter().filter(|p| keep(p)).map(|p| p.to_string()).collect()
    })));
    let ini = ["ini"];
    assert_eq!(mod_files::files_in_with_archives("Config/Lime/", &ini), ["encounters.ini", "sleepencounters.ini", "zeta.ini"]);
    assert_eq!(mod_files::files_under_with_archives(r"Config\Lime", &ini), [r"deep\a.ini", "encounters.ini", "sleepencounters.ini", "zeta.ini"]);
    assert_eq!(mod_files::entries_in_with_archives("config", &ini), ["lime", "limestone", "other.ini", "packed"]);
    assert_eq!(SCANS.load(Ordering::SeqCst), 1, "the archives' paths are gone through once for a kind, not for each folder");
    // The loose listings stay loose.
    assert_eq!(mod_files::files_in(r"Config\Lime"), ["encounters.ini", "sleepencounters.ini"]);
}
