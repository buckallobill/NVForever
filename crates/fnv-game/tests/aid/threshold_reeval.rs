use super::*;
use fnv_script::vm::XVal;

#[test]
fn lowering_water_threshold_refreshes_dehydration_without_refreshing_rads() {
    let f = fixture();
    let mut g = game(&f);
    g.set_hardcore(true);
    let src = "Begin Function {}\nPlayer.SetAV RadiationRads 250\nPlayer.SetAV Dehydration 60\nSetHardcoreStageThreshold Water1 50\nSetFunctionValue (Player.IsSpellTarget Dehydration200)\nEnd\n";
    assert_eq!(g.run_query(src, Default::default()).unwrap(), XVal::Num(1.0));
    assert!(!g.extra[&P].spells.contains(&FormId(RADS200)));
    g.frames(1);
    assert!(g.extra[&P].spells.contains(&FormId(RADS200)));
}
