use super::*;

#[derive(Resource, Default)]
struct Probe {
    root: Option<Entity>,
    previous: Option<[Transform; 4]>,
    moved: [bool; 4],
    saw_motion: bool,
    restored: bool,
}

pub(super) fn install(app: &mut App) {
    if std::env::var("NVF_PLAY_TEST_CODEMOD_CAPE").is_ok_and(|value| value == "1") {
        app.init_resource::<Probe>()
            .add_systems(PostUpdate, sample.after(TransformSystems::Propagate));
    }
}

fn sample(
    mut probe: ResMut<Probe>,
    actors: Res<VisualActors>,
    models: (Res<ModelIndex>, Query<&ModelExtras>),
    skeletons: Query<&LiveSkeleton>,
    transforms: Query<&Transform>,
    control: Option<Res<PlayerControl>>,
    overrides: Res<BoneOverrides>,
) {
    if probe.restored {
        return;
    }
    let Some(&root) = actors.by_ref.get(&PLAYER) else {
        return;
    };
    let Ok(skeleton) = skeletons.get(root) else {
        return;
    };
    let (index, data) = models;
    let mut values = index
        .0
        .get(&PLAYER)
        .into_iter()
        .flatten()
        .filter_map(|&entity| data.get(entity).ok().map(|model| &model.data));
    if !values.any(|data| {
        data.float_data(None, "gravity") == Some(368.0)
            && data.float_data(None, "stiffness") == Some(0.75)
            && data.float_data(None, "damping") == Some(0.125)
            && data.string_data(None, "material") == Some("cloth")
            && data.int_data(None, "segments") == Some(4)
    }) {
        return;
    }
    let mut poses = [Transform::IDENTITY; 4];
    let mut base = poses;
    for (i, name) in ["Cape1", "Cape2", "Cape3", "Cape4"].into_iter().enumerate() {
        let Some(index) = skeleton.bone(name) else {
            return;
        };
        let Some(bone) = skeleton.get(index) else {
            return;
        };
        let Ok(&transform) = transforms.get(bone.entity) else {
            return;
        };
        if overrides.local_transform(root, index) != Some(bone.bind) {
            return;
        }
        base[i] = bone.bind;
        poses[i] = transform;
    }
    if probe.root != Some(root) {
        probe.root = Some(root);
        probe.previous = None;
        probe.moved = [false; 4];
    }
    let first_person = control.is_some_and(|control| !control.third_person_view());
    if first_person && probe.saw_motion && poses == base {
        info!("codemod cape smoke: four bones restored in first person");
        probe.restored = true;
    } else if !first_person && !probe.saw_motion {
        if let Some(previous) = probe.previous {
            for (i, &pose) in poses.iter().enumerate() {
                probe.moved[i] |= pose != previous[i] && pose != base[i];
            }
            if probe.moved == [true; 4] {
                info!(
                    "codemod cape smoke: four bones changed across frames using authored NIF data"
                );
                probe.saw_motion = true;
            }
        }
        probe.previous = Some(poses);
    }
}
