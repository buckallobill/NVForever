//! Shared palette and per-thread drawing scale.
use bevy::prelude::Color;
use std::sync::atomic::{AtomicU32, Ordering};

/// How dark the sheet behind those menus makes the world: the container and barter
/// menus' 0.93 (`nvf_play::menu::look`) [design: list 7 item 2, "the backgrounds need to be
/// darker", the 0.75 of `MENU_BACKING` and the files' 32 of 255 let the world show
/// through the text].
pub const TOP_MENU_SHADE: f32 = 0.93;

/// Amber as 0 to 255 per channel: the default of both interface colours.
pub const AMBER_RGB: [u8; 3] = [255, 182, 66];

/// The colour the HUD and the menus are drawn in, and the one of the Pip-Boy's screens
/// (`nvf_play::ui_colour` sets them from the settings page), packed as `0xRRGGBB`. Global,
/// not a resource: [`amber`] is called from drawing code that has no world at hand.
static HUD_RGB: AtomicU32 = AtomicU32::new(pack(AMBER_RGB));
static PIPBOY_RGB: AtomicU32 = AtomicU32::new(pack(AMBER_RGB));

#[cfg(any(test, feature = "test-support"))]
std::thread_local! {
    static TEST_COLOURS: std::cell::Cell<Option<([u8; 3], [u8; 3])>> =
        const { std::cell::Cell::new(None) };
}

/// Isolate authored palette changes from other test apps.
/// Systems that consume the override must run on this thread.
#[cfg(any(test, feature = "test-support"))]
pub fn colours_at(hud: [u8; 3], pipboy: [u8; 3]) -> impl Drop {
    struct Restore(Option<([u8; 3], [u8; 3])>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_COLOURS.set(self.0);
        }
    }
    Restore(TEST_COLOURS.replace(Some((hud, pipboy))))
}

const fn pack([r, g, b]: [u8; 3]) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

fn unpack(v: u32) -> [u8; 3] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

/// The HUD's and the menus' colour.
pub fn hud_rgb() -> [u8; 3] {
    #[cfg(any(test, feature = "test-support"))]
    if let Some((hud, _)) = TEST_COLOURS.get() {
        return hud;
    }
    unpack(HUD_RGB.load(Ordering::Relaxed))
}

pub fn set_hud_rgb(rgb: [u8; 3]) {
    #[cfg(any(test, feature = "test-support"))]
    if let Some((_, pipboy)) = TEST_COLOURS.get() {
        TEST_COLOURS.set(Some((rgb, pipboy)));
        return;
    }
    HUD_RGB.store(pack(rgb), Ordering::Relaxed);
}

/// The Pip-Boy screens' colour.
pub fn pipboy_rgb() -> [u8; 3] {
    #[cfg(any(test, feature = "test-support"))]
    if let Some((_, pipboy)) = TEST_COLOURS.get() {
        return pipboy;
    }
    unpack(PIPBOY_RGB.load(Ordering::Relaxed))
}

pub fn set_pipboy_rgb(rgb: [u8; 3]) {
    #[cfg(any(test, feature = "test-support"))]
    if let Some((hud, _)) = TEST_COLOURS.get() {
        TEST_COLOURS.set(Some((hud, rgb)));
        return;
    }
    PIPBOY_RGB.store(pack(rgb), Ordering::Relaxed);
}

/// `rgb` at a brightness (0 to 255).
pub fn tint(rgb: [u8; 3], brightness: f32) -> Color {
    let b = brightness / 255.0;
    Color::srgb(f32::from(rgb[0]) / 255.0 * b, f32::from(rgb[1]) / 255.0 * b, f32::from(rgb[2]) / 255.0 * b)
}

/// The interface's colour (the HUD's, [`hud_rgb`]) at a brightness (0 to 255, as the
/// interface files give it).
pub fn amber(brightness: f32) -> Color {
    tint(hud_rgb(), brightness)
}

/// The Pip-Boy screens' colour ([`pipboy_rgb`]) at a brightness, as [`amber`].
pub fn pipboy_amber(brightness: f32) -> Color {
    tint(pipboy_rgb(), brightness)
}

std::thread_local! {
    /// The scale `u` applies on this thread when a scope set one ([`units_at`]); `None`
    /// is the menus' scale (`menu_scale`).
    static UNIT_SCALE: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// While alive, `u` (and so `at`, the text and picture helpers) on this thread draw
/// at the scale it was made with; dropped, they go back to what they drew at before.
/// Outside every scope they draw at the independent menus' scale (`menu_scale`, at
/// most 100%) [design: #2519]; the HUD's systems take `hud_units`. The screens drawn into a texture (the Pip-Boy's pages,
/// the terminal's) take [`original_units`]: their texture keeps its size, the picture of
/// it on the window is what scales.
#[must_use]
pub struct HudUnits(Option<f32>);

impl Drop for HudUnits {
    fn drop(&mut self) {
        UNIT_SCALE.with(|c| c.set(self.0));
    }
}

/// Draw at the original's size until the returned guard is dropped: for nodes laid out
/// in a texture of their own (a canvas camera's target), whose `Vh` is the texture's
/// height, not the window's [design: #1631, the picture of the canvas scales instead],
/// and for what fills the view rather than being a menu (the credits' roll).
pub fn original_units() -> HudUnits {
    units_at(1.0)
}

/// `hud_units` at a given scale.
pub fn units_at(scale: f32) -> HudUnits {
    HudUnits(UNIT_SCALE.with(|c| c.replace(Some(scale))))
}

/// The scale `u` applies here and now: a scope's ([`units_at`]), else the menus'
/// (`menu_scale`).
pub fn unit_scale() -> f32 {
    UNIT_SCALE.with(|c| c.get()).unwrap_or_else(crate::menu_scale::drawing)
}
