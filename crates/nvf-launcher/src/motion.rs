//! What everything the player can click does under the mouse [design] (docs/design/launcher.md, "Under
//! the mouse"): it lights up, sinks in while it is pressed and fades from off to on, each in a moment and
//! not at once, in every theme, in every style and without one. How it looks at those ends is said where
//! it is drawn; this is only how far on its way it is. egui keeps the numbers and asks for a new frame
//! only while one of them is on its way, so a launcher nobody touches draws no more often than before.

use eframe::egui::{self, emath::easing, Id, Response, Ui};

/// Seconds to light up, and to go dark again.
const LIT: [f32; 2] = [0.10, 0.26];
/// Seconds to sink in, and to come up again.
const SUNK: [f32; 2] = [0.05, 0.16];
/// Seconds to fade to on, and back to off.
const ON: [f32; 2] = [0.16, 0.26];

/// How far something is from how it looks at rest, each from 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Motion {
    /// The mouse is on it.
    pub lit: f32,
    /// It is pressed.
    pub sunk: f32,
    /// It is on: the open page's tab, a choice that is made.
    pub on: f32,
}

impl Motion {
    /// It is at rest, off or on.
    pub fn rests(self) -> bool {
        self.lit == 0.0 && self.sunk == 0.0 && (self.on == 0.0 || self.on == 1.0)
    }

    /// It is nearer to on than to off: which of the two its words are drawn for.
    pub fn is_on(self) -> bool {
        self.on > 0.5
    }

    /// The motion of a tab: the open one leaves the mouse alone, since a click on it does nothing.
    pub fn of_tab(self) -> Motion {
        Motion { lit: self.lit * (1.0 - self.on), sunk: self.sunk * (1.0 - self.on), ..self }
    }

    /// How far its frame is drawn past the place it takes, at each side: a point more under the mouse, a
    /// point less while it is pressed, in whole pixels of the screen. Its words stay where they are.
    pub fn reach(self, pixels_per_point: f32) -> f32 {
        ((self.lit - 2.0 * self.sunk) * pixels_per_point).round() / pixels_per_point
    }
}

/// The motion of the widget that `r` is the answer of.
pub fn of(ui: &Ui, r: &Response, on: bool) -> Motion {
    at(ui, r.id, Some(r), on)
}

/// The motion of the widget that `ui` adds next: egui knows before it is there whether the mouse is on it.
pub fn next(ui: &Ui, on: bool) -> Motion {
    let id = ui.next_auto_id();
    at(ui, id, ui.ctx().read_response(id).as_ref(), on)
}

fn at(ui: &Ui, id: Id, r: Option<&Response>, on: bool) -> Motion {
    let live = ui.is_enabled();
    let is = |f: fn(&Response) -> bool| live && r.is_some_and(f);
    // What is greyed out, and everything in a style without animations, is there at once.
    let at_once = !live || ui.style().animation_time == 0.0;
    let go = |part: &str, to: bool, [there, back]: [f32; 2]| {
        let time = if at_once { 0.0 } else if to { there } else { back };
        ui.ctx().animate_bool_with_time_and_easing(id.with(part), to, time, easing::quadratic_in_out)
    };
    Motion { lit: go("lit", is(Response::hovered), LIT), sunk: go("sunk", is(Response::is_pointer_button_down_on), SUNK), on: go("on", on, ON) }
}

/// `ui`'s painter for a frame that is drawn `reach` past its place: a list that scrolls would cut it off there.
pub fn painter(ui: &Ui, reach: f32) -> egui::Painter {
    let mut painter = ui.painter().clone();
    painter.set_clip_rect(ui.clip_rect().expand(reach.max(0.0)));
    painter
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2, Context, Event, PointerButton, Pos2, RawInput, Rect, Sense};

    const AT: Pos2 = pos2(50.0, 50.0);

    /// A window that is one button, drawn a hundred times a second.
    #[derive(Default)]
    struct Window {
        ctx: Context,
        time: f64,
        on: bool,
        greyed_out: bool,
    }

    impl Window {
        /// One frame: how the button moves, and whether it asks for another frame at once.
        fn frame(&mut self, events: Vec<Event>) -> (Motion, bool) {
            self.time += 0.01;
            let size = vec2(200.0, 100.0);
            let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), time: Some(self.time), events, ..Default::default() };
            let mut got = None;
            let out = self.ctx.run_ui(raw, |ui| {
                if self.greyed_out {
                    ui.disable();
                }
                let m = next(ui, self.on);
                let (_, r) = ui.allocate_exact_size(size, Sense::click());
                assert_eq!(of(ui, &r, self.on), m, "the same before and after it is there");
                got = Some(m);
            });
            let again = out.viewport_output.values().any(|v| v.repaint_delay.is_zero());
            out.drop_without_applying_deltas();
            (got.expect("the frame ran"), again)
        }

        /// So many frames in which nothing happens: what the last one says.
        fn after(&mut self, frames: usize) -> (Motion, bool) {
            (0..frames).map(|_| self.frame(Vec::new())).last().expect("at least one frame")
        }

        /// The mouse leaves the window. egui forgets it a frame later.
        fn leave(&mut self) -> (Motion, bool) {
            self.frame(vec![Event::PointerGone]);
            self.after(1)
        }
    }

    fn press(pressed: bool) -> Vec<Event> {
        vec![Event::PointerButton { pos: AT, button: PointerButton::Primary, pressed, modifiers: Default::default() }]
    }

    #[test]
    fn it_lights_up_in_a_moment_and_goes_dark_in_a_longer_one() {
        let mut w = Window::default();
        assert_eq!(w.after(5), (Motion::default(), false), "at rest nothing moves and no frame is asked for");
        let (first, again) = w.frame(vec![Event::PointerMoved(AT)]);
        assert!(first.lit > 0.0 && first.lit < 0.2 && again, "{first:?}");
        let (half, again) = w.after(4);
        assert!(half.lit > 0.3 && half.lit < 0.7 && again, "{half:?}");
        let lit = Motion { lit: 1.0, ..Motion::default() };
        assert_eq!(w.after(20), (lit, false), "there, it asks for no more frames");
        let (first, again) = w.leave();
        assert!(first.lit > 0.9 && first.lit < 1.0 && again, "{first:?}");
        assert!(w.after(9).0.lit > 0.5, "slower than it came");
        assert_eq!(w.after(40), (Motion::default(), false));
    }

    #[test]
    fn it_sinks_in_while_it_is_pressed() {
        let mut w = Window::default();
        w.after(2);
        w.frame(vec![Event::PointerMoved(AT)]);
        assert_eq!(w.after(20).0.reach(1.0), 1.0, "a point larger under the mouse");
        w.frame(press(true));
        let (down, _) = w.after(20);
        assert_eq!((down.lit, down.sunk, down.reach(1.0)), (1.0, 1.0, -1.0));
        w.frame(press(false));
        assert_eq!(w.after(40), (Motion { lit: 1.0, ..Motion::default() }, false));
    }

    #[test]
    fn it_fades_to_on_and_back() {
        let mut w = Window { on: true, ..Window::default() };
        assert_eq!(w.after(1).0.on, 1.0, "one that is on from the start is there at once");
        w.on = false;
        let (going, again) = w.after(5);
        assert!(going.on > 0.5 && going.on < 1.0 && going.is_on() && again, "{going:?}");
        assert!(!w.after(15).0.is_on());
        assert_eq!(w.after(40), (Motion::default(), false));
        // An open tab leaves the mouse alone.
        assert_eq!(Motion { lit: 1.0, sunk: 1.0, on: 1.0 }.of_tab(), Motion { on: 1.0, ..Motion::default() });
    }

    #[test]
    fn greyed_out_it_leaves_the_mouse_alone() {
        let mut w = Window { greyed_out: true, ..Window::default() };
        w.after(2);
        w.frame(vec![Event::PointerMoved(AT)]);
        w.frame(press(true));
        assert_eq!(w.after(5).0, Motion::default());
    }

    #[test]
    fn without_animations_it_is_there_at_once() {
        let mut w = Window::default();
        w.ctx.global_style_mut(|s| s.animation_time = 0.0);
        w.after(2);
        assert_eq!(w.frame(vec![Event::PointerMoved(AT)]).0.lit, 1.0);
        w.on = true;
        assert_eq!(w.after(1).0.on, 1.0);
        assert_eq!(w.leave().0.lit, 0.0);
    }

    #[test]
    fn a_frame_grows_by_whole_pixels() {
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            for i in 0..=20 {
                let pixels = Motion { lit: i as f32 / 20.0, ..Motion::default() }.reach(scale) * scale;
                assert!((pixels - pixels.round()).abs() < 1e-3 && (0.0..=scale + 0.5).contains(&pixels), "{pixels} at {scale}");
            }
        }
    }
}
