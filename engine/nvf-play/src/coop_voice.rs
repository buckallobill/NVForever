//! Shared state types for co-op proximity voice chat (`nvf-coop-voice` implements the
//! Opus codec, microphone capture, jitter buffer, and spatial playout plugin).

use std::collections::BTreeSet;

use bevy::prelude::*;

/// How the microphone is opened to the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TalkMode {
    /// Sent while the "Voice: Push to Talk" control is held.
    #[default]
    PushToTalk,
    /// Sent while the voice is over the threshold, and for `HANG_FRAMES` after.
    OpenMic,
}

impl TalkMode {
    pub const ALL: [TalkMode; 2] = [TalkMode::PushToTalk, TalkMode::OpenMic];

    pub fn name(self) -> &'static str {
        match self {
            TalkMode::PushToTalk => "Push to Talk",
            TalkMode::OpenMic => "Open Mic",
        }
    }

    pub fn from_index(i: i64) -> TalkMode {
        TalkMode::ALL.get(i.max(0) as usize).copied().unwrap_or_default()
    }

    pub fn index(self) -> i64 {
        TalkMode::ALL.iter().position(|&m| m == self).unwrap_or(0) as i64
    }
}

/// The default Open Mic threshold, on the level meter's scale (0 to 1; the meter shows the
/// square root of the frame's level, so the quiet end has room) [design].
pub const DEFAULT_THRESHOLD: f32 = 0.2;

/// One encoded frame of the local player's microphone, for the lane to send.
#[derive(Message, Clone, Debug)]
pub struct VoiceOut {
    pub data: Vec<u8>,
}

/// One frame the lane took from another player, in order, late ones already dropped.
#[derive(Message, Clone, Debug)]
pub struct VoiceIn {
    pub player: u8,
    pub seq: u16,
    pub data: Vec<u8>,
}

/// The voice chat settings, this player's own and the host's rule as it stands here.
#[derive(Resource, Clone, Debug)]
pub struct VoiceChat {
    /// Voice Chat: off until the player turns it on.
    pub enabled: bool,
    /// The microphone's name; empty: the system's default.
    pub device: String,
    /// The microphones as last listed (the first is the default).
    pub devices: Vec<String>,
    pub mode: TalkMode,
    /// Open Mic's threshold, on the level meter's scale (0 to 1).
    pub threshold: f32,
    /// Mic Volume: a part of full, 0 to 1; the sound is multiplied by twice that (so a half
    /// is as the device gives it).
    pub mic_volume: f32,
    /// Voice Volume: how loud the others are to this player (0 to 1).
    pub voice_volume: f32,
    /// Players muted by this player (their co-op ids), this game only.
    pub muted: BTreeSet<u8>,
}

impl Default for VoiceChat {
    fn default() -> Self {
        VoiceChat {
            enabled: false,
            device: String::new(),
            devices: Vec::new(),
            mode: TalkMode::PushToTalk,
            threshold: DEFAULT_THRESHOLD,
            mic_volume: 0.5,
            voice_volume: 1.0,
            muted: BTreeSet::new(),
        }
    }
}

impl VoiceChat {
    /// The gain Mic Volume gives.
    pub fn mic_gain(&self) -> f32 {
        self.mic_volume.clamp(0.0, 1.0) * 2.0
    }

    pub fn toggle_mute(&mut self, player: u8) -> bool {
        if !self.muted.remove(&player) {
            self.muted.insert(player);
            return true;
        }
        false
    }
}

/// What the sending and hearing are doing now, for the settings page, the icons and the log.
#[derive(Resource, Default, Debug, Clone)]
pub struct VoiceStatus {
    /// The input level, 0 to 1 on the meter's scale.
    pub meter: f32,
    /// Frames are being sent now.
    pub sending: bool,
    /// The players heard talking now (their ids).
    pub speaking: BTreeSet<u8>,
    /// The microphone that is open.
    pub device: Option<String>,
    /// Why no microphone is open.
    pub error: Option<String>,
}
