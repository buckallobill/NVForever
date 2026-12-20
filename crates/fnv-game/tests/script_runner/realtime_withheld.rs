//! Realtime Pip-Boy Map's Script Runner file stays unrun while its Modern Minimap
//! override is withheld (no Depth Resolve), on every game load; Modern Minimap's own file,
//! other files, and the file without that withheld override run as before. Synthetic files.

use super::*;
use fnv_game::ui_loading;
use fnv_ui::MemSource;

const HUD: &str = r"menus\main\hud_main_menu.xml";

/// The HUD with Modern Minimap's window, and (with `realtime`) Realtime Pip-Boy Map's UIO
/// line over it, as the installed mods write them [documented: Modern Minimap - ESPless and
/// Realtime Pip-Boy Map, `menus\prefabs\stentorious\...` and their UIO line; no DLL or
/// source code consulted].
fn hud(realtime: bool) -> MemSource {
    let src = MemSource::default()
        .with(HUD, r#"<menu name="HUDMainMenu"><include src="Stentorious\ModernMinimap\Main.xml"/></menu>"#)
        .with(r"menus\prefabs\stentorious\modernminimap\main.xml", r#"<rect name="ModernMinimap"><clipwindow>1</clipwindow></rect>"#)
        .with(r"menus\prefabs\stentorious\realtimepipboymap\modernminimap.xml", "<x>-15000</x><clipwindow>0</clipwindow>");
    if realtime {
        src.with("uio/public/realtime.txt", "Stentorious\\RealtimePipBoyMap\\ModernMinimap.xml::@Prefabs\\Stentorious\\ModernMinimap\\Main.xml::ModernMinimap\ntrue\n")
    } else {
        src
    }
}

#[test]
fn realtime_pip_boy_maps_file_waits_for_its_override() {
    use fnv_game::mod_files::{set_roots, Roots};

    assert_eq!(fnv_script::vm::plugin_version("Depth Resolve"), None);
    let _guard = ROOTS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let base = fresh_temp_dir("realtime-withheld");
    let scripts = base.join("NVSE/Plugins/Scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    let write = |name: &str, src: &str| std::fs::write(scripts.join(name), src).unwrap();
    // Another casing than the shipped `ln_RealtimePipBoyMap.txt`: names are any case.
    write("LN_realtimepipboymap.txt", "set SROrder to SROrder + 1\r\n");
    write("ln_ModernMinimap.txt", "set SRLoads to SRLoads + 1\r\n");
    write("ln_other.txt", "set SRNew to SRNew + 1\r\n");
    set_roots(Roots { read: vec![base.clone()], ..Roots::default() });
    let f = fixture();

    // Withheld: the file is named as skipped at a new game and at each load after it.
    let mut g = game(&f);
    ui_loading::load(&mut g, Box::new(hud(true)), [HUD.into()]);
    assert!(ui_loading::realtime_pip_boy_map_withheld(&g.ui_tree));
    for moment in [Moment::NewGame, Moment::Load, Moment::Load] {
        let runs = g.run_script_runner(moment);
        let realtime = runs.iter().find(|r| r.path == "LN_realtimepipboymap.txt").expect("named in the runs");
        assert!(realtime.result.as_ref().is_err_and(|e| e.contains("withheld")), "{realtime:?}");
        assert!(runs.iter().filter(|r| r.path != realtime.path).all(|r| r.result.is_ok()), "{runs:?}");
    }
    assert_eq!(value(&mut g, "SROrder"), 0.0, "Realtime's file never ran");
    assert_eq!(value(&mut g, "SRLoads"), 3.0, "Modern Minimap's own file ran each time");
    assert_eq!(value(&mut g, "SRNew"), 3.0, "an unrelated file ran each time");

    // Without the withheld override (no Realtime UIO line), the file runs as before.
    let mut g = game(&f);
    ui_loading::load(&mut g, Box::new(hud(false)), [HUD.into()]);
    assert!(!ui_loading::realtime_pip_boy_map_withheld(&g.ui_tree));
    let runs = g.run_script_runner(Moment::NewGame);
    assert!(runs.iter().all(|r| r.result.is_ok()), "{runs:?}");
    assert_eq!(value(&mut g, "SROrder"), 1.0);

    set_roots(Roots::default());
    std::fs::remove_dir_all(base).unwrap();
}
