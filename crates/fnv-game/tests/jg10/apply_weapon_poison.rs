use super::{fixture, game, n, q, ALCH};
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

#[test]
fn only_poison_ingestibles_apply_and_only_null_or_omitted_poison_clears() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "GetIsPoison TestPoison"), 1.0);
    assert_eq!(n(&mut g, "GetIsPoison TestStimpak"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.ApplyWeaponPoison TestPoison"), 0.0);

    q(&mut g, "PlayerREF.AddItem TestBlade 1 1\nPlayerREF.EquipItem TestBlade 0 1");
    assert_eq!(n(&mut g, "PlayerREF.ApplyWeaponPoison TestPoison"), 1.0);
    for arg in ["TestStimpak", "TestCap", "(-1)"] {
        assert_eq!(n(&mut g, &format!("PlayerREF.ApplyWeaponPoison {arg}")), 0.0);
        assert_eq!(n(&mut g, "PlayerREF.GetEquippedWeaponPoison"), f64::from(ALCH));
    }

    assert_eq!(n(&mut g, "PlayerREF.ApplyWeaponPoison 0"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetEquippedWeaponPoison"), 0.0);
    assert_eq!(
        q(
            &mut g,
            "ref blade\nlet blade := PlayerREF.GetFirstRefForItem TestBlade\nSetFunctionValue (blade.ApplyWeaponPoison TestPoison)"
        ),
        XVal::Num(1.0)
    );
    assert_eq!(n(&mut g, "PlayerREF.GetEquippedWeaponPoison"), f64::from(ALCH));
    assert_eq!(n(&mut g, "PlayerREF.ApplyWeaponPoison"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetEquippedWeaponPoison"), 0.0);
}

#[test]
fn invalid_receivers_return_zero_without_using_the_calling_reference() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "PlayerREF.AddItem TestBlade 1 1\nPlayerREF.EquipItem TestBlade 0 1");
    assert_eq!(n(&mut g, "ApplyWeaponPoison TestPoison"), 0.0);
    assert_eq!(n(&mut g, "TestCap.ApplyWeaponPoison TestPoison"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.GetEquippedWeaponPoison"), 0.0);
}

#[test]
fn empty_receiver_raises_no_reference_before_evaluating_arguments() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "GetGlobalTimeMultiplier"), 1.0);
    let ctx = RunCtx { self_ref: Some(FormId::PLAYER_REF), ..RunCtx::default() };
    let error = g.run_query(
        concat!(
            "Begin Function {}\n",
            "ref empty\n",
            "SetFunctionValue (empty.ApplyWeaponPoison (SetGlobalTimeMultiplier 2))\n",
            "End\n",
        ),
        ctx,
    ).unwrap_err();
    assert!(error.contains("applyweaponpoison called on no reference"), "{error}");
    assert_eq!(n(&mut g, "GetGlobalTimeMultiplier"), 1.0);
}
