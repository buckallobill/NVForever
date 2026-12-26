//! Code-mod vehicles between players (#8855): `nvf_coop::vehicle_net`'s messages carried to
//! `nvf_play::codemod_p2d`'s table, which runs them on the host and follows on a guest.
//!
//! Only for a link that negotiated [`VEHICLES_FEATURE`]: a guest without it, or one of a host
//! without it, has its own vehicles as before, and hears nothing.
//!
//! **Trunks** go through shared loot's own arbiter (`nvf_coop::loot`), whatever the host's
//! shared loot row says: a vehicle there is one of has one trunk.

use super::*;
use nvf_coop::loot::{self as wire, Holder, Loot};
use nvf_coop::net::VEHICLES_FEATURE;
use nvf_coop::vehicle_net::{Controls, Motion, Occupant, VehicleMsg};
use nvf_play::codemod_p2d::{CoopRecord, CoopRole, Phase2dBridge};
use nvf_play::menu::ActiveMenu;

/// How often a moving vehicle and a driver's controls are told (seconds) [design: the
/// players' own rate, `net::SEND_HZ`], and a vehicle at rest.
const TELL: f32 = 0.05;
const TELL_STILL: f32 = 1.0;
/// Slower than this on every axis, a vehicle is at rest (game units and radians a second).
const STILL_SPEED: f32 = 1.0;
const STILL_TURN: f32 = 0.02;

#[derive(Default)]
pub(super) struct State {
    pub inbound: Vec<(u8, Vec<u8>)>,
    pub resets: Vec<u8>,
    /// The host's: the guests told everything, what each vehicle was last told as, and when
    /// each was last told to be where, at rest or not.
    told: std::collections::BTreeSet<u8>,
    records: BTreeMap<u32, VehicleMsg>,
    motions: BTreeMap<u32, (f32, bool)>,
    trunks: wire::Shared,
    /// A guest's: whether the host shares its vehicles, its trunks here, and its controls.
    sharing: bool,
    copies: wire::Guest,
    seq: u32,
    drove: f32,
}

impl State {
    /// A guest left, or its stream starts again: it is told everything anew.
    fn forget(&mut self, id: u8) {
        self.told.remove(&id);
        self.trunks.forget(id);
    }

    fn end(&mut self) {
        *self = State { seq: self.seq, ..State::default() };
    }
}

/// Whether `m` is a vehicle nobody would see move.
fn at_rest(m: &Motion) -> bool {
    m.linear_vel.iter().all(|v| v.abs() < STILL_SPEED) && m.angular_vel.iter().all(|v| v.abs() < STILL_TURN)
}

/// Whether a vehicle last told at `last` (its time, and whether it was at rest) is told now.
/// One that stops is told so at once.
fn due(last: Option<(f32, bool)>, rest: bool, now: f32) -> bool {
    last.is_none_or(|(at, was)| now - at >= if rest && was { TELL_STILL } else { TELL })
}

/// Who sits where, for the wire: `mates` are the guests' actors in the host's world.
fn occupant(seat: Option<u32>, mates: &BTreeMap<u8, u32>) -> Occupant {
    match seat {
        None => Occupant::Empty,
        Some(r) if r == FormId::PLAYER_REF.0 => Occupant::Player(0),
        Some(r) => mates.iter().find(|(_, &a)| a == r).map_or(Occupant::Actor(r), |(&id, _)| Occupant::Player(id)),
    }
}

/// Who sits where, as guest `me` names them.
fn seated(seat: Occupant, me: u8) -> Option<u32> {
    match seat {
        Occupant::Empty => None,
        Occupant::Player(id) if id == me => Some(FormId::PLAYER_REF.0),
        Occupant::Player(id) => Some(PUPPET_REF + u32::from(id)),
        Occupant::Actor(r) => Some(r),
    }
}

fn message(r: CoopRecord, mates: &BTreeMap<u8, u32>) -> VehicleMsg {
    let seats = r.seats.into_iter().map(|s| occupant(s, mates)).collect();
    VehicleMsg::Record { net: r.net, mod_id: r.mod_id, key: r.key, spec: r.spec, seats }
}

/// Send `msg` to `to` over its lane.
fn send(link: &Link, to: Option<u8>, msg: &VehicleMsg) {
    let Some(b) = msg.encode() else { return };
    // A full stream refuses it: the stream starts again, and with it everything told.
    let _ = if msg.unreliable() { link.send_codemod_unreliable(to, b) } else { link.send_reliable(to, b) };
}

/// The vehicles' trunks as the arbiter's holder: its references are the vehicles' ids.
struct Trunks<'a> {
    world: &'a mut fnv_sim::World<'static>,
    of: &'a BTreeMap<u32, FormId>,
}

/// Whether a trunk that holds `held` takes `base`: what a save keeps of one is all it holds,
/// or the host's next load would lose the rest.
fn has_room(held: &BTreeMap<u32, i32>, base: u32) -> bool {
    held.len() < fnv_save::MAX_CODEMOD_TRUNK_ITEMS || held.contains_key(&base)
}

impl Holder for Trunks<'_> {
    fn items(&mut self, net: u32) -> Option<BTreeMap<u32, i32>> {
        loot::Inventories(self.world).items(self.of.get(&net)?.0)
    }
    fn take(&mut self, net: u32, base: u32, n: i32) -> i32 {
        self.of.get(&net).map_or(0, |r| loot::Inventories(self.world).take(r.0, base, n))
    }
    fn put(&mut self, net: u32, base: u32, n: i32) -> i32 {
        let Some(r) = self.of.get(&net) else { return 0 };
        if !has_room(&loot::local_items(self.world, r.0), base) {
            return 0;
        }
        loot::Inventories(self.world).put(r.0, base, n)
    }
}

/// Every frame, after the vehicles moved.
pub(super) fn vehicles(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    bridge: Option<Res<Phase2dBridge>>,
    location: Option<Res<Location>>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
    mut active: Option<ResMut<ActiveMenu>>,
) {
    let coop = &mut *coop;
    let inbound: Vec<(u8, VehicleMsg)> = std::mem::take(&mut coop.vehicles.inbound).into_iter().filter_map(|(id, b)| Some((id, VehicleMsg::decode(&b)?))).collect();
    let resets = std::mem::take(&mut coop.vehicles.resets);
    let Some(bridge) = bridge else { return };
    let now = time.elapsed_secs();
    let here = location.as_deref().map_or(0, |l| l.interior.unwrap_or(l.world));
    let host = coop.is_host();
    let me = coop.link.as_ref().and_then(Link::id);
    let shares = |id: u8| coop.link.as_ref().is_some_and(|l| l.supports_peer(id, VEHICLES_FEATURE));
    let role = match (host, me) {
        (true, _) => CoopRole::Host,
        (false, Some(_)) if shares(0) => CoopRole::Guest,
        _ => CoopRole::Off,
    };
    // The host's guests that share its vehicles.
    let guests: Vec<u8> = if host { coop.peers.iter().filter(|(&id, p)| !p.lost && shares(id)).map(|(&id, _)| id).collect() } else { Vec::new() };
    if role != CoopRole::Guest && coop.vehicles.sharing {
        // What the host did not answer is not known, and what was not even asked for (moved
        // since the last frame) counts as that: no item is there twice.
        let copies = &mut coop.vehicles.copies;
        if let Some(sim) = sim.as_deref_mut() {
            let of = bridge.coop_trunks();
            for net in copies.open_ones().collect::<Vec<_>>() {
                if let Some(r) = of.get(&net) {
                    let _ = copies.frame(net, &loot::local_items(&mut sim.world, r.0));
                }
            }
            let fixes = copies.abandon();
            loot::fix(copies, |_| None, sim, None, &fixes);
        }
    }
    bridge.coop_role(role, here);
    match role {
        CoopRole::Off => {
            coop.vehicles.end();
        }
        CoopRole::Host => host_frame(coop, &bridge, &guests, inbound, &resets, sim.as_deref_mut(), active.as_deref_mut(), now),
        CoopRole::Guest => {
            coop.vehicles.sharing = true;
            guest_frame(coop, &bridge, me.unwrap_or(0), inbound, !resets.is_empty(), sim.as_deref_mut(), active.as_deref_mut(), now);
        }
    }
    let riders = if role == CoopRole::Off { Vec::new() } else { bridge.coop_riders() };
    for (&id, p) in &mut coop.peers {
        let r = p.reference(id);
        p.seat = riders.iter().find(|(a, _)| *a == r).map(|&(_, at)| at);
    }
}

#[allow(clippy::too_many_arguments)]
fn host_frame(coop: &mut Coop, bridge: &Phase2dBridge, guests: &[u8], inbound: Vec<(u8, VehicleMsg)>, resets: &[u8], sim: Option<&mut nvf_play::sim::SimState>, active: Option<&mut ActiveMenu>, now: f32) {
    // Every guest's actor, so a seat names the player whether or not it shares the vehicles.
    let mates: BTreeMap<u8, u32> = coop.peers.iter().filter(|(_, p)| !p.lost).filter_map(|(&id, p)| Some((id, p.actor?.0))).collect();
    let riders: BTreeMap<u8, u32> = mates.iter().filter(|(id, _)| guests.contains(id)).map(|(&id, &a)| (id, a)).collect();
    for &id in resets {
        coop.vehicles.forget(id);
        if let Some(&actor) = mates.get(&id) {
            bridge.coop_guest_restarted(actor);
        }
    }
    for id in coop.vehicles.told.iter().copied().filter(|id| !guests.contains(id)).collect::<Vec<_>>() {
        coop.vehicles.forget(id);
    }
    bridge.coop_host_frame(&riders, now);
    let mut trunk_words: Vec<(u8, Loot)> = Vec::new();
    // Who asked is answered first, before what it changed for everybody.
    for (id, msg) in inbound {
        let Some(&actor) = riders.get(&id).filter(|_| !msg.from_host()) else { continue };
        match msg {
            VehicleMsg::Seat { net, seat } => {
                let there = guest_at(coop, id).is_some_and(|g| bridge.coop_at(net, actor, g.space, g.feet));
                if !there || !bridge.coop_seat(net, seat, actor, now) {
                    info!("co-op: player {}'s seat {seat} of vehicle {net} was refused", id + 1);
                }
                tell_record(coop, bridge, &mates, id, net);
            }
            VehicleMsg::Leave { net } => {
                bridge.coop_leave(net, actor);
                tell_record(coop, bridge, &mates, id, net);
            }
            VehicleMsg::Controls { net, seq, controls } => bridge.coop_drive(net, actor, seq, &controls, now),
            VehicleMsg::Trunk(l) => trunk_words.push((id, l)),
            VehicleMsg::List { .. } | VehicleMsg::Record { .. } | VehicleMsg::Motion(_) => {}
        }
    }
    let records: BTreeMap<u32, VehicleMsg> = bridge.coop_records().into_iter().map(|r| (r.net, message(r, &mates))).collect();
    let Some(link) = coop.link.as_ref() else { return };
    let st = &mut coop.vehicles;
    let list = || VehicleMsg::List { nets: records.keys().copied().collect() };
    let new_list = !records.keys().eq(st.records.keys());
    if new_list {
        info!("co-op: code mod vehicles shared with the guests: {}", records.len());
    }
    for &id in guests {
        let first = st.told.insert(id);
        if first || new_list {
            send(link, Some(id), &list());
        }
        for (net, r) in &records {
            if first || st.records.get(net) != Some(r) {
                send(link, Some(id), r);
            }
        }
        if first {
            // Where they all are, on this frame.
            st.motions.clear();
        }
    }
    st.records = records;
    st.motions.retain(|net, _| st.records.contains_key(net));
    if !guests.is_empty() {
        for m in bridge.coop_motions((f64::from(now) * 1000.0) as u64 as u32) {
            let rest = at_rest(&m);
            if due(st.motions.get(&m.net).copied(), rest, now) {
                st.motions.insert(m.net, (now, rest));
                let msg = VehicleMsg::Motion(m);
                for &id in guests {
                    send(link, Some(id), &msg);
                }
            }
        }
    }
    if let Some(sim) = sim {
        host_trunks(coop, bridge, &riders, trunk_words, sim, active);
    }
}

/// Tell guest `id` who sits in `net` now: the answer to what it asked.
fn tell_record(coop: &Coop, bridge: &Phase2dBridge, mates: &BTreeMap<u8, u32>, id: u8, net: u32) {
    if let (Some(link), Some(r)) = (coop.link.as_ref(), bridge.coop_records().into_iter().find(|r| r.net == net)) {
        send(link, Some(id), &message(r, mates));
    }
}

/// The host's: what the guests do at the trunks, and what else changed in them.
fn host_trunks(coop: &mut Coop, bridge: &Phase2dBridge, riders: &BTreeMap<u8, u32>, words: Vec<(u8, Loot)>, sim: &mut nvf_play::sim::SimState, active: Option<&mut ActiveMenu>) {
    let of = bridge.coop_trunks();
    let forms = sim.forms;
    let is_item = |b: u32| !fnv_extender::nvse_data::is_clone_alias(FormId(b)) && forms.item(FormId(b)).is_some();
    let mut out: Vec<wire::Out> = Vec::new();
    let mut changed = false;
    let guests: BTreeMap<u8, (u32, checks::Guest)> = riders.iter().filter_map(|(&id, &actor)| Some((id, (actor, guest_at(coop, id)?)))).collect();
    for (id, l) in words {
        let at = |net: u32| of.contains_key(&net) && guests.get(&id).is_some_and(|(actor, g)| bridge.coop_at(net, *actor, g.space, g.feet));
        match l {
            Loot::Open { reference } if at(reference) => out.extend(coop.vehicles.trunks.open(&mut Trunks { world: &mut sim.world, of: &of }, id, reference)),
            Loot::Open { reference } => out.extend(coop.vehicles.trunks.refuse_open(id, reference)),
            Loot::Close { reference } => coop.vehicles.trunks.close(id, reference),
            Loot::Request { reference, moves } if at(reference) => {
                out.extend(coop.vehicles.trunks.request(&mut Trunks { world: &mut sim.world, of: &of }, id, reference, &moves, is_item));
                changed = true;
            }
            Loot::Request { reference, moves } => out.extend(coop.vehicles.trunks.refuse(id, reference, &moves)),
            Loot::Stock { .. } | Loot::Result { .. } | Loot::Delta { .. } | Loot::Refused { .. } => {}
        }
    }
    if changed {
        loot::list_again(active, &mut sim.world, |r| of.values().any(|t| *t == r));
    }
    out.extend(coop.vehicles.trunks.sweep(&mut Trunks { world: &mut sim.world, of: &of }));
    if let Some(link) = coop.link.as_ref() {
        for (id, l) in out {
            send(link, Some(id), &VehicleMsg::Trunk(l));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn guest_frame(coop: &mut Coop, bridge: &Phase2dBridge, me: u8, inbound: Vec<(u8, VehicleMsg)>, restarted: bool, sim: Option<&mut nvf_play::sim::SimState>, active: Option<&mut ActiveMenu>, now: f32) {
    if restarted {
        bridge.coop_host_restarted();
    }
    let mut trunk_words = Vec::new();
    for (_, msg) in inbound.into_iter().filter(|(id, m)| *id == 0 && m.from_host()) {
        match msg {
            VehicleMsg::List { nets } => bridge.coop_hear_list(&nets),
            VehicleMsg::Record { net, mod_id, key, spec, seats } => bridge.coop_hear_record(CoopRecord { net, mod_id, key, spec, seats: seats.into_iter().map(|s| seated(s, me)).collect() }),
            VehicleMsg::Motion(m) => bridge.coop_hear_motion(m, now),
            VehicleMsg::Trunk(l) => trunk_words.push(l),
            VehicleMsg::Seat { .. } | VehicleMsg::Leave { .. } | VehicleMsg::Controls { .. } => {}
        }
    }
    let mut out = bridge.coop_requests();
    if let Some((net, controls)) = bridge.coop_driving() {
        if let Some(msg) = drive(&mut coop.vehicles, net, controls, now) {
            out.push(msg);
        }
    }
    if let Some(sim) = sim {
        out.extend(guest_trunks(&mut coop.vehicles.copies, &bridge.coop_trunks(), &trunk_words, restarted, sim, active).into_iter().map(VehicleMsg::Trunk));
    }
    if let Some(link) = coop.link.as_ref() {
        for msg in &out {
            send(link, None, msg);
        }
    }
}

/// What this player does at the wheel, when it is time to tell it.
fn drive(st: &mut State, net: u32, controls: Controls, now: f32) -> Option<VehicleMsg> {
    if now - st.drove < TELL {
        return None;
    }
    st.drove = now;
    st.seq = st.seq.wrapping_add(1);
    Some(VehicleMsg::Controls { net, seq: st.seq, controls })
}

/// A guest's: its copies of the trunks follow the host's, and what the player did in one is
/// asked for. As shared loot's (`loot::guest_tick`), by the vehicles' ids.
pub(super) fn guest_trunks(copies: &mut wire::Guest, of: &BTreeMap<u32, FormId>, words: &[Loot], restarted: bool, sim: &mut nvf_play::sim::SimState, mut active: Option<&mut ActiveMenu>) -> Vec<Loot> {
    // What the player did since the last frame is read before the host's words are written
    // over it: a copy written first would swallow a take made in the same frame.
    let mut out = Vec::new();
    for net in copies.open_ones().collect::<Vec<_>>() {
        // Not of a vehicle that is gone, its trunk with it: nothing was taken out.
        if let Some(r) = of.get(&net) {
            out.extend(copies.frame(net, &loot::local_items(&mut sim.world, r.0)));
        }
    }
    if restarted {
        // The answers of the stream that ended do not come; the open one is asked for again.
        out.clear();
        let fixes = copies.abandon();
        loot::fix(copies, |n| of.get(&n).copied(), sim, active.as_deref_mut(), &fixes);
    }
    for l in words {
        let fixes = copies.hear(l);
        loot::fix(copies, |n| of.get(&n).copied(), sim, active.as_deref_mut(), &fixes);
    }
    let local = |sim: &mut nvf_play::sim::SimState, net: u32| of.get(&net).map(|r| loot::local_items(&mut sim.world, r.0)).unwrap_or_default();
    for net in copies.open_ones().collect::<Vec<_>>() {
        let fixes = copies.revert_refused(net, &local(sim, net));
        loot::fix(copies, |n| of.get(&n).copied(), sim, active.as_deref_mut(), &fixes);
    }
    let up = active.as_deref().and_then(loot::open_container).and_then(|r| of.iter().find(|(_, &t)| t == r)).map(|(&net, _)| net);
    for net in copies.open_ones().filter(|&n| Some(n) != up).collect::<Vec<_>>() {
        out.extend(copies.close(net));
    }
    if let Some(net) = up.filter(|&n| !copies.open_ones().any(|o| o == n)) {
        out.push(copies.open(net, local(sim, net)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vehicle_at_rest_is_told_seldom_and_its_stop_at_once() {
        assert!(due(None, true, 0.0));
        assert!(due(Some((1.0, false)), true, 1.06), "it stopped");
        assert!(!due(Some((1.0, true)), true, 1.5));
        assert!(due(Some((1.0, true)), true, 2.0));
        assert!(due(Some((1.0, true)), false, 1.06), "it drives off");
        assert!(!due(Some((1.0, false)), false, 1.02));
    }

    #[test]
    fn a_trunk_takes_no_more_kinds_of_items_than_a_save_keeps() {
        let mut held: BTreeMap<u32, i32> = (1..fnv_save::MAX_CODEMOD_TRUNK_ITEMS as u32).map(|b| (b, 1)).collect();
        assert!(has_room(&held, 9_999));
        held.insert(9_999, 1);
        assert!(!has_room(&held, 10_000));
        assert!(has_room(&held, 9_999), "more of what is in it");
    }

    #[test]
    fn each_game_names_the_riders_by_its_own_references() {
        let mates = BTreeMap::from([(1, 0xFF00_1234), (2, 0xFF00_1235)]);
        let seats = [Some(0x14), Some(0xFF00_1235), Some(0x0010_4C0C), None].map(|s| occupant(s, &mates));
        assert_eq!(seats, [Occupant::Player(0), Occupant::Player(2), Occupant::Actor(0x0010_4C0C), Occupant::Empty]);
        assert_eq!(seats.map(|s| seated(s, 2)), [Some(PUPPET_REF), Some(0x14), Some(0x0010_4C0C), None]);
        assert_eq!(seated(seats[1], 1), Some(PUPPET_REF + 2));
    }

    #[test]
    fn a_driver_tells_the_controls_at_the_players_rate() {
        let mut st = State::default();
        let sent: Vec<u32> = (1..=100)
            .filter_map(|f| drive(&mut st, 3, Controls::default(), f as f32 / 100.0))
            .map(|m| match m {
                VehicleMsg::Controls { seq, .. } => seq,
                m => panic!("{m:?}"),
            })
            .collect();
        assert!((17..=21).contains(&sent.len()), "{} in a second", sent.len());
        assert!(sent.windows(2).all(|w| w[1] == w[0] + 1));
    }
}
