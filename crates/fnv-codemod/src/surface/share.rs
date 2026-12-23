//! Co-op's surface states: the host's are everyone's.
//!
//! The host numbers its objects and counts their changes. Every fifth of a second it compares
//! each state with the one it last sent and sends the difference ([`SurfaceDelta`]), cut into
//! parts that fit an action; a joining player gets every state as the difference from nothing.
//! Each player has a line of parts of their own, so what follows a state never overtakes it.
//! Every few seconds the host says where each object stands, and a player who missed something
//! asks for that object again. A guest's wipe is a request; the host does it and it comes back
//! as any other change.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::*;

/// The longest message (`nvf_coop::action::BLOB_MAX`).
pub const MESSAGE_MAX: usize = 1024;
const PART_BYTES: usize = 960;
/// Seconds between looks at the host's states, and between a player's turns.
const TICK: f32 = 0.2;
/// Messages one player gets per tick: 40 KB a second at most.
const PER_TICK: usize = 8;
/// A player with this many waiting starts over instead.
const LINE_MAX: usize = 4096;
const HEADS_EVERY: f32 = 5.0;
const HEADS_PER_MESSAGE: usize = 64;
/// Objects a guest keeps for the host.
pub const MAX_SHARED: usize = 256;
/// Seconds before a player gets the same object whole again.
const AGAIN_AFTER: f32 = 2.0;
/// Wipes a guest sends per tick, and how many wait.
const ASKS_PER_TICK: usize = 2;
const ASKS_MAX: usize = 32;

/// Which of [`Msg`]'s two sides may send it is [`Msg::from_host`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Msg {
    /// Host: object `net` is this one.
    Name { net: u32, key: SurfaceKey },
    /// Host: a piece of the difference that takes `net` from count `from` (0: nothing) to `to`.
    Part { net: u32, from: u32, to: u32, part: u16, parts: u16, bytes: Vec<u8> },
    /// Host: `net` has no state any more.
    Gone { net: u32 },
    /// Host: the count of each object.
    Heads { heads: Vec<(u32, u32)> },
    /// Guest: `net` whole, please.
    Want { net: u32 },
    /// Guest: a wipe, any spot in rest space.
    Wipe { net: u32, spot: Option<([f32; 3], f32)>, layers: Vec<String>, amount: f32 },
}

impl Msg {
    pub fn from_host(&self) -> bool {
        !matches!(self, Msg::Want { .. } | Msg::Wipe { .. })
    }

    pub fn encode(&self) -> Vec<u8> {
        postcard::to_extend(self, Vec::new()).unwrap_or_default()
    }

    /// A message, or `None` for one that is cut short, too long or out of bounds.
    pub fn decode(blob: &[u8]) -> Option<Self> {
        if blob.len() > MESSAGE_MAX {
            return None;
        }
        let (msg, left) = postcard::take_from_bytes::<Self>(blob).ok()?;
        (left.is_empty() && msg.valid()).then_some(msg)
    }

    fn valid(&self) -> bool {
        match self {
            Msg::Name { net, key } => {
                *net != 0 && match key {
                    SurfaceKey::Object(owner, id) => {
                        !owner.is_empty() && owner.len() <= MAX_NAME_BYTES && crate::phase2d::validate_object(id, None).is_ok()
                    }
                    SurfaceKey::Reference(id) | SurfaceKey::Item(id) => *id != 0,
                }
            }
            Msg::Part { net, from, to, part, parts, bytes } => {
                *net != 0 && from < to && part < parts && !bytes.is_empty()
                    && usize::from(*parts) <= MAX_PACKED_BYTES.div_ceil(PART_BYTES)
            }
            Msg::Gone { net } | Msg::Want { net } => *net != 0,
            Msg::Heads { .. } => true,
            Msg::Wipe { net, .. } => *net != 0 && self.wipe().is_some_and(|w| w.validate().is_ok()),
        }
    }

    fn wipe(&self) -> Option<WipeSpec> {
        let Msg::Wipe { spot, layers, amount, .. } = self else { return None };
        let spot = match *spot {
            Some((at, radius)) => {
                point(at, "at").ok()?;
                Some(Spot { at, radius, space: Space::Rest })
            }
            None => None,
        };
        Some(WipeSpec { spot, layers: layers.clone(), amount: *amount })
    }
}

/// The difference of two states in messages, `from` 0 for the whole.
fn parts(net: u32, from: u32, to: u32, delta: &SurfaceDelta) -> Vec<Msg> {
    let packed = delta.pack();
    let parts = packed.len().div_ceil(PART_BYTES) as u16;
    packed.chunks(PART_BYTES).enumerate()
        .map(|(i, bytes)| Msg::Part { net, from, to, part: i as u16, parts, bytes: bytes.to_vec() })
        .collect()
}

struct Sent {
    net: u32,
    count: u32,
    state: Arc<SurfaceState>,
}

impl Sent {
    fn whole(&self, key: &SurfaceKey) -> Vec<Msg> {
        let mut out = vec![Msg::Name { net: self.net, key: key.clone() }];
        if let Some(delta) = SurfaceDelta::between(&SurfaceState::default(), &self.state) {
            out.extend(parts(self.net, 0, self.count, &delta));
        }
        out
    }
}

#[derive(Default)]
struct Player {
    line: VecDeque<Msg>,
    /// Objects asked for again, and how long that counts.
    again: BTreeMap<u32, f32>,
}

/// The host's side.
#[derive(Default)]
pub struct HostShare {
    last_net: u32,
    objects: BTreeMap<SurfaceKey, Sent>,
    players: BTreeMap<u8, Player>,
    since: f32,
    heads: f32,
}

impl HostShare {
    /// Whether there is nothing to send and nobody to have it.
    pub fn idle(&self) -> bool {
        self.objects.is_empty() && self.players.values().all(|p| p.line.is_empty())
    }

    /// A guest's message; a wipe to do comes back.
    pub fn receive(&mut self, from: u8, msg: &Msg) -> Option<(SurfaceKey, WipeSpec)> {
        let find = |net: u32| self.objects.iter().find(|(_, s)| s.net == net);
        match msg {
            Msg::Want { net } => {
                let whole = find(*net).map(|(key, sent)| sent.whole(key))?;
                let player = self.players.get_mut(&from)?;
                if !player.again.contains_key(net) {
                    player.again.insert(*net, AGAIN_AFTER);
                    player.line.extend(whole);
                }
                None
            }
            Msg::Wipe { net, .. } => {
                let key = find(*net)?.0.clone();
                Some((key, msg.wipe()?))
            }
            _ => None,
        }
    }

    /// What to send each of `guests` now, `dt` seconds after the last call.
    pub fn tick(&mut self, dt: f32, states: &BTreeMap<SurfaceKey, Arc<SurfaceState>>, guests: &BTreeSet<u8>) -> Vec<(u8, Vec<u8>)> {
        self.players.retain(|id, _| guests.contains(id));
        if guests.is_empty() {
            // Whoever comes gets everything as it is then.
            self.objects.clear();
            self.since = 0.0;
            return Vec::new();
        }
        self.since += dt;
        if self.since < TICK {
            return Vec::new();
        }
        let passed = std::mem::take(&mut self.since);
        let news = self.compare(states);
        for player in self.players.values_mut() {
            player.line.extend(news.iter().cloned());
            player.again.retain(|_, left| {
                *left -= passed;
                *left > 0.0
            });
        }
        for &id in guests {
            // A new one, and one so far behind that all of it is less.
            if self.players.get(&id).is_none_or(|p| p.line.len() > LINE_MAX) {
                let line = self.objects.iter().flat_map(|(key, sent)| sent.whole(key)).collect();
                self.players.insert(id, Player { line, again: BTreeMap::new() });
            }
        }
        self.heads += passed;
        if self.heads >= HEADS_EVERY && !self.objects.is_empty() {
            self.heads = 0.0;
            let heads: Vec<_> = self.objects.values().map(|s| (s.net, s.count)).collect();
            for player in self.players.values_mut() {
                player.line.extend(heads.chunks(HEADS_PER_MESSAGE).map(|h| Msg::Heads { heads: h.to_vec() }));
            }
        }
        let mut out = Vec::new();
        for (&id, player) in &mut self.players {
            let n = player.line.len().min(PER_TICK);
            out.extend(player.line.drain(..n).map(|m| (id, m.encode())));
        }
        out
    }

    fn compare(&mut self, states: &BTreeMap<SurfaceKey, Arc<SurfaceState>>) -> Vec<Msg> {
        let mut news = Vec::new();
        self.objects.retain(|key, sent| {
            let kept = states.contains_key(key);
            if !kept {
                news.push(Msg::Gone { net: sent.net });
            }
            kept
        });
        for (key, state) in states {
            if let Some(sent) = self.objects.get_mut(key) {
                if Arc::ptr_eq(&sent.state, state) {
                    continue;
                }
                if let Some(delta) = SurfaceDelta::between(&sent.state, state) {
                    news.extend(parts(sent.net, sent.count, sent.count + 1, &delta));
                    sent.count += 1;
                }
                sent.state = state.clone();
            } else if self.objects.len() < MAX_SHARED {
                self.last_net += 1;
                let sent = Sent { net: self.last_net, count: 1, state: state.clone() };
                news.extend(sent.whole(key));
                self.objects.insert(key.clone(), sent);
            }
        }
        news
    }
}

struct Heard {
    key: SurfaceKey,
    /// 0 until the first whole state is here.
    count: u32,
    state: Arc<SurfaceState>,
    coming: Option<Coming>,
}

struct Coming {
    from: u32,
    to: u32,
    next: u16,
    parts: u16,
    bytes: Vec<u8>,
}

/// One object as the host has it now; `None`: without a state.
pub type News = (SurfaceKey, Option<Arc<SurfaceState>>, Dirty);

/// A guest's side.
#[derive(Default)]
pub struct GuestShare {
    objects: BTreeMap<u32, Heard>,
    wants: BTreeSet<u32>,
    asks: VecDeque<(SurfaceKey, WipeSpec)>,
    since: f32,
}

impl GuestShare {
    pub fn receive(&mut self, msg: Msg) -> Option<News> {
        match msg {
            Msg::Name { net, key } => {
                if self.objects.get(&net).is_some_and(|o| o.key == key) {
                    return None;
                }
                // An object without a state for a while has a new number.
                self.objects.retain(|_, o| o.key != key);
                if self.objects.len() < MAX_SHARED {
                    self.objects.insert(net, Heard { key, count: 0, state: Arc::default(), coming: None });
                }
                None
            }
            Msg::Part { net, from, to, part, parts, bytes } => {
                let object = self.objects.get_mut(&net)?;
                if part == 0 {
                    if from != 0 && from != object.count {
                        self.wants.insert(net);
                        return None;
                    }
                    object.coming = Some(Coming { from, to, next: 0, parts, bytes: Vec::new() });
                }
                let coming = object.coming.as_mut()?;
                if (coming.from, coming.to, coming.next, coming.parts) != (from, to, part, parts)
                    || coming.bytes.len() + bytes.len() > MAX_PACKED_BYTES
                {
                    object.coming = None;
                    self.wants.insert(net);
                    return None;
                }
                coming.next += 1;
                coming.bytes.extend(bytes);
                if coming.next < coming.parts {
                    return None;
                }
                let coming = object.coming.take()?;
                let mut state = if from == 0 { SurfaceState::default() } else { SurfaceState::clone(&object.state) };
                match SurfaceDelta::unpack(&coming.bytes).and_then(|delta| delta.apply(&mut state)) {
                    Ok(dirty) => {
                        // Whole again over what was there: whatever that had and this has not
                        // must be drawn anew too.
                        let dirty = if from == 0 { Dirty::ALL } else { dirty };
                        object.count = to;
                        object.state = Arc::new(state);
                        Some((object.key.clone(), Some(object.state.clone()), dirty))
                    }
                    Err(e) => {
                        tracing::warn!("co-op surfaces: a change that does not fit: {e}");
                        self.wants.insert(net);
                        None
                    }
                }
            }
            Msg::Gone { net } => {
                self.wants.remove(&net);
                self.objects.remove(&net).map(|o| (o.key, None, Dirty::GONE))
            }
            Msg::Heads { heads } => {
                for (net, count) in heads {
                    let known = self.objects.get(&net);
                    if known.is_none_or(|o| o.count != count && o.coming.is_none())
                        && (known.is_some() || self.objects.len() < MAX_SHARED)
                        && self.wants.len() < MAX_SHARED
                    {
                        self.wants.insert(net);
                    }
                }
                None
            }
            Msg::Want { .. } | Msg::Wipe { .. } => None,
        }
    }

    /// A wipe the player made. Strokes that follow each other closely become one.
    pub fn ask(&mut self, key: SurfaceKey, wipe: WipeSpec) {
        if let Some((k, last)) = self.asks.back_mut() {
            let near = match (last.spot, wipe.spot) {
                (None, None) => true,
                (Some(a), Some(b)) => a.radius == b.radius
                    && grid::distance2(a.at, b.at) <= (a.radius * 0.25) * (a.radius * 0.25),
                _ => false,
            };
            let sum = last.amount + wipe.amount;
            if *k == key && near && last.layers == wipe.layers
                && last.amount.signum() == wipe.amount.signum() && sum.abs() <= 1.0
            {
                last.amount = sum;
                return;
            }
        }
        if self.asks.len() == ASKS_MAX {
            self.asks.pop_front();
        }
        self.asks.push_back((key, wipe));
    }

    /// What to send the host now.
    pub fn tick(&mut self, dt: f32) -> Vec<Vec<u8>> {
        self.since += dt;
        if self.since < TICK {
            return Vec::new();
        }
        self.since = 0.0;
        let mut out = Vec::new();
        for (key, wipe) in self.asks.drain(..self.asks.len().min(ASKS_PER_TICK)) {
            let Some((&net, _)) = self.objects.iter().find(|(_, o)| o.key == key) else { continue };
            let blob = Msg::Wipe {
                net, spot: wipe.spot.map(|s| (s.at, s.radius)), layers: wipe.layers, amount: wipe.amount,
            }.encode();
            if blob.len() <= MESSAGE_MAX {
                out.push(blob);
            }
        }
        if let Some(net) = self.wants.pop_first() {
            out.push(Msg::Want { net }.encode());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Bounds = Bounds { min: [-1.0; 3], max: [1.0; 3] };

    fn key(id: &str) -> SurfaceKey {
        SurfaceKey::Object("sample".into(), id.into())
    }

    fn state() -> SurfaceState {
        let mut s = SurfaceState::default();
        s.patch(&SurfacePatch {
            materials: vec![("skin".into(), Some(Material {
                layers: vec![Layer { name: "spot".into(), wipe: Some(0), ..Layer::default() }], ..Material::default()
            }))],
            strengths: vec![],
        }).unwrap();
        for x in [-0.5, 0.0, 0.5] {
            s.wipe_spot(1, [x, 0.1, 0.2], 0.4, 0.3, BOX).unwrap();
        }
        s
    }

    fn wipe(at: [f32; 3], amount: f32) -> WipeSpec {
        WipeSpec { spot: Some(Spot { at, radius: 0.2, space: Space::Rest }), layers: vec!["spot".into()], amount }
    }

    type Shown = BTreeMap<SurfaceKey, Arc<SurfaceState>>;

    /// A host and guests with links that may lose messages.
    #[derive(Default)]
    struct Game {
        states: Shown,
        host: HostShare,
        guests: BTreeMap<u8, (GuestShare, Shown)>,
        asked: Vec<(SurfaceKey, WipeSpec)>,
        sent: usize,
    }

    impl Game {
        fn step(&mut self, lose: impl Fn(usize) -> bool) {
            let ids = self.guests.keys().copied().collect();
            for (to, blob) in self.host.tick(TICK, &self.states, &ids) {
                assert!(blob.len() <= MESSAGE_MAX);
                self.sent += 1;
                if lose(self.sent) {
                    continue;
                }
                let msg = Msg::decode(&blob).expect("the host's own message");
                assert!(msg.from_host());
                let (share, shown) = self.guests.get_mut(&to).unwrap();
                if let Some((key, state, _)) = share.receive(msg) {
                    match state {
                        Some(s) => drop(shown.insert(key, s)),
                        None => drop(shown.remove(&key)),
                    }
                }
            }
            for (&id, (share, _)) in &mut self.guests {
                for blob in share.tick(TICK) {
                    let msg = Msg::decode(&blob).expect("a guest's own message");
                    assert!(!msg.from_host());
                    self.asked.extend(self.host.receive(id, &msg));
                }
            }
        }

        fn run(&mut self, steps: usize) {
            for _ in 0..steps {
                self.step(|_| false);
            }
        }

        fn agree(&self, guest: u8) -> bool {
            self.guests[&guest].1 == self.states
        }

        fn edit(&mut self, id: &str) -> &mut SurfaceState {
            Arc::make_mut(self.states.entry(key(id)).or_default())
        }
    }

    #[test]
    fn a_guest_sees_changes_as_small_differences() {
        let mut g = Game::default();
        g.guests.insert(1, Default::default());
        *g.edit("one") = state();
        g.run(5);
        assert!(g.agree(1));
        g.sent = 0;
        g.run(5);
        assert_eq!(g.sent, 0, "nothing new, nothing sent");
        g.edit("one").wipe_spot(1, [0.0, -0.5, 0.0], 0.15, 0.5, BOX).unwrap();
        g.run(1);
        assert_eq!(g.sent, 1, "one stroke, one message");
        assert!(g.agree(1));
        g.states.clear();
        g.run(1);
        assert!(g.agree(1));
        assert!(g.host.idle());
    }

    #[test]
    fn a_late_joiner_gets_all_of_it_while_it_changes() {
        let mut g = Game::default();
        g.guests.insert(1, Default::default());
        for i in 0..40 {
            *g.edit(&format!("o{i}")) = state();
        }
        g.run(60);
        assert!(g.agree(1));
        g.guests.insert(2, Default::default());
        for i in 0..80 {
            g.edit("o7").wipe_spot(1, [0.0, -0.9 + 0.02 * i as f32, 0.0], 0.1, 0.5, BOX).unwrap();
            g.run(1);
        }
        g.run(60);
        assert!(g.agree(1) && g.agree(2));
        g.guests.remove(&2);
        g.run(1);
        g.guests.insert(2, Default::default());
        g.run(60);
        assert!(g.agree(2), "back again, from nothing");
    }

    #[test]
    fn what_a_link_loses_is_asked_for_again() {
        let mut g = Game::default();
        g.guests.insert(1, Default::default());
        for i in 0..5 {
            *g.edit(&format!("o{i}")) = state();
        }
        for i in 0..60 {
            g.edit("o1").wipe_spot(1, [0.0, 0.0, -0.9 + 0.03 * i as f32], 0.1, 0.5, BOX).unwrap();
            g.step(|n| n % 3 == 0);
        }
        g.run(200);
        assert!(g.agree(1));
    }

    #[test]
    fn a_guests_strokes_reach_the_host_and_come_back() {
        let mut g = Game::default();
        g.guests.insert(1, Default::default());
        *g.edit("one") = state();
        g.run(5);
        let share = &mut g.guests.get_mut(&1).unwrap().0;
        for i in 0..10 {
            share.ask(key("one"), wipe([0.001 * i as f32, 0.5, 0.0], 0.05));
        }
        share.ask(key("one"), wipe([0.6, 0.5, 0.0], 0.05));
        share.ask(key("unknown"), wipe([0.6, 0.5, 0.0], 0.05));
        g.run(3);
        assert_eq!(g.asked.len(), 2, "ten close strokes are one");
        assert!((g.asked[0].1.amount - 0.5).abs() < 1e-5);
        for (k, w) in std::mem::take(&mut g.asked) {
            let s = w.spot.unwrap();
            let state = Arc::make_mut(g.states.get_mut(&k).unwrap());
            state.wipe_spot(1, s.at, s.radius, w.amount, BOX).unwrap();
        }
        g.run(2);
        assert!(g.agree(1));
    }

    #[test]
    fn a_guest_that_asks_for_all_again_and_again_gets_it_once() {
        let mut g = Game::default();
        g.guests.insert(1, Default::default());
        *g.edit("one") = state();
        g.run(5);
        for _ in 0..1000 {
            assert!(g.host.receive(1, &Msg::Want { net: 1 }).is_none());
        }
        assert!(g.host.players[&1].line.len() < 20);
        assert!(g.host.receive(9, &Msg::Want { net: 1 }).is_none(), "nobody");
        assert!(g.host.receive(1, &Msg::Want { net: 99 }).is_none());
    }

    #[test]
    fn bad_messages_are_refused() {
        let good = Msg::Wipe { net: 1, spot: Some(([0.0; 3], 0.1)), layers: vec!["spot".into()], amount: 0.5 };
        assert_eq!(Msg::decode(&good.encode()), Some(good.clone()));
        let bad = [
            Msg::Wipe { net: 0, spot: None, layers: vec!["a".into()], amount: 0.5 },
            Msg::Wipe { net: 1, spot: None, layers: vec!["a".into()], amount: f32::NAN },
            Msg::Wipe { net: 1, spot: None, layers: vec!["a".into()], amount: 2.0 },
            Msg::Wipe { net: 1, spot: None, layers: vec![], amount: 0.5 },
            Msg::Wipe { net: 1, spot: Some(([f32::INFINITY, 0.0, 0.0], 0.1)), layers: vec!["a".into()], amount: 0.5 },
            Msg::Wipe { net: 1, spot: Some(([0.0; 3], -1.0)), layers: vec!["a".into()], amount: 0.5 },
            Msg::Name { net: 1, key: SurfaceKey::Object("sample".into(), String::new()) },
            Msg::Part { net: 1, from: 2, to: 2, part: 0, parts: 1, bytes: vec![1] },
            Msg::Part { net: 1, from: 0, to: 1, part: 1, parts: 1, bytes: vec![1] },
            Msg::Part { net: 1, from: 0, to: 1, part: 0, parts: u16::MAX, bytes: vec![1] },
        ];
        for m in bad {
            assert_eq!(Msg::decode(&m.encode()), None, "{m:?}");
        }
        let blob = good.encode();
        for cut in 0..blob.len() {
            assert_eq!(Msg::decode(&blob[..cut]), None);
        }
        assert_eq!(Msg::decode(&vec![1; MESSAGE_MAX + 1]), None);
    }

    #[test]
    fn a_hostile_host_cannot_fill_a_guest() {
        let mut share = GuestShare::default();
        for net in 1..=2000 {
            share.receive(Msg::Name { net, key: key(&net.to_string()) });
        }
        assert_eq!(share.objects.len(), MAX_SHARED);
        let part = |part| Msg::Part { net: 1, from: 0, to: 1, part, parts: 200, bytes: vec![7; PART_BYTES] };
        for i in 0..200 {
            assert!(share.receive(part(i)).is_none());
        }
        assert!(share.objects[&1].coming.is_none());
        assert_eq!(share.objects[&1].count, 0);
        assert!(share.wants.contains(&1));
        assert!(share.receive(Msg::Heads { heads: (1..=2000).map(|n| (n, 9)).collect() }).is_none());
        assert!(share.wants.len() <= MAX_SHARED);
    }
}
