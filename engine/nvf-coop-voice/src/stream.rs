//! One remote player's voice as a sound source for `audio_out`: an endless mono stream at
//! 48 kHz that plays what the game thread has decoded into its ring, silence where the ring
//! is empty. It plays through `sfx::Panned` (placed at the speaker's head, panned for the
//! listener, through the room's reverb like any world sound); the loudness (distance
//! falloff, Voice Volume, Mute) is a gain the game thread sets on it, eased here so it does
//! not click.
//!
//! The audio thread never steps the wave (#7470) [design]:
//! - it takes samples from the ring in blocks ([`BLOCK`]), not one lock per sample, so a
//!   ring the game thread is filling at that moment never puts a zero into the wave;
//! - it starts only once [`PREROLL`] is queued, ramping in over [`ATTACK`];
//! - it ramps out over the last [`RELEASE`] samples it holds when no more follow, so a
//!   ring that runs dry (the speaker stopped, a frame late, a game hitch) fades to zero
//!   instead of dropping to it, and then waits for [`PREROLL`] again.

use std::collections::VecDeque;
use std::num::NonZero;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::asset::Asset;
use bevy::audio::{ChannelCount, Decodable, Sample, SampleRate, Source};
use bevy::reflect::TypePath;
use rodio::source::SeekError;

use super::codec::RATE;

/// The most the ring holds (samples, 400 ms); more is dropped from the old end, so a
/// stalled audio thread does not leave the voice behind [design].
pub const RING_MAX: usize = (RATE as usize) * 4 / 10;

/// How long the gain takes to move a whole unit (samples, 20 ms) [design].
const GAIN_EASE: f32 = 1.0 / (RATE as f32 * 0.02);

/// Samples queued before a start (40 ms). After a slow update the game thread
/// can keep more in reserve without delaying the next start [design].
pub const PREROLL: usize = (RATE as usize) * 4 / 100;
/// The ramp in at a start (samples, 5 ms) [design].
pub const ATTACK: usize = (RATE as usize) / 200;
/// The ramp out over the last samples before the ring runs dry (samples, 5 ms) [design].
pub const RELEASE: usize = (RATE as usize) / 200;
/// Most samples the audio thread takes from the ring at once (20 ms) [design]. It is a good
/// way past [`RELEASE`], which is when the next block is fetched, so the ring is locked about
/// every 15 ms and not every few samples.
pub const BLOCK: usize = 960;

/// The samples of one speaker and the gain they play at, shared by the game thread (which
/// fills the ring and sets the gain) and the audio thread (which drains it).
#[derive(Clone, Debug)]
pub struct VoiceLine {
    ring: Arc<Mutex<VecDeque<f32>>>,
    /// Unplayed samples in the ring and any decoder blocks.
    queued: Arc<AtomicUsize>,
    gain: Arc<AtomicU32>,
    /// Times the audio thread found the ring dry and ramped out, for the log (one at the
    /// end of every speech; more inside one is a stall).
    dry: Arc<AtomicU32>,
}

impl Default for VoiceLine {
    fn default() -> Self {
        VoiceLine {
            ring: Arc::new(Mutex::new(VecDeque::with_capacity(RING_MAX))),
            queued: Arc::new(AtomicUsize::new(0)),
            gain: Arc::new(AtomicU32::new(0f32.to_bits())),
            dry: Arc::new(AtomicU32::new(0)),
        }
    }
}

impl VoiceLine {
    /// Adds decoded samples.
    pub fn push(&self, samples: &[f32]) {
        let Ok(mut ring) = self.ring.lock() else { return };
        ring.extend(samples.iter().copied());
        let over = ring.len().saturating_sub(RING_MAX);
        if over > 0 {
            ring.drain(..over);
        }
        self.queued.fetch_add(samples.len() - over, Ordering::Relaxed);
    }

    pub fn set_gain(&self, g: f32) {
        self.gain.store(if g.is_finite() { g.max(0.0) } else { 0.0 }.to_bits(), Ordering::Relaxed);
    }

    pub fn gain(&self) -> f32 {
        f32::from_bits(self.gain.load(Ordering::Relaxed))
    }

    /// Times the ring ran dry while playing.
    pub fn dry_runs(&self) -> u32 {
        self.dry.load(Ordering::Relaxed)
    }

    /// Samples waiting to play, including audio already taken into a decoder block.
    pub fn queued(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }
}

/// The sound asset of a [`VoiceLine`].
#[derive(Asset, TypePath, Clone, Debug)]
pub struct VoiceStream(pub VoiceLine);

pub struct VoiceStreamDecoder {
    line: VoiceLine,
    gain: f32,
    /// Samples taken from the ring, not played yet.
    block: VecDeque<f32>,
    /// What the ring still held when the block was last topped up (it only grows after
    /// that, as this is its one reader): a floor on what follows the block.
    behind: usize,
    /// The last top-up found the ring free, so `behind` is current.
    fresh: bool,
    /// Past the preroll and playing.
    playing: bool,
    /// The envelope, 0 to 1: it rises over [`ATTACK`] and never stands above what the
    /// samples in hand can ramp out over ([`RELEASE`]).
    env: f32,
    /// Times the ring was locked, for the tests.
    #[cfg(test)]
    locks: u32,
}

impl VoiceStreamDecoder {
    /// Tops the block up from the ring, without waiting: a busy ring leaves it as it is.
    fn top_up(&mut self) {
        match self.line.ring.try_lock() {
            Ok(mut ring) => {
                #[cfg(test)]
                {
                    self.locks += 1;
                }
                let take = BLOCK.saturating_sub(self.block.len()).min(ring.len());
                self.block.extend(ring.drain(..take));
                self.behind = ring.len();
                self.fresh = true;
            }
            Err(_) => self.fresh = false,
        }
    }

    /// The samples known to follow the one being played.
    fn ahead(&self) -> usize {
        self.block.len() + if self.fresh { self.behind } else { 0 }
    }
}

impl Drop for VoiceStreamDecoder {
    fn drop(&mut self) {
        self.line.queued.fetch_sub(self.block.len(), Ordering::Relaxed);
    }
}

impl Iterator for VoiceStreamDecoder {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        let target = self.line.gain();
        self.gain += (target - self.gain).clamp(-GAIN_EASE, GAIN_EASE);
        // A silent source can check the sample count without locking until it can play.
        if !self.playing && self.line.queued() < PREROLL {
            return Some(0.0);
        }
        // Keep at least a release's worth in hand, so the end is always seen coming.
        // The count includes our block. When it holds the entire tail, skip the empty lock.
        if (self.block.len() <= RELEASE || !self.playing) && self.line.queued() > self.block.len() {
            self.top_up();
        }
        if !self.playing {
            if self.ahead() < PREROLL {
                return Some(0.0);
            }
            self.playing = true;
            self.env = 0.0;
        }
        let Some(s) = self.block.pop_front() else {
            self.playing = false;
            self.line.dry.fetch_add(1, Ordering::Relaxed);
            return Some(0.0);
        };
        self.line.queued.fetch_sub(1, Ordering::Relaxed);
        let left = self.ahead();
        // Falls at once to what is left (so it reaches zero on the last sample), rises
        // only as fast as the attack (so more samples turning up never step it).
        let room = (left as f32 / RELEASE as f32).min(1.0);
        self.env = (self.env + 1.0 / ATTACK as f32).min(room);
        if left == 0 {
            // Ran dry: this was the last sample of the ramp out; wait for a preroll again.
            self.playing = false;
            self.line.dry.fetch_add(1, Ordering::Relaxed);
        }
        Some(s * self.gain * self.env)
    }
}

impl Source for VoiceStreamDecoder {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        NonZero::<u16>::MIN
    }

    fn sample_rate(&self) -> SampleRate {
        NonZero::new(RATE).unwrap_or(NonZero::<u32>::MIN)
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }

    fn try_seek(&mut self, _: Duration) -> Result<(), SeekError> {
        Err(SeekError::NotSupported { underlying_source: "a live voice" })
    }
}

impl Decodable for VoiceStream {
    type Decoder = VoiceStreamDecoder;

    fn decoder(&self) -> Self::Decoder {
        VoiceStreamDecoder { line: self.0.clone(), gain: 0.0, block: VecDeque::with_capacity(BLOCK), behind: 0, fresh: false, playing: false, env: 0.0, #[cfg(test)] locks: 0 }
    }
}

/// The loudness of a voice at `distance` game units from the listener, with the host's
/// Voice Range `range`: full within [`NEAR`] of it, then falling to nothing at the range
/// in a squared line (the sound dies off faster than a straight line, as a voice does)
/// [design: the original has no voice chat; the numbers are NVForever's].
pub fn distance_gain(distance: f32, range: f32) -> f32 {
    if !(distance.is_finite() && range.is_finite()) || range <= 0.0 || distance >= range {
        return 0.0;
    }
    let near = range * NEAR;
    if distance <= near {
        return 1.0;
    }
    let left = 1.0 - (distance - near) / (range - near);
    left * left
}

/// The part of the range inside which a voice is at full strength [design].
pub const NEAR: f32 = 0.1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_is_full_near_falls_squared_and_is_gone_at_the_range() {
        let range = 2000.0;
        assert_eq!(distance_gain(0.0, range), 1.0);
        assert_eq!(distance_gain(range * NEAR, range), 1.0);
        let mid = distance_gain(range * (NEAR + 1.0) / 2.0, range);
        assert!((mid - 0.25).abs() < 1e-5, "half way is a quarter: {mid}");
        assert_eq!(distance_gain(range, range), 0.0);
        assert_eq!(distance_gain(range * 3.0, range), 0.0);
        let mut last = 1.0;
        for i in 0..=100 {
            let g = distance_gain(range * i as f32 / 100.0, range);
            assert!(g <= last + 1e-6, "never louder farther away");
            last = g;
        }
    }

    #[test]
    fn nonsense_distances_are_silent() {
        assert_eq!(distance_gain(f32::NAN, 100.0), 0.0);
        assert_eq!(distance_gain(10.0, 0.0), 0.0);
        assert_eq!(distance_gain(10.0, f32::INFINITY), 0.0);
    }

    /// A tone: the samples `from..from + n` of a 300 Hz sine at 0.8.
    fn tone(from: usize, n: usize) -> Vec<f32> {
        (from..from + n).map(|i| (i as f32 / RATE as f32 * 300.0 * std::f32::consts::TAU).sin() * 0.8).collect()
    }

    /// The most a 300 Hz sine at 0.8 moves between two samples, with room for the ramps.
    fn max_step() -> f32 {
        300.0 * std::f32::consts::TAU / RATE as f32 * 0.8 + 0.8 / ATTACK.min(RELEASE) as f32 + 1e-3
    }

    fn largest_step(out: &[f32]) -> f32 {
        out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    fn full_gain(line: &VoiceLine, d: &mut VoiceStreamDecoder) {
        line.set_gain(1.0);
        d.gain = 1.0;
    }

    /// The ring is locked once per block, not every few samples (#7470 review).
    #[test]
    fn the_ring_is_locked_about_once_per_block() {
        let line = VoiceLine::default();
        let mut d = VoiceStream(line.clone()).decoder();
        full_gain(&line, &mut d);
        line.push(&tone(0, 10 * BLOCK));
        let n = 5 * super::super::codec::FRAME;
        let before = d.locks;
        for _ in 0..n {
            d.next();
        }
        let locks = d.locks - before;
        assert!(locks <= 10, "{locks} locks over 100 ms of steady playback");
    }

    #[test]
    fn queued_counts_prefetched_samples_until_played_or_dropped() {
        let line = VoiceLine::default();
        let mut d = VoiceStream(line.clone()).decoder();
        line.push(&[1.0; BLOCK]);
        assert!((0..BLOCK).all(|_| d.next() == Some(0.0)));
        assert_eq!(d.locks, 0, "waiting for preroll does not lock the ring");
        assert_eq!(line.queued(), BLOCK, "waiting for preroll does not play samples");
        line.push(&[1.0; PREROLL - BLOCK]);
        d.next();
        assert_eq!(line.queued(), PREROLL - 1);
        drop(d);
        assert_eq!(line.queued(), PREROLL - BLOCK);
    }

    #[test]
    fn the_stream_waits_for_the_preroll_then_ramps_in() {
        let line = VoiceLine::default();
        let mut d = VoiceStream(line.clone()).decoder();
        full_gain(&line, &mut d);
        line.push(&[1.0; PREROLL - 1]);
        assert!((0..100).all(|_| d.next() == Some(0.0)), "under the preroll: silence");
        line.push(&[1.0; 2000]);
        let out: Vec<f32> = (0..ATTACK + 10).map(|_| d.next().unwrap()).collect();
        assert!(out[0] > 0.0 && out[0] <= 1.0 / ATTACK as f32 + 1e-6, "the first sample is the ramp's first step: {}", out[0]);
        assert!(out.windows(2).all(|w| w[1] >= w[0]), "it only rises while it ramps in");
        assert!((out[ATTACK + 5] - 1.0).abs() < 1e-6, "then full");
        assert_eq!(d.channels().get(), 1);
        assert_eq!(d.sample_rate().get(), RATE);
    }

    #[test]
    fn a_ring_that_runs_dry_ramps_out_to_zero_then_waits_for_the_preroll() {
        let line = VoiceLine::default();
        let mut d = VoiceStream(line.clone()).decoder();
        full_gain(&line, &mut d);
        let n = PREROLL + 3 * 960;
        line.push(&tone(0, n));
        let out: Vec<f32> = (0..n + 500).map(|_| d.next().unwrap()).collect();
        assert!(d.locks <= 10, "the release must not lock per sample: {}", d.locks);
        assert!(largest_step(&out) <= max_step(), "no step in the wave: {}", largest_step(&out));
        // The ring ran dry part way: the last played samples fall to nothing, and silence follows.
        assert!(out[n - 1].abs() < 0.8 / RELEASE as f32 + 1e-6, "the last sample is at the ramp's foot: {}", out[n - 1]);
        assert!(out[n..].iter().all(|&s| s == 0.0));
        assert_eq!(line.dry_runs(), 1);
        // More, under a preroll: still silence; a preroll's worth: it plays again.
        line.push(&tone(n, 960));
        assert!((0..50).all(|_| d.next() == Some(0.0)));
        line.push(&tone(n + 960, PREROLL));
        assert!((0..200).map(|_| d.next().unwrap()).any(|s| s.abs() > 0.1));
    }

    /// A tone fed a frame at a time, late and in bursts, against the audio thread reading
    /// in its own blocks: the wave never steps, at the start, at an underrun or at the end.
    #[test]
    fn bursty_frames_play_without_a_step_in_the_wave() {
        let line = VoiceLine::default();
        let mut d = VoiceStream(line.clone()).decoder();
        full_gain(&line, &mut d);
        let mut out = Vec::new();
        let mut fed = 0;
        // Frames come 1, 0, 2, 1, 0, 0, 3 ... per audio chunk of 960 samples; a gap of 4
        // chunks mid-way is the speaker pausing.
        let pattern = [1, 0, 2, 1, 0, 0, 3, 1, 1, 0, 0, 0, 0, 2, 2, 1, 1, 1, 0, 1, 1, 1];
        for &frames in pattern.iter().cycle().take(120) {
            for _ in 0..frames {
                line.push(&tone(fed, 960));
                fed += 960;
            }
            out.extend((0..960).map(|_| d.next().unwrap()));
        }
        assert!(out.iter().any(|s| s.abs() > 0.7), "the tone plays");
        assert!(largest_step(&out) <= max_step(), "no step in the wave: {}", largest_step(&out));
    }

    /// The game thread holding the ring (pushing a frame) while the audio thread reads never
    /// puts a zero into the wave: the audio thread plays on from its block, and ramps out
    /// if the ring stays busy.
    #[test]
    fn a_busy_ring_never_puts_a_zero_into_the_wave() {
        let line = VoiceLine::default();
        let mut d = VoiceStream(line.clone()).decoder();
        full_gain(&line, &mut d);
        line.push(&tone(0, 20 * 960));
        let mut out: Vec<f32> = (0..1000).map(|_| d.next().unwrap()).collect();
        {
            let _held = line.ring.lock().unwrap();
            out.extend((0..BLOCK + 50).map(|_| d.next().unwrap()));
        }
        out.extend((0..3000).map(|_| d.next().unwrap()));
        assert!(largest_step(&out) <= max_step(), "no step in the wave: {}", largest_step(&out));
        assert!(out[1000..1100].iter().all(|&s| s != 0.0), "the block plays on while the ring is busy");
        assert!(out[out.len() - 100..].iter().any(|s| s.abs() > 0.7), "and plays at full again once it is free");
    }

    #[test]
    fn the_ring_keeps_the_newest_samples_when_it_overflows() {
        let line = VoiceLine::default();
        line.push(&vec![0.5; RING_MAX]);
        line.push(&[0.9; 100]);
        assert_eq!(line.queued(), RING_MAX);
        let ring = line.ring.lock().unwrap();
        assert!((ring[0] - 0.5).abs() < 1e-6);
        assert!(ring.iter().rev().take(100).all(|s| (s - 0.9).abs() < 1e-6));
    }

    #[test]
    fn a_gain_that_is_not_a_number_is_silence() {
        let line = VoiceLine::default();
        line.set_gain(f32::NAN);
        assert_eq!(line.gain(), 0.0);
        line.set_gain(-1.0);
        assert_eq!(line.gain(), 0.0);
    }
}
