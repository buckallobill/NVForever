//! A mod answering the local player's Activate on its own ride mesh (API 0.4
//! `vehicle-motion`: `hold-use`, `get-use`, `seat-player`). With nothing held, Activate is the
//! engine's own. Also what else a mod sets on a ride mesh's seats.

use super::*;
use fnv_codemod::phase2d::{RidePlace, RideRise, UseState, VehicleUsePrompt};

/// Seconds a press may wait unread before the engine answers it itself.
const UNREAD: f32 = 0.5;
/// Seconds a guest waits for the host's seat.
const ASKED: f32 = 2.0;
/// Seconds a seat a mod asked for waits for a ride not yet placed (its model still being read).
const COMING: f32 = 5.0;
/// The most one frame counts for, so a hitch is not taken for a mod gone quiet.
const FRAME: f32 = 0.1;

pub(super) struct HeldUse {
    pub(super) owner: OwnerScope,
    hold: bool,
    state: UseState,
    /// Since the press was last read, or since the host was asked.
    waited: f32,
    pub(super) place: Option<RidePlace>,
    /// The ride has been placed at least once.
    seen: bool,
    /// Since its seat was asked for, while it has not been.
    unplaced: f32,
}

impl HeldUse {
    fn new(owner: OwnerScope, hold: bool) -> Self {
        Self { owner, hold, state: UseState::Idle, waited: 0.0, place: None, seen: false, unplaced: 0.0 }
    }
}

impl Phase2dState {
    /// A token that is no vehicle's is a ride mesh's.
    pub(super) fn set_use_prompt(&mut self, owner: OwnerScope, token: HandleToken, prompt: VehicleUsePrompt) {
        if let Some(v) = self.vehicles.get_mut(&token) {
            if v.owner == owner {
                v.use_prompt = prompt;
            }
        } else if prompt != VehicleUsePrompt::Default {
            self.ride_prompts.insert(token, (owner, prompt));
        } else if self.ride_prompts.get(&token).is_some_and(|(o, _)| *o == owner) {
            self.ride_prompts.remove(&token);
        }
    }

    pub(super) fn set_ride_rise(&mut self, owner: OwnerScope, token: HandleToken, rise: Option<RideRise>) {
        if self.ride_rises.get(&token).is_some_and(|(o, _)| *o != owner) {
            return;
        }
        match rise {
            Some(rise) => { self.ride_rises.insert(token, (owner, rise)); }
            None => { self.ride_rises.remove(&token); }
        }
    }

    /// Drawing only, so each side keeps its own.
    pub(super) fn set_seat_motion(
        &mut self, owner: OwnerScope, token: HandleToken, way: (u8, bool),
        motion: Option<fnv_codemod::phase2d::SeatMotion>,
    ) {
        let motions = if let Some(v) = self.vehicles.get_mut(&token) {
            if v.owner != owner || usize::from(way.0) >= v.spec.seats.len() {
                return;
            }
            &mut v.seat_motions
        } else {
            let (o, motions) = self.ride_motions.entry(token)
                .or_insert_with(|| (owner.clone(), SeatMotions::default()));
            if *o != owner {
                return;
            }
            motions
        };
        let motions = Arc::make_mut(motions);
        match motion {
            Some(m) => { motions.insert(way, Arc::new(m)); }
            None => { motions.remove(&way); }
        }
    }

    pub(super) fn hold_use(&mut self, owner: OwnerScope, token: HandleToken, hold: bool) {
        if hold {
            let mut held = HeldUse::new(owner, true);
            // Holding again does not restart the wait of a seat asked for.
            if let Some(old) = self.uses.get(&token).filter(|u| u.owner == held.owner) {
                (held.seen, held.unplaced) = (old.seen, old.unplaced);
            }
            self.uses.insert(token, held);
        } else if self.uses.get(&token).is_some_and(|u| u.owner == owner) {
            self.uses.remove(&token);
        }
    }

    /// An explicit rear request must never become a guest's generic Enter.
    pub(super) fn cancel_rear_request(&mut self) {
        let Some((token, Some(1))) = self.seat_player else { return };
        self.seat_player = None;
        if let Some(held) = self.uses.get_mut(&token) {
            held.state = UseState::Refused;
        }
    }

    pub(super) fn ask_seat(&mut self, owner: OwnerScope, token: HandleToken, seat: Option<u8>) {
        let waiting = self.seat_player.is_some_and(|(t, _)| t == token);
        let held = self.uses.entry(token).or_insert_with(|| HeldUse::new(owner, false));
        if !waiting {
            held.unplaced = 0.0;
        }
        self.seat_player = Some((token, seat));
    }

    pub(super) fn read_use(&mut self, owner: &OwnerScope, token: HandleToken) -> UseState {
        let Some(held) = self.uses.get_mut(&token).filter(|u| &u.owner == owner) else {
            return UseState::Idle;
        };
        if held.state == UseState::Pressed {
            held.waited = 0.0;
        }
        held.state
    }
}

impl Phase2dBridge {
    /// What ride `token`'s mod has Activate offer on it, where not the engine's own.
    pub(crate) fn ride_prompt(&self, token: u64) -> Option<VehicleUsePrompt> {
        let token = HandleToken::new(token)?;
        self.lock().ride_prompts.get(&token).map(|(_, prompt)| prompt.clone())
    }

    /// How ride `token`'s mod has it stood up off the ground.
    pub fn ride_rise(&self, token: u64) -> Option<RideRise> {
        self.lock().ride_rises.get(&HandleToken::new(token)?).map(|(_, rise)| *rise)
    }

    /// Ways a mod has given onto (`true`) and off the seats of ride `token`.
    pub fn ride_motions(&self, token: u64) -> SeatMotions {
        HandleToken::new(token)
            .and_then(|t| self.lock().ride_motions.get(&t).map(|(_, m)| m.clone()))
            .unwrap_or_default()
    }

    pub(crate) fn uses_held(&self) -> bool {
        !self.lock().uses.is_empty()
    }

    /// Where each held ride stands this frame.
    pub(crate) fn place_uses(&self, mut place: impl FnMut(u64) -> Option<RidePlace>) {
        for (token, held) in &mut self.lock().uses {
            held.place = place(token.get());
            held.seen |= held.place.is_some();
        }
    }

    /// Activate on ride `token`: whether its mod answers it. A second press while the first
    /// waits is the engine's.
    pub(crate) fn press_use(&self, token: u64) -> bool {
        let mut st = self.lock();
        let Some(held) = HandleToken::new(token).and_then(|t| st.uses.get_mut(&t)).filter(|u| u.hold) else {
            return false;
        };
        if held.state == UseState::Pressed {
            held.state = UseState::Idle;
            return false;
        }
        (held.state, held.waited) = (UseState::Pressed, 0.0);
        true
    }

    /// One frame, with the ride the local player sits on. Returns the seat to give now: one a
    /// mod asked for, or that of a press its mod stopped reading.
    pub(crate) fn step_uses(&self, dt: f32, seated: Option<u64>) -> Option<(HandleToken, Option<u8>)> {
        let mut st = self.lock();
        // A ride asked for as it was spawned is not there yet: its seat waits for it.
        let coming = st.seat_player.is_some_and(|(token, _)| {
            st.uses.get_mut(&token).is_some_and(|u| {
                u.unplaced += dt.min(FRAME);
                !u.seen && u.unplaced < COMING
            })
        });
        // Sitting down elsewhere meanwhile ends the request: it must not seat the player after they get off.
        if coming && seated.is_some() {
            if let Some(held) = st.seat_player.take().and_then(|(token, _)| st.uses.get_mut(&token)) {
                held.state = UseState::Refused;
            }
        }
        let mut give = if coming { None } else { st.seat_player.take().filter(|(token, _)| st.uses.contains_key(token)) };
        for (&token, held) in &mut st.uses {
            if seated == Some(token.get()) {
                held.state = UseState::Seated;
                continue;
            }
            held.waited += dt.min(FRAME);
            match held.state {
                UseState::Seated => held.state = UseState::Idle,
                UseState::Pressed if seated.is_some() => held.state = UseState::Idle,
                UseState::Pressed if held.waited > UNREAD && give.is_none() => {
                    warn!("mod ride: {} left a press unanswered, mounting", held.owner.mod_id);
                    held.state = UseState::Idle;
                    give = Some((token, None));
                }
                UseState::Asked if held.waited > ASKED => held.state = UseState::Refused,
                _ => {}
            }
        }
        give
    }

    pub(crate) fn answer_use(&self, token: HandleToken, state: UseState) {
        if let Some(held) = self.lock().uses.get_mut(&token) {
            (held.state, held.waited) = (state, 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::owner;
    use super::*;

    fn held() -> (Phase2dBridge, OwnerScope, HandleToken) {
        let (bridge, own, token) = (Phase2dBridge::new(), owner("rider"), HandleToken::new(7).unwrap());
        tell(&bridge, &own, Phase2dCommand::HoldUse { token, hold: true });
        (bridge, own, token)
    }

    fn tell(bridge: &Phase2dBridge, own: &OwnerScope, command: Phase2dCommand) {
        bridge.apply_actions(&[Phase2dAction::Command { owner: own.clone(), command }]);
    }

    #[test]
    fn a_rear_request_cannot_follow_the_player_into_a_guest_session() {
        let (bridge, own, token) = held();
        assert!(bridge.press_use(token.get()));
        tell(&bridge, &own, Phase2dCommand::SeatPlayer { token, seat: Some(1) });
        bridge.set_coop_guest_mode(true);
        assert_eq!(bridge.use_state(&own, token), UseState::Refused);
        assert_eq!(bridge.step_uses(0.1, None), None);
        assert!(bridge.press_use(token.get()));
    }

    #[test]
    fn a_press_is_the_engines_unless_held() {
        let bridge = Phase2dBridge::new();
        assert!(!bridge.uses_held() && !bridge.press_use(7));
        assert_eq!(bridge.step_uses(1.0, None), None);
        let (bridge, own, token) = held();
        assert!(!bridge.press_use(8), "another ride");
        // Another mod cannot read the press or give it back.
        assert!(bridge.press_use(7));
        assert_eq!(bridge.use_state(&owner("other"), token), UseState::Idle);
        tell(&bridge, &owner("other"), Phase2dCommand::HoldUse { token, hold: false });
        assert_eq!(bridge.use_state(&own, token), UseState::Pressed);
        // Holding again drops the press; giving it back ends it all.
        tell(&bridge, &own, Phase2dCommand::HoldUse { token, hold: true });
        assert_eq!(bridge.use_state(&own, token), UseState::Idle);
        tell(&bridge, &own, Phase2dCommand::HoldUse { token, hold: false });
        assert!(!bridge.uses_held() && !bridge.press_use(7));
    }

    #[test]
    fn an_unread_or_second_press_mounts_as_usual() {
        let (bridge, own, token) = held();
        assert!(bridge.press_use(7));
        // Read every frame, it waits for as long as the mod likes.
        for _ in 0..100 {
            assert_eq!(bridge.step_uses(0.1, None), None);
            assert_eq!(bridge.use_state(&own, token), UseState::Pressed);
        }
        // One long hitch is not silence; half a second of frames is.
        assert_eq!(bridge.step_uses(5.0, None), None);
        let given = (0..10).find_map(|_| bridge.step_uses(0.1, None));
        assert_eq!(given, Some((token, None)));
        assert!(bridge.press_use(7));
        assert!(!bridge.press_use(7));
        assert_eq!(bridge.use_state(&own, token), UseState::Idle);
    }

    #[test]
    fn a_seat_waits_for_a_ride_not_yet_placed() {
        let (bridge, own, token) = held();
        tell(&bridge, &own, Phase2dCommand::SeatPlayer { token, seat: None });
        bridge.place_uses(|_| None);
        assert_eq!(bridge.step_uses(0.1, None), None);
        bridge.place_uses(|_| Some(RidePlace::default()));
        assert_eq!(bridge.step_uses(0.1, None), Some((token, None)));
        // One that never comes is answered in the end.
        let (bridge, own, token) = held();
        tell(&bridge, &own, Phase2dCommand::SeatPlayer { token, seat: None });
        let given = (0..80).find_map(|_| bridge.step_uses(0.1, None));
        assert_eq!(given, Some((token, None)));
    }

    #[test]
    fn a_waiting_seat_ends_on_another_ride_and_keeps_its_limit() {
        let (bridge, own, token) = held();
        tell(&bridge, &own, Phase2dCommand::SeatPlayer { token, seat: None });
        assert_eq!(bridge.step_uses(0.1, Some(9)), None);
        assert_eq!(bridge.use_state(&own, token), UseState::Refused);
        bridge.place_uses(|_| Some(RidePlace::default()));
        assert_eq!(bridge.step_uses(0.1, None), None);
        // Holding and asking again every frame does not put off the answer.
        let (bridge, own, token) = held();
        let given = (0..80).find_map(|_| {
            tell(&bridge, &own, Phase2dCommand::HoldUse { token, hold: true });
            tell(&bridge, &own, Phase2dCommand::SeatPlayer { token, seat: None });
            bridge.step_uses(0.1, None)
        });
        assert_eq!(given, Some((token, None)));
    }

    #[test]
    fn holds_end_with_their_mod() {
        let (bridge, own, token) = held();
        assert!(bridge.press_use(7));
        tell(&bridge, &own, Phase2dCommand::SeatPlayer { token, seat: None });
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::OwnerRetired {
            owner: own, reason: fnv_codemod::RetireReason::Unload, targets: vec![], released: vec![],
        })]);
        assert_eq!(bridge.step_uses(0.1, None), None);
        assert!(!bridge.press_use(7));
    }

    #[test]
    fn a_ride_keeps_its_own_seat_motions() {
        use fnv_codemod::phase2d::{SeatAnchor, SeatKey, SeatMotion, SeatPart};
        let (bridge, own, token) = held();
        let set = |entering, on: bool| Phase2dCommand::SetSeatMotion {
            token, seat: 0, entering,
            motion: on.then(|| SeatMotion {
                duration: 1.0,
                keys: vec![SeatKey {
                    part: SeatPart::Hips, time: 0.5, anchor: SeatAnchor::Seated, pos: [0.0; 3], lift: 0.0,
                }],
            }),
        };
        tell(&bridge, &own, set(true, true));
        tell(&bridge, &own, set(false, true));
        assert_eq!(bridge.ride_motions(7).len(), 2);
        // Another mod cannot change them, and another ride has none.
        tell(&bridge, &owner("other"), set(true, false));
        assert_eq!(bridge.ride_motions(7).len(), 2);
        assert!(bridge.ride_motions(8).is_empty());
        tell(&bridge, &own, set(true, false));
        assert_eq!(bridge.ride_motions(7).keys().copied().collect::<Vec<_>>(), [(0, false)]);
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::OwnerRetired {
            owner: own, reason: fnv_codemod::RetireReason::Unload, targets: vec![], released: vec![],
        })]);
        assert!(bridge.ride_motions(7).is_empty());
    }

    #[test]
    fn a_guest_waits_for_the_host_only_so_long() {
        let (bridge, own, token) = held();
        bridge.answer_use(token, UseState::Asked);
        bridge.step_uses(0.1, None);
        assert_eq!(bridge.use_state(&own, token), UseState::Asked);
        bridge.step_uses(0.1, Some(7));
        assert_eq!(bridge.use_state(&own, token), UseState::Seated);
        bridge.step_uses(0.1, None);
        assert_eq!(bridge.use_state(&own, token), UseState::Idle);
        bridge.answer_use(token, UseState::Asked);
        for _ in 0..25 {
            assert_eq!(bridge.step_uses(0.1, None), None);
        }
        assert_eq!(bridge.use_state(&own, token), UseState::Refused);
    }
}
