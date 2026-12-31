//! Saving as a code mod rules it (`fnv_game::save_rules`; docs/codemods/api-0.4.md, "Save
//! rules"). With no rule set none of this does anything.
//!
//! - **Blocked**: the saves the player, the game or a script asks for are refused, with the
//!   mod's words for those asked by hand. What another player's save asks of this game
//!   (`crate::coop_progress`), a guest's save as it leaves ([`LeaveSave`]) and a bug report's
//!   save outside the saves folder are made as ever.
//! - **The mod's own save** (`SaveGameNow`): a new numbered save as soon as saving is allowed.
//! - **An exit save**: made and read back before the game goes to the main menu or quits,
//!   however the player leaves. Should it fail, the game stays and says why; leaving again
//!   within [`AGAIN`] goes without it. A closed window cannot be held: the log says so.
//!   A guest in another player's world has its leaving autosave instead.
//! - **Used up** (`fnv_save::exit_save`): once the game loaded from it has run [`SETTLED`]
//!   under the same mod's rules, its backup is made and the file removed. Until the game is
//!   saved, or another save is back in its place, a game that ends gives it back at the next
//!   start. A death gives it back at once where the game has no other save to go back to; a
//!   player who is down in co-op is not dead.
//!
//! Log: `exit save: ...`.

use super::{ScriptState, LeaveSave, LoadRequest, SaveConfig, SaveKind, SaveQueue, SaveRequest, SaveWrites, SoloBase};
use crate::pause::MainMenuRequest;
use bevy::ecs::message::MessageCursor;
use bevy::prelude::*;
use fnv_game::save_rules::ExitState;
use fnv_util::words::{tr, trf};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Seconds of play after a load before its exit save is used up [design: long enough for the
/// mods to be up and the first frames drawn, too short to gain anything].
const SETTLED: f32 = 3.0;

/// How long after a failed exit save leaving again goes without one [design].
const AGAIN: Duration = Duration::from_secs(20);

/// The exit save of this run.
#[derive(Resource, Default)]
pub(crate) struct ExitSaves {
    /// The mod's own save, waiting until saving is allowed.
    asked: bool,
    /// The game was left, and its screen is covered for what comes next: it is not saved again
    /// as it ends. Until the cover goes because the game stays after all.
    left: bool,
    failed: Option<Instant>,
    /// The exit save this game was loaded from, whose it is, and the seconds played since.
    loaded: Option<(PathBuf, String, f32)>,
    in_play: Option<fnv_save::exit_save::InPlay>,
    /// The file name of the last save of this game that is no exit save.
    other: Option<String>,
}

/// The exit saves of a crashed game are put back before anything lists the saves.
pub(super) fn restore(cfg: Option<&SaveConfig>) {
    let Some(dir) = cfg.and_then(|c| c.dir.as_deref()) else { return };
    // This program may be the one that loads what the last was left for (`handoff`).
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let loading = |file: &str| args.iter().any(|a| a.file_name().is_some_and(|n| n == file) || a.as_os_str() == file.trim_end_matches(".nvfsave"));
    for r in fnv_save::exit_save::restore_interrupted(dir, loading) {
        match r {
            Ok(p) => info!("exit save: {} is back: the game that used it up ended without another save", p.display()),
            Err(e) => warn!("exit save: a used one cannot be put back: {e}"),
        }
    }
}

fn rules<R>(world: &World, f: impl FnOnce(&fnv_game::save_rules::SaveRulesState) -> R) -> Option<R> {
    Some(f(&world.get_resource::<ScriptState>()?.rt.as_ref()?.game.gaps.save_rules))
}

fn tell_mods(world: &mut World, state: ExitState) {
    if let Some(rt) = world.get_resource_mut::<ScriptState>().and_then(|s| s.into_inner().rt.as_mut()) {
        rt.game.gaps.save_rules.exit_state = state;
    }
}

/// Whether a blocked request is made all the same (module notes).
fn passes(world: &World, r: &SaveRequest) -> bool {
    // Player 2's character is made from a save; asked only where there is none.
    if r.kind == SaveKind::Auto && r.name == "Split screen" {
        return true;
    }
    let cfg = world.resource::<SaveConfig>();
    let Ok(path) = cfg.path_of(match r.kind {
        SaveKind::Manual => &r.name,
        SaveKind::Quick => fnv_save::QUICK_NAME,
        SaveKind::Auto => fnv_save::AUTO_NAME,
        SaveKind::System => fnv_save::SYSTEM_NAME,
    }) else {
        return false;
    };
    let elsewhere = r.kind == SaveKind::Manual && path.is_absolute() && path.parent() != cfg.dir.as_deref();
    elsewhere || world.get_resource::<crate::coop_progress::CoopProgress>().is_some_and(|p| p.saves.follows(&path))
}

/// Before the saves asked for are made: those a mod's rules refuse are taken out, and the
/// mod's own goes in.
pub(super) fn apply_rules(world: &mut World) {
    let Some(blocked) = rules(world, |r| r.blocked().map(str::to_string)) else { return };
    if let Some(text) = blocked {
        let all = std::mem::take(&mut world.resource_mut::<SaveQueue>().0);
        let (kept, refused): (Vec<_>, Vec<_>) = all.into_iter().partition(|r| passes(world, r));
        world.resource_mut::<SaveQueue>().0 = kept;
        for r in refused {
            if matches!(r.kind, SaveKind::Auto | SaveKind::System) {
                info!("save: {:?} not made: a mod's save rules", r.kind);
            } else {
                super::refuse_asked(world, &r, &text);
            }
        }
    }
    if let Some(rt) = world.get_resource_mut::<ScriptState>().and_then(|s| s.into_inner().rt.as_mut()) {
        if rt.game.gaps.save_rules.take_asked() {
            world.resource_mut::<ExitSaves>().asked = true;
        }
    }
    if world.resource::<ExitSaves>().asked && !world.contains_resource::<super::PendingEngine>() {
        let why = super::not_now(world);
        if why.is_none() || why.as_deref() == Some(super::DEAD) {
            world.resource_mut::<ExitSaves>().asked = false;
        }
        if why.is_none() {
            let name = crate::pause::new_save_name(world.resource::<SaveConfig>());
            info!("save: asked by a mod: {name:?}");
            world.resource_mut::<SaveQueue>().0.push(SaveRequest { name, kind: SaveKind::Manual });
        }
    }
}

/// The mod whose exit save this game would make were it left now.
pub(crate) fn wanted(world: &World) -> Option<String> {
    let owner = rules(world, |r| r.exit_owner().map(str::to_string))??;
    let rt = world.get_resource::<ScriptState>()?.rt.as_ref()?;
    let guest = rt.game.coop_guest || world.get_resource::<SoloBase>().is_some_and(|s| s.0.is_some()) || world.contains_resource::<LeaveSave>();
    let menu = world.get_resource::<crate::main_menu::MainMenu>().is_some_and(|m| m.open);
    let dead = super::player_dead(world);
    (!guest && !menu && !dead && !world.contains_resource::<super::PendingEngine>()).then_some(owner)
}

/// Make the exit save now and read it back. On an error there is no file of it.
pub(crate) fn make(world: &mut World, by: &str) -> Result<PathBuf, String> {
    if let Some(why) = super::not_now_as(world, true) {
        return Err(why);
    }
    let dir = world.resource::<SaveConfig>().dir.clone().ok_or("no NVForever home folder (set NVFOREVER_HOME)")?;
    let name = fnv_save::exit_save::next_name(&dir).map_err(|e| e.to_string())?;
    let other = world.resource::<ExitSaves>().other.clone();
    super::save_now_for_exit(world, &SaveRequest { name: name.clone(), kind: SaveKind::Manual })?;
    let path = {
        let mut w = world.resource_mut::<SaveWrites>();
        let u = w.waiting.last_mut().ok_or("the save was not taken")?;
        u.header.exit_save = Some(by.to_string());
        u.header.exit_after = other;
        u.path.clone()
    };
    super::write_out_now(world);
    let read = fnv_save::read(&path).map_err(|e| e.to_string())?;
    if read.header.exit_save.as_deref() != Some(by) {
        return Err("the file read back is not the one written".into());
    }
    info!("exit save: made {}", path.display());
    let mut st = world.resource_mut::<ExitSaves>();
    st.failed = None;
    // Left before the one this game came from was used up: the new one stands for it.
    let before = st.loaded.take();
    if let Some((old, owner, _)) = before.filter(|b| b.1 == by) {
        use_up(world, &old, &owner);
    }
    saved(world);
    Ok(path)
}

/// The game is on disk again, or its end is the player's own: nothing to put back after a crash.
fn saved(world: &mut World) {
    if let Some(p) = world.resource_mut::<ExitSaves>().in_play.take() {
        p.done();
    }
}

/// The player died, for good: not down in co-op, waiting to be helped up.
fn dead(world: &World) -> bool {
    let coop = world.get_resource::<crate::coop_progress::CoopProgress>().is_some_and(|p| p.role != crate::coop_progress::Role::Solo)
        || world.get_resource::<ScriptState>().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.coop_game);
    !coop && super::player_dead(world)
}

/// After a death: the used exit save is spent when this game has another save to go back to,
/// else it is back on the list at once, before the death's own load looks for one.
fn died(world: &mut World) {
    let dir = world.resource::<SaveConfig>().dir.clone();
    let mut st = world.resource_mut::<ExitSaves>();
    let Some(used) = st.in_play.take() else { return };
    let other = st.other.clone();
    if other.zip(dir).is_some_and(|(file, dir)| fnv_save::read_header(&dir.join(file)).is_ok()) {
        return used.done();
    }
    match used.give_back() {
        Ok(p) => {
            info!("exit save: {} is back: this game has no other save", p.display());
            tell_mods(world, ExitState::Kept);
        }
        Err(e) => warn!("exit save: the used one could not be put back; the next start tries again: {e}"),
    }
}

/// The player leaves: whether the game may go. `held`: it can stay should the save fail.
fn may_leave(world: &mut World, held: bool) -> bool {
    if world.resource::<ExitSaves>().left {
        return true;
    }
    if let Some(by) = wanted(world) {
        if let Err(why) = make(world, &by) {
            let again = world.resource::<ExitSaves>().failed.is_some_and(|t| t.elapsed() < AGAIN);
            if held && !again {
                warn!("exit save: failed: {why}; the game stays");
                world.resource_mut::<ExitSaves>().failed = Some(Instant::now());
                let text = trf("No exit save: {why}. Leave again within 20 seconds to go without one.", &[("why", &why)]);
                if let Some(mut c) = world.get_resource_mut::<crate::corner_messages::CornerMessages>() {
                    c.show_now(text.into());
                }
                return false;
            }
            warn!("exit save: failed: {why}; the game ends without one");
        }
    }
    // An exit save it came from and used up is given back at the next start unless this game
    // was saved since: leaving never costs what was on disk.
    world.resource_mut::<ExitSaves>().left = true;
    true
}

/// To the main menu, or another save loaded: before the change of program sees it.
pub fn before_leaving(world: &mut World) {
    // The player's own choice of another save: this game's exit save is spent once that one is
    // back in its game (`loaded`).
    let asked = world.resource::<Messages<LoadRequest>>();
    let next = asked.get_cursor().read(asked).last().map(|r| r.path.clone());
    if let Some(next) = next.filter(|_| !world.resource::<ExitSaves>().left) {
        let mut st = world.resource_mut::<ExitSaves>();
        st.left = true;
        if let Some(Err(e)) = st.in_play.as_mut().map(|p| p.leave_for(&next)) {
            warn!("exit save: its marker could not be written: {e}");
        }
    }
    if !world.resource::<Messages<MainMenuRequest>>().is_empty() && !may_leave(world, true) {
        world.resource_mut::<Messages<MainMenuRequest>>().clear();
    }
}

/// The game quits: before the saves in flight are waited for and the lobby ends.
pub fn before_quitting(world: &mut World) {
    let exit = world.resource::<Messages<AppExit>>();
    // An exit for an error is no way out the player took.
    if exit.is_empty() || exit.iter_current_update_messages().any(AppExit::is_error) {
        return;
    }
    let window = world.query::<&Window>().iter(world).next().is_some();
    if !may_leave(world, window) {
        world.resource_mut::<Messages<AppExit>>().clear();
    }
}

/// A save is back in the game: remembered when it is an exit save.
pub(super) fn loaded(world: &mut World, path: &Path) {
    let file = path.file_name().and_then(|n| n.to_str()).map(str::to_string);
    if let (Some(dir), Some(file)) = (world.resource::<SaveConfig>().dir.as_deref(), file.as_deref()) {
        fnv_save::exit_save::arrived(dir, file);
    }
    let Ok(header) = fnv_save::read_header(path).map(|f| f.header) else { return };
    world.resource_mut::<ExitSaves>().other = if header.exit_save.is_some() { header.exit_after } else { file };
    if let Some(by) = header.exit_save {
        info!("exit save: this game was loaded from one of {by:?}: {}", path.display());
        world.resource_mut::<ExitSaves>().loaded = Some((path.to_path_buf(), by, 0.0));
        tell_mods(world, ExitState::Loaded);
    }
}

fn use_up(world: &mut World, path: &Path, by: &str) {
    // Only what lies in this game's saves folder, whatever path it was loaded by.
    let ours = world.resource::<SaveConfig>().dir.as_deref().is_some_and(|d| {
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        path.parent().and_then(real).is_some_and(|p| real(d) == Some(p))
    });
    if !ours {
        info!("exit save: {} is not in the saves folder and stays", path.display());
        return tell_mods(world, ExitState::Kept);
    }
    match fnv_save::exit_save::use_up(path, by) {
        Ok(in_play) => {
            info!("exit save: {} is used up; its backup is in {}", path.display(), fnv_save::exit_save::USED_DIR);
            world.resource_mut::<ExitSaves>().in_play = Some(in_play);
            tell_mods(world, ExitState::Used);
        }
        Err(e) => {
            warn!("exit save: no backup, so it stays: {e}");
            if let Some(mut c) = world.get_resource_mut::<crate::corner_messages::CornerMessages>() {
                c.push(tr("The exit save could not be backed up and stays on the list.").to_string().into());
            }
            tell_mods(world, ExitState::Kept);
        }
    }
}

/// The loaded exit save is used up once its game runs; a death or a save on disk ends its
/// backup's watch.
pub(super) fn watch(world: &mut World, mut seen: Local<MessageCursor<super::SaveDone>>, mut refused: Local<MessageCursor<super::LoadRefused>>, mut stays: Local<MessageCursor<crate::loading::Uncover>>) {
    // A save of this game: one elsewhere (a bug report's) is not one to go on from.
    let dir = world.resource::<SaveConfig>().dir.clone();
    let written: Vec<PathBuf> = seen.read(world.resource::<Messages<super::SaveDone>>()).filter(|d| d.result.is_ok() && d.path.parent() == dir.as_deref()).map(|d| d.path.clone()).collect();
    // The change of program came to nothing: the game goes on, to be left again.
    if world.get_resource::<Messages<crate::loading::Uncover>>().is_some_and(|m| stays.read(m).count() > 0) {
        world.resource_mut::<ExitSaves>().left = false;
    }
    // No game to save here: the main menu comes next.
    if refused.read(world.resource::<Messages<super::LoadRefused>>()).count() > 0 {
        world.resource_mut::<ExitSaves>().left = true;
    }
    for p in &written {
        if fnv_save::read_header(p).is_ok_and(|f| f.header.exit_save.is_none()) {
            world.resource_mut::<ExitSaves>().other = p.file_name().and_then(|n| n.to_str()).map(str::to_string);
        }
    }
    if world.resource::<ExitSaves>().in_play.is_some() {
        if !written.is_empty() {
            saved(world);
        } else if dead(world) {
            died(world);
        }
    }
    if world.resource::<ExitSaves>().loaded.is_none() || world.get_resource::<State<crate::PlayState>>().is_none_or(|s| *s.get() != crate::PlayState::Playing) {
        return;
    }
    let dt = world.get_resource::<Time>().map_or(0.0, |t| t.delta_secs());
    let by = wanted(world);
    if world.get_resource::<crate::loading::Loading>().is_some_and(|l| l.active()) {
        return;
    }
    let mut st = world.resource_mut::<ExitSaves>();
    let Some((_, owner, secs)) = st.loaded.as_mut() else { return };
    if by.as_deref() != Some(owner.as_str()) {
        *secs = 0.0;
        return;
    }
    *secs += dt;
    if *secs >= SETTLED {
        if let Some((path, owner, _)) = st.loaded.take() {
            use_up(world, &path, &owner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{EngineSnapshot, SaveBody, SaveDone, SaveLog, ENGINE_FORMAT};
    use super::*;
    use crate::{PlayState, PlayWorld};
    use fnv_save::SaveHeader;
    use fnv_script::vm::XVal;

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn app(name: &str) -> (App, Scratch) {
        let dir = Scratch(std::env::temp_dir().join(format!("nvf-exit-rules-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let play = crate::script_draw::tests::play_over(&[]);
        let mut app = App::new();
        app.insert_resource(ScriptState::over_plugins(play.lo.plugins))
            .insert_resource(play)
            .insert_resource(SaveConfig::with_dir(Some(dir.0.clone())))
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(Time::<()>::default())
            .init_resource::<SaveQueue>()
            .init_resource::<SaveLog>()
            .init_resource::<SaveWrites>()
            .init_resource::<ExitSaves>()
            .add_message::<LoadRequest>()
            .add_message::<super::super::LoadRefused>()
            .add_message::<MainMenuRequest>()
            .add_message::<SaveDone>()
            .add_systems(Update, watch);
        (app, dir)
    }

    fn call(app: &mut App, name: &str, args: &[XVal]) -> XVal {
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.gaps.save_rules.call(3, "a-mod", name, args).unwrap().unwrap()
    }

    fn rules_on(app: &mut App) {
        call(app, "SetSaveRules", &[XVal::Num(1.0), XVal::Num(1.0), XVal::Str("Sleep first".into())]);
    }

    fn exit_save(app: &App, dir: &Path, by: &str) -> PathBuf {
        let body = SaveBody::new(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.snapshot(), EngineSnapshot { format: ENGINE_FORMAT.into(), ..default() });
        let mut h = SaveHeader::new(SaveKind::Manual);
        h.exit_save = Some(by.into());
        h.plugins = super::super::plugin_list(&app.world().resource::<PlayWorld>().0);
        let path = dir.join(format!("{}.nvfsave", fnv_save::exit_save::next_name(dir).unwrap()));
        fnv_save::write(&path, &h, &[], &serde_json::to_vec(&body).unwrap(), false).unwrap();
        path
    }

    fn play(app: &mut App, seconds: f32) {
        for _ in 0..(seconds * 10.0) as u32 {
            app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(100));
            app.update();
        }
    }

    #[test]
    fn a_block_refuses_what_is_asked_and_drops_the_games_own() {
        let (mut app, _dir) = app("block");
        let queue = |app: &mut App| {
            let q = &mut app.world_mut().resource_mut::<SaveQueue>().0;
            for (name, kind) in [("Save 1", SaveKind::Manual), ("", SaveKind::Quick), ("", SaveKind::Auto), ("Split screen", SaveKind::Auto)] {
                q.push(SaveRequest { name: name.into(), kind });
            }
        };
        queue(&mut app);
        apply_rules(app.world_mut());
        assert_eq!(app.world().resource::<SaveQueue>().0.len(), 4, "no rule, nothing changes");
        app.world_mut().resource_mut::<SaveQueue>().0.clear();
        rules_on(&mut app);
        queue(&mut app);
        apply_rules(app.world_mut());
        let left: Vec<_> = app.world().resource::<SaveQueue>().0.iter().map(|r| r.name.clone()).collect();
        assert_eq!(left, ["Split screen"]);
        let said = &app.world().resource::<SaveLog>().0;
        assert!(said.len() == 2 && said.iter().all(|l| l.contains("Sleep first")), "{said:?}");
    }

    #[test]
    fn a_loaded_exit_save_is_used_up_after_a_moment_of_play_and_no_other_is() {
        let (mut app, dir) = app("use");
        rules_on(&mut app);
        let mine = exit_save(&app, &dir.0, "a-mod");
        let other = exit_save(&app, &dir.0, "another");
        loaded(app.world_mut(), &other);
        play(&mut app, 5.0);
        assert!(other.exists(), "another mod's");
        loaded(app.world_mut(), &mine);
        play(&mut app, 2.0);
        assert!(mine.exists(), "not at once");
        play(&mut app, 2.0);
        assert!(!mine.exists() && other.exists());
        assert_eq!(call(&mut app, "GetExitSaveState", &[]), XVal::Str("used".into()));
        // The game ends here without a save: the next start has it back.
        drop(app);
        restore(Some(&SaveConfig::with_dir(Some(dir.0.clone()))));
        assert!(mine.exists());
    }

    #[test]
    fn a_death_gives_the_exit_save_back_where_there_is_no_other_save() {
        let die = |app: &mut App, dead: bool| {
            let mut st = app.world_mut().resource_mut::<ScriptState>();
            let game = &mut st.rt.as_mut().unwrap().game;
            game.extra.entry(fnv_sim::FormId::PLAYER_REF).or_default().dead = dead;
        };
        let (mut app, dir) = app("death");
        rules_on(&mut app);
        let mine = exit_save(&app, &dir.0, "a-mod");
        loaded(app.world_mut(), &mine);
        play(&mut app, 4.0);
        assert!(!mine.exists());
        die(&mut app, true);
        play(&mut app, 0.1);
        assert!(mine.exists(), "the only save of this game");
        // With another save of the same game the exit save stays spent.
        die(&mut app, false);
        let bed = dir.0.join("Save 1.nvfsave");
        fnv_save::write(&bed, &SaveHeader::new(SaveKind::Manual), &[], b"{}", false).unwrap();
        loaded(app.world_mut(), &mine);
        app.world_mut().write_message(SaveDone { path: bed, result: Ok(()) });
        play(&mut app, 4.0);
        assert!(!mine.exists());
        die(&mut app, true);
        play(&mut app, 0.1);
        assert!(!mine.exists());
    }

    #[test]
    fn without_the_rule_an_exit_save_is_an_ordinary_save() {
        let (mut app, dir) = app("off");
        let mine = exit_save(&app, &dir.0, "a-mod");
        loaded(app.world_mut(), &mine);
        play(&mut app, 6.0);
        assert!(mine.exists());
    }

    #[test]
    fn a_failed_exit_save_holds_the_game_once() {
        let (mut app, dir) = app("fail");
        rules_on(&mut app);
        // No place to write to: as a full disk.
        app.world_mut().resource_mut::<SaveConfig>().dir = Some(dir.0.join("in the way"));
        std::fs::write(dir.0.join("in the way"), b"a file").unwrap();
        assert!(!may_leave(app.world_mut(), true), "stays and says why");
        assert!(may_leave(app.world_mut(), true), "the player insists");
        // A save made by the mod's rule leaves at once where nothing is asked for.
        app.world_mut().resource_mut::<ExitSaves>().left = false;
        call(&mut app, "SetSaveRules", &[XVal::Num(0.0), XVal::Num(0.0)]);
        assert!(may_leave(app.world_mut(), true));
    }
}
