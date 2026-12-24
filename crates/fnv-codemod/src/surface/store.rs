//! Every surface state of a running game: which handle shows which state, the writes waiting
//! for a place in rest space, and what the renderer has yet to hear.
//!
//! A state belongs to a [`SurfaceKey`] when its object is persistent; such a state is saved and
//! the host's is everyone's. Any other handle has a state of its own that lives as long as the
//! handle and stays on this machine. A co-op guest keeps the host's states beside its own.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use super::*;
use crate::modifiers::OwnerScope;

/// Objects with a state per mod, handles without a `persist_id` included.
pub const MAX_OBJECTS_PER_MOD: usize = 128;
/// Writes waiting for one object's places.
const MAX_WAITING: usize = 64;
/// Frames a place may take.
const WAIT_FRAMES: u32 = 120;

/// Where a write goes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Key(SurfaceKey),
    /// A handle that is no persistent object.
    Handle(HandleToken),
}

type States = BTreeMap<SurfaceKey, Arc<SurfaceState>>;

struct Waiting {
    op: SurfaceOp,
    request: Option<(u64, u32)>,
}

#[derive(Default)]
pub struct SurfaceStore {
    guest: bool,
    /// This game's own persistent objects.
    own: States,
    /// The host's, while a guest.
    host: States,
    loose: BTreeMap<HandleToken, (OwnerScope, Arc<SurfaceState>)>,
    mirrors: BTreeMap<HandleToken, (OwnerScope, String)>,
    /// What each drawn handle showed at the last [`Self::set_links`].
    links: BTreeMap<HandleToken, SurfaceKey>,
    changes: BTreeMap<HandleToken, Dirty>,
    waiting: BTreeMap<Place, VecDeque<Waiting>>,
    requests: Vec<SpaceRequest>,
    last_request: u64,
    writes: BTreeMap<String, usize>,
    asks: Vec<(SurfaceKey, WipeSpec)>,
}

fn dropped(what: &str) {
    tracing::warn!("codemod[surface]: a write was dropped: {what}");
}

impl SurfaceStore {
    /// Whether anything has to be looked at each frame.
    pub fn active(&self) -> bool {
        !(self.own.is_empty() && self.host.is_empty() && self.loose.is_empty() && self.mirrors.is_empty()
            && self.changes.is_empty() && self.waiting.is_empty() && self.writes.is_empty() && self.asks.is_empty())
    }

    fn shared(&self) -> &States {
        if self.guest { &self.host } else { &self.own }
    }

    /// The states of persistent objects of this game's own world.
    pub fn own(&self) -> &States {
        &self.own
    }

    /// Where a handle's writes go; `key` is its persistent object, if it is one.
    pub fn place(&self, token: HandleToken, key: Option<SurfaceKey>) -> Place {
        match (key, self.mirrors.get(&token)) {
            (Some(key), _) => Place::Key(key),
            (None, Some((owner, id))) => Place::Key(SurfaceKey::Object(owner.mod_id.to_string(), id.clone())),
            (None, None) => Place::Handle(token),
        }
    }

    pub fn get(&self, place: &Place) -> Option<&Arc<SurfaceState>> {
        match place {
            Place::Key(key) => self.shared().get(key),
            Place::Handle(token) => self.loose.get(token).map(|(_, s)| s),
        }
    }

    /// Guests take part in one co-op game at a time: whatever was the last host's goes.
    pub fn set_guest(&mut self, guest: bool) {
        if self.guest == guest {
            return;
        }
        self.note_shared(|_| Dirty::GONE);
        self.guest = guest;
        self.host.clear();
        self.waiting.clear();
        self.requests.clear();
        self.asks.clear();
        self.note_shared(|_| Dirty::ALL);
    }

    fn note_shared(&mut self, dirty: impl Fn(&SurfaceKey) -> Dirty) {
        let shown: Vec<_> = self.links.iter().filter(|(_, k)| self.shared().contains_key(k))
            .map(|(&t, k)| (t, dirty(k))).collect();
        for (token, dirty) in shown {
            self.note(token, dirty);
        }
    }

    fn note(&mut self, token: HandleToken, dirty: Dirty) {
        if dirty.any() {
            let was = self.changes.get(&token).copied();
            self.changes.insert(token, was.map_or(dirty, |was| was.then(dirty)));
        }
    }

    fn note_place(&mut self, place: &Place, dirty: Dirty) {
        match place {
            Place::Handle(token) => self.note(*token, dirty),
            Place::Key(key) => {
                let tokens: Vec<_> = self.links.iter().filter(|(_, k)| *k == key).map(|(&t, _)| t).collect();
                for token in tokens {
                    self.note(token, dirty);
                }
            }
        }
    }

    /// Once a frame while [`Self::active`]: the persistent object behind each drawn handle, and
    /// every persistent object there is, drawn or not. A state whose object is gone goes too.
    pub fn set_links(&mut self, mut links: BTreeMap<HandleToken, SurfaceKey>, alive: &BTreeSet<SurfaceKey>) {
        for (&token, (owner, id)) in &self.mirrors {
            links.entry(token).or_insert_with(|| SurfaceKey::Object(owner.mod_id.to_string(), id.clone()));
        }
        if !self.guest {
            self.own.retain(|key, _| alive.contains(key));
        }
        let tokens: BTreeSet<_> = links.keys().chain(self.links.keys()).copied().collect();
        let old = std::mem::replace(&mut self.links, links);
        for token in tokens {
            let (was, is) = (old.get(&token), self.links.get(&token));
            if was == is {
                continue;
            }
            if is.is_some_and(|key| self.shared().contains_key(key)) {
                self.note(token, Dirty::ALL);
            } else if was.is_some() && !self.loose.contains_key(&token) {
                self.note(token, Dirty::GONE);
            }
        }
        self.writes.clear();
        self.expire();
    }

    /// A handle was released.
    pub fn release(&mut self, token: HandleToken) {
        self.loose.remove(&token);
        self.mirrors.remove(&token);
        self.links.remove(&token);
        self.changes.remove(&token);
        self.waiting.remove(&Place::Handle(token));
    }

    /// A mod's instance ended: everything held by its handles goes. States of persistent
    /// objects stay with the objects.
    pub fn retire(&mut self, owner: &OwnerScope) {
        let tokens: Vec<_> = self.loose.iter().filter(|(_, (o, _))| o == owner).map(|(&t, _)| t)
            .chain(self.mirrors.iter().filter(|(_, (o, _))| o == owner).map(|(&t, _)| t))
            .collect();
        for token in tokens {
            self.release(token);
        }
    }

    pub fn take_changes(&mut self) -> Vec<SurfaceChange> {
        std::mem::take(&mut self.changes).into_iter().map(|(token, dirty)| SurfaceChange { token, dirty }).collect()
    }

    pub fn take_requests(&mut self) -> Vec<SpaceRequest> {
        std::mem::take(&mut self.requests)
    }

    /// Guest: wipes for the host to do.
    pub fn take_asks(&mut self) -> Vec<(SurfaceKey, WipeSpec)> {
        std::mem::take(&mut self.asks)
    }

    // ---- Saves -------------------------------------------------------------------------

    /// A loaded game: these states and nothing from before but, on a guest, the host's.
    pub fn restore(&mut self, states: States) {
        *self = Self { guest: self.guest, own: states, host: std::mem::take(&mut self.host), last_request: self.last_request, ..Self::default() };
    }

    // ---- Co-op -------------------------------------------------------------------------

    /// Guest: the host's word on one object.
    pub fn receive(&mut self, key: SurfaceKey, state: Option<Arc<SurfaceState>>, dirty: Dirty) {
        if !self.guest {
            return;
        }
        let place = Place::Key(key.clone());
        match state.filter(|s| !s.is_empty()) {
            Some(state) => {
                self.host.insert(key, state);
                self.note_place(&place, dirty);
            }
            None => {
                if self.host.remove(&key).is_some() {
                    self.note_place(&place, Dirty::GONE);
                }
            }
        }
    }

    // ---- Writes ------------------------------------------------------------------------

    /// Whether `op` can be done after `staged`, the calls made and not yet committed. For a new
    /// mark, its id; none on a guest, which may only wipe.
    pub fn check(&mut self, owner: &OwnerScope, place: &Place, staged: &[SurfaceOp], op: &SurfaceOp) -> Result<Option<u32>, SurfaceError> {
        let writes = self.writes.entry(owner.mod_id.to_string()).or_default();
        *writes += 1;
        if *writes > MAX_WRITES_PER_FRAME {
            return Err(format!("at most {MAX_WRITES_PER_FRAME} surface writes a frame").into());
        }
        if let SurfaceOp::Mirror(id) = op {
            if let Some(id) = id {
                crate::phase2d::validate_object(id, None)?;
            }
            return Ok(None);
        }
        if self.guest && matches!(place, Place::Key(_)) && !matches!(op, SurfaceOp::Wipe(_)) {
            return Err(SurfaceError::new(SurfaceErrorKind::Denied, "the object is the host's: send the host a message"));
        }
        if self.get(place).is_none() && self.objects_of(owner) >= MAX_OBJECTS_PER_MOD {
            return Err(format!("at most {MAX_OBJECTS_PER_MOD} objects with a surface").into());
        }
        let mut state = self.get(place).map(|s| SurfaceState::clone(s)).unwrap_or_default();
        for op in self.waiting.get(place).into_iter().flatten().map(|w| &w.op).chain(staged) {
            // These were checked when they were made.
            let _ = preview(&mut state, op);
        }
        preview(&mut state, op)
    }

    fn objects_of(&self, owner: &OwnerScope) -> usize {
        self.shared().keys().filter(|k| matches!(k, SurfaceKey::Object(m, _) if m == owner.mod_id.as_ref())).count()
            + self.loose.values().filter(|(o, _)| o.mod_id == owner.mod_id).count()
    }

    /// Do `op`, now or once its place is known.
    pub fn write(&mut self, owner: &OwnerScope, place: Place, op: SurfaceOp) {
        if let SurfaceOp::Mirror(id) = op {
            let Place::Handle(token) = place else { return };
            self.mirror(owner, token, id);
            return;
        }
        if let Place::Handle(token) = place {
            self.loose.entry(token).or_insert_with(|| (owner.clone(), Arc::default()));
        }
        self.enqueue(place, op);
    }

    /// Host: a guest's wipe on one of the host's objects. Whether it can be done.
    pub fn wipe_for_guest(&mut self, key: SurfaceKey, wipe: WipeSpec) -> bool {
        let op = SurfaceOp::Wipe(wipe);
        let fits = !self.guest && self.own.get(&key).is_some_and(|state| {
            preview(&mut SurfaceState::clone(state), &op).is_ok()
        });
        if fits {
            self.enqueue(Place::Key(key), op);
        }
        fits
    }

    fn enqueue(&mut self, place: Place, op: SurfaceOp) {
        let line = self.waiting.entry(place.clone()).or_default();
        if line.len() >= MAX_WAITING {
            dropped("too many wait for their place on one object");
            return;
        }
        line.push_back(Waiting { op, request: None });
        self.advance(&place);
    }

    /// `token` shows the persistent object `id` of its mod, or itself again.
    pub fn mirror(&mut self, owner: &OwnerScope, token: HandleToken, id: Option<String>) {
        self.waiting.remove(&Place::Handle(token));
        let had = self.loose.remove(&token).is_some();
        match id {
            Some(id) => {
                let key = SurfaceKey::Object(owner.mod_id.to_string(), id.clone());
                self.mirrors.insert(token, (owner.clone(), id));
                let shown = self.shared().contains_key(&key);
                let was = self.links.insert(token, key);
                if shown {
                    self.note(token, Dirty::ALL);
                } else if had || was.is_some() {
                    self.note(token, Dirty::GONE);
                }
            }
            None => {
                if self.mirrors.remove(&token).is_some() {
                    self.links.remove(&token);
                    self.note(token, Dirty::GONE);
                }
            }
        }
    }

    fn drawn(&self, place: &Place) -> Option<HandleToken> {
        match place {
            Place::Handle(token) => Some(*token),
            Place::Key(key) => self.links.iter().find(|(_, k)| *k == key).map(|(&t, _)| t),
        }
    }

    /// Work off `place`'s line up to the first write that has to wait.
    fn advance(&mut self, place: &Place) {
        loop {
            let Some(first) = self.waiting.get(place).and_then(VecDeque::front) else {
                self.waiting.remove(place);
                break;
            };
            if first.request.is_some() {
                break;
            }
            let has_grid = self.get(place).is_some_and(|s| s.wipe.as_ref().is_some_and(|g| g.local.is_some()));
            // A guest sends rest-space spots as they are; the host has the bounds.
            let guest = self.guest && matches!(place, Place::Key(_));
            let ask = match &first.op {
                SurfaceOp::Wipe(WipeSpec { spot: Some(s), .. }) if s.space == Space::World => Some((Some(s.at), None)),
                SurfaceOp::Wipe(WipeSpec { spot: Some(_), .. }) if !has_grid && !guest => Some((None, None)),
                SurfaceOp::Add { mark, space: Space::World } => Some((Some(mark.at), Some(mark.normal))),
                _ => None,
            };
            let Some((at, normal)) = ask else {
                self.finish_first(place, None);
                continue;
            };
            let Some(token) = self.drawn(place) else {
                dropped("its object is not drawn");
                self.drop_first(place);
                continue;
            };
            self.last_request += 1;
            let id = self.last_request;
            self.requests.push(SpaceRequest { id, token, at, normal });
            if let Some(first) = self.waiting.get_mut(place).and_then(VecDeque::front_mut) {
                first.request = Some((id, WAIT_FRAMES));
            }
            break;
        }
        self.settle(place);
    }

    /// The renderer's answer to one request: the place, or why there is none.
    pub fn answer(&mut self, id: u64, hit: Result<SpaceHit, String>) {
        let Some(place) = self.waiting.iter()
            .find(|(_, line)| line.front().is_some_and(|w| w.request.is_some_and(|(r, _)| r == id)))
            .map(|(place, _)| place.clone())
        else { return };
        let whole = |h: &SpaceHit| h.bounds.validate().is_ok() && h.per_unit.is_finite() && h.per_unit > 0.0;
        match hit.and_then(|h| if whole(&h) { Ok(h) } else { Err("its model has no size".to_owned()) }) {
            Ok(hit) => self.finish_first(&place, Some(hit)),
            Err(why) => {
                dropped(&why);
                self.drop_first(&place);
            }
        }
        self.advance(&place);
    }

    fn expire(&mut self) {
        let mut late = Vec::new();
        for (place, line) in &mut self.waiting {
            if let Some((_, frames)) = line.front_mut().and_then(|w| w.request.as_mut()) {
                *frames -= 1;
                if *frames == 0 {
                    late.push(place.clone());
                }
            }
        }
        for place in late {
            dropped("nobody placed it in time");
            self.drop_first(&place);
            self.advance(&place);
        }
    }

    fn drop_first(&mut self, place: &Place) {
        if let Some(line) = self.waiting.get_mut(place) {
            line.pop_front();
        }
    }

    fn finish_first(&mut self, place: &Place, hit: Option<SpaceHit>) {
        let Some(mut op) = self.waiting.get_mut(place).and_then(VecDeque::pop_front).map(|w| w.op) else { return };
        if let Some(hit) = &hit {
            match &mut op {
                SurfaceOp::Wipe(WipeSpec { spot: Some(s), .. }) if s.space == Space::World => {
                    *s = Spot { at: hit.at, radius: s.radius * hit.per_unit, space: Space::Rest };
                }
                SurfaceOp::Add { mark, space } if *space == Space::World => {
                    mark.at = hit.at;
                    mark.normal = direction(hit.normal).unwrap_or(mark.normal);
                    mark.size *= hit.per_unit;
                    if mark.parts.is_empty() {
                        mark.parts = hit.mark_parts();
                    }
                    *space = Space::Rest;
                }
                _ => {}
            }
        }
        if self.guest {
            if let Place::Key(key) = place {
                if let SurfaceOp::Wipe(spec) = op {
                    self.asks.push((key.clone(), spec));
                }
                return;
            }
        }
        if op == SurfaceOp::Set(None) {
            self.forget(place);
            return;
        }
        let state = match place {
            Place::Key(key) => self.own.entry(key.clone()).or_default(),
            Place::Handle(token) => match self.loose.get_mut(token) {
                Some((_, state)) => state,
                None => return,
            },
        };
        match perform(Arc::make_mut(state), &op, hit.map(|h| h.bounds)) {
            Ok(dirty) => self.note_place(place, dirty),
            Err(e) => dropped(&e.message),
        }
    }

    fn forget(&mut self, place: &Place) {
        let had = match place {
            Place::Key(key) => self.own.remove(key).is_some(),
            Place::Handle(token) => self.loose.remove(token).is_some_and(|(_, s)| !s.is_empty()),
        };
        if had {
            self.note_place(place, Dirty::GONE);
        }
    }

    /// A state with nothing in it, and no write on its way, is none.
    fn settle(&mut self, place: &Place) {
        if self.waiting.contains_key(place) || (self.guest && matches!(place, Place::Key(_))) {
            return;
        }
        if self.get(place).is_some_and(|s| s.is_empty()) {
            let told = self.drawn(place).is_some_and(|t| self.changes.contains_key(&t));
            match place {
                Place::Key(key) => drop(self.own.remove(key)),
                Place::Handle(token) => drop(self.loose.remove(token)),
            }
            if told {
                self.note_place(place, Dirty::GONE);
            }
        }
    }
}

/// `op` on `state`, everything in rest space.
fn perform(state: &mut SurfaceState, op: &SurfaceOp, bounds: Option<Bounds>) -> Result<Dirty, SurfaceError> {
    match op {
        SurfaceOp::Set(Some(patch)) => state.patch(patch),
        SurfaceOp::Set(None) => {
            *state = SurfaceState::default();
            Ok(Dirty::GONE)
        }
        SurfaceOp::Wipe(WipeSpec { spot: None, layers, amount }) => state.wipe_all(layers, *amount),
        SurfaceOp::Wipe(WipeSpec { spot: Some(spot), layers, amount }) => {
            let (groups, _) = state.groups(layers)?;
            let had = state.wipe.as_ref().and_then(|g| g.local.as_ref()).map(|l| l.bounds);
            let bounds = had.or(bounds).ok_or_else(|| "the model's box is not known".to_string())?;
            state.wipe_spot(groups, spot.at, spot.radius, *amount, bounds)
        }
        SurfaceOp::Add { mark, .. } => state.add_mark(mark.clone()).map(|(_, dirty)| dirty),
        SurfaceOp::SetMark { id, patch } => state.set_mark(*id, patch),
        SurfaceOp::Remove(filter) => state.remove_marks(filter),
        SurfaceOp::Mirror(_) => Ok(Dirty::default()),
    }
}

/// `op` on a copy, as far as it can be told before its place is known. The id of a new mark.
fn preview(state: &mut SurfaceState, op: &SurfaceOp) -> Result<Option<u32>, SurfaceError> {
    match op {
        SurfaceOp::Wipe(spec) => {
            spec.validate()?;
            let (groups, loose) = state.groups(&spec.layers)?;
            if spec.spot.is_some() && (loose || groups == 0) {
                return Err("a layer without a wipe group can only be wiped as a whole".to_string().into());
            }
            Ok(None)
        }
        SurfaceOp::Add { mark, space } => {
            let mut mark = mark.clone();
            mark.id = 0;
            if *space == Space::World {
                mark.at.iter().try_for_each(|&c| within(c, -1e7, 1e7, "mark position"))?;
                mark.at = [0.0; 3];
            }
            state.add_mark(mark).map(|(id, _)| Some(id))
        }
        op => perform(state, op, None).map(|_| None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modifiers::{InstanceGeneration, SessionEpoch, TierKind};

    const BOX: Bounds = Bounds { min: [-1.0; 3], max: [1.0; 3] };
    const HIT: SpaceHit = SpaceHit { at: [0.5, 0.0, 0.0], normal: [0.0, 2.0, 0.0], per_unit: 0.01, bounds: BOX, parts: Vec::new() };

    fn owner(id: &str) -> OwnerScope {
        OwnerScope::new(SessionEpoch(1), id, InstanceGeneration(1), TierKind::Gameplay)
    }

    fn token(n: u64) -> HandleToken {
        HandleToken::new(n).unwrap()
    }

    fn key(id: &str) -> SurfaceKey {
        SurfaceKey::Object("sample".into(), id.into())
    }

    fn place(id: &str) -> Place {
        Place::Key(key(id))
    }

    fn look() -> SurfaceOp {
        let layer = |name: &str, wipe| Layer { name: name.into(), wipe, ..Layer::default() };
        SurfaceOp::Set(Some(SurfacePatch {
            materials: vec![("skin".into(), Some(Material { layers: vec![layer("spot", Some(0)), layer("all", None)], ..Material::default() }))],
            layers: vec![],
        }))
    }

    fn spot(space: Space) -> SurfaceOp {
        SurfaceOp::Wipe(WipeSpec { spot: Some(Spot { at: [500.0, 0.0, 0.0], radius: 30.0, space }), layers: vec!["spot".into()], amount: 0.5 })
    }

    fn whole(layer: &str, amount: f32) -> SurfaceOp {
        SurfaceOp::Wipe(WipeSpec { spot: None, layers: vec![layer.into()], amount })
    }

    fn mark(id: u32) -> SurfaceOp {
        SurfaceOp::Add {
            mark: Mark { id, sheet: "assets/m.png".into(), grid: [1, 1], cell: [0, 0], at: [9.0; 3], normal: [0.0, 0.0, 1.0], angle: 0.0, size: 5.0, strength: 1.0, normal_map: None, orm: None, parts: vec![], area: None, background: None, tint: None, brightness: 1.0, painted: false },
            space: Space::World,
        }
    }

    /// The object `one` drawn by handle 1.
    fn drawn() -> SurfaceStore {
        let mut s = SurfaceStore::default();
        link(&mut s, &[(1, "one")], &["one"]);
        s
    }

    fn link(s: &mut SurfaceStore, links: &[(u64, &str)], alive: &[&str]) {
        s.set_links(links.iter().map(|&(t, id)| (token(t), key(id))).collect(), &alive.iter().map(|id| key(id)).collect());
    }

    fn one_change(s: &mut SurfaceStore) -> Dirty {
        let changes = s.take_changes();
        assert_eq!(changes.len(), 1, "{changes:?}");
        changes[0].dirty
    }

    #[test]
    fn unused_it_is_idle() {
        let mut s = drawn();
        assert!(!s.active());
        assert!(s.take_changes().is_empty() && s.take_requests().is_empty());
        s.write(&owner("sample"), place("one"), look());
        assert!(s.active());
        s.write(&owner("sample"), place("one"), SurfaceOp::Set(None));
        assert_eq!(one_change(&mut s), Dirty::GONE);
        assert!(!s.active(), "and idle again");
    }

    #[test]
    fn a_state_follows_its_object_from_handle_to_handle() {
        let mut s = drawn();
        s.write(&owner("sample"), place("one"), look());
        assert!(one_change(&mut s).look);
        link(&mut s, &[], &["one"]);
        assert_eq!(one_change(&mut s), Dirty::GONE);
        link(&mut s, &[(2, "one")], &["one"]);
        assert_eq!(s.take_changes(), [SurfaceChange { token: token(2), dirty: Dirty::ALL }]);
        link(&mut s, &[(2, "one")], &["one"]);
        assert!(s.take_changes().is_empty());
        link(&mut s, &[], &[]);
        assert!(s.own().is_empty(), "the object is gone for good");
    }

    #[test]
    fn a_world_point_waits_for_the_renderer_and_keeps_the_order() {
        let (mut s, me) = (drawn(), owner("sample"));
        s.write(&me, place("one"), look());
        assert_eq!(s.check(&me, &place("one"), &[], &mark(0)).unwrap(), Some(1));
        s.write(&me, place("one"), mark(1));
        assert_eq!(s.check(&me, &place("one"), &[], &mark(0)).unwrap(), Some(2), "a waiting mark counts");
        assert_eq!(s.check(&me, &place("one"), &[mark(2)], &mark(0)).unwrap(), Some(3), "and one made in this call");
        s.write(&me, place("one"), SurfaceOp::Remove(MarkFilter::All));
        s.write(&me, place("one"), spot(Space::World));
        let asked = s.take_requests();
        assert_eq!(asked.len(), 1, "one at a time");
        assert_eq!((asked[0].at, asked[0].normal), (Some([9.0; 3]), Some([0.0, 0.0, 1.0])));
        s.answer(asked[0].id + 1, Ok(HIT));
        assert!(s.get(&place("one")).unwrap().marks.is_empty(), "not its answer");
        s.answer(asked[0].id, Ok(HIT));
        assert!(s.get(&place("one")).unwrap().marks.is_empty(), "added, then removed");
        assert_eq!(s.get(&place("one")).unwrap().last_mark, 1);
        let asked = s.take_requests();
        s.answer(asked[0].id, Ok(HIT));
        let state = s.get(&place("one")).unwrap();
        assert_eq!(state.wipe.as_ref().unwrap().local.as_ref().unwrap().bounds, BOX);
        s.write(&me, place("one"), spot(Space::Rest));
        assert!(s.take_requests().is_empty(), "with a grid, a rest point needs nobody");
    }

    #[test]
    fn a_placed_mark_is_in_the_models_own_units() {
        let mut s = drawn();
        s.write(&owner("sample"), place("one"), mark(1));
        let id = s.take_requests()[0].id;
        s.answer(id, Ok(HIT));
        let m = &s.get(&place("one")).unwrap().marks[0];
        assert_eq!((m.at, m.normal), (HIT.at, [0.0, 1.0, 0.0]));
        assert!((m.size - 0.05).abs() < 1e-6);
    }

    #[test]
    fn a_point_nobody_places_is_dropped_and_the_rest_goes_on() {
        let (mut s, me) = (drawn(), owner("sample"));
        s.write(&me, place("one"), mark(1));
        s.write(&me, place("one"), look());
        assert!(s.get(&place("one")).is_none());
        for _ in 0..WAIT_FRAMES {
            link(&mut s, &[(1, "one")], &["one"]);
        }
        let state = s.get(&place("one")).unwrap();
        assert!(state.marks.is_empty() && !state.materials.is_empty());
        s.write(&me, place("one"), mark(1));
        let id = s.take_requests().pop().unwrap().id;
        s.answer(id, Err("nothing there".into()));
        assert!(s.get(&place("one")).unwrap().marks.is_empty());
        link(&mut s, &[], &["one"]);
        s.write(&me, place("one"), mark(1));
        assert!(s.take_requests().is_empty(), "not drawn: nobody to ask");
    }

    #[test]
    fn a_bad_call_is_refused_before_it_is_made() {
        let (mut s, me) = (drawn(), owner("sample"));
        let kind = |r: Result<Option<u32>, SurfaceError>| r.unwrap_err().kind;
        assert_eq!(kind(s.check(&me, &place("one"), &[], &spot(Space::Rest))), SurfaceErrorKind::NotFound);
        assert!(s.check(&me, &place("one"), &[look()], &spot(Space::Rest)).is_ok(), "the look is in the same call");
        s.write(&me, place("one"), look());
        let loose = SurfaceOp::Wipe(WipeSpec { spot: Some(Spot { at: [0.0; 3], radius: 1.0, space: Space::Rest }), layers: vec!["all".into()], amount: 0.1 });
        assert_eq!(kind(s.check(&me, &place("one"), &[], &loose)), SurfaceErrorKind::Invalid);
        assert!(s.check(&me, &place("one"), &[], &whole("all", 0.1)).is_ok());
        assert_eq!(kind(s.check(&me, &place("one"), &[], &SurfaceOp::Remove(MarkFilter::Id(1)))), SurfaceErrorKind::NotFound);
        for _ in 0..MAX_WRITES_PER_FRAME {
            let _ = s.check(&me, &place("one"), &[], &whole("all", 0.1));
        }
        assert_eq!(kind(s.check(&me, &place("one"), &[], &whole("all", 0.1))), SurfaceErrorKind::Invalid);
        assert!(s.check(&owner("other"), &Place::Handle(token(7)), &[], &look()).is_ok(), "each mod its own count");
        link(&mut s, &[(1, "one")], &["one"]);
        assert!(s.check(&me, &place("one"), &[], &whole("all", 0.1)).is_ok(), "a new frame");
    }

    #[test]
    fn a_mod_has_so_many_objects() {
        let (mut s, me) = (SurfaceStore::default(), owner("sample"));
        for i in 1..=MAX_OBJECTS_PER_MOD as u64 {
            s.write(&me, Place::Handle(token(i)), look());
        }
        assert!(s.check(&me, &Place::Handle(token(1)), &[], &look()).is_ok());
        assert!(s.check(&me, &Place::Handle(token(999)), &[], &look()).is_err());
    }

    #[test]
    fn a_plain_handle_keeps_its_own_state_until_it_goes() {
        let (mut s, me) = (SurfaceStore::default(), owner("sample"));
        for t in [5, 6] {
            s.write(&me, Place::Handle(token(t)), look());
        }
        assert!(s.own().is_empty(), "not for a save, not for a guest");
        s.release(token(5));
        assert!(s.get(&Place::Handle(token(5))).is_none());
        s.retire(&owner("other"));
        assert!(s.get(&Place::Handle(token(6))).is_some());
        s.retire(&me);
        assert!(!s.active());
    }

    #[test]
    fn a_guest_shows_the_hosts_state_and_asks_it_to_wipe() {
        let (mut s, me) = (drawn(), owner("sample"));
        s.write(&me, place("one"), look());
        s.take_changes();
        s.set_guest(true);
        assert_eq!(one_change(&mut s), Dirty::GONE);
        assert_eq!(s.check(&me, &place("one"), &[], &look()).unwrap_err().kind, SurfaceErrorKind::Denied);

        let mut host = SurfaceStore::default();
        host.write(&me, place("far"), look());
        let state = host.get(&place("far")).unwrap().clone();
        // The guest's own copy of the thing, told whose state it shows.
        s.write(&me, Place::Handle(token(8)), SurfaceOp::Mirror(Some("far".into())));
        s.receive(key("far"), Some(state), Dirty::ALL);
        assert_eq!(s.take_changes(), [SurfaceChange { token: token(8), dirty: Dirty::ALL }]);
        let at = s.place(token(8), None);
        assert_eq!(at, place("far"));
        assert!(s.check(&me, &at, &[], &spot(Space::World)).is_ok());
        s.write(&me, at.clone(), spot(Space::World));
        s.write(&me, at.clone(), whole("all", 0.25));
        let before = s.get(&at).unwrap().clone();
        let id = s.take_requests()[0].id;
        s.answer(id, Ok(HIT));
        let asks = s.take_asks();
        assert_eq!(asks.len(), 2);
        assert_eq!(asks[0].0, key("far"));
        let sent = asks[0].1.spot.unwrap();
        assert_eq!((sent.at, sent.space), (HIT.at, Space::Rest));
        assert!((sent.radius - 0.3).abs() < 1e-6);
        assert_eq!(asks[1].1.spot, None);
        assert_eq!(s.get(&at), Some(&before), "nothing changes until the host says so");

        s.receive(key("far"), None, Dirty::GONE);
        assert_eq!(one_change(&mut s), Dirty::GONE);
        s.set_guest(false);
        assert_eq!(one_change(&mut s), Dirty::ALL, "its own world is as it was");
        assert!(s.get(&place("one")).is_some());
    }

    #[test]
    fn the_host_does_only_what_fits_for_a_guest() {
        let (mut s, me) = (drawn(), owner("sample"));
        let SurfaceOp::Wipe(good) = whole("all", 0.25) else { unreachable!() };
        assert!(!s.wipe_for_guest(key("one"), good.clone()), "no state yet");
        s.write(&me, place("one"), look());
        assert!(s.wipe_for_guest(key("one"), good.clone()));
        assert_eq!(s.get(&place("one")).unwrap().materials["skin"].layers[1].strength, 0.75);
        assert!(!s.wipe_for_guest(key("one"), WipeSpec { layers: vec!["none".into()], ..good.clone() }));
        assert!(!s.wipe_for_guest(key("two"), good));
        assert_eq!(s.own().len(), 1);
    }

    #[test]
    fn a_loaded_game_starts_clean() {
        let (mut s, me) = (drawn(), owner("sample"));
        s.write(&me, place("one"), look());
        s.write(&me, Place::Handle(token(9)), look());
        let saved = s.own().clone();
        s.restore(saved);
        assert!(s.get(&Place::Handle(token(9))).is_none());
        link(&mut s, &[(3, "one")], &["one"]);
        assert_eq!(s.take_changes(), [SurfaceChange { token: token(3), dirty: Dirty::ALL }]);
        s.restore(BTreeMap::new());
        assert!(!s.active());
    }
}
