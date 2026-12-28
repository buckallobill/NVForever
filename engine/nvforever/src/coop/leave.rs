//! Ending a lobby [design].
//!
//! - **The host ends it** when it goes back to the main menu or quits the game, as well as
//!   with the lobby screen's Close ([`host_ends`]): it says goodbye to every guest
//!   (`nvf_coop::net`, the goodbye sent [`nvf_coop::net::BYE_COPIES`] times, as a hit is)
//!   and stops serving. The run that brings up the main menu does not host again, so the
//!   new-game world behind the menu never reaches a guest (the new run would take the
//!   lobby over and the guests would see a default Courier there).
//! - **A guest whose host ended the lobby** ([`guest_leaves`]), told so or after
//!   `nvf_coop::net::GRACE` without a word (the host's game stopped or the connection is
//!   gone): this game autosaves first. The save is the guest's own game with its
//!   character as it is now (`nvf_play::save::SoloBase`). Then it goes to the main menu,
//!   where a message box says [`ENDED_TEXT`] ([`tell_ended`]). Continue loads that save.
//!   The same words for a host that was lost [design: one line, to be worded
//!   separately later if wanted].
//! - **A guest that goes to the main menu itself** autosaves the same way before the
//!   hand-over to the menu's run ([`HoldLeave`], waited for by `crate::handoff`).
//! - **A guest that leaves the lobby from the lobby screen** (`LobbyRequest::Leave`) autosaves
//!   the same way and then loads that save: it is back in its own game, with the experience,
//!   level and perks it earned beside the host, and not in a copy of the host's world with
//!   no lobby [design].
//! - **A guest that quits the game, or loads another save**, autosaves the same way first
//!   ([`guest_exit_hold`] holds the quit, `guest_leaves` holds the load), then quits or loads
//!   that save [design]. A host's quit, and every game that is not a guest in the host's world,
//!   goes as before. A load is no leave for a guest the host let in by a lobby's code: the
//!   lobby goes on after its autosave, and the run the load starts goes straight back to the
//!   host (`hand_over_on_load`, [`ends_lobby`]) [design: #5974, a quickload returns to the
//!   host's session].
//!   A guest still on its main menu, as split screen's player 2 picking its character there,
//!   also keeps the join on a load (the new run joins again), with no game of its own to
//!   save yet [design].
//! - **The autosave is not held up** by a Pip-Boy or a message box left open, a conversation
//!   or a script that turned saving off ([`nvf_play::save::LeaveSave`]): those would hold a
//!   leaving guest's save for the whole of [`SAVE_WAIT`] and the experience it earned would
//!   be lost. A loading screen is waited out, and its time does not count towards
//!   [`SAVE_WAIT`], up to [`LEAVE_LIMIT`] in all [design]. A dead player is still not saved.
//!
//! Log: `co-op: the host ends the lobby (<why>)`, `co-op: the host ended the lobby:
//! autosaving this player's own game`, `co-op: autosaved (<path>)`,
//! `co-op: the main menu says "<text>"`.

use super::*;
use fnv_util::words::tr_str;

/// What a guest is told at the main menu after its host ended the lobby [design]: the
/// English key, shown through `tr` when the box is made (`tell_ended`).
pub const ENDED_TEXT: &str = "Host has ended the lobby.";
/// Carries [`ENDED_TEXT`] into the main menu's run (`crate::handoff` keeps the variables).
pub const ENDED_ENV: &str = "NVF_COOP_ENDED";
/// Set when a lobby ends, so the main menu's run neither hosts nor joins.
pub const NO_LOBBY_ENV: &str = "NVF_COOP_NO_LOBBY";
/// Wait after loading (seconds, real time) [design].
pub(crate) const SAVE_WAIT: f64 = 10.0;
/// Even a stuck or repeating loading screen must eventually release the leave [design].
const LEAVE_LIMIT: f64 = 120.0;

/// A guest's way out, while it saves.
#[derive(Default)]
pub(super) enum Leaving {
    #[default]
    No,
    /// The host ended the lobby: autosave, then the main menu with a message.
    Ended { since: f64, asked: bool },
    /// The player chose the main menu: autosave, then let the hand-over go on.
    Quit { since: f64, asked: bool },
    /// The player left the lobby from the lobby screen: autosave, then load that save.
    Left { since: f64, asked: bool },
    /// The player quit the game: autosave, then quit.
    Exit { since: f64, asked: bool },
    /// The player loaded another save: autosave, then load that one.
    Load { since: f64, asked: bool, path: std::path::PathBuf },
}

/// Whether the hand-over to the main menu's run waits (`crate::handoff::leave`): while
/// this game is a guest in a host's world (`guest`), until its autosave is written or
/// given up (`saved`).
#[derive(Resource, Default)]
pub struct HoldLeave {
    pub guest: bool,
    pub saved: bool,
}

impl HoldLeave {
    pub fn holds(&self) -> bool {
        self.guest && !self.saved
    }
}

/// The host ends its lobby as it goes to the main menu or quits (module notes).
pub(super) fn host_ends(
    mut coop: ResMut<Coop>,
    (mut to_menu, mut exit): (MessageReader<nvf_play::pause::MainMenuRequest>, MessageReader<AppExit>),
) {
    let why = match (to_menu.read().last(), exit.read().last()) {
        (Some(_), _) => "back to the main menu",
        (_, Some(_)) => "the game quits",
        _ => return,
    };
    if coop.is_host() && coop.quiet_on_load {
        info!("co-op: this PC's lobby ends without a goodbye ({why}, for a load): player 2's game waits for the new run's");
        coop.stop_hosting();
    } else if coop.is_host() {
        info!("co-op: the host ends the lobby ({why}): the guests are told");
        coop.stop_hosting();
        std::env::set_var(NO_LOBBY_ENV, "1");
    }
}

/// A loading screen restarts the short wait, never the overall deadline.
fn timed_out(since: f64, last_loading: &mut f64, now: f64, loading: bool) -> bool {
    if loading {
        *last_loading = now;
    }
    now - since >= LEAVE_LIMIT || now - since.max(*last_loading) >= SAVE_WAIT
}

/// Whether a leaving guest goes on now: its autosave is written (`saved`), was waited for
/// long enough (`late`), or will never be (`dead`: a dead player's game is not saved, and
/// the autosave asked for is dropped).
fn goes_on(saved: bool, late: bool, dead: bool) -> bool {
    saved || late || dead
}

/// Whether a quit or a load of another save waits for the guest's autosave: only a guest
/// whose own game is kept (`SoloBase`) has one to save; a host, a game that is no guest and a
/// guest with nothing kept go as they always did. A guest on its main menu (`at_main_menu`)
/// is not in the host's world: split screen's player 2 picks its character there with a load
/// whose new run joins again (`crate::split`), so the load is no leave and goes as before.
pub(super) fn waits_for_autosave(is_guest: bool, own_game_kept: bool, at_main_menu: bool) -> bool {
    is_guest && own_game_kept && !at_main_menu
}

impl Leaving {
    /// The host ended the lobby while this guest was waiting to autosave for a load.
    /// Keep the autosave already in flight and use the normal lobby-ended transition.
    fn lobby_ended(&mut self, now: f64) -> bool {
        let (since, asked) = match self {
            Self::No => (now, false),
            Self::Load { since, asked, .. } => (*since, *asked),
            _ => return false,
        };
        *self = Self::Ended { since, asked };
        true
    }
}

/// Whether a leaving guest's lobby ends once its autosave is written (`leaving`, before it
/// is taken): every way out but a load by a guest that joined by a lobby's code (`joined`),
/// whose new run joins the same lobby again (`hand_over_on_load`), so the host does not see
/// it leave and it is not sent to a run with no lobby. A real leave still autosaves and
/// checks out [design: #5990].
pub(super) fn ends_lobby(leaving: &Leaving, joined: bool) -> bool {
    !(matches!(leaving, Leaving::Load { .. }) && joined)
}

/// A guest in the host's world that quits the game saves its own game first (module
/// notes): the quit is held back here and given again by [`guest_leaves`] once the autosave
/// is written. Every other quit, a host's included, goes as it did.
pub(super) fn guest_exit_hold(
    real: Res<Time<Real>>,
    mut coop: ResMut<Coop>,
    mut exit: ResMut<Messages<AppExit>>,
    solo: Option<Res<nvf_play::save::SoloBase>>,
    menu: Option<Res<nvf_play::main_menu::MainMenu>>,
) {
    if exit.is_empty() || !waits_for_autosave(coop.is_guest(), solo.as_deref().is_some_and(|s| s.0.is_some()), super::at_main_menu(menu.as_deref())) {
        return;
    }
    let all: Vec<AppExit> = exit.drain().collect();
    // An exit for an error is not held.
    if all.iter().any(AppExit::is_error) {
        for e in all {
            exit.write(e);
        }
        return;
    }
    if matches!(coop.leaving, Leaving::No) {
        info!("co-op: quitting while a guest: autosaving this player's own game first");
        coop.leaving = Leaving::Exit { since: real.elapsed_secs_f64(), asked: false };
    }
}

/// Catch the pause menu and quickload in the frame they ask, before either the
/// save queue or the handoff can act on that frame's requests.
pub(super) fn add_guest_leaves(app: &mut App) {
    app.add_systems(Update, guest_leaves.after(replication::replicate).after(nvf_play::PlaySet::Ui)
        .before(nvf_play::save::SaveSnapshotSystems).before(crate::handoff::leave).run_if(coop_runs));
}

/// A guest leaves (module notes).
#[allow(clippy::too_many_arguments)]
pub(super) fn guest_leaves(
    mut commands: Commands,
    real: Res<Time<Real>>,
    mut coop: ResMut<Coop>,
    (mut to_menu, mut hold): (MessageReader<nvf_play::pause::MainMenuRequest>, ResMut<HoldLeave>),
    mut last_loading: Local<f64>,
    handoff: Option<Res<crate::handoff::Handoff>>,
    receipt: Option<Res<nvf_play::save::LeaveSave>>,
    solo: Option<Res<nvf_play::save::SoloBase>>,
    (loading, mut loads, mut exit): (Option<Res<nvf_play::loading::Loading>>, ResMut<Messages<nvf_play::save::LoadRequest>>, MessageWriter<AppExit>),
    (mut script, mut sim): (Option<ResMut<nvf_play::script::ScriptState>>, Option<ResMut<nvf_play::sim::SimState>>),
    menu: Option<Res<nvf_play::main_menu::MainMenu>>,
) {
    let now = real.elapsed_secs_f64();
    let quit = to_menu.read().last().is_some();
    let saved = receipt.as_deref().and_then(|r| r.written()).cloned();
    // Only a guest that was in a host's world has a game of its own to keep.
    let in_world = solo.as_deref().is_some_and(|s| s.0.is_some());
    // A load of another save asked while a guest in the host's world: its own game is saved
    // first, then that save loads (module notes). Taken out of the queue until then.
    // A code join stays connected until hand-over. Do not intercept the load we
    // released last frame while it is still in the message buffer.
    if waits_for_autosave(coop.is_guest(), in_world, super::at_main_menu(menu.as_deref())) && !handoff.as_deref().is_some_and(|h| h.loading()) {
        if let Some(r) = loads.drain().last() {
            if matches!(coop.leaving, Leaving::No) {
                info!("co-op: loading {} while a guest: autosaving this player's own game first", r.path.display());
                coop.leaving = Leaving::Load { since: now, asked: false, path: r.path };
            }
        }
    }
    if matches!(coop.leaving, Leaving::No) {
        hold.guest = coop.is_guest() && in_world;
        hold.saved = false;
        if !coop.ended && quit && coop.is_guest() && in_world {
            info!("co-op: leaving the host's lobby for the main menu: autosaving this player's own game first");
            coop.leaving = Leaving::Quit { since: now, asked: false };
        }
    }
    if std::mem::take(&mut coop.ended) && in_world && coop.leaving.lobby_ended(now) {
        info!("co-op: the host ended the lobby: autosaving this player's own game");
    }
    let busy = loading.as_deref().is_some_and(|l| l.active());
    let pending_pickup = coop.is_guest() && !coop.repl.held.is_empty();
    let (since, asked) = match &mut coop.leaving {
        Leaving::No => return,
        Leaving::Ended { since, asked } | Leaving::Quit { since, asked } | Leaving::Left { since, asked } | Leaving::Exit { since, asked } | Leaving::Load { since, asked, .. } => (since, asked),
    };
    let late = timed_out(*since, &mut last_loading, now, busy);
    if busy && !late {
        return;
    }
    let dead = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(fnv_sim::FormId::PLAYER_REF));
    if !*asked && !late && !dead {
        // The host can still refuse. Count this wait against the same deadline.
        if pending_pickup {
            return;
        }
        *asked = true;
        // A real leave from the host's game: the checkpoints give this player its own back
        // first (Dead Money's strip too and the add-on's gear off, unless shared progression carries that quest state), so the save has them
        // (`checkpoint::check_out_on_leave`).
        if let (Some(rt), Some(sim)) = (script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim.as_deref_mut()) {
            super::checkpoint::check_out_on_leave(&mut coop, rt, sim);
        }
        // The save is not held up by a menu, a conversation or a script (module notes).
        commands.insert_resource(nvf_play::save::LeaveSave::default());
        return;
    }
    if !goes_on(saved.is_some(), late, dead) {
        return;
    }
    match &saved {
        Some(p) => info!("co-op: autosaved ({})", p.display()),
        None if dead => info!("co-op: no autosave, the player is dead: going on without it"),
        None => warn!("co-op: leave timed out after {:.1} s without an autosave", now - *since),
    }
    commands.remove_resource::<nvf_play::save::LeaveSave>();
    hold.saved = true;
    let ends = ends_lobby(&coop.leaving, coop.joined_code.is_some());
    // Still in the host's world until the main menu is up (`follow_npcs`).
    coop.parting = ends;
    match std::mem::take(&mut coop.leaving) {
        Leaving::Left { .. } => {
            std::env::set_var(NO_LOBBY_ENV, "1");
            coop.stop_joining();
            match saved {
                // Its own game, where it left it, with what it earned (`SoloBase`).
                Some(path) => {
                    info!("co-op: left the lobby: loading the autosave ({})", path.display());
                    loads.write(nvf_play::save::LoadRequest { path });
                }
                None => {
                    coop.parting = false;
                    warn!("co-op: left the lobby without an autosave: staying in this game");
                }
            }
        }
        Leaving::Exit { .. } => {
            coop.stop_joining();
            info!("co-op: quitting after the guest's autosave");
            exit.write(AppExit::Success);
        }
        Leaving::Load { path, .. } => {
            if ends {
                std::env::set_var(NO_LOBBY_ENV, "1");
                coop.stop_joining();
            } else {
                info!("co-op: loading {} keeps the lobby: the new run goes back to the host", path.display());
            }
            loads.write(nvf_play::save::LoadRequest { path });
        }
        Leaving::Ended { .. } => {
            std::env::set_var(ENDED_ENV, ENDED_TEXT);
            std::env::set_var(NO_LOBBY_ENV, "1");
            coop.stop_joining();
            // Through the commands: this system reads the same messages (one borrow).
            commands.write_message(nvf_play::pause::MainMenuRequest);
        }
        Leaving::Quit { .. } => {
            std::env::set_var(NO_LOBBY_ENV, "1");
            coop.stop_joining();
        }
        Leaving::No => {}
    }
}

/// The main menu's run after a host ended the lobby: the game's message box says so, once
/// the menu is up and the game's scripts run behind it (module notes).
pub(super) fn tell_ended(
    mut text: Local<Option<Option<String>>>,
    menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
) {
    let t = text.get_or_insert_with(|| {
        let t = std::env::var(ENDED_ENV).ok().filter(|t| !t.trim().is_empty());
        std::env::remove_var(ENDED_ENV);
        t
    });
    let Some(words) = t.clone() else { return };
    if !menu.is_some_and(|m| m.open) {
        return;
    }
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    // The game's own box, as a script's MessageBoxEx shows it: its look and its OK.
    // In the language chosen now, not the one the text was made in.
    let shown = tr_str(&words).to_string();
    let line = format!("MessageBoxEx \"{}|{}\"", shown.replace('"', "'"), tr("OK").replace(['"', '|'], "'"));
    match rt.game.run_source(&line, Default::default()) {
        Ok(_) => info!("co-op: the main menu says \"{words}\""),
        Err(e) => warn!("co-op: the main menu cannot say \"{words}\": {e}"),
    }
    *t = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaving_app() -> App {
        use nvf_play::save::{LoadRequest, SaveDone, SaveRequest};
        let mut app = App::new();
        let mut coop = Coop::new(String::new());
        coop.session_seen = true;
        coop.joined_code = Some("test".into());
        coop.leaving = Leaving::Load { since: 0.0, asked: false, path: "chosen".into() };
        app.insert_resource(coop)
            .init_resource::<Time<Real>>()
            .init_resource::<HoldLeave>()
            .add_message::<nvf_play::pause::MainMenuRequest>()
            .add_message::<LoadRequest>()
            .add_message::<SaveRequest>()
            .add_message::<SaveDone>();
        add_guest_leaves(&mut app);
        app
    }

    #[test]
    fn lobby_leave_asks_before_the_snapshot_and_ignores_an_older_manual_save() {
        use nvf_play::save::{LeaveSave, LoadRequest, SaveDone, SaveSnapshotSystems};
        let mut app = leaving_app();
        app.world_mut().resource_mut::<Coop>().leaving = Leaving::No;
        app.add_systems(Update, (|mut coop: ResMut<Coop>| {
            if matches!(coop.leaving, Leaving::No) {
                coop.leaving = Leaving::Left { since: 0.0, asked: false };
            }
        }).in_set(nvf_play::PlaySet::Ui));
        app.add_systems(Update, (|request: Option<Res<LeaveSave>>| {
            assert!(request.is_some());
        }).in_set(SaveSnapshotSystems));
        app.update();
        app.world_mut().write_message(SaveDone { path: "earlier".into(), result: Ok(()) });
        app.update();
        assert!(matches!(app.world().resource::<Coop>().leaving, Leaving::Left { asked: true, .. }));
        assert!(app.world().resource::<Messages<LoadRequest>>().is_empty());
    }

    #[test]
    fn a_late_save_done_does_not_release_the_guests_load() {
        use nvf_play::save::{LoadRequest, SaveDone};
        let mut app = leaving_app();
        app.world_mut().resource_mut::<HoldLeave>().guest = true;
        app.update();
        app.world_mut().write_message(SaveDone { path: "earlier".into(), result: Ok(()) });
        app.update();
        assert!(app.world().resource::<HoldLeave>().holds());
        assert!(matches!(app.world().resource::<Coop>().leaving, Leaving::Load { asked: true, .. }));
        assert!(app.world().resource::<Messages<LoadRequest>>().is_empty());
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(10));
        app.update();
        assert!(!app.world().contains_resource::<nvf_play::save::LeaveSave>());
        assert!(!app.world().resource::<HoldLeave>().holds());
        let loads: Vec<_> = app.world_mut().resource_mut::<Messages<LoadRequest>>().drain().collect();
        assert_eq!(loads.len(), 1);
        assert_eq!(loads[0].path, std::path::Path::new("chosen"));
    }

    #[test]
    fn only_a_guest_with_its_own_game_kept_saves_before_a_quit_or_a_load() {
        assert!(waits_for_autosave(true, true, false));
        assert!(!waits_for_autosave(true, false, false), "nothing of its own to save");
        assert!(!waits_for_autosave(false, true, false), "a host, or a game that is no guest, quits as before");
        assert!(!waits_for_autosave(false, false, false));
    }

    #[test]
    fn a_guest_in_the_hosts_world_loading_another_save_still_autosaves_first() {
        // #6688: a guest playing in the host's world (not on its main menu) that loads
        // another save is held for its own game's autosave, then loads it.
        assert!(waits_for_autosave(true, true, false));
    }

    #[test]
    fn split_screen_player_2_picking_its_character_on_the_main_menu_keeps_its_join() {
        // Player 2 joins from its main menu and picks a premade there (`crate::split`): the
        // load is not held as a leave (no autosave, no lobby ended), so the new run joins again.
        assert!(!waits_for_autosave(true, true, true));
    }

    #[test]
    fn a_dead_guests_leave_does_not_wait_for_an_autosave() {
        assert!(!goes_on(false, false, false), "the save is still coming");
        assert!(goes_on(true, false, false));
        assert!(goes_on(false, true, false));
        assert!(goes_on(false, false, true), "it is never written");
    }

    #[test]
    fn a_guests_load_keeps_the_lobby_and_a_real_leave_ends_it() {
        let load = Leaving::Load { since: 0.0, asked: true, path: "quicksave.fos".into() };
        assert!(!ends_lobby(&load, true), "a guest let in by a code goes back to its host after a load (#5974)");
        assert!(ends_lobby(&load, false), "with no code to join again the load leaves the lobby");
        for real in [
            Leaving::Left { since: 0.0, asked: true },
            Leaving::Quit { since: 0.0, asked: true },
            Leaving::Exit { since: 0.0, asked: true },
            Leaving::Ended { since: 0.0, asked: true },
        ] {
            assert!(ends_lobby(&real, true), "a real leave autosaves and checks out (#5990)");
        }
    }

    #[test]
    fn a_kick_during_the_load_autosave_ends_the_lobby() {
        let mut leaving = Leaving::Load { since: 1.0, asked: true, path: "menu-save.fos".into() };
        assert!(leaving.lobby_ended(2.0));
        assert!(!leaving.lobby_ended(3.0), "a repeated notice cannot restart the wait");
        let Leaving::Ended { since, asked } = leaving else { panic!("the pending load should be replaced") };
        assert_eq!(since, 1.0);
        assert!(asked, "the autosave already in flight still counts");
    }

    #[test]
    fn a_loading_screen_does_not_use_up_the_wait_for_the_autosave() {
        // Without a loading screen the wait ends SAVE_WAIT seconds after it began.
        let mut last = 0.0;
        assert!(!timed_out(100.0, &mut last, 100.0 + SAVE_WAIT - 0.1, false));
        assert!(timed_out(100.0, &mut last, 100.0 + SAVE_WAIT, false));
        // Under one it begins again at every frame, so a long fast-travel loading screen
        // does not send the guest to the menu without its experience.
        for now in [105.0, 130.0, 175.0] {
            assert!(!timed_out(100.0, &mut last, now, true));
        }
        assert!(!timed_out(100.0, &mut last, 175.0 + SAVE_WAIT - 0.1, false), "the 10 s count from the screen's end");
        assert!(timed_out(100.0, &mut last, 175.0 + SAVE_WAIT, false));
    }

    #[test]
    fn loading_cannot_keep_a_leave_waiting_forever() {
        let mut app = leaving_app();
        app.insert_resource(Loading { cover: true, ..Default::default() });
        app.update();
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(119));
        app.update();
        assert!(matches!(app.world().resource::<Coop>().leaving, Leaving::Load { asked: false, .. }));
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(1));
        app.update();
        assert!(matches!(app.world().resource::<Coop>().leaving, Leaving::No));
        assert_eq!(app.world().resource::<Messages<nvf_play::save::LoadRequest>>().len(), 1);
    }
}
