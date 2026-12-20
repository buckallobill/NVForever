//! The voice filter: dialogue said through a helmet (docs/spec-notes/audio.md §15.5).
//!
//! - **Who** [documented: xEdit ARMO/ARMA DNAM flag "Modulates Voice"; GECK wiki Armor,
//!   "Checked if the item modulates the actor's voice", and ArmorAddon, "distorts the
//!   character's voice (like Power Armor helmets do, for example)"]: a speaker wearing an
//!   armour with the flag (38 of FalloutNV.esm's armours, all helmets and masks: the power
//!   armour helmets, the NCR Ranger combat helmet, the Legion helmets, gas, welding and
//!   surgical masks [observed]).
//! - **Not talking activators** [observed 2026-11-06, observer batch o28, issue #992]: the
//!   original plays a line said through an intercom without a radio band. Benny's line
//!   through the Tops' security intercom (a TACT without "No Voice Filter") came out of the
//!   original within 4 dB of the file from 200 Hz to 6 kHz (no band at 350 or 3,200 Hz),
//!   and the intercom lines' voice files are mostly band-limited already
//!   (docs/spec-notes/audio.md §15.5).
//! - **A talking activator's mild EQ** [observed 2026-11-27, capture jobs
//!   `o35_chris_intercom9`-`11`, #4486]: Chris Haversam's GREETING 0x000CD87D said through
//!   REPCONN's ObservationIntercom against the same line face to face: the intercom takes
//!   about 0.5 dB at 250-500 Hz, 2.5 at 0.5-1 kHz, 6 at 1-2 kHz, 8 at 2-4.5 kHz, 3 at
//!   4.5-6 kHz and more above (repeated to 0.1 dB across runs, both channels alike; the
//!   tilt o28 saw at the Tops). [`VoiceFilter::intercom`] is fitted to it: a peaking cut
//!   ([`INTERCOM_DIP_HZ`], [`INTERCOM_DIP_DB`], [`INTERCOM_DIP_Q`]) and a low-pass at
//!   [`INTERCOM_TOP_HZ`], within 1 dB of the curve from 375 Hz to 2.5 kHz and 2.4 dB at
//!   5.2 kHz [design: the fit]; for every line said through a talking activator (the
//!   speech's or the conversation's `through`; FalloutNV.esm's 87 TACT all lack "No Voice Filter", audio.md §15.5).
//! - **How it sounds** [hypothesis: the game's filter is not documented; NVForever's is a
//!   radio-like one]: a band from [`LOW_CUT_HZ`] to [`HIGH_CUT_HZ`] (two second-order
//!   high-pass and low-pass sections, the Audio EQ Cookbook's biquads), a mild soft
//!   saturation ([`DRIVE`]), and a short metallic ring ([`RING_SECONDS`],
//!   [`RING_FEEDBACK`]) as of a mask's cavity; the level is kept about the same.
//! - Played by `crate::voice`: a filtered line always goes through `crate::sfx::Panned`
//!   (the conversation's at both ears whole), with the filter on.

use fnv_sim::FormId;

use crate::sim::SimState;

/// The filter's band [hypothesis: a radio voice band].
pub const LOW_CUT_HZ: f32 = 350.0;
pub const HIGH_CUT_HZ: f32 = 3200.0;
/// The saturation's drive, `tanh(DRIVE · x) / tanh(DRIVE)` [hypothesis].
pub const DRIVE: f32 = 1.8;
/// The ring's delay and feedback [hypothesis].
pub const RING_SECONDS: f32 = 0.0035;
pub const RING_FEEDBACK: f32 = 0.35;
/// The level after the filter, to make up for the band taken away [hypothesis].
pub const MAKEUP: f32 = 1.6;
/// The talking activator's EQ (module notes): its peaking cut and its low-pass.
pub const INTERCOM_DIP_HZ: f32 = 2300.0;
pub const INTERCOM_DIP_DB: f32 = -8.5;
pub const INTERCOM_DIP_Q: f32 = 0.6;
pub const INTERCOM_TOP_HZ: f32 = 6000.0;

/// Whether `speaker`'s lines go through the voice filter (module notes): a speaker
/// wearing an armour that modulates the voice. A talking activator never is.
pub fn speaker_filtered(sim: &SimState, speaker: FormId) -> bool {
    sim.world.equipment(speaker).is_some_and(|items| items.iter().any(|&i| sim.forms.item(i).is_some_and(|it| it.modulates_voice)))
}

/// A biquad section (Audio EQ Cookbook form, normalised by a0).
#[derive(Clone, Copy, Debug, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}

impl Biquad {
    /// Butterworth (Q = 1/√2) low- or high-pass at `hz`.
    fn new(hz: f32, rate: f32, high: bool) -> Biquad {
        let w = std::f32::consts::TAU * (hz / rate).min(0.49);
        let (sin, cos) = w.sin_cos();
        let alpha = sin / std::f32::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        let b = if high { [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0] } else { [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0] };
        Biquad { b: b.map(|v| v / a0), a: [-2.0 * cos / a0, (1.0 - alpha) / a0], x: [0.0; 2], y: [0.0; 2] }
    }

    /// A peaking EQ of `db` at `hz`, width `q`.
    fn peak(hz: f32, db: f32, q: f32, rate: f32) -> Biquad {
        let w = std::f32::consts::TAU * (hz / rate).min(0.49);
        let (sin, cos) = w.sin_cos();
        let amp = 10f32.powf(db / 40.0);
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha / amp;
        let b = [1.0 + alpha * amp, -2.0 * cos, 1.0 - alpha * amp];
        Biquad { b: b.map(|v| v / a0), a: [-2.0 * cos / a0, (1.0 - alpha / amp) / a0], x: [0.0; 2], y: [0.0; 2] }
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1] - self.a[0] * self.y[0] - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// One channel of the voice filter (module notes).
#[derive(Clone, Debug)]
pub struct VoiceFilter {
    low_cut: Biquad,
    high_cut: Biquad,
    ring: Vec<f32>,
    at: usize,
    /// The talking activator's EQ: `low_cut` is its dip and `high_cut` its low-pass,
    /// nothing else ([`VoiceFilter::intercom`]).
    eq_only: bool,
}

impl VoiceFilter {
    pub fn new(rate: u32) -> VoiceFilter {
        let r = rate.max(1) as f32;
        VoiceFilter {
            low_cut: Biquad::new(LOW_CUT_HZ, r, true),
            high_cut: Biquad::new(HIGH_CUT_HZ, r, false),
            ring: vec![0.0; ((RING_SECONDS * r).round() as usize).max(1)],
            at: 0,
            eq_only: false,
        }
    }

    /// The talking activator's mild EQ (module notes), linear, at the line's level.
    pub fn intercom(rate: u32) -> VoiceFilter {
        let r = rate.max(1) as f32;
        VoiceFilter {
            low_cut: Biquad::peak(INTERCOM_DIP_HZ, INTERCOM_DIP_DB, INTERCOM_DIP_Q, r),
            high_cut: Biquad::new(INTERCOM_TOP_HZ, r, false),
            ring: vec![0.0],
            at: 0,
            eq_only: true,
        }
    }

    /// One sample through the filter.
    pub fn run(&mut self, x: f32) -> f32 {
        let band = self.high_cut.run(self.low_cut.run(x));
        if self.eq_only {
            return band;
        }
        let driven = (DRIVE * band).tanh() / DRIVE.tanh();
        let delayed = self.ring[self.at];
        let out = driven + RING_FEEDBACK * delayed;
        self.ring[self.at] = out;
        self.at = (self.at + 1) % self.ring.len();
        (out * MAKEUP * (1.0 - RING_FEEDBACK)).clamp(-1.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The level of a sine at `hz` after the filter has settled, over its level before.
    fn response(hz: f32) -> f32 {
        response_of(VoiceFilter::new(22050), hz)
    }

    fn response_of(mut f: VoiceFilter, hz: f32) -> f32 {
        let rate = 22050;
        let n = rate as usize;
        let (mut inp, mut out) = (0.0f32, 0.0f32);
        for i in 0..n {
            let x = 0.1 * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin();
            let y = f.run(x);
            if i > n / 2 {
                inp += x * x;
                out += y * y;
            }
        }
        (out / inp).sqrt()
    }

    #[test]
    fn keeps_the_voice_band_and_cuts_the_rest() {
        let mid = response(1000.0);
        assert!(mid > 0.5 && mid < 2.0, "1 kHz kept: {mid}");
        assert!(response(80.0) < 0.2 * mid, "80 Hz cut: {}", response(80.0));
        assert!(response(8000.0) < 0.2 * mid, "8 kHz cut: {}", response(8000.0));
    }

    #[test]
    fn silence_stays_silent_and_loud_input_is_bounded() {
        let mut f = VoiceFilter::new(44100);
        assert!((0..1000).all(|_| f.run(0.0) == 0.0));
        assert!((0..1000).map(|i| f.run(if i % 2 == 0 { 1.0 } else { -1.0 })).all(|y| y.abs() <= 1.0));
    }

    #[test]
    fn an_intercom_takes_the_measured_mild_tilt() {
        // #4486: intercom minus face to face in the original, by band [observed 2026-11-27].
        let db = |hz: f32| 20.0 * response_of(VoiceFilter::intercom(22050), hz).log10();
        for (hz, want) in [(375.0, -0.5), (750.0, -2.5), (1414.0, -6.1), (2450.0, -8.0), (3670.0, -7.6), (5200.0, -3.1)] {
            assert!((db(hz) - want).abs() < 2.6, "{hz} Hz: {:.1} dB, measured {want}", db(hz));
        }
        // No radio band: the low voice stays.
        assert!(db(200.0) > -1.0);
    }
}
