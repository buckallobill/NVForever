//! Dialogue voice in the game (docs/design/dialogue.md step D3, docs/spec-notes/voice.md):
//! the lines scripts make actors say (`Game::speech`, today SayTo and Say) are heard, and
//! last as long as their sound.
//!
//! - **Index.** `fnv_voice::VoiceBank` (the lines of the load order over the archives) is
//!   built on its own thread at the start, like the script data. Once both are ready the
//!   bank becomes the runtime's line-length hook (`Game::voice`): a response lasts as
//!   long as its voice file, and keeps the length fitted to its text when it has none.
//!   A line started before that keeps the length it started with.
//! - **Playback.** Each frame the lines being said (`Game::speech`, and the line of a
//!   conversation with the player, `Game::dialogue`) are compared with what is playing:
//!   a response that starts gets its file read from the archive and played through
//!   Bevy's audio (`AudioPlayer`, Ogg Vorbis by the `vorbis` feature; the 40 lines that
//!   also exist as WAV play their Ogg file); a line that stops before its sound is over
//!   (cut by another line, or its speaker gone) has the sound stopped. One log line per
//!   sound started: `voice: playing <path> (<seconds> s) ...`; a response without a file
//!   logs `voice: no file ...`.
//! - **A line's sound stopped** (cut by another line, its speaker gone, a response
//!   replaced) fades out over `audio_out::DECLICK_FADE` (#2217) [design] instead of being
//!   cut mid-waveform (`audio_out::stop_sound`, counted as voice stops in `sfx declicks:
//!   …`), the voice files, the panned and the cut-to-one-cry lines alike; a held line is
//!   resumed for its fade. A line nearly over is still left to finish by itself.
//! - **Held with its line.** Whatever holds a line's timer holds its sound
//!   ([`line_held`]): a SayTo or Say line stands still in menu mode (the inventory, a
//!   container, a message box, a conversation with the player), so its sound is paused
//!   there and resumed after; a line of the conversation itself goes on in real time and
//!   is held only by a message box on top of it; the pause menu holds every line. One log
//!   line each way (`voice: … held` / `goes on`). The host times its own lines, so one can
//!   be over there while a guest's menu holds its sound: that sound is not cut, and plays
//!   to its end once it is let go (`Playing::plays_out`, #10854) [design].
//! - **Heard where it is said** (since 2026-10-11, owner request: "audio volume based on
//!   the distance … if the NPC is out of hearing range we shouldn't show the
//!   subtitle"). A line said outside the conversation with the player (SayTo, Say, a
//!   hello, a Goodbye greeting or the rest of a Goodbye line the player chose, said on
//!   after the conversation closed (`fnv_game::game::Speech::farewell`), a line between
//!   two actors, a detection bark) is heard from where its
//!   speaker stands ([`hearing`]), a line said through a talking activator from where the
//!   activator is (`Speech::place`; the actor need not be there, issues #2451, #2768),
//!   panned to its side but at full volume whatever the distance ([`line_gain`],
//!   [`in_reach`]) [documented: GECK wiki SetTalkingActivatorActor, Notes: "Talking
//!   Activators set via script will have no distance attenuation in the New Vegas
//!   engine"; hypothesis: the same for the actor its scripts name before one is set, and
//!   that one in another cell is still not heard]. Other lines: at full volume within [`DIALOG_MIN_DISTANCE`] of the
//!   player's eye, falling as minimum ÷ distance beyond it and fading to nothing at
//!   [`DIALOG_MAX_DISTANCE`] ([`voice_gain`]),
//!   and panned to the side it is on (`crate::sfx::pan_gains`), following the speaker and
//!   the player while it plays (its gains eased, `crate::sfx::PAN_EASE`). A speaker in another cell (an interior other than the
//!   player's, or inside while the player is outside) is not heard. While a line is not
//!   heard it is silent and shows no subtitle (`crate::script_hud`; [`audible`]); its
//!   subtitle goes sooner, once the voice is fainter than [`SUBTITLE_MIN_GAIN`] (about
//!   1,620 units, issue #5335): both follow the distance while the line lasts; the log says `voice: … out of hearing`
//!   when a response starts out of hearing. The
//!   conversation with the player stays at full volume and unpanned. Lip sync follows
//!   [`VoiceState::spoken`] from `nvforever`'s `lips.rs` (docs/spec-notes/lipsync.md).
//!
//! - **The two subtitle switches** (issue #7519, a player's report "No subtitles
//!   options??"): Talk subtitles ([`dialogue_subtitles`], on by default) and Overheard
//!   subtitles ([`general_subtitles`], on by default too, until observer check
//!   7519-subtitle-defaults is answered whole [design: owner decision 2026-12-13, #7527]), the settings page's
//!   rows `dialogue-subtitles` and `general-subtitles`. The original keeps them as
//!   `bDialogueSubtitles` and `bGeneralSubtitles` under [Interface], its shipped default
//!   file with the first on and the second off
//!   [observed: Fallout_default.ini in the Steam install, [Interface] bGeneralSubtitles=0 / bDialogueSubtitles=1, batch o41, #7739]. Off, the dialogue menu's response text
//!   (`crate::dialogue::view_named`) or an overheard line's subtitle (`crate::script_hud`)
//!   is not drawn; the voice plays as before and the log's `subtitle:` line still names it,
//!   marked `(not drawn: … subtitles off)`. A line a script forces (Say's ForceSubtitles,
//!   AlwaysShowActorSubtitles) is drawn with Overheard subtitles off [hypothesis: what the
//!   flags' names say]. Kept for the process, as the difficulty is (`crate::difficulty`).
//!
//! - **Through a helmet or a speaker** ([`crate::voice_filter`]): a speaker wearing an
//!   armour that "modulates voice" (power armour helmets) is heard through the voice
//!   filter (`voice: playing … through the voice filter`). A talking activator's lines play
//!   through its mild EQ instead, as the original's do (`… through the intercom EQ`; issues
//!   #992, #4486).
//!
//! - **In the room** ([`crate::reverb::for_voice`]): a line heard where it is said goes,
//!   after the voice filter, into the reverb of the place the listener is in, and its
//!   reverb stops when the line does (`voice: … in the room's reverb: <environment>`); the
//!   conversation with the player stays dry. [`VoiceSettings::reverb`] (the Sound tab's
//!   Voice reverb) keeps every line dry.
//!
//! - **A response's own sound.** A response with a sound (TRDT; creatures' and robots'
//!   combat lines, `fnv_game::combat_lines`) plays that SOUN where its speaker stands
//!   instead of a voice file, through `crate::sfx` (`voice: … plays its sound <edid>`); the
//!   line keeps its fitted length.
//!
//! - **One cry of a long generic death file** ([`one_cry`], issue #1539, voice.md §9.1):
//!   a Generic Death file over 5 s (MaleAdult07's hold several cries) is decoded, split
//!   at its silences, and one cry picked at random plays; the game's line ends with it
//!   (`Game::cut_line_after`) and lip sync follows the cry's place in the file
//!   (`voice: one cry of <path>: cry <k> of <n>, …`).
//!
//! Switches: [`VoiceSettings`] (`nvforever --no-voice`, `--voice-volume`);
//! `NVF_PLAY_VOICE_LENGTHS=0` keeps the fitted line lengths (sounds still play).

use crate::player::Player;
use crate::script::ScriptState;
use crate::sfx::{heard_by, heard_distance, heard_pan, ActorSound, Pan, Panned, PcmSound, PlaySound, SecondListener};
use crate::sim::SimState;
use crate::{PlaySet, PlayWorld};
use bevy::audio::Volume;
use crate::audio_out::{stop_sound, AddAudioSource, Retiring, SoundCategory, StopReason};
use bevy::prelude::*;
use fnv_game::game::Speech;
use fnv_game::Game;
use fnv_combat::rng::SplitMix;
use fnv_sim::FormId;
use fnv_voice::cry::{self, Cut};
use fnv_voice::VoiceBank;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// How dialogue voice behaves; insert before the play plugins to change the defaults.
#[derive(Resource, Clone, Copy, Debug)]
pub struct VoiceSettings {
    /// Set only by the pilot's silent-voice option. Keep audio off while it is active.
    pub fast_silent: bool,
    /// Play the sounds (`--no-voice` turns it off; line lengths stay).
    pub play: bool,
    /// Linear volume, 1 = as recorded.
    pub volume: f32,
    /// Lines last as long as their sound (off: the fitted length).
    pub lengths: bool,
    /// Lines said at a place go into the room's reverb ([`crate::reverb::for_voice`]).
    pub reverb: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        VoiceSettings { play: true, volume: 1.0, lengths: std::env::var("NVF_PLAY_VOICE_LENGTHS").map_or(true, |v| v != "0"), reverb: true, fast_silent: false }
    }
}

/// Talk subtitles: the dialogue menu shows the response being said (module notes).
static DIALOGUE_SUBTITLES: AtomicBool = AtomicBool::new(DIALOGUE_SUBTITLES_DEFAULT);
/// Overheard subtitles: lines said outside the player's conversation show at the bottom of
/// the screen (module notes).
static GENERAL_SUBTITLES: AtomicBool = AtomicBool::new(GENERAL_SUBTITLES_DEFAULT);
/// Talk subtitles before the INI is read: on (module notes).
pub const DIALOGUE_SUBTITLES_DEFAULT: bool = true;
/// Overheard subtitles before the INI is read: on (module notes) [design: owner decision 2026-12-13, #7527].
pub const GENERAL_SUBTITLES_DEFAULT: bool = true;

/// Whether talk subtitles are on (the `dialogue-subtitles` row).
pub fn dialogue_subtitles() -> bool {
    DIALOGUE_SUBTITLES.load(Ordering::Relaxed)
}

/// Whether overheard subtitles are on (the `general-subtitles` row).
pub fn general_subtitles() -> bool {
    GENERAL_SUBTITLES.load(Ordering::Relaxed)
}

/// Turn talk subtitles on or off (the settings row, `--no-dialogue-subtitles`).
pub fn set_dialogue_subtitles(on: bool) {
    DIALOGUE_SUBTITLES.store(on, Ordering::Relaxed);
}

/// Turn overheard subtitles on or off (the settings row, `--no-general-subtitles`).
pub fn set_general_subtitles(on: bool) {
    GENERAL_SUBTITLES.store(on, Ordering::Relaxed);
}

/// Whether an overheard line the player hears has its subtitle drawn: with Overheard
/// subtitles on, or when a script forces it (`forced`: Say's ForceSubtitles or
/// AlwaysShowActorSubtitles) [hypothesis: the flags show it whatever the switch].
pub fn overheard_drawn(general: bool, forced: bool) -> bool {
    general || forced
}

/// The response text the dialogue menu shows: none with Talk subtitles off.
pub fn talk_line(text: Option<String>, dialogue: bool) -> Option<String> {
    text.filter(|_| dialogue)
}

/// Dialogue said by an actor is heard at full volume within this many units of the
/// listener [observed: `fDialogMinDistance=600.00` in the [Audio] section of the
/// install's `Fallout_default.ini`; hypothesis: that it is the distance up to which
/// dialogue is not attenuated, as its name says].
pub const DIALOG_MIN_DISTANCE: f32 = 600.0;
/// … and not at all beyond this many [observed: `fDialogMaxDistance=2000.00`, the same
/// section; hypothesis: that it is the distance at which dialogue falls silent]. A line
/// said farther away shows no subtitle either [owner request 2026-10-11].
pub const DIALOG_MAX_DISTANCE: f32 = 2000.0;
/// The speaker's mouth above its feet, game units [design: about a standing head].
pub const MOUTH_HEIGHT: f32 = 110.0;

/// The gain of dialogue said `distance` units from the listener: 1 within
/// [`DIALOG_MIN_DISTANCE`], minimum ÷ distance beyond it, faded linearly to 0 at
/// [`DIALOG_MAX_DISTANCE`] [design: dialogue has no SOUN curve; this is the shape sound
/// effects had before they followed theirs].
pub fn voice_gain(distance: f32) -> f32 {
    let (min, max) = (DIALOG_MIN_DISTANCE, DIALOG_MAX_DISTANCE);
    if distance >= max {
        return 0.0;
    }
    if distance <= min {
        return 1.0;
    }
    (min / distance) * (1.0 - (distance - min) / (max - min))
}

/// The gain of a line heard `distance` units away: [`voice_gain`], or 1 for a line said
/// through a talking activator (`through`), which has no distance attenuation
/// [documented: GECK wiki SetTalkingActivatorActor, Notes].
pub fn line_gain(distance: f32, through: bool) -> f32 {
    if through {
        1.0
    } else {
        voice_gain(distance)
    }
}

/// Whether a line heard `distance` units away is within hearing (and shows its
/// subtitle): nearer than [`DIALOG_MAX_DISTANCE`] (or `reach`, the player's subtitle
/// distance, when given), or at any distance through a talking activator ([`line_gain`]).
pub fn in_reach(distance: f32, through: bool, reach: Option<f32>) -> bool {
    through || distance < reach.unwrap_or(DIALOG_MAX_DISTANCE)
}

/// The least gain at which an overheard line shows its subtitle: −20 dB, reached at about
/// 1,620 units ([`voice_gain`]) [design, issue #5335: the owner read Tomas and Jacklyn's
/// calls for help at almost twice the distance they could hear them; a line fainter than
/// this is lost under the world's sounds, so its text would show a line nobody hears.
/// The owner chose −20 dB, the issue's figure, over −12 dB on 2026-12-02 (#5339): a quiet
/// line that can still be heard keeps its text. What the original does is observer
/// check 205].
pub const SUBTITLE_MIN_GAIN: f32 = 0.1;

/// Whether a line heard `distance` units away shows its subtitle: loud enough to be
/// heard ([`line_gain`] at least [`SUBTITLE_MIN_GAIN`]: any distance through a talking
/// activator), or nearer than `reach`, the player's subtitle distance, when given (the
/// tweak's own distance wins either way).
pub fn subtitle_in_reach(distance: f32, through: bool, reach: Option<f32>) -> bool {
    match reach {
        Some(r) => through || distance < r,
        None => line_gain(distance, through) >= SUBTITLE_MIN_GAIN,
    }
}

/// Where the listener hears a speaker: the speaker's mouth (game space) and its distance
/// from the player's eye; `None` when the speaker is not in the player's cell space (an
/// interior other than the player's, or inside while the player is outside) or nowhere.
pub fn hearing(sim: &SimState, player: &Player, speaker: FormId) -> Option<([f32; 3], f32)> {
    let me = sim.world.peek(FormId::PLAYER_REF)?;
    let (cell, pos) = speaker_place(sim, speaker)?;
    let space = |cell: Option<FormId>| cell.map(|c| sim.refs.world_of(c).map_or((false, c.0), |w| (true, w.0)));
    if space(me.cell)? != space(cell)? {
        return None;
    }
    let at = [pos[0], pos[1], pos[2] + MOUTH_HEIGHT];
    let eye = player.eye();
    let d = ((at[0] - eye[0]).powi(2) + (at[1] - eye[1]).powi(2) + (at[2] - eye[2]).powi(2)).sqrt();
    Some((at, d))
}

/// A speaker's cell and position: its simulation state, or where it is placed while the
/// simulation has not touched it yet (references are materialised on first use, and
/// Doc Mitchell says the opening's lines before anything moved him: they were taken as
/// said in another cell, silent; owner playtest 2026-10-12, "Doc Mitchell's opening
/// lines are not voiced").
pub fn speaker_place(sim: &SimState, speaker: FormId) -> Option<(Option<FormId>, [f32; 3])> {
    match sim.world.peek(speaker) {
        Some(s) => Some((s.cell, s.pos)),
        None => sim.refs.get(speaker).map(|p| (p.cell, p.pos)),
    }
}

/// Whether the player hears a line `speaker` says outside the conversation with the
/// player well enough for its subtitle to show: in the player's cell space and loud
/// enough ([`subtitle_in_reach`]). Without a player (no world yet) everything is heard.
pub fn audible(sim: &SimState, player: Option<&Player>, speaker: FormId) -> bool {
    audible_line(sim, player, speaker, false, None)
}

/// [`audible`] for a line heard from `place`, said through a talking activator or not
/// (`through`, [`subtitle_in_reach`]), with the player's subtitle distance `reach` if set.
pub fn audible_line(sim: &SimState, player: Option<&Player>, place: FormId, through: bool, reach: Option<f32>) -> bool {
    match player {
        None => true,
        Some(p) => hearing(sim, p, place).is_some_and(|(_, d)| subtitle_in_reach(d, through, reach)),
    }
}

/// A sound being played for a line.
struct Playing {
    info: FormId,
    /// Where the line is heard from ([`Said::place`]), and whether through a talking
    /// activator ([`Said::through`]).
    place: FormId,
    through: bool,
    /// The talking activator the line is said or the conversation held through ([`Said::via`]).
    via: Option<FormId>,
    response: usize,
    entity: Option<Entity>,
    /// Real time (seconds since start) at which the sound is over (moved on by the time
    /// the sound is held).
    ends_at: f64,
    /// A line of the conversation with the player (else a SayTo or Say line).
    conversation: bool,
    /// The line's timer stands still, and so does the sound ([`line_held`]).
    held: bool,
    /// The line's time left when last seen: a rise means the line was said again.
    remaining: f64,
    /// The sound's file (`None`: the response has none), and the real time it started.
    path: Option<String>,
    started_at: f64,
    /// Real seconds the sound has stood still so far (`held`).
    held_secs: f64,
    /// A line of the host's ([`Said::remote`]).
    remote: bool,
    /// Seconds into the file at which the sound began: one cry of a long generic death
    /// file starts inside it ([`one_cry`]); 0 otherwise.
    offset: f64,
    /// A line heard where it is said: its left and right gains, distance included,
    /// followed while it plays (`None`: the conversation's, flat and whole).
    pan: Option<Pan>,
}

impl Playing {
    /// The sound stood still for a frame of `dt` real seconds (its line is held).
    fn stand_still(&mut self, dt: f64) {
        self.ends_at += dt;
        self.held_secs += dt;
    }

    /// The host's line ran out while this player's menu held its sound: what is left of the
    /// sound is still to be heard. Not a line the host cut short, which had time left.
    fn plays_out(&self, now: f64) -> bool {
        self.remote && self.held_secs > 0.0 && self.remaining < HOST_LINE_OVER && (self.held || now < self.ends_at)
    }
}

/// A response being said, for what follows the voice (lip sync, `nvforever`'s
/// `lips.rs`): who, the sound's file, and when it started and ends on the real-time
/// clock (`Time<Real>`, seconds since start) — also with `--no-voice`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spoken<'a> {
    pub speaker: FormId,
    /// The line (INFO) and the response's index in its record order (`InfoDef::responses`).
    pub info: FormId,
    pub response: usize,
    pub path: Option<&'a str>,
    /// The talking activator the line is said through, or the conversation held through
    /// (an intercom; `talk_clips.rs` in nvforever plays its `Talking` sequence).
    pub through: Option<FormId>,
    pub started_at: f64,
    /// Moves on while the sound is held.
    pub ends_at: f64,
    /// Real seconds the sound has stood still so far, held with its line (a menu, the
    /// pause menu): the sound's own time is `now - started_at - held_secs`
    /// ([`Spoken::position`]), which is what a mouth follows.
    pub held_secs: f64,
}

/// Seconds into a sound at real time `now` that started at `started_at` and has stood still
/// for `held_secs` since. Never before its start: for a sound held from its first frame on (a
/// line whose begin script opens a menu, #9143) the three cancel out but for the rounding of
/// the frames' sum, which fell below 0 on some frames and not on others, and a mouth has
/// nothing to show before the sound starts.
pub fn sound_position(now: f64, started_at: f64, held_secs: f64) -> f64 {
    (now - started_at - held_secs).max(0.0)
}

impl Spoken<'_> {
    /// Seconds into the sound at real time `now`: it stands still while the sound is held.
    pub fn position(&self, now: f64) -> f64 {
        sound_position(now, self.started_at, self.held_secs)
    }
}

impl VoiceState {
    /// The responses being said this frame, one per speaker.
    pub fn spoken(&self) -> impl Iterator<Item = Spoken<'_>> {
        // A sound that began inside its file (one cry, [`one_cry`]) reports when the file's
        // start would have been heard, so a mouth following the file's `.lip` is at the
        // cry; it stops at the cut (`ends_at`).
        self.playing.iter().map(|(&speaker, p)| Spoken {
            speaker,
            info: p.info,
            response: p.response,
            path: p.path.as_deref(),
            through: p.via,
            started_at: p.started_at - p.offset,
            ends_at: p.ends_at,
            held_secs: p.held_secs,
        })
    }
}

/// For the tests of what follows the voice (`nvforever`'s `lips.rs`): lines said without
/// a game, held as [`play`] holds them.
#[cfg(any(test, feature = "test-support"))]
impl VoiceState {
    /// `speaker` starts saying a line whose sound is `path`, `seconds` long, at real time `now`.
    pub fn test_say(&mut self, speaker: FormId, path: &str, now: f64, seconds: f64) {
        self.playing.insert(
            speaker,
            Playing { info: FormId(0), place: speaker, through: false, via: None, response: 0, entity: None, ends_at: now + seconds, conversation: true, held: false, remaining: seconds, path: Some(path.to_string()), started_at: now, held_secs: 0.0, remote: false, offset: 0.0, pan: None },
        );
    }

    /// Every line stands still for a frame of `dt` real seconds.
    pub fn test_hold(&mut self, dt: f64) {
        self.playing.values_mut().for_each(|p| p.stand_still(dt));
    }

    /// `speaker`'s line is over, or was skipped.
    pub fn test_stop(&mut self, speaker: FormId) {
        self.playing.remove(&speaker);
    }
}

#[derive(Resource, Default)]
pub struct VoiceState {
    loader: Option<Mutex<Receiver<(VoiceBank, f64)>>>,
    asked: bool,
    pub bank: Option<Arc<VoiceBank>>,
    /// By speaker.
    playing: HashMap<FormId, Playing>,
    /// Sounds started so far.
    pub started: u64,
    /// Responses that started without a file, leaving out the silent ones ([`silent_text`]:
    /// no words to say, so no file is expected) and those no voice has a file of
    /// ([`VoiceBank::recorded`]) or whose speaker has no voice type; the reports' `audio` anomaly reads this.
    pub missing: u64,
    /// Responses that started with no file in any voice (never recorded, #6810).
    pub unrecorded: u64,
    /// Responses that another voice has a file of, said by a speaker whose record names no
    /// voice type (Black Mountain's Nightkin, #10438): not missing, there is no folder to
    /// look in [hypothesis: silent in the original too, voice.md §7].
    pub voiceless: u64,
    /// The last of those responses (the reports' `audio` anomaly names it, #6810).
    pub last_missing: Option<MissingLine>,
    /// Responses that started out of the player's hearing (no sound, no subtitle).
    pub unheard: u64,
    /// Responses played through the voice filter ([`crate::voice_filter`]).
    pub filtered: u64,
    /// Responses played through the room's reverb ([`crate::reverb::for_voice`]).
    pub reverbed: u64,
    /// Long generic death files of which one cry was played ([`one_cry`]).
    pub one_cry: u64,
    /// Picks the cry (seeded from the clock on first use).
    rng: Option<SplitMix>,
}

/// A response said without its file: what the path was built from and the path tried
/// (the reports' `audio` anomaly, #6810). FormIDs are load-order ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingLine {
    /// The reference saying it.
    pub speaker: FormId,
    /// The base form whose voice it speaks with.
    pub base: Option<FormId>,
    pub info: FormId,
    /// Editor IDs of the line's quest and topic.
    pub quest: Option<String>,
    pub topic: Option<String>,
    /// The response number (the file name's last part).
    pub response: Option<u8>,
    /// The voice type's Editor ID (its folder).
    pub voice_type: Option<String>,
    /// The first path looked for (`.ogg`); `None` when no path could be built (no voice
    /// type, or the line's quest or topic has no Editor ID).
    pub tried: Option<String>,
}

impl MissingLine {
    /// Response `k` (record order) of `info` said by `speaker` with voice type `voice_type`.
    pub fn new(index: &fnv_voice::VoiceIndex, speaker: FormId, base: Option<FormId>, info: FormId, k: usize, voice_type: Option<u32>) -> MissingLine {
        let line = index.lines.get(&info.0);
        let edid = |f: Option<u32>| f.and_then(|f| index.edids.get(&f)).cloned();
        MissingLine {
            speaker,
            base,
            info,
            quest: edid(line.and_then(|l| l.quest)),
            topic: edid(line.and_then(|l| l.topic)),
            response: line.and_then(|l| l.responses.get(k)).map(|r| r.number),
            voice_type: voice_type.and_then(|v| index.voice_types.get(&v)).cloned(),
            tried: voice_type.and_then(|v| index.paths(info.0, k, v).into_iter().next()),
        }
    }
}

/// Marks the audio entity of a line.
#[derive(Component)]
pub struct VoiceSound;

/// The response lengths of a line being said, in record order, with the speaker's base
/// taken from the simulation (between frames the runtime's own world is swapped out,
/// `script::with_world`).
pub fn line_lengths(g: &Game, sim: &SimState, s: &Speech) -> Vec<f64> {
    let (placed, base) = voice_bases(g, sim, s.speaker, s.speaks_as);
    g.response_lengths_voiced(placed, base, s.info)
}

/// The placed base and the base whose voice it is of a line `speaker` says, or says as the
/// actor base `speaks_as` (`fnv_game::game::Speech::speaks_as`, #10224).
fn voice_bases(g: &Game, sim: &SimState, speaker: FormId, speaks_as: Option<FormId>) -> (Option<FormId>, Option<FormId>) {
    match speaks_as {
        Some(b) => (Some(b), Some(g.voice_base_in(&sim.world, b, speaker))),
        None => (sim.base_of(speaker.0), voice_base(g, sim, speaker)),
    }
}

/// The base form whose voice type a speaker speaks with: its template chain's "Traits"
/// source, a leveled list standing for the entry picked for it, so an actor speaks with
/// the voice of the sex and race it shows (`Game::voice_base`; issue #1051).
fn voice_base(g: &Game, sim: &SimState, speaker: FormId) -> Option<FormId> {
    sim.base_of(speaker.0).map(|b| g.voice_base_in(&sim.world, b, speaker))
}

/// Which response (index in record order) of a SayTo or Say line is being said: the
/// responses follow one another in stored order (`InfoDef::response_order`, #6461),
/// each for its length. A line of a conversation between actors is its first response
/// only (`Speech::conversation`).
pub fn speech_response(g: &Game, sim: &SimState, s: &Speech) -> usize {
    if s.conversation.is_some() {
        return g.data.infos.get(&s.info).and_then(|d| d.response_order().first().copied()).unwrap_or(0);
    }
    let lengths = line_lengths(g, sim, s);
    let order = g.data.infos.get(&s.info).map(|d| d.response_order()).filter(|o| o.len() == lengths.len());
    let order = order.unwrap_or_else(|| (0..lengths.len()).collect());
    let in_order: Vec<f64> = order.iter().map(|&r| lengths[r]).collect();
    // The pause after a response keeps it in place (#9017): its sound has ended and the
    // next one has not started.
    let pause = g.response_pause();
    let total = fnv_game::voice::said_seconds(&in_order, pause);
    order.get(fnv_game::voice::response_at(&in_order, pause, total - s.remaining)).copied().unwrap_or(0)
}

/// A response being said this frame.
struct Said {
    speaker: FormId,
    /// Where it is heard from: the talking activator it is said through, else the speaker
    /// (`fnv_game::game::Speech::place`, issues #2451 and #2768).
    place: FormId,
    /// Said through a talking activator: no distance attenuation ([`line_gain`]).
    through: bool,
    /// Heard through a talking activator's intercom EQ (issue #4486): a line said through
    /// one, or a conversation held through one (`fnv_game::dialogue::Conversation::through`,
    /// whose lines are placed on the actor and keep their distance).
    intercom: bool,
    /// That talking activator (`Speech::through`, `Conversation::through`).
    via: Option<FormId>,
    /// The actor base whose voice it is in place of the speaker's
    /// (`fnv_game::game::Speech::speaks_as`).
    speaks_as: Option<FormId>,
    info: FormId,
    /// Index in record order.
    response: usize,
    /// Seconds left (of the line for SayTo and Say, of the response in a conversation):
    /// only its direction is used.
    remaining: f64,
    /// A line of the conversation with the player.
    conversation: bool,
    /// Said as a 2D sound (Say's is2D, `fnv_game::game::Speech::two_d`): heard flat and
    /// whole wherever the player is, as the conversation's line is.
    two_d: bool,
    /// A line of the host's (`fnv_game::game::Speech::remote`), timed by the host.
    remote: bool,
}

/// Every response being said: the SayTo and Say lines, and the conversation's line.
///
/// A co-op guest's speaker saying a line of the host's (`Speech::remote`) is heard saying
/// that one only: a line of the guest's own by the same speaker (a hello at this player)
/// would take turns with it, each starting the sound over. No line is remote outside
/// co-op.
fn said_now(g: &Game, sim: &SimState) -> Vec<Said> {
    // Older hosts append their conversation after the speaker's cry. The guest
    // has already skipped echoes and lines first heard too late to start.
    let mut first_remote = HashMap::new();
    for (i, s) in g.speech.iter().enumerate().filter(|(_, s)| s.remote) {
        first_remote.entry(s.speaker).or_insert(i);
    }
    let mut out: Vec<Said> =
        g.speech.iter().enumerate().filter(|(i, s)| first_remote.get(&s.speaker).is_none_or(|first| first == i)).filter_map(|(_, s)| {
            let via = s.heard_through();
            if via == Some(FormId(0)) && !s.two_d {
                return None;
            }
            let through = said_through_activator(g, s);
            Some(Said { speaker: s.speaker, place: via.unwrap_or(s.speaker), through, intercom: through, via, speaks_as: s.speaks_as, info: s.info, response: speech_response(g, sim, s), remaining: s.remaining, conversation: false, two_d: s.two_d, remote: s.remote })
        }).collect();
    if let Some((c, line)) = g.dialogue.as_ref().and_then(|c| Some((c, c.line.as_ref()?))) {
        // Another player can kill the speaker mid-line. The conversation ends on the
        // game's next step (`Game::update_dialogue`): until then the cry has the voice
        // and the dead speaker's line does not start over (#10854). A line whose own
        // script killed its speaker goes on.
        let killed = g.coop_game && c.through.is_none() && g.is_dead(c.actor) && !g.killed_by_own_line(c.actor);
        if killed || first_remote.contains_key(&c.actor) {
            return out;
        }
        let order = g.data.infos.get(&line.info).map(|d| d.response_order()).unwrap_or_default();
        if let Some(&r) = order.get(line.response) {
            out.push(Said { speaker: c.actor, place: c.actor, through: false, intercom: c.through.is_some(), via: c.through, speaks_as: None, info: line.info, response: r, remaining: line.remaining, conversation: true, two_d: false, remote: false });
        }
    }
    out
}

/// Whether a Say or SayTo line is heard through a talking activator: said through one
/// (`Speech::through`), or said by one itself (a script's `IntercomRef.Say …`, issue
/// #9497: Dad's lines over Project Purity's intercoms and its pipe loudspeaker, TTW). Such
/// a line has no distance attenuation ([`line_gain`]) and plays through the intercom EQ,
/// as a line said through one does.
pub fn said_through_activator(g: &Game, s: &Speech) -> bool {
    s.heard_through().is_some() || g.is_talking_activator(s.speaker)
}

/// What to do about one speaker's sound this frame.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// The response already playing goes on.
    Keep,
    /// Start this response (stopping what the speaker was playing, if it is not over).
    Start(usize),
}

/// Where a line is heard from, and whether it is said through a talking activator
/// ([`Said::place`], [`Said::through`]).
pub type Source = (FormId, bool);

/// Compare a line being said with what its speaker is playing (line, response, time
/// left, [`Source`]). A line heard from elsewhere starts again from there: the same line
/// of a talking actor said through another activator replaces the first in the game
/// (`Game::say_line_through`) and must not stay at the first one's place, even while a
/// menu holds its timer (#2768).
pub fn step(playing: Option<(FormId, usize, f64, Source)>, info: FormId, response: usize, remaining: f64, source: Source) -> Step {
    match playing {
        Some((i, r, before, from)) if i == info && r == response && remaining <= before + 1e-6 && from == source => Step::Keep,
        _ => Step::Start(response),
    }
}

/// Whether a line's timer stands still, in which case its sound is paused and resumed
/// with it. A SayTo or Say line is held by menu mode (`Game::tick` advances it only
/// outside menus: the inventory, a container, a message box, a conversation with the
/// player). A line of the conversation itself goes on in real time by design and is held
/// only by a menu on top of the conversation (a message box). The pause menu holds every
/// line (`script.rs` does not tick under it).
pub fn line_held(conversation: bool, pause_menu: bool, in_menu: bool, menu_on_top: bool) -> bool {
    pause_menu || if conversation { menu_on_top } else { in_menu }
}

/// One cry of a long generic death file (issue #1539, `fnv_voice::cry`, voice.md §9.1):
/// the file decoded, split at its silences and one cry picked by `roll` (in [0, 1)), cut
/// out with its fades; with the cut and the file's length. `None`: the file plays whole
/// (short, silent, or not decodable).
pub fn one_cry(bytes: Vec<u8>, roll: f64) -> Option<(PcmSound, Cut, f64)> {
    let pcm = PcmSound::from_encoded(bytes).ok()?;
    let found = cry::cries(pcm.samples(), pcm.channels(), pcm.rate());
    let cut = cry::choose(&found, pcm.seconds(), roll)?;
    let samples = cry::cut_samples(pcm.samples(), pcm.channels(), pcm.rate(), &cut);
    Some((PcmSound::from_samples(samples, pcm.channels(), pcm.rate()), cut, pcm.seconds()))
}

/// Whether a response's file is cut to one cry ([`one_cry`]): a generic death file
/// (`fnv_voice::cry::is_generic_death`) longer than `fnv_voice::cry::LONG_SECONDS`, of a
/// line of one response said outside the conversation with the player.
pub fn cut_to_one_cry(path: &str, seconds: f64, responses: usize, conversation: bool) -> bool {
    !conversation && responses <= 1 && seconds > cry::LONG_SECONDS && cry::is_generic_death(path)
}

/// A response with no words in it: empty, or only dots and spaces (Generic's HELLO line
/// 0x0017AF3D is `...` [observed: FalloutNV.esm]). Such a line has no voice file by design,
/// so its having none is not counted as missing (#2758).
pub fn silent_text(text: &str) -> bool {
    text.chars().all(|c| c == '.' || c == '\u{2026}' || c.is_whitespace())
}

/// A sound whose line stopped this long before the sound's end is left to finish (the
/// line's clock and the sound's are not the same clock); earlier, it is stopped.
pub const TAIL_SECONDS: f64 = 0.25;

/// A host's line with less than this left when it was last seen here ran out there
/// ([`Playing::plays_out`]); with more, the host cut it. The guest hears of the end late, by
/// about one update of the host's lines (0.25 s) and a slow frame [design].
const HOST_LINE_OVER: f64 = 0.5;

fn load(mut state: ResMut<VoiceState>, play: Option<Res<PlayWorld>>, assets: Option<Res<nvf_assets::GameData>>) {
    if state.bank.is_some() {
        return;
    }
    if !state.asked {
        let (Some(play), Some(assets)) = (play, assets) else { return };
        state.asked = true;
        let (lo, vfs) = (play.lo, assets.vfs.clone());
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("nvf-voice".into()).spawn(move || {
            let t = Instant::now();
            let bank = VoiceBank::build(lo, vfs);
            let _ = tx.send((bank, t.elapsed().as_secs_f64()));
        });
        match spawned {
            Ok(_) => state.loader = Some(Mutex::new(rx)),
            Err(e) => warn!("voice is off: cannot start the index thread: {e}"),
        }
        return;
    }
    let got = state.loader.as_ref().and_then(|rx| rx.lock().ok().and_then(|r| r.try_recv().ok()));
    if let Some((bank, secs)) = got {
        info!(
            "voice ready in {secs:.2} s: {} lines, {} voice types, {} speakers with a voice type",
            bank.index.lines.len(),
            bank.index.voice_types.len(),
            bank.index.speakers.len()
        );
        state.bank = Some(Arc::new(bank));
        state.loader = None;
    }
}

/// Hand the bank to the runtime as its line-length hook, once both exist.
fn hook(state: Res<VoiceState>, settings: Res<VoiceSettings>, mut script: ResMut<ScriptState>) {
    if !settings.lengths {
        return;
    }
    let Some(bank) = state.bank.as_ref() else { return };
    if !script.rt.as_ref().is_some_and(|rt| rt.game.voice.is_none()) {
        return;
    }
    if let Some(rt) = script.rt.as_mut() {
        rt.game.voice = Some(bank.clone());
        info!("voice: lines last as long as their sound (fitted length without one)");
    }
}

/// The left and right gains of a line heard from where its speaker is now (0 out of
/// hearing), for the nearer listener (split screen's player 2 too:
/// `crate::sfx::SecondListener`).
fn placed_gains(sim: &SimState, player: Option<&Player>, second: Option<&SecondListener>, speaker: FormId, through: bool) -> [f32; 2] {
    let Some(p) = player else { return [1.0, 1.0] };
    match hearing(sim, p, speaker) {
        Some((at, _)) => {
            let g = heard_by(p.eye(), second, at, |d| line_gain(d, through));
            let [l, r] = heard_pan(p.eye(), p.heading, second, at);
            [l * g, r * g]
        }
        None => [0.0, 0.0],
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn play(
    mut commands: Commands,
    time: Res<Time<Real>>,
    settings: Res<VoiceSettings>,
    mut state: ResMut<VoiceState>,
    mut script: ResMut<ScriptState>,
    sim: Res<SimState>,
    (sounds, mut panned, player): (Option<ResMut<Assets<AudioSource>>>, Option<ResMut<Assets<Panned<AudioSource>>>>, Option<Res<Player>>),
    paused: Res<crate::pause::Paused>,
    // Not a line fading out after it was stopped (audio_out).
    sinks: Query<&AudioSink, (With<VoiceSound>, Without<Retiring>)>,
    (mut effects, mut by_actors): (MessageWriter<PlaySound>, MessageWriter<ActorSound>),
    (sfx, sfx_settings): (Option<Res<crate::sfx::Sfx>>, Option<Res<crate::sfx::SfxSettings>>),
    mut cut_sounds: Option<ResMut<Assets<Panned<PcmSound>>>>,
    (mut cover, second, mut occlusion, mut pipeline): (Option<ResMut<crate::sound_cover::SoundCover>>, Option<Res<SecondListener>>, Option<ResMut<crate::occlusion::Occlusion>>, Option<ResMut<crate::audio_decide::AudioPipeline>>),
) {
    let (player, second) = (player.as_deref(), second.as_deref());
    let st = &mut *state;
    let (Some(bank), Some(rt)) = (st.bank.clone(), script.rt.as_ref()) else { return };
    let g = &rt.game;
    let now = time.elapsed_secs_f64();
    let mut sounds = sounds;
    let said_now = said_now(g, &sim);
    // Lines cut to one cry this frame: (speaker, line, seconds), told to the game after.
    let mut cuts: Vec<(FormId, FormId, f64)> = Vec::new();
    // Lines no longer said: stop a sound that is not nearly over (the line was cut).
    // A held sound cannot finish by itself: it is stopped as well, but for the host's lines
    // that ran out while it was held.
    st.playing.retain(|speaker, p| {
        let said = said_now.iter().any(|s| s.speaker == *speaker && s.info == p.info);
        if !said && g.coop_game && p.plays_out(now) && !said_now.iter().any(|s| s.speaker == *speaker) {
            return true;
        }
        if !said && (p.held || now < p.ends_at - TAIL_SECONDS) {
            if let Some(e) = p.entity.take() {
                stop_sound(&mut commands, e, StopReason::Voice);
            }
            info!("voice: stopped {} line {} ({:.2} s before its end)", g.data.name(*speaker), g.data.name(p.info), p.ends_at - now);
        }
        said
    });
    // A line heard where it is said follows its speaker and the listener.
    let cover_now = std::time::Instant::now();
    for (speaker, p) in st.playing.iter() {
        if let Some(pan) = &p.pan {
            pan.set(placed_gains(&sim, player, second, p.place, p.through));
            // Muffled by what stands between (crate::occlusion); not a line said through a
            // talking activator, heard from its speaker.
            if let (Some(o), Some(pl), false) = (occlusion.as_deref_mut(), player, p.through) {
                if let (Some(entity), Some((at, _))) = (p.entity, hearing(&sim, pl, p.place)) {
                    o.track(entity, pan, at);
                }
            }
            // Heard at the listener while it plays, by the voice's fall-off
            // (`crate::sound_cover`); a held line makes no sound.
            let heard = player.filter(|_| p.entity.is_some() && !p.held && now < p.ends_at && *speaker != FormId::PLAYER_REF).and_then(|pl| hearing(&sim, pl, p.place));
            if let (Some((_, d)), Some(cover)) = (heard, cover.as_deref_mut()) {
                cover.note(Some(crate::sound_cover::SoundCover::key(crate::sound_cover::VOICE_KIND, u64::from(speaker.0))), line_gain(d, p.through), d, crate::sound_cover::LOOP_HOLD, cover_now);
            }
        }
    }
    // Whatever holds a line's timer holds its sound: the sink is paused, the sound's end
    // moves on by the time held, and both go on together.
    for (speaker, p) in st.playing.iter_mut() {
        // The companion wheel's reply goes on behind it (`fnv_game::companion_wheel`).
        // A co-op game where another player is in play: the scripts tick under this player's
        // menu (`script.rs`), so the lines go on with them.
        let pause = paused.0 && !g.world_runs_in_menu;
        let hold = if g.line_goes_on_in_menu(*speaker) { pause } else { line_held(p.conversation, pause, g.time_held(), g.menu.is_some()) };
        if hold {
            p.stand_still(time.delta_secs_f64());
        }
        if hold != p.held {
            p.held = hold;
            info!("voice: {} line {} {}", g.data.name(*speaker), g.data.name(p.info), if hold { "held (its timer stands still)" } else { "goes on" });
        }
        // The sink appears a frame or two after the sound was spawned.
        if let Some(sink) = p.entity.and_then(|e| sinks.get(e).ok()) {
            if hold && !sink.is_paused() {
                sink.pause();
            } else if !hold && sink.is_paused() {
                sink.play();
            }
        }
    }
    for s in &said_now {
        let k = s.response;
        let was = st.playing.get(&s.speaker).map(|p| (p.info, p.response, p.remaining, (p.place, p.through)));
        if step(was, s.info, k, s.remaining, (s.place, s.through)) == Step::Keep {
            if let Some(p) = st.playing.get_mut(&s.speaker) {
                p.remaining = s.remaining;
            }
            continue;
        }
        if let Some(old) = st.playing.remove(&s.speaker) {
            if old.held || now < old.ends_at - TAIL_SECONDS {
                if let Some(e) = old.entity {
                    stop_sound(&mut commands, e, StopReason::Voice);
                }
            }
        }
        let (placed, base) = voice_bases(g, &sim, s.speaker, s.speaks_as);
        let fitted = g.response_seconds_voiced(placed, base, s.info, k);
        let who = g.data.name(s.speaker);
        let number = bank.index.lines.get(&s.info.0).and_then(|l| l.responses.get(k)).map_or(0, |r| r.number);
        // A line said for its fixed speaker (INFO ANAM) by another actor (its own GetIsID
        // lets it: the Think Tank through Dr. Klein, the end slides' narrator) has its file
        // in the fixed speaker's folder only: tried after the speaker's own, as the line's
        // length is (`Game::response_seconds_as`) [observed: fnvtool voice line, INFO
        // 010134BA and 001614B2; hypothesis: the game plays that file].
        // A fixed speaker that is the placed base is no other actor: its file is in the
        // record's own voice, not the one the actor speaks with (issue #1051).
        let fixed = g.data.infos.get(&s.info).and_then(|d| d.speaker).filter(|f| Some(*f) != base && Some(*f) != placed);
        // The player speaks in the voice of the sex she or he is (`Game::voice_override`,
        // issue #2088), not the player record's; an actor a script gave a voice in that one.
        let own_voice = g.spoken_voice(placed, base);
        let own = match own_voice {
            Some(vt) => bank.file_for_voice(s.info.0, k, vt.0),
            None => base.and_then(|b| bank.file(s.info.0, k, b.0)),
        };
        // Last, the placed record's own voice, for a line bound to it (#10439).
        let file = own
            .or_else(|| fixed.and_then(|f| bank.file(s.info.0, k, f.0)))
            .or_else(|| bank.file_for_voice(s.info.0, k, g.record_voice(placed, base, s.info)?.0));
        // A line outside the conversation is heard from where it is said, or not at all;
        // a 2D one (Say's is2D) as the conversation's.
        // How far: from the nearer listener (`crate::sfx::heard_distance`).
        let heard = if s.conversation || s.two_d { None } else { Some(player.and_then(|p| hearing(&sim, p, s.place).map(|(at, _)| (at, heard_distance(p.eye(), second, at))))) };
        let out_of_hearing = match heard {
            Some(Some((_, d))) if !in_reach(d, s.through, None) => Some(format!("{d:.0} units away")),
            Some(None) if player.is_some() => {
                let cell = |r: FormId| speaker_place(&sim, r).and_then(|(c, _)| c).map_or("none".to_string(), |c| g.data.name(c));
                Some(format!("in another cell: {} vs the player's {}", cell(s.place), cell(FormId::PLAYER_REF)))
            }
            _ => None,
        };
        let pan = heard.map(|_| Pan::new(placed_gains(&sim, player, second, s.place, s.through)));
        // A response with a sound of its own plays it instead of the voice (creatures'
        // and robots' combat lines; docs/spec-notes/combat-dialogue.md §3).
        let own_sound = g.data.infos.get(&s.info).and_then(|d| d.responses.get(k)).and_then(|r| r.sound);
        if let Some(sound) = own_sound {
            let at = match heard {
                Some(Some((at, _))) => Some(at),
                _ => None,
            };
            if settings.play && out_of_hearing.is_none() {
                // Where it is said it goes by its distances, as another actor's sounds do
                // (audio.md §15.6): 105 lines name a 2D song.
                match at {
                    Some(at) => {
                        by_actors.write(ActorSound { sound, at });
                    }
                    None => {
                        effects.write(PlaySound { sound, at: None });
                    }
                }
            }
            st.started += 1;
            st.unheard += u64::from(out_of_hearing.is_some());
            info!("voice: {who} line {} response {number} plays its sound {}{}", g.data.name(s.info), g.data.name(sound), if out_of_hearing.is_some() { " [out of hearing]" } else { "" });
            st.playing.insert(
                s.speaker,
                Playing { info: s.info, place: s.place, through: s.through, via: s.via, response: k, entity: None, ends_at: now + fitted, remaining: s.remaining, path: None, started_at: now, held_secs: 0.0, remote: s.remote, conversation: s.conversation, held: false, pan, offset: 0.0 },
            );
            continue;
        }
        let mut offset = 0.0;
        let (entity, seconds) = match &file {
            Some(path) => {
                let mut seconds = bank.seconds(path).unwrap_or(fitted);
                // A long generic death file: one cry of it (issue #1539).
                let responses = g.data.infos.get(&s.info).map_or(0, |d| d.responses.len());
                let cry = if cut_to_one_cry(path, seconds, responses, s.conversation) {
                    let rng = st.rng.get_or_insert_with(|| SplitMix(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64)));
                    let roll = rng.next_f32() as f64;
                    bank.read(path).and_then(|b| crate::sfx::checked(path, b)).and_then(|b| one_cry(b, roll))
                } else {
                    None
                };
                if let Some((_, cut, total)) = &cry {
                    seconds = cut.span.seconds();
                    offset = cut.span.start;
                    st.one_cry += 1;
                    cuts.push((s.speaker, s.info, seconds));
                    let which = match cut.cry {
                        Some((k, n)) => format!("cry {} of {n}", k + 1),
                        None => "a stretch (no silence found)".to_string(),
                    };
                    info!("voice: one cry of {path}: {which}, {:.2}-{:.2} s of its {total:.2} s; {who} line {} ends with it", cut.span.start, cut.span.end, g.data.name(s.info));
                }
                // Played also out of hearing, silent: it is heard if the speaker comes
                // near (or the player does) while it lasts.
                // Said through a helmet or a speaker: the voice filter (crate::voice_filter).
                // The player's tweak leaves voices unfiltered [design: docs/design/tweaks.md].
                let filtered = !g.tweaks.no_voice_filter && crate::voice_filter::speaker_filtered(&sim, s.speaker);
                // Said through an intercom: its mild EQ (crate::voice_filter, #4486).
                let intercom = !filtered && s.intercom;
                // Said at a place: into the listener's room, cut at the line's end (unified audio_decide::decide).
                let room = sfx.as_ref().and_then(|x| x.room_reverb.clone());
                let wet_scale = sfx.as_ref().map_or(1.0, |x| x.room_reverb_wet_scale);
                let reverb_on = sfx_settings.as_ref().is_some_and(|x| x.reverb);
                let sound_id = crate::audio_decide::next_sound_id();
                let voice_pos = heard.flatten().map(|(at, _)| at);
                let voice_dist_gain = heard.flatten().map_or(1.0, |(_, d)| line_gain(d, s.through));
                let info = crate::audio_decide::SoundInfo {
                    id: sound_id,
                    form: Some(s.info),
                    path: path.clone(),
                    category: "voice".to_string(),
                    source: Some(s.speaker),
                    position: voice_pos,
                    looping: false,
                    reverb_control: 15,
                    min_distance: 0.0,
                    max_distance: 2000.0,
                    distance_gain: voice_dist_gain,
                };
                let rules = pipeline.as_deref().map(|p| &p.category_rules);
                let params = crate::audio_decide::decide(
                    &info,
                    &crate::audio_decide::DecideCtx {
                        room_preset: room,
                        room_wet_scale: wet_scale,
                        reverb_enabled: reverb_on,
                        voice_reverb_enabled: settings.reverb,
                        occlusion_muffle: 0.0,
                        is_voice: true,
                        is_placed: pan.is_some() && out_of_hearing.is_none(),
                        skip_reverb: false,
                        initial_decision: None,
                        category_rules: rules,
                    },
                );
                let reverb = params.reverb.clone();
                let needs_voice_ctrl = pipeline.as_deref().is_some_and(|p| p.audio_mods_active)
                    || params.level_db != 0.0
                    || params.muffle > 0.0
                    || params.lowpass_hz.is_some();
                let (entity, tracked_pan) = match (settings.play, cry.as_ref(), cut_sounds.as_mut()) {
                    // One cry: its samples, at the speaker's place (or whole at both ears).
                    (true, Some((pcm, ..)), Some(cut_sounds)) => {
                        let playback = PlaybackSettings::DESPAWN.with_volume(Volume::Linear(settings.volume.max(0.0)));
                        let pan = pan.clone().unwrap_or_else(|| Pan::new([1.0, 1.0]));
                        let handle = cut_sounds.add(Panned { voice_filter: filtered, intercom_eq: intercom, reverb: reverb.clone(), ..Panned::new(pcm.clone(), pan.clone()) });
                        (Some(commands.spawn((AudioPlayer::<Panned<PcmSound>>(handle), playback, VoiceSound, SoundCategory::Voice, crate::audio_decide::SoundEntityId(sound_id))).id()), Some(pan))
                    }
                    _ => match (settings.play, sounds.as_mut(), bank.read(path).and_then(|b| crate::sfx::checked(path, b))) {
                        (true, Some(assets), Some(bytes)) => {
                            let source = AudioSource { bytes: bytes.into() };
                            let volume = Volume::Linear(settings.volume.max(0.0));
                            let playback = PlaybackSettings::DESPAWN.with_volume(volume);
                            // The conversation's line, filtered, at both ears whole.
                            let pan = pan.clone().or_else(|| (filtered || intercom || needs_voice_ctrl).then(|| Pan::new([1.0, 1.0])));
                            match (&pan, panned.as_mut()) {
                                (Some(pan), Some(panned)) => {
                                    let handle = panned.add(Panned { voice_filter: filtered, intercom_eq: intercom, reverb: reverb.clone(), ..Panned::new(source, pan.clone()) });
                                    (Some(commands.spawn((AudioPlayer::<Panned<AudioSource>>(handle), playback, VoiceSound, SoundCategory::Voice, crate::audio_decide::SoundEntityId(sound_id))).id()), Some(pan.clone()))
                                }
                                _ => (Some(commands.spawn((AudioPlayer::new(assets.add(source)), playback, VoiceSound, SoundCategory::Voice, crate::audio_decide::SoundEntityId(sound_id))).id()), None),
                            }
                        }
                        _ => (None, None),
                    },
                };
                if let (Some(e), Some(pipe), Some(ctrl)) = (entity, pipeline.as_deref_mut(), tracked_pan) {
                    pipe.register_started(e, info, ctrl, &params, true);
                }
                // Split screen's player 2 always hears its own conversation
                // (`crate::audio_out::SplitSound`).
                if let Some(e) = entity.filter(|_| s.conversation) {
                    commands.entity(e).insert(crate::audio_out::OwnConversation);
                }
                st.started += 1;
                st.filtered += u64::from(filtered && entity.is_some());
                let reverb = reverb.filter(|_| entity.is_some());
                st.reverbed += u64::from(reverb.is_some());
                let place = match heard {
                    Some(Some((_, d))) => format!(" at {d:.0} units, gain {:.2}", line_gain(d, s.through)),
                    _ => String::new(),
                };
                let silent = match (&out_of_hearing, entity) {
                    (Some(why), _) => format!(" [out of hearing, {why}: silent and no subtitle while it is]"),
                    (None, None) => " [silent: voice playback is off]".to_string(),
                    (None, Some(_)) => String::new(),
                };
                let filter = if filtered {
                    " through the voice filter"
                } else if intercom {
                    " through the intercom EQ"
                } else {
                    ""
                };
                info!("voice: playing {path} ({seconds:.2} s) {who} line {} response {number}{place}{filter}{silent}", g.data.name(s.info));
                if let Some(r) = reverb {
                    info!("voice: {who} line {} response {number} in the room's reverb: {} (send {:.2}, cut at its end)", g.data.name(s.info), r.preset.name, r.send);
                }
                (entity, seconds)
            }
            None => {
                let text = g.data.infos.get(&s.info).and_then(|d| d.responses.get(k)).map_or("", |r| r.text.as_str());
                if let Some(why) = &out_of_hearing {
                    info!("voice: {who} line {} response {number} is out of hearing ({why}): no subtitle", g.data.name(s.info));
                }
                let vt = own_voice.map(|v| v.0).or_else(|| base.and_then(|b| bank.index.voice_of(b.0)));
                let line = MissingLine::new(&bank.index, s.speaker, base, s.info, k, vt);
                if !bank.recorded(s.info.0, k) {
                    // No voice has a file of it: never recorded, nothing to find (#6810).
                    st.unrecorded += 1;
                    info!("voice: {who} line {} response {number} has no recording in any voice (said silent, for its text's length)", g.data.name(s.info));
                } else if vt.is_none() {
                    // The speaker's record names no voice type: no file to look for (#10438).
                    st.voiceless += 1;
                    info!("voice: {who} has no voice type: line {} response {number} is said silent", g.data.name(s.info));
                } else {
                    info!("voice: no file for {who} line {} response {number} (voice type {}; tried {})", g.data.name(s.info), line.voice_type.as_deref().unwrap_or("none"), line.tried.as_deref().unwrap_or("no path"));
                    if !silent_text(text) {
                        st.missing += 1;
                        st.last_missing = Some(line);
                    }
                }
                (None, fitted)
            }
        };
        if let (Some(e), Some(pan), Some(Some((at, _))), Some(o), false) =
            (entity, &pan, heard, occlusion.as_deref_mut(), s.through)
        {
            o.track(e, pan, at);
        }
        st.unheard += u64::from(out_of_hearing.is_some());
        st.playing.insert(
            s.speaker,
            Playing { info: s.info, place: s.place, through: s.through, via: s.via, response: k, entity, ends_at: now + seconds, remaining: s.remaining, path: file, started_at: now, held_secs: 0.0, remote: s.remote, conversation: s.conversation, held: false, pan, offset },
        );
    }
    // The lines cut to one cry end with it (and DeathResponse comes then).
    if let Some(rt) = script.rt.as_mut() {
        for (speaker, info, seconds) in cuts {
            rt.game.cut_line_after(speaker, info, seconds);
        }
    }
}

pub struct VoicePlugin;

impl Plugin for VoicePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VoiceSettings>()
            .init_resource::<VoiceState>()
            .add_audio_source::<Panned<AudioSource>>()
            .add_audio_source::<Panned<PcmSound>>()
            .add_systems(Update, (load, hook, play).chain().in_set(PlaySet::Ui))
            .add_systems(Last, report);
        crate::settings::add_setting(
            app,
            crate::settings::Setting {
                key: "voice",
                group: crate::pause::GROUP_MENUS,
                label: "Dialogue voice",
                note: "On: lines are spoken. Off: they are silent from the next line on, and still last as long as their sound.",
                switches: "--no-voice",
                get: |w| w.resource::<VoiceSettings>().play,
                set: |w, on| {
                    let mut settings = w.resource_mut::<VoiceSettings>();
                    settings.play = on && !settings.fast_silent;
                },
                slider: None,
            },
        );
        crate::settings::add_setting(
            app,
            crate::settings::Setting {
                key: "dialogue-subtitles",
                group: crate::pause::GROUP_MENUS,
                label: "Talk subtitles",
                note: "On: in a conversation the dialogue box shows what is said to you. Off: the line is only heard; your choices still show.",
                switches: "--no-dialogue-subtitles",
                get: |_| dialogue_subtitles(),
                set: |_, on| set_dialogue_subtitles(on),
                slider: None,
            },
        );
        crate::settings::add_setting(
            app,
            crate::settings::Setting {
                key: "general-subtitles",
                group: crate::pause::GROUP_MENUS,
                label: "Overheard subtitles",
                note: "On: lines said near you outside your conversation show at the bottom of the screen. Off: they are only heard.",
                switches: "--no-general-subtitles",
                get: |_| general_subtitles(),
                set: |_, on| set_general_subtitles(on),
                slider: None,
            },
        );
    }
}

/// At exit: how many responses were played and how many were out of hearing.
fn report(mut exit: MessageReader<AppExit>, state: Res<VoiceState>) {
    if exit.read().next().is_some() {
        info!(
            "voice summary: {} responses started with a file, {} without one, {} started out of the player's hearing (silent, no subtitle while out of it), {} through the voice filter, {} through the room's reverb, {} long generic death files cut to one cry, {} with no recording in any voice, {} by a speaker without a voice type",
            state.started, state.missing, state.unheard, state.filtered, state.reverbed, state.one_cry, state.unrecorded, state.voiceless
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An actor whose Traits, the voice among them, come from a template speaks with the
    /// voice a script gave it, itself or as another speaker (`Speech::speaks_as`); one the
    /// script gave the template is the template's alone [observed: #11119].
    #[test]
    fn a_templated_actor_sounds_as_the_voice_a_script_gave() {
        use fnv_esm::raw::{write_subrecords, Subrecord};
        const OLD: FormId = FormId(0x910);
        const NEW: FormId = FormId(0x911);
        const MODEL: FormId = FormId(0x920);
        const COPY: FormId = FormId(0x921);
        const MODEL_REF: FormId = FormId(0x320);
        const COPY_REF: FormId = FormId(0x321);
        let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
        let id = |f: FormId| f.0.to_le_bytes().to_vec();
        let name = |s: &str| [s.as_bytes(), &[0]].concat();
        let record = |sig: &[u8; 4], f: u32, subs: &[Subrecord]| {
            let body = write_subrecords(subs);
            [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &f.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
        };
        let group = |label: [u8; 4], kind: i32, body: &[u8]| [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat();
        let health = || sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat());
        let voices = [record(b"VTYP", OLD.0, &[sub(b"EDID", name("OldVoice"))]), record(b"VTYP", NEW.0, &[sub(b"EDID", name("NewVoice"))])].concat();
        // ACBS of the copy: only the template flag for Traits (bit 0).
        let people = [
            record(b"NPC_", MODEL.0, &[sub(b"EDID", name("Model")), sub(b"VTCK", id(OLD)), health()]),
            record(b"NPC_", COPY.0, &[sub(b"EDID", name("Copy")), sub(b"ACBS", [vec![0; 22], vec![1, 0]].concat()), sub(b"TPLT", id(MODEL)), health()]),
        ]
        .concat();
        let placed = |r: FormId, edid: &str, base: FormId| record(b"ACHR", r.0, &[sub(b"EDID", name(edid)), sub(b"NAME", id(base)), sub(b"DATA", vec![0; 24])]);
        let cell = 0x200u32.to_le_bytes();
        let inside = group(cell, 6, &group(cell, 9, &[placed(MODEL_REF, "ModelREF", MODEL), placed(COPY_REF, "CopyREF", COPY)].concat()));
        let cells = [record(b"CELL", 0x200, &[sub(b"EDID", name("Room"))]), inside].concat();
        let header = record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]);
        let bytes = [header, group(*b"VTYP", 0, &voices), group(*b"NPC_", 0, &people), group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cells)))].concat();
        let plugin = fnv_esm::Plugin::parse(&bytes, "Voices.esp".into()).unwrap();

        // The voice the sound is looked up in, and the one the conditions read.
        let heard = |script: &str, r: FormId, speaks_as: Option<FormId>| {
            let mut state = crate::script::ScriptState::over_plugins(std::slice::from_ref(&plugin));
            let g = &mut state.rt.as_mut().unwrap().game;
            if !script.is_empty() {
                g.run_query(&format!("Begin Function {{ }}\n{script}\nEnd\n"), Default::default()).unwrap();
            }
            let (forms, refs) = (g.world.forms, g.world.placed);
            let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
            let (placed, base) = voice_bases(g, &sim, r, speaks_as);
            let sound = g.spoken_voice(placed, base).or_else(|| g.data.actors.get(&base.unwrap()).and_then(|a| a.voice));
            (sound, g.voice_type_of(r))
        };
        assert_eq!(heard("", COPY_REF, None), (Some(OLD), Some(OLD)));
        let given = "CopyREF.SetActorVoiceType NewVoice";
        assert_eq!(heard(given, COPY_REF, None), (Some(NEW), Some(NEW)));
        assert_eq!(heard(given, MODEL_REF, None), (Some(OLD), Some(OLD)), "the template keeps its own");
        assert_eq!(heard(given, MODEL_REF, Some(COPY)).0, Some(NEW), "a line said as that actor");
        let to_the_template = "ModelREF.SetActorVoiceType NewVoice";
        assert_eq!(heard(to_the_template, MODEL_REF, None), (Some(NEW), Some(NEW)));
        assert_eq!(heard(to_the_template, COPY_REF, None), (Some(OLD), Some(OLD)));
    }

    #[test]
    fn lines_with_no_words_are_silent() {
        assert!(silent_text("..."));
        assert!(silent_text(""));
        assert!(silent_text(" \u{2026} "));
        assert!(!silent_text("Hello."));
        assert!(!silent_text("...Hello?"), "words after the dots are said");
    }

    #[test]
    fn only_long_generic_death_lines_are_cut_to_one_cry() {
        let long = r"sound\voice\falloutnv.esm\maleadult07\generic_death_00175182_1.ogg";
        assert!(cut_to_one_cry(long, 15.23, 1, false));
        assert!(!cut_to_one_cry(long, 1.09, 1, false), "a short file plays whole");
        assert!(!cut_to_one_cry(long, 15.23, 2, false), "a line of several responses is left whole");
        assert!(!cut_to_one_cry(long, 15.23, 1, true), "the conversation's line is left whole");
        let named = r"sound\voice\falloutnv.esm\bennyvoice\vmsbennydialogue_death_00112233_1.ogg";
        assert!(!cut_to_one_cry(named, 15.23, 1, false), "a named NPC's own Death line is not cut");
    }

    #[test]
    fn dialogue_is_heard_by_distance() {
        assert_eq!(voice_gain(0.0), 1.0);
        assert_eq!(voice_gain(DIALOG_MIN_DISTANCE), 1.0);
        // Halfway out: 600/1300 of it, faded by half.
        let g = voice_gain(1300.0);
        assert!((g - 600.0 / 1300.0 * 0.5).abs() < 1e-5, "{g}");
        // Falling all the way, and nothing from the maximum on.
        assert!(voice_gain(1000.0) > voice_gain(1500.0) && voice_gain(1500.0) > voice_gain(1999.0));
        assert_eq!(voice_gain(DIALOG_MAX_DISTANCE), 0.0);
        assert_eq!(voice_gain(5000.0), 0.0);
    }

    /// A line said through a talking activator has no distance attenuation (GECK wiki
    /// SetTalkingActivatorActor, #2768): full volume and within hearing at any distance;
    /// other lines as before, the subtitle distance included.
    #[test]
    fn a_line_through_a_talking_activator_is_not_attenuated() {
        for d in [0.0, 1300.0, DIALOG_MAX_DISTANCE, 5000.0] {
            assert_eq!(line_gain(d, true), 1.0, "{d}");
            assert_eq!(line_gain(d, false), voice_gain(d), "{d}");
            assert!(in_reach(d, true, None) && in_reach(d, true, Some(500.0)), "{d}");
        }
        assert!(in_reach(1999.0, false, None) && !in_reach(DIALOG_MAX_DISTANCE, false, None));
        assert!(!in_reach(600.0, false, Some(500.0)) && in_reach(400.0, false, Some(500.0)));
    }

    /// An overheard line's subtitle shows only while its voice can be heard (#5335): not
    /// out to the 2,000 units where the voice falls silent, but while its gain is at least
    /// [`SUBTITLE_MIN_GAIN`]; through a talking activator at any distance; the player's
    /// subtitle distance, when set, wins.
    #[test]
    fn a_subtitle_shows_only_while_its_line_is_heard() {
        assert!(subtitle_in_reach(0.0, false, None) && subtitle_in_reach(1596.0, false, None));
        assert!(!subtitle_in_reach(1700.0, false, None) && !subtitle_in_reach(1900.0, false, None));
        assert!(in_reach(1900.0, false, None), "the sound still plays, faintly");
        // The edge is where the gain crosses the floor.
        let edge = (1200..2000).find(|&d| voice_gain(d as f32) < SUBTITLE_MIN_GAIN).unwrap();
        assert!((1600..1650).contains(&edge), "{edge}");
        for d in [0.0, 1500.0, 5000.0] {
            assert!(subtitle_in_reach(d, true, None), "{d}");
        }
        assert!(subtitle_in_reach(1900.0, false, Some(2500.0)) && !subtitle_in_reach(600.0, false, Some(500.0)));
    }

    /// The two subtitle switches (#7519): an overheard line's subtitle is drawn with
    /// Overheard subtitles on or when a script forces it; the dialogue menu's response
    /// text only with Talk subtitles on.
    #[test]
    fn each_kind_of_subtitle_follows_its_switch() {
        assert!(overheard_drawn(true, false) && overheard_drawn(true, true));
        assert!(!overheard_drawn(false, false), "off: an overheard line is only heard");
        assert!(overheard_drawn(false, true), "a forced subtitle shows with the switch off");
        assert_eq!(talk_line(Some("Hello.".into()), true).as_deref(), Some("Hello."));
        assert_eq!(talk_line(Some("Hello.".into()), false), None);
        assert_eq!(talk_line(None, true), None);
    }

    /// The defaults: talk subtitles and overheard subtitles both on (#7519; overheard on by
    /// the owner's decision of 2026-12-13, #7527). The constants, not the process's
    /// switches, which another test may have set.
    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn talk_and_overheard_subtitles_start_on() {
        assert!(DIALOGUE_SUBTITLES_DEFAULT);
        assert!(GENERAL_SUBTITLES_DEFAULT);
    }

    #[test]
    fn a_sound_is_held_with_its_lines_timer() {
        // (conversation, pause menu, menu mode, a menu on top of the conversation)
        // A SayTo line: free in the world, held by any menu and by a conversation.
        assert!(!line_held(false, false, false, false));
        assert!(line_held(false, false, true, false));
        assert!(line_held(false, false, true, true));
        // The conversation's own line: menu mode is the conversation itself, so it plays;
        // a message box on top holds it.
        assert!(!line_held(true, false, true, false));
        assert!(line_held(true, false, true, true));
        // The pause menu holds everything.
        assert!(line_held(true, true, true, false));
        assert!(line_held(false, true, false, false));
    }

    /// #9143: a line whose begin script opens a menu is held from its first frame on, so
    /// its sound stays at its very start. The clock's rounding must not put it before that
    /// on some frames: there is nothing to show there, and a mouth following it flickered.
    #[test]
    fn a_sound_held_from_its_start_is_never_before_it() {
        use std::time::Duration;
        let who = FormId(0x10);
        for start in [12.3, 95.7, 640.1] {
            let mut clock = Duration::from_secs_f64(start);
            let mut st = VoiceState::default();
            st.test_say(who, "a.ogg", clock.as_secs_f64(), 3.0);
            for i in 0..600u64 {
                let dt = Duration::from_nanos(15_000_000 + (i * 7_919_333) % 3_000_000);
                clock += dt;
                st.test_hold(dt.as_secs_f64());
                let at = st.spoken().next().unwrap().position(clock.as_secs_f64());
                assert!((0.0..1e-9).contains(&at), "frame {i} from {start}: {at:e}");
            }
            // Let go, it goes on from there.
            let at = st.spoken().next().unwrap().position(clock.as_secs_f64() + 0.8);
            assert!((at - 0.8).abs() < 1e-9, "{at}");
        }
    }

    #[test]
    fn a_sound_starts_once_per_response() {
        let (a, b) = (FormId(0x10), FormId(0x11));
        let here = (FormId(0x20), false);
        // Nothing playing: start.
        assert_eq!(step(None, a, 0, 4.0, here), Step::Start(0));
        // The same response, time running down: keep.
        assert_eq!(step(Some((a, 0, 4.0, here)), a, 0, 3.9, here), Step::Keep);
        // A menu holds script time: still the same sound.
        assert_eq!(step(Some((a, 0, 3.9, here)), a, 0, 3.9, here), Step::Keep);
        // The line's next response.
        assert_eq!(step(Some((a, 0, 2.1, here)), a, 1, 1.9, here), Step::Start(1));
        // Another line by the same speaker.
        assert_eq!(step(Some((a, 1, 1.9, here)), b, 0, 5.0, here), Step::Start(0));
        // The same line said again: its time left went up.
        assert_eq!(step(Some((a, 0, 0.4, here)), a, 0, 4.0, here), Step::Start(0));
    }

    fn overlapping_lines(actor: FormId, greeting: FormId, death: FormId) -> ScriptState {
        use fnv_game::data::InfoDef;
        use fnv_game::dialogue::{Conversation, Line};
        use fnv_game::game::LineLook;

        let mut state = ScriptState::over_plugins_with(&[], |data| {
            for info in [greeting, death] {
                data.infos.insert(info, InfoDef { responses: vec![Default::default()], ..Default::default() });
            }
        });
        let g = &mut state.rt.as_mut().unwrap().game;
        g.dialogue = Some(Conversation {
            actor, through: None, choices: vec![], topic_list: false, lines: 1, then: None, ending: false,
            line: Some(Line { topic: FormId(0x301), info: greeting, response: 0, remaining: 4.0 }),
        });
        g.speech.push(Speech {
            speaker: actor, target: None, topic: FormId(0x302), info: death, remaining: 1.0,
            say_to: false, greeting: false, farewell: false, conversation: None, earlier_topics: vec![],
            hello: false, look: LineLook::Both, response: 0, force_subtitles: false, local_subtitles: false, remote_source: None, two_d: false,
            end_ran: false, remote: true, leads_on: false, through: None, speaks_as: None,
        });
        state
    }

    #[test]
    fn a_remote_death_cry_takes_priority_over_the_same_actors_greeting() {
        let (actor, other) = (FormId(0x201), FormId(0x202));
        let (greeting, death) = (FormId(0x401), FormId(0x402));
        let sim = crate::sim::test_world::sim(vec![], vec![]);
        let mut state = overlapping_lines(actor, greeting, death);
        let g = &mut state.rt.as_mut().unwrap().game;

        // #10854: while the timers stand still, the greeting must not replace the cry each frame.
        let mut playing = None;
        for expected in [Step::Start(0), Step::Keep] {
            let now = said_now(g, &sim);
            assert_eq!(now.len(), 1);
            let s = &now[0];
            assert_eq!((s.speaker, s.info), (actor, death));
            let source = (s.place, s.through);
            assert_eq!(step(playing, s.info, s.response, s.remaining, source), expected);
            playing = Some((s.info, s.response, s.remaining, source));
        }

        let lines = |g: &Game| said_now(g, &sim).iter().map(|s| (s.speaker, s.info)).collect::<Vec<_>>();
        g.speech[0].speaker = other;
        assert_eq!(lines(g), [(other, death), (actor, greeting)]);
        g.speech.clear();
        assert_eq!(lines(g), [(actor, greeting)]);
    }

    #[test]
    fn a_host_plays_the_cry_and_not_the_dead_speakers_line() {
        let (actor, greeting, death) = (FormId(0x201), FormId(0x401), FormId(0x402));
        let sim = crate::sim::test_world::sim(vec![], vec![]);
        let mut state = overlapping_lines(actor, greeting, death);
        let g = &mut state.rt.as_mut().unwrap().game;
        g.speech[0].remote = false;
        g.extra.entry(actor).or_default().dead = true;
        assert!(said_now(g, &sim).iter().any(|s| s.conversation), "solo dialogue is unchanged");

        g.coop_game = true;
        g.world_runs_in_menu = true;
        let now = said_now(g, &sim);
        assert_eq!(now.len(), 1);
        assert_eq!(now[0].info, death);
        g.speech.clear();
        assert!(said_now(g, &sim).is_empty(), "the dead speaker does not start its line over");
        g.dialogue.as_mut().unwrap().through = Some(FormId(0x203));
        assert_eq!(said_now(g, &sim)[0].info, greeting, "a line through an activator goes on");
    }

    /// #10854: the host's lines run on its clock, so one can end while this guest's menu
    /// holds its sound. Returns the seconds the cry's sound ran in all, with its line
    /// dropped by the host with `left` seconds to go, and whether it was still there when
    /// the menu let it go.
    fn cry_held_past_its_line(left: f64) -> (f64, bool) {
        use fnv_vfs::Vfs;
        const STEP: f64 = 0.05;
        let (actor, greeting, death) = (FormId(0x201), FormId(0x401), FormId(0x402));
        let temp = tempfile::tempdir().unwrap();
        let bank = VoiceBank::new(Default::default(), Arc::new(Vfs::open(temp.path(), &[]).unwrap()));
        let mut state = overlapping_lines(actor, greeting, death);
        let g = &mut state.rt.as_mut().unwrap().game;
        (g.coop_game, g.coop_guest) = (true, true);
        g.extra.entry(actor).or_default().dead = true;
        g.speech[0].remaining = 4.0;
        assert!(g.time_held(), "the conversation holds the guest's world");
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_secs_f64(STEP)))
            .insert_resource(state)
            .insert_resource(crate::sim::test_world::sim(vec![], vec![]))
            .insert_resource(VoiceSettings { play: false, ..Default::default() })
            .insert_resource(VoiceState { bank: Some(Arc::new(bank)), ..Default::default() })
            .insert_resource(crate::pause::Paused(false))
            .add_message::<PlaySound>()
            .add_message::<ActorSound>()
            .add_systems(Update, play);
        fn game(app: &mut App) -> &mut Game<'static> {
            &mut app.world_mut().resource_mut::<ScriptState>().into_inner().rt.as_mut().unwrap().game
        }
        let playing = |app: &App| app.world().resource::<VoiceState>().spoken().any(|s| s.info == death);
        for _ in 0..4 {
            app.update();
        }
        assert!(playing(&app));
        game(&mut app).speech[0].remaining = left;
        app.update();
        game(&mut app).speech.clear();
        for _ in 0..20 {
            app.update();
        }
        let kept = playing(&app);
        game(&mut app).dialogue = None;
        let mut heard = 0.0;
        while playing(&app) && heard < 60.0 {
            let now = app.world().resource::<Time<Real>>().elapsed_secs_f64();
            heard = app.world().resource::<VoiceState>().spoken().next().unwrap().position(now);
            app.update();
        }
        (heard, kept)
    }

    #[test]
    fn a_cry_a_pause_held_is_heard_to_its_end() {
        let whole = fnv_game::game::fitted_seconds(0);
        let (heard, kept) = cry_held_past_its_line(0.1);
        assert!(kept, "the cry waits for the pause to end");
        assert!((heard - whole).abs() <= 0.11, "heard {heard} of {whole} s, then over");
        // One the host cut short is not finished here.
        assert_eq!(cry_held_past_its_line(3.0), (0.0, false));
    }

    #[test]
    fn an_older_hosts_two_lines_use_one_voice_slot() {
        let (actor, greeting, death) = (FormId(0x201), FormId(0x401), FormId(0x402));
        let sim = crate::sim::test_world::sim(vec![], vec![]);
        let mut state = overlapping_lines(actor, greeting, death);
        let g = &mut state.rt.as_mut().unwrap().game;
        g.dialogue = None;
        g.coop_game = true;
        g.coop_guest = true;
        let mut cry = g.speech.pop().unwrap();
        let talk = Speech { info: greeting, topic: FormId(0x301), remaining: 4.0, ..cry.clone() };
        let mut playing = None;
        for expected in [Step::Start(0), Step::Keep] {
            g.set_remote_speech(vec![cry.clone(), talk.clone()], |_| false);
            let now = said_now(g, &sim);
            assert_eq!(now.len(), 1);
            let s = &now[0];
            assert_eq!((s.speaker, s.info), (actor, death));
            let source = (s.place, s.through);
            assert_eq!(step(playing, s.info, s.response, s.remaining, source), expected);
            playing = Some((s.info, s.response, s.remaining, source));
            cry.remaining -= 0.1;
        }

        // A new listener first hears the cry with too little time left.
        g.set_remote_speech(Vec::new(), |_| false);
        cry.remaining = 0.01;
        g.set_remote_speech(vec![cry, talk], |_| false);
        assert_eq!(said_now(g, &sim)[0].info, greeting);
    }

    /// One talking actor's line said through a second activator while a menu holds its
    /// timer (the same line, response and time left): the sound starts again from the
    /// second activator instead of staying at the first (#2768); so does a line that
    /// starts or stops going through an activator at the same place.
    #[test]
    fn a_line_moved_to_another_activator_starts_again_there() {
        let line = FormId(0x10);
        let (first, second, actor) = (FormId(0x601), FormId(0x607), FormId(0x502));
        assert_eq!(step(Some((line, 0, 3.0, (first, true))), line, 0, 3.0, (first, true)), Step::Keep);
        assert_eq!(step(Some((line, 0, 3.0, (first, true))), line, 0, 3.0, (second, true)), Step::Start(0));
        assert_eq!(step(Some((line, 1, 1.0, (first, true))), line, 1, 1.0, (second, true)), Step::Start(1));
        assert_eq!(step(Some((line, 0, 3.0, (actor, false))), line, 0, 3.0, (actor, true)), Step::Start(0));
    }

    #[test]
    fn a_missing_line_names_what_its_path_is_built_from() {
        let mut ix = fnv_voice::VoiceIndex { plugins: vec!["FalloutNV.esm".into()], ..Default::default() };
        ix.lines.insert(0x0006_789A, fnv_voice::Line { quest: Some(1), topic: Some(2), speaker: None, responses: vec![fnv_voice::Response { number: 3, ..Default::default() }] });
        ix.edids.insert(1, "VMS16".into());
        ix.edids.insert(2, "GREETING".into());
        ix.voice_types.insert(7, "MaleAdult01Default".into());
        let l = MissingLine::new(&ix, FormId(0x10), Some(FormId(0x20)), FormId(0x0006_789A), 0, Some(7));
        assert_eq!((l.quest.as_deref(), l.topic.as_deref(), l.response), (Some("VMS16"), Some("GREETING"), Some(3)));
        assert_eq!(l.voice_type.as_deref(), Some("MaleAdult01Default"));
        assert_eq!(l.tried.as_deref(), Some(r"sound\voice\falloutnv.esm\maleadult01default\vms16_greeting_0006789a_3.ogg"));
        // No voice type: nothing to try.
        let l = MissingLine::new(&ix, FormId(0x10), None, FormId(0x0006_789A), 0, None);
        assert_eq!((l.voice_type, l.tried), (None, None));
    }

    /// #10224: a line Say has an activator speak as another actor is played in that actor's
    /// voice, the activator's own line in none of his.
    #[test]
    fn a_line_said_as_another_actor_is_in_his_voice() {
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm};
        let base = |id: u32, sig: &[u8; 4], data| BaseForm { id: FormId(id), sig: *sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data };
        let bases = vec![
            base(0x800, b"ACTI", BaseData::Activator),
            base(0x801, b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
        ];
        let sim = crate::sim::test_world::sim(bases, vec![crate::sim::test_world::placed(0x900, 0x800)]);
        let script = ScriptState::over_no_plugins();
        let g = &script.rt.as_ref().unwrap().game;
        let (activator, actor) = (Some(FormId(0x800)), Some(FormId(0x801)));
        assert_eq!(voice_bases(g, &sim, FormId(0x900), None), (activator, activator));
        assert_eq!(voice_bases(g, &sim, FormId(0x900), actor), (actor, actor));
    }

    /// A talking activator that says a line itself (TTW's Project Purity intercoms and
    /// pipe loudspeaker, issue #9497) is heard as a line said through one: no distance
    /// fall-off and the intercom EQ. An actor's own line is not.
    #[test]
    fn a_talking_activator_saying_a_line_itself_is_heard_through_it() {
        use fnv_esm::raw::{write_subrecords, Subrecord};
        use fnv_game::game::LineLook;
        fn sub(sig: &[u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
            Subrecord { sig: *sig, data: data.into(), extended: false }
        }
        fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
            let body = write_subrecords(subs);
            [&sig[..], &(body.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
        }
        fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
            [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), sig, &[0; 4], &[0; 8], body].concat()
        }
        let header = [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat();
        let bytes = [
            record(b"TES4", 0, &[sub(b"HEDR", header)]),
            top(b"NPC_", &[record(b"NPC_", 7, &[sub(b"EDID", b"Player\0")]), record(b"NPC_", 0x801, &[sub(b"EDID", b"Dad\0")])].concat()),
            top(b"TACT", &record(b"TACT", 0x800, &[sub(b"EDID", b"MQ05PipeSpeakerActivator\0")])),
        ]
        .concat();
        let plugin = fnv_esm::Plugin::parse(&bytes, "TactTest.esm".into()).unwrap();
        let mut state = ScriptState::over_plugins(&[plugin]);
        let game = &mut state.rt.as_mut().unwrap().game;
        let (speaker_ref, actor_ref) = (FormId(0xff00_0201), FormId(0xff00_0202));
        game.world.place_as(speaker_ref, FormId(0x800), None, [0.0; 3], [0.0; 3]).unwrap();
        game.world.place_as(actor_ref, FormId(0x801), None, [0.0; 3], [0.0; 3]).unwrap();
        let line = |speaker: FormId, through: Option<FormId>| Speech {
            speaker,
            target: None,
            topic: FormId(0x400),
            info: FormId(0x401),
            remaining: 1.0,
            say_to: false,
            greeting: false,
            farewell: false,
            conversation: None,
            earlier_topics: Vec::new(),
            hello: false,
            look: LineLook::Both,
            response: 0,
            force_subtitles: false,
            local_subtitles: false,
            remote_source: None,
            two_d: false,
            end_ran: false,
            remote: false,
            leads_on: false,
            through,
            speaks_as: None,
        };
        assert!(game.is_talking_activator(speaker_ref));
        assert!(said_through_activator(game, &line(speaker_ref, None)), "the activator speaking itself");
        assert!(said_through_activator(game, &line(actor_ref, Some(speaker_ref))), "an actor through the activator");
        assert!(!said_through_activator(game, &line(actor_ref, None)), "an actor in the room");
        let sim = crate::sim::test_world::sim(Vec::new(), Vec::new());
        let mut copy = line(actor_ref, None);
        copy.remote_source = Some(fnv_game::game::RemoteSource { through: Some(speaker_ref), local_subtitles: false });
        game.set_remote_speech(vec![copy], |_| false);
        let heard = said_now(game, &sim);
        assert_eq!(heard.len(), 1);
        assert_eq!((heard[0].speaker, heard[0].place, heard[0].via), (actor_ref, speaker_ref, Some(speaker_ref)));
        assert!(heard[0].through && heard[0].intercom);
        game.speech[0].remote_source.as_mut().unwrap().through = Some(FormId(0));
        assert!(said_now(game, &sim).is_empty());
        game.speech[0].two_d = true;
        assert_eq!(said_now(game, &sim).len(), 1);
    }
}
