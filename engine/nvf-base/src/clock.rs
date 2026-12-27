//! The pause menu's flag and the clock of real time spent while the game's clock stood
//! still. The systems that keep them are `nvf_play::pause`'s.

use bevy::prelude::*;

/// Real time spent while the virtual clock stood still, and this frame's share of it.
#[derive(Resource, Default, Debug)]
pub struct PlayClock {
    stopped: f32,
    frame: Option<f32>,
}

impl PlayClock {
    /// Real seconds spent so far while the virtual clock stood still.
    pub fn stopped_secs(&self) -> f32 {
        self.stopped
    }

    /// This frame's real time while the virtual clock stands still (capped at 0.25 s).
    pub fn frame_secs(&self) -> Option<f32> {
        self.frame
    }

    /// A new frame: the real time it takes while the virtual clock stands still (`None`
    /// while it runs). `nvf_play::pause`'s `tick_play_clock` calls it once a frame.
    pub fn begin_frame(&mut self, frame: Option<f32>) {
        self.frame = frame;
    }

    /// Count `secs` of real time as spent with the virtual clock standing still.
    pub fn count_stopped(&mut self, secs: f32) {
        self.stopped += secs;
    }

    /// A clock whose frame stood still for `secs` of real time (tests).
    pub fn frozen_frame(secs: f32) -> PlayClock {
        PlayClock { stopped: 0.0, frame: Some(secs) }
    }
}

/// Whether the pause menu is the open menu.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paused(pub bool);
