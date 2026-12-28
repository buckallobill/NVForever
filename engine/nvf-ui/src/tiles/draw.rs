//! Text measurements in tile coordinates.
use super::layout::Alignment;
use fnv_font::Font;
use std::collections::BTreeMap;

/// A tile's `font` as the INI's font number: 1 to 9 as written; none, 0 or any other
/// number font 1 [hypothesis: the sneak word's tile has no `font`, and its observed widths,
/// 106 for "[HIDDEN]", 136 (the next word) and 14 (a space), are font 1's advances
/// summed, hud.md §14.1; observed 2026-10-29 on the owner's font files].
pub fn font_number(font: f64) -> u8 {
    let n = font.round();
    if (1.0..=9.0).contains(&n) {
        n as u8
    } else {
        1
    }
}

/// Resolve a tile's `font` number against loaded `xfonts` extended slots (`10..=255`).
///
/// Vanilla slots `1..=9` stay as written (preserving unloaded font `9`); registered
/// extended slots `10..=255` resolve to their slot number (e.g. MAPMO `21`–`22`); and `0`,
/// negative/non-finite values, or unregistered extended IDs (e.g. `<font>42</font>` when no
/// `xfonts` file defines slot `42`) fall back to font `1` without panicking or routing to
/// unloaded font `9` [design; hypothesis: original-game fallback for unregistered extended
/// IDs is not directly captured; fonts.md §4.1].
pub fn resolve_font_number(font: f64, extra: &BTreeMap<u8, String>) -> u8 {
    let n = font.round();
    if !n.is_finite() {
        return 1;
    }
    if (1.0..=9.0).contains(&n) {
        n as u8
    } else if (10.0..=255.0).contains(&n) {
        let slot = n as u8;
        if extra.contains_key(&slot) {
            slot
        } else {
            1
        }
    } else {
        1
    }
}

/// A text's width and height in interface units in `font`, the face of font number
/// `number` ([`font_number`]), set as `wrap` allows. A `wrapwidth` of 0 or less does not
/// wrap [observed: the prompt's `button_text` has `wrapwidth` 0 and the original measured
/// "Button Text" 156 wide, one line of font 7, hud.md §14.1]. The height is the font's
/// tallest glyph picture ([`tallest_glyph`]) and one line pitch ([`line_pitch`]) for each
/// line after the first [observed: hud_menus capture 2026-10-31, the text tiles' `height`
/// in fonts 1-8 at one to three lines, fonts.md §3.1]; an empty string is one line high.
pub fn measure(font: &Font, number: u8, text: &str, wrap: Option<f64>) -> (f64, f64) {
    let (width, height, _) = dimensions(font, number, text, wrap);
    (width, height)
}

/// The renderer's text layout including its actual line count [design: shared by
/// GetStringUIDimensions; height includes glyph extents and is not a line counter].
pub fn dimensions(font: &Font, number: u8, text: &str, wrap: Option<f64>) -> (f64, f64, f64) {
    let lines = font.lines(text, wrap.filter(|w| *w > 0.0).map(|w| w as f32));
    let width = lines.iter().map(|l| l.width).fold(0.0, f32::max);
    let height = tallest_glyph(font) + lines.len().saturating_sub(1) as f32 * line_pitch(number, font);
    (f64::from(width), f64::from(height), lines.len() as f64)
}

/// A text tile's size as the code writes it into a tile-drawn menu (T15a,
/// `super::menus::write_text_sizes`): [`measure`], an empty string one space wide and one
/// line high for every `<text>` tile [observed: hud_menus capture 2026-10-31, the empty
/// `MM_Title` (font 6) `14 x 38` at three sizes; Fallout: New Vegas 1.4.0.525 with
/// xNVSE 6.4.9, JIP LN 57.30, and JohnnyGuitar 5.28, 2026-12-08, `GSDocMitchellHouse`,
/// pure vanilla `FalloutNV.esm`, isolated staging copy, `tools/capture/text_metrics_probe.py`:
/// `P6856_EmptyText` (font 3, empty string) `w=14.000000 h=31.000000`, matching
/// `P6856_FullText` (`A`, font 3) `w=14.000000 h=31.000000`].
pub fn measure_written(font: &Font, number: u8, text: &str, wrap: Option<f64>) -> (f64, f64) {
    let (width, height) = measure(font, number, text, wrap);
    if text.is_empty() {
        (f64::from(font.width(" ")), height)
    } else {
        (width, height)
    }
}

/// The tallest glyph picture of a font (glyph number 10, fonts.md §2): what a one-line
/// text tile measures high in the original [observed: hud_textbase and hud_menus captures
/// 2026-10-31: 36, 32, 31, 37, 28, 38, 42, 64 for fonts 1-8, each its file's tallest]. A
/// font with no pictures (the stand-in, `interface::plain_font`) its size [design].
pub fn tallest_glyph(font: &Font) -> f32 {
    let tallest = font.glyphs.iter().map(|g| g.height).fold(0.0, f32::max);
    if tallest > 0.0 {
        tallest
    } else {
        font.size
    }
}


/// How far a text tile's first line stands under its top in font number `font`
/// ([`font_number`]), the line a glyph's `ascent` is measured from
/// (`interface::set_marked`); the next lines one [`line_pitch`] apart. One number per
/// font [observed: the capitals' ink under the tile's `y` in the original, hud_textbase
/// capture 2026-10-31 (fonts 1, 7, 8: hud.md §14.10) and hud_menus capture 2026-10-31
/// (fonts 1-8 at three window sizes: fonts.md §3.1); "+9" and "RAD/SEC", both at
/// y 65, are not on one line]. The fonts' glows are as deep under the letters as over
/// them, so the middle of a text's ink is where it is whatever edge the eye takes; the
/// glyph pictures put that middle a known height over this line (fonts.md §3), so each
/// capture gives each font's line under the top: font 7 24.5-24.9, font 8 30.5, font 1
/// 20.3-21.0, fonts 2-5 about 16.5, font 6 22.4 (±0.5-0.7).
///
/// [design: NVForever's calibration] Font 7 keeps 24, the earlier captures' 23.7-25.5
/// (menu-xml.md §3.1.2), and every other font stands as far from it as the hud_menus
/// capture shows (one capture, one font-7 reading for all): font 1 19.8 → 20, fonts 2-5
/// 16.0 → 16, font 6 21.9 → 22, font 8 30.0. Font 8 was 29.5 from hud_textbase (its 30.5
/// against that capture's font 7 at 24.9, 5.6 lower); hud_menus measures it 6.0 lower
/// (font 7 at 24.5). Both captures read font 8 at 30.5 itself; their mean distance, 5.8,
/// is nearer 30 than 29.5, and 30 keeps the table on one capture's font 7. No font
/// measure gives the lines (the size less the deepest glyph's reach under the line: 21,
/// 24, 37 for fonts 1, 7, 8; fonts.md §3).
pub const fn text_base(font: u8) -> f32 {
    match font {
        1 => 20.0,
        2..=5 => 16.0,
        6 => 22.0,
        8 => 30.0,
        // Font 7; and font 9, which draws nothing in the original (its texture is not in
        // the archives [observed: hud_menus capture 2026-10-31, fonts.md §3.1]) and here is
        // drawn in the stand-in font (`interface::face`), on font 7's line [design].
        _ => 24.0,
    }
}

/// First-line baseline under a text tile's top for slot `number` and parsed face `font`.
///
/// Vanilla slots `1..=9` keep [`text_base`] bit-for-bit unchanged. Extended `xfonts` slots
/// (`>= 10`) use the tallest ASCII glyph ascent (at least `0.75 * font.size`, matching
/// `interface::line_base`) so large modded fonts (such as MAPMO's 76.7-unit HUD fonts) do
/// not clip above the tile top [design: fonts.md §4.1].
pub fn text_base_for(number: u8, font: &Font) -> f32 {
    if (1..=9).contains(&number) {
        text_base(number)
    } else {
        font.glyphs
            .iter()
            .skip(0x20)
            .take(0x5F)
            .filter(|g| g.drawn())
            .map(|g| g.ascent)
            .fold(0.0, f32::max)
            .max(font.size * 0.75)
    }
}

/// How far apart a text's lines stand in font number `number` ([`font_number`]), whose face
/// is `font`. One number per font [observed: hud_menus capture 2026-10-31: a two-line text
/// tile's `height` less a one-line one's, the same at three window sizes, and three lines
/// in fonts 4, 7 and 8; the ink's line-to-line distance agrees, fonts.md §3.1]: 31, 35, 32,
/// 36, 25, 38, 38, 52 for fonts 1-8. For fonts 2, 3, 6 and 7 that is not the file's size
/// (31, 26, 34, 36) and no number of the files gives all eight [observed]; why is not
/// known. Any other number (font 9, no texture) its file's size [hypothesis].
pub fn line_pitch(number: u8, font: &Font) -> f32 {
    match number {
        1 => 31.0,
        2 => 35.0,
        3 => 32.0,
        4 => 36.0,
        5 => 25.0,
        6 | 7 => 38.0,
        8 => 52.0,
        _ => font.size,
    }
}

/// The lines of a text tile as they are set in its box (`width` wide before the text's
/// zoom): each line, its x by the tile's justification [hypothesis] and its baseline in
/// font number `number` ([`text_base`]), the lines one [`line_pitch`] apart.
pub fn text_lines(font: &Font, number: u8, string: &str, wrap: Option<f64>, alignment: Alignment, width: f64) -> Vec<(fnv_font::Line, f32, f32)> {
    let (base, pitch) = (text_base_for(number, font), line_pitch(number, font));
    let width = width as f32;
    font.lines(string, wrap.map(|w| w as f32))
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let x = match alignment {
                Alignment::Left => 0.0,
                Alignment::Center => (width - line.width) / 2.0,
                Alignment::Right => width - line.width,
            };
            (line, x, base + i as f32 * pitch)
        })
        .collect()
}
