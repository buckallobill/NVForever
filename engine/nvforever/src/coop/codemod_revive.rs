//! What a co-op revive tells code mods (Code Mods 0.4 `coop-revive-v04` and its four
//! events, #9740) [design: docs/design/code-mods-0.4.md §11b].
//!
//! The revive is the engine's (`coop.rs`, `revive.rs`); nothing here changes it.
//!
//! - **Down and up.** Each frame the other players that are down ([`super::Peer::down`])
//!   are compared with the frame before: one newly down is `player-downed`, one no
//!   longer down (or gone) `player-up`. The list as it is now is handed to the
//!   registry bridge for `coop-revive-v04.downed-peers`.
//! - **A revive.** `coop.rs` queues `revive-given` on the reviver's game when the
//!   downed player's game answers that it is getting up, and `revived` on the
//!   revived player's game as it gets up ([`ReviveNews::queued`]).
//! - **Unused, it costs nothing to the game.** The host delivers an event only to a
//!   mod that subscribed to its kind; with none, [`pump`] compares two short sets and
//!   empties the queue.

use super::Coop;
use bevy::prelude::*;
use nvf_play::codemods::host_api::phase2c::CoopReviveEvent;
use nvf_play::codemod_p2c::Phase2cBridge;
use std::collections::BTreeSet;

/// The revive events not sent to the code mods yet, and who was down last frame.
#[derive(Default)]
pub(super) struct ReviveNews {
    pub queued: Vec<CoopReviveEvent>,
    down: BTreeSet<u8>,
}

/// The events for a change of who is down, from `before` to `now`: the ups first, then
/// the downs, each in peer order.
pub(super) fn down_changes(before: &BTreeSet<u8>, now: &BTreeSet<u8>) -> Vec<CoopReviveEvent> {
    let ups = before.difference(now).map(|&p| CoopReviveEvent::PlayerUp { peer_id: u32::from(p) });
    let downs = now.difference(before).map(|&p| CoopReviveEvent::PlayerDowned { peer_id: u32::from(p) });
    ups.chain(downs).collect()
}

pub(super) fn pump(
    mut coop: ResMut<Coop>,
    p2c: Option<Res<Phase2cBridge>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
) {
    let now: BTreeSet<u8> = coop.peers.iter().filter(|(_, p)| p.down).map(|(&id, _)| id).collect();
    let mut events = Vec::new();
    // Told again each frame while someone is down: a load in between empties the bridge.
    if let Some(p2c) = p2c.as_deref().filter(|_| !now.is_empty() || now != coop.revive_news.down) {
        p2c.set_coop_downed_peers(now.iter().map(|&p| u32::from(p)).collect());
    }
    if now != coop.revive_news.down {
        events = down_changes(&coop.revive_news.down, &now);
        coop.bypass_change_detection().revive_news.down = now;
    }
    if coop.revive_news.queued.is_empty() && events.is_empty() {
        return;
    }
    events.append(&mut coop.bypass_change_detection().revive_news.queued);
    let (Some(script), Some(sim)) = (script.as_deref_mut(), sim.as_deref_mut()) else { return };
    let Some(rt) = script.rt.as_mut() else { return };
    for event in events {
        nvf_play::codemods::dispatch_coop_revive_event(rt, sim, event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_went_down_and_who_got_up() {
        let set = |ids: &[u8]| ids.iter().copied().collect::<BTreeSet<u8>>();
        assert!(down_changes(&set(&[1]), &set(&[1])).is_empty());
        assert_eq!(down_changes(&set(&[]), &set(&[2])), vec![CoopReviveEvent::PlayerDowned { peer_id: 2 }]);
        // One got up (or left) while another went down: the up first.
        assert_eq!(
            down_changes(&set(&[1, 3]), &set(&[2, 3])),
            vec![CoopReviveEvent::PlayerUp { peer_id: 1 }, CoopReviveEvent::PlayerDowned { peer_id: 2 }]
        );
    }
}
