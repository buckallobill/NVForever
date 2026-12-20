use super::*;
use fnv_game::cond::{Cmp, Condition, Operand, RunOn};

fn assert_rating(g: &mut Game, rating: u8) {
    assert_eq!(num(g, "Player.GetArmorRatingUpperBody"), f64::from(rating));
    assert_condition_rating(g, Some(FormId::PLAYER_REF), rating);
}

fn assert_condition_rating(g: &mut Game, receiver: Option<FormId>, rating: u8) {
    for value in 0..=2 {
        let ctda = Condition {
            cmp: Cmp::Eq,
            or: false,
            run_on: RunOn::Subject,
            function: 274,
            params: Vec::new(),
            rhs: Operand::Value(f64::from(value)),
        };
        assert_eq!(g.conditions_pass(&[ctda], receiver, None, "upper-body armour"), value == rating);
    }
}

#[test]
fn upper_body_rating_agrees_between_scripts_and_conditions() {
    let f = fixture();
    let mut g = game(&f);
    assert_rating(&mut g, 0);
    q(&mut g, "Player.AddItem TestHat 1\nPlayer.EquipItem TestHat");
    assert_rating(&mut g, 0);

    q(&mut g, "Player.AddItem TestArmorA 1\nPlayer.EquipItem TestArmorA");
    assert_rating(&mut g, 1);
    q(&mut g, "SetArmorClass TestArmorA 2");
    assert_rating(&mut g, 2);
    q(&mut g, "SetArmorClass TestArmorA 3");
    assert_rating(&mut g, 2);
}

#[test]
fn upper_body_rating_requires_an_actor_receiver_in_both_dispatch_paths() {
    use fnv_game::functions::Ctx;
    use fnv_game::trace::EventKind;
    use fnv_script::vm::Value;

    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "TestContainerRef.AddItem TestArmorA 1\nTestContainerRef.EquipItem TestArmorA");
    assert!(g.world.get(CONTAINER_REF).unwrap().inventory.as_ref().unwrap().equipped().contains(&FormId(ARMOR_A)));
    assert_eq!(num(&mut g, "TestContainerRef.GetArmorRatingUpperBody"), 0.0);
    assert_condition_rating(&mut g, Some(CONTAINER_REF), 0);

    q(&mut g, "Player.AddItem TestArmorA 1\nPlayer.EquipItem TestArmorA");
    assert_rating(&mut g, 1);
    for receiver in [None, Some(FormId(0)), Some(FormId(0xFFF))] {
        let calls_before = g.events.len();
        let ctx = Ctx {
            unit: "upper-body armour receiver control".into(),
            opcode: 0x1112,
            on: receiver,
            self_ref: receiver.map(|_| FormId::PLAYER_REF),
            action_ref: None,
            quest: None,
            inst: None,
            in_condition: false,
        };
        assert_eq!(g.call_function(&ctx, &[]), Value::Num(0.0));
        assert_condition_rating(&mut g, receiver, 0);
        assert!(!g.events[calls_before..].iter().any(|e| matches!(e.kind, EventKind::CallFailed { .. })));
    }
}

#[test]
fn upper_body_rating_accepts_equipped_leveled_actor_in_both_dispatch_paths() {
    let f = fixture();
    let mut g = game(&f);
    g.player_entered(Some(FormId(CELL_UNVISITED)));
    assert_eq!(g.world.get(LEVELED_NPC_REF).unwrap().base, FormId(NPC_LIST));

    q(&mut g, "TestLeveledNpcRef.EquipItem TestArmorA");
    assert!(g.world.get(LEVELED_NPC_REF).unwrap().inventory.as_ref().unwrap().equipped().contains(&FormId(ARMOR_A)));
    assert_eq!(num(&mut g, "TestLeveledNpcRef.GetArmorRatingUpperBody"), 1.0);
    assert_condition_rating(&mut g, Some(LEVELED_NPC_REF), 1);
}
