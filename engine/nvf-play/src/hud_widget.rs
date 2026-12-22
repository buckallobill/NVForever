//! A row drawn as part of the game's HUD for a mod: the HUD's font and glow, the player's
//! HUD colour, a tick bar like the health and action point bars, standing just above the
//! ammo corner or the health corner at every resolution and HUD size [design]. A mod asks
//! for one through `hud-overlay.draw-text` with [`MARK`]; nothing is drawn otherwise.
//!
//! The text is `MARK hud MARK anchor MARK row MARK words MARK ratio MARK icons`, `anchor`
//! `ammo` or `health`, `row` 0 to 5 upwards, `ratio` empty for no bar, `icons` the mod's
//! own pictures, comma separated. A pure red spec colour draws the HUD's warning colour;
//! any other the player's HUD colour. The spec's alpha is kept. Photo mode hides the rows,
//! in co-op too, where the world keeps running under it.

use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use nvf_assets::GameData;

use crate::interface::{amber, at, bc_supported, plain_font, screen_face, set_line, set_scaled_bitmap_line, u, Face, Kept};

/// Parts the text from ordinary words: an invisible format character no label uses.
pub const MARK: char = '\u{2063}';

/// The widest a row is, its height, and the space between its pieces, in interface units.
const WIDTH: f32 = 420.0;
const ROW: f32 = 26.0;
const GAP: f32 = 10.0;
/// The words' baseline in the row.
const BASE: f32 = 20.0;
/// A bar: its ticks, the room of each, and their block, as the HUD's own but half as high.
const TICKS: usize = 18;
const TICK_STEP: f32 = 8.0;
const TICK_WIDTH: f32 = 6.0;
const TICK_HEIGHT: f32 = 10.0;
const ICON: f32 = 20.0;
const MOST_ROWS: u8 = 6;
const MOST_ICONS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Ammo,
    Health,
}

/// What the text of a row asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub anchor: Anchor,
    pub row: u8,
    pub words: String,
    pub ratio: Option<f32>,
    pub icons: Vec<String>,
}

/// The row `text` asks for; `None` for ordinary words.
pub fn parse(text: &str) -> Option<Row> {
    let mut f = text.strip_prefix(MARK)?.split(MARK);
    if f.next()? != "hud" {
        return None;
    }
    let anchor = match f.next()? {
        "ammo" => Anchor::Ammo,
        "health" => Anchor::Health,
        _ => return None,
    };
    let row = f.next()?.parse::<u8>().ok().filter(|r| *r < MOST_ROWS)?;
    let words = f.next()?.to_owned();
    let ratio = match f.next()? {
        "" => None,
        r => Some(r.parse::<f32>().ok().filter(|r| r.is_finite())?.clamp(0.0, 1.0)),
    };
    let icons = f.next()?.split(',').filter(|s| !s.is_empty()).take(MOST_ICONS).map(str::to_owned).collect();
    Some(Row { anchor, row, words, ratio, icons })
}

/// Ticks lit of a bar at `ratio`: none only when it is empty.
pub fn lit(ratio: f32) -> usize {
    if ratio <= 0.0 {
        return 0;
    }
    ((ratio * TICKS as f32).round() as usize).clamp(1, TICKS)
}

/// A row on the screen, on a node the size of the view.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct HudWidget {
    pub row: Row,
    pub icons: Vec<Handle<Image>>,
    pub color: Color,
}

/// What a row's node needs to be spawned with: the whole view, drawn at the HUD size of its
/// corner.
pub fn bundle(widget: HudWidget) -> impl Bundle {
    let part = match widget.row.anchor {
        Anchor::Ammo => crate::hud_readability::Part::ActionPoints,
        Anchor::Health => crate::hud_readability::Part::Health,
    };
    let node = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
    (node, Pickable::IGNORE, crate::hud_readability::HudSize(part), widget)
}

fn ink(color: Color) -> Color {
    let c = color.to_srgba();
    let base = if c.red >= 0.99 && c.green <= 0.01 && c.blue <= 0.01 { crate::reticle::crime_colour() } else { amber(255.0) };
    base.with_alpha(c.alpha)
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    widgets: Query<(Entity, Ref<HudWidget>)>,
    mut face: Local<Kept<Face>>,
    photo: Option<Res<crate::photo_mode::PhotoMode>>,
    mut seen: Local<([u8; 3], u32, bool)>,
) {
    let hidden = photo.is_some_and(|p| p.on);
    let now = (crate::interface::hud_rgb(), crate::vector_font::letters(), hidden);
    let all = std::mem::replace(&mut *seen, now) != now;
    if widgets.iter().all(|(_, w)| !all && !w.is_changed()) {
        return;
    }
    let _hud = crate::interface::hud_units();
    let face = face.get_or_make(|| screen_face(crate::hud::FONT, plain_font(36.0, 15.0), data.as_deref(), &mut images, bc_supported(formats.as_deref())));
    for (entity, w) in &widgets {
        if !all && !w.is_changed() {
            continue;
        }
        if hidden {
            commands.entity(entity).despawn_related::<Children>();
            continue;
        }
        let color = ink(w.color);
        commands.entity(entity).despawn_related::<Children>().with_children(|p| {
            let bottom = crate::hud::MARGIN_Y + crate::hud::HP_PANEL.y + f32::from(w.row.row) * ROW;
            let mut node = Node { position_type: PositionType::Absolute, bottom: u(bottom), width: u(WIDTH), height: u(ROW), ..default() };
            let right = w.row.anchor == Anchor::Ammo;
            if right {
                node.right = u(crate::hud::MARGIN_X + crate::hud::AMMO_INSET);
            } else {
                node.left = u(crate::hud::MARGIN_X + crate::hud::HP_LABEL_X);
            }
            p.spawn((node, Pickable::IGNORE)).with_children(|b| {
                let bar = w.row.ratio.map_or(0.0, |_| TICKS as f32 * TICK_STEP - (TICK_STEP - TICK_WIDTH));
                let words = face.font.width(&w.row.words);
                let icons = w.icons.len() as f32 * (ICON + 4.0);
                let gaps = [icons, words, bar].iter().filter(|n| **n > 0.0).count().saturating_sub(1) as f32 * GAP;
                let mut x = if right { WIDTH - icons - words - bar - gaps } else { 0.0 };
                for icon in &w.icons {
                    b.spawn((at(x, BASE - ICON, ICON, ICON), ImageNode { color, image: icon.clone(), image_mode: NodeImageMode::Stretch, ..default() }));
                    x += ICON + 4.0;
                }
                if icons > 0.0 {
                    x += GAP;
                }
                if words > 0.0 {
                    if let Some(line) = face.font.lines(&w.row.words, None).into_iter().next() {
                        set_line(b, face, &line, x, BASE, color);
                    }
                    x += words + GAP;
                }
                if let Some(ratio) = w.row.ratio {
                    for i in 0..TICKS {
                        let ground = if i < lit(ratio) { color } else { color.with_alpha(color.alpha() * 0.2) };
                        b.spawn((at(x + i as f32 * TICK_STEP, BASE - TICK_HEIGHT, TICK_WIDTH, TICK_HEIGHT), BackgroundColor(ground)));
                    }
                }
            });
        });
    }
}

/// The HUD's letters as a text font's source, for a mod's menu drawn in the HUD's manner;
/// `None` while the Menu Font row says Original or the sharp font did not read.
pub fn hud_font(data: Option<&GameData>, images: &mut Assets<Image>, bc: bool) -> Option<Handle<bevy::text::Font>> {
    screen_face(crate::hud::FONT, plain_font(36.0, 15.0), data, images, bc).vector.map(|v| v.font)
}

/// The face the HUD's words are set in: the game's own letters, or the sharp font.
pub fn hud_face(data: Option<&GameData>, images: &mut Assets<Image>, bc: bool) -> Face {
    screen_face(crate::hud::FONT, plain_font(36.0, 15.0), data, images, bc)
}

/// The plain font's size whose words are as big as the HUD's letters at their own size.
const NATIVE_SIZE: f32 = 22.0;

/// Sets `text` in the HUD's own letters under `node`, placed where a plain line of `size`
/// pixels on a 900 high screen starts, or has its middle (`centred`). For the game's own
/// letters, which are pictures and no font a `Text` could name.
pub fn draw_words(node: &mut ChildSpawnerCommands, face: &Face, text: &str, size: f32, color: Color, centred: bool) {
    let _units = crate::interface::original_units();
    let scale = size / NATIVE_SIZE;
    for (row, line) in face.font.lines(text, None).iter().enumerate() {
        let x = if centred { -line.width * scale / 2.0 } else { 0.0 };
        set_scaled_bitmap_line(node, face, line, x, size * (1.0 + 1.2 * row as f32), scale, color, ());
    }
}

pub struct HudWidgetPlugin;

impl Plugin for HudWidgetPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, draw.in_set(crate::PlaySet::Ui));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(parts: &[&str]) -> String {
        parts.iter().map(|p| format!("{MARK}{p}")).collect()
    }

    #[test]
    fn a_marked_text_is_a_row_and_ordinary_words_are_not() {
        let r = parse(&text(&["hud", "ammo", "0", "45 MPH", "0.5", "a.png,b.png"])).unwrap();
        assert_eq!(r, Row { anchor: Anchor::Ammo, row: 0, words: "45 MPH".into(), ratio: Some(0.5), icons: vec!["a.png".into(), "b.png".into()] });
        assert_eq!(parse("45 MPH"), None);
        assert_eq!(parse(&text(&["hud", "middle", "0", "x", "", ""])), None);
        assert_eq!(parse(&text(&["hud", "ammo", "9", "x", "", ""])), None);
        assert_eq!(parse(&text(&["hud", "ammo", "0", "x", "nan", ""])), None);
    }

    #[test]
    fn a_bar_is_dark_only_when_empty() {
        assert_eq!((lit(0.0), lit(0.001), lit(0.5), lit(1.0)), (0, 1, 9, TICKS));
    }
}
