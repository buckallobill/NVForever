//! The mouth of an actor saying a code mod's line: mouth shapes read off the line's own
//! letters. With a sound file they are spread over the sound and go as far as it is loud;
//! without one they keep talking speed.
//!
//! English spelling is a rough guide to its sounds, and that is enough here: lips close
//! on b, m and p, teeth meet the lip on f and v, vowels open, and the mouth rests at a
//! comma or a full stop. Shapes run into each other over [`BLEND`] [design].

use fnv_voice::lip::{channel, PHONEMES};

/// Weights of the sixteen mouth shapes, in the order of a `.lip` file's channels.
pub type Mouth = [f32; PHONEMES];

/// Seconds a sound reaches into its neighbours on each side [design].
const BLEND: f32 = 0.09;
/// The most seconds a plain letter takes: ordinary talking speed [design].
const LETTER: f32 = 0.065;
/// Seconds at the end of a line with the mouth closed [design].
const TAIL: f32 = 0.35;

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
        ('t', 'h') => return (2, Some(("Th", 0.6)), 1.4),
        ('s', 'h') | ('c', 'h') => return (2, Some(("ChJSh", 0.6)), 1.6),
        ('p', 'h') => return (2, Some(("FV", 0.7)), 1.4),
        ('o', 'o') | ('o', 'u') | ('e', 'w') => return (2, Some(("OohQ", 0.7)), 2.0),
        ('o', 'w') | ('a', 'u') | ('a', 'w') => return (2, Some(("Oh", 0.7)), 2.0),
        ('e', 'e') | ('e', 'a') => return (2, Some(("Ee", 0.65)), 2.0),
        ('a', 'i') | ('a', 'y') | ('e', 'y') => return (2, Some(("Eh", 0.65)), 2.0),
        _ => {}
    }
    // A doubled letter is one sound.
    let taken = if pair.0 == pair.1 && pair.0.is_alphabetic() { 2 } else { 1 };
    let (shape, len) = match pair.0 {
        'e' if word_end => return (1, None, 0.3),
        'h' => return (1, None, 0.6),
        'a' => (("Aah", 0.7), 1.5),
        'e' => (("Eh", 0.55), 1.3),
        'i' | 'y' => (("I", 0.55), 1.3),
        'o' => (("Oh", 0.65), 1.5),
        'u' => (("OohQ", 0.5), 1.3),
        'b' | 'm' | 'p' => (("BMP", 0.85), 1.2),
        'f' | 'v' => (("FV", 0.75), 1.2),
        'w' | 'q' => (("W", 0.7), 1.2),
        'c' | 'g' | 'k' | 'x' => (("K", 0.45), 1.0),
        'd' | 's' | 't' | 'z' => (("DST", 0.5), 1.0),
        'j' => (("ChJSh", 0.6), 1.2),
        'l' | 'n' => (("N", 0.45), 1.0),
        'r' => (("R", 0.5), 1.0),
        '0'..='9' => (("Eh", 0.55), 4.0),
        ',' | ';' | '-' => return (1, None, 3.0),
        '.' | '!' | '?' | ':' => return (1, None, 5.0),
        ' ' => return (1, None, 0.4),
        // A letter outside English still opens the mouth.
        c if c.is_alphabetic() => (("Eh", 0.5), 1.2),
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

    /// The mouth for `text` in a sound `seconds` long.
    pub fn voiced(text: &str, seconds: f32) -> Self {
        Self::paced(text, |letters| seconds.max(0.0) / letters)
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
        let all = all.max(LETTER);
        for x in &mut mouth {
            *x = (*x / all).clamp(0.0, 1.0);
        }
        mouth
    }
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
                    assert!(step < 0.2, "{seconds} s: a jump of {step} at frame {k}");
                }
                before = now;
            }
            assert!(total(&track.at(seconds)) < 0.02);
        }
        assert_eq!(total(&MouthTrack::silent("", 3.0).at(1.0)), 0.0);
        assert_eq!(total(&MouthTrack::silent("Hey", 0.0).at(1.0)), 0.0);
        // Over a sound the words last as long as it does.
        assert!(total(&MouthTrack::voiced("Hello there", 9.0).at(8.0)) > 0.1);
    }
}
