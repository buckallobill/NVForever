//! The wipe grid: how much of each wipe group is left, cell by cell, over the model's rest box.
//!
//! 255 is all of it. Whole-object changes need no cells, so a grid starts as four plain values
//! and gets cells with the first spot. Cells are shared between copies of a state until one
//! copy writes. Packed, each group's cells are run-length coded on their own.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Cells each way.
pub const GRID: usize = 32;
/// Values per cell.
pub const GROUPS: usize = 4;
const CELLS: usize = GRID * GRID * GRID;
const TOP: u8 = GRID as u8 - 1;

/// A model's box in its rest pose.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Bounds {
    pub fn validate(&self) -> Result<(), String> {
        let ok = (0..3).all(|i| {
            let (low, high) = (self.min[i], self.max[i]);
            low.abs() <= super::MAX_COORD && high.abs() <= super::MAX_COORD && high - low >= 1e-4
        });
        if ok { Ok(()) } else { Err("the model's box must have a size".into()) }
    }

    fn cell_size(&self) -> [f32; 3] {
        std::array::from_fn(|i| (self.max[i] - self.min[i]) / GRID as f32)
    }
}

/// Cells from `min` to `max`, both counted in, x y z.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellBox {
    pub min: [u8; 3],
    pub max: [u8; 3],
}

impl CellBox {
    pub const ALL: Self = Self { min: [0; 3], max: [TOP; 3] };

    pub fn union(self, other: Self) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    fn valid(&self) -> bool {
        (0..3).all(|i| self.min[i] <= self.max[i] && self.max[i] <= TOP)
    }

    fn len(&self) -> usize {
        (0..3).map(|i| usize::from(self.max[i] - self.min[i]) + 1).product()
    }

    /// Cell numbers, x fastest.
    fn cells(self) -> impl Iterator<Item = usize> {
        let r = move |i: usize| usize::from(self.min[i])..=usize::from(self.max[i]);
        r(2).flat_map(move |z| r(1).flat_map(move |y| r(0).map(move |x| x + GRID * (y + GRID * z))))
    }

    fn of_cell(cell: usize) -> Self {
        let at = [cell % GRID, cell / GRID % GRID, cell / GRID / GRID].map(|c| c as u8);
        Self { min: at, max: at }
    }
}

pub(super) fn distance2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]) * (a[i] - b[i])).sum()
}

/// Cells `x + 32 * (y + 32 * z)`, four bytes each: groups 1 to 4.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocalWipe {
    pub bounds: Bounds,
    cells: Cells,
}

impl LocalWipe {
    /// 32 * 32 * 32 * 4 bytes, ready for an RGBA texture.
    pub fn bytes(&self) -> &[u8] {
        &self.cells.0
    }

    #[cfg(test)]
    pub(super) fn set_bytes(&mut self, bytes: Vec<u8>) {
        self.cells = Cells(Arc::new(bytes));
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<u8>", into = "Vec<u8>")]
struct Cells(Arc<Vec<u8>>);

impl From<Cells> for Vec<u8> {
    fn from(cells: Cells) -> Self {
        pack_runs(&cells.0, CellBox::ALL)
    }
}

impl TryFrom<Vec<u8>> for Cells {
    type Error = String;
    fn try_from(packed: Vec<u8>) -> Result<Self, String> {
        let mut cells = vec![0; CELLS * GROUPS];
        unpack_runs(&packed, CellBox::ALL, &mut cells)?;
        Ok(Self(Arc::new(cells)))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WipeGrid {
    /// What is left of each group while there are no cells.
    pub fill: [u8; GROUPS],
    /// `None`: `fill` everywhere.
    pub local: Option<LocalWipe>,
}

impl Default for WipeGrid {
    fn default() -> Self {
        Self { fill: [255; GROUPS], local: None }
    }
}

/// `amount` of a whole cell in its steps, away from 0 when it is not 0.
fn step(amount: f32) -> i32 {
    let n = (amount * 255.0).round() as i32;
    if n == 0 && amount != 0.0 { amount.signum() as i32 } else { n }
}

/// Take `step` off the groups in `groups`; whether that changed any.
fn lower(cell: &mut [u8], groups: u8, step: i32) -> bool {
    let mut changed = false;
    for (g, v) in cell.iter_mut().enumerate() {
        if groups & (1 << g) == 0 {
            continue;
        }
        let next = (i32::from(*v) - step).clamp(0, 255) as u8;
        changed |= next != *v;
        *v = next;
    }
    changed
}

impl WipeGrid {
    pub fn validate(&self) -> Result<(), String> {
        self.local.as_ref().map_or(Ok(()), |l| l.bounds.validate())
    }

    /// As if never wiped.
    pub(super) fn is_whole(&self) -> bool {
        self.local.is_none() && self.fill == [255; GROUPS]
    }

    /// Cells that all hold the same become the plain values.
    fn settle(&mut self) {
        let Some(first) = self.local.as_ref().and_then(|l| {
            let bytes = l.bytes();
            let first: [u8; GROUPS] = bytes.first_chunk().copied()?;
            bytes.as_chunks::<GROUPS>().0.iter().all(|c| *c == first).then_some(first)
        }) else { return };
        *self = Self { fill: first, local: None };
    }

    pub(super) fn shift_all(&mut self, groups: u8, amount: f32) -> bool {
        let step = step(amount);
        let Some(local) = &mut self.local else {
            return lower(&mut self.fill, groups, step);
        };
        let mut changed = false;
        for cell in Arc::make_mut(&mut local.cells.0).as_chunks_mut::<GROUPS>().0 {
            changed |= lower(cell, groups, step);
        }
        self.settle();
        changed
    }

    /// Full effect within three quarters of `radius`, none at it; always the cell `at` is in.
    pub(super) fn shift_spot(&mut self, groups: u8, at: [f32; 3], radius: f32, amount: f32, bounds: Bounds) -> Option<CellBox> {
        let fill = self.fill;
        let local = self.local.get_or_insert_with(|| LocalWipe {
            bounds,
            cells: Cells(Arc::new(fill.repeat(CELLS))),
        });
        let (min, size) = (local.bounds.min, local.bounds.cell_size());
        let cell_at = |i: usize, v: f32| ((v - min[i]) / size[i]).floor().clamp(0.0, f32::from(TOP)) as u8;
        let reach = CellBox {
            min: std::array::from_fn(|i| cell_at(i, at[i] - radius)),
            max: std::array::from_fn(|i| cell_at(i, at[i] + radius)),
        };
        let home: [u8; 3] = std::array::from_fn(|i| cell_at(i, at[i]));
        let cells = Arc::make_mut(&mut local.cells.0);
        let mut touched: Option<CellBox> = None;
        for cell in reach.cells() {
            let one = CellBox::of_cell(cell);
            let middle = std::array::from_fn(|i| min[i] + (f32::from(one.min[i]) + 0.5) * size[i]);
            let inside = (radius - distance2(middle, at).sqrt()) / (radius * 0.25);
            let part = if one.min == home { 1.0 } else { inside.clamp(0.0, 1.0) };
            if part > 0.0 && lower(&mut cells[cell * GROUPS..][..GROUPS], groups, step(amount * part)) {
                touched = Some(touched.map_or(one, |b| b.union(one)));
            }
        }
        if amount < 0.0 || touched.is_none() {
            self.settle();
        }
        touched
    }
}

/// Per group: a byte below 128 and that many plus one values as they are, or 128, a u16 count
/// and the value it repeats.
fn pack_runs(cells: &[u8], within: CellBox) -> Vec<u8> {
    let mut out = Vec::new();
    for g in 0..GROUPS {
        let values: Vec<u8> = within.cells().map(|c| cells[c * GROUPS + g]).collect();
        let (mut i, mut plain) = (0, 0);
        let run_at = |i: usize| values[i..].iter().take(CELLS).take_while(|&&v| v == values[i]).count();
        while i < values.len() {
            let n = run_at(i);
            if n > 4 {
                push_plain(&mut out, &values[plain..i]);
                out.push(128);
                out.extend((n as u16).to_le_bytes());
                out.push(values[i]);
                plain = i + n;
            }
            i += n;
        }
        push_plain(&mut out, &values[plain..]);
    }
    out
}

fn push_plain(out: &mut Vec<u8>, values: &[u8]) {
    for part in values.chunks(128) {
        out.push(part.len() as u8 - 1);
        out.extend(part);
    }
}

fn unpack_runs(mut packed: &[u8], within: CellBox, cells: &mut [u8]) -> Result<(), String> {
    const BAD: &str = "a wipe grid that does not add up";
    if !within.valid() || cells.len() != CELLS * GROUPS {
        return Err(BAD.into());
    }
    let mut take = |n: usize| -> Result<&[u8], String> {
        let (head, rest) = packed.split_at_checked(n).ok_or(BAD)?;
        packed = rest;
        Ok(head)
    };
    for g in 0..GROUPS {
        let mut places = within.cells().map(|c| c * GROUPS + g);
        let mut left = within.len();
        while left > 0 {
            let head = take(1)?[0];
            if head < 128 {
                let n = usize::from(head) + 1;
                left = left.checked_sub(n).ok_or(BAD)?;
                for (&v, place) in take(n)?.iter().zip(places.by_ref()) {
                    cells[place] = v;
                }
            } else if let (128, &[a, b, v]) = (head, take(3)?) {
                let n = usize::from(u16::from_le_bytes([a, b]));
                left = left.checked_sub(n).filter(|_| n > 0).ok_or(BAD)?;
                for place in places.by_ref().take(n) {
                    cells[place] = v;
                }
            } else {
                return Err(BAD.into());
            }
        }
    }
    if packed.is_empty() { Ok(()) } else { Err(BAD.into()) }
}

/// The difference of two grids.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) enum WipeDelta {
    #[default]
    Same,
    /// This one instead.
    Whole(Option<WipeGrid>),
    /// These cells only.
    Part(CellBox, Vec<u8>),
}

impl WipeDelta {
    pub(super) fn between(old: Option<&WipeGrid>, new: Option<&WipeGrid>) -> Self {
        if old == new {
            return Self::Same;
        }
        let cells = |g: Option<&WipeGrid>| g.and_then(|g| g.local.clone());
        if let (Some(a), Some(b)) = (cells(old), cells(new)) {
            if a.bounds == b.bounds {
                let changed = a.bytes().as_chunks::<GROUPS>().0.iter().zip(b.bytes().as_chunks::<GROUPS>().0).enumerate()
                    .filter(|(_, (a, b))| a != b)
                    .map(|(cell, _)| CellBox::of_cell(cell))
                    .reduce(CellBox::union);
                // The plain values are unused beside cells and may differ.
                return changed.map_or(Self::Same, |part| Self::Part(part, pack_runs(b.bytes(), part)));
            }
        }
        Self::Whole(new.cloned())
    }

    pub(super) fn apply(self, grid: &mut Option<WipeGrid>) -> Result<Option<CellBox>, String> {
        match self {
            Self::Same => Ok(None),
            Self::Whole(new) => {
                *grid = new;
                Ok(Some(CellBox::ALL))
            }
            Self::Part(part, packed) => {
                let local = grid.as_mut().and_then(|g| g.local.as_mut()).ok_or("cells for a grid that is not there")?;
                unpack_runs(&packed, part, Arc::make_mut(&mut local.cells.0).as_mut_slice())?;
                Ok(Some(part))
            }
        }
    }
}
