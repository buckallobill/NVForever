//! An authored headless session for the wrapper's save scheduling test.
use super::*;
use crate::codemods::{self, Launch, Saved, Session};
use std::sync::LazyLock;

pub fn insert_codemod_save_fixture(app: &mut App, launch: &Launch) {
    static LO: LazyLock<fnv_esm::LoadOrder<'static>> =
        LazyLock::new(|| fnv_esm::LoadOrder::new(&[]).unwrap());
    static SCHEMA: LazyLock<fnv_esm::Schema> = LazyLock::new(|| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv");
        fnv_esm::Schema::load_dir(root).unwrap()
    });
    static INDEX: LazyLock<fnv_world::WorldIndex> = LazyLock::new(fnv_world::WorldIndex::default);

    let mut state = ScriptState::over_plugins(&[]);
    let rt = state.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(launch), Saved::default(), &mut rt.game);
    app.insert_resource(state)
        .insert_resource(SimState::new(&LO, &SCHEMA, &INDEX))
        .insert_resource(PlayWorld(crate::PlayData {
            lo: &LO,
            schema: &SCHEMA,
            index: &INDEX,
            world: 0,
            interior: None,
            eye: [0.0; 3],
            heading_deg: 0.0,
            pitch_deg: 0.0,
            auto_walk: 0.0,
            start_at_cell_spot: false,
            packages: false,
        }))
        .insert_resource(State::new(crate::PlayState::Playing))
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<crate::bindings::Bindings>()
        .init_resource::<crate::loading::Loading>()
        .init_resource::<crate::menu::ActiveMenu>()
        .init_resource::<crate::pause::Paused>()
        .configure_sets(Update, PlaySet::Ui.before(PlaySet::Sync));
    codemods::schedule_frame_begin(app);
}
