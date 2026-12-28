//! Message boxes NVForever itself asks something with [design]: drawn, answered and queued
//! as a script's message box is ([`crate::Game::boxes`]), but no script reads the answer
//! and no save keeps the box. Whoever asked holds the showing's number and looks for the
//! answer each frame ([`Game::engine_box`]).
//!
//! A box closed without a choice (a script or the console closing the menus) answers its
//! first button, as every box does ([`Game::close_menu`]), so the first button must be one
//! that decides nothing.

use crate::game::{FormlessBox, Game, MessageBox};
use crate::trace::EventKind;
use fnv_sim::FormId;

/// Where a box asked with [`Game::show_engine_box`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineBox {
    /// On screen, or waiting for its turn.
    Waiting,
    /// This button was pressed. Told once: the box is forgotten with it.
    Answered(usize),
    /// Not known: told already, or its game was replaced by a load.
    Gone,
}

impl Game<'_> {
    /// Ask with a box of our own words; its number for [`Game::engine_box`]. `None` when
    /// this game shows no boxes ([`crate::game::GameConfig::modal_message_boxes`]).
    pub fn show_engine_box(&mut self, text: String, buttons: Vec<String>) -> Option<u64> {
        if !self.cfg.modal_message_boxes {
            return None;
        }
        self.align_queued();
        let serial = self.box_serial.checked_add(1)?;
        self.engine_boxes.insert(serial, None);
        self.emit(EventKind::MessageShown { message: FormId(0), text: Some(text), buttons: buttons.clone(), hidden: Vec::new() });
        let state = MessageBox { message: FormId(0), buttons: buttons.len(), pressed: None, owner: None, hidden: Vec::new() };
        self.enqueue_box(FormId(0), buttons.len(), Some(FormlessBox { state, labels: buttons }), None);
        Some(serial)
    }

    /// Whether the box `serial` was answered.
    pub fn engine_box(&mut self, serial: u64) -> EngineBox {
        match self.engine_boxes.get(&serial) {
            None => EngineBox::Gone,
            Some(None) => EngineBox::Waiting,
            Some(&Some(button)) => {
                self.engine_boxes.remove(&serial);
                EngineBox::Answered(button)
            }
        }
    }

    /// Take the box `serial` away without an answer: what it asked is settled.
    pub fn withdraw_engine_box(&mut self, serial: u64) {
        if self.engine_boxes.remove(&serial).is_some() {
            self.remove_queued_boxes(&[serial]);
        }
    }

    /// The front box got its answer: whether it is one of these.
    pub(crate) fn answer_engine_box(&mut self, serial: u64, button: i32) -> bool {
        let Some(answer) = self.engine_boxes.get_mut(&serial) else { return false };
        answer.get_or_insert(usize::try_from(button).unwrap_or(0));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat_style_session_tests::{fixture, game};
    use crate::game::menus;

    fn ask(g: &mut Game<'_>) -> u64 {
        g.show_engine_box("Question?".into(), vec!["Later".into(), "One".into(), "Two".into()]).unwrap()
    }

    #[test]
    fn the_answer_goes_to_who_asked_and_to_no_script() {
        let f = fixture();
        let mut g = game(&f);
        let serial = ask(&mut g);
        assert_eq!((g.menu, g.engine_box(serial)), (Some(menus::MESSAGE), EngineBox::Waiting));
        g.set_front_box_button(2).unwrap();
        assert_eq!(g.close_menu(), Some(menus::MESSAGE));
        assert_eq!(g.menu, None);
        assert_eq!(g.take_box_button("any script"), None, "a script asking for its own box's button");
        assert_eq!(g.engine_box(serial), EngineBox::Answered(2));
        assert_eq!(g.engine_box(serial), EngineBox::Gone, "told once");
    }

    #[test]
    fn closed_from_outside_it_answers_its_first_button() {
        let f = fixture();
        let mut g = game(&f);
        let serial = ask(&mut g);
        g.close_all_menus();
        assert_eq!(g.engine_box(serial), EngineBox::Answered(0));
    }

    #[test]
    fn a_withdrawn_box_leaves_the_boxes_behind_it() {
        let f = fixture();
        let mut g = game(&f);
        let serial = ask(&mut g);
        g.show_box_buttons(FormId(0x820), 1);
        g.withdraw_engine_box(serial);
        assert_eq!(g.engine_box(serial), EngineBox::Gone);
        assert_eq!((g.boxes.as_slice(), g.menu), ([FormId(0x820)].as_slice(), Some(menus::MESSAGE)));
        // One answered already is not taken from the queue twice.
        g.close_menu();
        let serial = ask(&mut g);
        g.close_menu();
        g.withdraw_engine_box(serial);
        assert_eq!((g.boxes.len(), g.menu), (0, None));
    }

    #[test]
    fn a_save_keeps_the_games_boxes_only() {
        let f = fixture();
        let mut g = game(&f);
        ask(&mut g);
        let s = g.checked_snapshot().unwrap();
        assert_eq!((s.boxes.len(), s.queued.len(), s.menu), (0, 0, None));
        g.show_box_buttons(FormId(0x820), 1);
        let s = g.checked_snapshot().unwrap();
        assert_eq!((s.boxes.as_slice(), s.queued.len(), s.menu), ([FormId(0x820)].as_slice(), 1, Some(menus::MESSAGE)));
    }
}
