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
//!   and runs through the room's reverb ([`nvf_play::reverb`]) like any world sound, its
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

use nvf_play::audio_out::{stop_sound, AddAudioSource, KeepsSpeed, SoundCategory, StopReason};
use nvf_play::bindings::{keys_with_pad, pad_binding_held, Control, ControlInput};
use nvf_play::coop_mates::SocialMates;
use nvf_play::pad::{binding::PadBinding, PadInput};
use nvf_play::player::Player;
use nvf_play::sfx::{Panned, SecondListener, SoundAt};
use jitter::{JitterBuffer, Playout};
use stream::{distance_gain, VoiceLine, VoiceStream};
use talk::{Gate, GateEdges, Meter};

/// The most bytes an encoded frame may take on the lane (`nvf_coop::voice::VOICE_FRAME_MAX`).
pub const VOICE_FRAME_MAX: usize = codec::MAX_PACKET;

pub use nvf_play::coop_voice::{TalkMode, VoiceChat, VoiceIn, VoiceOut, VoiceStatus, DEFAULT_THRESHOLD};

/// The Lobby menu row that holds the range (`nvf_play::lobby_settings`).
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
    pub fn of(settings: Option<&nvf_play::lobby_settings::LobbySettings>) -> VoiceRange {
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

/// The speaker's head over its feet when its puppet's head is not known (game units).
const HEAD_ABOVE_FEET: f32 = 125.0;
/// A speaker is "talking" for this long after its last played frame (seconds) [design].
const SPEAKING_HOLD: f32 = 0.3;
/// A speaker's sound is stopped after this long without a voice or out of range (seconds).
const STOP_AFTER: f32 = 1.0;
/// Most 20 ms ticks played in one game frame, so a stall does not decode a burst [design].
const MAX_TICKS: u32 = 5;
/// At most the lane's ten-packet burst per capture update (nvf_coop::voice::VOICE_BURST).
const CAPTURE_BATCH: usize = 10;
/// Duration of one codec frame [design].
const TICK_SECS: f32 = codec::FRAME as f32 / codec::RATE as f32;
/// Release a short run after one jitter target's worth of quiet [design].
const SHORT_RUN_WAIT: f32 = jitter::TARGET as f32 * TICK_SECS;

/// Keep enough decoded audio for another slow update. Only borrow packets already
/// in hand above the normal preroll, never predict a loss to build the cushion. The 100 ms
/// target, the 35 ms frame that raises it and the 5 s steps back down are ours [design].
struct Cushion {
    target: usize,
    steady: f32,
}

impl Default for Cushion {
    fn default() -> Self {
        Self { target: stream::PREROLL, steady: 0.0 }
    }
}

impl Cushion {
    fn refill_to(&self, ready: bool) -> usize {
        if ready { self.target } else { stream::PREROLL }
    }

    fn observe(&mut self, dt: f32) {
        // Leave room for the release ramp. A 100 ms target plus less than one
        // frame of rounding keeps the line below 120 ms.
        if dt * codec::RATE as f32 >= (stream::PREROLL - stream::RELEASE) as f32 {
            self.target = 5 * codec::FRAME;
            self.steady = 0.0;
        } else if self.target > stream::PREROLL {
            self.steady += dt;
            if self.steady >= 5.0 {
                self.target -= codec::FRAME;
                self.steady = 0.0;
            }
        }
    }
}

/// What the next 20 ms playout tick may do.
#[derive(Debug, PartialEq, Eq)]
enum Tick {
    /// Nothing more this frame.
    Stop,
    /// One tick of real time that has passed, spent from `owed`.
    Paced,
    /// A frame that is in hand, taken early to refill a ring that is below its preroll.
    Free,
}

/// Decides the next playout tick and spends its time. Ready frames can use time from a hitch
/// to refill the line. On a gap, spend one tick and discard any older whole ticks so late
/// packets still have a chance to arrive.
fn next_tick(owed: &mut f32, buffering: bool, full: bool, frame_ready: bool, can_refill: bool) -> Tick {
    if buffering && full {
        Tick::Stop
    } else if *owed >= TICK_SECS {
        if buffering && !frame_ready {
            *owed %= TICK_SECS;
        } else {
            *owed -= TICK_SECS;
        }
        Tick::Paced
    } else if buffering && frame_ready && can_refill {
        Tick::Free
    } else {
        Tick::Stop
    }
}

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
fn forget_left(
    mut commands: Commands,
    mates: Res<SocialMates>,
    mut chat: ResMut<VoiceChat>,
    mut remotes: ResMut<Remotes>,
    mut resets: MessageReader<VoiceReset>,
    mut restarting: Local<BTreeSet<u8>>,
) {
    for reset in resets.read() {
        if let Some(mut old) = remotes.by_player.remove(&reset.player) {
            old.retire_sound(&mut commands, reset.player, "voice reset");
        }
        if reset.left {
            chat.muted.remove(&reset.player);
            restarting.remove(&reset.player);
        } else if chat.muted.contains(&reset.player) {
            // restart_peer clears poses. The same player may be absent for many updates.
            restarting.insert(reset.player);
        }
    }
    let present = |id: &u8| mates.mates.iter().any(|m| m.id == *id);
    restarting.retain(|id| mates.me.is_some() && chat.muted.contains(id) && !present(id));
    let keep = |id: &u8| mates.me.is_some() && (present(id) || restarting.contains(id));
    if chat.muted.iter().any(|id| !keep(id)) {
        chat.muted.retain(keep);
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
    edges: GateEdges,
    meter: Meter,
    retry_at: f32,
    sent: u64,
    announced: bool,
}

/// Whether the Push to Talk control is down this frame, on the device in use: its key, or its
/// controller binding as worked out (a press, a hold past the Hold time, a combo;
/// `nvf_play::pad::resolver`). Split screen's second player runs this in its own game, which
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

impl Sender {
    /// The delayed frame and Open Mic hang belong to the input that produced them.
    fn reset_gate(&mut self) {
        self.gate = Gate::default();
        self.edges = GateEdges::default();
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
            s.reset_gate();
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
            while t.sent < due && frames.len() < CAPTURE_BATCH {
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
            s.reset_gate();
            status.sending = false;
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
                s.reset_gate();
                status.sending = false;
                s.retry_at = now + 5.0;
            }
            _ => {}
        }
        if let Some(c) = s.capture.as_ref() {
            frames.extend(c.frames.try_iter().take(CAPTURE_BATCH));
        }
    }
    let held = test.is_some() || push_to_talk_down(&input);
    let gain = chat.mic_gain();
    let s = &mut *s;
    for (index, frame) in frames.into_iter().enumerate() {
        let loud: Vec<f32> = frame.iter().map(|x| talk::soft_clip(x * gain)).collect();
        let level = talk::rms(&loud).sqrt();
        s.meter.feed(talk::rms(&loud));
        let open = s.gate.open(chat.mode, level, chat.threshold, held);
        // Only Open Mic may include audio from outside the open gate (#7470).
        let (encoder, sent) = (&mut s.encoder, &mut s.sent);
        s.edges.feed_input(chat.mode, index, loud, open, |f| {
            let Some(enc) = encoder.as_mut() else { return };
            let pcm: Vec<i16> = f.iter().map(|&v| talk::to_i16(v)).collect();
            match enc.encode(&pcm) {
                Ok(data) => {
                    out.write(VoiceOut { data });
                    *sent += 1;
                    if *sent == 1 || sent.is_multiple_of(500) {
                        info!("co-op voice: sent {} frames", *sent);
                    }
                }
                Err(e) => warn!("co-op voice: {e}"),
            }
        });
        status.sending = s.edges.sending();
    }
    status.meter = s.meter.value;
}

/// One remote player as heard here.
struct Remote {
    jitter: JitterBuffer,
    decoder: codec::Decoder,
    line: VoiceLine,
    cushion: Cushion,
    /// Real seconds not yet played out in 20 ms ticks.
    owed: f32,
    /// When a packet last arrived (real seconds).
    received_at: f32,
    /// Whether this speaker has appeared in the session roster.
    was_present: bool,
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

impl Remote {
    /// A replacement needs a fresh line while the old decoder finishes its fade.
    fn retire_sound(&mut self, commands: &mut Commands, id: u8, reason: &str) {
        if let Some(e) = self.entity.take() {
            self.line.set_gain(0.0);
            info!("co-op voice: player {id} {reason} ({} frames heard in all); its sound ran dry {} times since it started", self.frames, self.line.dry_runs());
            stop_sound(commands, e, StopReason::Voice);
            self.line = VoiceLine::default();
            self.cushion = Cushion::default();
            self.owed = 0.0;
        }
    }
}

/// Every remote player's voice.
#[derive(Resource, Default)]
pub struct Remotes {
    by_player: HashMap<u8, Remote>,
}

/// A slot can change hands between two updates of the roster.
#[derive(Message)]
pub struct VoiceReset {
    pub player: u8,
    pub left: bool,
}

/// Read the link's resets and frames after the roster has caught up.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct VoicePlayback;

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
    heads: Option<Res<nvf_play::emotes::MateHeads>>,
    player: Option<Res<Player>>,
    second: Option<Res<SecondListener>>,
    room: Option<Res<nvf_play::reverb::RoomReverb>>,
    sfx: Option<Res<nvf_play::sfx::SfxSettings>>,
    lobby: Option<Res<nvf_play::lobby_settings::LobbySettings>>,
    mut incoming: MessageReader<VoiceIn>,
    mut remotes: ResMut<Remotes>,
    mut status: ResMut<VoiceStatus>,
    mut assets: ResMut<Assets<Panned<VoiceStream>>>,
    mut sounds: Query<&mut SoundAt, With<VoiceSound>>,
) {
    let now = time.elapsed_secs();
    let dt = time.delta_secs().min(0.25);
    let listening = chat.enabled && mates.me.is_some();
    // An unposed speaker has no sound yet. Expire it before a packet refreshes
    // its timestamp or a first pose promotes it to a present speaker.
    remotes.by_player.retain(|_, r| r.was_present || now - r.received_at < STOP_AFTER);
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
                v.insert(Remote { jitter: JitterBuffer::new(), decoder, line: VoiceLine::default(), cushion: Cushion::default(), owed: 0.0, received_at: now, was_present: false, heard_at: f32::MIN, entity: None, room: None, unwanted_since: None, frames: 0, announced: false })
            }
        };
        if now - r.received_at >= SHORT_RUN_WAIT {
            r.jitter.resume_after_gap(m.seq);
        }
        r.jitter.push(m.seq, m.data.clone());
        r.received_at = now;
    }
    // A packet can precede the first pose. Keep it briefly, but drop a departed speaker's
    // state immediately so a reused slot cannot inherit their decoder or PCM.
    remotes.by_player.retain(|&id, r| {
        let there = mates.mates.iter().any(|m| m.id == id);
        let keep = listening && !chat.muted.contains(&id) && (there || !r.was_present);
        if !keep {
            r.retire_sound(&mut commands, id, "voice stopped");
        }
        keep
    });
    let eye = player.as_deref().map(Player::eye);
    let range = VoiceRange::of(lobby.as_deref()).units();
    let mut speaking = BTreeSet::new();
    let preset = room.as_deref().and_then(|r| r.preset.as_ref());
    let reverb_on = sfx.as_deref().is_none_or(|s| s.reverb);
    for (&id, r) in remotes.by_player.iter_mut() {
        let Some(mate) = mates.mates.iter().find(|m| m.id == id) else { continue };
        r.was_present = true;
        let muted = chat.muted.contains(&id);
        // Where the voice is, and how loud it is here.
        let at = heads.as_deref().and_then(|h| h.0.get(&mate.reference)).copied()
            .unwrap_or([mate.feet[0], mate.feet[1], mate.feet[2] + HEAD_ABOVE_FEET]);
        let here = mate.here && !mate.lost;
        let gain = match eye {
            Some(eye) if here && !muted && listening => {
                let d = nvf_play::sfx::heard_distance(eye, second.as_deref(), at);
                distance_gain(d, range) * chat.voice_volume.clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        let room_name = preset.filter(|_| reverb_on).map(|p| p.name);
        let buffering = gain > 0.0;
        if !buffering || r.room != room_name {
            r.retire_sound(&mut commands, id, "voice stopped");
        }
        if now - r.received_at >= SHORT_RUN_WAIT {
            r.jitter.release_short_run();
        }
        // Queue audible PCM even before the entity exists so its first frame can be heard.
        // An empty line can take a full preroll of ready frames immediately. After that,
        // a low line gets at most one early frame per update to follow the audio device.
        if buffering && r.entity.is_some() {
            r.cushion.observe(dt);
        }
        let queued = r.line.queued();
        let free_limit = if queued == 0 { r.cushion.target / codec::FRAME } else { 1 };
        let mut ticks = 0;
        let mut free = 0;
        if buffering && queued >= r.cushion.refill_to(r.jitter.frame_ready()) {
            r.owed = 0.0;
        } else {
            r.owed += dt;
        }
        while ticks < MAX_TICKS {
            let ready = r.jitter.frame_ready();
            let target = r.cushion.refill_to(ready);
            match next_tick(&mut r.owed, buffering, r.line.queued() >= target, ready, free < free_limit) {
                Tick::Stop => break,
                Tick::Paced => {}
                Tick::Free => free += 1,
            }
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
                    if buffering {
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
        match r.entity {
            None if wanted => {
                let Some(p) = player.as_deref() else { continue };
                let place = SoundAt::new(at, Some(p), second.as_deref());
                let send = nvf_play::reverb::for_voice(preset, reverb_on, true, true);
                let handle = assets.add(Panned { inner: VoiceStream(r.line.clone()), pan: place.pan.clone(), reverb: send, voice_filter: false, intercom_eq: false });
                let e = commands.spawn((AudioPlayer::<Panned<VoiceStream>>(handle), PlaybackSettings::DESPAWN, place, VoiceSound { player: id }, SoundCategory::Voice, KeepsSpeed)).id();
                r.entity = Some(e);
                r.room = room_name;
                if !std::mem::replace(&mut r.announced, true) {
                    info!(
                        "co-op voice: hearing player {id} ({}) at {:.0} units (range {:.0}), gain {gain:.2}, reverb {}",
                        mate.name,
                        eye.map(|e| nvf_play::sfx::heard_distance(e, second.as_deref(), at)).unwrap_or(0.0),
                        range,
                        room_name.unwrap_or("none")
                    );
                }
            }
            Some(_) if r.unwanted_since.is_some_and(|t| now - t > STOP_AFTER) => {
                r.retire_sound(&mut commands, id, "voice stopped");
            }
            Some(e) => {
                if let Ok(mut s) = sounds.get_mut(e) {
                    s.at = at;
                }
            }
            None => {}
        }
    }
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
            .add_message::<VoiceReset>()
            .add_audio_source::<Panned<VoiceStream>>()
            .add_systems(Update, (send, forget_left.in_set(VoicePlayback), hear).chain().in_set(nvf_play::PlaySet::Ui));
        settings::register(app);
        icon::build(app);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_hitch_does_not_run_missing_frames_in_one_game_frame() {
        let mut jitter = JitterBuffer::new();
        for seq in 0..jitter::TARGET as u16 {
            jitter.push(seq, vec![seq as u8]);
        }
        for _ in 0..jitter::TARGET {
            assert!(matches!(jitter.pop(), Playout::Frame(_)));
        }
        let mut owed = 0.1;
        let mut queued = 0;
        for _ in 0..MAX_TICKS {
            if next_tick(&mut owed, true, queued >= stream::PREROLL, jitter.frame_ready(), true) == Tick::Stop {
                break;
            }
            assert_eq!(jitter.pop(), Playout::Conceal);
            queued += codec::FRAME;
        }
        assert_eq!(jitter.stats.concealed, 1);
        let next = jitter::TARGET as u16 + 1;
        jitter.push(next, vec![9]);
        assert_eq!(jitter.stats.late, 0);
        assert_eq!(jitter.pop(), Playout::Frame(vec![9]));
    }

    #[test]
    fn a_frame_in_hand_refills_a_low_ring_once_without_the_clock() {
        assert_eq!(next_tick(&mut 0.0, true, false, true, true), Tick::Free);
        assert_eq!(next_tick(&mut 0.0, true, false, true, false), Tick::Stop);
    }

    #[test]
    fn a_full_ring_takes_nothing_and_a_silent_line_follows_the_game_clock() {
        assert_eq!(next_tick(&mut 0.1, true, true, true, true), Tick::Stop);
        assert_eq!(next_tick(&mut 0.0, false, false, true, true), Tick::Stop);
        assert_eq!(next_tick(&mut 0.04, false, false, true, true), Tick::Paced);
    }

    use super::*;

    fn hear_only() -> App {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<VoiceChat>()
            .init_resource::<VoiceStatus>()
            .init_resource::<Remotes>()
            .init_resource::<SocialMates>()
            .init_resource::<Assets<Panned<VoiceStream>>>()
            .add_message::<VoiceIn>()
            .add_message::<VoiceReset>()
            .add_systems(Update, (forget_left, hear).chain());
        app.world_mut().resource_mut::<VoiceChat>().enabled = true;
        app.world_mut().resource_mut::<SocialMates>().me = Some(0);
        app
    }

    fn add_listener(app: &mut App) {
        app.insert_resource(Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: HEAD_ABOVE_FEET,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        });
        app.world_mut().resource_mut::<SocialMates>().mates.push(nvf_play::coop_mates::Mate { id: 1, here: true, ..default() });
    }

    fn packet(app: &mut App, seq: u16, data: Vec<u8>) {
        app.world_mut().write_message(VoiceIn { player: 1, seq, data });
    }

    /// The device runs throughout each game frame. Packets due during that time
    /// arrive together at the next update, independently of the device's reads.
    struct Listener {
        app: App,
        audio: stream::VoiceStreamDecoder,
        data: Vec<u8>,
        samples: usize,
    }

    impl Listener {
        fn new() -> Self {
            use bevy::audio::Decodable;
            let mut app = hear_only();
            add_listener(&mut app);
            let data = codec::Encoder::new().unwrap().encode(&codec::tests::tone(0)).unwrap();
            for seq in 0..jitter::TARGET as u16 {
                packet(&mut app, seq, data.clone());
            }
            app.update();
            let line = app.world().resource::<Remotes>().by_player[&1].line.clone();
            Self { app, audio: VoiceStream(line).decoder(), data, samples: 0 }
        }

        fn remote(&self) -> &Remote {
            &self.app.world().resource::<Remotes>().by_player[&1]
        }

        fn advance(&mut self, samples: usize) {
            for _ in 0..samples {
                self.audio.next().unwrap();
            }
            let first = self.samples / codec::FRAME;
            self.samples += samples;
            for i in first..self.samples / codec::FRAME {
                packet(&mut self.app, (jitter::TARGET + i) as u16, self.data.clone());
            }
            let dt = std::time::Duration::from_secs_f64(samples as f64 / codec::RATE as f64);
            self.app.world_mut().resource_mut::<Time<Real>>().advance_by(dt);
            self.app.update();
        }
    }

    const SIXTIETH: usize = codec::RATE as usize / 60;
    const HITCH: usize = codec::RATE as usize * 75 / 1000;

    #[test]
    fn steady_sixty_fps_keeps_a_small_ring_until_a_hitch() {
        let mut listener = Listener::new();
        for _ in 0..600 {
            listener.advance(SIXTIETH);
            let queued = listener.remote().line.queued();
            assert!((stream::PREROLL..stream::PREROLL + codec::FRAME).contains(&queued));
        }
        assert_eq!(listener.remote().line.dry_runs(), 0);
        listener.advance(HITCH);
        assert!(listener.remote().line.queued() > HITCH);
    }

    #[test]
    fn repeated_slow_frames_do_not_empty_a_continuous_voice() {
        let mut listener = Listener::new();
        for _ in 0..33 {
            // 2.925 s of ordinary updates, then one 75 ms frame.
            for _ in 0..175 {
                listener.advance(SIXTIETH);
            }
            listener.advance(SIXTIETH / 2);
            listener.advance(HITCH);
        }
        for _ in 0..60 {
            listener.advance(SIXTIETH);
        }
        let r = listener.remote();
        assert!(r.line.dry_runs() <= 2);
        assert_eq!(r.jitter.stats, jitter::JitterStats::default());
        let played = r.frames as usize * codec::FRAME - r.line.queued();
        assert!((listener.samples - 2 * HITCH..=listener.samples).contains(&played));
    }

    #[test]
    fn steady_updates_let_the_extra_pcm_drain() {
        let mut listener = Listener::new();
        listener.advance(HITCH);
        let high = listener.remote().line.queued();
        assert!(high > HITCH);
        for _ in 0..360 {
            listener.advance(SIXTIETH);
        }
        let middle = listener.remote().line.queued();
        assert!(middle < high && middle > stream::PREROLL);
        for _ in 0..600 {
            listener.advance(SIXTIETH);
        }
        assert_eq!(listener.remote().line.queued(), stream::PREROLL);
        assert_eq!(listener.remote().line.dry_runs(), 1);
    }

    #[test]
    fn mute_and_departure_discard_even_a_grown_cushion() {
        for mute in [true, false] {
            let mut listener = Listener::new();
            listener.advance(HITCH);
            let old = listener.remote().line.clone();
            assert!(old.queued() > HITCH);
            let app = &mut listener.app;
            if mute {
                app.world_mut().resource_mut::<VoiceChat>().muted.insert(1);
            } else {
                app.world_mut().resource_mut::<SocialMates>().mates.clear();
            }
            app.update();
            assert!(app.world().resource::<Remotes>().by_player.is_empty());
            assert_eq!(old.gain(), 0.0);
            app.world_mut().resource_mut::<VoiceChat>().muted.clear();
            if !mute {
                add_listener(app);
            }
            packet(app, 0, listener.data.clone());
            app.update();
            assert_eq!(listener.remote().line.queued(), 0);
        }
    }

    #[test]
    fn startup_queues_the_lead_in_before_the_sound_exists() {
        let mut app = hear_only();
        add_listener(&mut app);
        let mut encoder = codec::Encoder::new().unwrap();
        for seq in 0..jitter::TARGET as u16 {
            packet(&mut app, seq, encoder.encode(&codec::tests::tone(seq as usize)).unwrap());
        }
        app.update();
        let remote = &app.world().resource::<Remotes>().by_player[&1];
        assert!(remote.entity.is_some());
        assert_eq!(remote.frames, 2, "only the preroll is taken");
        assert_eq!(remote.line.queued(), stream::PREROLL);
        assert!(remote.jitter.frame_ready(), "other frames still provide jitter slack");
    }

    #[test]
    fn a_short_push_to_talk_run_is_released_without_a_fourth_packet() {
        let mut app = hear_only();
        let mut encoder = codec::Encoder::new().unwrap();
        app.world_mut().resource_mut::<SocialMates>().mates.push(nvf_play::coop_mates::Mate { id: 1, ..default() });
        for seq in 0..3 {
            packet(&mut app, seq, encoder.encode(&codec::tests::tone(seq as usize)).unwrap());
        }
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_millis(20));
        app.update();
        assert_eq!(app.world().resource::<Remotes>().by_player[&1].frames, 0);
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_millis(100));
        app.update();
        let remote = &app.world().resource::<Remotes>().by_player[&1];
        assert_eq!(remote.frames - u64::from(remote.jitter.stats.concealed), 3);
    }

    #[test]
    fn a_second_short_press_is_not_lost_to_trailing_concealment() {
        use bevy::audio::Decodable;
        let mut app = hear_only();
        add_listener(&mut app);
        let mut encoder = codec::Encoder::new().unwrap();
        let tick = |app: &mut App, ms| {
            app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_millis(ms));
            app.update();
        };
        for seq in 0..3 {
            packet(&mut app, seq, encoder.encode(&codec::tests::tone(seq as usize)).unwrap());
        }
        tick(&mut app, 0);
        tick(&mut app, 100);
        let line = app.world().resource::<Remotes>().by_player[&1].line.clone();
        let mut audio = VoiceStream(line.clone()).decoder();
        assert_eq!(line.queued(), stream::PREROLL);
        let mut drain = || audio.by_ref().take(codec::FRAME).fold(0.0f32, |peak, s| peak.max(s.abs()));
        for _ in 0..4 {
            drain();
            tick(&mut app, 20);
        }
        assert_eq!(app.world().resource::<Remotes>().by_player[&1].jitter.stats.concealed, 3);
        drain();
        for seq in 3..6 {
            packet(&mut app, seq, encoder.encode(&codec::tests::tone(seq as usize)).unwrap());
        }
        tick(&mut app, 20);
        let r = &app.world().resource::<Remotes>().by_player[&1];
        assert_eq!(r.jitter.stats.late, 0);
        // Drain the first run's remaining concealment before measuring the second.
        drain();
        tick(&mut app, 20);
        let mut peak = 0.0f32;
        for _ in 0..8 {
            peak = peak.max(drain());
            tick(&mut app, 20);
        }
        assert!(peak > 0.0);
        let r = &app.world().resource::<Remotes>().by_player[&1];
        assert_eq!(r.frames - u64::from(r.jitter.stats.concealed), 6);
    }

    #[test]
    fn muting_discards_a_short_run_before_release() {
        let mut app = hear_only();
        add_listener(&mut app);
        packet(&mut app, 1, vec![1]);
        app.update();
        assert!(app.world().resource::<Remotes>().by_player[&1].jitter.active());
        app.world_mut().resource_mut::<VoiceChat>().muted.insert(1);
        app.update();
        assert!(app.world().resource::<Remotes>().by_player.is_empty());
    }

    #[test]
    fn a_departed_speaker_does_not_leave_a_filling_buffer_in_its_slot() {
        let mut app = hear_only();
        packet(&mut app, 5, vec![1]);
        app.update();
        assert!(app.world().resource::<Remotes>().by_player[&1].jitter.active());
        app.world_mut().resource_mut::<SocialMates>().mates.push(nvf_play::coop_mates::Mate { id: 1, ..default() });
        app.update();
        app.world_mut().resource_mut::<SocialMates>().mates.clear();
        app.update();
        assert!(app.world().resource::<Remotes>().by_player.is_empty());
    }

    #[test]
    fn a_first_pose_cannot_revive_expired_voice() {
        for fresh in [false, true] {
            let mut app = hear_only();
            let data = codec::Encoder::new().unwrap().encode(&codec::tests::tone(0)).unwrap();
            for seq in 0..3 {
                packet(&mut app, seq, data.clone());
            }
            app.update();
            app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_millis(1100));
            add_listener(&mut app);
            if fresh {
                packet(&mut app, 3, data);
            }
            app.update();
            let remotes = &app.world().resource::<Remotes>().by_player;
            assert_eq!(remotes.contains_key(&1), fresh);
            if fresh {
                assert_eq!(remotes[&1].frames, 0);
                assert!(remotes[&1].jitter.active());
            }
        }
    }

    #[test]
    fn slot_reuse_without_a_roster_gap_starts_with_fresh_audio() {
        let mut listener = Listener::new();
        let old = listener.remote().line.clone();
        listener.app.world_mut().write_message(VoiceReset { player: 1, left: true });
        packet(&mut listener.app, 0, listener.data.clone());
        listener.app.update();
        assert_eq!(old.gain(), 0.0);
        assert_eq!(listener.remote().frames, 0);
        assert!(listener.remote().jitter.active());
        assert_eq!(listener.remote().jitter.stats.late, 0);
        assert_eq!(listener.remote().line.queued(), 0);
    }

    #[test]
    fn a_mute_survives_a_restart_pose_gap_but_not_slot_reuse() {
        let mut app = hear_only();
        add_listener(&mut app);
        app.world_mut().resource_mut::<VoiceChat>().muted.insert(1);
        app.world_mut().resource_mut::<SocialMates>().mates.clear();
        app.world_mut().write_message(VoiceReset { player: 1, left: false });
        app.update();
        app.update();
        add_listener(&mut app);
        packet(&mut app, 0, vec![1]);
        app.update();
        assert!(app.world().resource::<VoiceChat>().muted.contains(&1));
        assert!(app.world().resource::<Remotes>().by_player.is_empty());

        app.world_mut().write_message(VoiceReset { player: 1, left: true });
        packet(&mut app, 0, vec![1]);
        app.update();
        assert!(!app.world().resource::<VoiceChat>().muted.contains(&1));
        assert!(app.world().resource::<Remotes>().by_player.contains_key(&1));
    }

    #[test]
    fn a_room_change_replaces_the_sound_on_a_separate_line() {
        let mut app = hear_only();
        add_listener(&mut app);
        let mut encoder = codec::Encoder::new().unwrap();
        for seq in 0..jitter::TARGET as u16 {
            packet(&mut app, seq, encoder.encode(&codec::tests::tone(seq as usize)).unwrap());
        }
        app.update();

        let (old_entity, old_line) = {
            let mut remotes = app.world_mut().resource_mut::<Remotes>();
            let remote = remotes.by_player.get_mut(&1).unwrap();
            remote.room = Some("previous room");
            (remote.entity.unwrap(), remote.line.clone())
        };
        app.update();
        let remote = &app.world().resource::<Remotes>().by_player[&1];
        assert_ne!(remote.entity.unwrap(), old_entity);
        assert_eq!(remote.line.queued(), stream::PREROLL);
        remote.line.push(&[0.5; codec::FRAME]);
        assert_eq!(old_line.queued(), stream::PREROLL);
        assert_eq!(old_line.gain(), 0.0);
    }

    #[test]
    fn becoming_inaudible_retires_the_sound_and_leaves_its_pcm_on_the_old_line() {
        let mut app = hear_only();
        app.world_mut().resource_mut::<SocialMates>().mates.push(nvf_play::coop_mates::Mate { id: 1, ..default() });
        packet(&mut app, 5, vec![1]);
        app.update();

        let entity = app.world_mut().spawn(VoiceSound { player: 1 }).id();
        let old_line = {
            let mut remotes = app.world_mut().resource_mut::<Remotes>();
            let remote = remotes.by_player.get_mut(&1).unwrap();
            remote.entity = Some(entity);
            remote.line.set_gain(1.0);
            remote.line.push(&[1.0; codec::FRAME]);
            remote.line.clone()
        };
        // No listener while loading. The old decoder may finish fading on its old line.
        app.update();
        let remote = &app.world().resource::<Remotes>().by_player[&1];
        assert!(remote.entity.is_none());
        assert_eq!(remote.line.queued(), 0);
        remote.line.push(&[0.5; codec::FRAME]);
        assert_eq!(old_line.gain(), 0.0);
        assert_eq!(old_line.queued(), codec::FRAME);
    }

    #[test]
    fn open_mic_closing_on_the_tenth_input_fades_without_an_eleventh_packet() {
        let mode = TalkMode::OpenMic;
        let mut gate = Gate::default();
        let mut edges = GateEdges::default();
        // One quiet frame has already spent the first tick of the hang.
        for level in [1.0, 0.01] {
            let open = gate.open(mode, level, DEFAULT_THRESHOLD, false);
            edges.feed_input(mode, 0, vec![level; codec::FRAME], open, |_| {});
        }
        let mut sent = Vec::new();
        for index in 0..10 {
            let open = gate.open(mode, 0.01, DEFAULT_THRESHOLD, false);
            edges.feed_input(mode, index, vec![0.01; codec::FRAME], open, |f| sent.push(f.to_vec()));
        }
        assert_eq!(sent.len(), 10);
        assert_eq!(sent[9][codec::FRAME - talk::EDGE_RAMP], 0.01);
        assert_eq!(sent[9][codec::FRAME - 1], 0.0);
        assert!(!edges.sending());
    }

    #[test]
    fn resetting_the_input_drops_the_delayed_frame_and_open_mic_hang() {
        let mut sender = Sender::default();
        assert!(sender.gate.open(TalkMode::OpenMic, 1.0, 0.2, false));
        sender.edges.feed(vec![1.0; codec::FRAME], true, |_| {});
        sender.reset_gate();
        assert!(!sender.gate.open(TalkMode::OpenMic, 0.0, 0.2, false));
        sender.edges.feed(vec![0.5; codec::FRAME], true, |_| panic!("frame from the previous input"));
    }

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
        use nvf_play::coop_mates::Mate;
        let mut app = hear_only();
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
        let mut l = nvf_play::lobby_settings::LobbySettings::default();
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
    fn talk_game(b: nvf_play::bindings::Bindings) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Time<Real>>()
            .insert_resource(b)
            .init_resource::<nvf_play::pad::StickButtons>()
            .init_resource::<nvf_play::pad::resolver::PadResolver>()
            .init_resource::<Talking>()
            .add_systems(PreUpdate, nvf_play::pad::resolver::resolve)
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
        use nvf_play::bindings::{Bindings, InputDevice};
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
        use nvf_play::bindings::{Bindings, InputDevice};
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
        use nvf_play::bindings::{Bindings, InputDevice};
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
        use nvf_play::bindings::{Bindings, InputDevice};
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
        use nvf_play::bindings::Bindings;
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
        use nvf_play::audio_decide::AudioPipeline;
        use nvf_play::coop_mates::Mate;
        use nvf_play::occlusion::{occlude, Occlusion};
        use nvf_play::phys::PhysState;
        use nvf_play::sfx::SfxSettings;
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
