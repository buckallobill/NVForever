//! Equipped weapon transform names through the real player mirror [design, #5524].
use super::*;
use nvf_assets::model::ModelNode;

const PLAYER: FormId = FormId::PLAYER_REF;
const FIRST: ModelView = ModelView::FirstPerson;
const THIRD: ModelView = ModelView::ThirdPerson;

fn model_node(name: &str, parent: Option<usize>, transform: Transform) -> ModelNode {
    ModelNode {
        name: Some(name.into()),
        parent,
        local: transform.compute_affine(),
        billboard: None,
        addon: None,
        damage_stages: None,
    }
}

fn transform_query(app: &mut App, function: &str, name: &str, selector: f64) -> Option<Vec<f64>> {
    let args = [XVal::Str(name.into()), XVal::Num(0.0), XVal::Num(selector)];
    let XVal::Array(id) = call(app, function, &args) else { panic!("expected an array from {function}") };
    app.world().resource::<TestGame>().0.ext.array(id)
        .map(|array| array.entries.iter().map(|(_, value)| value.num().expect("numeric transform component")).collect())
}

#[test]
fn authored_weapon_nodes_keep_order_view_and_instance_across_edits_and_swap() {
    let (mut app, _files, _third, first) = naming_fixture();
    let mount = first.1.nodes[1];
    let holder = app.world_mut().spawn((Transform::IDENTITY, ChildOf(mount))).id();
    let aimed = Transform::from_xyz(2.0, 3.0, 4.0).with_rotation(Quat::from_rotation_z(0.5));
    let nodes = [
        model_node("WeaponRoot", None, Transform::IDENTITY),
        model_node("##OwnedMover", Some(0), aimed),
        model_node("##OwnedMover", Some(0), Transform::from_xyz(7.0, 0.0, 0.0)),
    ];
    let entities = crate::player_body::spawn_weapon_nodes(&mut app.world_mut().commands(), holder, &nodes);
    app.world_mut().flush();
    app.update();

    let node = published(&mut app, PLAYER, FIRST, "##OwnedMover").unwrap();
    assert_eq!(node.name, "##OwnedMover");
    assert_eq!(node.translation, [2.0, 3.0, 4.0]);
    assert_eq!(app.world().get::<ChildOf>(entities[1]).unwrap().parent(), entities[0]);
    assert!(published(&mut app, PLAYER, THIRD, "##OwnedMover").is_none());
    assert_eq!(transform_query(&mut app, "getnifblocktranslation", "##OwnedMover", 2.0), Some(vec![2.0, 3.0, 4.0]));
    assert_eq!(transform_query(&mut app, "getnifblocktranslation", "##OwnedMover", 1.0), None);
    let rotation = transform_query(&mut app, "getnifblockrotation", "##OwnedMover", 2.0).unwrap();
    assert_eq!(rotation, node.rotation.map(f64::from));
    assert!((rotation[2].abs() - 0.5f64.to_degrees()).abs() < 1e-3);

    let args = [XVal::Str("##OwnedMover".into()), XVal::Str("RenamedMover".into()), XVal::Num(2.0)];
    assert_eq!(call(&mut app, "renamenifblock", &args), XVal::Num(1.0));
    app.update();
    app.update();
    assert_eq!(app.world().get::<Name>(entities[1]).unwrap().as_str(), "RenamedMover");
    assert_eq!(published(&mut app, PLAYER, FIRST, "RenamedMover").unwrap().translation, [2.0, 3.0, 4.0]);
    assert_eq!(published(&mut app, PLAYER, FIRST, "##OwnedMover").unwrap().translation, [7.0, 0.0, 0.0]);

    app.world_mut().entity_mut(holder).despawn();
    let replacement = app.world_mut().spawn((Transform::IDENTITY, ChildOf(mount))).id();
    let replacement_nodes = [model_node("ReplacementSight", None, Transform::IDENTITY)];
    crate::player_body::spawn_weapon_nodes(&mut app.world_mut().commands(), replacement, &replacement_nodes);
    app.world_mut().flush();
    app.update();
    assert!(app.world().get_entity(entities[1]).is_err());
    assert!(published(&mut app, PLAYER, FIRST, "RenamedMover").is_none());
    assert!(published(&mut app, PLAYER, FIRST, "##OwnedMover").is_none());
    assert!(published(&mut app, PLAYER, FIRST, "ReplacementSight").is_some());
    assert!(published(&mut app, PLAYER, THIRD, "ReplacementSight").is_none());
    app.world_mut().entity_mut(replacement).despawn();
    app.update();
    assert!(published(&mut app, PLAYER, FIRST, "ReplacementSight").is_none());
    assert!(published(&mut app, PLAYER, THIRD, "SharedBone").is_some());
}
