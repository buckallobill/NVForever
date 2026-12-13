//! The Settings rail's package-driven tab. Its rows belong to codemods.ini.

use super::*;
use crate::codemods::{self, config_value_text, Launch};
use fnv_codemod::{ConfigKey, ConfigValue};

pub(super) use crate::settings_view::CODE_MODS_TAB as TAB;
pub(super) const SCOPE: SettingsScope = SettingsScope::Tab(TAB);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Panel {
    selected: usize,
    first: usize,
    modal: Option<Modal>,
    status: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Modal {
    Permission {
        id: String,
        permissions: String,
        confirm: bool,
    },
    Edit {
        id: String,
        key: String,
        value: String,
        confirm: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    id: String,
    key: Option<String>,
    label: String,
    detail: String,
    value: String,
    kind: Kind,
    available: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Package { enabled: bool },
    Bool,
    Text,
    Int,
    Float,
}

fn row_kind(key: &ConfigKey) -> (Kind, &'static str) {
    match key.default {
        ConfigValue::Bool(_) => (Kind::Bool, "Boolean"),
        ConfigValue::Text(_) => (Kind::Text, "Text"),
        ConfigValue::Int(_) => (Kind::Int, "Integer"),
        ConfigValue::Float(_) => (Kind::Float, "Decimal"),
    }
}

pub(super) fn rows(launch: &Launch) -> Vec<Row> {
    let mut rows = Vec::new();
    for (id, package) in launch.packages() {
        let enabled = launch.enabled(id);
        let permissions = codemods::permissions(package);
        let authors = package.manifest.authors.join(", ");
        let shown_permissions = if permissions.is_empty() {
            tr("None")
        } else {
            &permissions
        };
        let mut detail = fnv_util::words::trf(
            "Author: {author}. Permissions: {permissions}.",
            &[("author", &authors), ("permissions", &shown_permissions)],
        );
        if let Some(reason) = launch.disabled_reason(id) {
            detail.push_str(&format!(" {reason}"));
        }
        rows.push(Row {
            id: id.into(),
            key: None,
            label: format!("{id} {}", package.manifest.version),
            detail,
            value: tr(if enabled { "On" } else { "Off" }).into(),
            kind: Kind::Package { enabled },
            available: launch.can_toggle(id),
        });
        if enabled {
            for (key, setting) in launch
                .schema(id)
                .into_iter()
                .flat_map(|schema| &schema.keys)
            {
                let (kind, name) = row_kind(setting);
                let mut detail = tr(name).to_owned();
                if let Some(min) = &setting.min {
                    detail.push_str(&format!("  {} {}", tr("Minimum"), config_value_text(min)));
                }
                if let Some(max) = &setting.max {
                    detail.push_str(&format!("  {} {}", tr("Maximum"), config_value_text(max)));
                }
                if let Some(description) = &setting.description {
                    detail.push_str(" · ");
                    detail.push_str(description);
                }
                rows.push(Row {
                    id: id.into(),
                    key: Some(key.clone()),
                    label: key.clone(),
                    detail,
                    value: launch.configurable_value(id, key, setting),
                    kind,
                    available: launch.can_configure(id),
                });
            }
        }
    }
    rows
}

impl Panel {
    pub(super) fn editing(&self) -> bool {
        matches!(self.modal, Some(Modal::Edit { .. }))
    }

    fn select(&mut self, index: usize, len: usize, lines: usize) {
        self.selected = index.min(len.saturating_sub(1));
        self.first = crate::menu::model::keep_in_view(self.first, self.selected, len, lines.max(1));
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn input(
        &mut self,
        launch: &Launch,
        focus: SettingsFocus,
        lines: usize,
        pressed: &Pressed,
        clicked: Option<PauseButton>,
        typed: &[SearchKey],
        wheel: i32,
        commands: &mut Commands,
    ) -> bool {
        if self.modal.is_some() {
            self.modal_input(pressed, clicked, typed, commands);
            return true;
        }
        if focus != SettingsFocus::Rows {
            return false;
        }
        let step = match clicked {
            Some(PauseButton::CodeModsMove(step)) => step * lines as i32,
            _ if pressed.just(KeyCode::PageUp) => -(lines as i32),
            _ if pressed.just(KeyCode::PageDown) => lines as i32,
            _ if pressed.just(KeyCode::ArrowUp) => -1,
            _ if pressed.just(KeyCode::ArrowDown) => 1,
            _ => wheel,
        };
        let take = pressed.any([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]);
        let clicked_row = match clicked {
            Some(PauseButton::CodeModsRow(index)) => Some(index),
            _ => None,
        };
        if clicked_row.is_none() && step == 0 && (!take || clicked.is_some()) {
            return false;
        }
        let rows = rows(launch);
        let index =
            clicked_row.unwrap_or_else(|| self.selected.saturating_add_signed(step as isize));
        self.select(index, rows.len(), lines);
        if let Some(row) = rows
            .get(self.selected)
            .filter(|row| step == 0 && row.available)
        {
            self.status = None;
            self.activate(launch, row, commands);
        }
        true
    }

    fn activate(&mut self, launch: &Launch, row: &Row, commands: &mut Commands) {
        let id = row.id.clone();
        match row.kind {
            Kind::Package { enabled: false } => {
                let permissions = launch
                    .packages()
                    .find(|(name, _)| *name == id)
                    .map_or_else(String::new, |(_, package)| codemods::permissions(package));
                self.modal = Some(Modal::Permission {
                    id,
                    permissions,
                    confirm: false,
                });
            }
            Kind::Package { enabled: true } => queue_enable(commands, id, None),
            Kind::Bool => {
                queue_config(
                    commands,
                    id,
                    row.key.clone().unwrap(),
                    (row.value != "true").to_string(),
                );
            }
            Kind::Text | Kind::Int | Kind::Float => {
                self.modal = Some(Modal::Edit {
                    id,
                    key: row.key.clone().unwrap(),
                    value: row.value.clone(),
                    confirm: true,
                });
            }
        }
    }

    fn modal_input(
        &mut self,
        pressed: &Pressed,
        clicked: Option<PauseButton>,
        typed: &[SearchKey],
        commands: &mut Commands,
    ) {
        let Some(mut modal) = self.modal.take() else {
            return;
        };
        let confirm = match &mut modal {
            Modal::Permission { confirm, .. } => confirm,
            Modal::Edit { value, confirm, .. } => {
                for key in typed {
                    match key {
                        SearchKey::Text(text) if value.len() + text.len() <= 4096 => {
                            value.push_str(text)
                        }
                        SearchKey::Backspace => {
                            value.pop();
                        }
                        _ => {}
                    }
                }
                confirm
            }
        };
        let answer = match clicked {
            Some(PauseButton::CodeModsAnswer(answer)) => Some(answer),
            _ if pressed.just(KeyCode::Escape) => Some(false),
            _ if pressed.any([KeyCode::Enter, KeyCode::NumpadEnter]) => Some(*confirm),
            _ if pressed.any([KeyCode::Tab, KeyCode::ArrowLeft, KeyCode::ArrowRight]) => {
                *confirm = !*confirm;
                None
            }
            _ => None,
        };
        match (answer, modal) {
            (None, modal) => self.modal = Some(modal),
            (Some(false), _) => {}
            (
                Some(true),
                Modal::Permission {
                    id, permissions, ..
                },
            ) => queue_enable(commands, id, Some(permissions)),
            (Some(true), Modal::Edit { id, key, value, .. }) => {
                queue_config(commands, id, key, value)
            }
        }
    }
}

fn queue_enable(commands: &mut Commands, id: String, approved: Option<String>) {
    commands.queue(move |world: &mut World| {
        let result = world
            .resource_mut::<Launch>()
            .set_enabled(&id, approved.as_deref());
        let applied = result.is_ok() && codemods::sync_live_session(world);
        let message = if applied {
            "Code mod selection applied."
        } else {
            "Code mod selection applies on the next game load or new game."
        };
        report(world, result, message);
    });
}

fn queue_config(commands: &mut Commands, id: String, key: String, value: String) {
    commands.queue(move |world: &mut World| {
        let result = codemods::change_config(world, &id, &key, &value);
        report(world, result, "Code mod setting saved.");
    });
}

fn report(world: &mut World, result: std::io::Result<()>, success: &'static str) {
    let status = match result {
        Ok(()) => success,
        Err(error) => {
            warn!("codemod[settings]: {error}");
            "Could not save the code mod change. Check the setting's type and bounds."
        }
    };
    world.resource_mut::<PauseView>().code_mods.status = Some(status);
}

pub(super) fn draw(
    root: &mut ChildSpawnerCommands,
    d: &Drawn,
    look: &PauseLook,
    lb: ListBox,
    panel: &Panel,
    rows: &[Row],
) {
    let f = &look.faces;
    let lines = d.lines.max(1);
    let first = panel.first.min(rows.len().saturating_sub(lines));
    let mut note_top = OPTIONS_TOP;
    for (i, row) in rows.iter().enumerate().skip(first).take(lines) {
        let selected = d.focus == SettingsFocus::Rows && panel.selected == i;
        let value = match row.kind {
            Kind::Bool => tr(if row.value == "true" { "On" } else { "Off" }),
            _ => &row.value,
        };
        let value_room = (lb.width * 0.36).max(1.0);
        let value = fit_text(|t| f.entry.font.width(t), value, value_room);
        let label = fit_text(
            |t| f.entry.font.width(t),
            &row.label,
            lb.width - value_room - 32.0,
        );
        let shade = color(if row.available {
            Shade::Bright
        } else {
            Shade::Dim
        });
        let node = boxed(
            from_middle(lb.left, note_top, lb.width, OPTION_ROW),
            selected,
        );
        root.spawn((Button, PauseButton::CodeModsRow(i), node))
            .with_children(|r| {
                sm_text(r, &f.entry, &label, 10.0, BASE, shade);
                sm_text(
                    r,
                    &f.entry,
                    &value,
                    lb.width - 10.0 - f.entry.font.width(&value),
                    BASE,
                    shade,
                );
            });
        note_top += OPTION_ROW;
    }
    if rows.len() > lines {
        for (label, step, x) in [
            ("<", -1, lb.left),
            (">", 1, lb.left + lb.width - OPTION_ROW),
        ] {
            root.spawn((
                Button,
                PauseButton::CodeModsMove(step),
                boxed(from_middle(x, note_top, OPTION_ROW, OPTION_ROW), false),
            ))
            .with_children(|r| sm_text(r, &f.entry, label, 16.0, BASE, color(Shade::Bright)));
        }
        note_top += OPTION_ROW;
    }
    let mut note = rows
        .get(panel.selected)
        .map_or_else(String::new, |row| row.detail.clone());
    if let Some(status) = panel.status {
        note.push('\n');
        note.push_str(tr(status));
    }
    note_lines(root, f, &note, lb, note_top + 10.0);
    if let Some(modal) = &panel.modal {
        draw_modal(root, f, lb, modal);
    }
}

fn draw_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, modal: &Modal) {
    let (title, value, verb, confirm) = match modal {
        Modal::Permission {
            id,
            permissions,
            confirm,
        } => (
            fnv_util::words::trf("Allow permissions for {mod}?", &[("mod", id)]),
            if permissions.is_empty() {
                tr("None").to_owned()
            } else {
                permissions.clone()
            },
            tr("Enable code mod"),
            *confirm,
        ),
        Modal::Edit {
            key,
            value,
            confirm,
            ..
        } => (key.clone(), format!("{value}|"), tr("Save"), *confirm),
    };
    let width = lb.width.min(640.0);
    let left = lb.left + (lb.width - width) / 2.0;
    let height = 260.0;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    root.spawn((
        crate::interface::over_spread_view(full(), crate::interface::MIDDLE, true),
        BackgroundColor(Color::BLACK.with_alpha(0.6)),
        Button,
        GlobalZIndex(112),
    ));
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BorderColor::all(border),
        BackgroundColor(Color::BLACK),
        GlobalZIndex(113),
    ))
    .with_children(|b| {
        let title = fit_text(|t| f.entry.font.width(t), &title, width - 32.0);
        sm_text(b, &f.entry, &title, 16.0, 40.0, color(Shade::Bright));
        for (i, line) in note_wrapped(&f.small.font, &value, width - 32.0)
            .into_iter()
            .take(5)
            .enumerate()
        {
            crate::interface::set_line(
                b,
                &f.small,
                &line,
                16.0,
                78.0 + NOTE_STEP * i as f32,
                color(Shade::Bright),
            );
        }
        let bw = (width - 48.0) / 2.0;
        for (text, answer, x) in [(verb, true, 16.0), (tr("Cancel"), false, width - bw - 16.0)] {
            b.spawn((
                Button,
                PauseButton::CodeModsAnswer(answer),
                boxed(at(x, height - ITEM - 12.0, bw, ITEM), confirm == answer),
            ))
            .with_children(|r| {
                sm_text(
                    r,
                    &f.entry,
                    &fit_text(|t| f.entry.font.width(t), text, bw - 20.0),
                    10.0,
                    BASE,
                    color(Shade::Bright),
                )
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemods::m3b_tests::{discover, installed};
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn pause_two_new_guests_record_callback_event_and_queued_order() {
        use crate::codemods::{self, m3b_tests::script_app, Saved, Session};
        use crate::script::ScriptState;
        use fnv_codemod::modifiers::TierKind;
        use fnv_game::code_mod::Event;
        use fnv_sim::FormId;
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        for (id, callback, loaded, cell) in [
            ("a-survivor", "8", "9", "1"),
            ("b-new", "2", "5", "4"),
            ("c-new", "3", "6", "7"),
        ] {
            let source = include_str!("../codemods/live_order.wat")
                .replace("__OPEN__", "0").replace("__CB__", callback)
                .replace("__EV__", loaded).replace("__CELL__", cell);
            installed(&home, id, &["events", "ui", "config", "save"], &wat::parse_str(source).unwrap());
        }
        let mut launch = discover(&home);
        launch.set_enabled("a-survivor", Some("config, events, save, ui")).unwrap();
        let mut script = ScriptState::over_no_plugins();
        let rt = script.rt.as_mut().unwrap();
        let globals = rt.game.ui_tree.globals();
        rt.game.ui_tree.set_trait(globals, "x", fnv_ui::Value::Num(0.0));
        rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
        let host = codemods::visual_host(&script).unwrap();
        let survivor = host.lock().unwrap().scope_owner("a-survivor", TierKind::Gameplay);
        assert!(survivor.is_some(), "{:?}", codemods::console_command(script.rt.as_mut().unwrap(), "codemods", &[]));
        let survivor = survivor.unwrap();
        let mut app = script_app(launch, script);
        app.init_resource::<PauseView>();
        let world = app.world_mut();
        // A previously saved selection and the second selection become one plan.
        world.resource_mut::<Launch>().set_enabled("b-new", Some("config, events, save, ui")).unwrap();
        world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.queue_code_mod_event(
            Event::Cell { cell: FormId(0x1234), attached: true }
        );
        let click = |world: &mut World, button| {
            world.run_system_once(move |mut view: ResMut<PauseView>, launch: Res<Launch>, mut commands: Commands| {
                let keys = ButtonInput::default();
                let pressed = Pressed { keys: &keys, extra: Vec::new() };
                assert!(view.code_mods.input(&launch, SettingsFocus::Rows, 6, &pressed, Some(button), &[], 0, &mut commands));
            }).unwrap();
        };
        click(world, PauseButton::CodeModsRow(2));
        click(world, PauseButton::CodeModsAnswer(true));
        let script = world.resource::<ScriptState>();
        assert_eq!(script.rt.as_ref().unwrap().game.ui_tree.get_float("globals()/x"), Some(2536.0));
        assert_eq!(host.lock().unwrap().scope_owner("a-survivor", TierKind::Gameplay), Some(survivor));
        world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            let mut script = world.resource_mut::<ScriptState>();
            crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| rt.game.run_code_mod_stage(None));
        });
        assert_eq!(world.resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree.get_float("globals()/x"), Some(2_536_147.0));
    }

    #[test]
    fn pause_toggle_preserves_other_guest_quest_and_initialized_trunk() {
        use crate::codemods::{self, m3b_tests::script_app, Saved, Session};
        use crate::script::ScriptState;
        use fnv_codemod::modifiers::TierKind;
        use fnv_codemod::owned_handles::HandleToken;
        use fnv_codemod::phase2c1::{Phase2c1Action, Phase2c1Command, Phase2c1Host, QuestSpec};
        use fnv_codemod::phase2d::{DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, VehicleSpec};
        use fnv_sim::FormId;

        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        for (id, open) in [("a-survivor", false), ("b-toggle", true)] {
            let wasm = wat::parse_str(include_str!("../codemods/live_shutdown.wat")
                .replace("__OPEN__", if open { "1" } else { "0" })).unwrap();
            let folder = installed(&home, id, &["ui", "events", "config", "save"], &wasm);
            std::fs::write(folder.join("config.toml"), "[count]\ntype='int'\ndefault=4\nmin=1\nmax=10\n").unwrap();
        }
        let quests = crate::codemod_p2c1::Phase2c1Bridge::new();
        let vehicles = crate::codemod_p2d::Phase2dBridge::new();
        let mut launch = discover(&home);
        launch.set_phase2c1_bridge(quests.clone());
        launch.set_phase2d_bridge(vehicles.clone());
        for id in ["a-survivor", "b-toggle"] {
            launch.set_enabled(id, Some("config, events, save, ui")).unwrap();
        }
        let mut script = ScriptState::over_no_plugins();
        let rt = script.rt.as_mut().unwrap();
        let globals = rt.game.ui_tree.globals();
        rt.game.ui_tree.set_trait(globals, "x", fnv_ui::Value::Num(1.0));
        rt.game.ui_tree.set_trait_str(globals, "string", "original");
        rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
        assert_eq!(rt.game.boxes.len(), 1);
        let host = codemods::visual_host(&script).unwrap();
        let owner = host.lock().unwrap().scope_owner("a-survivor", TierKind::Gameplay).unwrap();
        let quest = HandleToken::new(100).unwrap();
        quests.apply_actions(&[
            Phase2c1Action::Command(Phase2c1Command::RegisterQuest {
                owner: owner.clone(), token: quest,
                spec: QuestSpec { quest_key: "quest".into(), title: "Quest".into(), description: "Test".into(), priority: 50, active: true },
            }),
            Phase2c1Action::Command(Phase2c1Command::SetQuestStage {
                owner: owner.clone(), quest_key: "quest".into(), stage: 10, log_entry: None,
            }),
        ]);
        let vehicle = HandleToken::new(101).unwrap();
        vehicles.apply_actions(&[
            Phase2dAction::Command { owner: owner.clone(), command: Phase2dCommand::DefineVehicle {
                spec: VehicleSpec { vehicle_key: "buggy".into(), name: "Buggy".into(), asset: "assets/buggy.glb".into(),
                    drive_kind: DriveKind::Wheeled, mass: 900.0, half_extents: [42.0, 84.0, 14.0],
                    com_offset: [0.0; 3], wheels: vec![], seats: vec![], trunk_capacity: Some(250.0), tuning: None },
            }},
            Phase2dAction::Command { owner: owner.clone(), command: Phase2dCommand::SpawnVehicle {
                token: vehicle, vehicle_key: "buggy".into(), pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0],
            }},
            Phase2dAction::Command { owner: owner.clone(), command: Phase2dCommand::OpenVehicleTrunk { token: vehicle }},
        ]);
        let mut app = script_app(launch, script);
        app.init_resource::<PauseView>().init_resource::<crate::furniture::PlayerSeat>()
            .insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(State::new(crate::PlayState::Playing))
            .init_resource::<NextState<crate::PlayState>>().insert_resource(vehicles.clone());
        let world = app.world_mut();
        world.run_system_once(crate::codemod_p2d::post_physics_vehicles).unwrap();
        let trunk = vehicles.test_trunk_id(vehicle).unwrap();
        world.resource_mut::<crate::sim::SimState>().world.inventory_mut(FormId(trunk)).unwrap().add(FormId(0x1234), 7);
        let check_state = |world: &World| {
            assert_eq!(quests.quests_snapshot()[0].stage, 10);
            let section = vehicles.build_save_section(world.resource::<crate::sim::SimState>()).unwrap();
            assert_eq!(section.vehicles[0].trunk_items[0].item, 0x1234);
            assert_eq!(section.vehicles[0].trunk_items[0].count, 7);
            let host = codemods::visual_host(world.resource::<ScriptState>()).unwrap();
            assert_eq!(host.lock().unwrap().scope_owner("a-survivor", TierKind::Gameplay), Some(owner.clone()));
        };
        check_state(world);
        let click = |world: &mut World, button| {
            world.run_system_once(move |mut view: ResMut<PauseView>, launch: Res<Launch>, mut commands: Commands| {
                let keys = ButtonInput::default();
                let pressed = Pressed { keys: &keys, extra: Vec::new() };
                assert!(view.code_mods.input(&launch, SettingsFocus::Rows, 6, &pressed, Some(button), &[], 0, &mut commands));
            }).unwrap();
        };
        click(world, PauseButton::CodeModsRow(2));
        assert!(!world.resource::<Launch>().enabled("b-toggle"));
        check_state(world);
        {
            let script = world.resource::<ScriptState>();
            let rt = script.rt.as_ref().unwrap();
            assert!(rt.game.boxes.is_empty());
            let saved = rt.codemods.as_ref().unwrap().snapshot();
            assert_eq!(saved["b-toggle"].storage["shutdown-count"], [1]);
            assert!(!saved["a-survivor"].storage.contains_key("shutdown-count"));
        }
        click(world, PauseButton::CodeModsRow(2));
        click(world, PauseButton::CodeModsAnswer(true));
        assert!(world.resource::<Launch>().enabled("b-toggle"));
        check_state(world);
        let script = world.resource::<ScriptState>();
        let rt = script.rt.as_ref().unwrap();
        assert_eq!(rt.game.boxes.len(), 1);
        assert_eq!(rt.codemods.as_ref().unwrap().snapshot()["b-toggle"].storage["shutdown-count"], [1]);
    }

    #[test]
    fn code_mod_settings_permission_prompt_requires_acceptance_and_tracks_permission_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        let folder = installed(&home, "new-mod", &["ui"], &[]);
        let prefs = home.root.join("codemods.ini");
        let mut world = World::new();
        world.init_resource::<PauseView>();
        world.insert_resource(discover(&home));
        let click = |world: &mut World, button| {
            world
                .run_system_once(
                    move |mut view: ResMut<PauseView>,
                          launch: Res<Launch>,
                          mut commands: Commands| {
                        let keys = ButtonInput::default();
                        let pressed = Pressed {
                            keys: &keys,
                            extra: Vec::new(),
                        };
                        assert!(view.code_mods.input(
                            &launch,
                            SettingsFocus::Rows,
                            6,
                            &pressed,
                            Some(button),
                            &[],
                            0,
                            &mut commands
                        ));
                    },
                )
                .unwrap();
        };
        click(&mut world, PauseButton::CodeModsRow(0));
        assert!(matches!(&world.resource::<PauseView>().code_mods.modal,
            Some(Modal::Permission { id, permissions, confirm: false }) if id == "new-mod" && permissions == "ui"));
        assert!(!prefs.exists());
        assert!(!world.resource::<Launch>().enabled("new-mod"));
        click(&mut world, PauseButton::CodeModsAnswer(false));
        assert!(!prefs.exists());

        click(&mut world, PauseButton::CodeModsRow(0));
        click(&mut world, PauseButton::CodeModsAnswer(true));
        assert!(std::fs::read_to_string(&prefs)
            .unwrap()
            .contains("[CodeModPermissions]\nnew-mod=ui"));
        assert!(world.resource::<Launch>().enabled("new-mod"));
        assert!(discover(&home).enabled("new-mod"));

        let manifest = folder.join("codemod.toml");
        let text = std::fs::read_to_string(&manifest)
            .unwrap()
            .replace("[\"ui\"]", "[\"ui\", \"config\"]");
        std::fs::write(&manifest, text).unwrap();
        assert!(!discover(&home).enabled("new-mod"));

        click(&mut world, PauseButton::CodeModsRow(0));
        assert!(!world.resource::<Launch>().enabled("new-mod"));
    }

    #[test]
    fn no_code_mods_keeps_the_vanilla_settings_rail() {
        let mut layout = SettingsLayout::default();
        let layout = layout.refresh(&[]);
        let vanilla = crate::settings_view::rail(layout);
        assert_eq!(
            settings_rail(layout, false, SettingsScope::default()),
            vanilla
        );
        let with_mods = settings_rail(layout, true, SettingsScope::default());
        assert_eq!(with_mods.len(), vanilla.len() + 1);
        assert!(with_mods.contains(&RailItem::Tab(TAB)));
    }
}
