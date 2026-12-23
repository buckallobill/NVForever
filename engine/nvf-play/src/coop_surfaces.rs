//! Co-op: the surface states of the host's objects, the same for every player
//! (`crate::coop_tables::game::SURFACES`, `fnv_codemod::surface::share`). The host sends each
//! guest its own copies; a guest's wipe is a request to the host.

use crate::codemod_p2d::Phase2dBridge;
use crate::coop_tables::{game, Tables};
use bevy::prelude::*;
use fnv_codemod::surface::share::{GuestShare, HostShare, Msg};
use std::collections::BTreeSet;

/// How far from an object a guest can stand and wipe it (game units) [design: an arm's length
/// off the longest vehicle, with room for a late position].
const WIPE_REACH: f32 = 1000.0;

#[derive(Default)]
pub(crate) enum Side {
    #[default]
    Off,
    Host(HostShare),
    Guest(GuestShare),
}

pub(crate) fn sync(time: Res<Time>, bridge: Option<Res<Phase2dBridge>>, tables: Option<ResMut<Tables>>, mut side: Local<Side>) {
    let (Some(bridge), Some(mut tables)) = (bridge, tables) else { return };
    if !tables.on || tables.me.is_none() {
        if !matches!(*side, Side::Off) {
            *side = Side::Off;
        }
        return;
    }
    if tables.host {
        if !matches!(*side, Side::Host(_)) {
            *side = Side::Host(HostShare::default());
        }
    } else if !bridge.shows_host() {
        // What comes before the bridge shows the host's objects waits.
        *side = Side::Off;
    } else if !matches!(*side, Side::Guest(_)) {
        *side = Side::Guest(GuestShare::default());
    }
    let dt = time.delta_secs();
    match &mut *side {
        Side::Host(share) => host(share, &mut tables, &bridge, dt),
        Side::Guest(share) => guest(share, &mut tables, &bridge, dt),
        Side::Off => {}
    }
}

fn host(share: &mut HostShare, tables: &mut Tables, bridge: &Phase2dBridge, dt: f32) {
    let me = tables.me.unwrap_or(0);
    // Untouched while nothing came, so the lobby is not told of a change each frame.
    if heard(tables) {
        for (from, _, blob) in tables.take_actions(game::SURFACES) {
            let Some(msg) = Msg::decode(&blob).filter(|m| !m.from_host()) else { continue };
            if let Some((key, wipe)) = share.receive(from, &msg) {
                if let Some(&(_, feet)) = tables.spots.get(&from) {
                    bridge.wipe_for_guest(key, wipe, feet, WIPE_REACH);
                }
            }
        }
    }
    if share.idle() && !bridge.surfaces_active() {
        return;
    }
    let guests: BTreeSet<u8> = tables.names.keys().copied().filter(|&id| id != me && id != 0).collect();
    for (to, blob) in share.tick(dt, &bridge.host_surfaces(), &guests) {
        tables.send(u32::from(to), game::SURFACES, blob);
    }
}

fn guest(share: &mut GuestShare, tables: &mut Tables, bridge: &Phase2dBridge, dt: f32) {
    if heard(tables) {
        for (from, _, blob) in tables.take_actions(game::SURFACES) {
            let Some(msg) = Msg::decode(&blob).filter(|m| from == 0 && m.from_host()) else { continue };
            if let Some((key, state, dirty)) = share.receive(msg) {
                bridge.receive_surface(key, state, dirty);
            }
        }
    }
    for (key, wipe) in bridge.take_surface_asks() {
        share.ask(key, wipe);
    }
    for blob in share.tick(dt) {
        tables.send(0, game::SURFACES, blob);
    }
}

fn heard(tables: &Tables) -> bool {
    tables.actions_in.iter().any(|(_, _, g, _)| *g == game::SURFACES)
}
