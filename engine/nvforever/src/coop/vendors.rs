//! One host stock per merchant, even with Shared Loot off (#6396).
use super::*;
use nvf_coop::vendor::{self as wire, BarterTerms, Body, Line, Vendor};
use nvf_play::menu::{model::{vendor, MenuModel}, ActiveMenu};
use nvf_play::{repair::RepairServices, script::ScriptState, sim::SimState};

// Bound the complete display as well as each reliable item.
const STOCK_MAX: usize = 8192;

/// What the guest's menu shows: the host's barter settings, the purse and the sale rows.
type Stock = (Option<BarterTerms>, i32, Vec<Line>);

struct Watch {
    merchant: u32,
    id: u32,
    sent: Option<Stock>,
    next: Option<usize>,
}

impl Watch {
    fn publish(&mut self, stock: Stock, mut tell: impl FnMut(Body) -> bool) {
        if self.next.is_none() {
            if self.sent.as_ref() == Some(&stock) { return; }
            self.sent = Some(stock);
            self.next = Some(0);
        }
        // Finish this exact snapshot before starting another. The guest already
        // holds the prefix, even if the underlying inventory has since changed.
        let Some((terms, caps, rows)) = &self.sent else { return };
        while let Some(start) = self.next {
            let end = (start + wire::LINES).min(rows.len());
            let last = end == rows.len();
            let barter = terms.filter(|_| last);
            if !tell(Body::Stock { repair: None, barter, caps: *caps, last, lines: rows[start..end].to_vec() }) { break; }
            self.next = (!last).then_some(end);
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pub inbox: Vec<(u8, Vendor)>,
    watching: BTreeMap<u8, Watch>,
    // A stream restart may repeat the last order. Keep its answer for this run.
    pub(super) answered: BTreeMap<u8, Vendor>,
    sweep: f32,
    open: Option<(u32, u32)>,
    stock: Vec<Line>,
    overflow: bool,
    retry_open: Option<f32>,
    new_host: bool,
    sent: Option<(u32, f32)>,
}

impl State {
    pub fn restart(&mut self, id: u8) {
        self.watching.remove(&id);
        self.inbox.retain(|(from, _)| *from != id);
        if id == 0 {
            self.open = None;
            self.stock.clear();
            self.overflow = false;
            self.retry_open = None;
            self.sent = None;
        }
    }

    pub fn left(&mut self, id: u8) {
        self.restart(id);
        if id == 0 { self.new_host = true; }
        self.answered.remove(&id);
    }

    fn append_stock(&mut self, lines: Vec<Line>, last: bool) -> Option<Vec<Line>> {
        self.overflow |= self.stock.len() + lines.len() > STOCK_MAX;
        if !self.overflow { self.stock.extend(lines); }
        if !last { return None; }
        if std::mem::take(&mut self.overflow) {
            self.stock.clear();
            return None;
        }
        Some(std::mem::take(&mut self.stock))
    }

    fn open_due(&self, now: f32) -> bool {
        self.open.is_none() || self.retry_open.is_some_and(|at| now >= at)
    }
}

fn send(link: &Link, to: Option<u8>, v: &Vendor) -> bool {
    link.send_reliable(to, wire::pack(v))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn tick(
    mut coop: ResMut<Coop>,
    sim: Option<ResMut<SimState>>,
    script: Option<ResMut<ScriptState>>,
    active: Option<ResMut<ActiveMenu>>,
    repair: Option<ResMut<RepairServices>>,
    tweaks: Option<Res<nvf_play::tweaks::TweakSettings>>,
    mut changed: MessageWriter<nvf_play::RefChanged>,
    // A reliable backlog can drain while every player has a menu open.
    time: Res<Time<Real>>,
) {
    let coop = &mut *coop;
    let (Some(mut sim), Some(mut script), Some(mut active), Some(mut repair)) =
        (sim, script, active, repair) else { return };
    let st = &mut coop.repl.vendors;
    let ended = coop.ended || matches!(coop.leaving, leave::Leaving::Ended { .. }) || coop.link.is_none();
    let new_host = std::mem::take(&mut st.new_host);
    if new_host || ended {
        // A replacement host has neither the old order's receipt nor its stock.
        // A plain stream reset keeps both the pending order and its number.
        if new_host || repair.vendor_request().is_some() {
            repair.restart_vendor(&mut sim, ended);
        }
        if let Some(m) = active.0.as_mut().filter(|m| {
            m.vendor_watch().is_some() && (new_host || m.vendor_request().is_some())
        }) {
            m.restart_vendor(&mut sim.world);
            vendor::refresh(m, &mut sim, &mut script);
        }
    }
    if ended || coop.host_restarting { return; }
    let Some(link) = coop.link.as_ref() else { return };
    let now = time.elapsed_secs();
    if !link.is_host() {
        if st.inbox.is_empty() && st.retry_open.is_none_or(|at| now < at)
            && st.open == active.0.as_ref().and_then(MenuModel::vendor_watch)
            && active.0.as_ref().and_then(MenuModel::vendor_request).is_none() && repair.vendor_request().is_none() {
            return;
        }
        guest(link, st, &mut sim, &mut script, &mut active, &mut repair, now);
        return;
    }
    if st.inbox.is_empty() && (st.watching.is_empty() || now < st.sweep) { return; }
    let near = |id: u8, merchant: u32, sim: &SimState, script: &ScriptState| {
        let Some((_, p)) = coop.peers.get(&id).filter(|p| !p.lost).and_then(|p| p.samples.back()) else { return false };
        let g = checks::Guest { space: space_of(p.place), feet: p.feet };
        let r = FormId(merchant);
        checks::vendor(&checks::SimWorld { sim, combat: None, phys: None }, &g, merchant)
            && script.rt.as_ref().is_some_and(|rt| !rt.game.is_dead(r) && !rt.game.starts_dead(r))
    };
    for (id, v) in std::mem::take(&mut st.inbox) {
        let merchant = v.merchant;
        match &v.body {
            Body::Close => {
                if st.watching.get(&id).is_some_and(|w| (w.merchant, w.id) == (merchant, v.id)) {
                    st.watching.remove(&id);
                }
                continue;
            }
            Body::Open { repair: true } => {
                // A one-shot quote uses the open's id. No barter watch or
                // transaction receipt is created for a price enquiry.
                let body = if near(id, merchant, &sim, &script) {
                    nvf_play::repair::host_terms(&mut script, &mut sim, FormId(merchant))
                        .map(|terms| Body::Stock { repair: Some(terms), barter: None, caps: 0, last: true, lines: vec![] })
                        .unwrap_or(Body::Refused)
                } else {
                    Body::Refused
                };
                send(link, Some(id), &Vendor { body, ..v });
                continue;
            }
            Body::Open { repair: false } => {
                if st.watching.get(&id).is_none_or(|w| (w.merchant, w.id) != (merchant, v.id)) {
                    st.watching.insert(id, Watch { merchant, id: v.id, sent: None, next: None });
                }
                continue;
            }
            Body::Trade { .. } | Body::Repair { .. } => {}
            _ => continue,
        }
        if let Some(prev) = st.answered.get(&id) {
            if prev.id == v.id {
                send(link, Some(id), prev);
                continue;
            }
            if v.id < prev.id { continue; }
        }
        let mut body = Body::Refused;
        if near(id, merchant, &sim, &script) {
            match &v.body {
                Body::Trade { .. } if st.watching.get(&id).is_some_and(|w| w.merchant == merchant && w.sent.is_some() && w.next.is_none()) => {
                    if let Some((goods, loose)) = vendor::host_trade(&mut script, &mut sim, &v, tweaks.as_deref()) {
                        for r in loose {
                            changed.write(nvf_play::RefChanged { bought: true, ..nvf_play::RefChanged::new(r.0) });
                        }
                        body = Body::Granted(goods);
                    }
                }
                Body::Repair { .. } if nvf_play::repair::host_repair(&mut script, &mut sim, &v).is_some() => {
                    body = Body::Granted(Vec::new());
                }
                _ => {}
            }
        }
        if matches!(body, Body::Granted(_)) && active.0.as_ref().is_some_and(|m| m.trade.is_some() && !m.coop) {
            // Also covers a different merchant sharing this container. Leave an
            // unrelated basket alone when its rows and payment are still available.
            if let Some(m) = active.0.as_mut() {
                let basket = |m: &MenuModel| m.trade.as_ref().map(|t| (t.offered.clone(), t.paid()));
                let before = basket(m);
                vendor::refresh(m, &mut sim, &mut script);
                if before != basket(m) {
                    m.invalidate_vendor_offer();
                    vendor::refresh(m, &mut sim, &mut script);
                }
            }
        }
        let answer = Vendor { body, ..v };
        send(link, Some(id), &answer);
        st.answered.insert(id, answer);
    }

    // Also catch trades by the host's own player, script changes and restocks.
    st.sweep = now + 0.25;
    st.watching.retain(|&id, w| {
        let (merchant, order) = (w.merchant, w.id);
        let tell = |body| send(link, Some(id), &Vendor { merchant, id: order, body });
        let stock = near(id, merchant, &sim, &script)
            .then(|| vendor::host_menu(&mut script, &mut sim, FormId(merchant), tweaks.as_deref())).flatten().map(|m| {
                let (caps, rows) = m.vendor_stock();
                (Some(m.barter_terms()).filter(BarterTerms::finite), caps, rows)
            });
        let Some(stock) = stock.filter(|(_, _, rows)| rows.len() <= STOCK_MAX) else {
            // If even the refusal won't fit, the guest still holds the prefix.
            // Keep its cursor in case the shop becomes available again first.
            return !tell(Body::Refused);
        };
        w.publish(stock, tell);
        true
    });
}

fn guest(link: &Link, st: &mut State, sim: &mut SimState, script: &mut ScriptState, active: &mut ActiveMenu, repair: &mut RepairServices, now: f32) {
    let watch = active.0.as_ref().and_then(MenuModel::vendor_watch);
    if st.open != watch {
        st.stock.clear();
        st.overflow = false;
        st.retry_open = None;
        if let Some((merchant, id)) = st.open {
            if send(link, None, &Vendor { merchant, id, body: Body::Close }) {
                st.open = None;
            }
        }
    }
    if let Some((merchant, id)) = watch {
        if st.open_due(now)
            && send(link, None, &Vendor { merchant, id, body: Body::Open { repair: false } }) {
            st.open = watch;
            st.retry_open = Some(now + 2.0);
        }
    }
    for (_, v) in std::mem::take(&mut st.inbox) {
        if Some((v.merchant, v.id)) == watch {
            let Some(m) = active.0.as_mut() else { continue };
            match v.body {
                Body::Stock { repair: None, barter, caps, last, lines } => {
                    st.retry_open = None;
                    let Some(rows) = st.append_stock(lines, last) else { continue };
                    m.show_vendor(caps, &rows, barter);
                }
                Body::Refused => {
                    st.retry_open = None;
                    st.stock.clear();
                    st.overflow = false;
                    m.show_vendor(0, &[], None);
                    m.status = Some("Vendor unavailable".into());
                }
                _ => continue,
            }
            vendor::refresh(m, sim, script);
        } else if matches!(v.body, Body::Granted(_) | Body::Refused | Body::Stock { repair: Some(_), .. }) {
            repair.vendor_answer(script, sim, &v);
            if let Some(m) = active.0.as_mut() {
                if let Some(a) = m.vendor_answer(&mut sim.world, &v) {
                    if let Some(rt) = script.rt.as_mut() {
                        if a.traded > 0 {
                            rt.game.count_stat(fnv_game::misc_stats::BARTER_AMOUNT_TRADED, f64::from(a.traded));
                        }
                        if !a.sold.is_empty() {
                            nvf_play::script::with_world(rt, sim, |rt| rt.game.sold(&a.sold));
                        }
                    }
                    vendor::refresh(m, sim, script);
                }
            }
        }
    }
    let request = active.0.as_ref().and_then(MenuModel::vendor_request).or_else(|| repair.vendor_request());
    if let Some(v) = request {
        // A malformed or local-only form would be dropped by the guard without
        // reaching the host's request handler. Do not lock the menu waiting for it.
        let forms = HostForms { forms: sim.forms, refs: sim.refs };
        if let Body::Trade { lines, .. } | Body::Repair { lines, .. } = &v.body {
            if lines.iter().any(|l| !forms.vendor_item(l.base) || !forms.item_data(l.base, &l.data)) {
                st.inbox.push((0, Vendor { merchant: v.merchant, id: v.id, body: Body::Refused }));
                return;
            }
        }
        if st.sent.is_none_or(|(id, retry)| v.id != id || now >= retry) && send(link, None, v) {
            st.sent = Some((v.id, now + 2.0));
        }
    } else {
        st.sent = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_vendor_retries_only_unanswered_opens() {
        let mut guest = State { open: Some((12, 7)), retry_open: Some(2.0), ..Default::default() };
        assert!(!guest.open_due(1.0));
        assert!(guest.open_due(2.0));
        guest.retry_open = None;
        assert!(!guest.open_due(4.0));
        guest.restart(0);
        assert!(guest.open_due(4.0));
    }

    #[test]
    fn shared_vendor_accepts_inventory_cards_and_only_carryable_lights() {
        use fnv_sim::forms::{BaseData, BaseForm, Item, ItemKind};
        let mut forms = fnv_sim::FormStore::default();
        forms.sigs.insert(FormId(40), *b"CCRD");
        forms.sigs.insert(FormId(41), *b"LIGH");
        forms.sigs.insert(FormId(42), *b"LIGH");
        let id = FormId(41);
        forms.bases.insert(id, BaseForm { id, sig: *b"LIGH", edid: None, name: None, script: None,
            prompt: None, voice_filter: false, data: BaseData::Item(Item::minimal(ItemKind::Light, Some(2), Some(1.0))) });
        let check = HostForms { forms: Box::leak(Box::new(forms)), refs: Box::leak(Box::default()) };
        assert!(check.vendor_item(40) && check.vendor_item(41));
        assert!(!check.vendor_item(42));
        assert!(!check.item(40) && !check.item(41));
    }

    #[test]
    fn shared_vendor_resumes_an_interrupted_snapshot_without_repeating_its_prefix() {
        let line = Line { base: 1, count: 1, data: Default::default() };
        let rows = vec![line; wire::LINES + 1];
        let terms = BarterTerms { no_selling: true, ..Default::default() };
        let mut w = Watch { merchant: 12, id: 7, sent: None, next: None };
        let mut guest = State::default();
        w.publish((Some(terms), 3, rows.clone()), |body| {
            let Body::Stock { barter, last, lines, .. } = body else { panic!() };
            assert_eq!(barter, last.then_some(terms));
            if last { return false; }
            assert!(guest.append_stock(lines, false).is_none());
            true
        });
        assert_eq!(w.next, Some(wire::LINES));
        let mut received = Vec::new();
        for _ in 0..2 {
            w.publish((None, 5, vec![]), |body| {
                let Body::Stock { barter, caps, last, lines, .. } = body else { panic!() };
                if let Some(list) = guest.append_stock(lines, last) { received.push((barter, caps, list)); }
                true
            });
        }
        assert_eq!(received, vec![(Some(terms), 3, rows), (None, 5, vec![])]);
    }

    #[test]
    fn shared_vendor_sends_the_stock_again_when_only_the_hosts_settings_change() {
        let mut w = Watch { merchant: 12, id: 7, sent: None, next: None };
        let mut heard = Vec::new();
        for no_selling in [false, false, true] {
            let terms = BarterTerms { no_selling, ..Default::default() };
            w.publish((Some(terms), 3, vec![]), |body| {
                let Body::Stock { barter, .. } = body else { panic!() };
                heard.push(barter.unwrap().no_selling);
                true
            });
        }
        assert_eq!(heard, [false, true]);
    }

    #[test]
    fn shared_vendor_bounds_unfinished_stock_and_recovers_at_the_next_snapshot() {
        let line = Line { base: 1, count: 1, data: Default::default() };
        let mut guest = State::default();
        for _ in 0..=STOCK_MAX / wire::LINES {
            assert!(guest.append_stock(vec![line; wire::LINES], false).is_none());
        }
        assert!(guest.stock.len() <= STOCK_MAX);
        assert!(guest.append_stock(vec![line], true).is_none());
        assert_eq!(guest.append_stock(vec![line], true), Some(vec![line]));
    }

    #[test]
    fn shared_vendor_only_a_change_of_host_cancels_the_order() {
        let mut guest = State::default();
        guest.restart(0);
        assert!(!guest.new_host);
        guest.left(0);
        assert!(guest.new_host);
    }
}
