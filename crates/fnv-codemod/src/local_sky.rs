//! [design] Session-local sky hour override and solo clock hold for code mods.
use crate::modifiers::OwnerScope;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalSkyRequest {
    pub hour: f32,
    pub hold_clock: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetPayload {
    hour: f32,
    #[serde(default)]
    hold_clock: bool,
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    seq: u64,
    request: LocalSkyRequest,
}

#[derive(Default)]
struct State {
    next_seq: u64,
    entries: BTreeMap<OwnerScope, Entry>,
}

#[derive(Default)]
pub(crate) struct Pending {
    change: Option<Option<LocalSkyRequest>>,
}

#[derive(Default)]
struct Inner {
    state: Mutex<State>,
    has_request: AtomicBool,
    holding_clock: AtomicBool,
}

#[derive(Clone, Default)]
pub struct LocalSky(Arc<Inner>);

impl LocalSky {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sync_flags(&self, state: &State) {
        self.0
            .has_request
            .store(!state.entries.is_empty(), Ordering::Release);
        self.0.holding_clock.store(
            state.entries.values().any(|e| e.request.hold_clock),
            Ordering::Release,
        );
    }

    /// Winning active request (last owner that set), or `None` when idle.
    pub fn active(&self) -> Option<LocalSkyRequest> {
        if !self.0.has_request.load(Ordering::Acquire) {
            return None;
        }
        self.state()
            .entries
            .values()
            .max_by_key(|e| e.seq)
            .map(|e| e.request)
    }

    /// Whether any active request asks to hold the game clock.
    pub fn holds_clock(&self) -> bool {
        self.0.holding_clock.load(Ordering::Acquire)
    }

    /// Hold the game clock only while a request asks and no other co-op player is in play.
    pub fn holds_clock_with(&self, others_in_play: bool) -> bool {
        !others_in_play && self.holds_clock()
    }

    pub(crate) fn retire(&self, owner: &OwnerScope) {
        if !self.0.has_request.load(Ordering::Acquire) {
            return;
        }
        let mut state = self.state();
        if state.entries.remove(owner).is_some() {
            self.sync_flags(&state);
        }
    }

    pub(crate) fn commit(&self, owner: &OwnerScope, pending: Pending) {
        let Some(change) = pending.change else {
            return;
        };
        let mut state = self.state();
        match change {
            Some(request) => {
                let unchanged = state
                    .entries
                    .get(owner)
                    .is_some_and(|e| e.request == request && e.seq == state.next_seq);
                if !unchanged {
                    state.next_seq = state.next_seq.saturating_add(1);
                    let seq = state.next_seq;
                    state.entries.insert(owner.clone(), Entry { seq, request });
                    self.sync_flags(&state);
                }
            }
            None => {
                if state.entries.remove(owner).is_some() {
                    self.sync_flags(&state);
                }
            }
        }
    }

    pub(crate) fn request(
        &self,
        pending: &mut Pending,
        op: &str,
        bytes: &[u8],
    ) -> Result<Vec<u8>, &'static str> {
        let invalid = "invalid local sky request";
        match op {
            "available" if bytes.is_empty() => {}
            "set" => {
                let p = serde_json::from_slice::<SetPayload>(bytes).map_err(|_| invalid)?;
                if !p.hour.is_finite() || !(0.0..24.0).contains(&p.hour) {
                    return Err(invalid);
                }
                let hour = if p.hour == 0.0 { 0.0 } else { p.hour };
                pending.change = Some(Some(LocalSkyRequest {
                    hour,
                    hold_clock: p.hold_clock,
                }));
            }
            "clear" if bytes.is_empty() => {
                pending.change = Some(None);
            }
            _ => return Err(invalid),
        }
        Ok(b"ok".to_vec())
    }
}
