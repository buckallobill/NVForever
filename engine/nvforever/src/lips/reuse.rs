//! The prepared shapes of a face, kept so that the next line of an actor with the same face does
//! not work them out again ([`KeptShapes`]). A face is let go when its line is over, so without
//! this each line of a speaker too far away for an idle face prepared the same face from the
//! start: shaping its vertices and morphs by the actor's FaceGen coefficients is most of what
//! a line's start costs.
//!
//! Only what cannot change is kept, shared behind an `Arc`: it comes from files that do not
//! change while the game runs. What belongs to one speaker (its clock, emotion, eyes, the
//! weights shown and the meshes it is drawn from) stays in `lips.rs`'s `Speaking` and `Face`.
//! The store holds at most a fixed number of bytes; the entry used longest ago goes first.

use bevy::prelude::Mesh;
use fnv_actor::facegen::Egm;
use fnv_actor::records::FaceGen;
use fnv_actor::tri::Tri;
use std::sync::{Arc, Weak};

use super::Displacement;

/// The most bytes of prepared face shapes kept [engineering choice: a fight of fifty
/// actors kept some 17 MB].
pub(super) const SHAPE_BYTES: usize = 32 << 20;

/// What an entry counts for besides its contents: its key and bookkeeping (rounded up).
const ENTRY_BYTES: usize = 256;

struct Entry<K, V> {
    key: K,
    value: V,
    bytes: usize,
    used: u64,
}

/// Values by key, at most `most` bytes of them. With `most` 0 nothing is ever kept.
struct Kept<K, V> {
    entries: Vec<Entry<K, V>>,
    bytes: usize,
    most: usize,
    /// Counts the uses, to tell which entry was used longest ago.
    clock: u64,
}

impl<K, V: Clone> Kept<K, V> {
    fn new(most: usize) -> Kept<K, V> {
        Kept { entries: Vec::new(), bytes: 0, most, clock: 0 }
    }

    fn get(&mut self, is: impl Fn(&K) -> bool) -> Option<V> {
        let e = self.entries.iter_mut().find(|e| is(&e.key))?;
        self.clock += 1;
        e.used = self.clock;
        Some(e.value.clone())
    }

    /// Keep a value [`Kept::get`] did not find; one too large for the whole store is not kept.
    fn keep(&mut self, key: K, value: V, bytes: usize) {
        let bytes = bytes.saturating_add(ENTRY_BYTES);
        if bytes > self.most {
            return;
        }
        while self.bytes + bytes > self.most {
            let Some(oldest) = (0..self.entries.len()).min_by_key(|&i| self.entries[i].used) else { break };
            self.bytes -= self.entries.swap_remove(oldest).bytes;
        }
        self.clock += 1;
        self.bytes += bytes;
        self.entries.push(Entry { key, value, bytes, used: self.clock });
    }

    fn retain(&mut self, wanted: impl Fn(&K) -> bool) {
        self.entries.retain(|e| wanted(&e.key));
        self.bytes = self.entries.iter().map(|e| e.bytes).sum();
    }
}

/// Whether `weak` was made from `arc`. A `Weak` keeps its allocation from being used for
/// anything else, so the same address is the same object, also after a model was dropped and
/// read again.
fn same<T>(weak: &Weak<T>, arc: &Arc<T>) -> bool {
    std::ptr::eq(weak.as_ptr(), Arc::as_ptr(arc))
}

/// A face shape at rest and its morphs, ready to be moved: the same for every actor with the
/// same model and FaceGen shape.
#[derive(Clone)]
pub(super) struct FaceShape {
    pub(super) base: Arc<Vec<[f32; 3]>>,
    /// Empty when the `.tri` moves none of the shape's vertices.
    pub(super) morphs: Arc<Vec<(usize, Displacement)>>,
}

impl FaceShape {
    fn bytes(&self) -> usize {
        let moved: usize = self.morphs.iter().map(|(_, d)| d.capacity()).sum();
        self.base.capacity() * size_of::<[f32; 3]>() + self.morphs.capacity() * size_of::<(usize, Displacement)>() + moved * size_of::<(u32, [f32; 3])>()
    }
}

/// What shapes a face: the `.egm` that covers the shape and the actor's coefficients.
pub(super) type Shaping<'a> = Option<(&'a Arc<Egm>, &'a FaceGen)>;

/// Everything a [`FaceShape`] is made of. The files are held weakly: a store never keeps a
/// model in memory that nothing else uses.
struct ShapeKey {
    cpu: Weak<Mesh>,
    tri: Weak<Tri>,
    /// The `.egm` with the symmetric and asymmetric shape coefficients.
    shaping: Option<(Weak<Egm>, Vec<f64>, Vec<f64>)>,
}

impl ShapeKey {
    fn is(&self, cpu: &Arc<Mesh>, tri: &Arc<Tri>, shaping: Shaping) -> bool {
        same(&self.cpu, cpu)
            && same(&self.tri, tri)
            && match (&self.shaping, shaping) {
                (None, None) => true,
                (Some((egm, fggs, fgga)), Some((e, fg))) => same(egm, e) && *fggs == fg.fggs && *fgga == fg.fgga,
                _ => false,
            }
    }

    /// Whether a face may still ask for it.
    fn alive(&self) -> bool {
        self.cpu.strong_count() > 0 && self.tri.strong_count() > 0 && self.shaping.as_ref().is_none_or(|s| s.0.strong_count() > 0)
    }
}

/// The face shapes prepared lately.
pub(super) struct KeptShapes {
    shapes: Kept<ShapeKey, FaceShape>,
}

impl KeptShapes {
    pub(super) fn new(most: usize) -> KeptShapes {
        KeptShapes { shapes: Kept::new(most) }
    }

    pub(super) fn get(&mut self, cpu: &Arc<Mesh>, tri: &Arc<Tri>, shaping: Shaping) -> Option<FaceShape> {
        self.shapes.get(|k| k.is(cpu, tri, shaping))
    }

    /// Keep a shape [`KeptShapes::get`] just did not find; those of models dropped since go.
    pub(super) fn keep(&mut self, cpu: &Arc<Mesh>, tri: &Arc<Tri>, shaping: Shaping, shape: &FaceShape) {
        self.shapes.retain(ShapeKey::alive);
        let coefficients = shaping.map_or(0, |(_, fg)| (fg.fggs.len() + fg.fgga.len()) * size_of::<f64>());
        let key = ShapeKey {
            cpu: Arc::downgrade(cpu),
            tri: Arc::downgrade(tri),
            shaping: shaping.map(|(egm, fg)| (Arc::downgrade(egm), fg.fggs.clone(), fg.fgga.clone())),
        };
        self.shapes.keep(key, shape.clone(), shape.bytes() + coefficients);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::PrimitiveTopology;

    #[test]
    fn a_store_stays_within_its_bytes_and_drops_the_one_used_longest_ago() {
        let each = 1000;
        let mut kept: Kept<u32, u32> = Kept::new(3 * (each + ENTRY_BYTES));
        for k in 0..3 {
            kept.keep(k, k * 10, each);
        }
        // 0 is used again, so 1 is the one used longest ago.
        assert_eq!(kept.get(|k| *k == 0), Some(0));
        kept.keep(3, 30, each);
        assert_eq!((kept.entries.len(), kept.bytes), (3, kept.most));
        assert_eq!(kept.get(|k| *k == 1), None);
        assert_eq!([0, 2, 3].map(|n| kept.get(|k| *k == n)), [Some(0), Some(20), Some(30)]);
        // Too large for the whole store: not kept, and nothing goes for it.
        kept.keep(4, 40, kept.most);
        assert_eq!((kept.get(|k| *k == 4), kept.entries.len()), (None, 3));
        kept.retain(|k| *k == 2);
        assert_eq!((kept.entries.len(), kept.bytes), (1, each + ENTRY_BYTES));
        // Room for nothing: nothing is kept.
        let mut none: Kept<u32, u32> = Kept::new(0);
        none.keep(1, 1, 0);
        assert_eq!((none.get(|_| true), none.bytes), (None, 0));
    }

    #[test]
    fn a_shape_is_found_only_for_the_same_model_morphs_and_facegen() {
        let mesh = || Arc::new(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()));
        let tri = || Arc::new(Tri { vertices: 0, triangles: vec![], quads: 0, positions: vec![], morphs: vec![], modifiers: vec![], residue: 0 });
        let egm = || Arc::new(Egm { vertices: 0, symmetric: 1, asymmetric: 1, basis_version: 0, modes: vec![] });
        let face = |s: f64, a: f64| FaceGen { fggs: vec![s], fgga: vec![a], fgts: vec![] };
        let (cpu, t, e, fg) = (mesh(), tri(), egm(), face(0.5, 0.25));
        let shape = FaceShape { base: Arc::new(vec![[1.0; 3]]), morphs: Arc::new(vec![]) };
        let mut kept = KeptShapes::new(SHAPE_BYTES);
        kept.keep(&cpu, &t, Some((&e, &fg)), &shape);
        // Whether the store finds the one shape kept.
        fn found(kept: &mut KeptShapes, cpu: &Arc<Mesh>, tri: &Arc<Tri>, shaping: Shaping) -> bool {
            kept.get(cpu, tri, shaping).is_some_and(|f| *f.base == [[1.0; 3]])
        }
        // Another actor with equal coefficients of its own shares it.
        assert!(found(&mut kept, &cpu, &t, Some((&e, &face(0.5, 0.25)))));
        // Anything else that shapes the face makes another one.
        assert!(!found(&mut kept, &cpu, &t, Some((&e, &face(0.6, 0.25)))));
        assert!(!found(&mut kept, &cpu, &t, Some((&e, &face(0.5, 0.0)))));
        assert!(!found(&mut kept, &cpu, &t, Some((&egm(), &fg))));
        assert!(!found(&mut kept, &cpu, &t, None));
        assert!(!found(&mut kept, &mesh(), &t, Some((&e, &fg))));
        assert!(!found(&mut kept, &cpu, &tri(), Some((&e, &fg))));
        // The model dropped: the store did not hold it, and lets its shapes go with the next
        // one kept.
        let gone = Arc::downgrade(&cpu);
        drop(cpu);
        assert!(gone.upgrade().is_none());
        kept.keep(&mesh(), &t, None, &shape);
        assert_eq!(kept.shapes.entries.len(), 1);
    }
}
