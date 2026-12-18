//! [design] Damped resonances for the balls, wood and rubber. No recorded samples.
use crate::player::Player;
use crate::sfx::{PcmSound, SecondListener, SoundAt};
use bevy::audio::PlaybackSettings;
use bevy::prelude::*;
use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use std::collections::HashMap;

const RATE: u32 = 44_100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Hit {
    Soft,
    Hard,
    Cushion,
    Pocket,
    Rack,
    Shot,
}

#[derive(Message)]
pub(crate) struct Effect(pub Hit, pub u32, pub Option<crate::pool::TableFrame>);

pub(crate) fn play(
    mut events: MessageReader<Effect>,
    mut cache: Local<HashMap<(Hit, u32), PcmSound>>,
    mut last: Local<HashMap<Hit, u32>>,
    mut assets: ResMut<Assets<PcmSound>>,
    player: Option<Res<Player>>,
    second: Option<Res<SecondListener>>,
    mut commands: Commands,
) {
    for &Effect(hit, variant, frame) in events.read() {
        // The six-way physics picks already avoid repeats. Do the same for
        // three-way effects without consuming any more of the game's RNG.
        let variant = if last.get(&hit) == Some(&variant) {
            (variant + 1) % if matches!(hit, Hit::Soft | Hit::Hard) { 6 } else { 3 }
        } else {
            variant
        };
        last.insert(hit, variant);
        let sound = cache.entry((hit, variant)).or_insert_with(|| {
            let samples = synth(hit, variant).into_iter().map(|s| f32::from(s) / 32768.0).collect();
            PcmSound::from_samples(samples, 1, RATE)
        });
        let at = frame.map(|f| SoundAt::new(f.to_world([0.0, 0.0, fnv_game::pool::BALL_Z]), player.as_deref(), second.as_deref()));
        let pcm = sound.with_controls(at.as_ref().map(|a| a.pan.clone()), None, false);
        let mut entity = commands.spawn((AudioPlayer::<PcmSound>(assets.add(pcm)), PlaybackSettings::DESPAWN));
        if let Some(at) = at {
            entity.insert(at);
        }
    }
}

fn tone(out: &mut [f32], ms: usize, hz: f32, decay: f32, gain: f32) {
    for (i, sample) in out.iter_mut().skip(ms * RATE as usize / 1000).enumerate() {
        let t = i as f32 / RATE as f32;
        if t > 8.0 * decay {
            break;
        }
        *sample += gain * (-t / decay).exp() * (std::f32::consts::TAU * hz * t).sin();
    }
}

fn synth(hit: Hit, variant: u32) -> Vec<i16> {
    let mut rng = ChaCha8Rng::seed_from_u64(u64::from(variant));
    let mut jitter = || 0.93 + 0.14 * (rng.next_u32() as f32 / u32::MAX as f32);
    let pitch = jitter();
    let ms = match hit {
        Hit::Soft | Hit::Hard => 60,
        Hit::Shot => 110,
        Hit::Cushion => 160,
        Hit::Pocket => 300,
        Hit::Rack => 420,
    };
    let mut out = vec![0.0; RATE as usize * ms / 1000];
    match hit {
        Hit::Soft | Hit::Hard => {
            let hard = hit == Hit::Hard;
            tone(&mut out, 0, 3320.0 * pitch, 0.006, if hard { 0.49 } else { 0.24 });
            tone(&mut out, 0, 5570.0 * pitch, 0.003, if hard { 0.38 } else { 0.06 });
        }
        Hit::Shot => {
            tone(&mut out, 0, 6320.0 * pitch, 0.002, 0.55);
            tone(&mut out, 0, 740.0 * pitch, 0.014, 0.32);
        }
        Hit::Cushion => {
            tone(&mut out, 0, 192.0 * pitch, 0.022, 0.48);
            tone(&mut out, 0, 278.0 * pitch, 0.009, 0.2);
        }
        Hit::Pocket => {
            tone(&mut out, 0, 3800.0 * pitch, 0.005, 0.42);
            for (ms, gain) in [(32, 0.47), (112, 0.31), (166, 0.21), (205, 0.12)] {
                tone(&mut out, ms, 325.0 * jitter(), 0.017, gain);
                tone(&mut out, ms, 870.0 * jitter(), 0.009, gain * 0.5);
            }
        }
        Hit::Rack => {
            for i in 0..13 {
                let start = i * 30 + ((jitter() - 0.93) * 130.0) as usize;
                tone(&mut out, start, 3680.0 * jitter(), 0.006, 0.44 * jitter());
                tone(&mut out, start, 5230.0 * jitter(), 0.003, 0.23);
            }
        }
    }
    out.into_iter().map(|s| (s * 32767.0).round() as i16).collect()
}

#[test]
fn variants_are_repeatable_distinct_and_have_headroom() {
    for (hit, ms, count) in [(Hit::Soft, 60, 6), (Hit::Hard, 60, 6), (Hit::Cushion, 160, 3),
        (Hit::Shot, 110, 3), (Hit::Pocket, 300, 3), (Hit::Rack, 420, 3)] {
        let mut seen = std::collections::HashSet::new();
        for seed in 0..count {
            let pcm = synth(hit, seed);
            assert_eq!(pcm.len(), RATE as usize * ms / 1000);
            assert_eq!(pcm, synth(hit, seed));
            assert!(pcm.iter().any(|&s| s != 0));
            assert!(pcm.iter().all(|&s| s > i16::MIN && s < i16::MAX));
            assert!(seen.insert(pcm));
        }
    }
}
