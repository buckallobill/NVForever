//! Talk modes, the level meter and the microphone's conversion to the codec's format
//! (48 kHz mono) [design].

use super::codec::{FRAME, RATE};

pub use nvf_play::coop_voice::{TalkMode, DEFAULT_THRESHOLD};

/// Open Mic keeps sending this many frames (200 ms) after the voice falls under the
/// threshold, so the ends of words are not cut [design].
pub const HANG_FRAMES: u32 = 10;
/// Decides, frame by frame, whether the microphone is being sent.
#[derive(Debug, Default)]
pub struct Gate {
    hang: u32,
}

impl Gate {
    /// One 20 ms frame: `level` is its [`rms`], `held` the Push to Talk control.
    pub fn open(&mut self, mode: TalkMode, level: f32, threshold: f32, held: bool) -> bool {
        match mode {
            TalkMode::PushToTalk => {
                self.hang = 0;
                held
            }
            TalkMode::OpenMic => {
                if level >= threshold {
                    self.hang = HANG_FRAMES;
                    true
                } else if self.hang > 0 {
                    self.hang -= 1;
                    true
                } else {
                    false
                }
            }
        }
    }
}

/// The start of a send with nothing to fade in from: the ramp over the frame's first
/// samples (5 ms) [design].
pub const EDGE_RAMP: usize = (RATE as usize) / 200;

/// The edges of what the [`Gate`] lets through, shaped so the far end never hears the wave
/// start or stop on a step (#7470) [design]. Frames go out one frame late.
/// Push to Talk fades only admitted frames. Open Mic can also fade in the
/// preceding frame and fade out the frame that closes the gate.
///
/// A gate that opens again at once (no frame held back) fades its first frame in over
/// [`EDGE_RAMP`].
#[derive(Debug, Default)]
pub struct GateEdges {
    mode: TalkMode,
    held: Option<Vec<f32>>,
    sending: bool,
}

impl GateEdges {
    /// One Open Mic frame with room for padding. Send each output frame in order.
    pub fn feed(&mut self, frame: Vec<f32>, open: bool, send: impl FnMut(&[f32])) {
        self.feed_input(TalkMode::OpenMic, 0, frame, open, send);
    }

    /// Shape one captured frame. Only Open Mic may send audio outside the gate.
    /// A batch can emit one extra frame only if it starts with a held frame
    /// and ends on a close. In that case fade the held frame instead of adding
    /// a tail beyond the lane's burst limit.
    pub(super) fn feed_input(&mut self, mode: TalkMode, index: usize, frame: Vec<f32>, open: bool, mut send: impl FnMut(&[f32])) {
        if self.mode != mode {
            *self = Self { mode, ..Self::default() };
        }
        let pad = mode == TalkMode::OpenMic;
        match (self.sending, open) {
            (false, false) => self.held = pad.then_some(frame),
            (false, true) => {
                self.sending = true;
                match self.held.replace(frame) {
                    Some(mut before) => {
                        let n = before.len();
                        fade(&mut before, true, n);
                        send(&before);
                    }
                    None => {
                        if let Some(first) = self.held.as_mut() {
                            fade(first, true, EDGE_RAMP);
                        }
                    }
                }
            }
            (true, true) => {
                if let Some(last) = self.held.replace(frame) {
                    send(&last);
                }
            }
            (true, false) => {
                self.sending = false;
                let tail = pad && index + 1 < super::CAPTURE_BATCH;
                if let Some(mut last) = self.held.take() {
                    if !tail {
                        let start = last.len().saturating_sub(EDGE_RAMP);
                        fade(&mut last[start..], false, EDGE_RAMP);
                    }
                    send(&last);
                }
                if tail {
                    let mut end = frame;
                    let n = end.len();
                    fade(&mut end, false, n);
                    send(&end);
                }
            }
        }
    }

    /// Whether frames are going out.
    pub fn sending(&self) -> bool {
        self.sending
    }
}

/// A linear ramp over the first `n` samples of `frame` (in), or over all of it, ending at
/// nothing on the last sample (out).
fn fade(frame: &mut [f32], rising: bool, n: usize) {
    let len = frame.len();
    if rising {
        let n = n.min(len).max(1);
        for (i, s) in frame.iter_mut().take(n).enumerate() {
            *s *= i as f32 / n as f32;
        }
    } else {
        let d = len.saturating_sub(1).max(1) as f32;
        for (i, s) in frame.iter_mut().enumerate() {
            *s *= 1.0 - i as f32 / d;
        }
    }
}

/// Where [`soft_clip`] starts to bend [design].
pub const KNEE: f32 = 0.8;

/// The microphone after Mic Volume, kept under full scale without a hard corner: as it is
/// under [`KNEE`], then bent smoothly towards 1, so a loud voice turned up is rounded off
/// instead of clipped flat (a hard clip crackles) [design].
pub fn soft_clip(s: f32) -> f32 {
    let a = s.abs();
    if a <= KNEE || !a.is_finite() {
        return if a.is_finite() { s } else { 0.0 };
    }
    let room = 1.0 - KNEE;
    (KNEE + room * ((a - KNEE) / room).tanh()).copysign(s)
}

/// The level of a frame: its root mean square, 0 to 1.
pub fn rms(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt()
}

/// What the settings row's level meter shows: the frame level with a quick rise and a
/// slow fall (a bar about a second long to empty) [design].
#[derive(Debug, Default)]
pub struct Meter {
    pub value: f32,
}

impl Meter {
    /// Meter fall per 20 ms frame.
    pub const FALL: f32 = 0.04;

    pub fn feed(&mut self, level: f32) {
        // The scale is not linear: speech sits low in the range, so the bar shows its
        // square root.
        let shown = level.clamp(0.0, 1.0).sqrt();
        self.value = if shown > self.value { shown } else { (self.value - Self::FALL).max(shown) };
    }
}

/// A float sample to the codec's 16 bits, clipped.
pub fn to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Converts the device's interleaved stream to 48 kHz mono and cuts it into 20 ms
/// frames. Down-sampling averages the input each output sample covers; up-sampling
/// interpolates between neighbours.
pub struct Mono48 {
    channels: usize,
    step: f64,
    /// Mono input not yet used.
    pending: Vec<f32>,
    /// Position of the next output sample in `pending`, in input samples.
    pos: f64,
    out: Vec<f32>,
}

impl Mono48 {
    pub fn new(rate: u32, channels: u16) -> Mono48 {
        Mono48 { channels: channels.max(1) as usize, step: rate.max(1) as f64 / RATE as f64, pending: Vec::new(), pos: 0.0, out: Vec::new() }
    }

    /// Takes interleaved samples; calls `frame` for each whole 20 ms frame now ready.
    pub fn push(&mut self, interleaved: &[f32], mut frame: impl FnMut(&[f32])) {
        for chunk in interleaved.chunks_exact(self.channels) {
            self.pending.push(chunk.iter().sum::<f32>() / self.channels as f32);
        }
        if self.step <= 1.0 {
            while self.pos + 1.0 < self.pending.len() as f64 {
                let i = self.pos as usize;
                let f = (self.pos - i as f64) as f32;
                self.out.push(self.pending[i] * (1.0 - f) + self.pending[i + 1] * f);
                self.pos += self.step;
            }
        } else {
            loop {
                let end = self.pos + self.step;
                if end > self.pending.len() as f64 {
                    break;
                }
                let (a, b) = (self.pos as usize, (end.ceil() as usize).min(self.pending.len()));
                let slice = &self.pending[a..b.max(a + 1).min(self.pending.len())];
                self.out.push(slice.iter().sum::<f32>() / slice.len() as f32);
                self.pos = end;
            }
        }
        // Drop the input already used.
        let used = (self.pos as usize).min(self.pending.len());
        self.pending.drain(..used);
        self.pos -= used as f64;
        while self.out.len() >= FRAME {
            frame(&self.out[..FRAME]);
            self.out.drain(..FRAME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_to_talk_follows_the_control() {
        let mut g = Gate::default();
        assert!(!g.open(TalkMode::PushToTalk, 0.9, 0.04, false));
        assert!(g.open(TalkMode::PushToTalk, 0.0, 0.04, true));
        assert!(!g.open(TalkMode::PushToTalk, 0.0, 0.04, false));
    }

    #[test]
    fn open_mic_opens_over_the_threshold_and_hangs_after() {
        let mut g = Gate::default();
        assert!(!g.open(TalkMode::OpenMic, 0.01, 0.04, true), "the control does nothing in Open Mic");
        assert!(g.open(TalkMode::OpenMic, 0.2, 0.04, false));
        for _ in 0..HANG_FRAMES {
            assert!(g.open(TalkMode::OpenMic, 0.0, 0.04, false));
        }
        assert!(!g.open(TalkMode::OpenMic, 0.0, 0.04, false));
        // Back over the threshold re-arms the hang.
        assert!(g.open(TalkMode::OpenMic, 0.05, 0.04, false));
        assert!(g.open(TalkMode::OpenMic, 0.0, 0.04, false));
    }

    #[test]
    fn rms_of_known_signals() {
        assert_eq!(rms(&[]), 0.0);
        assert!((rms(&[0.5; 100]) - 0.5).abs() < 1e-6);
        let sine: Vec<f32> = (0..4800).map(|i| (i as f32 / 4800.0 * 100.0 * std::f32::consts::TAU).sin()).collect();
        assert!((rms(&sine) - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
    }

    #[test]
    fn meter_rises_fast_and_falls_slowly() {
        let mut m = Meter::default();
        m.feed(0.25);
        assert!((m.value - 0.5).abs() < 1e-6);
        m.feed(0.0);
        assert!((m.value - (0.5 - Meter::FALL)).abs() < 1e-6);
        for _ in 0..100 {
            m.feed(0.0);
        }
        assert_eq!(m.value, 0.0);
    }

    #[test]
    fn talk_mode_indexes_round_trip_and_out_of_range_is_push_to_talk() {
        for m in TalkMode::ALL {
            assert_eq!(TalkMode::from_index(m.index()), m);
        }
        assert_eq!(TalkMode::from_index(-3), TalkMode::PushToTalk);
        assert_eq!(TalkMode::from_index(99), TalkMode::PushToTalk);
    }

    fn collect(rate: u32, channels: u16, input: &[f32], chunk: usize) -> Vec<Vec<f32>> {
        let mut c = Mono48::new(rate, channels);
        let mut frames = Vec::new();
        for part in input.chunks(chunk * channels as usize) {
            c.push(part, |f| frames.push(f.to_vec()));
        }
        frames
    }

    #[test]
    fn a_48k_mono_stream_passes_through_in_whole_frames() {
        let input: Vec<f32> = (0..FRAME * 5).map(|i| (i % 100) as f32 / 100.0).collect();
        let frames = collect(48_000, 1, &input, 333);
        assert!(frames.len() >= 4 && frames.len() <= 5);
        assert!(frames.iter().all(|f| f.len() == FRAME));
        assert!((frames[0][10] - 0.10).abs() < 1e-4);
    }

    #[test]
    fn stereo_is_averaged_to_mono() {
        let mut input = Vec::new();
        for _ in 0..FRAME * 3 {
            input.extend([0.2f32, 0.6]);
        }
        let frames = collect(48_000, 2, &input, 480);
        assert!((frames[0][100] - 0.4).abs() < 1e-5);
    }

    #[test]
    fn a_44100_tone_keeps_its_frequency_at_48k() {
        let hz = 440.0;
        let input: Vec<f32> = (0..44_100).map(|i| (i as f32 / 44_100.0 * hz * std::f32::consts::TAU).sin()).collect();
        let frames = collect(44_100, 1, &input, 441);
        let all: Vec<f32> = frames.concat();
        // Frames come out at the right count for the second of input (48000 / 960 = 50).
        assert!((frames.len() as i32 - 50).abs() <= 1, "{} frames", frames.len());
        // Zero crossings: 440 Hz is 880 crossings a second.
        let crossings = all.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32 / (all.len() as f32 / 48_000.0);
        assert!((crossings - hz).abs() < 6.0, "{crossings}");
    }

    #[test]
    fn a_96k_stream_is_averaged_down_to_48k() {
        let input = vec![0.5f32; 96_000];
        let frames = collect(96_000, 1, &input, 960);
        assert!((frames.len() as i32 - 50).abs() <= 1);
        assert!((frames[3][400] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_16k_stream_is_interpolated_up_to_48k() {
        let input: Vec<f32> = (0..16_000).map(|i| (i as f32 / 16_000.0 * 200.0 * std::f32::consts::TAU).sin()).collect();
        let frames = collect(16_000, 1, &input, 160);
        assert!((frames.len() as i32 - 50).abs() <= 1);
    }

    /// A 300 Hz tone at 0.8, cut into frames: frame `k`.
    fn tone_frame(k: usize) -> Vec<f32> {
        (k * FRAME..(k + 1) * FRAME).map(|i| (i as f32 / RATE as f32 * 300.0 * std::f32::consts::TAU).sin() * 0.8).collect()
    }

    /// The most a 300 Hz tone at 0.8 moves between two samples, with room for the fades.
    fn max_step() -> f32 {
        300.0 * std::f32::consts::TAU / RATE as f32 * 0.8 + 0.8 / EDGE_RAMP as f32 + 1e-3
    }

    /// Feeds frames of a tone with the gate's answers; returns the runs that went out
    /// (each a stretch of frames sent back to back).
    fn shape(gate: &[bool]) -> Vec<Vec<f32>> {
        let mut e = GateEdges::default();
        let mut runs: Vec<Vec<f32>> = Vec::new();
        let mut last_sending = false;
        for (k, &open) in gate.iter().enumerate() {
            let mut out = Vec::new();
            e.feed(tone_frame(k), open, |f| out.extend_from_slice(f));
            if !out.is_empty() {
                if !last_sending || runs.is_empty() {
                    runs.push(Vec::new());
                }
                runs.last_mut().unwrap().extend(out);
            }
            last_sending = e.sending();
        }
        runs
    }

    #[test]
    fn gate_edges_start_and_end_at_nothing_with_no_step_between() {
        // Open Mic style: closed, open for a while, closed, open again at once, closed.
        let gate = [false, false, true, true, true, true, false, false, true, true, false, true, false, false];
        let runs = shape(&gate);
        assert!(!runs.is_empty());
        for run in &runs {
            assert!(run[0].abs() < 1e-6, "a send starts at nothing: {}", run[0]);
            assert!(run.last().unwrap().abs() < 1e-6, "and ends at nothing: {}", run.last().unwrap());
            let step = run.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(step <= max_step(), "no step in the wave: {step}");
        }
    }

    #[test]
    fn opening_sends_the_frame_before_and_closing_sends_one_after() {
        let mut e = GateEdges::default();
        let mut sent = Vec::new();
        for (k, open) in [false, false, true, true, false, false].into_iter().enumerate() {
            let mut n = 0;
            e.feed(tone_frame(k), open, |f| {
                assert_eq!(f.len(), FRAME);
                n += 1;
            });
            sent.push(n);
        }
        // Frame 1 (lead-in) goes out with frame 2's opening; frames 2 and 3 as they come;
        // frame 4 (the closing one, faded) with frame 3; then nothing.
        assert_eq!(sent, vec![0, 0, 1, 1, 2, 0]);
        assert!(!e.sending());
    }

    #[test]
    fn inside_a_send_the_frames_go_out_unchanged() {
        let mut e = GateEdges::default();
        let mut out = Vec::new();
        for k in 0..6 {
            e.feed(tone_frame(k), true, |f| out.push(f.to_vec()));
        }
        // The first frame sent is the first fed, faded in at its start; the rest as they were.
        assert_eq!(out.len(), 5);
        assert_eq!(out[0][0], 0.0);
        let middle = EDGE_RAMP / 2 + 1;
        assert!((out[0][middle] - tone_frame(0)[middle] * middle as f32 / EDGE_RAMP as f32).abs() < 1e-6);
        assert_eq!(out[0][EDGE_RAMP..], tone_frame(0)[EDGE_RAMP..]);
        for (k, f) in out.iter().enumerate().skip(1) {
            assert_eq!(*f, tone_frame(k));
        }
    }

    #[test]
    fn push_to_talk_edges_are_faded_too() {
        let mut g = Gate::default();
        let mut edges = GateEdges::default();
        let mut sent = Vec::new();
        for held in [false, true, true, true, false, false, true, false] {
            let open = g.open(TalkMode::PushToTalk, 0.5, DEFAULT_THRESHOLD, held);
            let value = if held { 0.5 } else { -1.0 };
            edges.feed_input(TalkMode::PushToTalk, 0, vec![value; FRAME], open, |f| sent.push(f.to_vec()));
        }
        assert_eq!(sent.len(), 4);
        assert!(sent.iter().flatten().all(|&v| v >= 0.0));
        assert_eq!(sent[1], vec![0.5; FRAME]);
        for i in [0, 3] {
            assert_eq!(sent[i][0], 0.0);
            assert_eq!(sent[i][EDGE_RAMP / 2], 0.25);
        }
        for i in [2, 3] {
            assert_eq!(sent[i][FRAME - 1], 0.0);
            assert_eq!(sent[i][FRAME - EDGE_RAMP], 0.5);
        }
    }

    #[test]
    fn switching_modes_discards_the_previous_modes_held_frame() {
        let mut edges = GateEdges::default();
        let mut sent = Vec::new();
        for (mode, open, value) in [
            (TalkMode::OpenMic, false, -1.0),
            (TalkMode::PushToTalk, true, 0.5),
            (TalkMode::PushToTalk, true, 0.75),
            (TalkMode::OpenMic, true, 0.25),
        ] {
            edges.feed_input(mode, 0, vec![value; FRAME], open, |f| sent.push(f.to_vec()));
        }
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0][FRAME / 2], 0.5);
    }

    #[test]
    fn soft_clip_is_plain_under_the_knee_and_smooth_to_full_scale() {
        for s in [-0.8f32, -0.3, 0.0, 0.25, 0.8] {
            assert_eq!(soft_clip(s), s);
        }
        let mut last = soft_clip(KNEE);
        let mut i = 1;
        while i <= 400 {
            let x = KNEE + i as f32 * 0.005;
            let y = soft_clip(x);
            assert!(y > last - 1e-7 && y <= 1.0, "rising, never past full scale: {x} -> {y}");
            assert!(y - last <= 0.005 + 1e-6, "never steeper than the plain line");
            assert!((soft_clip(-x) + y).abs() < 1e-6, "the same on both sides");
            last = y;
            i += 1;
        }
        assert_eq!(soft_clip(f32::NAN), 0.0);
        assert_eq!(soft_clip(f32::INFINITY), 0.0);
    }

    #[test]
    fn to_i16_clips() {
        assert_eq!(to_i16(2.0), 32767);
        assert_eq!(to_i16(-2.0), -32767);
        assert_eq!(to_i16(0.0), 0);
    }
}
