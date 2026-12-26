//! The words of a save on the pause menu's Load and Save pages (`crate::pause`), in the
//! language chosen for NVForever's own words (`fnv_util::words`, #6511) [design].
//!
//! A save's name (its file's: "Save 3", "autosave"), its place and the character's name are
//! what the file holds and are shown as they are in every language: a name names a file.

use fnv_save::{SaveHeader, SaveKind};
use fnv_util::words::{tr, trf};

/// How the save was made, in English for the log.
pub fn kind_logged(k: SaveKind) -> &'static str {
    match k {
        SaveKind::Manual => "manual",
        SaveKind::Quick => "quick",
        SaveKind::Auto => "auto",
        SaveKind::System => "system",
    }
}

/// How the save was made, as the pages show it.
pub fn kind(k: SaveKind) -> &'static str {
    tr(kind_logged(k))
}

/// Play time as hours and minutes.
pub fn play_time(seconds: f64) -> String {
    let m = (seconds.max(0.0) / 60.0) as u64;
    if m < 60 {
        trf("{m} min", &[("m", &m)])
    } else {
        trf("{h} h {m} min", &[("h", &(m / 60)), ("m", &format!("{:02}", m % 60))])
    }
}

/// How long ago a save was made (real time).
pub fn saved_ago(saved_unix: u64, now_unix: u64) -> String {
    let s = now_unix.saturating_sub(saved_unix);
    match s {
        0..60 => tr("just now").into(),
        60..3600 => trf("{n} min ago", &[("n", &(s / 60))]),
        3600..86400 => trf("{n} h ago", &[("n", &(s / 3600))]),
        _ => trf("{n} days ago", &[("n", &(s / 86400))]),
    }
}

/// The four lines beside the chosen save's picture: who and what level, where and when in the
/// game, the time played, and the save's name with when and how it was made.
pub fn details(name: &str, h: &SaveHeader, now_unix: u64) -> [String; 4] {
    let place = if h.location.is_empty() { tr("Unknown place") } else { &h.location };
    [
        trf("{name}, level {level}", &[("name", &h.player_name), ("level", &h.level)]),
        format!("{place}, {}", crate::save::game_date(h)),
        trf("Played {time}", &[("time", &play_time(h.play_seconds))]),
        format!("{name}: {}", trf("saved {ago} ({kind})", &[("ago", &saved_ago(h.saved_unix, now_unix)), ("kind", &kind(h.kind))])),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_load_page_says_times_plainly() {
        assert_eq!(play_time(59.0), "0 min");
        assert_eq!(play_time(3.0 * 3600.0 + 7.0 * 60.0), "3 h 07 min");
        assert_eq!(saved_ago(1000, 1030), "just now");
        assert_eq!(saved_ago(1000, 1000 + 5 * 60), "5 min ago");
        assert_eq!(saved_ago(1000, 1000 + 2 * 86400), "2 days ago");
        assert_eq!(saved_ago(2000, 1000), "just now");
    }

    #[test]
    fn the_details_read_in_english_as_before() {
        let mut h = SaveHeader::new(SaveKind::Quick);
        (h.player_name, h.level, h.play_seconds, h.saved_unix) = ("Courier".into(), 7, 65.0 * 60.0, 1000);
        let lines = details("quicksave", &h, 1000 + 7200);
        assert_eq!(lines[0], "Courier, level 7");
        assert!(lines[1].starts_with("Unknown place, "), "{lines:?}");
        assert_eq!(lines[2..], ["Played 1 h 05 min", "quicksave: saved 2 h ago (quick)"]);
    }
}
