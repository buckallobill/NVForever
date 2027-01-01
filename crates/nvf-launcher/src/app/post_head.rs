//! The head of a news post on the Home page: its title, and the date and author at the right.

use super::*;
use eframe::egui::{Label, Rect, TextStyle, TextWrapMode, WidgetText};

/// Draws the head line and returns where the title and the date stand. A title too long for
/// the room left of the date wraps (#11213); the date and author take at most half the line
/// and are cut off past it.
pub(super) fn post_head(ui: &mut egui::Ui, title: &str, by: &str) -> [Rect; 2] {
    let full = ui.available_width();
    let gap = 2.0 * ui.spacing().item_spacing.x;
    let by = WidgetText::from(RichText::new(by).small().color(theme::p().weak)).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        (full / 2.0 - gap).max(0.0),
        TextStyle::Body,
    );
    let title = WidgetText::from(RichText::new(title).font(crate::fonts::title(24.0)).color(theme::p().accent_text)).into_galley(
        ui,
        Some(TextWrapMode::Wrap),
        (full - by.size().x - gap).max(0.0),
        TextStyle::Body,
    );
    // The date stands beside the title's first line.
    let line = title.rows.first().map_or(0.0, |r| r.height());
    let (area, _) = ui.allocate_exact_size(Vec2::new(full, title.size().y.max(by.size().y)), egui::Sense::hover());
    let title_at = Rect::from_min_size(area.min, title.size());
    let by_at = Rect::from_min_size(egui::pos2(area.right() - by.size().x, area.top() + ((line - by.size().y) / 2.0).max(0.0)), by.size());
    // In a child of their own: `put` moves the cursor, and the post's text goes below `area`.
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(area));
    inside.put(title_at, Label::new(title));
    inside.put(by_at, Label::new(by));
    [title_at, by_at]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The head drawn with no window in a card `width` wide.
    fn heads(width: f32, title: &str, by: &str) -> [Rect; 2] {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 560.0))), ..Default::default() };
        let mut at = [Rect::ZERO; 2];
        for _ in 0..2 {
            let out = ctx.run_ui(input(), |ui| {
                ui.set_width(width);
                at = post_head(ui, title, by);
                let body = ui.label("body").rect;
                assert!(body.top() >= at[0].bottom() && body.top() >= at[1].bottom(), "the post's text goes below: {at:?} {body:?}");
            });
            out.drop_without_applying_deltas();
        }
        at
    }

    /// #11213: at the smallest window (900 x 560) a long title was drawn over the date.
    #[test]
    fn a_long_title_wraps_beside_the_date() {
        let by = "31 December 2026 · SomebodyWithALongName";
        let [short, date] = heads(600.0, "A post", by);
        assert!(short.right() < date.left() && date.top() >= short.top() && date.bottom() <= short.bottom(), "{short:?} {date:?}");
        let long = "A title that goes on and on, far past the room a narrow window leaves it (made up)";
        for width in [900.0, 600.0, 300.0] {
            let [title, beside] = heads(width, long, by);
            assert!(title.right() < beside.left(), "{width}: {title:?} {beside:?}");
            assert!(title.left() >= 0.0 && beside.left() - title.left() >= width / 2.0 - 1.0, "{width}: the title keeps half the line");
            assert!((beside.top() - date.top()).abs() < 1.0, "{width}: the date stays by the first line");
            if width <= 600.0 {
                assert!(title.height() > 1.5 * short.height(), "{width}: wrapped");
            }
        }
        // One word with no place to break, and a post with neither date nor author.
        let [title, beside] = heads(300.0, &"x".repeat(80), by);
        assert!(title.right() < beside.left());
        assert_eq!(heads(600.0, "A post", "")[1].width(), 0.0);
    }
}
