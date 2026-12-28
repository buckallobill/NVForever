//! Script Runner discovery is independent of UIO overrides. Synthetic files.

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
fn realtime_pip_boy_maps_file_runs_with_and_without_its_override() {
    use fnv_game::mod_files::{set_roots, Roots};

    assert_eq!(fnv_script::vm::plugin_version("Depth Resolve"), None);
    let _guard = ROOTS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let base = fresh_temp_dir("realtime-override");
    let scripts = base.join("NVSE/Plugins/Scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    let write = |name: &str, src: &str| std::fs::write(scripts.join(name), src).unwrap();
    // Another casing than the shipped `ln_RealtimePipBoyMap.txt`: names are any case.
    write(
        "LN_realtimepipboymap.txt",
        "set SROrder to SROrder + 1
SetOnControlDownEventHandler (begin function {int controlID}
    set SRSize to SRSize + controlID
end) 1 14
",
    );
    write("ln_ModernMinimap.txt", "set SRLoads to SRLoads + 1\r\n");
    write("ln_other.txt", "set SRNew to SRNew + 1\r\n");
    set_roots(Roots { read: vec![base.clone()], ..Roots::default() });
    let f = fixture();

    // The override applies and every matching file runs once per game load.
    let mut g = game(&f);
    ui_loading::load(&mut g, Box::new(hud(true)), [HUD.into()]);
    assert_eq!(g.ui_tree.get_float("HUDMainMenu/ModernMinimap/clipwindow"), Some(0.0));
    let runs = g.run_script_runner(Moment::NewGame);
    assert!(runs.iter().all(|r| r.result.is_ok()), "{runs:?}");

    // A new press delivers the registered ID once. A different control and a held
    // frame must not run the callback.
    for (mask, expected) in [(1 << 13, 0.0), (1 << 14, 14.0), (1 << 14, 14.0), (0, 14.0), (1 << 14, 28.0)] {
        g.input.event_controls = Some(mask);
        g.tick();
        assert_eq!(value(&mut g, "SRSize"), expected);
    }

    for _ in 0..2 {
        let runs = g.run_script_runner(Moment::Load);
        assert!(runs.iter().all(|r| r.result.is_ok()), "{runs:?}");
    }
    assert_eq!(value(&mut g, "SROrder"), 3.0);
    assert_eq!(value(&mut g, "SRLoads"), 3.0, "Modern Minimap's own file ran each time");
    assert_eq!(value(&mut g, "SRNew"), 3.0, "an unrelated file ran each time");

    // Without the override (no Realtime UIO line), the file runs as before.
    let mut g = game(&f);
    ui_loading::load(&mut g, Box::new(hud(false)), [HUD.into()]);
    assert_eq!(g.ui_tree.get_float("HUDMainMenu/ModernMinimap/clipwindow"), Some(1.0));
    let runs = g.run_script_runner(Moment::NewGame);
    assert!(runs.iter().all(|r| r.result.is_ok()), "{runs:?}");
    assert_eq!(value(&mut g, "SROrder"), 1.0);

    set_roots(Roots::default());
    std::fs::remove_dir_all(base).unwrap();
}
