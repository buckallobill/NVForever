//! Which live in-game tool has the screen (#5831; the seed of #6016's shared tool base).
//!
//! A live tool is a panel over the running game (nvforever's visual preset editor). While
//! one is open it holds the play controls ([`crate::bindings::ControlInput::suppressed`]),
//! frees the pointer and stops the look (`crate::player`), and Esc opens no pause menu
//! (`crate::pause`) [design].
//!
//! The hold lasts to the end of the frame the tool closes in, and is let go at the start of
//! the next ([`settle`]), so the key that closed the tool (Esc) does nothing else in that
//! frame, whichever system reads it first [design: as `crate::pause::FormOver`].
//!
//! While a text field of the tool has the keys ([`LiveTool::typing`]) the game's text-field
//! hold is on too (`crate::bindings::KeyboardCapture`, worked out in `crate::pause`), so the
//! raw-key readers (the console, the radio) take no typed key.

use bevy::prelude::*;

/// The open live tool, by name, and whether a hold outlasts its close this frame.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct LiveTool {
    open: Option<&'static str>,
    closing: bool,
    typing: bool,
}

impl LiveTool {
    /// Tool `who` takes the screen.
    pub fn open(&mut self, who: &'static str) {
        self.open = Some(who);
        self.closing = false;
    }

    /// The open tool lets the screen go; the hold stays until the next frame starts.
    pub fn close(&mut self) {
        if self.open.take().is_some() {
            self.closing = true;
        }
        self.typing = false;
    }

    /// The open tool says whether one of its text fields has the keys.
    pub fn set_typing(&mut self, on: bool) {
        self.typing = on && self.open.is_some();
    }

    /// A text field of the open tool has the keys.
    pub fn typing(&self) -> bool {
        self.typing && self.open.is_some()
    }

    /// The tool that has the screen.
    pub fn who(&self) -> Option<&'static str> {
        self.open
    }

    /// A tool has the screen.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The play controls, the pointer and Esc are held: a tool is open, or closed this
    /// frame.
    pub fn holds(&self) -> bool {
        self.open.is_some() || self.closing
    }
}

/// Lets go the hold of a tool closed in the frame before (`PreUpdate`).
pub fn settle(mut tool: ResMut<LiveTool>) {
    if tool.closing {
        tool.closing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hold_outlasts_the_closing_frame() {
        let mut app = App::new();
        app.init_resource::<LiveTool>().add_systems(PreUpdate, settle);
        app.world_mut().resource_mut::<LiveTool>().open("editor");
        app.update();
        assert!(app.world().resource::<LiveTool>().holds());
        assert_eq!(app.world().resource::<LiveTool>().who(), Some("editor"));
        // Closed during a frame: still held for the rest of it.
        app.world_mut().resource_mut::<LiveTool>().close();
        let t = app.world().resource::<LiveTool>();
        assert!(!t.is_open() && t.holds());
        // The next frame lets it go.
        app.update();
        assert!(!app.world().resource::<LiveTool>().holds());
        // Closing with nothing open holds nothing.
        app.world_mut().resource_mut::<LiveTool>().close();
        assert!(!app.world().resource::<LiveTool>().holds());
        // Typing only while open, and a close ends it.
        let mut t = LiveTool::default();
        t.set_typing(true);
        assert!(!t.typing());
        t.open("editor");
        t.set_typing(true);
        assert!(t.typing());
        t.close();
        assert!(!t.typing());
    }
}
