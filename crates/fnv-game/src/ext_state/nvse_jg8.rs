//! What `nvse_jg8` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;
use std::collections::HashMap;

/// The events of this batch's handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ev {
    /// A quest is failed: (quest).
    FailQuest,
    /// An actor loses a limb: (actor, limb).
    LimbGone,
    /// A cell is marked as seen: (cell).
    SeenData,
    /// An actor's processing level changes: (actor, old, new).
    ProcessLevel,
    /// An NPC's actor value changes: (actor, code, old, new).
    NpcActorValue,
    /// A reputation changes: (reputation, axis, value).
    Reputation,
    /// An NPC says a response to the player in the dialogue menu: (text, voice path,
    /// emotion, emotion value, response number).
    NpcResponse,
    /// The player starts sleeping or waiting: (mode).
    SleepWait,
    /// A general subtitle is shown: (speaker, text, topic).
    GeneralSubtitle,
    /// The activation prompt comes up on a reference: (reference).
    Crosshair,
    /// The settings menu closes after a change: ().
    SettingsUpdate,
    /// Keyboard or controller navigation moves a menu's selection: (menu_id).
    KeyboardSelection,
    /// A radio reference gets a sound: (radio, mode).
    RadioPostSound,
    /// An item is taken back in the barter menu: (item, count).
    TakeBackItem,
}

/// A handler a script set.
#[derive(Debug, Clone, PartialEq)]
pub struct Handler {
    pub ev: Ev,
    pub func: XVal,
    pub flag: i64,
    /// The optional filters, in the page's order; `None` matches anything.
    pub filters: Vec<Option<XVal>>,
}

/// The session's state of this batch.
#[derive(Debug, Default)]
pub struct Jg8State {
    /// The handlers set, in the order they were set; flushed by a load (a new game
    /// starts without them) [documented: "flushed every game load"].
    pub handlers: Vec<Handler>,
    /// SetCustomMapMarker's place: the worldspace (or interior cell) and the point.
    pub custom_marker: Option<(FormId, [f64; 3])>,
    /// Live transient dynamic reference representing the player's custom map marker
    /// for JohnnyGuitar's `GetCustomMapMarker` (`0xFFxxxxxx`, excluded from generic snapshots
    /// because `CUSTOM_MARKER_SAVE_HOOK` persists `custom_marker`).
    pub custom_marker_ref: Option<FormId>,
    /// The wait menu was opened as a sleep (the engine sets it as it opens the menu).
    pub sleep_menu: bool,
    /// TuneRadioRef's stations, by radio reference.
    pub radio_tuned: HashMap<FormId, FormId>,
}

/// Built-in `MapMarker` static base form (`0x00000010`) [documented: GECK base forms].
const MAP_MARKER_BASE: FormId = FormId(0x0000_0010);

impl Game<'_> {
    /// Reconcile JohnnyGuitar's private marker in the played world. UI and save
    /// code only own the coordinates. [hypothesis] Moving keeps the same reference.
    pub fn custom_map_marker_ref(&mut self) -> Option<FormId> {
        let live = self.other.jg8.custom_marker_ref.take().filter(|&id| {
            self.world.is_transient_reference(id)
                && self.world.peek(id).is_some_and(|s| s.base == MAP_MARKER_BASE && !s.deleted())
        });
        let Some((space, pos)) = self.other.jg8.custom_marker else {
            if let Some(id) = live {
                let _ = self.world.set_deleted(id, true);
            }
            return None;
        };
        let pos32 = [pos[0] as f32, pos[1] as f32, pos[2] as f32];
        let cell = if self.data.sig(space) == Some(*b"WRLD") {
            self.world
                .placed
                .world_cell_at(space, pos32)
                .or_else(|| self.cell_of(FormId::PLAYER_REF).filter(|&c| self.world.placed.world_of(c) == Some(space)))
        } else {
            Some(space)
        };
        let id = if let Some(id) = live {
            if self.world.peek(id).is_some_and(|s| s.cell != cell || s.pos != pos32) {
                let s = self.world.get(id).ok()?;
                s.cell = cell;
                s.pos = pos32;
            }
            id
        } else {
            if self.world.forms.sig(MAP_MARKER_BASE) != Some(*b"STAT") {
                return None;
            }
            let id = self.world.place(MAP_MARKER_BASE, cell, pos32, [0.0; 3], 1).ok()?;
            self.world.mark_transient_reference(id).ok()?;
            id
        };
        self.other.jg8.custom_marker_ref = Some(id);
        Some(id)
    }

    /// Whether a handler of `ev` is set (to skip the work of an event no one hears).
    pub fn jg8_listening(&self, ev: Ev) -> bool {
        self.other.jg8.handlers.iter().any(|h| h.ev == ev)
    }
}

impl Game<'_> {
    /// The events of the game's trace this batch hears (`Game::emit` calls it before the
    /// event is kept and fires what it returns after): failed quests and reputation
    /// changes.
    pub fn jg8_from_event(&self, kind: &crate::trace::EventKind) -> Option<(Ev, Vec<XVal>, Vec<XVal>)> {
        use crate::trace::EventKind as K;
        match *kind {
            K::QuestFailed { quest, .. } if self.jg8_listening(Ev::FailQuest) => Some((Ev::FailQuest, vec![XVal::Ref(quest.0)], vec![XVal::Ref(quest.0)])),
            // [observed 2026-11-24: w6t2p3_12_rep_fame_infamy, FNV 1.4.0.525 + JG 528:
            // callback receives (reputation, fame, infamy)]
            K::ReputationChanged { reputation, .. } if self.jg8_listening(Ev::Reputation) => {
                let [infamy, fame] = self.player.reputation.get(&reputation).copied().unwrap_or([0.0; 2]);
                Some((Ev::Reputation, vec![XVal::Ref(reputation.0)], vec![XVal::Ref(reputation.0), XVal::Num(fame), XVal::Num(infamy)]))
            }
            _ => None,
        }
    }
}
