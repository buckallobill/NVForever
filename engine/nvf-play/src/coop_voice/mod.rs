//! Co-op proximity voice chat, the audio half (#5224, docs/design/coop-voice.md).
//!
//! The network lane is `nvf_coop::voice`, which `nvforever` bridges to [`VoiceOut`] and
//! [`VoiceIn`]. Everything here is NVForever's own [design]; the original has no co-op and
//! no voice chat.
//!
//! - **Sending** ([`send`]): while Voice Chat is on in a co-op game, the microphone
//!   ([`capture`]) is cut into 20 ms frames, turned up by Mic Volume, let through by the
//!   talk mode ([`talk`]: Push to Talk, or Open Mic over a threshold with a hang time),
//!   Opus-encoded ([`codec`]) and written as [`VoiceOut`].
//! - **Hearing** ([`hear`]): each [`VoiceIn`] goes to its speaker's jitter buffer
//!   ([`jitter`]), 20 ms ticks decode what it releases (or conceal or recover what was lost)
//!   into the speaker's [`stream::VoiceLine`]. A speaker who is talking and in range gets a
//!   sound at their head: `sfx::Panned` over the line, so it is panned for the listener
//!   and runs through the room's reverb ([`crate::reverb`]) like any world sound, its
//!   loudness the distance falloff to the host's Voice Range, times Voice Volume, nothing
//!   when muted. A speaker in another place is not heard.
//! - **Off by default**: Voice Chat starts off, every other row at a plain value, and
//!   Push to Talk on B (V is the original's VATS key, and a binding never shares a key).
//!
//! Test aid (unattended runs only; no effect unless set): `NVF_PLAY_TEST_VOICE=<file.wav>`
//! feeds the file, looped, in place of the microphone and sends it as if Push to Talk were
//! held, with Voice Chat on, so a host and a guest can be checked without anyone talking.

pub mod capture;
pub mod codec;
pub mod icon;
pub mod jitter;
pub mod settings;
pub mod stream;
pub mod talk;

use std::collections::{BTreeSet, HashMap};

use bevy::prelude::*;

use crate::audio_out::{stop_sound, AddAudioSource, KeepsSpeed, SoundCategory, StopReason};
use crate::bindings::{keys_with_pad, pad_binding_held, Control, ControlInput};
use crate::coop_mates::SocialMates;
use crate::pad::{binding::PadBinding, PadInput};
use crate::player::Player;
use crate::sfx::{Panned, SecondListener, SoundAt};
use jitter::{JitterBuffer, Playout};
use stream::{distance_gain, VoiceLine, VoiceStream};
use talk::{Gate, Meter, TalkMode};

/// The most bytes an encoded frame may take on the lane (`nvf_coop::voice::VOICE_FRAME_MAX`).
pub const VOICE_FRAME_MAX: usize = codec::MAX_PACKET;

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

/// The Lobby menu row that holds the range (`crate::lobby_settings`).
pub const ROW: &str = "coop-voice-range";

/// How far a voice carries: the host's rule [design], a row of the Lobby menu. Game units (about 70 to the metre).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VoiceRange {
    Short,
    #[default]
    Normal,
    Long,
    Far,
}

impl VoiceRange {
    pub const ALL: [VoiceRange; 4] = [VoiceRange::Short, VoiceRange::Normal, VoiceRange::Long, VoiceRange::Far];

    pub fn units(self) -> f32 {
        match self {
            VoiceRange::Short => 1500.0,
            VoiceRange::Normal => 2500.0,
            VoiceRange::Long => 4000.0,
            VoiceRange::Far => 6500.0,
        }
    }

    /// The range named `name` (a choice of the Lobby menu's `coop-voice-range` row); the
    /// default, Normal, for any other word.
    pub fn named(name: &str) -> VoiceRange {
        VoiceRange::ALL.iter().copied().find(|r| r.name() == name).unwrap_or_default()
    }

    /// The range in use: the host's row of the Lobby menu (a guest's copy is the host's).
    pub fn of(settings: Option<&crate::lobby_settings::LobbySettings>) -> VoiceRange {
        settings.map_or_else(VoiceRange::default, |s| VoiceRange::named(&s.choice(ROW)))
    }

    pub fn name(self) -> &'static str {
        match self {
            VoiceRange::Short => "Short",
            VoiceRange::Normal => "Normal",
            VoiceRange::Long => "Long",
            VoiceRange::Far => "Far",
        }
    }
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
            threshold: talk::DEFAULT_THRESHOLD,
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

/// The speaker's head over its feet when its puppet's head is not known (game units).
const HEAD_ABOVE_FEET: f32 = 125.0;
/// A speaker is "talking" for this long after its last played frame (seconds) [design].
const SPEAKING_HOLD: f32 = 0.3;
/// A speaker's sound is stopped after this long without a voice or out of range (seconds).
const STOP_AFTER: f32 = 1.0;
/// Most 20 ms ticks played in one game frame, so a stall does not decode a burst [design].
const MAX_TICKS: u32 = 5;

/// What the test aid feeds in place of the microphone: the WAV file's frames.
struct TestMic {
    frames: Vec<Vec<f32>>,
    started: Option<f32>,
    sent: u64,
}

fn test_mic() -> Option<&'static std::sync::Mutex<TestMic>> {
    static MIC: std::sync::OnceLock<Option<std::sync::Mutex<TestMic>>> = std::sync::OnceLock::new();
    MIC.get_or_init(|| {
        let path = std::env::var_os("NVF_PLAY_TEST_VOICE")?;
        match load_wav(std::path::Path::new(&path)) {
            Ok(frames) if !frames.is_empty() => {
                info!("co-op voice: test aid: {} frames ({:.1} s) of {} stand in for the microphone", frames.len(), frames.len() as f32 * 0.02, std::path::Path::new(&path).display());
                Some(std::sync::Mutex::new(TestMic { frames, started: None, sent: 0 }))
            }
            Ok(_) => {
                warn!("co-op voice: test aid: {} has no sound", std::path::Path::new(&path).display());
                None
            }
            Err(e) => {
                warn!("co-op voice: test aid: {}: {e}", std::path::Path::new(&path).display());
                None
            }
        }
    })
    .as_ref()
}

/// A WAV file as 48 kHz mono 20 ms frames.
pub fn load_wav(path: &std::path::Path) -> Result<Vec<Vec<f32>>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let decoder = rodio::Decoder::new(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
    let (rate, channels) = (rodio::Source::sample_rate(&decoder).get(), rodio::Source::channels(&decoder).get());
    let samples: Vec<f32> = decoder.collect();
    let mut conv = talk::Mono48::new(rate, channels);
    let mut frames = Vec::new();
    conv.push(&samples, |f| frames.push(f.to_vec()));
    Ok(frames)
}

/// A mute belongs to the player in a slot, not to the slot: it ends when that player leaves the
/// game (or the lobby ends), so whoever takes the id next is not muted.
fn forget_left(mates: Res<SocialMates>, mut chat: ResMut<VoiceChat>) {
    if chat.muted.is_empty() {
        return;
    }
    let me = mates.me.is_some();
    if !me || chat.muted.iter().any(|id| !mates.mates.iter().any(|m| m.id == *id)) {
        let keep: BTreeSet<u8> = if me { chat.muted.iter().copied().filter(|id| mates.mates.iter().any(|m| m.id == *id)).collect() } else { BTreeSet::new() };
        chat.muted = keep;
    }
}

/// The sending side's state, kept by [`send`].
#[derive(Default)]
struct Sender {
    capture: Option<capture::Capture>,
    /// The device name the capture was started for (the saved choice then).
    opened_for: String,
    encoder: Option<codec::Encoder>,
    gate: Gate,
    meter: Meter,
    retry_at: f32,
    sent: u64,
    announced: bool,
}

/// Whether the Push to Talk control is down this frame, on the device in use: its key, or its
/// controller binding as worked out (a press, a hold past the Hold time, a combo;
/// `crate::pad::resolver`). Split screen's second player runs this in its own game, which
/// reads that player's own controller (relayed to it) and its own bindings.
/// ([`ControlInput::held`] is something else: a screen or the kill camera holding the control
/// back from the player, which is false for a player pressing the button.)
fn push_to_talk_down(input: &ControlInput) -> bool {
    let control = Control::VoicePushToTalk;
    if !input.controller() {
        return input.pressed(control);
    }
    if keys_with_pad() && input.physical_pressed(control) {
        return true;
    }
    if !input.pad_pressed(control) {
        return false;
    }

    // The resolver can pulse a press on release or keep a combo active after its
    // modifier comes up. Voice needs the physical inputs to still be down.
    let down = |p| pad_binding_held(p, &input.pads, input.sticks.as_deref());
    down(input.bindings.pad(control))
        && match input.bindings.pad_binding(control) {
            Some(PadBinding::Combo { modifier, .. }) => down(Some(PadInput::Button(modifier))),
            _ => true,
        }
}

/// Microphone to [`VoiceOut`].
#[allow(clippy::too_many_arguments)]
fn send(
    time: Res<Time<Real>>,
    chat: Res<VoiceChat>,
    mates: Res<SocialMates>,
    input: ControlInput,
    mut status: ResMut<VoiceStatus>,
    mut out: MessageWriter<VoiceOut>,
    mut s: Local<Sender>,
) {
    let now = time.elapsed_secs();
    let test = test_mic();
    let active = (chat.enabled || test.is_some()) && mates.me.is_some();
    if !active {
        if s.capture.is_some() || status.sending || status.meter > 0.0 {
            s.capture = None;
            s.gate = Gate::default();
            *status = VoiceStatus { speaking: std::mem::take(&mut status.speaking), ..default() };
            info!("co-op voice: microphone closed");
        }
        return;
    }
    if s.encoder.is_none() {
        match codec::Encoder::new() {
            Ok(e) => s.encoder = Some(e),
            Err(e) => {
                if !std::mem::replace(&mut s.announced, true) {
                    warn!("co-op voice: {e}");
                }
                return;
            }
        }
    }
    // Frames this game: the test file's at the real rate, or the microphone's.
    let mut frames: Vec<Vec<f32>> = Vec::new();
    if let Some(t) = test {
        if let Ok(mut t) = t.lock() {
            let start = *t.started.get_or_insert(now);
            let due = ((now - start) * 50.0) as u64;
            while t.sent < due && frames.len() < 10 {
                let i = (t.sent % t.frames.len() as u64) as usize;
                frames.push(t.frames[i].clone());
                t.sent += 1;
            }
        }
    } else {
        // Another input device chosen: the old one closes and the new one opens.
        if s.capture.is_some() && s.opened_for != chat.device {
            s.capture = None;
            s.retry_at = 0.0;
            status.device = None;
            info!("co-op voice: input device changed");
        }
        if s.capture.is_none() && now >= s.retry_at {
            match capture::Capture::begin(&chat.device) {
                Ok(c) => {
                    s.opened_for = chat.device.clone();
                    s.capture = Some(c);
                }
                Err(e) => {
                    warn!("co-op voice: no microphone: {e}");
                    status.error = Some(e);
                    status.device = None;
                    s.retry_at = now + 5.0;
                }
            }
        }
        // A microphone still opening is waited for on later frames, never on this one.
        let opened = s.capture.as_mut().and_then(|c| c.poll().map(|r| r.map(|()| c.device.clone())));
        match opened {
            Some(Ok(device)) if status.device.as_deref() != Some(device.as_str()) => {
                info!("co-op voice: microphone {device} open");
                status.device = Some(device);
                status.error = None;
            }
            Some(Err(e)) => {
                warn!("co-op voice: no microphone: {e}");
                status.error = Some(e);
                status.device = None;
                s.capture = None;
                s.retry_at = now + 5.0;
            }
            _ => {}
        }
        if let Some(c) = s.capture.as_ref() {
            frames.extend(c.frames.try_iter().take(10));
        }
    }
    let held = test.is_some() || push_to_talk_down(&input);
    let gain = chat.mic_gain();
    for frame in frames {
        let mut pcm: Vec<i16> = Vec::with_capacity(frame.len());
        let mut loud = Vec::with_capacity(frame.len());
        for x in &frame {
            let v = (x * gain).clamp(-1.0, 1.0);
            loud.push(v);
            pcm.push(talk::to_i16(v));
        }
        let level = talk::rms(&loud).sqrt();
        s.meter.feed(talk::rms(&loud));
        let open = s.gate.open(chat.mode, level, chat.threshold, held);
        status.sending = open;
        if open {
            let Some(enc) = s.encoder.as_mut() else { continue };
            match enc.encode(&pcm) {
                Ok(data) => {
                    out.write(VoiceOut { data });
                    s.sent += 1;
                    if s.sent == 1 || s.sent.is_multiple_of(500) {
                        info!("co-op voice: sent {} frames", s.sent);
                    }
                }
                Err(e) => warn!("co-op voice: {e}"),
            }
        }
    }
    status.meter = s.meter.value;
}

/// One remote player as heard here.
struct Remote {
    jitter: JitterBuffer,
    decoder: codec::Decoder,
    line: VoiceLine,
    /// Real seconds not yet played out in 20 ms ticks.
    owed: f32,
    /// When a frame last played (real seconds).
    heard_at: f32,
    /// The sound at the speaker's head.
    entity: Option<Entity>,
    /// The room's reverb the sound was started in.
    room: Option<&'static str>,
    /// Since when the voice has not been wanted (real seconds), for [`STOP_AFTER`].
    unwanted_since: Option<f32>,
    frames: u64,
    announced: bool,
}

/// Every remote player's voice.
#[derive(Resource, Default)]
pub struct Remotes {
    by_player: HashMap<u8, Remote>,
}

/// The mark of a speaker's sound.
#[derive(Component)]
pub struct VoiceSound {
    pub player: u8,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn hear(
    mut commands: Commands,
    time: Res<Time<Real>>,
    chat: Res<VoiceChat>,
    mates: Res<SocialMates>,
    heads: Option<Res<crate::emotes::MateHeads>>,
    player: Option<Res<Player>>,
    second: Option<Res<SecondListener>>,
    room: Option<Res<crate::reverb::RoomReverb>>,
    sfx: Option<Res<crate::sfx::SfxSettings>>,
    lobby: Option<Res<crate::lobby_settings::LobbySettings>>,
    mut incoming: MessageReader<VoiceIn>,
    mut remotes: ResMut<Remotes>,
    mut status: ResMut<VoiceStatus>,
    mut assets: ResMut<Assets<Panned<VoiceStream>>>,
    mut sounds: Query<&mut SoundAt, With<VoiceSound>>,
) {
    let now = time.elapsed_secs();
    let dt = time.delta_secs().min(0.25);
    let listening = chat.enabled && mates.me.is_some();
    for m in incoming.read() {
        // Voice Chat off: nothing is heard; a muted player's frames are not even kept.
        if !listening || Some(m.player) == mates.me || chat.muted.contains(&m.player) {
            continue;
        }
        if m.data.is_empty() || m.data.len() > VOICE_FRAME_MAX {
            continue;
        }
        let r = match remotes.by_player.entry(m.player) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => {
                let Ok(decoder) = codec::Decoder::new() else { continue };
                v.insert(Remote { jitter: JitterBuffer::new(), decoder, line: VoiceLine::default(), owed: 0.0, heard_at: f32::MIN, entity: None, room: None, unwanted_since: None, frames: 0, announced: false })
            }
        };
        r.jitter.push(m.seq, m.data.clone());
    }
    let eye = player.as_deref().map(Player::eye);
    let range = VoiceRange::of(lobby.as_deref()).units();
    let mut speaking = BTreeSet::new();
    let preset = room.as_deref().and_then(|r| r.preset.as_ref());
    let reverb_on = sfx.as_deref().is_none_or(|s| s.reverb);
    for (&id, r) in remotes.by_player.iter_mut() {
        let mate = mates.mates.iter().find(|m| m.id == id);
        let muted = chat.muted.contains(&id);
        // Where the voice is, and how loud it is here.
        let at = mate.map(|m| heads.as_deref().and_then(|h| h.0.get(&m.reference)).copied().unwrap_or([m.feet[0], m.feet[1], m.feet[2] + HEAD_ABOVE_FEET]));
        let here = mate.is_some_and(|m| m.here && !m.lost);
        let gain = match (at, eye) {
            (Some(at), Some(eye)) if here && !muted && listening => {
                let d = crate::sfx::heard_distance(eye, second.as_deref(), at);
                distance_gain(d, range) * chat.voice_volume.clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        // Play out in 20 ms ticks.
        r.owed += dt;
        let mut ticks = 0;
        while r.owed >= 0.02 && ticks < MAX_TICKS {
            r.owed -= 0.02;
            ticks += 1;
            let frame = match r.jitter.pop() {
                Playout::Frame(p) => r.decoder.decode(&p),
                Playout::Recover(p) => r.decoder.recover(&p),
                Playout::Conceal => r.decoder.conceal(),
                Playout::Silence => continue,
            };
            match frame {
                Ok(pcm) => {
                    r.heard_at = now;
                    r.frames += 1;
                    if r.entity.is_some() {
                        let f: Vec<f32> = pcm.iter().map(|&s| s as f32 / 32768.0).collect();
                        r.line.push(&f);
                    }
                }
                Err(e) => debug!("co-op voice: player {id}: {e}"),
            }
        }
        r.owed = r.owed.min(0.1);
        let talking = now - r.heard_at < SPEAKING_HOLD;
        if talking && !muted && listening {
            speaking.insert(id);
        }
        r.line.set_gain(gain);
        let wanted = talking && gain > 0.0;
        if wanted {
            r.unwanted_since = None;
        } else if r.unwanted_since.is_none() {
            r.unwanted_since = Some(now);
        }
        let room_name = preset.filter(|_| reverb_on).map(|p| p.name);
        match r.entity {
            None if wanted => {
                let (Some(at), Some(p)) = (at, player.as_deref()) else { continue };
                let place = SoundAt::new(at, Some(p), second.as_deref());
                let send = crate::reverb::for_voice(preset, reverb_on, true, true);
                let handle = assets.add(Panned { inner: VoiceStream(r.line.clone()), pan: place.pan.clone(), reverb: send, voice_filter: false, intercom_eq: false });
                let e = commands.spawn((AudioPlayer::<Panned<VoiceStream>>(handle), PlaybackSettings::DESPAWN, place, VoiceSound { player: id }, SoundCategory::Voice, KeepsSpeed)).id();
                r.entity = Some(e);
                r.room = room_name;
                if !std::mem::replace(&mut r.announced, true) {
                    info!(
                        "co-op voice: hearing player {id}{} at {:.0} units (range {:.0}), gain {gain:.2}, reverb {}",
                        mate.map(|m| format!(" ({})", m.name)).unwrap_or_default(),
                        eye.map(|e| crate::sfx::heard_distance(e, second.as_deref(), at)).unwrap_or(0.0),
                        range,
                        room_name.unwrap_or("none")
                    );
                }
            }
            Some(e) => {
                if let (Some(at), Ok(mut s)) = (at, sounds.get_mut(e)) {
                    s.at = at;
                }
                // The room changed under a long speech: start again in the new one.
                let stale = r.room != room_name;
                let gone = r.unwanted_since.is_some_and(|t| now - t > STOP_AFTER);
                if stale || gone {
                    stop_sound(&mut commands, e, StopReason::Voice);
                    r.entity = None;
                    r.line.set_gain(0.0);
                    if gone {
                        r.line = VoiceLine::default();
                    }
                }
            }
            None => {}
        }
    }
    // A player who left the game is forgotten with its sound.
    remotes.by_player.retain(|id, r| {
        let there = mates.mates.iter().any(|m| m.id == *id);
        if !there {
            if let Some(e) = r.entity {
                stop_sound(&mut commands, e, StopReason::Voice);
            }
        }
        there || r.jitter.active()
    });
    if status.speaking != speaking {
        status.speaking = speaking;
    }
}

pub struct CoopVoicePlugin;

impl Plugin for CoopVoicePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VoiceChat>()
            .init_resource::<VoiceStatus>()
            .init_resource::<Remotes>()
            .add_message::<VoiceOut>()
            .add_message::<VoiceIn>()
            .add_audio_source::<Panned<VoiceStream>>()
            .add_systems(Update, (forget_left, send, hear).chain().in_set(crate::PlaySet::Ui));
        settings::register(app);
        icon::build(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_chat_is_off_by_default_with_plain_values() {
        let c = VoiceChat::default();
        assert!(!c.enabled, "nothing is added without the player's choice");
        assert_eq!(c.mode, TalkMode::PushToTalk);
        assert!(c.device.is_empty(), "the default microphone");
        assert!((c.mic_gain() - 1.0).abs() < 1e-6, "the microphone as it is");
        assert_eq!(c.voice_volume, 1.0);
        assert!(c.muted.is_empty());
    }

    #[test]
    fn mute_toggles_per_player() {
        let mut c = VoiceChat::default();
        assert!(c.toggle_mute(2));
        assert!(c.muted.contains(&2));
        assert!(!c.toggle_mute(2));
        assert!(c.muted.is_empty());
    }

    #[test]
    fn a_mute_ends_when_the_player_leaves() {
        use crate::coop_mates::Mate;
        let mut app = App::new();
        app.init_resource::<VoiceChat>().init_resource::<SocialMates>().add_systems(Update, forget_left);
        app.world_mut().resource_mut::<SocialMates>().me = Some(1);
        app.world_mut().resource_mut::<SocialMates>().mates = vec![Mate { id: 2, ..default() }, Mate { id: 3, ..default() }];
        app.world_mut().resource_mut::<VoiceChat>().muted = [2, 3].into();
        app.update();
        assert_eq!(app.world().resource::<VoiceChat>().muted.len(), 2, "both still here");
        app.world_mut().resource_mut::<SocialMates>().mates.retain(|m| m.id != 2);
        app.update();
        assert_eq!(app.world().resource::<VoiceChat>().muted, [3].into(), "player 2 left, so its slot's mute ended");
        app.world_mut().resource_mut::<SocialMates>().me = None;
        app.update();
        assert!(app.world().resource::<VoiceChat>().muted.is_empty(), "the lobby ended");
    }

    #[test]
    fn the_range_is_the_lobby_rows_choice() {
        assert_eq!(VoiceRange::of(None), VoiceRange::Normal);
        let mut l = crate::lobby_settings::LobbySettings::default();
        assert_eq!(VoiceRange::of(Some(&l)), VoiceRange::Normal, "the row's default");
        l.set_host(Some(vec![(ROW.to_string(), "Far".to_string())]));
        assert_eq!(VoiceRange::of(Some(&l)), VoiceRange::Far, "a guest hears the host's range");
        assert_eq!(VoiceRange::named("Everywhere"), VoiceRange::Normal);
    }

    #[test]
    fn ranges_grow_and_have_names() {
        let mut last = 0.0;
        for r in VoiceRange::ALL {
            assert!(r.units() > last);
            last = r.units();
            assert!(!r.name().is_empty());
        }
    }

    #[derive(Resource, Default)]
    struct Talking(bool);

    fn read(input: ControlInput, mut talking: ResMut<Talking>) {
        talking.0 = push_to_talk_down(&input);
    }

    /// A game with the bindings `b` and one controller, as the voice's sender reads them.
    fn talk_game(b: crate::bindings::Bindings) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Time<Real>>()
            .insert_resource(b)
            .init_resource::<crate::pad::StickButtons>()
            .init_resource::<crate::pad::resolver::PadResolver>()
            .init_resource::<Talking>()
            .add_systems(PreUpdate, crate::pad::resolver::resolve)
            .add_systems(Update, read);
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        app.update();
        (app, pad)
    }

    fn talking(app: &App) -> bool {
        app.world().resource::<Talking>().0
    }

    /// Push to Talk on a controller: the bound button held opens the microphone, and it closes
    /// when the button is let go (the sender used to ask [`ControlInput::held`], the game's
    /// hold on a control, so no button ever opened it).
    #[test]
    fn push_to_talk_is_down_while_its_controller_button_is_held() {
        use crate::bindings::{Bindings, InputDevice};
        let mut b = Bindings::game_defaults();
        b.device = InputDevice::Controller;
        b.set_pad_binding(Control::VoicePushToTalk, Some(PadBinding::Press(PadInput::Button(GamepadButton::RightThumb))));
        let (mut app, pad) = talk_game(b);
        assert!(!talking(&app), "nothing held");
        app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().press(GamepadButton::RightThumb);
        app.update();
        assert!(talking(&app), "the bound button is down");
        app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().clear();
        app.update();
        assert!(talking(&app), "still held on the next frame");
        app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().release(GamepadButton::RightThumb);
        app.update();
        assert!(!talking(&app), "let go");
    }

    #[test]
    fn push_to_talk_on_a_combo_modifier_sends_while_held() {
        use crate::bindings::{Bindings, InputDevice};
        use GamepadButton::{LeftTrigger, RightThumb};

        let mut b = Bindings::game_defaults();
        b.device = InputDevice::Controller;
        b.rebind_pad_binding(Control::VoicePushToTalk, PadBinding::Press(PadInput::Button(LeftTrigger)));
        b.rebind_pad_binding(Control::TogglePov, PadBinding::Combo { modifier: LeftTrigger, button: RightThumb });
        let (mut app, pad) = talk_game(b);

        app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().press(LeftTrigger);
        app.update();
        assert!(!talking(&app), "inside the combo window");
        app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().clear();
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(std::time::Duration::from_secs(1));
        app.update();
        assert!(talking(&app), "held past the combo window");
        app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().release(LeftTrigger);
        app.update();
        assert!(!talking(&app), "released after talking");
    }

    #[test]
    fn push_to_talk_ignores_a_shared_press_pulse_on_release() {
        use crate::bindings::{Bindings, InputDevice};
        use GamepadButton::Select;

        let mut b = Bindings::game_defaults();
        b.device = InputDevice::Controller;
        b.rebind_pad_binding(Control::VoicePushToTalk, PadBinding::Press(PadInput::Button(Select)));
        b.rebind_pad_binding(Control::Rest, PadBinding::Hold(Select));
        let (mut app, pad) = talk_game(b);

        app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().press(Select);
        app.update();
        assert!(!talking(&app), "the press is deferred by the shared hold");
        let mut gamepad = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
        gamepad.digital_mut().clear();
        gamepad.digital_mut().release(Select);
        app.update();
        assert!(!talking(&app), "a release pulse must not transmit");
    }

    #[test]
    fn push_to_talk_combo_stops_when_either_button_is_released() {
        use crate::bindings::{Bindings, InputDevice};
        use GamepadButton::{LeftTrigger, RightThumb};

        for released in [LeftTrigger, RightThumb] {
            let mut b = Bindings::game_defaults();
            b.device = InputDevice::Controller;
            b.rebind_pad_binding(Control::VoicePushToTalk, PadBinding::Combo { modifier: LeftTrigger, button: RightThumb });
            let (mut app, pad) = talk_game(b);

            let mut gamepad = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
            gamepad.digital_mut().press(LeftTrigger);
            gamepad.digital_mut().press(RightThumb);
            app.update();
            assert!(talking(&app), "both buttons are down");
            let mut gamepad = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
            gamepad.digital_mut().clear();
            gamepad.digital_mut().release(released);
            app.update();
            assert!(!talking(&app), "released {released:?}");
        }
    }

    /// The same on the keyboard (B at first), and a controller's other buttons do not open it.
    #[test]
    fn push_to_talk_is_down_while_its_key_is_held() {
        use crate::bindings::Bindings;
        let (mut app, pad) = talk_game(Bindings::game_defaults());
        assert!(!talking(&app));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyB);
        app.update();
        assert!(talking(&app), "B held");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::KeyB);
        app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().press(GamepadButton::South);
        app.update();
        assert!(!talking(&app), "B let go; a controller button does nothing on the keyboard's device");
    }

    #[test]
    fn the_lane_frame_limit_is_the_codecs() {
        assert_eq!(VOICE_FRAME_MAX, 512);
    }

    /// A received voice's playback asset follows its speaker and the Sound occlusion setting.
    #[test]
    fn a_voice_behind_a_wall_is_muffled_only_with_sound_occlusion_on() {
        use crate::audio_decide::AudioPipeline;
        use crate::coop_mates::Mate;
        use crate::occlusion::{occlude, Occlusion};
        use crate::phys::PhysState;
        use crate::sfx::SfxSettings;
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use fnv_phys::{layers, PhysParams, PhysWorld};

        // A static wall across the x axis: x 490 to 510, y -400 to 400, z -300 to 500.
        let mut world = PhysWorld::new(PhysParams::default());
        let wall = CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer: layers::STATIC,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents: [10.0, 400.0, 400.0] }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        world.add_ref(&fnv_phys::RefPose { form_id: 1, position: [500.0, 0.0, 100.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, &[wall]);
        let mut phys = PhysState::default();
        *phys.world = world;
        let player = Player { heading: 0.0, pitch: 0.0, eye_height: 64.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
        let mut app = App::new();
        app.insert_resource(phys)
            .insert_resource(player)
            .init_resource::<Time<Real>>()
            .init_resource::<SfxSettings>()
            .init_resource::<Occlusion>()
            .init_resource::<AudioPipeline>()
            .init_resource::<Remotes>()
            .init_resource::<VoiceStatus>()
            .init_resource::<Assets<Panned<VoiceStream>>>()
            .insert_resource(VoiceChat { enabled: true, ..default() })
            .insert_resource(SocialMates {
                me: Some(1),
                mates: vec![Mate { id: 2, here: true, feet: [1000.0, 0.0, 0.0], ..default() }],
                ..default()
            })
            .add_message::<VoiceIn>()
            .add_systems(Update, hear)
            .add_systems(PostUpdate, occlude);

        let mut encoder = codec::Encoder::new().unwrap();
        for seq in 0..u16::try_from(jitter::TARGET + 2).unwrap() {
            let data = encoder.encode(&[0; codec::FRAME]).unwrap();
            app.world_mut().write_message(VoiceIn { player: 2, seq, data });
        }
        let tick = |app: &mut App| {
            app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_millis(20));
            app.update();
        };

        tick(&mut app);
        let entity = app.world().resource::<Remotes>().by_player[&2].entity.unwrap();
        let audio = app.world().get::<AudioPlayer<Panned<VoiceStream>>>(entity).unwrap();
        let assets = app.world().resource::<Assets<Panned<VoiceStream>>>();
        let pan = assets.get(&audio.0).unwrap().pan.clone();
        assert_eq!(pan.muffle(), 0.0, "off by default: clear behind the wall");

        app.world_mut().resource_mut::<SfxSettings>().occlusion = true;
        tick(&mut app);
        assert_eq!(pan.muffle(), 1.0, "behind the wall: muffled");

        app.world_mut().resource_mut::<SocialMates>().mates[0].feet[0] = -1000.0;
        tick(&mut app);
        assert_eq!(pan.muffle(), 0.0, "the same voice in open air: clear");

        app.world_mut().resource_mut::<SocialMates>().mates[0].feet[0] = 1000.0;
        tick(&mut app);
        assert_eq!(pan.muffle(), 1.0, "back behind the wall: muffled");

        app.world_mut().resource_mut::<SfxSettings>().occlusion = false;
        tick(&mut app);
        assert_eq!(pan.muffle(), 0.0, "switched off behind the wall: clear again");
    }

    #[test]
    fn two_players_exchange_speech_in_both_directions_over_codec_and_jitter() {
        use bevy::audio::Decodable;
        // Two independent voice peers speaking simultaneously in opposite directions:
        // host (player 1, 200 Hz voiced carrier) <-> guest (player 2, 330 Hz voiced carrier),
        // exercising Encoder -> JitterBuffer -> Decoder -> VoiceLine -> VoiceStreamDecoder,
        // including single-frame loss (FEC recovery) and two-frame loss (PLC + FEC recovery).
        let voiced = |freq: f32, frame_no: usize| -> Vec<i16> {
            (0..codec::FRAME)
                .map(|i| {
                    let t = (frame_no * codec::FRAME + i) as f32 / codec::RATE as f32;
                    ((t * freq * std::f32::consts::TAU).sin() * (0.6 + 0.3 * (t * 5.0 * std::f32::consts::TAU).sin()) * 12000.0) as i16
                })
                .collect()
        };
        let mut p1_enc = codec::Encoder::new().unwrap();
        let mut p2_enc = codec::Encoder::new().unwrap();
        let mut p1_jb = JitterBuffer::new();
        let mut p2_jb = JitterBuffer::new();
        let mut p1_dec = codec::Decoder::new().unwrap();
        let mut p2_dec = codec::Decoder::new().unwrap();
        let p1_line = VoiceLine::default();
        let p2_line = VoiceLine::default();
        p1_line.set_gain(1.0);
        p2_line.set_gain(1.0);
        let mut p1_stream = VoiceStream(p1_line.clone()).decoder();
        let mut p2_stream = VoiceStream(p2_line.clone()).decoder();

        let mut p1_decoded = 0usize;
        let mut p2_decoded = 0usize;
        let mut p1_recovered_ok = 0usize;
        let mut p2_recovered_ok = 0usize;
        let mut p1_concealed_ok = 0usize;
        let mut p1_heard = Vec::new();
        let mut p2_heard = Vec::new();
        for seq in 0u16..40 {
            let pkt_1_to_2 = p1_enc.encode(&voiced(200.0, seq as usize)).unwrap();
            let pkt_2_to_1 = p2_enc.encode(&voiced(330.0, seq as usize)).unwrap();
            assert!(!pkt_1_to_2.is_empty() && pkt_1_to_2.len() <= VOICE_FRAME_MAX);
            assert!(!pkt_2_to_1.is_empty() && pkt_2_to_1.len() <= VOICE_FRAME_MAX);

            // Drop seq 15 on P1->P2 (FEC recovery), and seq 20..=21 on P2->P1 (PLC + FEC).
            if seq != 15 {
                p2_jb.push(seq, pkt_1_to_2);
            }
            if seq != 20 && seq != 21 {
                p1_jb.push(seq, pkt_2_to_1);
            }

            let step = |jb: &mut JitterBuffer,
                        dec: &mut codec::Decoder,
                        line: &VoiceLine,
                        stream: &mut stream::VoiceStreamDecoder,
                        count: &mut usize,
                        recovered_ok: &mut usize,
                        concealed_ok: &mut usize,
                        heard: &mut Vec<f32>| {
                let samples = match jb.pop() {
                    Playout::Frame(p) => dec.decode(&p).expect("peer Opus frame must decode cleanly"),
                    Playout::Recover(p) => {
                        let s = dec.recover(&p).expect("peer FEC recovery must succeed");
                        let frame_energy: f64 = s.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>() / s.len() as f64;
                        assert!(frame_energy > 100.0, "FEC recovered frame should carry speech energy ({frame_energy})");
                        *recovered_ok += 1;
                        s
                    }
                    Playout::Conceal => {
                        let s = dec.conceal().expect("peer PLC concealment must succeed");
                        let frame_energy: f64 = s.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>() / s.len() as f64;
                        assert!(frame_energy > 100.0, "PLC concealed frame should carry speech energy ({frame_energy})");
                        *concealed_ok += 1;
                        s
                    }
                    Playout::Silence => return,
                };
                let f32s: Vec<f32> = samples.iter().map(|&s| s as f32 / 32768.0).collect();
                line.push(&f32s);
                *count += 1;
                for _ in 0..codec::FRAME {
                    heard.push(stream.next().unwrap_or(0.0));
                }
            };
            step(&mut p2_jb, &mut p2_dec, &p2_line, &mut p2_stream, &mut p2_decoded, &mut p2_recovered_ok, &mut 0usize, &mut p2_heard);
            step(&mut p1_jb, &mut p1_dec, &p1_line, &mut p1_stream, &mut p1_decoded, &mut p1_recovered_ok, &mut p1_concealed_ok, &mut p1_heard);
        }

        assert!(p1_decoded >= 30, "player 1 decoded {p1_decoded} frames from player 2");
        assert!(p2_decoded >= 30, "player 2 decoded {p2_decoded} frames from player 1");
        assert!(p2_recovered_ok >= 1 && p2_jb.stats.recovered == p2_recovered_ok as u32, "player 2 FEC recovery: ok={p2_recovered_ok} stats={:?}", p2_jb.stats);
        assert!(
            p1_concealed_ok >= 1 && p1_recovered_ok >= 1 && p1_jb.stats.concealed == p1_concealed_ok as u32 && p1_jb.stats.recovered == p1_recovered_ok as u32,
            "player 1 PLC+FEC: concealed_ok={p1_concealed_ok} recovered_ok={p1_recovered_ok} stats={:?}",
            p1_jb.stats
        );

        let energy = |samples: &[f32]| -> f64 { samples.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / samples.len().max(1) as f64 };
        assert!(energy(&p1_heard) > 0.005, "player 1 heard non-silent speech from player 2: {}", energy(&p1_heard));
        assert!(energy(&p2_heard) > 0.005, "player 2 heard non-silent speech from player 1: {}", energy(&p2_heard));
    }
}
