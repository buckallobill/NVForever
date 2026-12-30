//! Proximity voice on the co-op session (`nvf_coop::voice`, docs/design/coop-voice.md,
//! "Lane"): the audio half's encoded frames out (`nvf_play::coop_voice::VoiceOut`), the
//! other players' frames in (`VoiceIn`). This is the bridge between the two crates.
//!
//! - [`pump`], each frame: every [`VoiceOut`] the audio half wrote goes out on the voice
//!   lane (a guest's to the host, the host's to every guest). Outside a session
//!   both directions are dropped, so single player is unchanged.
//! - A departure or restart discards that player's earlier frames in the batch.
//!   The host relays surviving guest frames once, after the guard has checked
//!   the sender's own id, size and rate. Each surviving frame becomes a [`VoiceIn`].

use super::Coop;
use bevy::prelude::*;
use nvf_coop::voice::VoiceFrame;
use nvf_play::coop_voice::{VoiceIn, VoiceOut};

/// Discard frames earlier in this batch, then reset the audio half before it
/// accepts any frames from the new run. A restart keeps the same player's mute.
pub(super) fn reset_for(event: &nvf_coop::net::Event, heard: &mut Vec<VoiceFrame>) -> Option<nvf_coop_voice::VoiceReset> {
    use nvf_coop::net::Event;
    let (player, left) = match event {
        Event::Left(id) => (*id, true),
        Event::Restarted { id } => (*id, false),
        Event::HostRestarting | Event::HostNewRun => (0, false),
        _ => return None,
    };
    heard.retain(|f| f.player != player);
    Some(nvf_coop_voice::VoiceReset { player, left })
}

/// The audio half's frames out, the lane's frames in (module notes).
pub(super) fn pump(mut coop: ResMut<Coop>, mut out: MessageReader<VoiceOut>, mut inn: MessageWriter<VoiceIn>) {
    let heard = std::mem::take(&mut coop.voice_heard);
    let Some(link) = coop.link.as_ref() else {
        out.clear();
        return;
    };
    for o in out.read() {
        // Over the size: not sent (the lane's rule).
        link.send_voice(o.data.clone());
    }
    let host = !heard.is_empty() && link.is_host();
    for f in heard {
        if host {
            link.relay_voice(f.player, f.clone());
        }
        inn.write(VoiceIn { player: f.player, seq: f.seq, data: f.data });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_coop::net::Event;

    #[test]
    fn resets_remove_only_the_previous_runs_pending_packets() {
        for event in [Event::Left(1), Event::Restarted { id: 1 }, Event::HostNewRun, Event::HostRestarting] {
            let frame = |player| VoiceFrame { player, seq: 8, data: vec![1] };
            let mut heard = vec![frame(0), frame(1)];
            let reset = reset_for(&event, &mut heard).unwrap();
            let host = matches!(event, Event::HostNewRun | Event::HostRestarting);
            assert_eq!(reset.player, u8::from(!host));
            assert_eq!(reset.left, matches!(event, Event::Left(_)));
            assert_eq!(heard, vec![frame(u8::from(host))]);
        }
    }
}
