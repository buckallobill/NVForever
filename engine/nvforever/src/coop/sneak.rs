//! A guest's sneak word and sneak attacks follow the host's detection of that guest
//! (#8176; docs/design/detection.md §12).
//!
//! A guest's game turns its actors' AI off (the host runs the world, [`super::follow_npcs`]),
//! and an actor whose AI is off detects no one (`crate::detection`), so a guest measured
//! nothing: every sneak was HIDDEN, a foe fighting it included, and every crouched hit was a
//! sneak critical [observed: player report R-XBCEVNCY, #8176]. The host measures each
//! guest's stand-in (its actor, [`super::stand_ins`]) as it measures its own player:
//! - **The host** ([`share_sneak`]): every [`nvf_coop::sneak::EVERY`], for each guest
//!   with a stand-in, what its actors know of it (`Game::sneak_seen`: the first fighting
//!   it, the first searching for it, those with it Detected) goes to that guest alone on
//!   the optional sneak lane (`Link::send_sneak`, feature 8176).
//! - **The guest** ([`follow_sneak`]): the newest view heard within [`STALE`] is its
//!   `Game::coop_sneak`, which its sneak word (`nvf_play::hud::sneak_why`) and its sneak
//!   attacks (`Game::sees_player_for_sneak_attack`) read; with none (not heard yet, the
//!   host lost, a host without the lane) the guest's own rule: the host's actors hostile to
//!   the players count as searching for it and seeing it (`Game::player_sneak_seen`)
//!   [design].
//!
//! Log: `detection: the player is <WORD> (the host's word: ...)` on the guest when its word
//! changes, as the host's own `detection: the player is` line; on the host,
//! `co-op: player <n> is <WORD> to the host's actors (...)` when a guest's word changes.

use super::*;
use fnv_game::coop_sneak::SneakSeen;
use nvf_coop::sneak::SneakView;
use nvf_play::hud::Sneak;

/// A view older than this is not trusted: the guest goes by its own rule ([design]: three
/// lost views in a row at [`nvf_coop::sneak::EVERY`] is a host that is not there).
pub const STALE: f32 = 1.0;

/// The sneak lane's state on either side.
#[derive(Default)]
pub(crate) struct Shared {
    /// A guest's: the newest view from the host, and when it came (seconds of `Time`).
    pub(crate) heard: Option<(SneakView, f32)>,
    /// A guest's: the word last logged.
    told: Option<Sneak>,
    /// The host's: when the views last went (seconds of `Time`).
    sent_at: f32,
    /// The host's: each guest's word last logged.
    words: BTreeMap<u8, Sneak>,
}

/// The view of what `seen` says, for the wire (references; 0: none).
pub(crate) fn view_of(seen: &SneakSeen) -> SneakView {
    SneakView { seq: 0, fighting: seen.fighting.map_or(0, |f| f.0), searching: seen.searching.map_or(0, |f| f.0), detected_by: seen.detected_by.iter().map(|f| f.0).collect() }
}

/// What a view from the host says, for this game ([`fnv_game::Game::coop_sneak`]).
pub(crate) fn seen_of(view: &SneakView) -> SneakSeen {
    let some = |r: u32| (r != 0).then_some(FormId(r));
    SneakSeen { fighting: some(view.fighting), searching: some(view.searching), detected_by: view.detected_by.iter().copied().filter(|&r| r != 0).map(FormId).collect() }
}

/// The sneak word `seen` gives.
pub(crate) fn word_of(seen: &SneakSeen) -> Sneak {
    seen.state().0.into()
}

/// What a guest's game goes by now: the newest view heard within [`STALE`] of `now`
/// while the host is heard, else none.
pub(crate) fn current(heard: Option<&(SneakView, f32)>, now: f32, host_lost: bool) -> Option<SneakSeen> {
    heard.filter(|(_, at)| !host_lost && now - at <= STALE).map(|(v, _)| seen_of(v))
}

/// The host: each guest's view, every [`nvf_coop::sneak::EVERY`] (module notes).
pub(crate) fn share_sneak(time: Res<Time>, mut coop: ResMut<Coop>, script: Option<Res<nvf_play::script::ScriptState>>) {
    let now = time.elapsed_secs();
    let coop = &mut *coop;
    if !coop.is_host() || now - coop.sneak.sent_at < nvf_coop::sneak::EVERY.as_secs_f32() {
        return;
    }
    let (Some(link), Some(g)) = (coop.link.as_ref(), script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game)) else { return };
    coop.sneak.sent_at = now;
    coop.sneak.words.retain(|id, _| coop.peers.contains_key(id));
    for (&id, peer) in &coop.peers {
        let Some(actor) = peer.actor.filter(|&a| g.is_coop_actor(a)) else { continue };
        let seen = g.sneak_seen(actor);
        let word = word_of(&seen);
        if coop.sneak.words.insert(id, word) != Some(word) {
            info!("co-op: player {} is {} to the host's actors ({})", id + 1, word.word(), why(g, &seen));
        }
        link.send_sneak(id, view_of(&seen));
    }
}

/// The guest: the host's view, or none, into its game (module notes).
pub(crate) fn follow_sneak(time: Res<Time>, mut coop: ResMut<Coop>, mut script: Option<ResMut<nvf_play::script::ScriptState>>) {
    let now = time.elapsed_secs();
    let coop = &mut *coop;
    let Some(g) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game) else { return };
    if !coop.is_guest() {
        coop.sneak.heard = None;
        coop.sneak.told = None;
        if g.coop_sneak.is_some() {
            g.coop_sneak = None;
        }
        return;
    }
    let heard = current(coop.sneak.heard.as_ref(), now, coop.host_lost);
    let host_says = heard.is_some();
    if g.coop_sneak != heard {
        g.coop_sneak = heard;
    }
    if !g.coop_guest {
        return;
    }
    let seen = g.player_sneak_seen();
    let word = word_of(&seen);
    if coop.sneak.told != Some(word) {
        coop.sneak.told = Some(word);
        let whose = if host_says { "the host's word" } else { "not heard from the host: its actors hostile to the players count" };
        info!("detection: the player is {} ({whose}: {})", word.word(), why(g, &seen));
    }
}

/// Who makes the word, for the log.
fn why(g: &fnv_game::Game, seen: &SneakSeen) -> String {
    let name = |r: FormId| format!("{} {:08X}", g.data.name(r), r.0);
    match (seen.fighting, seen.searching, seen.detected_by.first()) {
        (Some(f), _, _) => format!("{} fights it", name(f)),
        (None, Some(s), _) => format!("{} searches for it", name(s)),
        (None, None, Some(&d)) => format!("{} detected by {}", seen.detected_by.len(), name(d)),
        (None, None, None) => "no one knows of it".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_says_what_the_host_saw_and_back() {
        let seen = SneakSeen { fighting: Some(FormId(0x0010_4F0A)), searching: None, detected_by: vec![FormId(0x0010_4F0A), FormId(7)] };
        let view = view_of(&seen);
        assert_eq!((view.fighting, view.searching), (0x0010_4F0A, 0));
        assert_eq!(seen_of(&view), seen);
        assert_eq!(word_of(&seen), Sneak::Danger);
        assert_eq!(word_of(&SneakSeen { searching: Some(FormId(3)), detected_by: vec![FormId(3)], ..SneakSeen::default() }), Sneak::Caution);
        assert_eq!(word_of(&SneakSeen { detected_by: vec![FormId(3)], ..SneakSeen::default() }), Sneak::Detected);
        assert_eq!(word_of(&SneakSeen::default()), Sneak::Hidden);
    }

    #[test]
    fn a_guest_trusts_a_view_while_it_is_fresh_and_the_host_is_heard() {
        let view = SneakView { seq: 1, fighting: 9, searching: 0, detected_by: vec![9] };
        let heard = (view, 10.0);
        assert_eq!(current(Some(&heard), 10.5, false).and_then(|s| s.fighting), Some(FormId(9)));
        assert_eq!(current(Some(&heard), 10.0 + STALE + 0.1, false), None, "stale");
        assert_eq!(current(Some(&heard), 10.5, true), None, "the host lost");
        assert_eq!(current(None, 10.5, false), None);
    }
}
