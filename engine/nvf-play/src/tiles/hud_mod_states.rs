//! What the log says about each tile a mod puts into the HUD (#9003, #9933): whether it is
//! drawn, and if not, the trait that keeps it from the screen and the tile that has it. A
//! player's log only told how many were drawn, not which mod's was missing or why
//! [design: log lines only, nothing drawn or written follows from this].
//!
//! `tiles: HUD mod tile <path>: drawn` or `…: not drawn: <why>`, looked at every
//! [`EVERY`] while the HUD shows, said when it changes and at most [`MOST`] times a tile.

use super::draw::HUD_MENU;
use super::layout::{self, DrawItem, Kind};
use crate::script::ScriptState;
use bevy::prelude::*;
use fnv_ui::{TileId, Ui, Value};
use std::collections::HashMap;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(2);
/// A kill feed or a hit marker comes and goes all the time.
const MOST: u32 = 6;

/// Whether a laid-out tile has something to draw.
fn has_content(ui: &Ui, item: &DrawItem) -> bool {
    match &item.kind {
        Kind::Image(image) => !image.filename.trim().is_empty(),
        Kind::Text(text) => !text.string.trim().is_empty(),
        Kind::Nif(nif) => !nif.filename.trim().is_empty(),
        Kind::Rect => ["red", "green", "blue"].iter().any(|c| ui.tile(item.tile).get(c).is_some()),
        Kind::Hotrect => true,
        _ => false,
    }
}

fn hidden(ui: &Ui, id: TileId) -> bool {
    ui.tile(id).get("visible").is_some_and(|v| !v.truthy())
}

/// Why nothing of `root` is on a HUD `view` wide and high; `None` when something is.
/// The texts' measure is not asked for: a text without a size of its own counts as a point.
pub(super) fn not_drawn(ui: &Ui, root: TileId, view: (f64, f64)) -> Option<String> {
    let above = std::iter::successors(Some(root), |&id| ui.tile(id).parent).find(|&id| hidden(ui, id));
    if let Some(id) = above {
        return Some(format!("visible 0 on {}", ui.path_of(id)));
    }
    let mut items = layout::layout_hud_overlay(ui, root, &|_, _, _| (1.0, 1.0), true);
    items.retain(|i| has_content(ui, i));
    if items.is_empty() {
        // The first hidden tile inside, in the file's order.
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let tile = ui.tile(id);
            if tile.live && hidden(ui, id) {
                return Some(format!("nothing shown inside it, first visible 0 on {}", ui.path_of(id)));
            }
            stack.extend(tile.children.iter().rev().copied());
        }
        return Some("no picture, text or coloured box in it".into());
    }
    let first = items[0].clone();
    items.retain(|i| i.alpha > 0.0);
    if items.is_empty() {
        // The tile at or over it whose own alpha is 0.
        let id = std::iter::successors(Some(first.tile), |&id| ui.tile(id).parent)
            .find(|&id| ui.tile(id).get("alpha").map(Value::num).is_some_and(|a| a <= 0.0))
            .unwrap_or(first.tile);
        return Some(format!("alpha 0 on {}", ui.path_of(id)));
    }
    let first = items[0].clone();
    items.retain(|i| i.rect.width > 0.0 && i.rect.height > 0.0);
    if items.is_empty() {
        return Some(format!("size {:.0} x {:.0} on {}", first.rect.width, first.rect.height, ui.path_of(first.tile)));
    }
    let on = |r: &layout::Rect| r.left < view.0 && r.top < view.1 && r.left + r.width > 0.0 && r.top + r.height > 0.0;
    let first = items[0].clone();
    items.retain(|i| on(&i.rect));
    items.is_empty().then(|| format!("off the screen: {} at {:.0}, {:.0} of {:.0} x {:.0}", ui.path_of(first.tile), first.rect.left, first.rect.top, view.0, view.1))
}

/// The lines to say now: what changed since `said` (a tile's path to its last state and how
/// often it was said).
fn lines(ui: &Ui, menu: TileId, view: (f64, f64), said: &mut HashMap<String, (Option<String>, u32)>) -> Vec<String> {
    let mut out = Vec::new();
    for root in ui.put_in_tiles(menu) {
        let why = not_drawn(ui, root, view);
        let path = ui.path_of(root);
        let before = said.get(&path);
        let times = before.map_or(0, |b| b.1);
        if times >= MOST || before.is_some_and(|b| b.0 == why) {
            continue;
        }
        let last = if times + 1 == MOST { " (its changes are not told any more)" } else { "" };
        out.push(match &why {
            Some(why) => format!("tiles: HUD mod tile {path}: not drawn: {why}{last}"),
            None => format!("tiles: HUD mod tile {path}: drawn{last}"),
        });
        said.insert(path, (why, times + 1));
    }
    out
}

pub(super) fn tell(script: Res<ScriptState>, time: Res<Time<Real>>, mut next: Local<Duration>, mut said: Local<HashMap<String, (Option<String>, u32)>>) {
    let now = time.elapsed();
    if now < *next {
        return;
    }
    let Some(rt) = script.rt.as_ref().filter(|rt| rt.game.ui_files.is_some()) else { return };
    let ui = &rt.game.ui_tree;
    // While a menu hides the HUD every tile is hidden with it: nothing to say.
    let Some(menu) = ui.menu(HUD_MENU).filter(|&m| ui.has_mod_added_tiles(m) && !hidden(ui, m)) else { return };
    *next = now + EVERY;
    for line in lines(ui, menu, crate::reticle::hud_view(ui), &mut said) {
        info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_ui::MemSource;

    const VIEW: (f64, f64) = (1707.0, 960.0);

    fn hud(xml: &str) -> (Ui, TileId) {
        let source = MemSource::default().with("hud.xml", r#"<menu name="HUDMainMenu"><image name="Own"><filename>a.dds</filename></image></menu>"#);
        let mut ui = Ui::new();
        ui.load_menu(&source, "hud.xml").unwrap();
        assert!(ui.inject_text(&source, HUD_MENU, xml));
        ui.update();
        let menu = ui.menu(HUD_MENU).unwrap();
        (ui, menu)
    }

    fn why(xml: &str) -> Option<String> {
        let (ui, menu) = hud(xml);
        let roots = ui.put_in_tiles(menu);
        assert_eq!(roots.len(), 1, "the HUD's own picture is not a mod's");
        not_drawn(&ui, roots[0], VIEW)
    }

    #[test]
    fn each_way_a_mods_tile_stays_off_the_screen_is_named() {
        let picture = "<filename>b.dds</filename><width>20</width><height>20</height>";
        for (xml, says) in [
            (format!(r#"<rect name="M"><image name="P">{picture}</image></rect>"#), None),
            (format!(r#"<rect name="M"><visible>0</visible><image name="P">{picture}</image></rect>"#), Some("visible 0 on HUDMainMenu/M")),
            (format!(r#"<rect name="M"><rect name="Bar"><visible>0</visible><image name="P">{picture}</image></rect></rect>"#), Some("nothing shown inside it, first visible 0 on HUDMainMenu/M/Bar")),
            (format!(r#"<rect name="M"><image name="P"><alpha>0</alpha>{picture}</image></rect>"#), Some("alpha 0 on HUDMainMenu/M/P")),
            (format!(r#"<rect name="M"><x>-5000</x><image name="P">{picture}</image></rect>"#), Some("off the screen: HUDMainMenu/M/P at -5000, 0 of 1707 x 960")),
            (r#"<rect name="M"><image name="P"><filename>b.dds</filename><width>0</width><height>20</height></image></rect>"#.into(), Some("size 0 x 20 on HUDMainMenu/M/P")),
            (r#"<rect name="M"><text name="T"><string></string></text></rect>"#.into(), Some("no picture, text or coloured box in it")),
        ] {
            assert_eq!(why(&xml).as_deref(), says, "{xml}");
        }
    }

    #[test]
    fn a_tile_is_told_when_it_changes_and_not_for_ever() {
        let (mut ui, menu) = hud(r#"<image name="M"><filename>b.dds</filename><width>20</width><height>20</height></image>"#);
        let tile = ui.put_in_tiles(menu)[0];
        let mut said = HashMap::new();
        assert_eq!(lines(&ui, menu, VIEW, &mut said), ["tiles: HUD mod tile HUDMainMenu/M: drawn"]);
        assert!(lines(&ui, menu, VIEW, &mut said).is_empty(), "unchanged");
        let mut told = 1;
        for i in 0..20 {
            ui.set_trait(tile, "visible", Value::Num(f64::from(i % 2)));
            told += lines(&ui, menu, VIEW, &mut said).len() as u32;
        }
        assert_eq!(told, MOST);
    }

    /// In a mod's own copy of the HUD's file the injected tiles are still told one by one.
    #[test]
    fn a_loose_huds_own_tiles_are_not_told() {
        let source = MemSource::default().with_loose("hud.xml", r#"<menu name="HUDMainMenu"><rect name="Own"/></menu>"#);
        let mut ui = Ui::new();
        ui.load_menu(&source, "hud.xml").unwrap();
        assert!(ui.inject_text(&source, HUD_MENU, r#"<rect name="M"/>"#));
        let menu = ui.menu(HUD_MENU).unwrap();
        assert_eq!(ui.mod_added_tiles(menu), [menu]);
        assert_eq!(ui.put_in_tiles(menu).iter().map(|&t| ui.path_of(t)).collect::<Vec<_>>(), ["HUDMainMenu/M"]);
    }
}
