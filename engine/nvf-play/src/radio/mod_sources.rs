//! A game station played from a code mod's source (a car's radio): flat for a listener
//! inside it, else from where it is, fading out at its range.

use super::*;
use fnv_codemod::phase4b::{RadioSource, SourceLine, MAX_RADIO_SOURCES};
use std::collections::BTreeMap;

/// The playing keys of the sources: under the Pip-Boy's and the table's.
const FIRST_KEY: u32 = u32::MAX - 32;

#[derive(Debug, Clone)]
pub struct ModSource {
    pub owner: fnv_codemod::modifiers::OwnerScope,
    pub key: String,
    pub slot: usize,
    pub spec: RadioSource,
}

pub(super) fn is_key(k: u32) -> bool {
    (FIRST_KEY..FIRST_KEY + MAX_RADIO_SOURCES as u32).contains(&k)
}

impl ModSource {
    pub(super) fn want_key(&self) -> u32 {
        FIRST_KEY + self.slot as u32
    }

    /// Its gain for a listener at `eye`, and where it is panned from; `None` out of range.
    pub(super) fn heard(&self, eye: [f32; 3]) -> Option<(f32, Option<[f32; 3]>)> {
        heard(&self.spec, eye)
    }
}

fn heard(s: &RadioSource, eye: [f32; 3]) -> Option<(f32, Option<[f32; 3]>)> {
    if s.listener_inside {
        return Some((s.volume, None));
    }
    let d = (0..3).map(|i| (s.pos[i] - eye[i]).powi(2)).sum::<f32>().sqrt();
    (d < s.range).then_some((s.volume * (1.0 - d / s.range), Some(s.pos)))
}

impl Radio {
    /// What each source's station is saying, and the game's Pip-Boy stations.
    #[allow(clippy::type_complexity)]
    pub(super) fn report_sources(
        &self,
        places: &RadioPlaces,
    ) -> (BTreeMap<(String, String), SourceLine>, Vec<(u32, String, bool)>) {
        let lines = self
            .mod_sources
            .iter()
            .filter_map(|s| {
                let on = self.programmes.get(&s.spec.station)?.on_air.as_ref()?;
                let part = on.parts.get(on.part)?;
                let file = part.path.clone()?;
                let line = SourceLine {
                    flat_file: part.stereo.clone().unwrap_or_else(|| file.clone()),
                    file,
                    into: (self.clock - on.started).max(0.0) as f32,
                };
                Some(((s.owner.mod_id.to_string(), s.key.clone()), line))
            })
            .collect();
        let mut stations: Vec<(u32, String, bool)> = places
            .station_ref
            .keys()
            .filter_map(|&base| {
                let s = places.forms.stations.get(&base).filter(|s| s.on_pipboy())?;
                let name = s.name.clone().or_else(|| s.edid.clone()).unwrap_or_default();
                Some((base, name, self.pipboy_list.contains(&base)))
            })
            .collect();
        stations.sort();
        (lines, stations)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_is_flat_outside_fades_with_distance() {
        let mut s = RadioSource { station: 1, pos: [0.0; 3], range: 1000.0, volume: 0.8, listener_inside: true, line: None };
        assert_eq!(heard(&s, [5000.0, 0.0, 0.0]), Some((0.8, None)));
        s.listener_inside = false;
        let (gain, at) = heard(&s, [500.0, 0.0, 0.0]).expect("in range");
        assert!((gain - 0.4).abs() < 1.0e-5);
        assert_eq!(at, Some([0.0; 3]));
        assert_eq!(heard(&s, [1000.0, 0.0, 0.0]), None);
    }
}
