//! The Tweaks tab's Casino Speed: how fast blackjack, roulette and the slots play out
//! (cards, wheel, reels and the pauses between them). Only the presentation's timing is
//! scaled; the games' outcomes and the numbers peers agree on are not. Each player's own
//! setting drives only their own screen, so nothing of it goes over the wire.

use crate::sfx::RatedSound;
use crate::ui_sounds::{UiEvent, UiMenu, UiSound, UiSoundRated};
use fnv_sim::FormId;

/// How much faster than the original's pace the casino games run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CasinoSpeed {
    #[default]
    X1,
    X1_5,
    X2,
    X3,
}

impl CasinoSpeed {
    /// The choices, slowest first (the settings row lists them in this order).
    pub const ALL: [CasinoSpeed; 4] = [CasinoSpeed::X1, CasinoSpeed::X1_5, CasinoSpeed::X2, CasinoSpeed::X3];

    /// The choice's name as the settings row and `NVForever.ini` have it.
    pub fn name(self) -> &'static str {
        match self {
            CasinoSpeed::X1 => "1x",
            CasinoSpeed::X1_5 => "1.5x",
            CasinoSpeed::X2 => "2x",
            CasinoSpeed::X3 => "3x",
        }
    }

    /// How many times faster than the original: 1, 1.5, 2 or 3.
    pub fn factor(self) -> f32 {
        match self {
            CasinoSpeed::X1 => 1.0,
            CasinoSpeed::X1_5 => 1.5,
            CasinoSpeed::X2 => 2.0,
            CasinoSpeed::X3 => 3.0,
        }
    }

    /// A duration of the original's pace as it takes at this speed, seconds.
    pub fn scale(self, seconds: f32) -> f32 {
        seconds / self.factor()
    }

    /// Seconds of the original's pace that have passed in `elapsed` real seconds (the
    /// clock the animations are played by).
    pub fn clock(self, elapsed: f32) -> f32 {
        elapsed * self.factor()
    }

    /// A casino game's SOUN as it plays at this speed: at the listener, its playback rate
    /// this speed's factor (2x speed plays it twice as fast and an octave up, as a sped-up
    /// recording does). It starts at the event's scaled time, so it also ends with the
    /// scaled animation. At 1x the rate is 1 and it sounds as before.
    pub fn sound(self, sound: FormId) -> RatedSound {
        RatedSound { sound, at: None, rate: self.factor() }
    }

    /// A menu event's sound ([`UiSound`]) at this speed, as [`CasinoSpeed::sound`].
    pub fn ui_sound(self, menu: UiMenu, event: UiEvent) -> UiSoundRated {
        UiSoundRated { sound: UiSound { menu, event }, rate: self.factor() }
    }

    /// The choice at `i` in [`CasinoSpeed::ALL`] (the last when beyond it).
    pub fn from_index(i: usize) -> CasinoSpeed {
        Self::ALL[i.min(Self::ALL.len() - 1)]
    }

    /// The choice named `name` ("1x", "1.5x", "2x" or "3x").
    pub fn parse(name: &str) -> Option<CasinoSpeed> {
        Self::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_the_original_pace_and_each_choice_scales_durations() {
        assert_eq!(CasinoSpeed::default(), CasinoSpeed::X1);
        assert_eq!(CasinoSpeed::default().scale(9.5), 9.5);
        assert_eq!(CasinoSpeed::default().clock(2.5), 2.5);
        assert_eq!(CasinoSpeed::X1_5.scale(3.0), 2.0);
        assert_eq!(CasinoSpeed::X2.scale(3.0), 1.5);
        assert_eq!(CasinoSpeed::X3.scale(3.0), 1.0);
        for s in CasinoSpeed::ALL {
            // What the clock counts in the scaled duration is the original's duration.
            assert!((s.clock(s.scale(4.0)) - 4.0).abs() < 1e-5, "{s:?}");
        }
    }

    #[test]
    fn the_choices_parse_by_name_and_by_index() {
        for (i, s) in CasinoSpeed::ALL.into_iter().enumerate() {
            assert_eq!(CasinoSpeed::parse(s.name()), Some(s));
            assert_eq!(CasinoSpeed::from_index(i), s);
        }
        assert_eq!(CasinoSpeed::parse(" 1.5X "), Some(CasinoSpeed::X1_5));
        assert_eq!(CasinoSpeed::parse("4x"), None);
        assert_eq!(CasinoSpeed::from_index(99), CasinoSpeed::X3);
    }

    #[test]
    fn every_casino_sound_plays_at_the_speeds_rate() {
        for s in CasinoSpeed::ALL {
            let r = s.sound(FormId(0x1234));
            assert_eq!((r.sound, r.at, r.rate), (FormId(0x1234), None, s.factor()), "{s:?}");
            let u = s.ui_sound(UiMenu::Blackjack, UiEvent::CardDealt);
            assert_eq!((u.sound, u.rate), (UiSound { menu: UiMenu::Blackjack, event: UiEvent::CardDealt }, s.factor()), "{s:?}");
        }
        // At the original's pace a sound plays as the record has it.
        assert_eq!(CasinoSpeed::default().sound(FormId(1)).rate, 1.0);
    }
}
