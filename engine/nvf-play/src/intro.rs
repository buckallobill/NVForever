//! Films: the intro film before a new game, and the films scripts play (PlayBink).
//!
//! **The intro** (`Video\FNVIntro.bik`, the owner's choice of film, 2026-10-15, or the
//! INI's `sIntroMovie`, none when that is empty: `crate::game_start`): chosen New Game on
//! the main menu (`crate::main_menu`) plays it, then the opening begins. Any key or a
//! click skips it. The game stays held under it as under the main menu
//! (`crate::pause::Paused`).
//!
//! **The opening waits for the world's pipelines** (#7294). The world camera is off behind
//! the main menu (nvforever `menu_view`, #4918), so none of the house's pipelines are asked
//! for until New Game; they compile under the film. A film skipped at once, or none (no
//! file, `sIntroMovie=` empty), left the opening to run on a view whose meshes, post and
//! tonemapping were not drawn yet: a flat clear colour for as long as they compiled
//! [observed: player report quoted in #7294, DX12, a Continue's screen gave up on 101
//! pipelines after 15 s; on DX12 there is no pipeline cache]. So once the film is over the
//! game stays held behind black for [`OPENING_GATE_FRAMES`] frames after New Game (the
//! camera on, its pipelines asked for, the count back from the render world), then for the
//! pipeline gate the loading screens use (`Loading::pipelines_busy`, set by nvforever
//! `world::loading_gate`): while any is still compiling a loading screen
//! (`crate::loading::CoverRequest`, a picture for anywhere) covers the wait. It goes on once
//! none is waited for ([`SETTLE_SECS`] and [`SETTLE_FRAMES`] later, as a screen settles),
//! or without them once their count has not fallen for [`OPENING_STALL_SECS`], or after
//! [`TIMEOUT_SECS`] in all, so a pipeline that never comes cannot hold the game. Log:
//! `intro: pipeline gate passed (none waited for)`, `intro: <n> pipelines still compiling;
//! the opening waits behind a loading screen`, `intro: pipeline gate passed after <s> s`,
//! or the warning `intro: <n> pipelines not ready after <s> s; the opening goes on without
//! them`.
//!
//! **Nothing of the world shows from New Game until the opening hides it itself** (#8457, a
//! player report: the room drawn piece by piece before the film, and for about 1.1 s after
//! the film was skipped). Three rules, all checked from the log:
//!
//! - *The cover is drawable before the world's view is.* The film's root (black, the
//!   picture on it) is an interface node, and the interface of a view is drawn with a
//!   pipeline of that view's own format [documented: bevy_ui_render 0.20.1 `pipeline.rs`,
//!   `UiPipelineKey::target_format`]. Under the main menu the interface is drawn by the
//!   menu's own camera (nvforever `menu_view`); the world's camera has another format, so
//!   its interface pipeline was first asked for in the frame it came back on, behind the
//!   room's hundred pipelines, and until it was compiled no interface was drawn over the
//!   world's view: 5.0 and 6.3 s on a cold driver cache, 0.84 s on a warm one [observed
//!   2026-12-19, main e50da1877d, `NVF_PLAY_TEST_PIPELINE_LOG`: `pipeline 131 asked:
//!   ui_pipeline` right after `main menu: 3D view on again`, and a screenshot of the window
//!   0.25 s and 3 s into the film that is the view's flat clear colour]. Now the interface
//!   pipelines of the formats a view can have are asked for at start-up, and the menu's
//!   camera keeps drawing the film until they are ready (nvforever `cover_audit`,
//!   `menu_view`); the opening's gate counts its frames from the view coming on
//!   ([`Intro::view_still_off`]).
//! - *The black stays until the opening hides the world.* A film that is over (skipped or
//!   played out) leaves its black root up, the picture taken off it: one node from New
//!   Game on, never one taken down and another put up. Once the pipeline gate is passed the
//!   game runs under it, and the black comes down only when the grade has hidden the world
//!   for [`REVEAL_HIDDEN_FRAMES`] frames ([`WorldHidden`], from nvforever `imagespace`: a
//!   fade that covers the picture, or a black screen; in the base game the opening's
//!   WhiteISFX and MQ08AllBlackedOutISFX, which came 0.07 to 0.2 s after the opening began
//!   here and 1.1 s after in the report), or after [`REVEAL_CAP_SECS`] of running game
//!   without it, so a load order whose opening never hides the world is not left black
//!   (the pause menu's time is not counted). Under the running game the black is below the
//!   menus ([`REVEAL_Z`]), so the pause menu shows over it.
//! - *It is counted.* While a cover is wanted ([`CoverWanted`]) the render world counts the
//!   frames the world's view was drawn and those in which the cover was not drawable over
//!   it ([`CoverWatch`], nvforever `cover_audit`); the lines below say both.
//!
//! Log: `intro: first picture <s> s after New Game: black until then; world view drawn in
//! <n> frame(s), uncovered in <u>`; `intro: black cover down <s> s after the opening began:
//! the world is hidden by <what>; world view drawn in <n> frame(s) since New Game,
//! uncovered in <u>`, or the warning `intro: nothing hid the world in <s> s of the opening;
//! the black cover comes down without it (fallback); …`; a few frames later, when the
//! render world's last counts are in, `intro: cover audit: world view drawn in <n> frame(s)
//! under the cover, uncovered in <u>`.
//!
//! **PlayBink** (`fnv_game::functions::misc::play_bink`, docs/spec-notes/bink-films.md):
//! a film a script asks for plays once the player is in the world and no menu, loading
//! screen or other film is up, full screen over everything, with its sound. The game is
//! held as under the pause menu while it plays (`Paused`, `PlayState::Menu`): scripts,
//! the clock and the world's sounds stop [documented: GECK wiki PlayBink, playing a film
//! "appears to stop game time"]; afterwards the game goes on where it was. Esc ends it
//! when the call made it interruptible [documented: the page, "the user can interrupt
//! the Bink by hitting the escape key"]; the music pauses under it when asked
//! (`pauseMusic`, [`Intro::silences_music`]); a letterboxed film is fitted inside the
//! window with black around it, else stretched over the whole window [hypothesis: the
//! page only says letterboxing is skipped]. `muteAudio 0` keeps the world's sounds going
//! under the film while the game stays held [documented: the page, "the game's world
//! sounds will continue to play"]: the placed and background loops (`crate::ambient`)
//! and the world's radios (`crate::radio`) are not paused
//! ([`Intro::film_keeps_world_sound`]); lines being said stay held with the scripts
//! that time them [hypothesis]. The file must be loose under
//! `Data` [documented: the page, "can't be packaged into a BSA File"]: one that is not
//! there is skipped and the game goes on at once (the opening's `fnvlogo1.bik`,
//! `fnvlogo2.bik` and `vb01.bik` are not in the owner's `Data\Video`, which holds only
//! `FNVIntro.bik` [observed 2026-10-18]). The opening's own call for the intro film
//! (`QUST 0x00102037` stage 0, [observed: decoded scripts]) is not played again once
//! the main menu has shown it in this run. Unattended runs (a test aid set) do not play
//! scripted films unless `NVF_PLAY_TEST_FILMS=1`, so the opening's call does not hold
//! every smoke run for the intro's three minutes.
//!
//! The file is Bink video 1 (`BIKi`), 1280×720 at 30 frames a second with 48 kHz stereo
//! sound [observed: its header and a decode of its first 300 frames, 2026-10-15]; the
//! original's INI names another film for its start (`sIntroMovie=Fallout INTRO Vsk.bik`,
//! not in the owner's `Data\Video`) [documented: Fallout_default.ini]. It is decoded by the
//! `infinitier_bik_decoder` crate (docs/design/dependencies.md) on a thread of its own,
//! read straight from the loose file (it is 353 MB), a few frames ahead; each frame is
//! shown when its time has come by the wall clock since the film started (late frames are
//! dropped), the sound plays from a queue the decoder fills. The picture is fitted inside
//! the window, black around it. A film skipped stops its decoder and fades its sound
//! out over the sound it has queued (`crate::audio_out::stop_sound`, #2217: not cut
//! mid-waveform; counted as a film stop in `sfx declicks: …`), silence once that runs
//! out, then the sound ends; a film played to its end lets its sound play out what it
//! has queued and end on its own.
//!
//! Built with the cargo feature `intro-video`, on by default (its decoder is
//! GPL-3.0-or-later, as NVForever is: owner decision 2026-10-15). A build without it
//! (`--no-default-features`) goes straight to the opening (`intro: not built in`) and
//! skips scripted films (`film: … not built in`).
//!
//! Log: `intro: playing <file> (<w>x<h>, <n> frames)`, `intro: skipped at <s> s` or
//! `intro: ended after <s> s`, `intro: <file>: <why>` when it cannot play (the game then
//! starts at once). Scripted films: `film: playing <path> (<w>x<h>, <n> frames, PlayBink
//! …)`, `film: skipped at <s> s` / `film: ended after <s> s`, `film: the game goes on`,
//! `film: <path>: <why>; the game goes on` when it cannot play, `film: <path>: …not
//! played…` when it is passed over. Test aids: `NVF_PLAY_TEST_INTRO_SKIP=<seconds>` skips
//! every film after that long; `NVF_PLAY_TEST_INTRO_SHOT=<seconds>` saves a screenshot
//! of the first film at that time, `intro.png` (the intro) or `film.png` (a scripted
//! one), in the working folder; `NVF_PLAY_TEST_FILMS=1` plays scripted films in an
//! unattended run.

use crate::loading::{CoverRequest, Loading, Uncover, SETTLE_FRAMES, SETTLE_SECS, TIMEOUT_SECS};
use crate::pause::Paused;
use crate::{PlaySet, PlayState};
#[cfg(feature = "intro-video")]
use bevy::asset::RenderAssetUsages;
use bevy::audio::{ChannelCount, Decodable, Sample, SampleRate, Source};
use crate::audio_out::{stop_sound, AddAudioSource, StopReason};
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
#[cfg(feature = "intro-video")]
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::window::PrimaryWindow;
use fnv_game::functions::ui::FilmRequest;
#[cfg(feature = "intro-video")]
use infinitier_bik_decoder::{BikOutputFormat, BikPixels, BikStreamingDecoder};
#[cfg(feature = "intro-video")]
use nvf_assets::GameData;
use std::collections::VecDeque;
use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
#[cfg(feature = "intro-video")]
use std::sync::mpsc::sync_channel;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The film unless the INI names another [owner, 2026-10-15] (`crate::game_start`).
pub const FILM: &str = crate::game_start::DEFAULT_INTRO;
/// Frames decoded ahead of the one shown.
#[cfg(feature = "intro-video")]
const AHEAD: usize = 8;

/// Play the intro, then start the game (sent by the main menu's New Game).
#[derive(Message, Debug, Clone, Copy)]
pub struct PlayIntro {
    /// The frame New Game was chosen, the main menu taken down in it: the film's black
    /// cover goes up in the same frame, so no frame of the world behind shows (#6233).
    pub asked_frame: u32,
}

/// What the decoder thread shares: the sound queue, its format, and stop / done flags.
struct Shared {
    sound: Mutex<VecDeque<i16>>,
    format: Mutex<Option<(u8, u32)>>,
    stop: AtomicBool,
    done: AtomicBool,
}

/// A frame: its number and its pixels (RGBA).
type Frame = (u32, Vec<u8>);

struct Playing {
    frames: Mutex<Receiver<Frame>>,
    shared: Arc<Shared>,
    image: Handle<Image>,
    size: Vec2,
    frame_secs: f64,
    /// A valid decoded frame has reached the live image; Android cover admission.
    frame_uploaded: bool,
    /// Real time the first frame was shown.
    started: Option<f64>,
    /// The next frame waiting for its time.
    waiting: Option<Frame>,
    sound: Option<Entity>,
    root: Entity,
    /// The intro, or the script's call.
    film: Film,
}

/// Which film plays.
#[derive(Debug, Clone, PartialEq)]
enum Film {
    Intro,
    Script(FilmRequest),
}

impl Film {
    /// Esc ends a scripted film only when the call made it interruptible; any key or
    /// click skips the intro.
    fn skipped_by(&self, keys: &ButtonInput<KeyCode>, mouse: &ButtonInput<MouseButton>) -> bool {
        match self {
            Film::Intro => keys.get_just_pressed().next().is_some() || mouse.get_just_pressed().next().is_some(),
            Film::Script(f) => f.interruptible && keys.just_pressed(KeyCode::Escape),
        }
    }

    fn letterboxed(&self) -> bool {
        match self {
            Film::Intro => true,
            Film::Script(f) => f.letterboxed,
        }
    }
}

/// What hides the world on the screen this frame, when the grade does (module notes): a
/// fade that covers the picture or a black screen, in words for the log. Written each frame
/// by nvforever `imagespace`; never the engine's own white before the scripts have started.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct WorldHidden(pub Option<String>);

/// The interface node that must cover the world this frame: a film's root, or the black
/// after the intro (module notes). Extracted, so the render world checks the node of the
/// frame it draws.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct CoverWanted(pub Option<Entity>);

#[derive(Default)]
struct CoverCounts {
    drawn: AtomicU32,
    uncovered: AtomicU32,
    interface_ready: AtomicBool,
}

/// The render world's count of the cover (module notes; nvforever `cover_audit`). A clone
/// lives in each world; what the main world reads may be a frame or two old.
#[derive(Resource, Clone, Default)]
pub struct CoverWatch(Arc<CoverCounts>);

impl CoverWatch {
    /// Frames the world's view was drawn to the window while a cover was wanted.
    pub fn drawn(&self) -> u32 {
        self.0.drawn.load(Ordering::Relaxed)
    }

    /// Of those, the frames the cover was not drawable over it.
    pub fn uncovered(&self) -> u32 {
        self.0.uncovered.load(Ordering::Relaxed)
    }

    /// The interface pipelines of every format a view can have are compiled: a view that
    /// comes on now has its interface drawn from its first frame.
    pub fn interface_ready(&self) -> bool {
        self.0.interface_ready.load(Ordering::Relaxed)
    }

    /// One render frame with the world's view drawn while a cover was wanted.
    pub fn note_frame(&self, covered: bool) {
        self.0.drawn.fetch_add(1, Ordering::Relaxed);
        if !covered {
            self.0.uncovered.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn set_interface_ready(&self, ready: bool) {
        self.0.interface_ready.store(ready, Ordering::Relaxed);
    }
}

/// Seconds of running game the black stays up after the opening began while nothing hides
/// the world, before it comes down anyway (module notes) [engineering choice: the base
/// game's opening hid the world 0.07 to 0.2 s after it began here and 1.1 s after in the
/// report of #8457; about four times that].
pub const REVEAL_CAP_SECS: f64 = 5.0;

/// Frames in a row the grade must hide the world before the black comes down: the first is
/// the frame the grade was worked out, which may be drawn after this one's interface
/// [engineering choice].
pub const REVEAL_HIDDEN_FRAMES: u32 = 2;

/// The black's layer once the game runs under it: over the HUD, under every menu (the
/// dialogue menu and the Pip-Boy's shade are at 90, the main and pause menus at 100 and
/// 110), where a held game's black is at 250 with the film.
pub const REVEAL_Z: i32 = 89;

/// Why the black came down after the opening began.
#[derive(Debug, Clone, PartialEq)]
enum RevealBy {
    /// The grade hides the world: what does, in words.
    Hidden(String),
    /// Nothing did for [`REVEAL_CAP_SECS`] of running game.
    Cap,
}

/// The black kept up over the running opening until the opening hides the world itself
/// (module notes).
#[derive(Debug, Default)]
struct Reveal {
    /// Real seconds since the opening began, and those of them the game ran (not held by
    /// the pause menu or another menu).
    since: f64,
    ran: f64,
    /// Frames in a row the grade has hidden the world.
    hidden: u32,
}

impl Reveal {
    /// This frame: `dt` real seconds passed, the game `held` or running, the grade hiding
    /// the world (`hidden`) or not. `Some` when the black comes down.
    fn step(&mut self, dt: f64, held: bool, hidden: Option<&str>) -> Option<RevealBy> {
        self.since += dt;
        match hidden {
            Some(what) => {
                self.hidden += 1;
                if self.hidden >= REVEAL_HIDDEN_FRAMES {
                    return Some(RevealBy::Hidden(what.to_string()));
                }
            }
            None => self.hidden = 0,
        }
        if !held {
            self.ran += dt;
        }
        (self.ran >= REVEAL_CAP_SECS).then_some(RevealBy::Cap)
    }
}

/// Frames after New Game before the opening reads the pipeline gate (module notes): the
/// world camera goes on in the frame after it (nvforever `menu_view`), the render world asks
/// for the view's pipelines in the frame it draws, and its count reaches the main world a
/// frame or two later (nvforever `pipeline_gate`) [engineering choice: those four and two
/// more].
pub const OPENING_GATE_FRAMES: u32 = 6;

/// Real seconds the opening waits without one more pipeline ready before it goes on without
/// them: as long as a loaded save's screen waits, for the reason given there (#7294, #10203).
pub const OPENING_STALL_SECS: f64 = crate::loading::START_PIPELINE_CAP_SECS;

/// What the opening does this frame while it waits for the world's pipelines.
#[derive(Debug, Clone, Copy, PartialEq)]
enum OpeningStep {
    /// Held: too soon after New Game to read the gate, or settling after a wait.
    Wait,
    /// Pipelines still compile: the loading screen goes up, or stays.
    Cover,
    /// The opening begins; `capped` when it goes on without them.
    Begin { capped: bool },
}

/// The opening held after the film until the world's pipelines are ready (module notes).
#[derive(Debug)]
struct OpeningWait {
    /// The frame New Game was chosen.
    asked_frame: u32,
    /// Real time the wait began.
    since: f64,
    /// The fewest pipelines waited for so far, and when that count last fell (real time).
    least: Option<u32>,
    progress_at: f64,
    /// Pipelines were waited for: the opening settles before it begins.
    waited: bool,
    /// Since when none has been waited for after a wait (real time, frame).
    quiet: Option<(f64, u32)>,
    /// A loading screen was asked for, and asked down again.
    covered: bool,
    uncovering: bool,
    /// Black over the window, from the film's end until the opening hides the world
    /// (module notes); under the loading screen while one is up (`lowered`).
    black: Option<Entity>,
    lowered: bool,
}

impl OpeningWait {
    fn new(asked_frame: u32, now: f64, black: Option<Entity>) -> Self {
        OpeningWait { asked_frame, since: now, least: None, progress_at: now, waited: false, quiet: None, covered: false, uncovering: false, black, lowered: false }
    }

    /// This frame's step, from the gate: `busy` whether any pipeline is still compiling,
    /// `waiting` how many.
    fn step(&mut self, frame: u32, now: f64, busy: bool, waiting: u32) -> OpeningStep {
        if frame.wrapping_sub(self.asked_frame) < OPENING_GATE_FRAMES {
            return OpeningStep::Wait;
        }
        if busy {
            self.waited = true;
            self.quiet = None;
            if self.least.is_none_or(|l| waiting < l) {
                self.least = Some(waiting);
                self.progress_at = now;
            }
            if now - self.progress_at >= OPENING_STALL_SECS || now - self.since >= TIMEOUT_SECS {
                return OpeningStep::Begin { capped: true };
            }
            return OpeningStep::Cover;
        }
        if !self.waited {
            return OpeningStep::Begin { capped: false };
        }
        let (t, f) = *self.quiet.get_or_insert((now, frame));
        if now - t >= SETTLE_SECS && frame.wrapping_sub(f) >= SETTLE_FRAMES {
            OpeningStep::Begin { capped: false }
        } else {
            OpeningStep::Wait
        }
    }
}

#[derive(Resource, Default)]
pub struct Intro {
    playing: Option<Playing>,
    /// After the intro: the opening held until the world's pipelines are ready.
    opening: Option<OpeningWait>,
    /// The opening runs under the black until it hides the world itself (module notes).
    reveal: Option<(Reveal, Entity)>,
    /// The frame New Game was chosen (`PlayIntro::asked_frame`).
    asked_frame: u32,
    /// The last frame the world's view was still off after New Game ([`Intro::view_still_off`]).
    view_off_frame: Option<u32>,
    /// Real time New Game was chosen, and the cover's counts then (drawn, uncovered).
    asked_at: f64,
    audit_base: (u32, u32),
    /// The frame the cover's last counts are logged in, once the black is down.
    audit_due: Option<u32>,
    skip_after: Option<f32>,
    shot_at: Option<f32>,
    /// Films scripts asked for, waiting for the world.
    queue: VecDeque<FilmRequest>,
    /// The intro film New Game plays (`crate::game_start`, the INI's `sIntroMovie`);
    /// `None`: none.
    film: Option<String>,
    /// The intro film has been shown (played or skipped) in this run.
    intro_shown: bool,
    /// Scripted films are played (not in an unattended run without `NVF_PLAY_TEST_FILMS`).
    script_films: bool,
    /// A co-op host's: a film's keys do not end it here; they press for the party
    /// (`crate::coop_skip`), which ends it ([`Intro::skip_now`]).
    party_skip: bool,
    /// The film playing is to end now (`crate::coop_skip`).
    skip_asked: bool,
}

impl Intro {
    pub fn frame_ready(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| p.frame_uploaded)
    }

    pub fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    /// The interface node that covers the world now: a film's root, or the black after
    /// the intro ([`CoverWanted`]).
    pub fn cover(&self) -> Option<Entity> {
        self.playing.as_ref().map(|p| p.root).or_else(|| self.opening.as_ref().and_then(|w| w.black)).or_else(|| self.reveal.as_ref().map(|r| r.1))
    }

    /// The world's view is still off in `frame`, after New Game (nvforever `menu_view`,
    /// which waits for the view's interface pipelines): the opening's gate counts its
    /// frames from the view coming on, not from New Game.
    pub fn view_still_off(&mut self, frame: u32) {
        self.view_off_frame = Some(frame);
    }

    /// The cover's counts since New Game (drawn, uncovered), for the log.
    fn audit(&self, watch: Option<&CoverWatch>) -> Option<(u32, u32)> {
        watch.map(|w| (w.drawn().wrapping_sub(self.audit_base.0), w.uncovered().wrapping_sub(self.audit_base.1)))
    }

    /// New Game was chosen in `frame`, at `now`.
    fn asked(&mut self, frame: u32, now: f64, watch: Option<&CoverWatch>) {
        self.intro_shown = true;
        self.asked_frame = frame;
        self.view_off_frame = None;
        self.asked_at = now;
        self.audit_base = watch.map_or((0, 0), |w| (w.drawn(), w.uncovered()));
        self.audit_due = None;
    }

    /// Take down the black kept over a running opening (`reveal`), if it is up: a New Game
    /// leaves that opening (peer review on #8939). A load and a return to the main menu
    /// start nvforever again (`crate::save::LoadRequest`, `crate::pause::MainMenuRequest`),
    /// which takes it down with everything else.
    fn drop_reveal(&mut self, commands: &mut Commands, why: &str) {
        if let Some((r, black)) = self.reveal.take() {
            commands.entity(black).try_despawn();
            info!("intro: black cover down {:.2} s after the opening began: {why}", r.since);
        }
    }

    /// A film plays, or the opening after the intro still waits for the world's pipelines
    /// (module notes): the game is held for it and the pause menu shows no page.
    pub fn holds_game(&self) -> bool {
        self.playing.is_some() || self.opening.is_some()
    }

    /// A script's film (PlayBink) is playing, not the intro before a new game.
    pub fn playing_script_film(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| matches!(p.film, Film::Script(_)))
    }

    /// The music is silent: under the intro, and under a scripted film that pauses it.
    pub fn silences_music(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| match &p.film {
            Film::Intro => true,
            Film::Script(f) => f.pause_music,
        })
    }

    /// While a script's film plays: whether the world's sounds go on under it (`muteAudio
    /// 0`, `Some(true)`) or are held (`muteAudio 1`, the default, `Some(false)`); `None`
    /// when no scripted film plays (the intro before a new game holds them as the pause
    /// menu does). The game itself is held either way [documented: GECK wiki PlayBink,
    /// "appears to stop game time, even if the flags are set to keep ingame noises
    /// going"].
    pub fn film_keeps_world_sound(&self) -> Option<bool> {
        self.playing.as_ref().and_then(|p| match &p.film {
            Film::Intro => None,
            Film::Script(f) => Some(!f.mute_audio),
        })
    }

    /// A co-op host's films are skipped by the party's rule, not by its own keys
    /// (`crate::coop_skip`).
    pub fn set_party_skip(&mut self, on: bool) {
        self.party_skip = on;
    }

    /// End the film playing now, as its key would (`crate::coop_skip`).
    pub fn skip_now(&mut self) {
        if self.playing.is_some() {
            self.skip_asked = true;
        }
    }

    /// `path` is the intro film's.
    fn is_intro(&self, path: &str) -> bool {
        self.film.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(path))
    }

    /// A script's film: queued to play, or passed over (the intro film shown already,
    /// or an unattended run). Returns whether it was queued.
    fn ask(&mut self, film: FilmRequest) -> bool {
        if self.is_intro(&film.path) && self.intro_shown {
            info!("film: {}: the intro film, shown before the opening already; not played again", film.path);
            return false;
        }
        if !self.script_films {
            info!("film: {}: not played in an unattended run (test aid NVF_PLAY_TEST_FILMS=1 plays it)", film.path);
            return false;
        }
        self.queue.push_back(film);
        true
    }
}

/// The film's sound, played from the queue the decoder fills.
#[derive(Asset, TypePath, Clone)]
pub struct IntroSound {
    shared: Arc<Shared>,
    channels: ChannelCount,
    rate: SampleRate,
}

pub struct IntroDecoder(IntroSound);

impl Iterator for IntroDecoder {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        let s = self.0.shared.sound.lock().ok()?.pop_front();
        match s {
            Some(v) => Some(v as f32 / 32768.0),
            // Skipped: silence once the queue is played, until the sound's fade out ends it
            // (`audio_out::stop_sound`; the decoder thread sets `done` as it stops, so the
            // stop is read first). Played to its end: the end once the queue is empty.
            // Waiting for the decoder: silence.
            None if self.0.shared.stop.load(Ordering::Relaxed) => Some(0.0),
            None if self.0.shared.done.load(Ordering::Relaxed) => None,
            None => Some(0.0),
        }
    }
}

impl Source for IntroDecoder {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        self.0.channels
    }
    fn sample_rate(&self) -> SampleRate {
        self.0.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

impl Decodable for IntroSound {
    type Decoder = IntroDecoder;
    fn decoder(&self) -> IntroDecoder {
        IntroDecoder(self.clone())
    }
}

#[cfg(feature = "intro-video")]
#[derive(Component)]
struct IntroRoot;
#[derive(Component)]
struct IntroPicture;

pub struct IntroPlugin;

impl Plugin for IntroPlugin {
    fn build(&self, app: &mut App) {
        let aid = |name: &str| std::env::var(name).ok().and_then(|v| v.trim().parse().ok());
        let script_films = !crate::test_aid::Unattended::from_env().0 || std::env::var("NVF_PLAY_TEST_FILMS").is_ok_and(|v| v.trim() == "1");
        let film = crate::game_start::GameStart::of_app(app).intro;
        app.insert_resource(Intro { skip_after: aid("NVF_PLAY_TEST_INTRO_SKIP"), shot_at: aid("NVF_PLAY_TEST_INTRO_SHOT"), script_films, film, ..default() })
            .init_resource::<CoverWanted>()
            .add_message::<PlayIntro>()
            .add_audio_source::<IntroSound>()
            // After the main menu's choice, so New Game's PlayIntro is read and the film's
            // black cover spawned in the frame the menu is taken down (#6233).
            .add_systems(Update, (take_films, start, play, open, reveal, want_cover).chain().in_set(PlaySet::Ui).after(crate::main_menu::MenuChoice));
    }
}

/// Whether the held game holds the world's sounds (`crate::ambient`, `crate::radio`):
/// whatever holds the game (`paused`, the pause menu or a film) holds them, except a
/// scripted film with `muteAudio 0` (`film_keeps`, [`Intro::film_keeps_world_sound`]).
pub fn world_sound_held(paused: bool, film_keeps: Option<bool>) -> bool {
    paused && film_keeps != Some(true)
}

/// Let the held new game run (what New Game does once the film is over and the world's
/// pipelines are ready, [`open`]).
fn begin_game(paused: &mut Paused, next: &mut NextState<PlayState>, console: Option<&mut crate::console::Console>) {
    // A new game: no line of the game left behind is still held or waiting (#8482).
    if let Some(c) = console {
        c.clear_line();
    }
    paused.0 = false;
    next.set(PlayState::Playing);
    info!("intro: the opening begins");
}

/// The intro is over (or there is none): the opening waits for the world's pipelines behind
/// black. `root` is the film's root, black already, which stays up with its picture taken
/// off; without a film the black is put up in this frame, so no frame of the world shows
/// (module notes).
fn hold_opening(intro: &mut Intro, commands: &mut Commands, now: f64, root: Option<Entity>) {
    let black = match root {
        Some(root) => {
            commands.entity(root).despawn_related::<Children>().insert(bevy::ui::FocusPolicy::Block);
            root
        }
        None => commands.spawn((Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(Color::BLACK), GlobalZIndex(250), bevy::ui::FocusPolicy::Block)).id(),
    };
    intro.opening = Some(OpeningWait::new(intro.asked_frame, now, Some(black)));
}

/// ", uncovered" counts for a log line, or that nothing counts them.
fn audit_text(audit: Option<(u32, u32)>, since: &str) -> String {
    match audit {
        Some((drawn, uncovered)) => format!("world view drawn in {drawn} frame(s){since}, uncovered in {uncovered}"),
        None => "no cover audit in this program".to_string(),
    }
}

/// The opening after the intro: held until the world's pipelines are ready (module notes).
#[allow(clippy::too_many_arguments)]
fn open(
    mut intro: ResMut<Intro>,
    mut loading: Option<ResMut<Loading>>,
    real: Res<Time<Real>>,
    frame: Option<Res<bevy::diagnostic::FrameCount>>,
    mut commands: Commands,
    mut paused: ResMut<Paused>,
    mut next: ResMut<NextState<PlayState>>,
    mut console: Option<ResMut<crate::console::Console>>,
    (hidden, watch): (Option<Res<WorldHidden>>, Option<Res<CoverWatch>>),
) {
    let view_off = intro.view_off_frame;
    let Some(w) = intro.opening.as_mut() else { return };
    let now = real.elapsed_secs_f64();
    let frame = frame.map_or(u32::MAX, |f| f.0);
    // The world's view came on later than New Game (it waited for its interface pipelines):
    // the gate's frames count from then.
    if let Some(off) = view_off.filter(|off| off.wrapping_sub(w.asked_frame) < u32::MAX / 2) {
        w.asked_frame = off;
    }
    let (busy, waiting, active) = loading.as_deref().map_or((false, 0, false), |l| (l.pipelines_busy, l.pipelines_waiting, l.active()));
    // The loading screen is up: the black goes under it, and is there when it comes down.
    if active && w.covered && !w.lowered {
        w.lowered = true;
        if let Some(b) = w.black {
            commands.entity(b).insert(GlobalZIndex(REVEAL_Z));
        }
    }
    if w.uncovering {
        if active {
            return;
        }
    } else {
        match w.step(frame, now, busy, waiting) {
            OpeningStep::Wait => return,
            OpeningStep::Cover => {
                if !w.covered {
                    w.covered = true;
                    info!("intro: {waiting} pipelines still compiling; the opening waits behind a loading screen");
                    commands.write_message(CoverRequest { to: None });
                }
                return;
            }
            OpeningStep::Begin { capped } => {
                let secs = now - w.since;
                if capped {
                    warn!("intro: {waiting} pipelines not ready after {secs:.2} s; the opening goes on without them");
                    if let Some(l) = loading.as_deref_mut() {
                        l.pipeline_cap_note = true;
                    }
                } else if w.waited {
                    info!("intro: pipeline gate passed after {secs:.2} s");
                } else {
                    info!("intro: pipeline gate passed (none waited for)");
                }
                if w.covered {
                    w.uncovering = true;
                    commands.write_message(Uncover);
                    return;
                }
            }
        }
    }
    // The game runs; the black stays, under the menus, until the opening hides the world
    // (`reveal`). A program with no grade to say so takes it down now.
    let black = w.black.take();
    intro.opening = None;
    if let Some(b) = black {
        if hidden.is_some() {
            commands.entity(b).insert((GlobalZIndex(REVEAL_Z), bevy::ui::FocusPolicy::Pass));
            intro.reveal = Some((Reveal::default(), b));
        } else {
            commands.entity(b).despawn();
            info!("intro: black cover down as the opening begins (nothing in this program says when the world is hidden); {}", audit_text(intro.audit(watch.as_deref()), " since New Game"));
            intro.audit_due = Some(frame.wrapping_add(AUDIT_LAG_FRAMES));
        }
    }
    begin_game(&mut paused, &mut next, console.as_deref_mut());
}

/// Frames after the black came down before the cover's counts are logged a last time: the
/// render world's counts reach the main world a frame or two late.
const AUDIT_LAG_FRAMES: u32 = 4;

/// The black over the running opening: down once the opening hides the world, or after
/// [`REVEAL_CAP_SECS`] (module notes). Then the cover's last counts.
fn reveal(
    mut intro: ResMut<Intro>,
    real: Res<Time<Real>>,
    frame: Option<Res<bevy::diagnostic::FrameCount>>,
    paused: Res<Paused>,
    hidden: Option<Res<WorldHidden>>,
    watch: Option<Res<CoverWatch>>,
    mut commands: Commands,
) {
    let frame = frame.map_or(0, |f| f.0);
    if intro.audit_due.is_some_and(|due| frame.wrapping_sub(due) < u32::MAX / 2) {
        intro.audit_due = None;
        info!("intro: cover audit: {}", audit_text(intro.audit(watch.as_deref()), " under the cover"));
    }
    let audit = intro.audit(watch.as_deref());
    let Some((r, black)) = intro.reveal.as_mut() else { return };
    let Some(by) = r.step(real.delta_secs_f64(), paused.0, hidden.as_deref().and_then(|h| h.0.as_deref())) else { return };
    let counts = audit_text(audit, " since New Game");
    match by {
        RevealBy::Hidden(what) => info!("intro: black cover down {:.2} s after the opening began: the world is hidden by {what}; {counts}", r.since),
        RevealBy::Cap => warn!("intro: nothing hid the world in {REVEAL_CAP_SECS:.1} s of the opening; the black cover comes down without it (fallback); {counts}"),
    }
    commands.entity(*black).despawn();
    intro.reveal = None;
    intro.audit_due = Some(frame.wrapping_add(AUDIT_LAG_FRAMES));
}

/// The node that must cover the world this frame, for the render world's count.
fn want_cover(intro: Res<Intro>, mut wanted: ResMut<CoverWanted>) {
    let cover = CoverWanted(intro.cover());
    if *wanted != cover {
        *wanted = cover;
    }
}

/// The game goes on after a scripted film.
fn resume_game(paused: &mut Paused, next: &mut NextState<PlayState>) {
    paused.0 = false;
    next.set(PlayState::Playing);
    info!("film: the game goes on");
}

/// The films scripts asked for (PlayBink, `UiRequests::films`), into the queue.
fn take_films(mut intro: ResMut<Intro>, script: Option<ResMut<crate::script::ScriptState>>) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    for f in std::mem::take(&mut rt.game.ui.films) {
        intro.ask(f);
    }
}

/// Whether a queued scripted film may start now: the player in the world, nothing held.
fn world_free(state: &State<PlayState>, paused: &Paused, loading: &crate::loading::Loading) -> bool {
    *state.get() == PlayState::Playing && !paused.0 && !loading.active()
}

/// Without the decoder: straight to the opening; scripted films are passed over.
#[cfg(not(feature = "intro-video"))]
fn start(mut asked: MessageReader<PlayIntro>, mut intro: ResMut<Intro>, mut commands: Commands, real: Res<Time<Real>>, watch: Option<Res<CoverWatch>>) {
    if let Some(a) = asked.read().last() {
        match &intro.film {
            Some(f) => info!("intro: not built in (cargo feature intro-video); {f} is not played"),
            None => info!("intro: none ({} is empty)", crate::game_start::INTRO_KEY),
        }
        intro.asked(a.asked_frame, real.elapsed_secs_f64(), watch.as_deref());
        intro.drop_reveal(&mut commands, "a new game");
        hold_opening(&mut intro, &mut commands, real.elapsed_secs_f64(), None);
    }
    for f in std::mem::take(&mut intro.queue) {
        info!("film: {}: not built in (cargo feature intro-video); the game goes on", f.path);
    }
}

#[cfg(any(feature = "intro-video", test))]
const MAX_BIK_DIM: u32 = 8192;
#[cfg(any(feature = "intro-video", test))]
const MAX_BIK_FRAMES: u32 = 1_000_000;
#[cfg(any(feature = "intro-video", test))]
const MAX_BIK_AUDIO_TRACKS: u32 = 64;
#[cfg(any(feature = "intro-video", test))]
const MAX_BIK_FRAME_BYTES: u64 = 64 << 20;
#[cfg(any(feature = "intro-video", test))]
const BIK_HEADER_BYTES: usize = 44;
/// Maximum buffered decoded PCM samples (~10 s of 48 kHz stereo).
#[cfg(any(feature = "intro-video", test))]
const MAX_SOUND_SAMPLES: usize = 960_000;

/// Validate a 44-byte Bink v1 header before `BikStreamingDecoder::new` allocates from its counts.
#[cfg(any(feature = "intro-video", test))]
fn validate_bik_header(header: &[u8; BIK_HEADER_BYTES], actual_len: u64) -> Result<(), String> {
    let u32_at = |offset: usize| -> u32 { u32::from_le_bytes(header[offset..offset + 4].try_into().expect("4-byte header field")) };
    let sig = &header[0x00..0x04];
    // `BIKk` carries an extra 4-byte header field before audio tables not handled by `infinitier_bik_decoder 0.0.14`.
    if !matches!(sig, b"BIKb" | b"BIKf" | b"BIKg" | b"BIKh" | b"BIKi") {
        return Err(format!("unsupported Bink signature {sig:02X?}"));
    }
    let declared_len = u64::from(u32_at(0x04)) + 8;
    let frame_count = u32_at(0x08);
    if !(1..=MAX_BIK_FRAMES).contains(&frame_count) {
        return Err(format!("film frame count {frame_count} out of range"));
    }
    let max_frame_size = u64::from(u32_at(0x0C));
    let frame_cap = actual_len.min(declared_len).min(MAX_BIK_FRAME_BYTES);
    if max_frame_size > frame_cap {
        return Err(format!("film max frame size {max_frame_size} exceeds limit {frame_cap}"));
    }
    // 0x10..0x14: duplicate frame count, ignored.
    let width = u32_at(0x14);
    let height = u32_at(0x18);
    if !(1..=MAX_BIK_DIM).contains(&width) || !(1..=MAX_BIK_DIM).contains(&height) {
        return Err(format!("film size {width}x{height} out of range"));
    }
    let fps_num = u32_at(0x1C);
    let fps_den = u32_at(0x20);
    if fps_num == 0 || fps_den == 0 {
        return Err(format!("film frame rate {fps_num}/{fps_den} is invalid"));
    }
    // 0x24..0x28: video_flags, preserved.
    let num_tracks = u32_at(0x28);
    if num_tracks > MAX_BIK_AUDIO_TRACKS {
        return Err(format!("film audio track count {num_tracks} out of range"));
    }
    // Do not require the optional +4 trailing sentinel byte; the decoder tolerates its absence.
    let min_bytes = (BIK_HEADER_BYTES as u64)
        .checked_add(u64::from(num_tracks) * 12)
        .and_then(|n| n.checked_add(u64::from(frame_count) * 4))
        .ok_or_else(|| "film header table size overflow".to_string())?;
    if min_bytes > actual_len {
        return Err(format!("film header tables ({min_bytes} bytes) exceed file size ({actual_len} bytes)"));
    }
    Ok(())
}

/// Append interleaved PCM samples into `queue` without exceeding [`MAX_SOUND_SAMPLES`]
/// or splitting a multi-channel sample frame. Returns `true` if any samples were dropped.
#[cfg(any(feature = "intro-video", test))]
fn push_sound_samples(queue: &mut VecDeque<i16>, samples: &[i16], channels: usize) -> bool {
    let ch = channels.max(1);
    let free = MAX_SOUND_SAMPLES.saturating_sub(queue.len());
    let take = (free - (free % ch)).min(samples.len());
    queue.extend(&samples[..take]);
    take < samples.len()
}

/// Open a loose film file for decoding.
#[cfg(feature = "intro-video")]
fn open_film(data: Option<&GameData>, file: &str) -> Result<(std::path::PathBuf, BikStreamingDecoder<std::io::BufReader<std::fs::File>>), String> {
    use std::io::{Read, Seek, SeekFrom};
    let path = data.ok_or_else(|| "no game data".to_string())?.vfs.loose_path(file).ok_or_else(|| "not a loose file in the game's Data folder".to_string())?;
    let mut f = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    let actual_len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut hdr = [0u8; BIK_HEADER_BYTES];
    f.read_exact(&mut hdr).map_err(|e| format!("failed to read film header: {e}"))?;
    validate_bik_header(&hdr, actual_len)?;
    f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let name = path.file_name().map_or_else(|| file.to_string(), |n| n.to_string_lossy().into_owned());
    let d = nvf_assets::guard::guarded(|| {
        BikStreamingDecoder::new(std::io::BufReader::with_capacity(1 << 20, f), &name)
            .map(|dec| dec.with_output_format(BikOutputFormat::Rgba))
            .map_err(|e| e.to_string())
    })?;
    // A broken header's size would ask the GPU for a texture it refuses (Bevy then closes
    // the game) or for gigabytes of frame: such a film is not played.
    let (w, h) = (d.width(), d.height());
    if !(1..=MAX_BIK_DIM).contains(&w) || !(1..=MAX_BIK_DIM).contains(&h) {
        return Err(format!("film size {w}x{h} out of range"));
    }
    Ok((path, d))
}

/// What [`start`] reads besides the film: the state, the loading screen, the frame and the real clock.
#[cfg(feature = "intro-video")]
type StartClock<'w> = (Res<'w, State<PlayState>>, Res<'w, Loading>, Res<'w, bevy::diagnostic::FrameCount>, Res<'w, Time<Real>>, Option<Res<'w, CoverWatch>>);

#[cfg(feature = "intro-video")]
#[allow(clippy::too_many_arguments)]
fn start(
    mut asked: MessageReader<PlayIntro>,
    mut intro: ResMut<Intro>,
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    mut commands: Commands,
    mut paused: ResMut<Paused>,
    mut next: ResMut<NextState<PlayState>>,
    (state, loading, frame, real, watch): StartClock,
) {
    if intro.playing.is_some() || intro.opening.is_some() {
        return;
    }
    let asked = asked.read().last().copied();
    let (film, opened) = if let Some(a) = asked {
        intro.asked(a.asked_frame, real.elapsed_secs_f64(), watch.as_deref());
        intro.drop_reveal(&mut commands, "a new game");
        let Some(file) = intro.film.clone() else {
            info!("intro: none ({} is empty)", crate::game_start::INTRO_KEY);
            hold_opening(&mut intro, &mut commands, real.elapsed_secs_f64(), None);
            return;
        };
        match open_film(data.as_deref(), &file) {
            Ok(x) => (Film::Intro, x),
            Err(e) => {
                warn!("intro: {file}: {e}");
                hold_opening(&mut intro, &mut commands, real.elapsed_secs_f64(), None);
                return;
            }
        }
    } else {
        // A scripted film once the world is free; one that cannot play is passed over.
        loop {
            if intro.queue.is_empty() || !world_free(&state, &paused, &loading) {
                return;
            }
            let Some(f) = intro.queue.pop_front() else { return };
            match open_film(data.as_deref(), &f.path) {
                Ok(x) => {
                    if intro.is_intro(&f.path) {
                        intro.intro_shown = true;
                    }
                    paused.0 = true;
                    next.set(PlayState::Menu);
                    break (Film::Script(f), x);
                }
                Err(e) => info!("film: {}: {e}; the game goes on", f.path),
            }
        }
    };
    let (path, mut dec) = opened;
    let (w, h, frames, frame_us) = (dec.width(), dec.height(), dec.frame_count(), dec.frame_duration_us());
    match &film {
        Film::Intro => info!("intro: playing {} ({w}x{h}, {frames} frames)", path.display()),
        Film::Script(f) => info!(
            "film: playing {} ({w}x{h}, {frames} frames, PlayBink{}{}{}{})",
            f.path,
            if f.interruptible { ", Esc ends it" } else { "" },
            if f.mute_audio { "" } else { ", world sounds go on" },
            if f.pause_music { ", music paused" } else { "" },
            if f.letterboxed { ", letterboxed" } else { ", stretched" }
        ),
    }
    let shared = Arc::new(Shared { sound: Mutex::new(VecDeque::new()), format: Mutex::new(None), stop: AtomicBool::new(false), done: AtomicBool::new(false) });
    let (tx, rx) = sync_channel::<Frame>(AHEAD);
    let s = shared.clone();
    std::thread::Builder::new()
        .name("nvf-film".into())
        .spawn(move || {
            let mut i = 0u32;
            let mut audio_overflow_logged = false;
            while !s.stop.load(Ordering::Relaxed) {
                // A panic in the decoder (a broken film) ends the film, logged, rather
                // than the game (guard.rs).
                match nvf_assets::guard::guarded(|| dec.next_frame().map_err(|e| e.to_string())) {
                    Ok(Some(fr)) => {
                        for a in fr.audio {
                            if let Ok(mut f) = s.format.lock() {
                                f.get_or_insert((a.channels, a.sample_rate));
                            }
                            let dropped = if let Ok(mut q) = s.sound.lock() {
                                push_sound_samples(&mut q, &a.samples, usize::from(a.channels))
                            } else {
                                false
                            };
                            if dropped && !audio_overflow_logged {
                                audio_overflow_logged = true;
                                warn!("film: audio buffer full ({MAX_SOUND_SAMPLES} samples); dropping excess PCM samples");
                            }
                        }
                        if let BikPixels::Rgba(px) = fr.video.pixels {
                            if tx.send((i, px)).is_err() {
                                break;
                            }
                        }
                        i += 1;
                    }
                    Ok(None) => break,
                    Err(e) => {
                        warn!("film: frame {i}: {e}");
                        break;
                    }
                }
            }
            s.done.store(true, Ordering::Relaxed);
        })
        .expect("start the film's decoder");
    let image = images.add(Image::new_fill(Extent3d { width: w, height: h, depth_or_array_layers: 1 }, TextureDimension::D2, &[0, 0, 0, 255], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD));
    let root = commands
        .spawn((IntroRoot, Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(Color::BLACK), GlobalZIndex(250)))
        .with_children(|r| {
            r.spawn((IntroPicture, ImageNode { image_mode: NodeImageMode::Stretch, ..ImageNode::new(image.clone()) }, Node { position_type: PositionType::Absolute, ..default() }));
        })
        .id();
    // The main menu came down in the frame New Game was chosen; the film's black cover
    // goes up in this one (ordered after the menu's choice): 0 when no frame of the world
    // showed between them (#6233).
    if let Some(asked) = asked {
        info!("intro: black cover up {} frame(s) after New Game", frame.0.wrapping_sub(asked.asked_frame));
    }
    intro.playing = Some(Playing { frames: Mutex::new(rx), shared, image, size: Vec2::new(w as f32, h as f32), frame_secs: frame_us.max(1) as f64 / 1e6, frame_uploaded: false, started: None, waiting: None, sound: None, root, film });
}

/// The part of the window a picture of `size` takes when fitted inside it.
pub fn contain(size: Vec2, window: Vec2) -> (Vec2, Vec2) {
    if size.x <= 0.0 || size.y <= 0.0 {
        return (window, Vec2::ZERO);
    }
    let fitted = size * (window.x / size.x).min(window.y / size.y);
    (fitted, (window - fitted) / 2.0)
}

#[allow(clippy::too_many_arguments)]
fn play(
    real: Res<Time<Real>>,
    keys: crate::pad::ActionButtons<KeyCode>,
    mouse: crate::pad::ActionButtons<MouseButton>,
    mut intro: ResMut<Intro>,
    mut images: ResMut<Assets<Image>>,
    mut sounds: ResMut<Assets<IntroSound>>,
    mut pictures: Query<&mut Node, With<IntroPicture>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut commands: Commands,
    mut paused: ResMut<Paused>,
    mut next: ResMut<NextState<PlayState>>,
    watch: Option<Res<CoverWatch>>,
) {
    let keys = keys.snapshot();
    let mouse = mouse.snapshot();
    let skip_after = intro.skip_after;
    let shot_at = intro.shot_at;
    let party_skip = intro.party_skip;
    let asked = std::mem::take(&mut intro.skip_asked);
    let now = real.elapsed_secs_f64();
    let (asked_at, audit) = (intro.asked_at, intro.audit(watch.as_deref()));
    let Some(p) = intro.playing.as_mut() else { return };
    // The sound starts with the first frame shown, once its format is known.
    if p.sound.is_none() {
        let format = p.shared.format.lock().ok().and_then(|f| *f);
        if let Some((ch, rate)) = format {
            let (Some(channels), Some(rate)) = (NonZero::new(u16::from(ch.max(1))), NonZero::new(rate.max(1))) else { return };
            let h = sounds.add(IntroSound { shared: p.shared.clone(), channels, rate });
            p.sound = Some(commands.spawn((AudioPlayer::<IntroSound>(h), PlaybackSettings::DESPAWN)).id());
        }
    }
    let started = *p.started.get_or_insert(now);
    let elapsed = now - started;
    let due = (elapsed / p.frame_secs) as u32;
    // The newest frame whose time has come; older ones are dropped.
    let mut show: Option<Frame> = None;
    let mut ended = false;
    loop {
        let f = match p.waiting.take() {
            Some(f) => f,
            None => match p.frames.lock().map_err(|_| TryRecvError::Disconnected).and_then(|r| r.try_recv()) {
                Ok(f) => f,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    ended = true;
                    break;
                }
            },
        };
        if f.0 <= due {
            show = Some(f);
        } else {
            p.waiting = Some(f);
            break;
        }
    }
    if let Some((_, px)) = show {
        if let Some(mut img) = images.get_mut(&p.image) {
            // A frame of the wrong length would panic the render thread: dropped.
            let size = img.texture_descriptor.size;
            if px.len() == size.width as usize * size.height as usize * 4 {
                img.data = Some(px);
                // The intro's first picture, logged in the frame it is put up (peer review
                // on #8939): what covered the world until now was the film's black.
                if !p.frame_uploaded && p.film == Film::Intro {
                    info!("intro: first picture {:.2} s after New Game: black until then; {}", now - asked_at, audit_text(audit, ""));
                }
                p.frame_uploaded = true;
            }
        }
    }
    if let (Ok(w), Ok(mut node)) = (windows.single(), pictures.single_mut()) {
        let window = Vec2::new(w.width(), w.height());
        let (size, offset) = if p.film.letterboxed() { contain(p.size, window) } else { (window, Vec2::ZERO) };
        node.width = Val::Px(size.x);
        node.height = Val::Px(size.y);
        node.left = Val::Px(offset.x);
        node.top = Val::Px(offset.y);
    }
    let (tag, shot) = match p.film {
        Film::Intro => ("intro", "intro.png"),
        Film::Script(_) => ("film", "film.png"),
    };
    if let Some(t) = shot_at.filter(|t| elapsed >= f64::from(*t)) {
        info!("{tag}: screenshot {shot} at {t} s");
        commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(shot));
        intro.shot_at = None;
        return;
    }
    let by_aid = skip_after.is_some_and(|s| elapsed >= f64::from(s));
    // Not the key or click that chose New Game, a moment before.
    // In co-op a host's keys press for the party (`crate::coop_skip`), which asks.
    let pressed = elapsed > 0.3 && !party_skip && p.film.skipped_by(&keys, &mouse);
    let skipped = pressed || by_aid || asked;
    if !(skipped || (ended && p.waiting.is_none())) {
        return;
    }
    if skipped {
        info!("{tag}: skipped at {elapsed:.1} s{}", if by_aid { " (test aid NVF_PLAY_TEST_INTRO_SKIP)" } else if asked && !pressed { " (co-op skip)" } else { "" });
    } else {
        info!("{tag}: ended after {elapsed:.1} s");
    }
    if skipped {
        // The decoder stops; the sound fades out (#2217), or goes at once if it has made
        // none yet. Played to its end, its decoder is done already and the sound plays out
        // what it has queued, then ends (`PlaybackSettings::DESPAWN`).
        p.shared.stop.store(true, Ordering::Relaxed);
        if let Some(e) = p.sound.take() {
            stop_sound(&mut commands, e, StopReason::Film);
        }
    }
    let root = p.root;
    let film = intro.playing.take().map(|p| p.film);
    match film {
        Some(Film::Script(_)) => {
            commands.entity(root).despawn();
            resume_game(&mut paused, &mut next);
        }
        // The intro's black root stays up as the opening's black.
        _ => hold_opening(&mut intro, &mut commands, now, Some(root)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_film_with_mute_audio_0_keeps_the_world_sounding() {
        assert!(!world_sound_held(false, None));
        assert!(world_sound_held(true, None), "the pause menu or the intro holds them");
        assert!(world_sound_held(true, Some(false)), "muteAudio 1 holds them");
        assert!(!world_sound_held(true, Some(true)), "muteAudio 0 leaves them playing");
    }

    #[test]
    fn the_opening_reads_the_gate_only_once_the_world_has_asked_for_its_pipelines() {
        let mut w = OpeningWait::new(100, 0.0, None);
        // Nothing asked yet under the menu: quiet, but too soon after New Game to trust it.
        for f in 100..100 + OPENING_GATE_FRAMES {
            assert_eq!(w.step(f, 0.0, false, 0), OpeningStep::Wait, "frame {f}");
        }
        assert_eq!(w.step(100 + OPENING_GATE_FRAMES, 0.1, false, 0), OpeningStep::Begin { capped: false }, "compiled under the film: at once");
    }

    #[test]
    fn pipelines_still_compiling_hold_the_opening_behind_a_screen_then_it_settles() {
        let mut w = OpeningWait::new(0, 0.0, None);
        assert_eq!(w.step(10, 1.0, true, 63), OpeningStep::Cover);
        assert_eq!(w.step(11, 30.0, true, 20), OpeningStep::Cover, "a slow compile that keeps going is waited for past the cap");
        assert_eq!(w.step(12, 40.0, false, 0), OpeningStep::Wait, "settles first");
        assert_eq!(w.step(12 + SETTLE_FRAMES, 40.0 + SETTLE_SECS * 0.5, false, 0), OpeningStep::Wait);
        assert_eq!(w.step(12 + SETTLE_FRAMES, 40.0 + SETTLE_SECS, false, 0), OpeningStep::Begin { capped: false });
        // One asked late during the settle starts it again.
        let mut w = OpeningWait::new(0, 0.0, None);
        w.step(10, 1.0, true, 5);
        w.step(11, 2.0, false, 0);
        assert_eq!(w.step(12, 2.1, true, 1), OpeningStep::Cover);
        assert_eq!(w.step(20, 2.2, false, 0), OpeningStep::Wait);
    }

    #[test]
    fn the_opening_never_hangs_on_pipelines_that_do_not_come() {
        let mut w = OpeningWait::new(0, 0.0, None);
        assert_eq!(w.step(10, 1.0, true, 3), OpeningStep::Cover);
        assert_eq!(w.step(11, 1.0 + OPENING_STALL_SECS - 0.1, true, 3), OpeningStep::Cover);
        assert_eq!(w.step(12, 1.0 + OPENING_STALL_SECS, true, 3), OpeningStep::Begin { capped: true }, "no progress for the cap");
        // Progress all along still ends at the screen's timeout.
        let mut w = OpeningWait::new(0, 0.0, None);
        let mut n = 10_000;
        let mut t = 1.0;
        while t < TIMEOUT_SECS {
            assert_eq!(w.step(10, t, true, n), OpeningStep::Cover);
            n -= 1;
            t += 1.0;
        }
        assert_eq!(w.step(10, TIMEOUT_SECS, true, n), OpeningStep::Begin { capped: true });
    }

    #[test]
    fn the_black_over_the_running_opening_comes_down_when_the_world_is_hidden_or_at_the_cap() {
        let white = Some("a fade over the whole picture (WhiteISFX)");
        let mut r = Reveal::default();
        assert_eq!(r.step(0.016, false, None), None, "the world would show: the black stays");
        assert_eq!(r.step(0.016, false, white), None, "one frame hidden is not enough");
        assert_eq!(r.step(0.016, false, None), None, "and a frame not hidden starts the count again");
        for _ in 1..REVEAL_HIDDEN_FRAMES {
            assert_eq!(r.step(0.016, false, white), None);
        }
        assert_eq!(r.step(0.016, false, white), Some(RevealBy::Hidden("a fade over the whole picture (WhiteISFX)".into())));
        // An opening that never hides the world: the cap, in seconds of running game.
        let mut r = Reveal::default();
        for _ in 0..100 {
            assert_eq!(r.step(1.0, true, None), None, "the pause menu's time is not counted");
        }
        let mut t = 0.0;
        while t + 0.5 < REVEAL_CAP_SECS {
            assert_eq!(r.step(0.5, false, None), None, "{t} s");
            t += 0.5;
        }
        assert_eq!(r.step(0.5, false, None), Some(RevealBy::Cap));
        // Hidden under a held game still takes it down.
        let mut r = Reveal::default();
        for _ in 1..REVEAL_HIDDEN_FRAMES {
            assert_eq!(r.step(0.016, true, white), None);
        }
        assert!(matches!(r.step(0.016, true, white), Some(RevealBy::Hidden(_))));
    }

    /// The app the opening's systems run in, the film just over: its black root with the
    /// picture on it, the game held.
    fn after_the_film() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .init_state::<PlayState>()
            .insert_resource(Paused(true))
            .init_resource::<WorldHidden>()
            .init_resource::<CoverWanted>()
            .add_systems(Update, (open, reveal, want_cover).chain());
        let root = app.world_mut().spawn((Node::default(), BackgroundColor(Color::BLACK), GlobalZIndex(250))).id();
        let picture = app.world_mut().spawn((IntroPicture, ChildOf(root))).id();
        let mut intro = Intro::default();
        hold_opening(&mut intro, &mut app.world_mut().commands(), 0.0, Some(root));
        app.world_mut().flush();
        app.insert_resource(intro);
        (app, root, picture)
    }

    #[test]
    fn the_films_black_stays_up_after_a_skip_until_the_opening_hides_the_world() {
        let (mut app, root, picture) = after_the_film();
        assert!(app.world().get_entity(picture).is_err(), "the picture is off the black");
        assert_eq!(app.world().resource::<Intro>().cover(), Some(root), "the film's own root is the black: no node swapped");
        // The pipeline gate passes (nothing compiles here): the game runs, the black stays.
        for _ in 0..OPENING_GATE_FRAMES + 2 {
            app.update();
        }
        assert!(!app.world().resource::<Paused>().0, "the opening began");
        assert!(!app.world().resource::<Intro>().holds_game());
        for _ in 0..30 {
            app.update();
            assert!(app.world().get_entity(root).is_ok(), "no blackout yet: the world would show");
        }
        assert_eq!(app.world().get::<GlobalZIndex>(root), Some(&GlobalZIndex(REVEAL_Z)), "under the menus now");
        assert_eq!(*app.world().resource::<CoverWanted>(), CoverWanted(Some(root)));
        // The opening's own blackout is on the screen.
        app.world_mut().resource_mut::<WorldHidden>().0 = Some("a fade over the whole picture (WhiteISFX, MQ08AllBlackedOutISFX)".into());
        app.update();
        assert!(app.world().get_entity(root).is_ok(), "not on the first frame of it");
        for _ in 1..REVEAL_HIDDEN_FRAMES {
            app.update();
        }
        assert!(app.world().get_entity(root).is_err(), "the black is down");
        assert_eq!(*app.world().resource::<CoverWanted>(), CoverWanted(None));
    }

    #[test]
    fn an_opening_that_never_hides_the_world_loses_the_black_at_the_cap() {
        let (mut app, root, _) = after_the_film();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(Duration::from_millis(250)));
        let mut frames = 0;
        while app.world().get_entity(root).is_ok() {
            app.update();
            frames += 1;
            assert!(frames < 200, "the black never came down");
        }
        let ran = f64::from(frames) * 0.25;
        assert!((REVEAL_CAP_SECS..REVEAL_CAP_SECS + 4.0).contains(&ran), "down {ran} s in");
        assert!(!app.world().resource::<Paused>().0);
    }

    #[test]
    fn the_opening_gate_counts_its_frames_from_the_view_coming_on() {
        let (mut app, root, _) = after_the_film();
        // The view waits for its interface pipelines: still off, frame after frame.
        for _ in 0..3 * OPENING_GATE_FRAMES {
            let frame = app.world().resource::<bevy::diagnostic::FrameCount>().0;
            app.world_mut().resource_mut::<Intro>().view_still_off(frame);
            app.update();
            assert!(app.world().resource::<Intro>().holds_game(), "frame {frame}: the gate is not read with the view off");
        }
        for _ in 0..OPENING_GATE_FRAMES + 2 {
            app.update();
        }
        assert!(!app.world().resource::<Intro>().holds_game());
        assert!(app.world().get_entity(root).is_ok());
    }

    #[test]
    fn the_film_fits_inside_the_window_with_black_around_it() {
        let (s, o) = contain(Vec2::new(1280.0, 720.0), Vec2::new(1280.0, 800.0));
        assert_eq!(s, Vec2::new(1280.0, 720.0));
        assert_eq!(o, Vec2::new(0.0, 40.0));
        let (s, o) = contain(Vec2::new(1280.0, 720.0), Vec2::new(2560.0, 1080.0));
        assert_eq!(s, Vec2::new(1920.0, 1080.0));
        assert_eq!(o, Vec2::new(320.0, 0.0));
    }

    fn film(path: &str) -> FilmRequest {
        FilmRequest { path: path.into(), interruptible: false, mute_audio: true, pause_music: true, letterboxed: true }
    }

    #[test]
    fn scripted_films_queue_unless_the_intro_was_shown_or_the_run_is_unattended() {
        let mut intro = Intro { script_films: true, film: Some(FILM.into()), ..default() };
        assert!(intro.ask(film(FILM)), "the opening's call plays the intro film when the main menu did not");
        assert!(intro.ask(film("video\\fnvlogo1.bik")));
        intro.intro_shown = true;
        assert!(!intro.ask(film(FILM)), "not twice");
        assert!(intro.ask(film("video\\other.bik")));
        assert_eq!(intro.queue.len(), 3);
        // With no intro film (`sIntroMovie=`) the opening's call plays it.
        let mut none = Intro { script_films: true, intro_shown: true, ..default() };
        assert!(none.ask(film(FILM)));
        let mut unattended = Intro::default();
        assert!(!unattended.ask(film("video\\other.bik")));
        assert!(unattended.queue.is_empty());
    }
    #[test]
    fn android_intro_readiness_requires_a_valid_frame_applied_to_the_live_image() {
        use bevy::{asset::RenderAssetUsages, render::render_resource::{Extent3d, TextureDimension, TextureFormat}};
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::input::InputPlugin, bevy::state::app::StatesPlugin))
            .init_state::<PlayState>().init_resource::<Paused>()
            .init_resource::<Assets<Image>>().init_resource::<Assets<IntroSound>>()
            .add_systems(Update, play);
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(Image::new_fill(
            Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, TextureDimension::D2,
            &[0, 0, 0, 255], TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD));
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        let root = app.world_mut().spawn_empty().id();
        app.insert_resource(Intro { playing: Some(Playing {
            frames: Mutex::new(rx), shared: Arc::new(Shared { sound: Mutex::new(VecDeque::new()),
                format: Mutex::new(None), stop: AtomicBool::new(false), done: AtomicBool::new(false) }),
            image: image.clone(), size: Vec2::ONE, frame_secs: 1.0, frame_uploaded: false,
            started: None, waiting: None, sound: None, root, film: Film::Intro,
        }), ..default() });
        app.update();
        assert!(app.world().resource::<Intro>().is_playing());
        assert!(!app.world().resource::<Intro>().frame_ready(), "starting decoder/black placeholder never admits reveal");
        tx.send((0, vec![1, 2, 3])).unwrap(); app.update();
        assert!(!app.world().resource::<Intro>().frame_ready(), "malformed frame is not content evidence");
        tx.send((0, vec![11, 22, 33, 255])).unwrap(); app.update();
        assert!(app.world().resource::<Intro>().frame_ready());
        assert_eq!(app.world().resource::<Assets<Image>>().get(&image).unwrap().data.as_deref(), Some([11, 22, 33, 255].as_slice()));
    }

    #[allow(clippy::too_many_arguments)]
    fn bik_header(sig: &[u8; 4], declared_minus_8: u32, frames: u32, max_frame: u32, w: u32, h: u32, fps_num: u32, fps_den: u32, tracks: u32) -> [u8; BIK_HEADER_BYTES] {
        let mut hdr = [0u8; BIK_HEADER_BYTES];
        hdr[0x00..0x04].copy_from_slice(sig);
        hdr[0x04..0x08].copy_from_slice(&declared_minus_8.to_le_bytes());
        hdr[0x08..0x0C].copy_from_slice(&frames.to_le_bytes());
        hdr[0x0C..0x10].copy_from_slice(&max_frame.to_le_bytes());
        hdr[0x10..0x14].copy_from_slice(&frames.to_le_bytes());
        hdr[0x14..0x18].copy_from_slice(&w.to_le_bytes());
        hdr[0x18..0x1C].copy_from_slice(&h.to_le_bytes());
        hdr[0x1C..0x20].copy_from_slice(&fps_num.to_le_bytes());
        hdr[0x20..0x24].copy_from_slice(&fps_den.to_le_bytes());
        hdr[0x28..0x2C].copy_from_slice(&tracks.to_le_bytes());
        hdr
    }

    #[test]
    fn validate_bik_header_accepts_valid_bink_v1_headers_and_missing_sentinel() {
        for sig in [b"BIKb", b"BIKf", b"BIKg", b"BIKh", b"BIKi"] {
            let hdr = bik_header(sig, 1000, 10, 128, 1280, 720, 30, 1, 1);
            assert!(validate_bik_header(&hdr, 1008).is_ok(), "{sig:?}");
        }
        // Zero audio tracks and exact table size without the optional +4 sentinel byte.
        let hdr = bik_header(b"BIKi", 500, 5, 32, 320, 240, 24, 1, 0);
        assert!(validate_bik_header(&hdr, (BIK_HEADER_BYTES + 5 * 4) as u64).is_ok());
        // Small declared-length difference is tolerated when max_frame_size and tables fit.
        let hdr = bik_header(b"BIKi", 992, 2, 100, 64, 64, 30, 1, 1);
        assert!(validate_bik_header(&hdr, 1024).is_ok());
        let hdr = bik_header(b"BIKi", 1200, 2, 100, 64, 64, 30, 1, 1);
        assert!(validate_bik_header(&hdr, 1024).is_ok());
        // Exact boundary limits.
        let hdr = bik_header(b"BIKi", 100, 1, 64, MAX_BIK_DIM, MAX_BIK_DIM, 1, 1, MAX_BIK_AUDIO_TRACKS);
        assert!(validate_bik_header(&hdr, (BIK_HEADER_BYTES as u64) + u64::from(MAX_BIK_AUDIO_TRACKS) * 12 + 4).is_ok());
    }

    #[test]
    fn validate_bik_header_rejects_invalid_and_oversized_fields() {
        assert!(validate_bik_header(&bik_header(b"KB2i", 1000, 1, 64, 64, 64, 30, 1, 0), 1008).is_err(), "bad signature");
        assert!(validate_bik_header(&bik_header(b"BIKk", 1000, 1, 64, 64, 64, 30, 1, 0), 1008).is_err(), "BIKk 48-byte header unsupported");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 64, 0, 64, 30, 1, 0), 1008).is_err(), "width 0");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 64, MAX_BIK_DIM + 1, 64, 30, 1, 0), 1008).is_err(), "width too large");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 64, 64, 0, 30, 1, 0), 1008).is_err(), "height 0");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 64, 64, MAX_BIK_DIM + 1, 30, 1, 0), 1008).is_err(), "height too large");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 0, 64, 64, 64, 30, 1, 0), 1008).is_err(), "frame_count 0");
        assert!(validate_bik_header(&bik_header(b"BIKi", 8_000_000, MAX_BIK_FRAMES + 1, 64, 64, 64, 30, 1, 0), 8_000_008).is_err(), "frame_count too large");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 64, 64, 64, 30, 1, MAX_BIK_AUDIO_TRACKS + 1), 10_000).is_err(), "tracks 65");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 64, 64, 64, 30, 1, u32::MAX), 10_000).is_err(), "tracks u32::MAX");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 600, 64, 64, 30, 1, 0), 500).is_err(), "max_frame_size > actual_len");
        assert!(validate_bik_header(&bik_header(b"BIKi", 400, 1, 500, 64, 64, 30, 1, 0), 1000).is_err(), "max_frame_size > declared_len");
        assert!(validate_bik_header(&bik_header(b"BIKi", 100 << 20, 1, (MAX_BIK_FRAME_BYTES as u32) + 1, 64, 64, 30, 1, 0), 100 << 20).is_err(), "max_frame_size > 64 MiB");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 64, 64, 64, 0, 1, 0), 1008).is_err(), "fps_num 0");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 64, 64, 64, 30, 0, 0), 1008).is_err(), "fps_den 0");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 10, 64, 64, 64, 30, 1, 2), (BIK_HEADER_BYTES + 2 * 12 + 10 * 4 - 1) as u64).is_err(), "truncated tables");
        assert!(validate_bik_header(&bik_header(b"BIKi", 1000, 1, 64, 64, 64, 30, 1, 1), (BIK_HEADER_BYTES + 12 - 1) as u64).is_err(), "truncated track table");
    }

    #[test]
    fn push_sound_samples_is_bounded_channel_aligned_and_fifo() {
        let mut q = VecDeque::new();
        assert!(!push_sound_samples(&mut q, &[1, 2, 3, 4], 2));
        assert_eq!(q.iter().copied().collect::<Vec<_>>(), vec![1, 2, 3, 4]);

        // Fill to exactly MAX_SOUND_SAMPLES.
        q.clear();
        q.extend(std::iter::repeat_n(7i16, MAX_SOUND_SAMPLES - 4));
        assert!(!push_sound_samples(&mut q, &[10, 20, 30, 40], 2));
        assert_eq!(q.len(), MAX_SOUND_SAMPLES);

        // Partial stereo fit with odd free slots must not enqueue half a frame.
        q.clear();
        q.extend(std::iter::repeat_n(0i16, MAX_SOUND_SAMPLES - 3));
        assert!(push_sound_samples(&mut q, &[11, 22, 33, 44], 2));
        assert_eq!(q.len(), MAX_SOUND_SAMPLES - 1);
        assert_eq!(q.iter().rev().take(2).copied().collect::<Vec<_>>(), vec![22, 11]);

        // Full queue and repeated overflow drop without growing.
        assert!(push_sound_samples(&mut q, &[55, 66], 2));
        assert!(push_sound_samples(&mut q, &[77, 88], 2));
        assert_eq!(q.len(), MAX_SOUND_SAMPLES - 1);

        // Draining frees capacity and preserves FIFO order.
        for _ in 0..4 {
            q.pop_front();
        }
        assert!(!push_sound_samples(&mut q, &[91, 92, 93, 94], 2));
        assert_eq!(q.len(), MAX_SOUND_SAMPLES - 1);
        let tail: Vec<i16> = q.iter().rev().take(6).copied().collect();
        assert_eq!(tail, vec![94, 93, 92, 91, 22, 11]);
    }

}
