//! The control groups scripts have turned off. What the locks do to a frame's requests
//! is `nvf_play::control`'s (`ApplyLocks`, `enforce_locks`).

use bevy::prelude::*;

/// The control groups scripts have turned off with `DisablePlayerControls` and not yet
/// back on with `EnablePlayerControls` (docs/spec-notes/controls.md §5): the script
/// runtime's seven flags, copied here after each frame's scripts (`script::sync_locks`).
/// What each stops [documented: GECK wiki DisablePlayerControls, "Flag Definitions"]:
///
/// - `movement`: moving (and jumping, Auto Move [hypothesis]), activating world objects,
///   and the crosshair (`activate.rs`) and health (`combat.rs`) on the HUD.
/// - `pipboy`: opening the Pip-Boy (`menu.rs`).
/// - `fighting`: bringing up a weapon; a weapon that is out is put away.
/// - `pov`: third person; a third-person view goes back to first person.
/// - `looking`: turning the view (`player::mouse_look`).
/// - `rollover`: the prompt on world objects (`activate.rs`).
/// - `sneaking`: sneaking; a sneaking player stands up.
///
/// The keys are still read; `nvf_play::control::enforce_locks` strikes what is locked from the frame's
/// requests, so test aids that press controls are held like the keys.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ControlLocks {
    pub movement: bool,
    pub pipboy: bool,
    pub fighting: bool,
    pub pov: bool,
    pub looking: bool,
    pub rollover: bool,
    pub sneaking: bool,
}

/// The groups' places in the functions' parameter lists (and in `nvf_play::control::LockStats::held`).
pub mod group {
    pub const MOVEMENT: usize = 0;
    pub const PIPBOY: usize = 1;
    pub const FIGHTING: usize = 2;
    pub const POV: usize = 3;
    pub const LOOKING: usize = 4;
    pub const ROLLOVER: usize = 5;
    pub const SNEAKING: usize = 6;
    pub const NAMES: [&str; 7] = ["movement", "Pip-Boy", "fighting", "POV", "looking", "rollover text", "sneaking"];
}

impl ControlLocks {
    /// Every group locked.
    pub const ALL: ControlLocks = ControlLocks { movement: true, pipboy: true, fighting: true, pov: true, looking: true, rollover: true, sneaking: true };

    /// From the runtime's flags, in the functions' parameter order: movement, Pip-Boy,
    /// fighting, POV, looking, rollover text, sneaking.
    pub fn from_flags(f: [bool; 7]) -> ControlLocks {
        let [movement, pipboy, fighting, pov, looking, rollover, sneaking] = f;
        ControlLocks { movement, pipboy, fighting, pov, looking, rollover, sneaking }
    }

    pub fn flags(&self) -> [bool; 7] {
        [self.movement, self.pipboy, self.fighting, self.pov, self.looking, self.rollover, self.sneaking]
    }

    pub fn any(&self) -> bool {
        *self != ControlLocks::default()
    }

    /// The locked groups by name, in parameter order.
    pub fn names(&self) -> Vec<&'static str> {
        self.flags().into_iter().zip(group::NAMES).filter(|(on, _)| *on).map(|(_, n)| n).collect()
    }
}
