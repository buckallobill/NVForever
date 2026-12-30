//! Where the player-facing roll generators start (#10923).
//!
//! V.A.T.S.' hits, criticals and dismemberment came from generators started with a constant,
//! so every launch dealt every player the same rolls, and the hits' list opens with misses.
//! A game now starts them from the clock [design].
//!
//! `NVF_PLAY_FIXED_ROLLS=1` starts them from the constants instead, so a run with the same
//! inputs repeats: the smoke runner sets it for every game it starts (`runner.game_env`).
//! It is no `NVF_PLAY_TEST_…` aid, as it drives nothing by itself.

use fnv_combat::rng::SplitMix;

/// The generator of the rolls whose fixed seed is `constant`: at the clock's seed in a
/// normal game, at the constant itself with the rolls fixed and in unit tests.
pub fn generator(constant: u64) -> SplitMix {
    static FIXED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let fixed = *FIXED.get_or_init(|| cfg!(any(test, feature = "test-support")) || is_on(std::env::var("NVF_PLAY_FIXED_ROLLS").ok().as_deref()));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64);
    started(constant, (!fixed).then_some(now))
}

fn is_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| !matches!(v.trim(), "" | "0"))
}

/// `now` is mixed with the constant, so two generators started together differ.
fn started(constant: u64, now: Option<u64>) -> SplitMix {
    SplitMix(now.map_or(constant, |t| t ^ constant))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rolls(mut g: SplitMix) -> Vec<f32> {
        (0..8).map(|_| g.next_f32()).collect()
    }

    #[test]
    fn two_launches_do_not_roll_the_same() {
        let (a, b) = (rolls(started(0x7A75_4D0D, Some(1_000_000))), rolls(started(0x7A75_4D0D, Some(1_000_100))));
        assert!(a.iter().zip(&b).all(|(x, y)| x != y), "{a:?} {b:?}");
        assert_ne!(a, rolls(started(0xC817_5475, Some(1_000_000))), "nor do two generators of one launch");
    }

    #[test]
    fn fixed_rolls_repeat_from_the_constant() {
        assert_eq!(started(0x7A75_4D0D, None), SplitMix(0x7A75_4D0D));
        assert_eq!(generator(0xD15E), SplitMix(0xD15E), "a unit test's rolls are fixed");
        assert!(is_on(Some("1")));
        assert!(!is_on(Some("0")) && !is_on(Some(" ")) && !is_on(None));
    }
}
