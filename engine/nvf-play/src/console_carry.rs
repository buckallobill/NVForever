//! Console toggles go on until the game is closed (docs/design/console.md, World and render toggles).
//!
//! In the original a toggle lives as long as the program: it is still in force after a save
//! is loaded and after the main menu, and gone after a restart
//! (docs/spec-notes/console-toggles.md). Here a load and the return to the main menu are a new
//! run of the program (`nvf-platform`'s handoff), so the toggles in force are named on its
//! command line ([`ARG`]) and switched again there once the save is restored
//! ([`switch_again`]) or the new game begins ([`new_game`]); under the main menu they wait
//! ([`Carried`]) and go on to the next run. Nothing is written to a file: a new start has
//! none of them.
//!
//! [`Switched`] is what the console switched away from the run's start, not the switches'
//! states: what the settings page, the command line or co-op set is not a toggle's. A row the
//! player changes on the page is theirs again ([`Switched::page_took`]).

use crate::script::ScriptState;
use bevy::prelude::*;
use fnv_game::functions::toggles::{switch, Toggle};

/// The new run's argument: `--console-toggles=tgm,tcl`.
pub const ARG: &str = "--console-toggles";

/// Each toggle's console word, and its settings row where it has one. Not `tscr`: a new run
/// has its scripts' start still to do, which the original did long before, and what the
/// original's `tscr` does over a load was not measured [design].
const TOGGLES: [(Toggle, &str, Option<&str>); 15] = [
    (Toggle::GodMode, "tgm", Some("god-mode")),
    (Toggle::Collision, "tcl", None),
    (Toggle::ActorsAI, "tai", None),
    (Toggle::Detection, "tdetect", None),
    (Toggle::Grass, "tg", Some("grass")),
    (Toggle::Sky, "ts", None),
    (Toggle::Water, "tws", None),
    (Toggle::Trees, "tt", None),
    (Toggle::Leaves, "tlv", None),
    (Toggle::LodLand, "ToggleLODLand", Some("distant-lod")),
    (Toggle::Navmesh, "ToggleNavmesh", Some("navmesh")),
    (Toggle::FootIk, "Con_TFIK", Some("foot-ik")),
    (Toggle::LookIk, "tlik", Some("head-tracking")),
    (Toggle::Emotions, "temo", None),
    (Toggle::Menus, "tm", None),
];

/// Whether settings row `key` is toggle `t`'s.
fn is_row(t: Toggle, key: &str) -> bool {
    TOGGLES.iter().any(|&(o, _, row)| o == t && row == Some(key))
}

/// The toggles in force: those switched an odd number of times in this run.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct Switched(Vec<Toggle>);

impl Switched {
    /// `t` was switched once more.
    pub fn flip(&mut self, t: Toggle) {
        if self.0.contains(&t) {
            self.drop_toggle(t);
        } else {
            self.0.push(t);
        }
    }

    /// `t` is back as the run started, whatever switched it.
    pub fn drop_toggle(&mut self, t: Toggle) {
        self.0.retain(|&o| o != t);
    }

    /// The player set row `key` on the settings page, which is kept in the INI.
    pub fn page_took(&mut self, key: &str) {
        self.0.retain(|&o| !is_row(o, key));
    }

    /// The new run's arguments, with those still `waiting` from the run before: none with no
    /// toggle in force.
    pub fn args(&self, waiting: Option<&Carried>) -> Vec<String> {
        let mut all = self.clone();
        for &t in waiting.map_or(&[][..], |c| &c.0) {
            all.flip(t);
        }
        let words: Vec<&str> = TOGGLES.iter().filter(|(t, _, _)| all.0.contains(t)).map(|t| t.1).collect();
        if words.is_empty() {
            Vec::new()
        } else {
            vec![format!("{ARG}={}", words.join(","))]
        }
    }
}

/// The toggles the run before had in force, until the save is restored or a new game begins.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct Carried(Vec<Toggle>);

impl Carried {
    /// As [`Switched::page_took`], for a row changed under the main menu.
    pub fn page_took(&mut self, key: &str) {
        self.0.retain(|&o| !is_row(o, key));
    }

    /// From [`ARG`]'s value; a word that is no toggle is left out, with a warning.
    pub fn parse(text: &str) -> Carried {
        let find = |w: &str| TOGGLES.iter().find(|t| t.1.eq_ignore_ascii_case(w)).map(|t| t.0);
        Carried(
            text.split(',')
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .filter_map(|w| {
                    let t = find(w);
                    if t.is_none() {
                        warn!("console: {ARG}: {w} is not a toggle");
                    }
                    t
                })
                .collect(),
        )
    }
}

/// Without a save to restore: the toggles wait under the main menu, and the new game takes
/// them when it begins.
pub(crate) fn new_game(world: &mut World) {
    let menu = world.contains_resource::<crate::main_menu::MainMenuStart>() || world.get_resource::<crate::main_menu::MainMenu>().is_some_and(|m| m.open);
    let ready = world.get_resource::<ScriptState>().is_some_and(|s| s.rt.is_some() && !s.pending_game_waiting());
    if !menu && ready && !crate::save::restoring(world) {
        switch_again(world);
    }
}

/// The restored game takes the toggles carried over the load, each as if typed once
/// (`console::replies` switches the engine's and prints them); god mode not under the God
/// Mode Off on Load tweak.
pub(crate) fn switch_again(world: &mut World) {
    let Some(Carried(mut toggles)) = world.remove_resource::<Carried>() else { return };
    if world.get_resource::<crate::tweaks::TweakSettings>().is_some_and(|t| t.game.god_mode_off_on_load) {
        toggles.retain(|&t| t != Toggle::GodMode);
    }
    let Some(rt) = world.get_resource_mut::<ScriptState>().and_then(|s| s.into_inner().rt.as_mut()) else { return };
    for &t in &toggles {
        switch(&mut rt.game, t);
    }
    if !toggles.is_empty() {
        info!("console: {} toggle(s) go on from the run before", toggles.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_in_force_go_to_the_new_run() {
        let mut s = Switched::default();
        assert!(s.args(None).is_empty(), "nothing to carry");
        for t in [Toggle::Collision, Toggle::GodMode, Toggle::Grass, Toggle::Sky, Toggle::Sky] {
            s.flip(t);
        }
        assert_eq!(s.args(None), ["--console-toggles=tgm,tcl,tg"], "the sky was switched back");
        assert_eq!(Carried::parse("tgm,tcl,tg"), Carried(vec![Toggle::GodMode, Toggle::Collision, Toggle::Grass]));
        // The page's own change is in the INI: not carried too, or the new run undoes it.
        s.page_took("grass");
        s.page_took("no-such-row");
        s.drop_toggle(Toggle::Collision);
        assert_eq!(s.args(None), ["--console-toggles=tgm"]);
        assert_eq!(Carried::parse(" TGM , what,"), Carried(vec![Toggle::GodMode]));
    }

    /// Only what the console switched is carried: the page's own change is in the INI.
    #[test]
    fn a_page_change_ends_the_toggle() {
        use crate::settings::{add_setting, flip, Setting};
        #[derive(Resource)]
        struct Grass(bool);
        let mut app = App::new();
        app.insert_resource(Grass(false)).init_resource::<Switched>();
        add_setting(
            &mut app,
            Setting { key: "grass", group: "Test", label: "Row", note: "On: a row.", switches: "", get: |w| w.resource::<Grass>().0, set: |w, on| w.resource_mut::<Grass>().0 = on, slider: None },
        );
        let world = app.world_mut();
        world.resource_mut::<Switched>().flip(Toggle::Grass);
        world.resource_mut::<Switched>().flip(Toggle::Sky);
        assert_eq!(flip(world, 0), Some(true));
        assert_eq!(world.resource::<Switched>().args(None), ["--console-toggles=ts"]);
    }

    /// Toggles waiting under the main menu go on to the next run, unless the page took them.
    #[test]
    fn waiting_toggles_go_on() {
        let mut waiting = Carried::parse("tgm,tcl,tg");
        assert_eq!(Switched::default().args(Some(&waiting)), ["--console-toggles=tgm,tcl,tg"]);
        waiting.page_took("grass");
        let mut s = Switched::default();
        s.flip(Toggle::Collision);
        assert_eq!(s.args(Some(&waiting)), ["--console-toggles=tgm"], "collision switched back");
    }

    /// Without a save the toggles wait while the main menu is open.
    #[test]
    fn a_new_game_takes_the_toggles_after_the_menu() {
        let mut world = World::new();
        world.insert_resource(ScriptState::over_no_plugins());
        world.insert_resource(Carried::parse("tai"));
        world.insert_resource(crate::main_menu::MainMenuStart);
        new_game(&mut world);
        assert!(world.contains_resource::<Carried>(), "the menu is still to open");
        world.remove_resource::<crate::main_menu::MainMenuStart>();
        new_game(&mut world);
        assert!(!world.contains_resource::<Carried>());
        assert!(world.resource::<ScriptState>().rt.as_ref().unwrap().game.toggles.actors_ai_off);
    }

    /// The restored game has the toggles again, and the engine is asked for its part.
    #[test]
    fn the_restored_game_takes_the_toggles() {
        for god_off_on_load in [false, true] {
            let mut world = World::new();
            let mut tweaks = crate::tweaks::TweakSettings::default();
            tweaks.game.god_mode_off_on_load = god_off_on_load;
            world.insert_resource(tweaks);
            world.insert_resource(ScriptState::over_no_plugins());
            world.insert_resource(Carried::parse("tgm,tai,tcl,tm"));
            switch_again(&mut world);
            assert!(!world.contains_resource::<Carried>(), "once");
            let game = &world.resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert!(game.toggles.actors_ai_off && game.ui.camera.menus_hidden);
            assert_eq!(game.toggles.god_mode, !god_off_on_load, "the tweak ends god mode");
            let rest = [Toggle::ActorsAI, Toggle::Collision, Toggle::Menus];
            assert_eq!(game.toggles.asked.iter().filter(|&&t| t != Toggle::GodMode).copied().collect::<Vec<_>>(), rest);
        }
    }

    #[test]
    fn every_toggles_word_reads_back() {
        for (t, word, _) in TOGGLES {
            let mut s = Switched::default();
            s.flip(t);
            let args = s.args(None);
            assert_eq!(args, [format!("{ARG}={word}")]);
            assert_eq!(Carried::parse(args[0].split_once('=').unwrap().1), Carried(vec![t]));
        }
    }
}
