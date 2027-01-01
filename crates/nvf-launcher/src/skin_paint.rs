//! A style's drawing beside the buttons (docs/design/launcher-custom-themes.md, "Phase 4") [design]:
//! the bars' art, the frame round the bottom bar's message, and words that stand on art. Without a
//! style each of these draws what the launcher draws by itself.

use crate::button_look::{cut_alpha, veil, CUT_RATIO, HOVER_LIGHT, TEXT_RATIO};
use crate::motion::Motion;
use crate::readable::{over, panel_fill, scanlined};
use crate::skin::{worn, Art};
use crate::skin_geometry::{crossed, joints, nine_slice, Anchor, Insets, Metrics};
use crate::theme;
use eframe::egui::{self, Color32, Rect, Ui};
use std::rc::Rc;

/// The bottom bar's height when the player set none, and what a double click on its edge sets.
pub const BAR_DEFAULT: f32 = 56.0;
/// The heights the player can drag the bottom bar to.
const BAR_RANGE: (f32, f32) = (48.0, 160.0);
/// The least width of the frame round the bottom bar's message.
const MESSAGE_MIN: f32 = 80.0;
/// How far the bottom bar's strip ends before the buttons.
const STRIP_GAP: f32 = 12.0;
/// How far the top bar's centre stays from what is beside it.
const CENTRE_GAP: f32 = 12.0;
/// How far that frame stays from the bar's top and bottom.
const MESSAGE_EDGE: f32 = 6.0;
/// The least height of the bottom bar's buttons.
const BUTTON_MIN: f32 = 36.0;

/// The picture of the part `key` in the style in use.
fn art(ui: &Ui, key: &str) -> Option<Rc<Art>> {
    worn(ui)?.art(key).cloned()
}

/// The sizes the style in use gives the window this frame.
pub fn metrics(ui: &Ui) -> Option<Metrics> {
    Some(worn(ui)?.metrics.fit(ui.ctx().content_rect().size()))
}

/// How far a page stays from the window's panels: the style's margin, and as much more at the right
/// and at the bottom as its frame is thicker there. The picture's text area says how thick, since its
/// corners may be cut larger than that.
pub fn content_margin(ui: &Ui) -> egui::Margin {
    let Some(m) = metrics(ui).map(|m| m.content_margin) else { return egui::Margin::symmetric(16, 8) };
    let more = |a: f32, b: f32| (a as u32).saturating_sub(b as u32) as i8;
    let (x, y) = art(ui, "content_frame").map_or((0, 0), |art| {
        let thick = art.cut.margin();
        (more(thick.right, thick.left), more(thick.bottom, thick.top))
    });
    let m = m as i8;
    egui::Margin { left: m, top: m, right: m.saturating_add(x), bottom: m.saturating_add(y) }
}

/// Moves the scroll bar of the page `ui` holds beside it, where the style's margin has the room.
pub fn scroll_beside(ui: &mut Ui) {
    let m = content_margin(ui);
    let room = m.right - m.left;
    if metrics(ui).is_some() && room > 0 {
        ui.spacing_mut().scroll.bar_outer_margin = -f32::from(room.min(10));
    }
}

/// How far under a page what it draws still shows: the frame of a text box, a ring round the focus.
const PAGE_LAP: f32 = 8.0;

/// Draws the style's ground and frame for the page whose content `ui` is, before what stands on it.
pub fn page(ui: &mut Ui) {
    scene(ui);
    page_edges(ui);
    dress(ui, "content_frame");
    decoration(ui);
    above_frame(ui);
}

/// Whether the style in use has a frame round the page, whose inside is the launcher's screen.
pub fn has_screen(ui: &Ui) -> bool {
    art(ui, "content_frame").is_some()
}

/// Draws the scanlines over the screen of the page shown in `page`, on top of what `ui` drew there:
/// none on the frame round it, nor on the bars.
pub fn scanlines(ui: &Ui, page: Rect, level: theme::Scanlines) {
    let Some(art) = art(ui, "content_frame") else { return };
    let painter = ui.painter().with_clip_rect(page);
    theme::scanlines_in(&painter, page - art.cut.rim(), art.cut.points(art.cut.corner), level);
}

/// Keeps a page that is longer than the window off the lower edge of the style's frame.
fn above_frame(ui: &mut Ui) {
    if metrics(ui).is_none() {
        return;
    }
    let mut clip = ui.clip_rect();
    clip.max.y = clip.max.y.min(ui.max_rect().bottom() + PAGE_LAP);
    ui.set_clip_rect(clip);
}

/// How far a heading's ornament stays from its words.
const ORNAMENT_GAP: f32 = 12.0;
/// The least width of an ornament.
const ORNAMENT_MIN: f32 = 48.0;
/// How far a page button's picture stays from the button's right end.
const ICON_EDGE: f32 = 13.0;
/// How far a card's fill stays inside its frame, and a text box's frame reaches past the box.
const FRAME_LAP: f32 = 2.0;

/// The most the page's decoration shows, out of 255.
const DECORATION_MOST: u8 = 44;

/// The colour of the page's decoration: that of the theme's text, as strong as the page's words can
/// stand on, since they run over it.
fn decoration_tint() -> Color32 {
    let p = theme::p();
    let at = |a: u8| Color32::from_rgba_unmultiplied(p.text.r(), p.text.g(), p.text.b(), a);
    let reads = |a: u8| {
        let ground = p.bg.blend(at(a));
        [p.text, p.weak, p.accent_text, p.gold_text, p.good, p.bad].into_iter().all(|ink| theme::contrast(ink, ground) >= TEXT_RATIO.min(theme::contrast(ink, p.bg)))
    };
    at((0..=DECORATION_MOST).rev().find(|&a| reads(a)).unwrap_or(0))
}

/// Draws the style's faint picture in its corner of the whole page whose content `ui` is. It is a
/// white shape, shown in the theme's own colour; its text area says how far it stays from the corner.
fn decoration(ui: &Ui) {
    let Some(art) = art(ui, "content_decoration") else { return };
    let (inside, size) = (ui.clip_rect() - art.cut.margin(), art.cut.natural());
    let left = matches!(art.anchor, Anchor::TopLeft | Anchor::BottomLeft);
    let top = matches!(art.anchor, Anchor::TopLeft | Anchor::TopRight);
    let x = if left { inside.left() } else { inside.right() - size.x };
    let y = if top { inside.top() } else { inside.bottom() - size.y };
    ui.painter().add(tinted(ui, &art, Rect::from_min_size(egui::pos2(x, y), size), decoration_tint()));
}

/// The most the scene behind a page shows, out of 255.
const SCENE_MOST: u8 = 235;
/// The least solid a card over it is.
const CARD_LEAST: u8 = 150;

/// Whether the words of a page read on both of `grounds` (the ends of what may lie there) as they
/// should: at [`CUT_RATIO`], or as well as on `plain` where that is less, scanlines counted.
fn page_reads(p: &theme::Palette, plain: Color32, grounds: [Color32; 2]) -> bool {
    [p.text, p.weak, p.accent_text, p.gold_text, p.good, p.bad, p.loser].into_iter().all(|ink| {
        let brighter = |c: Color32| theme::luminance(c) > theme::luminance(ink);
        let lined = |c: Color32| scanlined(ink, c, theme::Scanlines::Strong.alpha());
        grounds.into_iter().all(|c| {
            brighter(c) == brighter(plain) && theme::contrast(ink, c) >= CUT_RATIO.min(theme::contrast(ink, plain)) && (!p.scanlines || lined(c) >= CUT_RATIO.min(lined(plain)))
        })
    })
}

/// The two ends of what the scene `art` shows at `strength` over the page of `p`.
fn scene_ends(art: &Art, p: &theme::Palette, strength: u8) -> [Color32; 2] {
    let (dark, light) = art.range.over(p.bg);
    [over(p.bg, dark, strength), over(p.bg, light, strength)]
}

/// How strong (out of 255) the scene `art` is behind a page of `p`: as much as its words can stand on.
fn scene_strength(art: &Art, p: &theme::Palette) -> u8 {
    (0..=SCENE_MOST).rev().find(|&a| page_reads(p, p.bg, scene_ends(art, p, a))).unwrap_or(0)
}

/// How solid (out of 255) a card over that scene is: as little as its words need.
fn card_strength(art: &Art, p: &theme::Palette) -> u8 {
    let ends = scene_ends(art, p, scene_strength(art, p));
    (CARD_LEAST..=255).find(|&a| page_reads(p, p.card, ends.map(|c| over(c, p.card, a)))).unwrap_or(255)
}

/// [`scene_strength`] and [`card_strength`], worked out once for a picture and a theme.
fn scene_look(ui: &Ui, art: &Art) -> (u8, u8) {
    let (p, id) = (theme::p(), egui::Id::unique(("skin-scene", art.texture.id())));
    let before = ui.data(|d| d.get_temp::<(theme::Palette, (u8, u8))>(id));
    if let Some((_, look)) = before.filter(|(of, _)| *of == p) {
        return look;
    }
    let look = (scene_strength(art, &p), card_strength(art, &p));
    ui.data_mut(|d| d.insert_temp(id, (p, look)));
    look
}

/// Draws the style's scene behind the whole page whose content `ui` is: its lower corners keep their
/// size at the page's sides, and what is between them stretches.
fn scene(ui: &Ui) {
    if let Some(art) = art(ui, "page_scene") {
        let tint = Color32::WHITE.gamma_multiply_u8(scene_look(ui, &art).0);
        ui.painter().add(tinted(ui, &art, ui.clip_rect(), tint));
    }
}

/// Darkens the edges of the page whose content `ui` is, before its frame is drawn over them.
fn page_edges(ui: &Ui) {
    let Some((shade, frame)) = worn(ui).as_ref().and_then(|w| Some((w.shade?, w.art("content_frame")?.cut.points(1)))) else { return };
    const STEPS: usize = 12;
    let rect = ui.clip_rect();
    // Across and down: from the window's edge to where the frame ends, and on in steps to where the
    // dark does; the same from the other side, where a frame's shadow makes it thicker.
    let lines = |start: f32, end: f32, thick: [f32; 2]| {
        let line = |k: usize, thick: f32| (((thick + k as f32 / STEPS as f32 * crate::blend::Shade::REACH) * frame).min((end - start) / 2.0), k as f32 / STEPS as f32);
        let mut all = vec![(start, 0.0)];
        all.extend((0..=STEPS).map(|k| line(k, thick[0])).map(|(at, way)| (start + at, way)));
        all.extend((0..=STEPS).rev().map(|k| line(k, thick[1])).map(|(at, way)| (end - at, way)));
        all.push((end, 0.0));
        all
    };
    let [left, top] = shade.start;
    let (across, down) = (lines(rect.left(), rect.right(), [left, left * 1.6]), lines(rect.top(), rect.bottom(), [top, top * 1.3]));
    let mut mesh = egui::Mesh::default();
    for (y, v) in &down {
        for (x, h) in &across {
            mesh.colored_vertex(egui::pos2(*x, *y), shade.at(*h, *v));
        }
    }
    let row = across.len() as u32;
    for y in 0..down.len() as u32 - 1 {
        for at in y * row..(y + 1) * row - 1 {
            mesh.add_triangle(at, at + 1, at + row);
            mesh.add_triangle(at + 1, at + row, at + row + 1);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Draws `art` over `rect`.
pub fn part(ui: &Ui, art: &Art, rect: Rect) {
    ui.painter().add(picture(ui, art, rect));
}

/// `art` cut and laid over `rect`.
fn picture(ui: &Ui, art: &Art, rect: Rect) -> egui::Shape {
    tinted(ui, art, rect, Color32::WHITE)
}

/// [`picture`] with its colours multiplied by `tint`.
fn tinted(ui: &Ui, art: &Art, rect: Rect, tint: Color32) -> egui::Shape {
    animated_layers(art, tint, |texture, cut, color| sliced_mesh(ui, texture, cut, rect, color))
}

/// Applies the current animation to the geometry used by this part of the bar.
fn animated_layers(art: &Art, tint: Color32, draw: impl Fn(egui::TextureId, &crate::skin_geometry::Slice, Color32) -> egui::Shape) -> egui::Shape {
    let t = crate::skin_anim::frame_time();
    if let (Some(t), Some(anim)) = (t, &art.anim) {
        return match anim {
            crate::skin_anim::Uploaded::Frames { frames, hz, phase } => {
                let idx = crate::skin_anim::frame_index(frames.len(), *hz, *phase, t);
                draw(frames[idx].id(), &art.cut, tint)
            }
            crate::skin_anim::Uploaded::Overlay { texture, cut, mode, hz, min_alpha, max_alpha, phase } => {
                let base = draw(art.texture.id(), &art.cut, tint);
                let alpha = crate::skin_anim::overlay_alpha(*mode, *hz, *min_alpha, *max_alpha, *phase, t);
                if alpha <= 0.0 {
                    base
                } else {
                    egui::Shape::Vec(vec![base, draw(texture.id(), cut, tint.gamma_multiply(alpha))])
                }
            }
        };
    }
    draw(art.texture.id(), &art.cut, tint)
}

fn sliced_mesh(ui: &Ui, texture: egui::TextureId, cut: &crate::skin_geometry::Slice, rect: Rect, tint: Color32) -> egui::Shape {
    let mut mesh = egui::Mesh::with_texture(texture);
    // On a light page a shadow that lies twice shows, with a hard end.
    if worn(ui).is_some_and(|w| w.shade.is_some()) {
        for c in crossed(rect, cut, ui.ctx().pixels_per_point()) {
            let first = mesh.vertices.len();
            mesh.add_rect_with_uv(c.quad.rect, c.quad.uv, tint);
            for (v, colour) in mesh.vertices[first..].iter_mut().zip(c.colour) {
                let [r, g, b, _] = tint.gamma_multiply(colour).to_array();
                v.color = Color32::from_rgba_premultiplied(r, g, b, if c.covers { tint.a() } else { 0 });
            }
        }
        return egui::Shape::mesh(mesh);
    }
    for q in nine_slice(rect, cut, ui.ctx().pixels_per_point()) {
        mesh.add_rect_with_uv(q.rect, q.uv, tint);
    }
    for j in joints(rect, cut, ui.ctx().pixels_per_point()) {
        let first = mesh.vertices.len();
        mesh.add_rect_with_uv(j.quad.rect, j.quad.uv, tint);
        for v in &mut mesh.vertices[first..] {
            let ends = if j.down { v.pos.y >= j.quad.rect.max.y } else { v.pos.x >= j.quad.rect.max.x };
            v.color = tint.gamma_multiply(j.alpha[usize::from(ends)]);
        }
    }
    egui::Shape::mesh(mesh)
}

/// Draws the part `key` over the whole bar whose content `ui` is.
pub fn dress(ui: &Ui, key: &str) {
    if let Some(art) = art(ui, key) {
        // A panel clips its content to all of itself, its margins too.
        part(ui, &art, ui.clip_rect());
    }
}

/// Gives the dropdown and the small buttons that follow in `ui`, on the bar `key`, the style's own
/// colours in a light theme: its pale ones would lie on the bar's dark picture like paper.
pub fn fields(ui: &mut Ui, key: &str) {
    let Some(own) = art(ui, key).and_then(|art| art.ink) else { return };
    if !theme::dark_text(&theme::p()) {
        return;
    }
    let v = ui.visuals_mut();
    v.override_text_color = Some(own.text);
    for (w, light) in [(&mut v.widgets.inactive, 0), (&mut v.widgets.hovered, 24), (&mut v.widgets.active, 12), (&mut v.widgets.open, 12)] {
        let fill = own.plate.blend(own.text.gamma_multiply_u8(light));
        (w.bg_fill, w.weak_bg_fill) = (fill, fill);
        w.bg_stroke.color = own.weak.gamma_multiply(0.5);
        w.fg_stroke.color = own.text;
    }
}

/// Before a list on the bar `key` whose content `ui` is: it scrolls without fading out at its ends
/// where the bar's picture is much lighter than the panel's colour, which the fade ends in, and on a
/// bar with words of its own in a light theme, whose pale colour would lie on it like paper.
pub fn list_fade(ui: &mut Ui, key: &str) {
    let panel = theme::p().panel;
    let unlike = art(ui, key).is_some_and(|art| {
        let (darkest, _) = art.range.over(panel);
        let paper = art.ink.is_some() && theme::dark_text(&theme::p());
        paper || theme::luminance(darkest) > theme::luminance(panel) && theme::contrast(darkest, panel) >= 3.0
    });
    if unlike {
        ui.spacing_mut().scroll.fade.strength = 0.0;
    }
}

/// The colour for words that stand on `art` with nothing round them, and how solid (out of 255) the
/// backing of `fill` behind them is: `wish`, unless `other` needs less of it.
pub fn inks(art: &Art, fill: Color32, wish: Color32, other: Color32) -> (Color32, u8) {
    let (dark, light) = art.range.over(fill);
    let (a, b) = (backing(dark, light, fill, wish), backing(dark, light, fill, other));
    if b < a { (other, b) } else { (wish, a) }
}

/// The colours for the words of `wishes` that stand on `art` over one backing, that backing's colour
/// and how solid it is: as [`inks`] picks them, unless that hides too much of the picture ([`veil`])
/// and the style's own words hide less.
pub fn stand<const N: usize>(art: &Art, fill: Color32, wishes: [Color32; N], other: Color32) -> ([Color32; N], Color32, u8) {
    let picked = wishes.map(|wish| inks(art, fill, wish, other));
    let most = picked.iter().map(|(_, alpha)| *alpha).max().unwrap_or(0);
    if let Some(own) = art.ink.filter(|_| most > veil()) {
        let (dark, light) = art.range.over(fill);
        let words = wishes.map(|wish| own.like(wish, &theme::p()));
        let alpha = words.iter().map(|ink| backing(dark, light, own.plate, *ink)).max().unwrap_or(0);
        if alpha < most {
            return (words, own.plate, alpha);
        }
    }
    (picked.map(|(ink, _)| ink), fill, most)
}

/// The least backing of `fill` that keeps `ink` readable on art showing `dark` to `light`, in a
/// theme with scanlines also under strong ones.
fn backing(dark: Color32, light: Color32, fill: Color32, ink: Color32) -> u8 {
    let least = cut_alpha(dark, light, fill, ink);
    if !theme::p().scanlines {
        return least;
    }
    let brighter = |c: Color32| theme::luminance(c) > theme::luminance(ink);
    let ok = |a: u8| {
        [dark, light].into_iter().all(|back| {
            let c = if a == 0 { back } else { over(back, fill, a) };
            (a == 0 || brighter(c) == brighter(fill)) && theme::contrast(ink, c) >= CUT_RATIO && scanlined(ink, c, theme::Scanlines::Strong.alpha()) >= CUT_RATIO
        })
    };
    (least..=255).find(|&a| ok(a)).unwrap_or(255)
}

/// Runs `add` with a backing of `fill` at `alpha` behind what it draws.
pub fn legible<R>(ui: &mut Ui, fill: Color32, alpha: u8, add: impl FnOnce(&mut Ui) -> R) -> R {
    match alpha {
        0 => add(ui),
        _ => theme::behind(ui, panel_fill(fill, alpha), add),
    }
}

/// Runs `add` with the colour its words take on the part `key` ([`stand`]), over the backing they need
/// there. Without that part: with `wish`.
pub fn words<R>(ui: &mut Ui, key: &str, fill: Color32, wish: Color32, other: Color32, add: impl FnOnce(&mut Ui, Color32) -> R) -> R {
    let ([ink], fill, alpha) = art(ui, key).map_or(([wish], fill, 0), |art| stand(&art, fill, [wish], other));
    legible(ui, fill, alpha, |ui| add(ui, ink))
}

/// The bottom bar's height: the player's own, or the style's while the player's is the default.
pub fn bar_height(saved: f32, style: Option<f32>) -> f32 {
    match style {
        Some(h) if saved == BAR_DEFAULT => h,
        _ => saved.clamp(BAR_RANGE.0, BAR_RANGE.1),
    }
}

/// The height a drag of the bar's edge by `up` points gives a bar now `shown` high. With a style it
/// steps over what would be saved as the default (whole points), which stands for the style's height.
pub fn dragged(shown: f32, up: f32, style: Option<f32>) -> f32 {
    let h = (shown + up).clamp(BAR_RANGE.0, BAR_RANGE.1);
    match style {
        Some(_) if (h - BAR_DEFAULT).abs() <= 0.5 => BAR_DEFAULT + if up < 0.0 { -1.0 } else { 1.0 },
        _ => h,
    }
}

/// Shows the bar `key` of the window as `panel`, with what `add` draws `margin` from its edges. A style's
/// art covers it, and then has neither the `line` round it nor egui's own, which would cross the art.
pub fn bar(root: &mut Ui, key: &str, panel: egui::Panel, margin: egui::Margin, line: bool, add: impl FnOnce(&mut Ui)) {
    let (fill, plain) = (theme::p().panel, art(root, key).is_none());
    let line = egui::Stroke::new(if plain && line { 1.0 } else { 0.0 }, theme::p().line);
    let frame = egui::Frame::new().fill(theme::clear(fill)).inner_margin(margin).stroke(line);
    let panel = if plain { panel } else { panel.show_separator_line(false) };
    panel.frame(frame).show(root, |ui| {
        theme::backed(ui, fill, |ui| {
            dress(ui, key);
            add(ui);
        })
    });
}

/// Lays `add` out in one row, in the middle of the height there is when `fill` (a style's bar is
/// higher than its row), else as `Ui::horizontal` does.
pub fn row<R>(ui: &mut Ui, fill: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    if !fill {
        return ui.horizontal(add).inner;
    }
    let size = ui.available_size_before_wrap();
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), add).inner
}

/// Lays `add` out in a column, in the middle of the height there is when `fill`. Its height is that
/// of the frame before.
pub fn column<R>(ui: &mut Ui, fill: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    if !fill {
        return ui.vertical(add).inner;
    }
    let id = ui.scope_id().with("skin-column");
    let room = ui.available_height();
    let before: Option<f32> = ui.data(|d| d.get_temp(id));
    ui.vertical(|ui| {
        ui.add_space(before.map_or(0.0, |h| ((room - h) / 2.0).max(0.0)));
        let r = ui.vertical(add);
        let h = r.response.rect.height();
        if before != Some(h) {
            ui.data_mut(|d| d.insert_temp(id, h));
            ui.ctx().request_repaint();
        }
        r.inner
    })
    .inner
}

/// Where the frame round the bottom bar's message goes: in `bar` between `left` and `right`. None
/// when it would be narrower than [`MESSAGE_MIN`].
pub fn message_room(bar: Rect, left: f32, right: f32) -> Option<Rect> {
    let room = Rect::from_min_max(egui::pos2(left, bar.top() + MESSAGE_EDGE), egui::pos2(right, bar.bottom() - MESSAGE_EDGE));
    (room.is_finite() && room.is_positive() && room.width() >= MESSAGE_MIN).then_some(room)
}

/// Whether the top bar's centre, `whole` wide around `middle` and `bare` without its wings, fits between
/// `left` and `right` with its wings (true) or only without them (false). None: not at all.
pub fn centre_room(middle: f32, left: f32, right: f32, whole: f32, bare: f32) -> Option<bool> {
    let fits = |w: f32| middle - w / 2.0 >= left + CENTRE_GAP && middle + w / 2.0 <= right - CENTRE_GAP;
    if fits(whole) { Some(true) } else { fits(bare).then_some(false) }
}

/// Draws the ornament in the middle of the whole top bar whose content `ui` is, in what is free there
/// from `left` to `right`. The picture's left and right insets are its wings.
pub fn centre(ui: &Ui, left: f32, right: f32) {
    let Some(art) = art(ui, "top_bar_centre") else { return };
    let (size, wings) = (art.cut.natural(), wings(&art));
    let at = in_the_middle(ui, size.x, size.y);
    let Some(whole) = centre_room(ui.clip_rect().center().x, left, right, size.x, size.x - wings.0 - wings.1) else { return };
    if let Some(bar) = self::art(ui, "top_bar").filter(|_| art.clear) {
        let ends = self::wings(&bar);
        if at.left() < ui.clip_rect().left() + ends.0 || at.right() > ui.clip_rect().right() - ends.1 {
            return;
        }
    }
    let (width, sides) = (art.cut.size[0], art.cut.insets);
    let (off, from, to) = if whole { (0.0, 0, width) } else { (wings.0, sides.left, width.saturating_sub(sides.right)) };
    paint_columns(ui, &art, &[(at.min + egui::vec2(off, 0.0), from, to)]);
}

/// Whether the style in use has a ground for the release countdown.
pub fn has_readout(ui: &Ui) -> bool {
    art(ui, "top_bar_readout").is_some()
}

/// Draws the ground for words `width` wide in the middle of the top bar, between `left` and `right`,
/// with the wings of [`centre`] beside it if they fit; answers where the words go. Where the middle is
/// taken it stands beside it. None: there is no room for it, or the style has none.
pub fn readout(ui: &Ui, left: f32, right: f32, width: f32) -> Option<Rect> {
    let (art, centre) = (art(ui, "top_bar_readout")?, art(ui, "top_bar_centre"));
    let (before, after) = centre.as_deref().map_or((0.0, 0.0), wings);
    let margin = art.cut.margin();
    let bare = width + margin.left + margin.right;
    let mut at = in_the_middle(ui, bare, centre.as_ref().unwrap_or(&art).cut.natural().y);
    // As wide as the wider wing at both sides, so that the words stay in the middle.
    let winged = centre_room(at.center().x, left, right, bare + 2.0 * before.max(after), bare);
    if winged.is_none() {
        let (first, last) = (left + CENTRE_GAP, right - CENTRE_GAP - bare);
        if first > last {
            return None;
        }
        at = at.translate(egui::vec2(at.left().clamp(first, last) - at.left(), 0.0));
    }
    part(ui, &art, at);
    if let (Some(true), Some(c)) = (winged, &centre) {
        paint_columns(ui, c, &[
            (at.left_top() - egui::vec2(before, 0.0), 0, c.cut.insets.left),
            (at.right_top(), c.cut.size[0].saturating_sub(c.cut.insets.right), c.cut.size[0]),
        ]);
    }
    Some(at - margin)
}

/// How wide the wings of the top bar's centre are, left and right.
fn wings(art: &Art) -> (f32, f32) {
    (art.cut.points(art.cut.insets.left), art.cut.points(art.cut.insets.right))
}

/// `width` x `height` in the middle of the whole bar whose content `ui` is, on whole pixels.
fn in_the_middle(ui: &Ui, width: f32, height: f32) -> Rect {
    let size = egui::vec2(width, height);
    let ppp = ui.ctx().pixels_per_point();
    let min = ui.clip_rect().center() - size / 2.0;
    Rect::from_min_size(egui::pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp), size)
}

/// Crop each texture layer to the same columns of the base ornament.
fn paint_columns(ui: &Ui, art: &Art, spans: &[(egui::Pos2, u32, u32)]) {
    let u = |x: u32| x as f32 / art.cut.size[0].max(1) as f32;
    ui.painter().add(animated_layers(art, Color32::WHITE, |texture, _, tint| {
        let mut mesh = egui::Mesh::with_texture(texture);
        for &(at, from, to) in spans {
            let size = egui::vec2(art.cut.points(to.saturating_sub(from)), art.cut.natural().y);
            mesh.add_rect_with_uv(Rect::from_min_size(at, size), Rect::from_min_max(egui::pos2(u(from), 0.0), egui::pos2(u(to), 1.0)), tint);
        }
        egui::Shape::mesh(mesh)
    }));
}

/// Where the ground for the top bar's words ends, in the bar whose content `ui` is.
pub fn title_end(ui: &Ui) -> f32 {
    let bar = ui.clip_rect();
    art(ui, "top_bar").map_or(bar.left(), |art| words_end(&art, bar))
}

/// The colours of words in the first and in the second wish on the part `key`, over one backing of
/// `fill` behind both, which this draws over `at` where they need it.
pub fn ground(ui: &Ui, key: &str, at: Rect, fill: Color32, wishes: [Color32; 2], other: Color32) -> [Color32; 2] {
    let Some(art) = art(ui, key) else { return wishes };
    let (inks, fill, alpha) = stand(&art, fill, wishes, other);
    if alpha > 0 {
        ui.painter().rect_filled(at, theme::p().radius(4), panel_fill(fill, alpha));
    }
    inks
}

/// The part the bottom bar's words stand on.
pub fn bottom_words(ui: &Ui) -> &'static str {
    if art(ui, "bottom_bar_strip").is_some() { "bottom_bar_strip" } else { "bottom_bar" }
}

/// Keeps the place of the bottom bar's strip under the words, which are drawn before the buttons say
/// where it ends. None: the style in use has none.
pub fn strip_slot(ui: &Ui) -> Option<egui::layers::ShapeIdx> {
    art(ui, "bottom_bar_strip")?;
    Some(ui.painter().add(egui::Shape::Noop))
}

/// Fills `slot` with the strip of the bar `whole`, up to the buttons, before which `ui` has the rest of
/// the row; answers where its ground for words ends. Where the words beside it, or a `message`, need
/// more than that, it covers the whole bar and its curve lies past the bar's end.
pub fn strip(ui: &Ui, slot: Option<egui::layers::ShapeIdx>, whole: Rect, message: bool) -> Option<f32> {
    let slot = slot?;
    let art = art(ui, "bottom_bar_strip")?;
    let rest = ui.available_rect_before_wrap();
    let need = rest.left() + if message { MESSAGE_MIN } else { 0.0 };
    let (mut end, mut ground) = (rest.right() - STRIP_GAP, rest.right() - STRIP_GAP - art.cut.points(art.cut.text.right));
    if ground < need {
        (end, ground) = (whole.right() + art.cut.points(art.cut.insets.right), rest.right());
    }
    ui.painter().set(slot, picture(ui, &art, whole.with_max_x(end)));
    Some(ground)
}

/// Draws the frame round the bottom bar's message in what the row has left of the bar `whole`, and
/// says where its words go. None: the style has no such frame, or there is no room for it. A bar with
/// a [`strip`] has its ground up to `strip`, and the frame there only round a `message`.
pub fn message_frame(ui: &Ui, whole: Rect, strip: Option<f32>, message: bool) -> Option<Rect> {
    let art = art(ui, "message_frame")?;
    if strip.is_some() && !message {
        return None;
    }
    let left = ui.available_rect_before_wrap();
    let room = message_room(whole, left.left(), strip.map_or(left.right(), |end| end.min(left.right())))?;
    part(ui, &art, room);
    Some(room - art.cut.margin())
}

/// How far a card's fill stays inside its frame, and its corner radius: the frame's corners cover both.
pub fn card_fill(art: &Art) -> (f32, u8) {
    let Insets { left, top, right, bottom } = art.cut.insets;
    (FRAME_LAP, (art.cut.points(left.min(top).min(right).min(bottom)) / 2.0) as u8)
}

/// A card of a page: the theme's card colour with a line round it, or in a style's frame.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = theme::p();
    let Some(art) = art(ui, "card_frame") else {
        return egui::Frame::new().fill(theme::box_fill(ui, p.card)).corner_radius(p.radius(6)).stroke(egui::Stroke::new(1.0, p.line)).inner_margin(egui::Margin::same(16)).show(ui, add).inner;
    };
    let margin = metrics(ui).map_or(16.0, |m| m.card_margin);
    let slot = ui.painter().add(egui::Shape::Noop);
    let r = egui::Frame::new().inner_margin(egui::Margin::symmetric(margin as i8, (margin - 2.0).max(0.0) as i8)).show(ui, add);
    let (whole, (inset, radius)) = (r.response.rect, card_fill(&art));
    let fill = self::art(ui, "page_scene").map_or(p.card, |scene| panel_fill(p.card, scene_look(ui, &scene).1));
    ui.painter().set(slot, egui::Shape::Vec(vec![egui::Shape::rect_filled(whole.shrink(inset), radius, fill), picture(ui, &art, whole)]));
    r.inner
}

/// Draws the style's frame round the text box `r`.
pub fn text_box(ui: &Ui, r: &egui::Response) {
    if let Some(art) = art(ui, "text_box_frame") {
        part(ui, &art, r.rect.expand(FRAME_LAP));
        // The frame covers the line by which egui shows the focus.
        theme::focus_ring(ui, r.rect, r);
    }
}

/// Draws the style's ornament beside a heading: from the right of its words `from` to `to`. One that
/// is not cut keeps its own size, and is left out where it does not fit.
pub fn ornament(ui: &Ui, from: Rect, to: f32) {
    beside(ui, "heading_ornament", from, to);
}

/// Draws the style's ornament beside the launcher's name `from`, where the top bar's picture still is
/// the ground for words.
pub fn title_ornament(ui: &Ui, from: Rect) {
    let bar = ui.clip_rect();
    let to = art(ui, "top_bar").map_or(bar.right(), |art| words_end(&art, bar));
    beside(ui, "title_ornament", from, to);
}

/// Where the ground for words ends at the right when `art` lies over `bar`.
fn words_end(art: &Art, bar: Rect) -> f32 {
    let end = art.cut.size[0].saturating_sub(art.cut.text.right);
    if end <= art.cut.insets.left { bar.left() + art.cut.points(end) } else { bar.right() - art.cut.points(art.cut.text.right) }
}

fn beside(ui: &Ui, key: &str, from: Rect, to: f32) {
    let Some(art) = art(ui, key) else { return };
    if art.around {
        return round(ui, &art, from, to);
    }
    let own = art.cut.natural();
    let left = from.right() + ORNAMENT_GAP;
    let (width, least) = if art.cut.insets == Insets::ZERO { (own.x, own.x) } else { (to - left, ORNAMENT_MIN) };
    if to - left >= least {
        part(ui, &art, Rect::from_min_size(egui::pos2(left, from.center().y - own.y / 2.0), egui::vec2(width, own.y)));
    }
}

/// Draws `art` round the words `from`: its text area says how far it reaches past them. It is cut off
/// at `to`.
fn round(ui: &Ui, art: &Art, from: Rect, to: f32) {
    let clip = ui.clip_rect();
    ui.painter().with_clip_rect(clip.with_max_x(clip.right().min(to))).add(picture(ui, art, from + art.cut.margin()));
}

/// The ornament `key` with the line `words` that `ui` just laid out, up to the end of the page. Not in a
/// row: what follows would stand on it, so the row's owner places it.
fn to_the_end(ui: &Ui, key: &str, words: &egui::Response) {
    if ui.layout().is_vertical() {
        beside(ui, key, words.rect, ui.max_rect().right());
    }
}

/// A heading in the launcher's own words, as the theme writes them, with the style's ornament up to the
/// end of the page. Every one is made here or by [`name`] (`clippy.toml` refuses `ui.heading`).
pub fn heading(ui: &mut Ui, text: &str) -> egui::Response {
    name(ui, theme::heading_text(text))
}

/// A heading that holds a name, such as a mod's: it keeps its own capitals.
#[allow(clippy::disallowed_methods)]
pub fn name(ui: &mut Ui, text: impl Into<egui::RichText>) -> egui::Response {
    let r = if crate::fonts::skin_title_active() && ui.layer_id().order == egui::Order::Background && !theme::is_scoped() {
        let size = ui.style().text_styles.get(&egui::TextStyle::Heading).map_or(26.0, |f| f.size);
        ui.label(text.into().heading().font(crate::fonts::heading(ui, size)))
    } else {
        ui.heading(text)
    };
    to_the_end(ui, "heading_ornament", &r);
    r
}

/// The small label over a section of a page, with its own ornament, else with the heading's if that is a
/// line to the page's end.
pub fn section(ui: &mut Ui, text: &str) -> egui::Response {
    let r = ui.label(egui::RichText::new(text).small().strong().color(theme::p().gold_text));
    if art(ui, "section_ornament").is_some() {
        to_the_end(ui, "section_ornament", &r);
    } else if art(ui, "heading_ornament").is_some_and(|art| art.cut.insets != Insets::ZERO && !art.around) {
        to_the_end(ui, "heading_ornament", &r);
    }
    r
}

/// Draws the style's mark over the open page's button `tab`, as far as it is `open` (0 to 1): across all of it, and
/// past both its sides by as much as the picture's text area says.
pub fn marker(ui: &Ui, tab: Rect, open: f32) {
    let Some(art) = art(ui, "selected_marker").filter(|_| open > 0.0) else { return };
    let (half, past) = (art.cut.natural().y / 2.0, art.cut.margin());
    let (left, right) = (tab.left() - past.left, tab.right() + past.right);
    let at = Rect::from_min_max(egui::pos2(left, tab.center().y - half), egui::pos2(right, tab.center().y + half));
    // What scrolls in the side bar is clipped at the buttons' sides.
    let mut clip = ui.clip_rect();
    (clip.min.x, clip.max.x) = (clip.min.x.min(left), clip.max.x.max(right));
    let mut over = ui.painter().clone();
    over.set_clip_rect(clip);
    over.add(tinted(ui, &art, at, Color32::WHITE.gamma_multiply(open)));
}

/// How much of a page button the picture of `key` takes at its right, if the style in use has one.
/// `open`: it is the open page's.
pub fn icon_room(ui: &Ui, key: &'static str, open: bool) -> Option<f32> {
    Some(worn(ui)?.icon(key, open)?.cut.natural().x + ICON_EDGE)
}

/// Draws the picture of the page button `key` at the right of the button `tab`, which `m` says the motion of: a
/// little larger and lighter under the mouse, smaller while it is pressed, and with the open page's fading in over it.
pub fn icon(ui: &Ui, key: &'static str, tab: Rect, m: Motion) {
    let Some(worn) = worn(ui) else { return };
    let (Some(closed), Some(open)) = (worn.icon(key, false), worn.icon(key, true)) else { return };
    let lay = |art: &Art, tint: Color32| {
        let size = art.cut.natural();
        let middle = egui::pos2(tab.right() - ICON_EDGE - size.x / 2.0, tab.center().y);
        ui.painter().add(tinted(ui, art, Rect::from_center_size(middle, size * (1.0 + 0.10 * m.lit - 0.14 * m.sunk)), tint));
    };
    // A style may have one picture for both.
    let opens = !Rc::ptr_eq(closed, open);
    if !opens || m.on < 1.0 {
        lay(closed, Color32::WHITE);
    }
    let light = (f32::from(HOVER_LIGHT) * m.lit * (1.0 - m.sunk)).round() as u8;
    if light > 0 {
        // No alpha: the picture's own colours are added to what is there.
        lay(closed, Color32::from_rgba_premultiplied(light, light, light, 0));
    }
    if opens && m.on > 0.0 {
        lay(open, Color32::WHITE.gamma_multiply(m.on));
    }
}

/// A line that says what is wrong, on the style's warning plate.
pub fn warning(ui: &mut Ui, text: &str) -> egui::Response {
    let p = theme::p();
    let Some(art) = art(ui, "warning_plate") else {
        return ui.label(egui::RichText::new(text).color(p.bad));
    };
    let pad = metrics(ui).map_or(0.0, |m| m.warning_padding);
    let side = |v: f32| v.max(pad) as i8;
    let own = art.cut.margin();
    let margin = egui::Margin { left: side(own.left), top: side(own.top), right: side(own.right), bottom: side(own.bottom) };
    let slot = ui.painter().add(egui::Shape::Noop);
    let r = egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        // As wide as its words, so that the button that helps can stand beside it.
        let font = egui::TextStyle::Body.resolve(ui.style());
        let own = ui.painter().layout_no_wrap(text.to_owned(), font, p.text).size().x;
        ui.set_width(own.ceil().min(ui.available_width()));
        words(ui, "warning_plate", p.card, p.bad, p.text, |ui, ink| ui.label(egui::RichText::new(text).color(ink)))
    });
    ui.painter().set(slot, picture(ui, &art, r.response.rect));
    r.inner
}

/// How high the bottom bar's buttons are: `room`, or less where the window is so narrow that they
/// would not fit into `width` beside each other. `ratio`: their widths together, in heights.
pub fn button_height(room: f32, width: f32, ratio: f32) -> f32 {
    room.min((width / ratio).max(BUTTON_MIN))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::button_look::VEIL;
    use crate::skin::{self, tests as skins};
    use crate::skin_geometry::{EdgeMode, Slice};
    use crate::theme::THEMES;
    use crate::theme_picture::Range;
    use eframe::egui::{pos2, vec2, Shape};
    use std::cell::Cell;
    use std::rc::Rc;

    fn grey(lo: u8, hi: u8) -> Range {
        Range { lo: [lo; 3], hi: [hi; 3], alpha_lo: 255, alpha_hi: 255 }
    }

    fn art(range: Range) -> Art {
        let texture = egui::Context::default().load_texture("a", egui::ColorImage::filled([4, 4], Color32::WHITE), Default::default());
        Art { texture, cut: Slice { size: [4, 4], insets: Insets::ZERO, text: Insets::ZERO, face: Insets::ZERO, corner: 0, density: 1, edge: EdgeMode::Stretch }, anchor: Default::default(), around: false, clear: false, range, ink: None, anim: None }
    }

    /// A style with one bar whose middle is `v`.
    fn bar_of(v: u8) -> (Rc<skin::Worn>, egui::Context) {
        let json = r#"{"format":1,"author":"A","metrics":{"top_bar_height":88},"top_bar":{"file":"b.png","insets":[4,4,4,4]}}"#;
        let (s, ctx) = skins::load(skins::styles(&[("s", json, &[("b.png", skins::framed(40, 20, 4, v))])]), "s");
        (s.worn().expect("it loads"), ctx)
    }

    /// The shapes of a frame with a 1000 x 60 bar.
    pub(crate) fn frame(ctx: &egui::Context, worn: Option<Rc<skin::Worn>>, add: impl Fn(&mut Ui)) -> Vec<Shape> {
        skin::set(worn);
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default() };
        let out = ctx.run_ui(raw, |ui| {
            egui::Panel::top("bar").exact_size(60.0).show_separator_line(false).frame(egui::Frame::new().inner_margin(8)).show(ui, |ui| add(ui));
        });
        skin::set(None);
        let shapes = out.shapes.iter().map(|c| c.shape.clone()).filter(seen).collect();
        out.drop_without_applying_deltas();
        shapes
    }

    /// Not a placeholder, nor the box of a `Frame` without a fill and a line.
    fn seen(s: &Shape) -> bool {
        !matches!(s, Shape::Noop) && !matches!(s, Shape::Rect(r) if r.fill == Color32::TRANSPARENT && r.stroke.is_empty())
    }

    fn label(ui: &mut Ui, ink: Color32) {
        ui.label(egui::RichText::new("Launcher").color(ink));
    }

    #[test]
    fn without_a_style_the_bars_draw_as_before() {
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        let ctx = egui::Context::default();
        let ours = frame(&ctx, None, |ui| {
            assert!(metrics(ui).is_none());
            dress(ui, "top_bar");
            words(ui, "top_bar", p.panel, p.weak, p.text, label);
        });
        let plain = frame(&egui::Context::default(), None, |ui| label(ui, p.weak));
        assert_eq!(format!("{ours:?}"), format!("{plain:?}"));
        assert_eq!(bar_height(BAR_DEFAULT, None), BAR_DEFAULT);
    }

    #[test]
    fn a_bar_is_covered_by_its_art() {
        let (worn, ctx) = bar_of(20);
        let id = worn.art("top_bar").unwrap().texture.id();
        let shapes = frame(&ctx, Some(worn), |ui| {
            assert_eq!(metrics(ui).map(|m| m.top_bar_height), Some(88.0));
            dress(ui, "top_bar");
            dress(ui, "side_bar");
            words(ui, "top_bar", Color32::BLACK, Color32::WHITE, Color32::WHITE, label);
        });
        let [Shape::Mesh(mesh), Shape::Text(_)] = &shapes[..] else { panic!("the art, then the words: {shapes:?}") };
        assert_eq!(mesh.texture_id, id);
        assert_eq!(mesh.calc_bounds(), Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 60.0)), "its margins too");
    }

    #[test]
    fn the_last_repeat_of_a_bar_fades_into_its_corner() {
        let json = r#"{"format":1,"author":"A","top_bar":{"file":"b.png","insets":[4,4,4,4],"edge":"repeat"}}"#;
        let (s, ctx) = skins::load(skins::styles(&[("s", json, &[("b.png", skins::framed(304, 60, 4, 20))])]), "s");
        let shapes = frame(&ctx, s.worn(), |ui| dress(ui, "top_bar"));
        let [Shape::Mesh(mesh)] = &shapes[..] else { panic!("one mesh: {shapes:?}") };
        assert_eq!(mesh.calc_bounds(), Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 60.0)));
        // Drawn last: clear at its left, solid where the corner begins.
        let clear: Vec<f32> = mesh.vertices.iter().filter(|v| v.color == Color32::TRANSPARENT).map(|v| v.pos.x).collect();
        assert!(!clear.is_empty() && clear.iter().all(|x| *x > 800.0 && *x < 996.0), "{clear:?}");
        let last = &mesh.vertices[mesh.vertices.len() - 4..];
        assert!(last.iter().all(|v| if v.pos.x == 996.0 { v.color == Color32::WHITE } else { v.color == Color32::TRANSPARENT }), "{last:?}");
    }

    #[test]
    fn a_dressed_bar_has_no_lines_of_the_launchers_own() {
        let bars = |worn: Option<(Rc<skin::Worn>, egui::Context)>| {
            let (worn, ctx) = worn.map_or_else(|| (None, egui::Context::default()), |(w, c)| (Some(w), c));
            skin::set(worn);
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default() };
            let out = ctx.run_ui(raw, |ui| {
                bar(ui, "top_bar", egui::Panel::top("bar").exact_size(60.0), egui::Margin::same(8), true, |_| {});
            });
            skin::set(None);
            let n = out.shapes.iter().filter(|c| seen(&c.shape) && !matches!(c.shape, Shape::Mesh(_))).count();
            out.drop_without_applying_deltas();
            n
        };
        // Without the panel's ground, which is no line.
        theme::set_palette(theme::Palette { panel: Color32::TRANSPARENT, ..theme::builtin("mojave").palette });
        assert_eq!(bars(None), 2, "the frame's line and egui's own");
        assert_eq!(bars(Some(bar_of(20))), 0);
    }

    #[test]
    fn a_row_and_its_column_stand_in_the_middle_of_a_high_bar() {
        let ctx = egui::Context::default();
        let run = |fill: bool| {
            let mut at = (Rect::NOTHING, Rect::NOTHING);
            for _ in 0..3 {
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default() };
                let out = ctx.run_ui(raw, |ui| {
                    egui::Panel::top("bar").exact_size(100.0).show_separator_line(false).frame(egui::Frame::new()).show(ui, |ui| {
                        row(ui, fill, |ui| {
                            at.0 = ui.allocate_exact_size(vec2(44.0, 44.0), egui::Sense::hover()).0;
                            column(ui, fill, |ui| at.1 = ui.allocate_exact_size(vec2(90.0, 30.0), egui::Sense::hover()).0);
                        });
                    });
                });
                out.drop_without_applying_deltas();
            }
            at
        };
        let (logo, words) = run(true);
        assert!((logo.center().y - 50.0).abs() <= 1.0 && (words.center().y - 50.0).abs() <= 1.0, "{logo:?} {words:?}");
        let (logo, words) = run(false);
        assert_eq!((logo.top(), words.top()), (0.0, 0.0), "without a style they stand at the top");
    }

    #[test]
    fn a_list_on_a_light_bar_does_not_fade_into_the_dark_panel() {
        theme::set_palette(theme::builtin("mojave").palette);
        let fade = |ctx: &egui::Context, worn: Option<Rc<skin::Worn>>, key: &str| {
            let found = Cell::new((0.0, 0.0));
            frame(ctx, worn, |ui| {
                let before = ui.spacing().scroll.fade.strength;
                list_fade(ui, key);
                found.set((before, ui.spacing().scroll.fade.strength));
            });
            found.get()
        };
        let (plain, kept) = fade(&egui::Context::default(), None, "side_bar");
        assert!(plain > 0.0 && kept == plain, "without a style nothing changes: {plain} {kept}");
        let (light, ctx) = bar_of(210);
        assert_eq!(fade(&ctx, Some(light), "top_bar").1, 0.0, "the panel's colour would be a dark box");
        let (dark, ctx) = bar_of(20);
        assert_eq!(fade(&ctx, Some(dark), "top_bar").1, plain);
        let of_style = |id| {
            let (s, ctx) = skins::load(skin::STYLES, id);
            fade(&ctx, s.worn(), "side_bar").1
        };
        assert_eq!((of_style("riveted"), of_style("atomic")), (plain, 0.0));
        // A light theme's fade would lie on a style's dark bar like paper.
        assert_eq!(of_style("dusk"), plain);
        theme::set_palette(parchment());
        assert_eq!((of_style("dusk"), of_style("riveted")), (0.0, plain));
    }

    #[test]
    fn text_on_a_bar_is_backed_only_as_needed() {
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        let backing = |v| {
            let (worn, ctx) = bar_of(v);
            let shapes = frame(&ctx, Some(worn), |ui| words(ui, "top_bar", p.panel, p.text, p.text, label));
            let text = shapes.iter().find(|s| matches!(s, Shape::Text(_))).expect("the words").visual_bounding_rect();
            fn rects(s: &Shape, out: &mut Vec<Rect>) {
                match s {
                    Shape::Rect(r) => out.push(r.rect),
                    Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
                    _ => {}
                }
            }
            let mut found = Vec::new();
            shapes.iter().for_each(|s| rects(s, &mut found));
            (text, found)
        };
        assert!(backing(20).1.is_empty(), "dark art reads by itself");
        let (text, found) = backing(150);
        let [one] = found[..] else { panic!("one backing: {found:?}") };
        assert!(one.contains_rect(text) && one.width() < text.width() + 20.0, "{one:?} behind {text:?}");
    }

    #[test]
    fn text_on_any_bar_reads_in_every_theme() {
        for t in THEMES {
            let p = t.palette;
            theme::set_palette(p);
            for range in [grey(0, 0), grey(20, 60), grey(60, 110), grey(90, 170), grey(0, 255), grey(200, 255)] {
                let a = art(range);
                for (wish, other) in [(p.accent_text, p.text), (p.weak, p.text), (p.good, p.good), (p.bad, p.bad)] {
                    let (ink, alpha) = inks(&a, p.panel, wish, other);
                    assert!(ink == wish || ink == other);
                    let (dark, light) = range.over(p.panel);
                    for back in [dark, light] {
                        let c = if alpha == 0 { back } else { crate::readable::over(back, p.panel, alpha) };
                        let ratio = theme::contrast(ink, c);
                        assert!(ratio >= 4.5, "{}: {ratio} for {ink:?} on {range:?} at {alpha}", t.id);
                        if p.scanlines {
                            let ratio = crate::readable::scanlined(ink, c, theme::Scanlines::Strong.alpha());
                            assert!(ratio >= 4.5, "{}: {ratio} under strong lines for {ink:?} on {range:?} at {alpha}", t.id);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn words_take_the_colour_that_needs_less_backing() {
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        let dim = Color32::from_gray(110);
        let a = art(grey(50, 60));
        assert_eq!(inks(&a, p.panel, dim, p.text), (p.text, 0));
        assert_eq!(inks(&a, p.panel, p.text, dim), (p.text, 0));
        // With nothing between them it is the one asked for.
        assert_eq!(inks(&art(grey(0, 5)), p.panel, p.gold, p.text).0, p.gold);
    }

    /// The light theme of [`palettes`].
    pub(crate) fn parchment() -> theme::Palette {
        palettes().into_iter().find(|(name, _)| *name == "parchment").unwrap().1
    }

    /// Cream words over near black.
    fn cream() -> skin::Ink {
        let of = |r, g, b| Color32::from_rgb(r, g, b);
        skin::Ink { text: of(240, 224, 192), weak: of(208, 192, 160), accent: of(255, 208, 138), good: of(169, 212, 140), bad: of(255, 156, 134), plate: of(28, 19, 10) }
    }

    #[test]
    fn a_styles_own_words_stand_only_where_the_themes_would_hide_its_picture() {
        let own = cream();
        let plain = art(grey(30, 60));
        let inked = Art { ink: Some(own), ..art(grey(30, 60)) };
        let light = parchment();
        theme::set_palette(light);
        assert_eq!(stand(&inked, light.panel, [light.text], light.text), ([own.text], own.plate, 0));
        assert_eq!(stand(&inked, light.panel, [light.good, light.bad], light.text).0, [own.good, own.bad], "two words share one ground");
        // Without inks of its own it is as it was: the theme's words on a pale box.
        let (ink, alpha) = inks(&plain, light.panel, light.weak, light.text);
        assert!(alpha > VEIL);
        assert_eq!(stand(&plain, light.panel, [light.weak], light.text), ([ink], light.panel, alpha));
        // On pale art the theme's own dark words read by themselves.
        let pale = Art { ink: Some(own), ..art(grey(225, 240)) };
        assert_eq!(stand(&pale, light.panel, [light.text], light.text), ([light.text], light.panel, 0));
        // And so do Mojave's light ones on dark art.
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        assert_eq!(stand(&inked, p.panel, [p.text], p.text), ([p.text], p.panel, 0));
    }

    #[test]
    fn in_a_light_theme_a_styles_own_words_come_before_any_pale_box() {
        let own = cream();
        let light = parchment();
        theme::set_palette(light);
        let (_, alpha) = inks(&art(grey(85, 100)), light.panel, light.text, light.text);
        assert!(alpha > 0 && alpha <= VEIL, "a thin box: {alpha}");
        let inked = Art { ink: Some(own), ..art(grey(85, 100)) };
        assert_eq!(stand(&inked, light.panel, [light.text], light.text).0, [own.text]);
    }

    #[test]
    fn a_bars_fields_wear_the_styles_own_colours_in_a_light_theme() {
        let json = r##"{"format":1,"author":"A","top_bar":{"file":"t.png"},"ink":{"text":"#F0E0C0","weak":"#D0C0A0","accent":"#FFD08A","good":"#A9D48C","bad":"#FF9C86","plate":"#1C130A"}}"##;
        let load = |json: &str| skins::load(skins::styles(&[("s", json, &[("t.png", skins::framed(60, 60, 0, 9))])]), "s");
        let seen = |json: &str, p: theme::Palette| {
            let (s, ctx) = load(json);
            theme::set_palette(p);
            let got = Cell::new(None);
            frame(&ctx, s.worn(), |ui| {
                let before = ui.visuals().clone();
                fields(ui, "top_bar");
                let v = ui.visuals();
                got.set(Some((*v == before, v.widgets.inactive.weak_bg_fill, v.override_text_color)));
            });
            got.get().unwrap()
        };
        let own = cream();
        assert_eq!(seen(json, parchment()), (false, own.plate, Some(own.text)));
        assert!(seen(json, theme::builtin("mojave").palette).0, "a dark theme's own fields suit it");
        assert!(seen(r#"{"format":1,"author":"A","top_bar":{"file":"t.png"}}"#, parchment()).0, "a style without words of its own");
    }

    #[test]
    fn bar_height_follows_the_style_only_from_the_default() {
        assert_eq!(bar_height(BAR_DEFAULT, Some(72.0)), 72.0);
        for own in [48.0, 55.0, 57.0, 72.0, 160.0] {
            assert_eq!(bar_height(own, Some(72.0)), own);
        }
        // A bar dragged through the default, a point or less at a time, never jumps to the style's height.
        for step in [1.0, 0.75, 0.3] {
            let mut saved = BAR_DEFAULT;
            let mut shown = bar_height(saved, Some(72.0));
            while shown > 48.0 {
                saved = dragged(shown, -step, Some(72.0));
                let next = bar_height(saved, Some(72.0));
                assert!(next < shown && next > shown - 2.5, "down from {shown} to {next}");
                shown = next;
            }
            while shown < 160.0 {
                saved = dragged(shown, step, Some(72.0));
                let next = bar_height(saved, Some(72.0));
                assert!(next > shown && next < shown + 2.5, "up from {shown} to {next}");
                shown = next;
            }
        }
        // Without a style it moves as it did.
        assert_eq!(dragged(57.0, -1.0, None), 56.0);
        assert_eq!((dragged(50.0, -9.0, None), dragged(150.0, 90.0, Some(72.0))), (48.0, 160.0));
    }

    #[test]
    fn no_message_frame_without_room() {
        let bar = Rect::from_min_max(pos2(0.0, 500.0), pos2(900.0, 572.0));
        assert_eq!(message_room(bar, 100.0, 179.0), None);
        assert_eq!(message_room(bar, 400.0, 100.0), None, "never inside out");
        assert_eq!(message_room(bar, f32::NAN, 400.0), None);
        assert_eq!(message_room(bar, 100.0, 180.0), Some(Rect::from_min_max(pos2(100.0, 506.0), pos2(180.0, 566.0))));
    }

    #[test]
    fn the_message_frame_fills_what_the_buttons_leave() {
        let json = r#"{"format":1,"author":"A","message_frame":{"file":"b.png","insets":[4,4,4,4],"text":[10,5,12,5]}}"#;
        let (s, ctx) = skins::load(skins::styles(&[("s", json, &[("b.png", skins::framed(40, 20, 4, 9))])]), "s");
        let run = |worn: Option<Rc<skin::Worn>>, button: f32| {
            let words = std::cell::Cell::new(None);
            let shapes = frame(&ctx, worn, |ui| {
                let whole = ui.clip_rect();
                row(ui, true, |ui| {
                    ui.allocate_exact_size(vec2(100.0, 20.0), egui::Sense::hover());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.allocate_exact_size(vec2(button, 30.0), egui::Sense::hover());
                        words.set(message_frame(ui, whole, None, false));
                    });
                });
            });
            (words.get(), shapes)
        };
        let gap = egui::style::Spacing::default().item_spacing.x;
        let (words, shapes) = run(s.worn(), 300.0);
        let [Shape::Mesh(mesh)] = &shapes[..] else { panic!("the frame alone: {shapes:?}") };
        // The bar is 1000 x 60 with a margin of 8; the frame ends a gap before what is beside it.
        let frame = Rect::from_min_max(pos2(108.0 + gap, 6.0), pos2(692.0 - gap, 54.0));
        assert_eq!(mesh.calc_bounds(), frame);
        assert_eq!(words, Some(Rect::from_min_max(pos2(frame.left() + 10.0, 11.0), pos2(frame.right() - 12.0, 49.0))));
        // No room, no such part, no style: nothing.
        for (worn, button) in [(s.worn(), 820.0), (Some(bar_of(20).0), 300.0), (None, 300.0)] {
            let (words, shapes) = run(worn, button);
            assert!(words.is_none() && shapes.is_empty(), "{shapes:?}");
        }
    }

    /// The strip and the message frame of a bar with 100 points of words at its left and `button` at its
    /// right, and where the message's words go.
    fn strip_bar(button: f32, message: bool) -> (Vec<Rect>, Option<Rect>) {
        // The strip's last 80 pixels are its curve.
        let json = r#"{"format":1,"author":"A","bottom_bar":{"file":"s.png"},"bottom_bar_strip":{"file":"s.png","insets":[30,4,80,4],"text":[6,4,80,4]},
            "message_frame":{"file":"b.png","insets":[4,4,4,4]}}"#;
        let (s, ctx) = skins::load(skins::styles(&[("s", json, &[("s.png", skins::framed(200, 60, 0, 9)), ("b.png", skins::framed(40, 20, 4, 9))])]), "s");
        let words = Cell::new(None);
        let shapes = frame(&ctx, s.worn(), |ui| {
            assert_eq!(bottom_words(ui), "bottom_bar_strip");
            let (whole, slot) = (ui.clip_rect(), strip_slot(ui));
            row(ui, true, |ui| {
                label(ui, Color32::WHITE);
                ui.add_space(100.0 + ui.max_rect().left() - ui.cursor().left() + ui.spacing().item_spacing.x);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.allocate_exact_size(vec2(button, 30.0), egui::Sense::hover());
                    let end = strip(ui, slot, whole, message);
                    words.set(message_frame(ui, whole, end, message));
                });
            });
        });
        assert!(matches!(shapes[0], Shape::Mesh(_)), "under the words, which are drawn first: {shapes:?}");
        (meshes(&shapes), words.get())
    }

    #[test]
    fn the_strip_ends_before_the_buttons() {
        // The buttons begin at 692, and the row keeps 8 before them.
        let (drawn, _) = strip_bar(300.0, false);
        assert_eq!(drawn, [Rect::from_min_max(pos2(0.0, 0.0), pos2(684.0 - STRIP_GAP, 60.0))]);
        // A style without one, and none at all.
        for worn in [Some(bar_of(20).0), None] {
            frame(&egui::Context::default(), worn, |ui| {
                assert!(strip_slot(ui).is_none() && strip(ui, None, ui.clip_rect(), true).is_none());
                assert_eq!(bottom_words(ui), "bottom_bar");
            });
        }
    }

    #[test]
    fn without_room_for_its_curve_the_strip_fills_the_bar() {
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1080.0, 60.0));
        // The words end at 108 and the curve would begin at 92.
        let (drawn, words) = strip_bar(800.0, false);
        assert_eq!((drawn, words), (vec![whole], None), "its curve lies past the end of the bar");
        // Here only a message needs that room, and gets it.
        assert_eq!(strip_bar(700.0, false).0, [Rect::from_min_max(pos2(0.0, 0.0), pos2(284.0 - STRIP_GAP, 60.0))]);
        let (drawn, words) = strip_bar(700.0, true);
        assert_eq!(drawn[0], whole);
        assert_eq!(words.map(|r| r.right()), Some(280.0));
    }

    #[test]
    fn a_strip_frames_only_a_message() {
        let (drawn, words) = strip_bar(300.0, false);
        assert_eq!((drawn.len(), words), (1, None));
        let (drawn, words) = strip_bar(300.0, true);
        assert_eq!(drawn.len(), 2);
        assert_eq!((drawn[1].right(), words.map(|r| r.right())), (604.0 - STRIP_GAP, Some(600.0 - STRIP_GAP)), "it ends where the curve begins");
    }

    #[test]
    fn the_wings_go_first_and_then_the_grille() {
        // 540 wide with its wings, 374 without, in a gap of 12 on both sides.
        let room = |left, right| centre_room(500.0, left, right, 540.0, 374.0);
        assert_eq!(room(218.0, 782.0), Some(true));
        assert_eq!(room(219.0, 782.0), Some(false));
        assert_eq!(room(218.0, 781.0), Some(false));
        assert_eq!(room(301.0, 699.0), Some(false));
        assert_eq!(room(302.0, 699.0), None);
        assert_eq!(room(f32::NAN, 699.0), None);
        let (worn, ctx) = grille();
        let draw = |right: f32| meshes(&frame(&ctx, Some(worn.clone()), |ui| centre(ui, 100.0, right)));
        // 200 x 40 in the middle of the bar of 1000 x 60, 30 of it a wing at each side.
        assert_eq!(draw(900.0), [Rect::from_min_size(pos2(400.0, 10.0), vec2(200.0, 40.0))]);
        assert_eq!(draw(600.0), [Rect::from_min_size(pos2(430.0, 10.0), vec2(140.0, 40.0))]);
        assert!(draw(580.0).is_empty());
        assert!(frame(&ctx, None, |ui| centre(ui, 100.0, 900.0)).is_empty());
    }

    #[test]
    fn a_centre_that_keeps_clear_leaves_the_bars_ends_alone() {
        // 200 wide in the middle of 1000, on a bar with a piece of `end` at its left and 30 at its right.
        let drawn = |end: u32, clear: &str| {
            let json = format!(r#"{{"format":1,"author":"A","top_bar":{{"file":"b.png","insets":[{end},0,30,0]}},"top_bar_centre":{{"file":"c.png"{clear}}}}}"#);
            let (s, ctx) = skins::load(skins::styles(&[("s", &json, &[("c.png", skins::framed(200, 40, 0, 9)), ("b.png", skins::framed(500, 60, 0, 9))])]), "s");
            meshes(&frame(&ctx, s.worn(), |ui| centre(ui, 100.0, 900.0))).len()
        };
        let clear = r#","clear":true"#;
        assert_eq!((drawn(400, clear), drawn(401, clear)), (1, 0), "up to the end piece, and not over it");
        assert_eq!(drawn(401, ""), 1, "one that does not ask for it stands where it did");
    }

    /// A style with the top bar's centre: 200 x 40, of it 30 for a wing at each side, and the ground for
    /// the countdown.
    pub(crate) fn grille() -> (Rc<skin::Worn>, egui::Context) {
        grille_of(9)
    }

    /// [`grille`] with a ground of the grey `v` under the countdown.
    pub(crate) fn grille_of(v: u8) -> (Rc<skin::Worn>, egui::Context) {
        let json = r#"{"format":1,"author":"A","top_bar":{"file":"r.png"},"top_bar_centre":{"file":"c.png","insets":[30,0,30,0]},
            "top_bar_readout":{"file":"r.png","insets":[10,10,10,10],"text":[16,8,16,8]}}"#;
        let (s, ctx) = skins::load(skins::styles(&[("s", json, &[("c.png", skins::framed(200, 40, 0, 9)), ("r.png", skins::framed(60, 40, 0, v))])]), "s");
        (s.worn().expect("it loads"), ctx)
    }

    #[test]
    fn a_readout_is_as_wide_as_its_words_and_moves_aside() {
        let (worn, ctx) = grille();
        let run = |left: f32, right: f32| {
            let words = Cell::new(None);
            let shapes = frame(&ctx, Some(worn.clone()), |ui| words.set(readout(ui, left, right, 168.0)));
            (meshes(&shapes), words.get())
        };
        // The words' 168 and 16 at each side: 200 in the middle, a wing of 30 at each side.
        let at = |x: f32| Rect::from_min_size(pos2(x, 10.0), vec2(200.0, 40.0));
        let inside = |x: f32| Some(Rect::from_min_size(pos2(x + 16.0, 18.0), vec2(168.0, 24.0)));
        assert_eq!(run(100.0, 900.0), (vec![at(400.0), at(400.0).expand2(vec2(30.0, 0.0))], inside(400.0)));
        assert_eq!(run(100.0, 620.0), (vec![at(400.0)], inside(400.0)), "its wings go first");
        assert_eq!(run(100.0, 552.0), (vec![at(340.0)], inside(340.0)), "then it moves aside");
        assert_eq!(run(100.0, 323.0), (vec![], None));
    }

    #[test]
    fn cropped_centre_and_readout_wings_follow_the_frame_clock() {
        use crate::skin_anim::{set_frame_time, Uploaded};
        let pictures = [("c.png", skins::framed(200, 40, 0, 9)), ("lit.png", skins::framed(200, 40, 0, 99)), ("r.png", skins::framed(60, 40, 0, 20))];
        for anim in [r#"{"kind":"frames","files":["c.png","lit.png"],"hz":1}"#, r#"{"kind":"overlay","file":"lit.png","hz":1}"#] {
            let json = format!(r#"{{"format":1,"top_bar_centre":{{"file":"c.png","insets":[30,0,30,0],"anim":{anim}}},"top_bar_readout":{{"file":"r.png"}}}}"#);
            let (skin, ctx) = skins::load(skins::styles(&[("s", &json, &pictures)]), "s");
            let worn = skin.worn().unwrap();
            let art = worn.art("top_bar_centre").unwrap();
            for readout_visible in [false, true] {
                let draw = |time| {
                    set_frame_time(time);
                    let mut shapes = frame(&ctx, Some(worn.clone()), |ui| {
                        if readout_visible {
                            readout(ui, 100.0, 900.0, 168.0).unwrap();
                        } else {
                            centre(ui, 100.0, 600.0);
                        }
                    });
                    set_frame_time(None);
                    shapes.pop().expect("ornament")
                };
                let Shape::Mesh(base) = draw(None) else { panic!("expected ornament mesh") };
                assert_eq!(base.texture_id, art.texture.id());
                assert_eq!(base.vertices.len(), if readout_visible { 8 } else { 4 });
                assert_eq!(draw(Some(0.0)), Shape::Mesh(base.clone()));
                let mut lit = (*base).clone();
                let expected = match art.anim.as_ref().unwrap() {
                    Uploaded::Frames { frames, .. } => {
                        lit.texture_id = frames[1].id();
                        Shape::mesh(lit)
                    }
                    Uploaded::Overlay { texture, .. } => {
                        lit.texture_id = texture.id();
                        Shape::Vec(vec![Shape::Mesh(base), Shape::mesh(lit)])
                    }
                };
                assert_eq!(draw(Some(0.5)), expected);
            }
        }
    }

    /// A style with every part of a page: `edge` pixels of frame on each side, a clear middle.
    fn page_style() -> (Rc<skin::Worn>, egui::Context) {
        let part = |name: &str, insets: &str| format!(r#""{name}":{{"file":"b.png","insets":{insets}}}"#);
        let parts = ["card_frame", "text_box_frame", "warning_plate"].map(|n| part(n, "[8,8,8,8]")).join(",");
        let json = format!(r#"{{"format":1,"author":"A","metrics":{{"card_margin":20}},{parts},{},"icons":{{"mods":{{"file":"i.png"}}}}}}"#, part("heading_ornament", "[10,0,10,0]"));
        let (s, ctx) = skins::load(skins::styles(&[("s", &json, &[("b.png", skins::framed(40, 20, 8, 9)), ("i.png", skins::framed(26, 22, 0, 200))])]), "s");
        (s.worn().expect("it loads"), ctx)
    }

    fn meshes(shapes: &[Shape]) -> Vec<Rect> {
        shapes.iter().filter_map(|s| if let Shape::Mesh(m) = s { Some(m.calc_bounds()) } else { None }).collect()
    }

    /// Every part of a page, as `theme` draws it by itself in `plain`, else by this module.
    #[allow(clippy::disallowed_methods)]
    fn page(ui: &mut Ui, plain: bool, text: &mut String) {
        let p = theme::p();
        if plain {
            ui.heading(theme::heading_text("Mods"));
            ui.label(egui::RichText::new("PROGRAM").small().strong().color(p.gold_text));
            egui::Frame::new().fill(p.card).corner_radius(p.radius(6)).stroke(egui::Stroke::new(1.0, p.line)).inner_margin(egui::Margin::same(16)).show(ui, |ui| ui.label("in it"));
            ui.add(egui::TextEdit::singleline(text));
            ui.label(egui::RichText::new("not there").color(p.bad));
        } else {
            heading(ui, "Mods");
            section(ui, "PROGRAM");
            card(ui, |ui| ui.label("in it"));
            let r = ui.add(theme::text_line(text));
            icon(ui, "mods", r.rect, Motion::default());
            warning(ui, "not there");
        }
    }

    #[test]
    fn without_a_style_the_page_draws_as_before() {
        theme::set_palette(theme::builtin("mojave").palette);
        let draw = |plain| frame(&egui::Context::default(), None, |ui| page(ui, plain, &mut "text".to_string()));
        assert_eq!(format!("{:?}", draw(false)), format!("{:?}", draw(true)));
    }

    #[test]
    fn a_style_dresses_every_part_of_the_page() {
        theme::set_palette(theme::builtin("mojave").palette);
        let (worn, ctx) = page_style();
        let shapes = frame(&ctx, Some(worn), |ui| page(ui, false, &mut "text".to_string()));
        // Two ornaments, the card, the text box, the icon and the warning.
        let mut n = 0;
        fn count(s: &Shape, n: &mut usize) {
            match s {
                Shape::Mesh(_) => *n += 1,
                Shape::Vec(v) => v.iter().for_each(|s| count(s, n)),
                _ => {}
            }
        }
        shapes.iter().for_each(|s| count(s, &mut n));
        assert_eq!(n, 6, "{shapes:?}");
    }

    #[test]
    fn a_card_is_filled_in_the_themes_colour_under_its_frame() {
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        let (worn, ctx) = page_style();
        let inside = std::cell::Cell::new(Rect::NOTHING);
        let shapes = frame(&ctx, Some(worn.clone()), |ui| card(ui, |ui| inside.set(ui.label("in it").rect)));
        let [Shape::Vec(back), Shape::Text(_)] = &shapes[..] else { panic!("the card, then its words: {shapes:?}") };
        let [Shape::Rect(fill), Shape::Mesh(art)] = &back[..] else { panic!("the fill, then the frame: {back:?}") };
        let whole = art.calc_bounds();
        assert_eq!(fill.fill, p.card);
        assert!(fill.stroke.is_empty(), "the frame is the line");
        let (inset, radius) = card_fill(worn.art("card_frame").unwrap());
        // The picture lies on whole pixels, the fill where the card is.
        let want = whole.shrink(inset);
        assert!((fill.rect.min - want.min).length() <= 0.75 && (fill.rect.max - want.max).length() <= 0.75, "{fill:?} under {whole:?}");
        assert!(inset > 0.0 && inset < 8.0 && radius > 0 && radius <= 8, "{inset} {radius}");
        assert_eq!(inside.get().min - whole.min, vec2(20.0, 18.0), "the style's margin, a little less above, as without a style");
    }

    #[test]
    fn an_ornament_ends_where_the_room_ends() {
        let (worn, ctx) = page_style();
        let words = Rect::from_min_max(pos2(20.0, 10.0), pos2(120.0, 40.0));
        let draw = |to: f32| meshes(&frame(&ctx, Some(worn.clone()), |ui| ornament(ui, words, to)));
        let [one] = draw(700.0)[..] else { panic!("one ornament") };
        assert_eq!(one.right(), 700.0);
        assert!(one.left() > 120.0 && one.left() < 140.0, "{one:?}");
        assert_eq!((one.height(), one.center().y), (20.0, 25.0), "as high as its picture, beside the words");
        assert!(draw(170.0).is_empty(), "no stump");
        // A heading's own reaches the end of the page.
        let of_heading = meshes(&frame(&ctx, Some(worn.clone()), |ui| drop(heading(ui, "Mods"))));
        assert_eq!(of_heading.len(), 1);
        assert_eq!(of_heading[0].right(), 992.0);
        // In a row it would run under what follows: there the row's owner places it.
        assert!(meshes(&frame(&ctx, Some(worn), |ui| drop(ui.horizontal(|ui| heading(ui, "Mods"))))).is_empty());
    }

    #[test]
    fn an_ornament_without_ends_keeps_its_size() {
        // The teal for words ends 160 from the bar's left, in the corner piece.
        let json = r#"{"format":1,"author":"A","heading_ornament":{"file":"o.png"},"title_ornament":{"file":"t.png"},
            "top_bar":{"file":"b.png","insets":[200,4,4,4],"text":[4,4,140,4]}}"#;
        let pictures = [("o.png", skins::framed(100, 20, 0, 200)), ("t.png", skins::framed(60, 16, 0, 200)), ("b.png", skins::framed(300, 60, 0, 20))];
        let (s, ctx) = skins::load(skins::styles(&[("s", json, &pictures)]), "s");
        let words = Rect::from_min_max(pos2(20.0, 10.0), pos2(80.0, 40.0));
        let draw = |to: f32| meshes(&frame(&ctx, s.worn(), |ui| ornament(ui, words, to)));
        assert_eq!(draw(700.0), [Rect::from_min_size(pos2(92.0, 15.0), vec2(100.0, 20.0))], "not stretched");
        assert!(draw(180.0).is_empty(), "not cut either");
        assert_eq!(meshes(&frame(&ctx, s.worn(), |ui| drop(heading(ui, "Mods")))).len(), 1);
        assert!(meshes(&frame(&ctx, s.worn(), |ui| drop(section(ui, "PROGRAM")))).is_empty(), "only a page's heading has it");
        // Beside the launcher's name it stays on the ground for the bar's words.
        let title = |right: f32| meshes(&frame(&ctx, s.worn(), |ui| title_ornament(ui, Rect::from_min_max(pos2(20.0, 10.0), pos2(right, 40.0)))));
        assert_eq!(title(80.0), [Rect::from_min_size(pos2(92.0, 17.0), vec2(60.0, 16.0))]);
        assert!(title(100.0).is_empty());
        let (other, ctx) = page_style();
        assert!(meshes(&frame(&ctx, Some(other), |ui| title_ornament(ui, words))).is_empty(), "a style without one");
    }

    /// A style with a decoration of 40 x 30, 12 from the right and 9 from the top of its corner.
    fn decorated(anchor: &str) -> (Rc<skin::Worn>, egui::Context) {
        let json = format!(r#"{{"format":1,"author":"A","content_decoration":{{"file":"d.png","anchor":"{anchor}","text":[7,9,12,5]}}}}"#);
        let (s, ctx) = skins::load(skins::styles(&[("s", &json, &[("d.png", skins::framed(40, 30, 0, 255))])]), "s");
        (s.worn().expect("it loads"), ctx)
    }

    #[test]
    fn the_decoration_stands_in_its_corner_under_the_page() {
        theme::set_palette(theme::builtin("mojave").palette);
        // The bar of these tests is 1000 x 60.
        for (anchor, at) in [("top_right", pos2(948.0, 9.0)), ("top_left", pos2(7.0, 9.0)), ("bottom_right", pos2(948.0, 25.0)), ("bottom_left", pos2(7.0, 25.0))] {
            let (worn, ctx) = decorated(anchor);
            let shapes = frame(&ctx, Some(worn), |ui| {
                decoration(ui);
                ui.label("page");
            });
            let [Shape::Mesh(mesh), Shape::Text(_)] = &shapes[..] else { panic!("the decoration, then the page: {shapes:?}") };
            assert_eq!(mesh.calc_bounds(), Rect::from_min_size(at, vec2(40.0, 30.0)), "{anchor}");
            let alpha = mesh.vertices[0].color.a();
            assert!((20..=DECORATION_MOST).contains(&alpha), "it is seen, faintly: {alpha}");
        }
        assert!(frame(&egui::Context::default(), None, |ui| decoration(ui)).is_empty());
    }

    #[test]
    fn page_text_reads_over_the_decoration_in_every_theme() {
        for (name, p) in palettes() {
            theme::set_palette(p);
            let tint = decoration_tint();
            assert!(tint.a() <= DECORATION_MOST, "{name}: {}", tint.a());
            for ink in [p.text, p.weak, p.accent_text, p.gold_text, p.good, p.bad] {
                let (bare, on) = (theme::contrast(ink, p.bg), theme::contrast(ink, p.bg.blend(tint)));
                // A colour that does not reach it on the bare page is not made worse.
                assert!(on >= TEXT_RATIO.min(bare), "{name}: {ink:?} at {on}, bare {bare}");
            }
        }
    }

    /// The colours whose words stand on a page or on a card of it.
    fn page_words(p: &theme::Palette) -> [Color32; 7] {
        [p.text, p.weak, p.accent_text, p.gold_text, p.good, p.bad, p.loser]
    }

    /// Grounds of a scene as dark or as light as the page's own, and brighter and darker than that.
    fn scenes(p: &theme::Palette) -> Vec<Range> {
        if theme::dark_text(p) { vec![grey(200, 255), grey(120, 250), grey(0, 255)] } else { vec![grey(0, 40), grey(20, 110), grey(0, 255)] }
    }

    #[test]
    fn the_scene_is_as_strong_as_the_words_allow() {
        for (name, p) in palettes() {
            theme::set_palette(p);
            let strength: Vec<u8> = scenes(&p).into_iter().map(|range| {
                let a = scene_strength(&art(range), &p);
                for v in range.lo[0]..=range.hi[0] {
                    let ground = over(p.bg, Color32::from_gray(v), a);
                    for ink in page_words(&p) {
                        let (bare, on) = (theme::contrast(ink, p.bg), theme::contrast(ink, ground));
                        assert!(on >= TEXT_RATIO.min(bare), "{name}: {ink:?} at {on} on {v} of {range:?} at {a}, bare {bare}");
                    }
                }
                a
            }).collect();
            assert!(strength[0] >= 90, "{name}: a scene like the page is well seen: {strength:?}");
            assert!(strength[2] > 0 && strength[2] <= strength[0], "{name}: {strength:?}");
            assert!(strength.iter().all(|&a| a <= SCENE_MOST), "{name}: {strength:?}");
        }
        // Words that are hard to read already get nothing brighter behind them.
        let mut p = theme::builtin("mojave").palette;
        p.weak = Color32::from_gray(90);
        assert!(theme::contrast(p.weak, p.bg) < TEXT_RATIO);
        assert_eq!(scene_strength(&art(grey(60, 200)), &p), 0);
    }

    #[test]
    fn cards_let_the_scene_through_and_stay_readable() {
        for (name, p) in palettes() {
            theme::set_palette(p);
            for range in scenes(&p) {
                let art = art(range);
                let (scene, card) = (scene_strength(&art, &p), card_strength(&art, &p));
                assert!((CARD_LEAST..=255).contains(&card), "{name}: {card}");
                for v in range.lo[0]..=range.hi[0] {
                    let ground = over(over(p.bg, Color32::from_gray(v), scene), p.card, card);
                    for ink in page_words(&p) {
                        let (bare, on) = (theme::contrast(ink, p.card), theme::contrast(ink, ground));
                        assert!(on >= TEXT_RATIO.min(bare), "{name}: {ink:?} at {on} on a card over {v} of {range:?}, bare {bare}");
                    }
                }
            }
        }
        // The card itself: see-through over a scene, the theme's own colour without one.
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        let fill = |(worn, ctx): (Rc<skin::Worn>, egui::Context)| {
            let shapes = frame(&ctx, Some(worn), |ui| card(ui, |ui| drop(ui.label("in it"))));
            let [Shape::Vec(back), ..] = &shapes[..] else { panic!("the card first: {shapes:?}") };
            let Shape::Rect(fill) = &back[0] else { panic!("its fill first: {back:?}") };
            fill.fill
        };
        let (worn, ctx) = scenic();
        let want = panel_fill(p.card, card_strength(worn.art("page_scene").unwrap(), &p));
        assert!(want.a() < 255, "{want:?}");
        assert_eq!(fill((worn, ctx)), want);
        assert_eq!(fill(page_style()), p.card);
    }

    /// A style with a scene of 300 x 200 (its lower corners 80 and 120 wide and 70 high) and a card.
    fn scenic() -> (Rc<skin::Worn>, egui::Context) {
        let json = r#"{"format":1,"author":"A","page_scene":{"file":"s.png","insets":[80,0,120,70]},"card_frame":{"file":"c.png","insets":[8,8,8,8]}}"#;
        let (s, ctx) = skins::load(skins::styles(&[("s", json, &[("s.png", skins::framed(300, 200, 0, 30)), ("c.png", skins::framed(40, 40, 8, 9))])]), "s");
        (s.worn().expect("it loads"), ctx)
    }

    #[test]
    fn the_scenes_sides_keep_their_size() {
        theme::set_palette(theme::builtin("mojave").palette);
        let (worn, ctx) = scenic();
        for size in [vec2(690.0, 410.0), vec2(3220.0, 1290.0)] {
            skin::set(Some(worn.clone()));
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
            let out = ctx.run_ui(raw, |ui| drop(egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(12)).show(ui, |ui| {
                scene(ui);
                ui.label("page");
            })));
            skin::set(None);
            let shapes: Vec<Shape> = out.shapes.iter().map(|c| c.shape.clone()).filter(seen).collect();
            out.drop_without_applying_deltas();
            let [Shape::Mesh(mesh), Shape::Text(_)] = &shapes[..] else { panic!("the scene, then the page: {shapes:?}") };
            assert_eq!(mesh.calc_bounds(), Rect::from_min_size(egui::Pos2::ZERO, size), "all of the page, its margins too");
            let has = |r: Rect| mesh.vertices.chunks(4).any(|v| Rect::from_points(&[v[0].pos, v[1].pos, v[2].pos, v[3].pos]) == r);
            assert!(has(Rect::from_min_max(pos2(0.0, size.y - 70.0), pos2(80.0, size.y))), "{size:?}: left");
            assert!(has(Rect::from_min_max(pos2(size.x - 120.0, size.y - 70.0), size.to_pos2())), "{size:?}: right");
            assert_eq!(mesh.vertices[0].color.a(), scene_strength(worn.art("page_scene").unwrap(), &theme::p()));
        }
        assert!(frame(&egui::Context::default(), None, |ui| scene(ui)).is_empty());
    }

    #[test]
    fn an_ornament_can_go_round_its_words() {
        theme::set_palette(theme::builtin("mojave").palette);
        // 60 x 24, of it 4 at the left, 3 above, 40 at the right and 5 below for what is round the words.
        let of = |around: &str| {
            let part = |key: &str| format!(r#""{key}":{{"file":"o.png","insets":[4,3,40,5],"text":[4,3,40,5]{around}}}"#);
            let json = format!(r#"{{"format":1,"author":"A",{},{}}}"#, part("heading_ornament"), part("section_ornament"));
            let (s, ctx) = skins::load(skins::styles(&[("s", &json, &[("o.png", skins::framed(60, 24, 0, 200))])]), "s");
            (s.worn().expect("it loads"), ctx)
        };
        let (worn, ctx) = of(r#","around":true"#);
        let words = Rect::from_min_max(pos2(20.0, 10.0), pos2(120.0, 40.0));
        let draw = |to: f32| {
            skin::set(Some(worn.clone()));
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| ornament(ui, words, to));
            skin::set(None);
            let shapes: Vec<_> = std::mem::take(&mut out.shapes).into_iter().filter(|c| seen(&c.shape)).collect();
            out.drop_without_applying_deltas();
            let [one] = &shapes[..] else { panic!("one ornament: {shapes:?}") };
            (one.shape.visual_bounding_rect(), one.clip_rect.right())
        };
        assert_eq!(draw(700.0).0, Rect::from_min_max(pos2(16.0, 7.0), pos2(160.0, 45.0)));
        let (whole, cut) = draw(130.0);
        assert_eq!((whole.right(), cut), (160.0, 130.0), "cut off where the room ends, not pressed together");
        // A heading and a section on a page: round their words, and no taller than without.
        let page = |ui: &mut Ui| (heading(ui, "Mods").rect, section(ui, "PROGRAM").rect);
        let run = |(worn, ctx): &(Rc<skin::Worn>, egui::Context)| {
            let at = Cell::new((Rect::NOTHING, Rect::NOTHING));
            let drawn = meshes(&frame(ctx, Some(worn.clone()), |ui| at.set(page(ui))));
            (drawn, at.get())
        };
        let (drawn, (h, s)) = run(&(worn.clone(), ctx.clone()));
        assert_eq!(drawn.len(), 2);
        for (got, of) in drawn.iter().zip([h, s]) {
            let want = Rect::from_min_max(of.min - vec2(4.0, 3.0), of.max + vec2(40.0, 5.0));
            assert!((got.min - want.min).length() <= 1.0 && (got.max - want.max).length() <= 1.0, "{got:?} for {want:?}");
        }
        let (beside, at) = run(&of(""));
        assert_eq!(at, (h, s), "the words stay where they are");
        assert!(beside.iter().all(|r| r.left() > h.right()), "beside them, as before: {beside:?}");
    }

    #[test]
    fn the_marker_reaches_past_the_open_button() {
        let json = r#"{"format":1,"author":"A","selected_marker":{"file":"m.png","insets":[10,0,10,0],"text":[8,0,6,0]},
            "icons":{"game":{"file":"i.png","selected":{"file":"m.png"}}}}"#;
        let pictures = [("m.png", skins::framed(30, 12, 0, 200)), ("i.png", skins::framed(20, 20, 0, 200))];
        let (s, ctx) = skins::load(skins::styles(&[("s", json, &pictures)]), "s");
        let tab = Rect::from_min_max(pos2(20.0, 8.0), pos2(200.0, 52.0));
        skin::set(s.worn());
        let out = ctx.run_ui(egui::RawInput::default(), |ui| {
            // As in the side bar: what scrolls is clipped at the buttons' sides, and here below them.
            ui.set_clip_rect(Rect::from_min_max(pos2(20.0, 0.0), pos2(200.0, 40.0)));
            marker(ui, tab, 1.0);
        });
        skin::set(None);
        let drawn: Vec<_> = out.shapes.iter().filter(|c| matches!(c.shape, Shape::Mesh(_))).map(|c| (c.shape.visual_bounding_rect(), c.clip_rect)).collect();
        out.drop_without_applying_deltas();
        let at = Rect::from_min_max(pos2(12.0, 24.0), pos2(206.0, 36.0));
        assert_eq!(drawn, [(at, Rect::from_min_max(pos2(12.0, 0.0), pos2(206.0, 40.0)))], "seen at both sides, still scrolled away below");
        let (other, ctx) = page_style();
        assert!(meshes(&frame(&ctx, Some(other), |ui| marker(ui, tab, 1.0))).is_empty(), "a style without one");
        // The open page's button has the picture made for it.
        let (_, ctx) = page_style();
        let wide = |open: bool| meshes(&frame(&ctx, s.worn(), |ui| {
            assert_eq!(icon_room(ui, "game", open), Some(if open { 30.0 } else { 20.0 } + ICON_EDGE));
            icon(ui, "game", tab, Motion { on: f32::from(u8::from(open)), ..Motion::default() });
        }))[0].width();
        assert_eq!((wide(false), wide(true)), (20.0, 30.0));
    }

    #[test]
    fn an_icon_stands_at_the_right_of_its_button() {
        let (worn, ctx) = page_style();
        let tab = Rect::from_min_max(pos2(12.0, 5.0), pos2(198.0, 47.0));
        let draw = |key: &'static str| meshes(&frame(&ctx, Some(worn.clone()), |ui| {
            // 26 wide, and as far from the button's end as it stands.
            assert_eq!(icon_room(ui, key, false), (key == "mods").then_some(26.0 + ICON_EDGE));
            icon(ui, key, tab, Motion::default());
        }));
        let [one] = draw("mods")[..] else { panic!("one icon") };
        assert_eq!((one.size(), one.center().y), (vec2(26.0, 22.0), 26.0));
        assert!(one.right() < tab.right() - 8.0 && one.right() > tab.right() - 20.0, "{one:?}");
        assert!(draw("home").is_empty());
    }

    /// [`theme::text_line`] brings the frame with it, so that a box that is added later has it too.
    #[test]
    fn a_text_box_has_the_frame_on_a_page_and_none_in_a_dialog() {
        let (worn, ctx) = page_style();
        let boxes = |worn: Option<Rc<skin::Worn>>, dialog: bool| meshes(&frame(&ctx, worn, |ui| {
            let mut text = String::new();
            if dialog {
                egui::Window::new("d").show(ui.ctx(), |ui| ui.add(theme::text_line(&mut text)));
            } else {
                ui.add(theme::text_line(&mut text));
            }
        })).len();
        assert_eq!((boxes(Some(worn.clone()), false), boxes(Some(worn), true), boxes(None, false)), (1, 0, 0));
    }

    #[test]
    fn a_warning_stands_on_its_plate_and_reads() {
        let (worn, ctx) = page_style();
        for t in THEMES {
            theme::set_palette(t.palette);
            let at = std::cell::Cell::new(Rect::NOTHING);
            let shapes = frame(&ctx, Some(worn.clone()), |ui| at.set(warning(ui, "not there").rect));
            let plate = meshes(&shapes);
            assert_eq!(plate.len(), 1, "{shapes:?}");
            assert!(plate[0].width() < at.get().width() + 100.0, "no wider than its words need: {:?} on {:?}", at.get(), plate[0]);
            assert!(plate[0].shrink(8.0).contains_rect(at.get()), "{:?} on {:?}", at.get(), plate[0]);
            let (ink, alpha) = inks(worn.art("warning_plate").unwrap(), t.palette.card, t.palette.bad, t.palette.text);
            let text = shapes.iter().find_map(|s| if let Shape::Text(t) = s { Some(t.galley.job.sections[0].format.color) } else { None });
            assert_eq!(text, Some(ink), "{} {alpha}", t.id);
        }
    }

    #[test]
    fn the_buttons_fit_a_narrow_window() {
        // Continue, Play Co-Op, Main menu and the save's picture.
        let all = 4.8 + 3.3 + 3.3 + 1.7;
        assert_eq!(button_height(60.0, 1200.0, all), 60.0);
        let narrow = button_height(60.0, 660.0, all);
        assert!(narrow * all <= 660.0 && narrow > 48.0, "{narrow}");
        assert_eq!(button_height(60.0, 100.0, all), BUTTON_MIN);
        assert_eq!(button_height(30.0, 1200.0, all), 30.0);
    }

    // --- Riveted Metal, on its own pictures ---------------------------------------------------

    /// The colours of a theme a player makes from a background and an accent, on top of `base`.
    fn made(base: &'static str, bg: u32, accent: u32) -> theme::Palette {
        let rgb = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        let mut t = crate::custom_theme::Custom::new("made", base, theme::builtin(base).palette);
        (t.background, t.accent) = (rgb(bg), rgb(accent));
        t.simple_palette().0
    }

    /// The built-in themes, and a dark and a light one as a player makes them from two colours.
    fn palettes() -> Vec<(String, theme::Palette)> {
        let mut all: Vec<_> = THEMES.iter().map(|t| (t.id.to_string(), t.palette)).collect();
        all.extend([("night blue".to_string(), made("classic", 0x0B1730, 0x58B4FF)), ("parchment".to_string(), made("mojave", 0xEFE6CF, 0x8A3B12))]);
        all
    }

    fn built_in(id: &str) -> Rc<skin::Worn> {
        skins::load(skin::STYLES, id).0.worn().unwrap_or_else(|| panic!("{id} loads"))
    }

    /// Every colour the file `style` has for `key` (and for its `state`) holds where words stand, read
    /// afresh from the file: `text` is left, top, right and bottom in its pixels.
    fn colours(style: &skin::BuiltIn, key: &str, state: Option<&str>, text: Insets) -> std::collections::BTreeSet<[u8; 4]> {
        let json: serde_json::Value = serde_json::from_str(style.json).unwrap();
        let part = state.map_or(&json[key], |s| &json[key][s]);
        let file = part["file"].as_str().unwrap_or_else(|| panic!("{key} {state:?} has no picture"));
        let bytes = style.pictures.iter().find(|(n, _)| *n == file).unwrap().1;
        let img = image::load_from_memory(bytes).unwrap().to_rgba8();
        let (w, h) = img.dimensions();
        img.enumerate_pixels().filter(|(x, y, _)| *x >= text.left && *y >= text.top && *x < w - text.right && *y < h - text.bottom).map(|(_, _, c)| c.0).collect()
    }

    /// The least contrast of `ink` on those colours, drawn at `strength` (out of 255) over `under`,
    /// with a backing of `plate` as solid as `alpha`.
    fn least(colours: &std::collections::BTreeSet<[u8; 4]>, strength: u32, under: Color32, plate: Color32, alpha: u8, ink: Color32) -> f32 {
        let of = |v: u8| (v as u32 * strength / 255).min(255) as u8;
        colours
            .iter()
            .map(|c| {
                let seen = under.blend(Color32::from_rgba_unmultiplied(of(c[0]), of(c[1]), of(c[2]), c[3]));
                theme::contrast(ink, if alpha == 0 { seen } else { over(seen, plate, alpha) })
            })
            .fold(f32::MAX, f32::min)
    }

    /// The words that stand on the bars, the message frame, the warning plate and the countdown's
    /// ground of `w`: the part, the fill behind them and the two colours they choose from.
    fn bare_words(w: &skin::Worn, p: &theme::Palette) -> Vec<(&'static str, Color32, Color32, Color32)> {
        let bottom = if w.art("bottom_bar_strip").is_some() { "bottom_bar_strip" } else { "bottom_bar" };
        let mut all = vec![
            ("top_bar", p.panel, p.accent_text, p.text),
            ("top_bar", p.panel, p.weak, p.text),
            (bottom, p.panel, p.weak, p.text),
            (bottom, p.panel, p.accent_text, p.text),
            (bottom, p.panel, p.good, p.good),
            (bottom, p.panel, p.bad, p.bad),
            ("message_frame", p.panel, p.good, p.good),
            ("message_frame", p.panel, p.bad, p.bad),
            ("warning_plate", p.card, p.bad, p.text),
        ];
        if w.art("top_bar_readout").is_some() {
            all.extend([("top_bar_readout", p.selected, p.weak, p.text), ("top_bar_readout", p.selected, p.accent_text, p.text)]);
        }
        all
    }

    type Pair = (Color32, Color32);

    /// The labels of the three kinds of button: the kind, its place in `Worn::looks`, whether it is
    /// on, and the plates and inks it chooses from.
    fn labels(p: &theme::Palette) -> Vec<(&'static str, usize, bool, [Pair; 2])> {
        let (plain, chosen) = ((p.button, p.text), (p.selection, p.text));
        vec![
            ("main_button", 0, false, [(p.gold, p.on_gold), plain]),
            ("button", 1, false, [plain, plain]),
            ("button", 1, true, [chosen, chosen]),
            ("page_button", 2, false, [plain, plain]),
            ("page_button", 2, true, [(p.selected, p.gold), (p.selected, p.text)]),
        ]
    }

    #[test]
    fn the_page_stays_as_far_from_each_side_of_its_frame() {
        let json = r#"{"format":1,"author":"A","content_frame":{"file":"c.png","insets":[20,26,34,28]},"metrics":{"content_margin":24}}"#;
        let (s, ctx) = skins::load(skins::styles(&[("s", json, &[("c.png", skins::framed(100, 100, 20, 20))])]), "s");
        let got = Cell::new(egui::Margin::ZERO);
        // The picture's frame is thicker at the right and at the bottom.
        frame(&ctx, s.worn(), |ui| got.set(content_margin(ui)));
        assert_eq!(got.get(), egui::Margin { left: 24, top: 24, right: 38, bottom: 26 });
        frame(&ctx, None, |ui| got.set(content_margin(ui)));
        assert_eq!(got.get(), egui::Margin::symmetric(16, 8));
        // Larger corners cut from the picture do not make its frame any thicker.
        let wide = r#"{"format":1,"author":"A","content_frame":{"file":"c.png","insets":[40,40,48,48],"text":[20,26,34,28]},"metrics":{"content_margin":24}}"#;
        let (w, ctx2) = skins::load(skins::styles(&[("s", wide, &[("c.png", skins::framed(100, 100, 20, 20))])]), "s");
        frame(&ctx2, w.worn(), |ui| got.set(content_margin(ui)));
        assert_eq!(got.get(), egui::Margin { left: 24, top: 24, right: 38, bottom: 26 });

        // A page longer than the window ends over the frame's lower edge, not on it.
        let ends = Cell::new((Rect::NOTHING, Rect::NOTHING, 0.0));
        let clip = |ui: &mut Ui| {
            let before = ui.clip_rect();
            above_frame(ui);
            ends.set((before, ui.clip_rect(), ui.max_rect().bottom()));
        };
        let bottom = |dressed: bool| {
            skin::set(if dressed { s.worn() } else { None });
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 560.0))), ..Default::default() };
            let out = ctx.run_ui(raw, |ui| {
                let margin = content_margin(ui);
                egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(margin)).show(ui, |ui| clip(ui));
            });
            out.drop_without_applying_deltas();
            skin::set(None);
            ends.get()
        };
        let (before, after, content) = bottom(true);
        assert_eq!(after.bottom(), content + 8.0);
        assert_eq!((after.min, after.right()), (before.min, before.right()), "the scroll bar stands in the right margin");
        let (before, after, _) = bottom(false);
        assert_eq!(before, after);

        // The page's scroll bar goes into that room, not over what the page shows.
        let bar = Cell::new(f32::NAN);
        let scroll = |ui: &mut Ui| {
            scroll_beside(ui);
            bar.set(ui.spacing().scroll.bar_outer_margin);
        };
        frame(&ctx, s.worn(), scroll);
        assert!(bar.get() <= -6.0 && bar.get() >= -14.0, "{}", bar.get());
        frame(&ctx, None, scroll);
        assert_eq!(bar.get(), egui::Style::default().spacing.scroll.bar_outer_margin);
    }

    #[test]
    fn a_light_pages_edges_darken_under_its_frame() {
        use crate::blend::tests::light_themes;
        let page = |id: &str, p: &theme::Palette| {
            let (s, ctx) = skins::load_in(skin::STYLES, id, p);
            skin::set(s.worn());
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default() };
            let out = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| page_edges(ui));
            });
            skin::set(None);
            let shapes: Vec<_> = out.shapes.iter().map(|c| c.shape.clone()).filter(seen).collect();
            out.drop_without_applying_deltas();
            shapes.into_iter().map(|s| if let Shape::Mesh(m) = s { m } else { panic!("{s:?}") }).collect::<Vec<_>>()
        };
        assert!(page("riveted", &theme::builtin("phosphor").palette).is_empty(), "a dark page has none");
        for style in skin::STYLES {
            let [mesh] = &page(style.id, &light_themes()[0].1)[..] else { panic!("one shade") };
            assert!(mesh.is_valid() && mesh.vertices.iter().all(|v| v.pos.is_finite()));
            let bounds = mesh.calc_bounds();
            assert_eq!((bounds.min, bounds.size()), (egui::Pos2::ZERO, vec2(1000.0, 700.0)), "all of the page");
            // Along a line across, it only gets lighter up to the middle and darker again: no step at a corner.
            let row: Vec<u8> = mesh.vertices.iter().filter(|v| v.pos.y == mesh.vertices[mesh.vertices.len() / 2].pos.y).map(|v| v.color.a()).collect();
            let lightest = row.iter().position(|a| a == row.iter().min().unwrap()).unwrap();
            assert!(row[..lightest].windows(2).all(|w| w[0] >= w[1]) && row[lightest..].windows(2).all(|w| w[0] <= w[1]), "{}: {row:?}", style.id);
            assert!(row[0] > row[lightest] + 30, "{}: {row:?}", style.id);
        }
    }

    /// How much of its picture's colour and of its opacity `mesh` lays at `at`: 1 where it lies once.
    fn laid_at(mesh: &egui::Mesh, at: egui::Pos2) -> [f32; 2] {
        let mut sum = [0.0; 2];
        for q in mesh.vertices.as_chunks::<4>().0 {
            let r = Rect::from_min_max(q[0].pos, q[3].pos);
            if !(r.left() <= at.x && at.x < r.right() && r.top() <= at.y && at.y < r.bottom()) {
                continue;
            }
            let (x, y) = ((at.x - r.left()) / r.width(), (at.y - r.top()) / r.height());
            for (v, part) in q.iter().zip([(1.0 - x) * (1.0 - y), x * (1.0 - y), (1.0 - x) * y, x * y]) {
                sum[0] += f32::from(v.color.r()) / 255.0 * part;
                sum[1] += f32::from(v.color.a()) / 255.0 * part;
            }
        }
        sum
    }

    #[test]
    fn a_frames_shadow_lies_once_on_a_light_page() {
        let (s, ctx) = skins::load_in(skin::STYLES, "riveted", &crate::blend::tests::light_themes()[0].1);
        let (worn, bounds) = (s.worn().unwrap(), Rect::from_min_size(egui::pos2(7.0, 9.0), vec2(1000.0, 700.0)));
        let shapes = frame(&ctx, s.worn(), |ui| part(ui, worn.art("content_frame").unwrap(), bounds));
        let [Shape::Mesh(mesh)] = &shapes[..] else { panic!("one mesh: {shapes:?}") };
        // All along the shadow inside the lower edge and the right one, past where the repeats are cut.
        let across = (0..bounds.width() as u32).map(|x| egui::pos2(bounds.left() + x as f32 + 0.5, bounds.bottom() - 40.5));
        let down = (0..bounds.height() as u32).map(|y| egui::pos2(bounds.right() - 40.5, bounds.top() + y as f32 + 0.5));
        for at in across.chain(down) {
            let [colour, opacity] = laid_at(mesh, at);
            assert!((colour - 1.0).abs() < 0.01 && (opacity - 1.0).abs() < 0.01, "{at:?} of {bounds:?}: {colour} of the colour, {opacity} of the opacity");
        }
        assert!(mesh.vertices.iter().any(|v| v.color.a() == 0 && v.color.r() == 255), "a repeat is cut in this window");
    }

    #[test]
    fn riveted_is_there() {
        let s = skin::STYLES.iter().find(|s| s.id == "riveted").expect("Riveted Metal is in the list");
        assert_eq!((s.name, s.made_for, s.author().as_deref()), ("Riveted Metal", "mojave", Some("Certified Unlucky")));
        let w = built_in("riveted");
        for key in ["top_bar", "side_bar", "bottom_bar", "message_frame", "content_frame", "card_frame", "text_box_frame", "heading_ornament", "warning_plate"] {
            assert!(w.art(key).is_some(), "{key}");
        }
        for key in crate::skin_geometry::ICON_KEYS {
            assert!(w.icon(key, false).is_some(), "the icon {key}");
        }
        assert!(w.looks.iter().all(|l| l.is_some()));
        assert!(w.looks[2].unwrap().selected.is_some(), "the open page has a picture of its own");
        assert_eq!((w.metrics.top_bar_height, w.metrics.bottom_bar_height), (64.0, 56.0));
    }

    #[test]
    fn atomic_is_there() {
        let s = skin::STYLES.iter().find(|s| s.id == "atomic").expect("Atomic Radio is in the list");
        assert_eq!((s.name, s.made_for, s.author().as_deref()), ("Atomic Radio", "mojave", Some("Certified Unlucky")));
        let w = built_in("atomic");
        for key in [
            "top_bar", "top_bar_centre", "top_bar_readout", "title_ornament", "side_bar", "selected_marker", "bottom_bar", "bottom_bar_strip",
            "message_frame", "content_frame", "content_decoration", "card_frame", "text_box_frame", "heading_ornament", "warning_plate",
        ] {
            assert!(w.art(key).is_some(), "{key}");
        }
        for key in crate::skin_geometry::ICON_KEYS {
            assert!(w.icon(key, false).is_some(), "the icon {key}");
        }
        assert_ne!(w.icon("game", true).unwrap().texture.id(), w.icon("game", false).unwrap().texture.id(), "the open page's icon is gold");
        assert!(w.looks.iter().all(|l| l.is_some()));
        assert!(w.looks[2].unwrap().selected.is_some(), "the open page has a picture of its own");
        assert!(w.play_mark, "Play keeps its triangle");
        for key in ["heading_ornament", "title_ornament"] {
            assert_eq!(w.art(key).unwrap().cut.insets, Insets::ZERO, "{key}: speed lines keep their length");
        }
        // Words end before the cream part of either bar, which is no ground for them.
        for key in ["top_bar", "bottom_bar_strip"] {
            let art = w.art(key).unwrap();
            assert!(art.cut.text.right >= art.cut.insets.right, "{key}");
        }
    }

    #[test]
    fn dusk_is_there() {
        let s = skin::STYLES.iter().find(|s| s.id == "dusk").expect("Desert Dusk is in the list");
        assert_eq!((s.name, s.made_for, s.author().as_deref()), ("Desert Dusk", "mojave", Some("Certified Unlucky")));
        let w = built_in("dusk");
        for key in [
            "top_bar", "top_bar_centre", "top_bar_readout", "side_bar", "selected_marker", "bottom_bar", "bottom_bar_strip", "message_frame",
            "content_frame", "page_scene", "card_frame", "text_box_frame", "heading_ornament", "section_ornament", "warning_plate",
        ] {
            assert!(w.art(key).is_some(), "{key}");
        }
        for key in crate::skin_geometry::ICON_KEYS {
            assert!(w.icon(key, false).is_some(), "the icon {key}");
        }
        assert_ne!(w.icon("game", true).unwrap().texture.id(), w.icon("game", false).unwrap().texture.id(), "the open page's icon is lit");
        assert!(w.looks.iter().all(|l| l.is_some()));
        assert!(w.looks[2].unwrap().selected.is_some(), "the open page has a picture of its own");
        assert!(w.play_mark, "Play keeps its triangle");
        for key in ["heading_ornament", "section_ornament"] {
            assert!(w.art(key).unwrap().around, "{key}: the neon goes round its words");
        }
        // Words end before the plate of "Open folder" and before the strip's end.
        for key in ["top_bar", "bottom_bar_strip"] {
            assert!(w.art(key).unwrap().cut.text.right > 0, "{key}");
        }
    }

    #[test]
    fn roman_is_there() {
        let s = skin::STYLES.iter().find(|s| s.id == "roman").expect("Roman Crimson is in the list");
        assert_eq!((s.name, s.made_for, s.author().as_deref()), ("Roman Crimson", "mojave", Some("Certified Unlucky")));
        let w = built_in("roman");
        for key in [
            "top_bar", "top_bar_readout", "side_bar", "selected_marker", "bottom_bar", "message_frame", "content_frame", "page_scene",
            "card_frame", "text_box_frame", "heading_ornament", "section_ornament", "warning_plate",
        ] {
            assert!(w.art(key).is_some(), "{key}");
        }
        for key in crate::skin_geometry::ICON_KEYS {
            assert!(w.icon(key, false).is_some(), "the icon {key}");
        }
        assert_ne!(w.icon("game", true).unwrap().texture.id(), w.icon("game", false).unwrap().texture.id(), "the open page's icon is lit");
        assert!(w.looks.iter().all(|l| l.is_some()));
        assert!(w.looks[2].unwrap().selected.is_some(), "the open page has a picture of its own");
        assert!(w.play_mark, "Play keeps its triangle");
        // A row of keys that repeats would lie over itself where its last one is cut.
        assert_eq!(w.art("section_ornament").unwrap().cut.edge, EdgeMode::Stretch, "the Greek key keeps its length");
        // Words end before the winged wreath, which is no ground for them.
        assert!(w.art("top_bar").unwrap().cut.text.right > w.art("top_bar").unwrap().cut.insets.right);
    }

    /// Over a light theme the style has to look good, not only readable: no pale boxes behind its words
    /// (the style's own words stand on its dark parts), the desert by day behind the page, and cards that
    /// let it through.
    #[test]
    fn dusk_is_at_home_in_light_themes() {
        use crate::button_look::{backing as plate_of, suited, State};
        let w = built_in("dusk");
        theme::set_palette(theme::builtin("mojave").palette);
        let night = ["page_scene", "heading_ornament", "section_ornament"].map(|key| w.art(key).unwrap().texture.id());
        let mut hidden = Vec::new();
        for (name, p) in [("parchment", parchment()), ("white", made("mojave", 0xFFFFFF, 0x9A4A10)), ("blue-white", made("classic", 0xE6EEF8, 0x1F5FA8))] {
            assert!(theme::dark_text(&p), "{name}");
            theme::set_palette(p);
            let pale = |plate: Color32, alpha: u8| alpha > 0 && theme::luminance(plate) > 0.2;
            for (key, fill, wish, other) in bare_words(&w, &p) {
                let (_, plate, alpha) = stand(w.art(key).unwrap(), fill, [wish], other);
                if pale(plate, alpha) {
                    hidden.push(format!("{name}: {key} {wish:?}: {alpha}"));
                }
            }
            for (key, i, on, pairs) in labels(&p) {
                let look = w.looks[i].unwrap();
                for state in if on { vec![State::Selected] } else { vec![State::Normal, State::Hover, State::Pressed] } {
                    let worn = pairs.map(|pair| suited(&look, state, pair)).map(|(plate, ink)| (plate_of(&look, state, plate, ink), plate));
                    let (alpha, plate) = worn.into_iter().min_by_key(|(alpha, _)| *alpha).unwrap();
                    // Play is a pale button itself.
                    if key != "main_button" && pale(plate, alpha) {
                        hidden.push(format!("{name}: {key} {state:?}: {alpha}"));
                    }
                }
            }
            for (key, night) in ["page_scene", "heading_ornament", "section_ornament"].into_iter().zip(night) {
                assert_ne!(w.art(key).unwrap().texture.id(), night, "{name}: {key} has a picture for light themes");
            }
            let scene = w.art("page_scene").unwrap();
            let (strength, card) = (scene_strength(scene, &p), card_strength(scene, &p));
            assert!(strength >= 150, "{name}: the desert is well seen: {strength}");
            assert!(card < 255, "{name}: a card lets it through");
        }
        assert!(hidden.is_empty(), "pale boxes on the art: {hidden:#?}");
    }

    /// Where a corner of a picture meets the piece that repeats beside it, the next line of pixels has
    /// to go on from the last one, or a step shows there. A bar repeats one way only.
    #[test]
    fn repeats_go_on_from_their_corners() {
        let mut steps = Vec::new();
        for style in skin::STYLES {
            let w = built_in(style.id);
            for (key, sideways, down) in [("top_bar", true, false), ("top_bar_readout", true, false), ("side_bar", false, true), ("bottom_bar", true, false), ("bottom_bar_strip", true, false), ("content_frame", true, true)] {
                let Some(art) = w.art(key).filter(|a| a.cut.edge != EdgeMode::Stretch) else { continue };
                let bytes = style.pictures.iter().find(|(n, _)| *n == format!("{key}.webp")).unwrap().1;
                let pic = crate::theme_picture::decode(bytes, 3840).unwrap();
                // The colour as it shows on black: the glass inside the frame is clear.
                let at = |x: u32, y: u32| {
                    let i = ((y * pic.width + x) * 4) as usize;
                    [0, 1, 2].map(|c| f32::from(pic.rgba[i + c]) * f32::from(pic.rgba[i + 3]) / 255.0)
                };
                let (wide, high, i, t) = (pic.width, pic.height, art.cut.insets, art.cut.text);
                // Over the frame's own thickness, where the picture says it.
                let (l, r) = (i.left.min(t.left), i.right.min(t.right));
                let (o, u) = (i.top.min(t.top), i.bottom.min(t.bottom));
                let mut check = |side: &str, step: f32| {
                    if step > 4.0 {
                        steps.push(format!("{} {key}, {side}: {step:.1}", style.id));
                    }
                };
                for (end, x) in [("left", i.left), ("right", wide - i.right)].into_iter().filter(|_| sideways) {
                    for (edge, rows) in [("top", 0..o), ("bottom", high - u..high)] {
                        check(&format!("{edge} edge, {end} end"), mean(rows.map(|y| apart(at(x - 1, y), at(x, y)))));
                    }
                }
                for (end, y) in [("upper", i.top), ("lower", high - i.bottom)].into_iter().filter(|_| down) {
                    for (edge, columns) in [("left", 0..l), ("right", wide - r..wide)] {
                        check(&format!("{edge} edge, {end} end"), mean(columns.map(|x| apart(at(x, y - 1), at(x, y)))));
                    }
                }
            }
        }
        assert!(steps.is_empty(), "steps beside the corners: {steps:#?}");
    }

    fn mean(v: impl Iterator<Item = f32>) -> f32 {
        let (n, sum) = v.fold((0.0, 0.0), |(n, s), x| (n + 1.0, s + x));
        sum / n
    }

    fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
        a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / 3.0
    }

    #[test]
    fn every_style_reads_in_every_theme() {
        use crate::button_look::{backing as plate_of, suited, State, HOVER_LIGHT, PRESSED_GREY};
        for style in skin::STYLES {
            let w = built_in(style.id);
            for (name, p) in palettes() {
                theme::set_palette(p);
                for (key, fill, wish, other) in bare_words(&w, &p) {
                    let art = w.art(key).unwrap();
                    let ([ink], plate, alpha) = stand(art, fill, [wish], other);
                    let c = least(&colours(style, key, None, art.cut.text), 255, fill, plate, alpha, ink);
                    assert!(c >= TEXT_RATIO, "{}, {name}: {ink:?} on {key} with a backing of {alpha}: {c}", style.id);
                }
                for (key, i, on, pairs) in labels(&p) {
                    let look = w.looks[i].unwrap();
                    let rest = if on { State::Selected } else { State::Normal };
                    // As `theme::label_on` picks.
                    let [a, b] = pairs;
                    let (plate, ink) = suited(&look, rest, if plate_of(&look, rest, b.0, b.1) < plate_of(&look, rest, a.0, a.1) { b } else { a });
                    let own = on && look.selected.is_some();
                    let pic = if own { look.selected.unwrap() } else { look.normal };
                    let slice = pic.slice.unwrap();
                    let seen = colours(style, key, Some(if own { "selected" } else { "normal" }), slice.text);
                    let states: &[(State, u32)] = match (on, own) {
                        (true, true) => &[(State::Selected, 255)],
                        (true, false) => &[(State::Selected, PRESSED_GREY as u32)],
                        _ => &[(State::Normal, 255), (State::Hover, 255 + HOVER_LIGHT as u32), (State::Pressed, PRESSED_GREY as u32)],
                    };
                    for &(state, strength) in states {
                        let alpha = plate_of(&look, state, plate, ink);
                        for under in [p.bg, p.panel] {
                            let c = least(&seen, strength, under, plate, alpha, ink);
                            assert!(c >= TEXT_RATIO, "{}, {name}: {ink:?} on {key}, {state:?}, with a plate of {alpha}: {c}", style.id);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_style_stays_visible_in_mojave() {
        use crate::button_look::{backing as plate_of, State};
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        let mut hidden = Vec::new();
        for style in skin::STYLES {
            let w = built_in(style.id);
            for (key, fill, wish, other) in bare_words(&w, &p) {
                let ([ink], _, alpha) = stand(w.art(key).unwrap(), fill, [wish], other);
                // A red message stands on the bar itself only where the window has no room for the message
                // frame. Red on metal needs more than this, and it stays red.
                let unframed = key.starts_with("bottom_bar") && wish == p.bad;
                if alpha > 110 && !unframed {
                    hidden.push(format!("{} {key} {ink:?}: {alpha}", style.id));
                }
            }
            for (key, i, on, pairs) in labels(&p) {
                let look = w.looks[i].unwrap();
                for state in if on { vec![State::Selected] } else { vec![State::Normal, State::Hover, State::Pressed] } {
                    let alpha = pairs.iter().map(|(plate, ink)| plate_of(&look, state, *plate, *ink)).min().unwrap();
                    if alpha > 110 {
                        hidden.push(format!("{} {key} {state:?}: {alpha}", style.id));
                    }
                }
            }
        }
        assert!(hidden.is_empty(), "too much of the art is covered: {hidden:#?}");
    }

    /// The words of the window over the pixels as each theme has them, in the colours each theme gets.
    #[test]
    fn every_blended_style_reads_in_every_theme() {
        use crate::blend::tests::{dark_themes, light_themes};
        std::thread::scope(|threads| {
            for style in skin::STYLES {
                threads.spawn(move || {
                    for (name, p) in dark_themes().into_iter().chain(light_themes()).chain(THEMES.iter().map(|t| (t.id, t.palette)).filter(|(_, p)| theme::dark_text(p))) {
                        let w = skins::load_in(skin::STYLES, style.id, &p).0.worn().unwrap();
                        let q = w.colours.unwrap_or_else(|| panic!("{} blends", style.id));
                        theme::set_palette(q);
                        blended_words_read(style, name, &w, &q, &skins::painted(style, &p));
                    }
                });
            }
        });
    }

    fn blended_words_read(style: &skin::BuiltIn, name: &str, w: &skin::Worn, p: &theme::Palette, pictures: &std::collections::BTreeMap<String, crate::theme_picture::Decoded>) {
        use crate::button_look::{backing as plate_of, suited, State, HOVER_LIGHT, PRESSED_GREY};
        let light = theme::dark_text(p);
        let json: serde_json::Value = serde_json::from_str(style.json).unwrap();
        let seen = |part: &serde_json::Value, text: Insets| {
            let d = &pictures[part["file"].as_str().unwrap()];
            let row = d.width as usize * 4;
            let (left, right) = (text.left as usize * 4, row - text.right as usize * 4);
            let rows = d.rgba.chunks_exact(row).take((d.height - text.bottom) as usize).skip(text.top as usize);
            rows.flat_map(|r| r[left..right].as_chunks::<4>().0).copied().collect::<std::collections::BTreeSet<_>>()
        };
        // As `least`, over pixels that are multiplied by their alpha already.
        let worst = |colours: &std::collections::BTreeSet<[u8; 4]>, strength: u32, under: Color32, plate: Color32, alpha: u8, ink: Color32| {
            let of = |v: u8| (v as u32 * strength / 255).min(255) as u8;
            let shown = colours.iter().map(|c| under.blend(Color32::from_rgba_premultiplied(of(c[0]), of(c[1]), of(c[2]), c[3])));
            shown.map(|s| theme::contrast(ink, if alpha == 0 { s } else { over(s, plate, alpha) })).fold(f32::MAX, f32::min)
        };
        for (key, fill, wish, other) in bare_words(w, p) {
            let art = w.art(key).unwrap();
            let ([ink], plate, alpha) = stand(art, fill, [wish], other);
            let c = worst(&seen(&json[key], art.cut.text), 255, fill, plate, alpha, ink);
            assert!(c >= TEXT_RATIO, "{}, {name}: {ink:?} on {key} with a backing of {alpha}: {c}", style.id);
            assert!(!(light && alpha > 0 && theme::luminance(plate) > 0.2), "{}, {name}: a pale box of {alpha} on {key}", style.id);
        }
        for (key, i, on, pairs) in labels(p) {
            let look = w.looks[i].unwrap();
            let rest = if on { State::Selected } else { State::Normal };
            let [a, b] = pairs;
            let (plate, ink) = suited(&look, rest, if plate_of(&look, rest, b.0, b.1) < plate_of(&look, rest, a.0, a.1) { b } else { a });
            let own = on && look.selected.is_some();
            let pic = if own { look.selected.unwrap() } else { look.normal };
            let colours = seen(&json[key][if own { "selected" } else { "normal" }], pic.slice.unwrap().text);
            let states: &[(State, u32)] = match (on, own) {
                (true, true) => &[(State::Selected, 255)],
                (true, false) => &[(State::Selected, PRESSED_GREY as u32)],
                _ => &[(State::Normal, 255), (State::Hover, 255 + HOVER_LIGHT as u32), (State::Pressed, PRESSED_GREY as u32)],
            };
            for &(state, strength) in states {
                let alpha = plate_of(&look, state, plate, ink);
                for under in [p.bg, p.panel] {
                    let c = worst(&colours, strength, under, plate, alpha, ink);
                    assert!(c >= TEXT_RATIO, "{}, {name}: {ink:?} on {key}, {state:?}, with a plate of {alpha}: {c}", style.id);
                }
            }
        }
    }

    #[test]
    fn anim_overlay_and_frames_paint_and_bench_at_1180x760() {
        let base = crate::skin::tests::framed(120, 48, 0, 20);
        let glow = crate::skin::tests::framed(120, 48, 0, 240);
        let json = r#"{"format":1,"author":"A",
            "top_bar_centre":{"file":"base.png","keep":true,"anim":{"kind":"overlay","file":"glow.png","mode":"pulse","hz":1.0,"min_alpha":0.0,"max_alpha":1.0}},
            "bottom_bar_strip":{"file":"base.png","keep":true,"anim":{"kind":"frames","files":["base.png","glow.png"],"hz":1.0}}}"#;
        let s = crate::skin::tests::styles(&[("anim", json, &[("base.png", base), ("glow.png", glow)])]);
        let (loaded, ctx) = skins::load(s, "anim");
        let worn = loaded.worn().expect("anim style loads");
        let ov_art = worn.art("top_bar_centre").unwrap().clone();
        let fr_art = worn.art("bottom_bar_strip").unwrap().clone();

        let run_frame = |t: Option<f32>| {
            crate::skin_anim::set_frame_time(t);
            let mut shapes = Vec::new();
            let out = ctx.run_ui(
                egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180.0, 760.0))), focused: true, ..Default::default() },
                |ui| {
                    part(ui, &ov_art, Rect::from_min_size(egui::pos2(360.0, 8.0), egui::vec2(460.0, 48.0)));
                    part(ui, &fr_art, Rect::from_min_size(egui::pos2(16.0, 700.0), egui::vec2(600.0, 44.0)));
                },
            );
            for c in &out.shapes {
                shapes.push(c.shape.clone());
            }
            out.drop_without_applying_deltas();
            crate::skin_anim::set_frame_time(None);
            shapes
        };

        // Static (`None`): 2 meshes (one base each).
        assert_eq!(run_frame(None).len(), 2);
        // Active pulse at t=0.5 (peak alpha): overlay emits Vec([base, glow]) -> 2 shapes + 1 frame shape.
        let peak = run_frame(Some(0.5));
        assert!(peak.iter().any(|s| matches!(s, egui::Shape::Vec(v) if v.len() == 2)), "expected overlay Vec at t=0.5");

        // Headless tessellation timing across 100 frames at 1180x760.
        let mut samples_ms = Vec::with_capacity(100);
        for i in 0..100 {
            let start = std::time::Instant::now();
            let _ = run_frame(Some(i as f32 * 0.05));
            samples_ms.push(start.elapsed().as_secs_f32() * 1000.0);
        }
        samples_ms.sort_by(|a, b| a.total_cmp(b));
        let p95 = samples_ms[94];
        println!("phase6a headless 1180x760 anim frame time: p50={:.3} ms, p95={:.3} ms, max={:.3} ms", samples_ms[50], p95, samples_ms[99]);
        assert!(p95 < 16.0, "expected p95 < 16 ms at 1180x760, got {p95:.3} ms");
    }
}
