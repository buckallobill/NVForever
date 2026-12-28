//! Normalization and publication of the menu drawing scale.
use std::sync::atomic::{AtomicU32, Ordering};

static DRAW_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

pub fn fit_for(scale: f32, android: bool) -> f32 {
    if !scale.is_finite() { return 1.0; }
    let clamped = if android { scale.clamp(0.5, 2.0) } else { scale.clamp(0.5, 1.0) };
    (clamped * 100.0).round() / 100.0
}

pub fn fit(scale: f32) -> f32 {
    fit_for(scale, cfg!(target_os = "android"))
}

pub fn publish(scale: f32) { DRAW_SCALE.store(fit(scale).to_bits(), Ordering::Relaxed); }
pub fn drawing() -> f32 { f32::from_bits(DRAW_SCALE.load(Ordering::Relaxed)) }
