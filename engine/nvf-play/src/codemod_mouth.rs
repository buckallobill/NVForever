//! The mouth of an actor saying a code mod's line: mouth shapes read off the line's own
//! letters. With a sound file they are spread over the parts of it that are not silent;
//! without one they keep talking speed.
//!
//! English spelling is a rough guide to its sounds, and that is enough here: lips close
//! on b, m and p, teeth meet the lip on f and v, vowels open, and the mouth rests at a
//! comma or a full stop. Shapes run into each other over [`BLEND`] [design]. How far and
//! how fast they go follows the game's own `.lip` files: the strongest shape of a frame
//! stands at 0.61 in the middle and 0.92 at the 90th percentile, and moves by 0.22 from one
//! frame to the next [observed: 336 lines of the adult male voices].

use fnv_voice::lip::{channel, PHONEMES};

/// Weights of the sixteen mouth shapes, in the order of a `.lip` file's channels.
pub type Mouth = [f32; PHONEMES];

/// Seconds a sound reaches into its neighbours on each side [design].
const BLEND: f32 = 0.045;
/// The most seconds a plain letter takes: ordinary talking speed [design].
const LETTER: f32 = 0.065;
/// Seconds at the end of a line with the mouth closed [design].
const TAIL: f32 = 0.35;
/// The loudness over which a sound is a voice, not a pause [design].
const VOICE: f32 = 0.05;
/// The loudness that opens a mouth fully: quiet speech, since most sounds of a word are
/// far under its loudest [design].
const FULL_VOICE: f32 = 0.12;
/// Seconds on each side whose loudest moment counts: an s or a t is quiet, but it is said
/// [design].
const NEAR: f32 = 0.07;

#[derive(Clone, Copy, Debug)]
struct Sound {
    middle: f32,
    len: f32,
    /// The shape and how far it goes; none is a mouth at rest.
    shape: Option<(usize, f32)>,
}

/// A whole line's mouth shapes.
#[derive(Clone, Debug, Default)]
pub struct MouthTrack(Vec<Sound>);

/// The letters taken, the shape's name and strength, and its length in letters.
fn sound(rest: &[char], word_end: bool) -> (usize, Option<(&'static str, f32)>, f32) {
    let pair = (rest[0], rest.get(1).copied().unwrap_or(' '));
    match pair {
        ('t', 'h') => return (2, Some(("Th", 1.0)), 1.4),
        ('s', 'h') | ('c', 'h') => return (2, Some(("ChJSh", 1.0)), 1.6),
        ('p', 'h') => return (2, Some(("FV", 1.0)), 1.4),
        ('o', 'o') | ('o', 'u') | ('e', 'w') => return (2, Some(("OohQ", 1.0)), 2.0),
        ('o', 'w') | ('a', 'u') | ('a', 'w') => return (2, Some(("Oh", 1.0)), 2.0),
        ('e', 'e') | ('e', 'a') => return (2, Some(("Ee", 1.0)), 2.0),
        ('a', 'i') | ('a', 'y') | ('e', 'y') => return (2, Some(("Eh", 1.0)), 2.0),
        _ => {}
    }
    // A doubled letter is one sound.
    let taken = if pair.0 == pair.1 && pair.0.is_alphabetic() { 2 } else { 1 };
    let (shape, len) = match pair.0 {
        'e' if word_end => return (1, None, 0.3),
        'h' => return (1, None, 0.6),
        'a' => (("Aah", 1.0), 1.5),
        'e' => (("Eh", 1.0), 1.3),
        'i' | 'y' => (("I", 0.9), 1.3),
        'o' => (("Oh", 1.0), 1.5),
        'u' => (("OohQ", 1.0), 1.3),
        'b' | 'm' | 'p' => (("BMP", 1.0), 1.2),
        'f' | 'v' => (("FV", 1.0), 1.2),
        'w' | 'q' => (("W", 1.0), 1.2),
        'c' | 'g' | 'k' | 'x' => (("K", 0.85), 1.0),
        'd' | 's' | 't' | 'z' => (("DST", 0.9), 1.0),
        'j' => (("ChJSh", 1.0), 1.2),
        'l' | 'n' => (("N", 0.9), 1.0),
        'r' => (("R", 0.9), 1.0),
        '0'..='9' => (("Eh", 1.0), 4.0),
        ',' | ';' | '-' => return (1, None, 3.0),
        '.' | '!' | '?' | ':' => return (1, None, 5.0),
        ' ' => return (1, None, 0.4),
        // A letter outside English still opens the mouth.
        c if c.is_alphabetic() => (("Eh", 1.0), 1.2),
        _ => return (1, None, 0.2),
    };
    (taken, Some(shape), len)
}

impl MouthTrack {
    /// The mouth for `text` with no sound, said within `seconds`.
    pub fn silent(text: &str, seconds: f32) -> Self {
        // Faster for a long line on a short clock, never slower than talking.
        Self::paced(text, |letters| LETTER.min((seconds - TAIL).max(0.0) / letters))
    }

    /// The mouth for `text` in a sound `seconds` long, `loudness` its evenly spaced
    /// loudness from 0 to 1. The words go over the sound's voiced parts alone: its pauses
    /// stand for the commas and full stops.
    pub fn voiced(text: &str, seconds: f32, loudness: &[f32]) -> Self {
        let seconds = seconds.max(0.0);
        let step = seconds / loudness.len().max(1) as f32;
        let mut spoken = vec![0.0];
        for k in 0..loudness.len() {
            let on = loud(loudness, (k as f32 + 0.5) * step, seconds) > VOICE;
            spoken.push(spoken[k] + if on { step } else { 0.0 });
        }
        let all = spoken[loudness.len()];
        if all <= 0.0 {
            return Self::default();
        }
        // The moment by which `voice` seconds of the voice have gone by.
        let moment = |voice: f32| {
            let k = spoken.partition_point(|&s| s < voice).clamp(1, loudness.len());
            let part = (voice - spoken[k - 1]) / (spoken[k] - spoken[k - 1]).max(1e-6);
            (k as f32 - 1.0 + part.clamp(0.0, 1.0)) * step
        };
        let text: String = text.chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
        let mut track = Self::paced(&text, |letters| all / letters);
        for s in &mut track.0 {
            let half = s.len / 2.0;
            // A letter on a pause's edge stays on its own side of it.
            let middle = moment(s.middle);
            s.len = (moment(s.middle + half) - moment(s.middle - half)).clamp(0.0, s.len);
            s.middle = middle;
        }
        track
    }

    /// `pace`: the seconds one letter takes, from how many letters long the line is.
    fn paced(text: &str, pace: impl Fn(f32) -> f32) -> Self {
        let letters: Vec<char> = text.to_lowercase().chars().collect();
        let mut sounds = Vec::new();
        let (mut i, mut at) = (0, 0.0);
        while i < letters.len() {
            let word_end = i > 0 && letters[i - 1].is_alphabetic() && !letters.get(i + 1).is_some_and(|c| c.is_alphabetic());
            let (taken, shape, len) = sound(&letters[i..], word_end);
            let shape = shape.and_then(|(name, x)| Some((channel(name)?, x)));
            sounds.push(Sound { middle: at + len / 2.0, len, shape });
            at += len;
            i += taken;
        }
        let pace = if at > 0.0 { pace(at) } else { 0.0 };
        for s in &mut sounds {
            s.middle *= pace;
            s.len *= pace;
        }
        Self(sounds)
    }

    /// The mouth `t` seconds into the line.
    pub fn at(&self, t: f32) -> Mouth {
        let mut mouth = [0.0; PHONEMES];
        let mut all = 0.0;
        for s in &self.0 {
            let off = (t - s.middle).abs() / (BLEND + s.len / 2.0);
            if off >= 1.0 {
                continue;
            }
            let share = s.len * (0.5 + 0.5 * (off * std::f32::consts::PI).cos());
            all += share;
            if let Some((shape, x)) = s.shape {
                mouth[shape] += x * share;
            }
        }
        // The line's two ends ease in and out: past them there is little to share.
        let all = all.max(LETTER / 2.0);
        for x in &mut mouth {
            *x = (*x / all).clamp(0.0, 1.0);
        }
        mouth
    }
}

/// How loud a sound `seconds` long is around `t`.
fn loud(loudness: &[f32], t: f32, seconds: f32) -> f32 {
    let at = |t: f32| (t / seconds.max(1e-6) * loudness.len() as f32).max(0.0) as usize;
    let last = loudness.len().saturating_sub(1);
    loudness.get(at(t - NEAR).min(last)..=at(t + NEAR).min(last)).unwrap_or(&[]).iter().copied().fold(0.0, f32::max)
}

/// How far a sound `seconds` long opens the mouth at `t`, 0 to 1.
pub fn opening(loudness: &[f32], t: f32, seconds: f32) -> f32 {
    (loud(loudness, t, seconds) / FULL_VOICE).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(m: &Mouth) -> f32 {
        m.iter().sum()
    }

    #[test]
    fn every_shape_named_here_is_a_lip_channel() {
        for text in ["th", "sh", "ph", "oo", "ow", "ee", "ay", "a", "e", "i", "o", "u", "b", "f", "w", "k", "d", "j", "n", "r", "7", "é"] {
            let letters: Vec<char> = text.chars().collect();
            let (_, shape, _) = sound(&letters, false);
            let slot = channel(shape.expect(text).0).expect(text);
            assert!(slot < PHONEMES, "{text}");
        }
    }

    #[test]
    fn lips_close_on_a_b_and_the_mouth_rests_at_a_full_stop() {
        let bmp = channel("BMP").unwrap();
        let track = MouthTrack::silent("aba. a", 5.0);
        let b = track.0[1].middle;
        assert!(track.at(b)[bmp] > track.at(b - 0.15)[bmp] + 0.15);
        assert!(total(&track.at(track.0[3].middle)) < 0.05);
        assert!(total(&track.at(b)) > 0.4);
    }

    #[test]
    fn the_mouth_moves_smoothly_and_is_closed_when_the_line_ends() {
        let text = "Those things are pretty solid. It's the internals you've got to worry about.";
        for seconds in [2.0, 5.5, 14.0] {
            let track = MouthTrack::silent(text, seconds);
            let mut before = track.at(0.0);
            for k in 1..(seconds * 60.0) as usize {
                let now = track.at(k as f32 / 60.0);
                if seconds > 5.0 {
                    let step = now.iter().zip(&before).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                    assert!(step < 0.45, "{seconds} s: a jump of {step} at frame {k}");
                }
                before = now;
            }
            assert!(total(&track.at(seconds)) < 0.02);
        }
        assert_eq!(total(&MouthTrack::silent("", 3.0).at(1.0)), 0.0);
        assert_eq!(total(&MouthTrack::silent("Hey", 0.0).at(1.0)), 0.0);
    }

    #[test]
    fn a_spoken_line_opens_as_far_as_the_games_own_and_waits_in_a_pause() {
        // Two seconds of voice, one of silence, two of voice.
        let loudness: Vec<f32> = (0..150).map(|k| if (60..90).contains(&k) { 0.0 } else { 0.3 }).collect();
        let track = MouthTrack::voiced("A crashed one, huh? Those things are pretty solid.", 5.0, &loudness);
        let mut most = Vec::new();
        for k in 0..150 {
            let t = (k as f32 + 0.5) / 30.0;
            let m = track.at(t);
            assert!(total(&m) <= 1.01, "{t}");
            if (2.2..2.8).contains(&t) {
                assert!(total(&m) * opening(&loudness, t, 5.0) < 0.01, "{t}");
            } else if (0.2..1.8).contains(&t) || (3.2..4.8).contains(&t) {
                most.push(m.iter().copied().fold(0.0, f32::max));
            }
        }
        most.sort_by(f32::total_cmp);
        assert!(most[most.len() / 2] > 0.45, "{}", most[most.len() / 2]);
        assert!(most[most.len() * 9 / 10] > 0.75);
        // Nothing to hear, nothing to say.
        assert_eq!(total(&MouthTrack::voiced("Hello", 2.0, &[0.0; 60]).at(1.0)), 0.0);
        assert_eq!(total(&MouthTrack::voiced("Hello", 0.0, &[1.0]).at(0.0)), 0.0);
        assert_eq!(opening(&[], 1.0, 2.0), 0.0);
    }
}
