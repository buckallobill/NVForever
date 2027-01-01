//! A game station played from a code mod's source (a car's radio): flat for a listener
//! inside it, else from where it is, fading out at its range.
//! In solo play or on the host, a source needs positive gain to start a programme.
//! The programme keeps time out of range. Supplied files have a 16 MiB limit
//! on both stored and decompressed size.

use super::*;
use crate::codemod_hooks::{
    consts::MAX_RADIO_SOURCES, OwnerScopeKey, RadioSourceLineView, RadioSourceView,
};
use std::collections::BTreeMap;

/// The playing keys of the sources: under the Pip-Boy's and the table's.
const FIRST_KEY: u32 = MATE_PIPBOY - 256 - MAX_RADIO_SOURCES as u32;

#[derive(Debug, Clone)]
pub(super) struct ModSource {
    pub(super) spec: RadioSourceView,
    pub(super) started: f64,
}

pub(super) fn is_key(k: u32) -> bool {
    (FIRST_KEY..FIRST_KEY + MAX_RADIO_SOURCES as u32).contains(&k)
}

impl ModSource {
    pub(super) fn available(&self, places: &RadioPlaces) -> bool {
        places.transmitters.contains_key(&self.spec.station)
            && places
                .forms
                .stations
                .get(&self.spec.station)
                .is_some_and(|s| s.on_pipboy())
    }

    pub(super) fn want_key(&self) -> u32 {
        FIRST_KEY + self.spec.slot as u32
    }

    /// Its gain for a listener at `eye`, and where it is panned from; `None` out of range.
    pub(super) fn heard(
        &self,
        eye: [f32; 3],
        second: Option<&SecondListener>,
    ) -> Option<(f32, Option<[f32; 3]>)> {
        heard(&self.spec, eye, second)
    }
}

fn heard(
    s: &RadioSourceView,
    eye: [f32; 3],
    second: Option<&SecondListener>,
) -> Option<(f32, Option<[f32; 3]>)> {
    if s.listener_inside {
        return Some((s.volume, None));
    }
    let d = heard_distance(eye, second, s.pos);
    (d < s.range).then_some((s.volume * (1.0 - d / s.range), Some(s.pos)))
}

pub(super) fn stations(places: &RadioPlaces, received: &[u32]) -> Vec<(u32, String, bool)> {
    let mut stations: Vec<_> = places
        .transmitters
        .keys()
        .filter_map(|&base| {
            let s = places.forms.stations.get(&base).filter(|s| s.on_pipboy())?;
            let name = s
                .name
                .clone()
                .or_else(|| s.edid.clone())
                .unwrap_or_default();
            Some((base, name, received.contains(&base)))
        })
        .collect();
    stations.sort();
    stations
}

impl Radio {
    pub(super) fn replace_sources(&mut self, commands: &mut Commands, sources: Vec<RadioSourceView>) {
        let mut next: Vec<_> = sources
            .into_iter()
            .map(|spec| {
                let started = spec.line.as_ref().map_or(0.0, |line| self.clock - f64::from(line.into));
                ModSource { spec, started }
            })
            .collect();
        for old in &self.mod_sources {
            let same = next.iter_mut().find(|s| {
                s.spec.slot == old.spec.slot
                    && s.spec.instance == old.spec.instance
                    && s.spec.owner == old.spec.owner
                    && s.spec.key == old.spec.key
                    && s.spec.station == old.spec.station
            });
            if let Some(s) = same {
                // A moving source can send the same line again, or advance the
                // offset as the other listener plays. Seek only for a real jump.
                let keep = match (&old.spec.line, &s.spec.line) {
                    (None, None) => true,
                    (Some(a), Some(b))
                        if a.file == b.file
                            && a.flat_file == b.flat_file
                            && a.song == b.song
                            && (a.into == b.into || (s.started - old.started).abs() < 0.5) =>
                    {
                        s.started = old.started;
                        true
                    }
                    _ => false,
                };
                if keep && old.spec.listener_inside == s.spec.listener_inside {
                    continue;
                }
            }
            if let Some(p) = self.playing.remove(&old.want_key()) {
                stop_sound(commands, p.entity, StopReason::Radio);
            }
        }
        self.given_files.retain_paths(|path| {
            next.iter().any(|s| {
                s.spec.line.as_ref().is_some_and(|line| {
                    line.file == path || line.flat_file == path
                })
            })
        });
        self.mod_sources = next;
    }

    pub(super) fn report_sources(
        &self,
        places: &RadioPlaces,
        follows: bool,
    ) -> BTreeMap<(OwnerScopeKey, String), RadioSourceLineView> {
        self.mod_sources
            .iter()
            .filter(|s| s.available(places))
            .filter_map(|s| {
                let id = (s.spec.owner.clone(), s.spec.key.clone());
                if let Some(line) = &s.spec.line {
                    return Some((
                        id,
                        RadioSourceLineView {
                            into: (self.clock - s.started).max(0.0) as f32,
                            ..line.clone()
                        },
                    ));
                }
                if follows && !self.adopted.contains_key(&s.spec.station) {
                    return None;
                }
                let on = self.programmes.get(&s.spec.station)?.on_air.as_ref()?;
                let part = on.parts.get(on.part)?;
                let file = part.path.clone()?;
                let line = RadioSourceLineView {
                    flat_file: part.stereo.clone().unwrap_or_else(|| file.clone()),
                    song: part.song,
                    file,
                    into: (self.clock - on.started).max(0.0) as f32,
                };

                Some((id, line))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_do_not_overlap_other_listeners() {
        assert!(!is_key(MATE_PIPBOY - 255));
        assert!(!is_key(PIPBOY));
        assert!(is_key(FIRST_KEY));
        assert!(is_key(FIRST_KEY + MAX_RADIO_SOURCES as u32 - 1));
    }

    #[test]
    fn inside_is_flat_outside_fades_with_distance() {
        let mut s = RadioSourceView {
            owner: OwnerScopeKey::new(1, "test", 1, 0, 0),
            key: "car".into(),
            slot: 0,
            instance: 1,
            station: 1,
            pos: [0.0; 3],
            range: 1000.0,
            volume: 0.8,
            listener_inside: true,
            line: None,
        };
        assert_eq!(heard(&s, [5000.0, 0.0, 0.0], None), Some((0.8, None)));
        s.listener_inside = false;
        let (gain, at) = heard(&s, [500.0, 0.0, 0.0], None).expect("in range");
        assert!((gain - 0.4).abs() < 1.0e-5);
        assert_eq!(at, Some([0.0; 3]));
        assert_eq!(heard(&s, [1000.0, 0.0, 0.0], None), None);
        let second = SecondListener(Some(crate::sfx::Ear {
            eye: s.pos,
            heading: 0.0,
        }));
        assert_eq!(
            heard(&s, [1000.0, 0.0, 0.0], Some(&second)),
            Some((0.8, at))
        );
    }
}
