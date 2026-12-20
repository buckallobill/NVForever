use super::{fixture, game, n, q};
use fnv_game::{game::Game, tweaks::Tweaks};

fn assert_queries(g: &mut Game<'_>, key: &str, section: &str) {
    for command in ["StewieGetValue", "StewVal"] {
        let query = |g: &mut Game<'_>, input: &str| {
            q(g, &format!("SetFunctionValue ({command} \"{input}\")"))
        };
        assert_eq!(query(g, &format!("{key}:{section}")), n(1.0));
        assert_eq!(
            query(g, &format!("{key}:{section}").to_ascii_lowercase()),
            n(1.0)
        );
        for input in [
            key.to_string(),
            format!(" {key}"),
            format!("{key} "),
            format!(" {key}:{section}"),
            format!("{key} :{section}"),
            format!("{key}: {section}"),
            format!("{key}:{section} "),
            format!(" {key} : {section} "),
        ] {
            let result = query(g, &input);
            assert_eq!(result, n(0.0), "{command} {input:?}");
        }
    }
}

#[test]
fn layered_ini_rejects_padding_on_either_side_of_the_colon() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.mod_files.write_bytes(
        "NVSE/Plugins/nvse_stewie_tweaks.ini",
        b"[Tweaks]\nbNoCasinoBans=1\n",
    ));

    assert_queries(&mut g, "bNoCasinoBans", "Tweaks");
}

#[test]
fn bound_stat_and_inventory_settings_follow_the_same_whitespace_rules() {
    let f = fixture();
    let mut g = game(&f);
    g.bind_stewie_stat_settings(&Tweaks {
        crit_ignores_fire_rate: true,
        hardcore_ammo_weight: true,
        ..Tweaks::default()
    });

    assert_queries(&mut g, "bCritChanceIgnoresFireRate", "Tweaks");
    assert_queries(&mut g, "bAmmoWeight", "Hardcore Tweaks");
}
