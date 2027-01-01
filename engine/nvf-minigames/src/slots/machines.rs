//! The slot machine in use now, by placed machine: the open menu's
//! [`super::Session::machine`]. nvforever `slots_view.rs` turns the reels on the machine
//! in the world, so a passer-by sees the same spin and result as the player at it.

use super::{reel_positions, Phase, SlotsScreen};
use crate::coop_tables::slots::SlotsNet;
use crate::coop_tables::Tables;
use nvf_play::pause::AidTime;
use nvf_play::script::ScriptState;
use bevy::prelude::*;
use fnv_game::slots::{self as rules, REELS};
use fnv_sim::FormId;
use std::collections::HashMap;

/// A machine in use and where its reels are.
#[derive(Debug, Clone, PartialEq)]
pub struct MachineSpin {
    pub casino: FormId,
    /// The symbols' pictures (CSNO ICON), under `textures\`, symbol 1 to W.
    pub symbols: Vec<String>,
    /// The reel's stops: the symbol (0 to 6) at each.
    pub reel: Vec<u8>,
    /// Where the reels stand (or will stop).
    pub stops: [usize; REELS],
    /// The spin turning: when it started (aid seconds) and the stops it left.
    pub spinning: Option<(f32, [usize; REELS])>,
    /// Spins made so far (a new one starts the reels).
    pub spin: u32,
    /// What the last spin's line paid, times the bet, once its reels stopped.
    pub paid: Option<u32>,
    /// The pace of this spin (always 1x at a shared machine).
    pub speed: nvf_play::casino_speed::CasinoSpeed,
}

impl MachineSpin {
    /// Where each reel stands at `now`, in stops.
    pub fn positions(&self, now: f32) -> [f32; REELS] {
        match self.spinning {
            Some((since, from)) => reel_positions(self.reel.len(), from, self.stops, self.speed.clock(now - since)),
            None => self.stops.map(|s| s as f32),
        }
    }

    /// The symbols on the line once stopped.
    pub fn line(&self) -> [u8; REELS] {
        let n = self.reel.len().max(1);
        self.stops.map(|s| self.reel.get(s % n).copied().unwrap_or(0))
    }
}

/// The machines in use, by placed reference.
#[derive(Resource, Default, Debug)]
pub struct SlotMachines(pub HashMap<FormId, MachineSpin>);

/// Keep [`SlotMachines`]: this player's machine from the open menu, and in a co-op session
/// the machines the others are at, as the host told them (the reels turn on each, so a
/// passer-by sees every player's spin and result).
pub fn track(screen: Res<SlotsScreen>, mut machines: ResMut<SlotMachines>, net: Res<SlotsNet>, tables: Option<Res<Tables>>, script: Option<Res<ScriptState>>, time: AidTime) {
    let mut keep: Vec<FormId> = Vec::new();
    let own = screen.0.as_ref().and_then(|s| s.machine);
    if let Some((m, s)) = screen.0.as_ref().and_then(|s| s.machine.map(|m| (m, s))) {
        keep.push(m);
        let spinning = match s.phase {
            Phase::Spinning { since, from, .. } => Some((since, from)),
            _ => None,
        };
        let paid = matches!(s.phase, Phase::Paid { .. }).then(|| rules::multiple(s.line()));
        let entry = MachineSpin { casino: s.casino, symbols: s.symbols.clone(), reel: s.reel.clone(), stops: s.stops, spinning, spin: s.spins, paid, speed: s.speed };
        if machines.0.get(&m) != Some(&entry) {
            machines.0.insert(m, entry);
        }
    }
    let me = tables.as_deref().and_then(|t| t.me);
    if Tables::in_session(tables.as_deref()) {
        let now = time.elapsed_secs();
        let casinos = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game.data.casinos);
        for (&table, v) in &net.seen {
            let key = FormId(table);
            if Some(key) == own || v.player.is_none() || v.player == me {
                continue;
            }
            let Some(def) = casinos.and_then(|c| c.get(&FormId(v.casino))) else { continue };
            keep.push(key);
            let to = v.stops.map(|x| x as usize);
            if machines.0.get(&key).is_some_and(|m| m.casino != FormId(v.casino)) {
                machines.0.remove(&key);
            }
            let m = machines.0.entry(key).or_insert_with(|| MachineSpin { casino: FormId(v.casino), symbols: def.symbols.clone(), reel: rules::reel(&def.reel_stops), stops: to, spinning: None, spin: v.spins, paid: None, speed: nvf_play::casino_speed::CasinoSpeed::X1 });
            if m.spin != v.spins || m.stops != to {
                // A replacement can reach the same count before track sees the zero.
                m.paid = None;
                // The entry may still be ours from before the other player sat down.
                m.speed = nvf_play::casino_speed::CasinoSpeed::X1;
                if v.spins > m.spin && to.iter().all(|&t| t < m.reel.len().max(1)) {
                    m.spinning = Some((now, m.stops));
                    m.stops = to;
                } else {
                    m.stops = to;
                    m.spinning = None;
                }
                m.spin = v.spins;
            } else if m.spinning.is_some_and(|(since, _)| now - since >= super::REEL_CLIP_END) {
                m.spinning = None;
                m.paid = Some(rules::multiple(m.line()));
            }
        }
    }
    if machines.0.len() != keep.len() {
        machines.0.retain(|m, _| keep.contains(m));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replacements_first_line_overwrites_the_previous_first_line() {
        use crate::coop_tables::{game, slots::{pump, Tell, View}};
        use fnv_game::casino::CasinoDef;
        let script = ScriptState::over_plugins_with(&[], |d| {
            d.casinos.insert(FormId(7), CasinoDef::default());
            d.casinos.insert(FormId(8), CasinoDef { reel_stops: [0, 2, 0, 0, 0, 0, 0], ..Default::default() });
        });
        let mut app = App::new();
        app.init_resource::<Time>().init_resource::<Time<Real>>().init_resource::<nvf_play::pause::PlayClock>()
            .init_resource::<SlotsScreen>().init_resource::<SlotMachines>().init_resource::<SlotsNet>()
            .insert_resource(Tables { on: true, me: Some(3), ..Default::default() })
            .insert_resource(script).add_systems(Update, (pump, track).chain());
        let tell = |app: &mut App, player, casino, spins, stops| {
            let v = View { casino, player: Some(player), spins, stops, bet: if spins == 0 { 0 } else { 5 } };
            app.world_mut().resource_mut::<Tables>().actions_in.push((0, 42, game::SLOTS, Tell::State(v).encode().unwrap()));
        };
        let machine = |app: &App| app.world().resource::<SlotMachines>().0[&FormId(42)].clone();
        tell(&mut app, 1, 7, 1, [0; REELS]);
        app.update();
        tell(&mut app, 2, 7, 0, [0; REELS]);
        tell(&mut app, 2, 7, 1, [1, 0, 1]);
        app.update();
        assert_eq!(machine(&app).line(), [1, 0, 1]);
        tell(&mut app, 2, 7, 2, [0; REELS]);
        app.update();
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs(1));
        tell(&mut app, 2, 7, 2, [0; REELS]);
        app.update();
        assert_eq!(machine(&app).spinning, Some((0.0, [1, 0, 1])));
        tell(&mut app, 1, 8, 0, [0; REELS]);
        app.update();
        let m = machine(&app);
        assert_eq!((m.casino, m.reel, m.spinning, m.paid), (FormId(8), vec![1, 1], None, None));
    }

    #[test]
    fn a_spin_turns_then_stands() {
        let reel: Vec<u8> = (0..14).map(|i| (i % 7) as u8).collect();
        let mut m = MachineSpin { casino: FormId(1), symbols: vec![], reel, stops: [3, 4, 5], spinning: Some((10.0, [0, 0, 0])), spin: 1, paid: None, speed: nvf_play::casino_speed::CasinoSpeed::default() };
        assert_eq!(m.positions(10.0), [0.0, 0.0, 0.0]);
        let end = m.positions(20.0);
        assert_eq!(end.map(|p| p.round() as usize % 14), [3, 4, 5]);
        m.spinning = None;
        assert_eq!(m.positions(20.0), [3.0, 4.0, 5.0]);
        assert_eq!(m.line(), [3, 4, 5]);
    }

    #[test]
    fn a_faster_casino_speed_turns_the_reels_through_their_spin_sooner() {
        let reel: Vec<u8> = (0..14).map(|i| (i % 7) as u8).collect();
        let mut m = MachineSpin { casino: FormId(1), symbols: vec![], reel, stops: [3, 4, 5], spinning: Some((0.0, [0, 0, 0])), spin: 1, paid: None, speed: nvf_play::casino_speed::CasinoSpeed::default() };
        // 1.6 s in: still turning at the original's pace, standing at 3x.
        assert!(m.positions(1.6).iter().any(|p| p.fract() != 0.0 || *p < 3.0));
        m.speed = nvf_play::casino_speed::CasinoSpeed::X3;
        assert_eq!(m.positions(1.6).map(|p| p.round() as usize % 14), [3, 4, 5]);
        assert_eq!(m.line(), [3, 4, 5], "the line is the spin's own");
    }
}
