//! `surfaces_v1`: the looks code mods gave objects (`fnv_codemod::surface`), apart from the
//! objects themselves. Each state is one packed run of bytes, written as hex; what is in it is
//! the reader's to check. An entry it cannot use costs that entry only.

use serde::{Deserialize, Serialize};

pub const MAX_SAVED_SURFACES: usize = 128;
/// Bytes of one packed state.
pub const MAX_SAVED_SURFACE_BYTES: usize = 256 * 1024;

/// What a saved state belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SavedSurfaceTarget {
    /// A code mod's persistent object.
    Object { mod_id: String, persist_id: String },
    /// A placed game object.
    Reference(u32),
    /// An item's surface id.
    Item(u32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSurface {
    pub target: SavedSurfaceTarget,
    #[serde(with = "hex")]
    pub state: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfacesSection {
    pub version: u32,
    #[serde(deserialize_with = "entries")]
    pub surfaces: Vec<SavedSurface>,
}

impl SurfacesSection {
    pub const CURRENT_VERSION: u32 = 1;
}

fn entries<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<SavedSurface>, D::Error> {
    super::de_bounded_vec(d, MAX_SAVED_SURFACES, "surfaces")
}

pub(super) fn validate(section: &SurfacesSection) -> Result<(), String> {
    if section.version != SurfacesSection::CURRENT_VERSION {
        return Err(format!("unsupported surfaces_v1 version {}", section.version));
    }
    let mut seen = std::collections::BTreeSet::new();
    for s in &section.surfaces {
        let named = match &s.target {
            SavedSurfaceTarget::Object { mod_id, persist_id } => {
                (1..=64).contains(&mod_id.len()) && (1..=64).contains(&persist_id.len())
            }
            SavedSurfaceTarget::Reference(id) | SavedSurfaceTarget::Item(id) => *id != 0,
        };
        if !named || !seen.insert(&s.target) {
            return Err("surfaces_v1 invalid or duplicate target".into());
        }
    }
    Ok(())
}

pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<SurfacesSection>, D::Error> {
    super::deserialize_optional_section(d, "surfaces_v1", validate)
}

mod hex {
    use super::MAX_SAVED_SURFACE_BYTES;

    const DIGITS: &[u8; 16] = b"0123456789abcdef";

    pub fn serialize<S: serde::Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        let text: String = bytes.iter().flat_map(|b| [b >> 4, b & 15]).map(|n| char::from(DIGITS[usize::from(n)])).collect();
        s.serialize_str(&text)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        struct Text;
        impl serde::de::Visitor<'_> for Text {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "up to {MAX_SAVED_SURFACE_BYTES} bytes in hex")
            }
            fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<Vec<u8>, E> {
                if s.len() > MAX_SAVED_SURFACE_BYTES * 2 || !s.len().is_multiple_of(2) {
                    return Err(E::invalid_length(s.len(), &self));
                }
                let digit = |c: u8| DIGITS.iter().position(|&d| d == c).map(|n| n as u8);
                s.as_bytes().as_chunks::<2>().0.iter()
                    .map(|c| Some((digit(c[0])? << 4) | digit(c[1])?))
                    .collect::<Option<_>>()
                    .ok_or_else(|| E::custom("not hex"))
            }
        }
        d.deserialize_str(Text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EngineSnapshot, RemappableSaveBody, SaveBody};
    use serde_json::{json, Value};

    fn section() -> SurfacesSection {
        let target = SavedSurfaceTarget::Object { mod_id: "sample".into(), persist_id: "one".into() };
        SurfacesSection {
            version: 1,
            surfaces: vec![
                SavedSurface { target, state: (0..=255).collect() },
                SavedSurface { target: SavedSurfaceTarget::Item(7), state: Vec::new() },
            ],
        }
    }

    fn body(surfaces: Value) -> Value {
        let mut body = serde_json::to_value(SaveBody::new(json!({"day": 3}), EngineSnapshot::default())).unwrap();
        body["surfaces_v1"] = surfaces;
        body
    }

    #[test]
    fn surfaces_come_back_by_both_readers() {
        let mut save = SaveBody::new(json!({}), EngineSnapshot::default());
        save.surfaces_v1 = Some(section());
        let bytes = serde_json::to_vec(&save).unwrap();
        assert_eq!(serde_json::from_slice::<SaveBody<Value>>(&bytes).unwrap().surfaces_v1, Some(section()));
        let mut split: RemappableSaveBody = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(split.decode_optional_sections().3, Some(section()));
    }

    #[test]
    fn a_save_without_surfaces_is_as_it_was() {
        let save = SaveBody::new(json!({}), EngineSnapshot::default());
        let text = serde_json::to_string(&save).unwrap();
        assert!(!text.contains("surfaces"), "{text}");
        assert_eq!(serde_json::from_str::<SaveBody<Value>>(&text).unwrap().surfaces_v1, None);
    }

    #[test]
    fn a_bad_section_costs_only_itself() {
        let good = serde_json::to_value(section()).unwrap();
        let change = |edit: &dyn Fn(&mut Value)| {
            let mut v = good.clone();
            edit(&mut v);
            v
        };
        let many: Vec<_> = (1..=MAX_SAVED_SURFACES as u32 + 1).map(|i| json!({"target": {"Item": i}, "state": ""})).collect();
        for bad in [
            json!(4),
            change(&|v| v["version"] = json!(2)),
            change(&|v| v["surfaces"][0]["state"] = json!("0g")),
            change(&|v| v["surfaces"][0]["state"] = json!("0")),
            change(&|v| v["surfaces"][0]["state"] = json!("00".repeat(MAX_SAVED_SURFACE_BYTES + 1))),
            change(&|v| v["surfaces"][1]["target"] = json!({"Item": 0})),
            change(&|v| v["surfaces"][1] = v["surfaces"][0].clone()),
            change(&|v| v["surfaces"] = json!(many)),
        ] {
            let loaded: SaveBody<Value> = serde_json::from_value(body(bad)).unwrap();
            assert_eq!(loaded.surfaces_v1, None);
            assert_eq!(loaded.game["day"], 3);
        }
    }
}
