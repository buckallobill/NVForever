//! The launcher's settings page before the game has written its own (`crate::menu`): what each
//! row is (a switch, a slider's steps, a list's choices), its words and its default, so a
//! player can set things up before the first start [design: #9903].
//!
//! [`DEFAULT_MENU`] is generated from the game's own registry, built in a test without game
//! data (`engine/nvforever/src/settings/default_menu.rs`), which fails when a row's kind,
//! words or default no longer match the file and says how to write it again.

use crate::menu::Menu;
use crate::{COOP_TAB, TWEAKS_TAB};

/// The game's tabs the launcher shows, by their names in the game's table (`TAB_ORDER`), in
/// the game's order [design: owner 2026-11-16: Audio, Controls, NVF Features and Debug are
/// set in the game only].
pub const LAUNCHER_TABS: [&str; 6] = ["Gameplay", "Display", "Graphics", COOP_TAB, TWEAKS_TAB, "Code Mods"];

/// The generated file (module notes). Its version and table stamp are empty: it is this
/// build's by being built in.
const DEFAULT_MENU: &str = include_str!("../default-menu.json");

/// The rows [`DEFAULT_MENU`] holds no choices and no default of (or leaves out), as they come
/// from this PC, the game's files or the player's answer, and what the launcher says of each
/// while neither the INI nor its own lists give it a value.
pub const LEFT_OUT: &[(&str, &str)] = &[
    ("language", "The game takes Steam's language at its first start when it has it."),
    ("monitor", "The game starts on the main display. Another can be chosen on its own settings page."),
    ("quality", "The game works this out from the rows below and the game folder's preset files."),
    ("send-reports", "The game asks about this. Your answer can be changed here afterwards."),
    ("reports-delete", "Reports already sent are shown here once there are any."),
    ("coop-voice-input", "The game lists this PC's microphones on its own settings page."),
    ("tweak-level-sound-a", SOUNDS),
    ("tweak-level-sound-b", SOUNDS),
    ("tweak-discovered-sound", SOUNDS),
];

const SOUNDS: &str = "The game lists the sounds to choose from on its own settings page.";

/// The lists whose choices this PC decides, though the default is known: in [`DEFAULT_MENU`]
/// with no choices, so the launcher shows its own list.
pub const LISTS_OF_THIS_PC: [&str; 3] = ["resolution", crate::gpu::KEY, "fsr-library"];

/// Whether to send reports is asked by the game. Its row reads off until the player has
/// answered, which is no answer: the launcher never shows it as the row's default, or
/// switching it there would stand for a consent nobody was asked for.
pub const ASKED_BY_THE_GAME: &str = "send-reports";

/// Why the launcher has no value for row `key` ([`LEFT_OUT`]).
pub fn why_left_out(key: &str) -> Option<&'static str> {
    LEFT_OUT.iter().find(|(k, _)| *k == key).map(|(_, why)| *why)
}

/// The game's page as a fresh install has it, the launcher's tabs only.
pub fn default_menu() -> Menu {
    Menu::parse(DEFAULT_MENU).unwrap_or(Menu { version: String::new(), layout: String::new(), tabs: Vec::new() })
}
