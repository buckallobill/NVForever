//! External emittance (docs/spec-notes/world.md §8): references can name an emittance
//! source (REFR XEMI): a region whose weather's sunlight colour at the current hour (the
//! weather on screen when the region lists it, else its likeliest one), or a
//! light's colour times its fade (the tutorials: emittance carries the light's colour and
//! brightness, level-design.md §2), drives them [hypothesis]. It scales:
//! - shapes whose shader property sets BSShaderFlags bit 29 "External_Emittance": the
//!   surface colour of unlit shapes (light beams and rays), the emitted light of lit ones
//!   (glowing windows), where a black emissive colour gives way to the source's;
//! - the colour of LIGH references.
//!
//! The Prospector Saloon shows why: its porch lamp beam and the two lights above the porch
//! name InvertedDaylight regions, whose weathers have black sunlight by day, and the beam
//! is invisible by day in game; its window light rays name NVInteriorRegion, whose
//! weather has warm sunlight by day and black at night, and in game they are warm yellow.
//!
//! Each (material, source) pair gets its own material copy, recoloured when the hour
//! moves; references without XEMI keep the shared material.
//!
//! A source's colour is the same wherever its references stand: it follows the game hour
//! and the region's weather, never which places are loaded. What is measured of *this*
//! place (`EmittanceState::weather_daylight_luma`, the daylight a room's image-based light
//! is lifted by) counts the place the camera is in alone: the lights of a place drawn ahead
//! behind a seamless door (`world::StagedRoot`) are coloured, ready for the crossing, and
//! left out of it [design, #8580].

use fnv_extender::traits::*;
use bevy::prelude::*;
use fnv_world::lighting::{emittance, Emittance, RegionEmittance};
use fnv_world::sky::{srgb_to_linear, weather, ColorType, Weather};
use nvf_assets::nif_material::{display_emissive, emissive_in_display};
use nvf_assets::NifMaterial;
use std::collections::HashMap;

use crate::sky::SkyState;
use crate::world::WorldData;

pub struct EmittancePlugin;

impl Plugin for EmittancePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<EmittanceState>()
            .add_systems(Update, (script_drawn_emittance, update_emittance.after(crate::sky::update_sky).after(crate::lights::sync_script_lights)).chain())
            .add_systems(Last, release_copies);
    }
}

/// A material copy driven by an emittance source, with the colours it started from.
struct Driven {
    copy: Handle<NifMaterial>,
    source: u32,
    base_color: LinearRgba,
    emissive: LinearRgba,
    unlit: bool,
}

#[derive(Resource, Default)]
pub struct EmittanceState {
    copies: HashMap<(AssetId<NifMaterial>, u32), Handle<NifMaterial>>,
    driven: Vec<Driven>,
    /// Resolved XEMI targets; `None` remembers one that is neither a region with a
    /// weather nor a light.
    sources: HashMap<u32, Option<Source>>,
    /// Hour of the last update; `None` forces the next one.
    hour: Option<f32>,
    /// The weather on screen (and the fade's progress) at the last update.
    shown: Option<(u32, Option<u32>, f32)>,
    /// Canonical light record revision used by cached light-backed sources.
    light_revision: Option<u64>,
    /// Each source's factor as display values, as the last update put it on the lights.
    applied: HashMap<u32, [f32; 3]>,
    /// Each region-backed source's weather and colour (display values, 0-255) at its last log
    /// line ([`note_weather_sources`]).
    noted: HashMap<u32, (u32, [u8; 3])>,
    /// Peak linear luminance (0..1) of active weather-backed (`Source::Weather`) emittance
    /// sources on the lights of the place the camera is in (`0.0` when their weathers' sunlight
    /// is black or no weather XEMI is active). The lights of a place staged behind a seamless
    /// door are not this place's: Goodsprings' porch lamps, lit at night only, staged behind
    /// Doc Mitchell's front door, read as full daylight in his house at midnight [observed,
    /// #8580: 0.40 -> 1.00 on staging at 23:30].
    pub weather_daylight_luma: f32,
    /// The staged place's root at the last update: a crossing trades the places, and with
    /// them whose lights are counted.
    staged_root: Option<Entity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoomRayEmittance {
    Daylight,
    OtherRegion,
    Light,
}

enum Source {
    /// A region's weathers by form ID (those that load), and which one shows.
    Weather(RegionEmittance, HashMap<u32, Weather>),
    /// A light's colour × fade, linear (for materials) and as display values (for lights).
    Color(LinearRgba, LinearRgba),
}

/// A light whose colour (display values, lights.rs `display_color`) an emittance source
/// scales.
#[derive(Component)]
pub struct LightEmittance {
    pub source: u32,
    pub color: LinearRgba,
}

impl EmittanceState {
    /// The factor (display values) a region's weather, a source that follows the clock, puts on a
    /// light's own colour: the one the last update actually put on the lights (it skips a step of
    /// less than a game minute); none of a light-backed source (its colour is as the game's light
    /// records and scripts leave it), one not resolved, or before the first update.
    pub(crate) fn weather_factor(&self, source: u32) -> Option<[f32; 3]> {
        matches!(self.sources.get(&source)?.as_ref()?, Source::Weather(..)).then(|| self.applied.get(&source).copied())?
    }

    /// The material copies the light emittance writes (the profile aid's `profile change
    /// sources:` line).
    pub fn copies(&self) -> impl Iterator<Item = AssetId<NifMaterial>> + '_ {
        self.driven.iter().map(|d| d.copy.id())
    }

    fn source(&mut self, world: &WorldData, xemi: u32) -> bool {
        if !self.sources.contains_key(&xemi) { self.light_revision = None; }
        self.sources
            .entry(xemi)
            .or_insert_with(|| match emittance(world.lo, world.schema, xemi)? {
                Emittance::Weather(r) => {
                    let ws: HashMap<u32, Weather> =
                        r.listed.iter().filter_map(|&f| Some((f, weather(world.lo, world.schema, f)?))).collect();
                    ws.contains_key(&r.best).then_some(Source::Weather(r, ws))
                }
                Emittance::Light { color: c, fade } => {
                    let f = fade.max(0.0);
                    let shown = c.map(|b| b as f32 / 255.0 * f);
                    Some(Source::Color(LinearRgba::rgb(srgb_to_linear(c[0]) * f, srgb_to_linear(c[1]) * f, srgb_to_linear(c[2]) * f), LinearRgba::rgb(shown[0], shown[1], shown[2])))
                }
            })
            .is_some()
    }

    pub(crate) fn refresh_session_lights(&mut self, world: &WorldData, game: &fnv_game::Game<'_>) {
        let revision = game.gaps.jip4.light_revision;
        if self.light_revision == Some(revision) { return; }
        self.light_revision = Some(revision);
        for (&form, source) in &mut self.sources {
            if !matches!(source, Some(Source::Color(_, _))) { continue; }
            let Some(original) = fnv_world::lighting::light_data(world.lo, world.schema, form) else { continue };
            let light = game.session_light_data(fnv_sim::FormId(form), original);
            let fade = light.fade.max(0.0);
            let shown = light.color.map(|b| b as f32 / 255.0 * fade);
            *source = Some(Source::Color(
                LinearRgba::rgb(srgb_to_linear(light.color[0]) * fade, srgb_to_linear(light.color[1]) * fade, srgb_to_linear(light.color[2]) * fade),
                LinearRgba::rgb(shown[0], shown[1], shown[2]),
            ));
        }
        self.hour = None;
    }

    /// The material for a shape with external emittance on a reference naming `xemi`:
    /// a copy recoloured by the source, or `None` to keep the shared one.
    pub fn material(&mut self, world: &WorldData, materials: &mut Assets<NifMaterial>, shared: &Handle<NifMaterial>, xemi: u32) -> Option<Handle<NifMaterial>> {
        if !self.source(world, xemi) {
            return None;
        }
        if let Some(h) = self.copies.get(&(shared.id(), xemi)) {
            return Some(h.clone());
        }
        let mut m = materials.get(shared)?.clone();
        // A black emissive colour gives way to the source's: the copy starts from white at
        // the shape's multiplier, with its glow map, and is scaled like any other
        // [hypothesis, world.md §8].
        if let Some(glow) = m.extension.outside_glow.take() {
            m.base.emissive = LinearRgba::rgb(glow.level, glow.level, glow.level);
            m.base.emissive_texture = Some(glow.mask);
        }
        glow_map_in_display(&mut m);
        let (base_color, emissive, unlit) = (m.base.base_color.to_linear(), m.base.emissive, m.base.unlit);
        let copy = materials.add(m);
        self.copies.insert((shared.id(), xemi), copy.clone());
        self.driven.push(Driven { copy: copy.clone(), source: xemi, base_color, emissive, unlit });
        self.hour = None;
        Some(copy)
    }

    /// The driven materials of an animated model's shapes, each with the entity `drawn` for
    /// it. A shape whose material a clip of the rig drives keeps the clip's colour.
    pub fn rig_materials(&mut self, world: &WorldData, materials: &mut Assets<NifMaterial>, rig: &nvf_assets::model::Rig, drawn: &[Entity], xemi: u32) -> Vec<(Entity, Handle<NifMaterial>)> {
        rig.shapes
            .iter()
            .zip(drawn)
            .filter(|(s, _)| s.external_emittance && !s.animated)
            .filter_map(|(s, &e)| Some((e, self.material(world, materials, &s.material, xemi)?)))
            .collect()
    }

    /// The copies held, for the stress census: each is held twice here (`copies`, `driven`).
    pub fn share(&self, materials: &Assets<NifMaterial>) -> nvf_assets::release::CacheShare {
        let mut s = nvf_assets::release::CacheShare::default();
        for h in self.copies.values() {
            s.material(materials, h, 2);
        }
        s
    }

    /// Classify a placed ray's cached XEMI [design, #4698]. The material path resolves it.
    pub(crate) fn room_ray_emittance(&self, sky: &SkyState, xemi: u32) -> Option<RoomRayEmittance> {
        match self.sources.get(&xemi)?.as_ref()? {
            Source::Weather(region, weathers) => {
                let weather = weathers.get(&region.best)?;
                let sunlight = |hour| weather.color(&sky.climate, ColorType::Sunlight, hour).iter().sum::<f32>();
                Some(if sunlight(12.0) > sunlight(0.0) {
                    RoomRayEmittance::Daylight
                } else {
                    RoomRayEmittance::OtherRegion
                })
            }
            Source::Color(..) => Some(RoomRayEmittance::Light),
        }
    }

    /// A room beam takes the same display colour as its original card.
    pub(crate) fn room_ray_colour(&self, sky: &SkyState, xemi: u32) -> Option<Vec3> {
        (self.room_ray_emittance(sky, xemi) == Some(RoomRayEmittance::Daylight)).then(|| {
            let c = color(self.sources[&xemi].as_ref().expect("daylight source"), sky).1;
            Vec3::new(c.red, c.green, c.blue)
        })
    }

    /// Mark a light as driven by `xemi`, if that resolves.
    pub fn light(&mut self, world: &WorldData, xemi: u32, color: LinearRgba) -> Option<LightEmittance> {
        self.hour = None;
        self.source(world, xemi).then_some(LightEmittance { source: xemi, color })
    }
}

/// Every [`SWEEP_SECS`](nvf_assets::release::SWEEP_SECS), drop the copies no entity holds
/// (each is held twice here, in `copies` and `driven`): their references unloaded, or
/// their model was let go of (its material's id is never asked for again). Without this
/// every copy, its textures and its bindless slot stayed for the session, and each was
/// recoloured every game minute (issue #904). A reference drawn again gets a fresh copy.
/// On a travel trim's frames at once, whatever the timer (`TravelTrim::sweep_due`, #5439).
fn release_copies(time: Res<Time<Real>>, mut state: ResMut<EmittanceState>, trim: Option<Res<nvf_assets::release::TravelTrim>>, mut since: Local<f32>) {
    if !nvf_assets::release::TravelTrim::sweep_due(&mut since, time.delta_secs(), trim.as_deref()) {
        return;
    }
    let s = &mut *state;
    if nvf_assets::release::retain_held(&mut s.copies, 2) > 0 {
        let kept: std::collections::HashSet<AssetId<NifMaterial>> = s.copies.values().map(Handle::id).collect();
        s.driven.retain(|d| kept.contains(&d.copy.id()));
    }
}

/// Shapes drawn by scripts (`nvf_play::script_draw`) whose colour an emittance source
/// drives get their driven material copy, as streamed references do (world.rs).
fn script_drawn_emittance(
    mut commands: Commands,
    world: Option<Res<WorldData>>,
    mut state: ResMut<EmittanceState>,
    mut materials: ResMut<Assets<NifMaterial>>,
    mut shapes: Query<(Entity, &mut MeshMaterial3d<NifMaterial>, &nvf_play::script_draw::WantsEmittance)>,
    mut logged: Local<std::collections::HashSet<u32>>,
) {
    let Some(world) = world else { return };
    for (e, mut m, w) in &mut shapes {
        if let Some(copy) = state.material(&world, &mut materials, &m.0, w.0) {
            m.0 = copy;
            if logged.insert(w.0) {
                info!("emittance: shapes drawn by scripts take source {:#010x}", w.0);
            }
        }
        commands.entity(e).remove::<nvf_play::script_draw::WantsEmittance>();
    }
}

/// The emittance colour of a source at the sky's hour: linear, and as display values for
/// lights (a light's colour × fade, as the display-value lighting sum takes a light's,
/// world.md §8) [hypothesis]. A region's colour is its shown weather's sunlight; while
/// the sky fades between weathers it fades from the outgoing weather's pick to the
/// incoming one's by the same progress [hypothesis, as the sky's own colours fade]: the game's
/// weather fade (`SkyState::prev`, `fade`), not the drawn one, since these lights' colours are
/// what the stealth light and GetActorLightAmount / GetLightAmountAtPoint read (detection.rs); in a
/// stretched fade such a light may change up to 90 s ahead of the drawn sky [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
fn color(source: &Source, sky: &SkyState) -> (LinearRgba, LinearRgba) {
    match source {
        Source::Weather(r, ws) => {
            let sun = |current: Option<u32>| {
                let w = ws.get(&r.shown(current)).or_else(|| ws.get(&r.best));
                w.map_or([0.0; 3], |w| w.color(&sky.climate, ColorType::Sunlight, sky.hour))
            };
            let now = sun(Some(sky.weather.form_id));
            let c = match &sky.prev {
                Some(p) => {
                    let before = sun(Some(p.form_id));
                    let t = sky.fade.clamp(0.0, 1.0);
                    [0, 1, 2].map(|i| before[i] + (now[i] - before[i]) * t)
                }
                None => now,
            };
            let d = c.map(crate::lights::linear_to_display);
            (LinearRgba::rgb(c[0], c[1], c[2]), LinearRgba::rgb(d[0], d[1], d[2]))
        }
        Source::Color(c, d) => (*c, *d),
    }
}

/// Log line `emittance: source 0x… follows <weather> at <hh:mm> (the sky's weather: <weather>):
/// sunlight (r, g, b)` for each region-backed source: when it is first coloured, when the
/// weather it follows changes and when its colour (display values, 0-255) has moved 16
/// levels since the last line; so a log says what the windows of a room were given and
/// from which weather [design, #8580].
fn note_weather_sources(state: &mut EmittanceState, sky: &SkyState) {
    let s = &mut *state;
    let mut ids: Vec<u32> = s.sources.iter().filter(|(_, v)| matches!(v, Some(Source::Weather(..)))).map(|(&k, _)| k).collect();
    ids.sort_unstable();
    for id in ids {
        let (Some(Some(Source::Weather(r, ws))), Some(d)) = (s.sources.get(&id), s.applied.get(&id)) else { continue };
        let shown = r.shown(Some(sky.weather.form_id));
        let bytes = d.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        if s.noted.get(&id).is_some_and(|(w, b)| *w == shown && (0..3).all(|i| b[i].abs_diff(bytes[i]) < 16)) {
            continue;
        }
        s.noted.insert(id, (shown, bytes));
        let name = ws.get(&shown).or_else(|| ws.get(&r.best)).and_then(|w| w.edid.clone()).unwrap_or_else(|| format!("{shown:08X}"));
        let h = sky.hour.rem_euclid(24.0);
        info!(
            "emittance: source {id:#010x} follows {name} at {:02}:{:02} (the sky's weather: {}): sunlight ({}, {}, {})",
            h as u32,
            ((h.fract() * 60.0) as u32).min(59),
            sky.weather.edid.as_deref().unwrap_or("?"),
            bytes[0],
            bytes[1],
            bytes[2]
        );
    }
}

/// The glow map of a lit shape under a source is formed in display values: texture × map ×
/// colour × multiplier × the image-space scale, added to the lit surface [hypothesis, from
/// the original's Tops and Gomorrah windows, gift shop neon and Hoover Dam lamps at night;
/// world.md §8 "External emittance"]. A driven shape without a glow map keeps the linear rule, and
/// additive and multiply shapes their own display sums.
fn glow_map_in_display(m: &mut NifMaterial) {
    if m.base.unlit || m.base.emissive_texture.is_none() || emissive_in_display(m.base.alpha_mode) {
        return;
    }
    let e = m.base.emissive;
    let level = e.red.max(e.green).max(e.blue);
    if level <= 0.0 {
        return;
    }
    // The step from the level to its display value goes to the shader (emissive_rule.y), so
    // the bounce light, which reads the emissive colour, keeps the shape's own level.
    let rise = display_emissive(level) / level;
    let channel = |c: f32| display_emissive(c.max(0.0)) / rise;
    m.base.emissive = LinearRgba::rgb(channel(e.red), channel(e.green), channel(e.blue));
    m.extension.emissive_rule.y = rise;
}

fn scale(a: LinearRgba, b: LinearRgba) -> LinearRgba {
    LinearRgba::new(a.red * b.red, a.green * b.green, a.blue * b.blue, a.alpha)
}

fn linear_luma(c: LinearRgba) -> f32 {
    (0.2126 * c.red + 0.7152 * c.green + 0.0722 * c.blue).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update_emittance(
    sky: Res<SkyState>,
    world: Option<Res<WorldData>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut state: ResMut<EmittanceState>,
    mut materials: ResMut<Assets<NifMaterial>>,
    mut lights: Query<(Entity, &LightEmittance, Option<&mut PointLight>, Option<&mut SpotLight>)>,
    changed: Query<(), Changed<LightEmittance>>,
    mut removed_lights: RemovedComponents<LightEmittance>,
    staged: crate::world::StagedHold,
) {
    if let (Some(world), Some(game)) = (world, script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game)) {
        state.refresh_session_lights(&world, game);
    }
    let moved = state.hour.is_none_or(|h| (h - sky.hour).abs() > 1.0 / 60.0);
    // The game's fade, as `color` (#5492).
    let shown = (sky.weather.form_id, sky.prev.as_ref().map(|p| p.form_id), if sky.prev.is_some() { sky.fade } else { 1.0 });
    let weather_moved = state.shown.is_none_or(|(w, p, f)| w != shown.0 || p != shown.1 || (f - shown.2).abs() > 0.01);
    let removed = !removed_lights.is_empty();
    removed_lights.clear();
    // The place staged behind a seamless door, while it holds anything: its lights are not
    // counted as this place's, and a crossing (the places traded) counts again.
    let staged_root = staged.0.single().ok();
    let places_moved = state.staged_root != staged_root;
    if !moved && !weather_moved && changed.is_empty() && !removed && !places_moved {
        return;
    }
    state.staged_root = staged_root;
    state.hour = Some(sky.hour);
    state.shown = Some(shown);
    let colors: HashMap<u32, (LinearRgba, LinearRgba)> =
        state.sources.iter().filter_map(|(&k, s)| Some((k, color(s.as_ref()?, &sky)))).collect();
    state.applied = colors.iter().map(|(&k, (_, d))| (k, [d.red, d.green, d.blue])).collect();
    note_weather_sources(&mut state, &sky);
    for d in &state.driven {
        let Some(&(e, _)) = colors.get(&d.source) else { continue };
        // Only a colour that changes is written: taking the material mutably marks it
        // changed, and its bindless slab is sent to the GPU again whatever was written.
        let Some(m) = materials.get(&d.copy) else { continue };
        if d.unlit {
            let c = Color::LinearRgba(scale(d.base_color, e));
            if m.base.base_color != c {
                if let Some(mut m) = materials.get_mut(&d.copy) {
                    m.base.base_color = c;
                }
            }
        } else {
            let c = scale(d.emissive, e);
            if m.base.emissive != c {
                if let Some(mut m) = materials.get_mut(&d.copy) {
                    m.base.emissive = c;
                }
            }
        }
    }
    let mut weather_luma = 0.0f32;
    for (entity, l, point, spot) in &mut lights {
        let Some(&(lin_e, disp_e)) = colors.get(&l.source) else { continue };
        let here = staged_root.is_none_or(|root| !crate::particles::under(entity, &staged.1, root));
        if here && matches!(state.sources.get(&l.source), Some(Some(Source::Weather(..)))) {
            weather_luma = weather_luma.max(linear_luma(lin_e));
        }
        let c = Color::LinearRgba(scale(l.color, disp_e));
        if let Some(mut p) = point {
            p.color = c;
        }
        if let Some(mut s) = spot {
            s.color = c;
        }
    }
    if (state.weather_daylight_luma - weather_luma).abs() > 0.05 {
        info!("emittance: daylight on this place's lights {:.2} -> {weather_luma:.2}", state.weather_daylight_luma);
    }
    state.weather_daylight_luma = weather_luma;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_per_channel() {
        let s = scale(LinearRgba::new(1.0, 0.5, 0.25, 0.3), LinearRgba::rgb(0.5, 1.0, 0.0));
        assert_eq!((s.red, s.green, s.blue, s.alpha), (0.5, 0.5, 0.0, 0.3));
    }

    /// Only a lit shape with a glow map has its light formed in display values.
    #[test]
    fn a_driven_glow_map_is_formed_in_display_values() {
        let map: Handle<Image> = Handle::Uuid(bevy::asset::uuid::Uuid::from_u128(9), default());
        let shape = |mode, unlit, map: Option<Handle<Image>>| {
            let mut m = NifMaterial::default();
            (m.base.alpha_mode, m.base.unlit, m.base.emissive_texture) = (mode, unlit, map);
            m.base.emissive = LinearRgba::rgb(3.0, 0.5, 0.0);
            glow_map_in_display(&mut m);
            (m.extension.emissive_rule, m.base.emissive)
        };
        for mode in [AlphaMode::Opaque, AlphaMode::Mask(0.5), AlphaMode::Blend] {
            let (rule, e) = shape(mode, false, Some(map.clone()));
            assert_eq!((rule.x, rule.z, rule.w), (0.0, 0.0, 0.0), "{mode:?}");
            assert!((e.red - 3.0).abs() < 1e-4, "its level is kept: {e:?}");
            for (drawn, stored) in [(e.red, 3.0f32), (e.green, 0.5), (e.blue, 0.0)] {
                assert!((drawn * rule.y - stored.powf(2.2)).abs() < 1e-3, "{drawn} x {} for {stored}", rule.y);
            }
        }
        for (what, other) in [
            ("no glow map", shape(AlphaMode::Opaque, false, None)),
            ("unlit", shape(AlphaMode::Opaque, true, Some(map.clone()))),
            ("additive", shape(AlphaMode::Add, false, Some(map.clone()))),
            ("multiply", shape(AlphaMode::Multiply, false, Some(map.clone()))),
        ] {
            assert_eq!(other, (Vec4::ZERO, LinearRgba::rgb(3.0, 0.5, 0.0)), "{what} keeps its rule");
        }
    }

    /// A made-up lit window or neon tube: one square whose lit shader has these BSShaderFlags,
    /// over a material with this emissive colour and multiplier, and this glow map (none if
    /// empty). With `held`, a controller keys the emissive colour to these greys, a second
    /// apart. Synthetic, no game data.
    fn lit_square_held(shader_flags: u32, emissive: [f32; 3], mult: f32, glow: &str, held: &[f32]) -> Vec<u8> {
        use crate::outfits::tests::{av_object, floats, nif, words};
        let mut root = av_object(0);
        words(&mut root, &[1, 1, 0]); // one child, effects
        let mut shape = av_object(1);
        shape.truncate(shape.len() - 8); // its property count and collision, written again
        words(&mut shape, &[2, 3, 4, u32::MAX]); // two properties, no collision
        words(&mut shape, &[2, u32::MAX, 0, u32::MAX]); // data, skin, materials, active
        shape.push(0); // material needs update
        let mut data = vec![];
        words(&mut data, &[0]); // group id
        data.extend(4u16.to_le_bytes());
        data.extend([0, 0, 1]); // keep, compress, has vertices
        floats(&mut data, &[0.0, 0.0, 0.0, 100.0, 0.0, 0.0, 0.0, 100.0, 0.0, 100.0, 100.0, 0.0]);
        data.extend(1u16.to_le_bytes()); // one UV set
        data.push(0); // no normals
        floats(&mut data, &[50.0, 50.0, 0.0, 71.0]); // bounding sphere
        data.push(0); // no vertex colours
        floats(&mut data, &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        data.extend(0u16.to_le_bytes()); // consistency
        words(&mut data, &[u32::MAX]); // additional data
        for v in [2u16, 1, 4] {
            data.extend(v.to_le_bytes()); // triangles, strips, strip length
        }
        data.push(1); // has points
        for v in [0u16, 1, 2, 3] {
            data.extend(v.to_le_bytes());
        }
        let mut material = vec![];
        words(&mut material, &[u32::MAX, 0, if held.is_empty() { u32::MAX } else { 6 }]);
        floats(&mut material, &[0.0, 0.0, 0.0, emissive[0], emissive[1], emissive[2], 10.0, 1.0, mult]);
        let mut shader = vec![];
        words(&mut shader, &[u32::MAX, 0, u32::MAX]);
        shader.extend(1u16.to_le_bytes());
        words(&mut shader, &[1, shader_flags, 0]);
        floats(&mut shader, &[1.0]);
        words(&mut shader, &[3, 5]); // clamp mode, texture set
        floats(&mut shader, &[0.0]);
        words(&mut shader, &[0]);
        floats(&mut shader, &[4.0, 1.0]);
        let mut textures = vec![];
        words(&mut textures, &[3]); // diffuse, normal and glow map
        for path in ["", "", glow] {
            words(&mut textures, &[path.len() as u32]);
            textures.extend(path.as_bytes());
        }
        let mut blocks = vec![("NiNode", root), ("NiTriStrips", shape), ("NiTriStripsData", data), ("NiMaterialProperty", material), ("BSShaderPPLightingProperty", shader), ("BSShaderTextureSet", textures)];
        if !held.is_empty() {
            let mut controller = vec![];
            words(&mut controller, &[u32::MAX]); // no next one
            controller.extend(76u16.to_le_bytes()); // active, clamped
            floats(&mut controller, &[1.0, 0.0, 0.0, (held.len() - 1) as f32]); // frequency, phase, start, stop
            words(&mut controller, &[3, 7]); // the material, the interpolator
            controller.extend(3u16.to_le_bytes()); // the emissive colour
            let mut interpolator = vec![];
            floats(&mut interpolator, &[f32::MIN; 3]);
            words(&mut interpolator, &[8]);
            let mut keys = vec![];
            words(&mut keys, &[held.len() as u32, 1]); // linear
            for (i, &v) in held.iter().enumerate() {
                floats(&mut keys, &[i as f32, v, v, v]);
            }
            blocks.extend([("NiMaterialColorController", controller), ("NiPoint3Interpolator", interpolator), ("NiPosData", keys)]);
        }
        nif(&blocks, &["Root", "Pane"])
    }

    fn lit_square(shader_flags: u32, emissive: [f32; 3], mult: f32, glow: &str) -> Vec<u8> {
        lit_square_held(shader_flags, emissive, mult, glow, &[])
    }

    /// #3035, a lamp whose controller only holds its black emissive colour black: it is the
    /// shape without the controller, still and lit by its source. One whose keys leave black
    /// keeps its clip and waits for no source, and so does one that stores a colour the
    /// controller blackens.
    #[test]
    fn a_controller_that_holds_black_leaves_the_shape_to_its_source() {
        use crate::outfits::tests::asset_fixture_with;
        use bevy::ecs::system::RunSystemOnce;
        const FLAG: u32 = 1 << 29;
        const GLOW: &str = "textures\\lamp_g.dds";
        let (mut app, _files) = asset_fixture_with(|dir| {
            std::fs::create_dir_all(dir.join("textures")).unwrap();
            std::fs::write(dir.join("textures").join("lamp_g.dds"), crate::lodgen::encode_dds_bc1(&[(4, vec![[255; 4]; 16])])).unwrap();
            for (name, bytes) in [
                ("held", lit_square_held(FLAG, [0.0; 3], 1.0, GLOW, &[0.0, 0.0, 0.0])),
                ("flickers", lit_square_held(FLAG, [0.0; 3], 1.0, GLOW, &[0.0, 0.5, 0.0])),
                ("blackened", lit_square_held(FLAG, [1.0; 3], 1.0, GLOW, &[0.0, 0.0])),
            ] {
                std::fs::write(dir.join("meshes").join(format!("{name}.nif")), bytes).unwrap();
            }
        });
        let mut load = |name: &str| {
            let path = format!("meshes\\{name}.nif");
            app.world_mut()
                .run_system_once(move |mut models: nvf_assets::model::ModelCtx| {
                    let model = models.model(&path).expect("the synthetic model loads");
                    let shared = model.shapes.first().map(|s| s.material.clone()).or_else(|| model.rig.as_ref().map(|r| r.shapes[0].material.clone())).unwrap();
                    (model.rig.is_some(), models.materials.get(&shared).unwrap().extension.outside_glow.is_some())
                })
                .unwrap()
        };
        assert_eq!(load("held"), (false, true), "no clip, and a glow for its source");
        assert_eq!(load("flickers"), (true, false), "its clip plays");
        assert_eq!(load("blackened"), (true, false), "its clip plays");
    }

    /// A lit shape with External Emittance whose own emissive colour is black takes the
    /// source's colour at its own multiplier: lit at night under a region that is black by
    /// day, and dark by day. One with a colour of its own is scaled as before, and a black
    /// one without the flag or a glow map, or on a reference without a source, stays dark.
    #[test]
    fn a_black_emissive_colour_takes_the_sources() {
        use crate::outfits::tests::{asset_fixture_with, empty_world_data};
        use bevy::ecs::system::RunSystemOnce;
        const FLAG: u32 = 1 << 29;
        const NIGHT: [u8; 3] = [255, 207, 117];
        const GLOW: &str = "textures\\pane_g.dds";
        let (mut app, _files) = asset_fixture_with(|dir| {
            std::fs::create_dir_all(dir.join("textures")).unwrap();
            std::fs::write(dir.join("textures").join("pane_g.dds"), crate::lodgen::encode_dds_bc1(&[(4, vec![[255; 4]; 16])])).unwrap();
            for (name, bytes) in [
                ("black", lit_square(FLAG, [0.0; 3], 6.0, GLOW)),
                ("tinted", lit_square(FLAG, [1.0, 0.5, 0.0], 6.0, "")),
                ("noflag", lit_square(0, [0.0; 3], 6.0, GLOW)),
                ("nomult", lit_square(FLAG, [0.0; 3], 0.0, GLOW)),
                ("nomap", lit_square(FLAG, [0.0; 3], 6.0, "")),
            ] {
                std::fs::write(dir.join("meshes").join(format!("{name}.nif")), bytes).unwrap();
            }
        });
        let mut w = Weather { form_id: 0x15e, colors: vec![vec![[0; 3]; 4]; 10], ..Default::default() };
        // 4 times: sunrise, day, sunset, night.
        w.colors[ColorType::Sunlight as usize] = vec![[0; 3], [0; 3], [0; 3], NIGHT];
        let region = RegionEmittance { listed: vec![w.form_id], best: w.form_id };
        let mut sky = SkyState::default();
        (sky.climate.sunrise, sky.climate.sunset, sky.hour) = ((5.0, 7.0), (18.0, 20.0), 23.5);
        sky.weather.form_id = w.form_id;
        let mut state = EmittanceState::default();
        state.sources.insert(1, Some(Source::Weather(region, HashMap::from([(w.form_id, w)]))));
        app.insert_resource(empty_world_data()).insert_resource(sky).insert_resource(state);
        // (flagged, shared material, driven copy) of a model's one shape.
        let mut load = |name: &str| {
            let path = format!("meshes\\{name}.nif");
            app.world_mut()
                .run_system_once(move |world: Res<WorldData>, mut state: ResMut<EmittanceState>, mut models: nvf_assets::model::ModelCtx| {
                    let model = models.model(&path).expect("the synthetic model loads");
                    let [shape] = &model.shapes[..] else { panic!("one shape") };
                    let copy = state.material(&world, &mut models.materials, &shape.material, 1).unwrap();
                    (shape.external_emittance, shape.material.clone(), copy)
                })
                .unwrap()
        };
        let (black, tinted, noflag, nomult, nomap) = (load("black"), load("tinted"), load("noflag"), load("nomult"), load("nomap"));
        assert!(black.0 && tinted.0 && nomult.0 && nomap.0 && !noflag.0, "world.rs drives the flagged shapes only");
        // The same shape in an animated model takes the same driven copy; one without the flag,
        // or whose colour a clip drives, keeps its own.
        let entities: Vec<Entity> = (0..3).map(|_| app.world_mut().spawn_empty().id()).collect();
        let shape = |external_emittance, animated| nvf_assets::model::RigShape {
            node: 0, mesh: default(), material: black.1.clone(), skin: None, look: (String::new(), [0.0; 3], 6.0, 1.0),
            refraction: 0.0, external_emittance, animated, morph: None, block: 0,
        };
        let rig = nvf_assets::model::Rig {
            nodes: vec![], shapes: vec![shape(true, false), shape(false, false), shape(true, true)],
            idle: None, door: None, groups: vec![], effect: None,
        };
        let drawn = entities.clone();
        let driven = app
            .world_mut()
            .run_system_once(move |world: Res<WorldData>, mut state: ResMut<EmittanceState>, mut materials: ResMut<Assets<NifMaterial>>| {
                state.rig_materials(&world, &mut materials, &rig, &drawn, 1)
            })
            .unwrap();
        assert_eq!(driven, [(entities[0], black.2.clone())]);
        let mut schedule = Schedule::default();
        schedule.add_systems(update_emittance);
        let emissive = |app: &App, h: &Handle<NifMaterial>| {
            let e = app.world().resource::<Assets<NifMaterial>>().get(h).unwrap().base.emissive;
            [e.red, e.green, e.blue]
        };
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        let night = NIGHT.map(srgb_to_linear);

        schedule.run(app.world_mut());
        let got = emissive(&app, &black.2);
        assert!(near(got, night.map(|c| c * 6.0)), "black takes the source's colour x 6 at night: {got:?}");
        let got = emissive(&app, &tinted.2);
        assert!(near(got, [night[0] * 6.0, night[1] * 3.0, 0.0]), "a colour of its own is scaled: {got:?}");
        assert_eq!(emissive(&app, &nomult.2), [0.0; 3], "a multiplier of 0 emits nothing");
        assert_eq!(emissive(&app, &nomap.2), [0.0; 3], "without a glow map it stays dark");
        for shared in [&black.1, &noflag.1] {
            assert_eq!(emissive(&app, shared), [0.0; 3], "undriven: dark, as its own colour says");
        }

        app.world_mut().resource_mut::<SkyState>().hour = 12.0;
        schedule.run(app.world_mut());
        assert_eq!(emissive(&app, &black.2), [0.0; 3], "the region is black by day");
    }

    #[test]
    fn weather_daylight_luma_follows_time_and_presence() {
        assert_eq!(linear_luma(LinearRgba::BLACK), 0.0);
        assert!(linear_luma(LinearRgba::rgb(0.9, 0.8, 0.5)) > 0.7);

        let mut w = Weather { form_id: 0x15e, colors: vec![vec![[0; 3]; 4]; 10], ..Default::default() };
        // 4 times: sunrise, day, sunset, night; ColorType::Sunlight == 2.
        w.colors[ColorType::Sunlight as usize] = vec![
            [200, 160, 100],
            [255, 227, 170],
            [200, 140, 90],
            [0, 0, 0],
        ];
        let mut ws = HashMap::new();
        ws.insert(w.form_id, w);
        let region = RegionEmittance { listed: vec![0x15e], best: 0x15e };

        let mut world = World::new();
        let mut sky = SkyState::default();
        sky.climate.sunrise = (5.0, 7.0);
        sky.climate.sunset = (18.0, 20.0);
        sky.weather.form_id = 0x15e;
        sky.hour = 12.0;

        let mut state = EmittanceState::default();
        state.sources.insert(1, Some(Source::Weather(region, ws)));
        world.insert_resource(sky);
        world.insert_resource(state);
        world.insert_resource(Assets::<NifMaterial>::default());

        let light_e = world
            .spawn((LightEmittance { source: 1, color: LinearRgba::WHITE }, PointLight::default()))
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(update_emittance);

        // Noon: weather source lights up and reports positive daylight luminance.
        schedule.run(&mut world);
        assert!(world.resource::<EmittanceState>().weather_daylight_luma > 0.5);

        // Midnight: weather source turns black and daylight luminance drops to 0.
        world.resource_mut::<SkyState>().hour = 0.0;
        schedule.run(&mut world);
        assert_eq!(world.resource::<EmittanceState>().weather_daylight_luma, 0.0);

        // Back to noon, then despawn the cell's light: removal triggers reset to 0.
        world.resource_mut::<SkyState>().hour = 12.0;
        schedule.run(&mut world);
        assert!(world.resource::<EmittanceState>().weather_daylight_luma > 0.5);
        world.despawn(light_e);
        schedule.run(&mut world);
        assert_eq!(world.resource::<EmittanceState>().weather_daylight_luma, 0.0);
    }

    /// #8580: what a room's image-based light is lifted by counts the lights of the place the
    /// camera is in. A place staged behind a seamless door has lamps of its own (a town's porch
    /// lamps name a region whose weather has sunlight at night only): they are coloured for the
    /// crossing and change nothing here, and after the crossing they are this place's.
    #[test]
    fn a_staged_places_lights_are_not_this_places_daylight() {
        use crate::world::StagedRoot;
        let weather = |id: u32, day: [u8; 3], night: [u8; 3]| {
            let mut w = Weather { form_id: id, colors: vec![vec![[0; 3]; 4]; 10], ..Default::default() };
            // 4 times: sunrise, day, sunset, night.
            w.colors[ColorType::Sunlight as usize] = vec![day, day, day, night];
            w
        };
        // The room's windows: sunlight by day, black at night. The town's lamps: the reverse.
        let (windows, lamps) = (weather(0x15e, [255, 227, 170], [0; 3]), weather(0x15f, [0; 3], [255; 3]));
        let mut world = World::new();
        let mut sky = SkyState::default();
        (sky.climate.sunrise, sky.climate.sunset, sky.hour) = ((5.0, 7.0), (18.0, 20.0), 23.5);
        sky.weather.form_id = 0x15e;
        let mut state = EmittanceState::default();
        for (source, w) in [(1, windows), (2, lamps)] {
            let region = RegionEmittance { listed: vec![w.form_id], best: w.form_id };
            state.sources.insert(source, Some(Source::Weather(region, HashMap::from([(w.form_id, w)]))));
        }
        world.insert_resource(sky);
        world.insert_resource(state);
        world.insert_resource(Assets::<NifMaterial>::default());
        let light = |source| (LightEmittance { source, color: LinearRgba::WHITE }, PointLight::default());
        let here = world.spawn_empty().id();
        let window_light = world.spawn((light(1), ChildOf(here))).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(update_emittance);
        let luma = |world: &World| world.resource::<EmittanceState>().weather_daylight_luma;
        let lit = |world: &World, e: Entity| world.get::<PointLight>(e).unwrap().color.to_linear().red;

        // Night, nothing staged: the windows are black and so is the daylight.
        schedule.run(&mut world);
        assert_eq!((luma(&world), lit(&world, window_light)), (0.0, 0.0));

        // The town is staged behind the door, its lamps under a cell of the staged root: lit,
        // as the town's own night has them, and no daylight in the room.
        let there = world.spawn(StagedRoot).id();
        let cell = world.spawn(ChildOf(there)).id();
        let lamp = world.spawn((light(2), ChildOf(cell))).id();
        schedule.run(&mut world);
        assert!(lit(&world, lamp) > 0.99, "the staged lamp has its colour for the crossing");
        assert_eq!(luma(&world), 0.0, "a staged place's lamps are not daylight in this room");
        assert_eq!(lit(&world, window_light), 0.0, "the room's window light stays the night's");

        // Through the door: the places are traded, with no light added, removed or changed and
        // the hour where it was. The lamps are this place's now.
        world.entity_mut(there).remove::<StagedRoot>();
        world.entity_mut(here).insert(StagedRoot);
        schedule.run(&mut world);
        assert!(luma(&world) > 0.99, "after the crossing the lamps are counted, the room's lights are not");

        // By day the room's windows are its daylight whatever is staged.
        world.entity_mut(here).remove::<StagedRoot>();
        world.entity_mut(there).insert(StagedRoot);
        world.resource_mut::<SkyState>().hour = 12.0;
        schedule.run(&mut world);
        assert!(luma(&world) > 0.5 && lit(&world, window_light) > 0.5, "by day the windows are lit");
        assert_eq!(lit(&world, lamp), 0.0, "and the town's lamps are out");
    }

    /// #5492: a weather-driven light's colour follows the game's weather fade, which the stealth
    /// light and GetActorLightAmount read (detection.rs), never the drawn one: the drawn fade at
    /// 0.1 or 0.9 gives the same colour, the game's at another fraction another.
    #[test]
    fn a_weather_lights_colour_follows_the_games_fade() {
        let weather = |id: u32, sun: [u8; 3]| {
            let mut w = Weather { form_id: id, colors: vec![vec![[0; 3]; 4]; 10], ..Default::default() };
            w.colors[ColorType::Sunlight as usize] = vec![sun; 4];
            w
        };
        let (bright, dark) = (weather(0x15e, [255, 220, 160]), weather(0x15f, [10, 10, 10]));
        let colour = |game_fade: f32, look_fade: f32| {
            let mut ws = HashMap::new();
            ws.insert(bright.form_id, bright.clone());
            ws.insert(dark.form_id, dark.clone());
            let mut world = World::new();
            let mut sky = SkyState::default();
            (sky.climate.sunrise, sky.climate.sunset, sky.hour) = ((5.0, 7.0), (18.0, 20.0), 12.0);
            sky.weather = bright.clone();
            (sky.prev, sky.fade) = (Some(dark.clone()), game_fade);
            (sky.look.prev, sky.look.fade) = (Some(dark.clone()), look_fade);
            let mut state = EmittanceState::default();
            state.sources.insert(1, Some(Source::Weather(RegionEmittance { listed: vec![0x15e, 0x15f], best: 0x15e }, ws)));
            world.insert_resource(sky);
            world.insert_resource(state);
            world.insert_resource(Assets::<NifMaterial>::default());
            let light = world.spawn((LightEmittance { source: 1, color: LinearRgba::WHITE }, PointLight::default())).id();
            let mut schedule = Schedule::default();
            schedule.add_systems(update_emittance);
            schedule.run(&mut world);
            world.get::<PointLight>(light).unwrap().color
        };
        assert_eq!(colour(0.5, 0.1), colour(0.5, 0.9), "the drawn fade changes nothing");
        assert_ne!(colour(0.5, 0.1), colour(0.9, 0.1), "the game's fade moves it");
    }
}
