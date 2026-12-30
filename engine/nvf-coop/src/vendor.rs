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

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Open { repair: bool },
    Close,
    Stock { repair: Option<RepairTerms>, caps: i32, last: bool, lines: Vec<Line> },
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
        Body::Stock { repair, caps, last, lines } => {
            b.extend([3, u8::from(repair.is_some())]);
            if let Some(terms) = repair {
                b.extend(terms.skill.to_le_bytes());
                b.extend(terms.cost_mult.to_le_bytes());
                b.extend(terms.discount.to_le_bytes());
                b.push(u8::from(terms.any_armor));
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
            let repair = if flag(&mut r)? {
                Some(RepairTerms {
                    skill: skill(&mut r)?,
                    cost_mult: r.finite().filter(|v| *v >= 0.0)?,
                    discount: skill(&mut r)?,
                    any_armor: flag(&mut r)?,
                })
            } else { None };
            let caps = r.i32().filter(|n| *n >= 0)?;
            let last = flag(&mut r)?;
            let lines = read_lines(&mut r, tag)?;
            if repair.is_some() && (caps != 0 || !last || !lines.is_empty()) { return None; }
            Body::Stock { repair, caps, last, lines }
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
        let stock = |terms, last| message(Body::Stock { repair: Some(terms), caps: 0, last, lines: vec![] });
        for v in [message(Body::Open { repair: true }), stock(terms, true)] {
            assert_eq!(unpack(&pack(&v)), Some(v));
        }
        assert!(unpack(&pack(&stock(terms, false))).is_none());
        assert!(unpack(&pack(&stock(RepairTerms { cost_mult: f32::NAN, ..terms }, true))).is_none());
        assert!(unpack(&pack(&stock(RepairTerms { skill: 101.0, ..terms }, true))).is_none());
    }
}
