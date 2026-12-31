//! One reliable request per basket, never split into independently payable parts.
//! Only stock displays span items. See docs/spec-notes/coop-guest-services.md §4.
use crate::repl::{kind, ItemData, Reader};

/// [design] 48 lines of at most 20 bytes plus the header fit in rel::ITEM_MAX.
pub const LINES: usize = 48;

/// Positive counts are purchases, negative counts sales. Other lists are positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub base: u32,
    pub count: i32,
    pub data: ItemData,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Vendor {
    pub merchant: u32,
    /// The open being shown or the transaction being answered.
    pub id: u32,
    pub body: Body,
}

/// The host's inputs to the shared repair formula. The guest supplies its
/// own Barter skill and the worn item's condition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RepairTerms {
    pub skill: f32,
    pub cost_mult: f32,
    pub discount: f32,
    pub any_armor: bool,
}

/// The host's Barter Prices by Kind: armor, weapon, aid, ammo, misc, weapon mod.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KindMults {
    pub sell: [f32; 6],
    pub buy: [f32; 6],
    pub water_unscaled: bool,
}

/// The host's own barter settings, which it prices and checks an order with. The
/// guest's menu shows them in place of its own (optional feature 10692).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BarterTerms {
    pub kinds: Option<KindMults>,
    /// The price of a worthless thing; 0 leaves it free.
    pub free_price: f32,
    /// A script's price multipliers, buying and selling.
    pub script_mults: [Option<f32>; 2],
    /// The merchant buys only what its list says it deals in.
    pub keeps_to_list: bool,
    pub no_selling: bool,
}

impl BarterTerms {
    /// Whether the terms can be sent: a number that is not finite prices nothing.
    pub fn finite(&self) -> bool {
        self.kinds.iter().flat_map(|k| k.sell.iter().chain(&k.buy))
            .chain([&self.free_price]).chain(self.script_mults.iter().flatten()).all(|v| v.is_finite())
    }

    /// A flags byte, the price of a worthless thing, then what the flags name.
    fn write(&self, b: &mut Vec<u8>) {
        let [buy, sell] = self.script_mults;
        let flags = [self.kinds.is_some(), self.kinds.is_some_and(|k| k.water_unscaled), self.keeps_to_list, self.no_selling, buy.is_some(), sell.is_some()];
        b.push(flags.iter().enumerate().map(|(i, on)| u8::from(*on) << i).sum());
        b.extend(self.free_price.to_le_bytes());
        let kinds = self.kinds.iter().flat_map(|k| k.sell.iter().chain(&k.buy));
        for v in kinds.chain(self.script_mults.iter().flatten()) {
            b.extend(v.to_le_bytes());
        }
    }

    fn read(r: &mut Reader) -> Option<Self> {
        let flags = r.u8().filter(|f| f >> 6 == 0 && (f & 3) != 2)?;
        let on = |bit: u8| (flags >> bit) & 1 != 0;
        let free_price = r.finite()?;
        let mut six = || {
            let mut v = [0.0; 6];
            for m in &mut v { *m = r.finite()?; }
            Some(v)
        };
        let kinds = if on(0) { Some(KindMults { sell: six()?, buy: six()?, water_unscaled: on(1) }) } else { None };
        let buy = if on(4) { Some(r.finite()?) } else { None };
        let sell = if on(5) { Some(r.finite()?) } else { None };
        Some(Self { kinds, free_price, script_mults: [buy, sell], keeps_to_list: on(2), no_selling: on(3) })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Open { repair: bool },
    Close,
    /// `barter` comes with the last part of a barter's stock, `repair` in place of one.
    Stock { repair: Option<RepairTerms>, barter: Option<BarterTerms>, caps: i32, last: bool, lines: Vec<Line> },
    Trade { skill: f32, discount: i32, paid: i32, lines: Vec<Line> },
    Repair { barter: f32, to: f32, cost: i32, lines: Vec<Line> },
    Granted(Vec<Line>),
    Refused,
}

pub fn pack(v: &Vendor) -> Vec<u8> {
    let mut b = vec![kind::VENDOR];
    b.extend(v.merchant.to_le_bytes());
    b.extend(v.id.to_le_bytes());
    let lines = match &v.body {
        Body::Open { repair } => { b.extend([1, u8::from(*repair)]); None }
        Body::Close => { b.push(2); None }
        Body::Stock { repair, barter, caps, last, lines } => {
            b.extend([3, if repair.is_some() { 1 } else if barter.is_some() { 2 } else { 0 }]);
            if let Some(terms) = repair {
                b.extend(terms.skill.to_le_bytes());
                b.extend(terms.cost_mult.to_le_bytes());
                b.extend(terms.discount.to_le_bytes());
                b.push(u8::from(terms.any_armor));
            } else if let Some(terms) = barter {
                terms.write(&mut b);
            }
            b.extend(caps.to_le_bytes());
            b.push(u8::from(*last));
            Some(lines)
        }
        Body::Trade { skill, discount, paid, lines } => {
            b.push(4);
            b.extend(skill.to_le_bytes());
            b.extend(discount.to_le_bytes());
            b.extend(paid.to_le_bytes());
            Some(lines)
        }
        Body::Repair { barter, to, cost, lines } => {
            b.push(5);
            b.extend(barter.to_le_bytes());
            b.extend(to.to_le_bytes());
            b.extend(cost.to_le_bytes());
            Some(lines)
        }
        Body::Granted(lines) => { b.push(6); Some(lines) }
        Body::Refused => { b.push(7); None }
    };
    if let Some(lines) = lines {
        b.push(lines.len() as u8);
        for l in lines {
            b.extend(l.base.to_le_bytes());
            b.extend(l.count.to_le_bytes());
            l.data.write(&mut b);
        }
    }
    b
}

/// `item` as a peer without feature 10692 reads it, when it is stock with barter terms.
pub(crate) fn stock_without_terms(item: &[u8]) -> Option<Vec<u8>> {
    if item.first() != Some(&kind::VENDOR) { return None; }
    let mut v = unpack(item)?;
    let Body::Stock { barter, .. } = &mut v.body else { return None };
    barter.take()?;
    Some(pack(&v))
}

fn read_lines(r: &mut Reader, tag: u8) -> Option<Vec<Line>> {
    let n = usize::from(r.u8()?);
    if n > LINES || (n == 0 && matches!(tag, 4 | 5)) {
        return None;
    }
    let mut lines = Vec::with_capacity(n);
    for _ in 0..n {
        let line = Line { base: r.u32()?, count: r.i32()?, data: ItemData::read(r)? };
        if line.base == 0 || line.count == 0 || (tag != 4 && line.count < 0)
            || (tag != 3 && line.count.unsigned_abs() > crate::loot::COUNT_MAX as u32) || !line.data.in_bounds() {
            return None;
        }
        lines.push(line);
    }
    Some(lines)
}

pub fn unpack(bytes: &[u8]) -> Option<Vendor> {
    let mut r = Reader(bytes);
    if r.u8()? != kind::VENDOR { return None; }
    let (merchant, id, tag) = (r.u32()?, r.u32()?, r.u8()?);
    if merchant == 0 || id == 0 { return None; }
    let skill = |r: &mut Reader| r.finite().filter(|v| (0.0..=100.0).contains(v));
    let flag = |r: &mut Reader| r.u8().filter(|v| *v <= 1).map(|v| v != 0);
    let body = match tag {
        1 => Body::Open { repair: flag(&mut r)? },
        2 => Body::Close,
        3 => {
            let service = r.u8().filter(|s| *s <= 2)?;
            let repair = if service == 1 {
                Some(RepairTerms {
                    skill: skill(&mut r)?,
                    cost_mult: r.finite().filter(|v| *v >= 0.0)?,
                    discount: skill(&mut r)?,
                    any_armor: flag(&mut r)?,
                })
            } else { None };
            let barter = if service == 2 { Some(BarterTerms::read(&mut r)?) } else { None };
            let caps = r.i32().filter(|n| *n >= 0)?;
            let last = flag(&mut r)?;
            let lines = read_lines(&mut r, tag)?;
            if repair.is_some() && (caps != 0 || !last || !lines.is_empty()) { return None; }
            if barter.is_some() && !last { return None; }
            Body::Stock { repair, barter, caps, last, lines }
        }
        4 => Body::Trade {
            skill: skill(&mut r)?, discount: r.i32().filter(|d| (-100..=100).contains(d))?,
            paid: r.i32().filter(|n| *n != i32::MIN)?, lines: read_lines(&mut r, tag)?,
        },
        5 => Body::Repair { barter: skill(&mut r)?, to: r.finite().filter(|n| (0.0..=1.0).contains(n))?, cost: r.i32().filter(|n| *n > 0)?, lines: read_lines(&mut r, tag)? },
        6 => Body::Granted(read_lines(&mut r, tag)?),
        7 => Body::Refused,
        _ => return None,
    };
    r.0.is_empty().then_some(Vendor { merchant, id, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_open_and_terms_round_trip_without_a_barter_snapshot() {
        let message = |body| Vendor { merchant: 3, id: 17, body };
        let terms = RepairTerms { skill: 65.0, cost_mult: 1.5, discount: 20.0, any_armor: true };
        let stock = |terms, last| message(Body::Stock { repair: Some(terms), barter: None, caps: 0, last, lines: vec![] });
        for v in [message(Body::Open { repair: true }), stock(terms, true)] {
            assert_eq!(unpack(&pack(&v)), Some(v));
        }
        assert!(unpack(&pack(&stock(terms, false))).is_none());
        assert!(unpack(&pack(&stock(RepairTerms { cost_mult: f32::NAN, ..terms }, true))).is_none());
        assert!(unpack(&pack(&stock(RepairTerms { skill: 101.0, ..terms }, true))).is_none());
    }

    #[test]
    fn barter_terms_come_with_the_last_stock_and_an_older_peer_reads_it_without_them() {
        let kinds = KindMults { sell: [0.5, 0.6, 0.7, 0.8, 0.9, 1.1], buy: [2.0, 2.1, 2.2, 2.3, 2.4, 2.5], water_unscaled: true };
        let full = BarterTerms { kinds: Some(kinds), free_price: 3.0, script_mults: [Some(1.5), Some(0.25)], keeps_to_list: true, no_selling: true };
        let data = ItemData { condition: Some(0.5), mods: 7, magazine: Some(9), owner: Some(5) };
        let line = Line { base: 7, count: 2, data };
        let stock = |barter, last| pack(&Vendor { merchant: 3, id: 17, body: Body::Stock { repair: None, barter, caps: 40, last, lines: vec![line; LINES] } });
        let plain = stock(None, true);
        assert_eq!(plain[10], 0, "stock without terms keeps its older form");
        assert_eq!(stock_without_terms(&plain), None);
        for terms in [
            BarterTerms::default(), full,
            BarterTerms { kinds: None, ..full },
            BarterTerms { script_mults: [None, Some(0.25)], ..full },
            BarterTerms { script_mults: [Some(1.5), None], keeps_to_list: false, ..full },
        ] {
            let item = stock(Some(terms), true);
            assert!(item.len() <= crate::rel::ITEM_MAX);
            let Body::Stock { barter, lines, .. } = unpack(&item).unwrap().body else { panic!() };
            assert_eq!((barter, lines.len()), (Some(terms), LINES));
            assert_eq!(stock_without_terms(&item).as_ref(), Some(&plain));
            assert!(unpack(&item[..item.len() - 1]).is_none());
        }
        assert!(unpack(&stock(Some(full), false)).is_none(), "only the last part carries terms");
        for bad in [BarterTerms { free_price: f32::NAN, ..full }, BarterTerms { script_mults: [Some(f32::INFINITY), None], ..full }] {
            assert!(!bad.finite());
            assert!(unpack(&stock(Some(bad), true)).is_none());
        }
        let mut flags = stock(Some(BarterTerms::default()), true);
        for bad in [2, 1 << 6] {
            flags[11] = bad;
            assert!(unpack(&flags).is_none(), "flags {bad:#x}");
        }
    }
}
