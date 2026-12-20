//! Prefix-order contract for #3705, using synthetic Script Runner files.

use super::*;

#[test]
fn folder_prefix_order_at_new_game_and_load() {
    use fnv_game::mod_files::{set_roots, Roots};

    let _guard = ROOTS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let base = fresh_temp_dir("ln-order");
    let scripts = base.join("NVSE/Plugins/Scripts");
    std::fs::create_dir_all(scripts.join("optional")).unwrap();
    let write = |name: &str, src: &str| std::fs::write(scripts.join(name), src).unwrap();
    write("gr_first.txt", r#"set SRRegistered to 1
set SRRegistered to SRRegistered * 10 + RegisterSRScript "optional\gr_missing.txt"
set SRRegistered to SRRegistered * 10 + RegisterSRScript "optional\zz_present.txt"
set SROrder to SROrder * 10 + 1
"#);
    for (file, digit) in [
        ("ln_b.txt", 3), ("LN_a.txt", 2),
        ("gn_b.txt", 5), ("GN_a.txt", 4),
        ("gl_b.txt", 7), ("GL_a.txt", 6),
        ("gx_exit.txt", 8), ("zz_ignored.txt", 9), ("optional/zz_present.txt", 9),
    ] {
        write(file, &format!("set SROrder to SROrder * 10 + {digit}\n"));
    }
    set_roots(Roots { read: vec![base.clone()], ..Roots::default() });
    let f = fixture();
    for (moment, expected, after_exit) in [
        (Moment::NewGame, 12_345.0, 123_458.0),
        (Moment::Load, 12_367.0, 123_678.0),
    ] {
        let mut g = game(&f);
        for phase in [Moment::Restart, moment] {
            let runs = g.run_script_runner(phase);
            assert!(runs.iter().all(|r| r.result.is_ok()), "{runs:?}");
        }
        assert_eq!(value(&mut g, "SRRegistered"), 100.0, "missing and unknown prefix both return zero");
        assert_eq!(value(&mut g, "SROrder"), expected);
        let exit = g.run_exit_scripts();
        assert_eq!(exit.len(), 1);
        assert_eq!(exit[0].result, Ok(()));
        assert_eq!(value(&mut g, "SROrder"), after_exit);
    }
    set_roots(Roots::default());
    std::fs::remove_dir_all(base).unwrap();
}
