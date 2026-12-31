//! What code mods ask of saving (docs/codemods/api-0.4.md, "Save rules"): whether the player
//! and the game may save as usual, a save of the mod's own, and an exit save. The engine
//! (`nvf_play::save`) reads this; nothing here touches a file.
//!
//! Each running mod holds its own rules, and they end with it: a mod that stops for whatever
//! reason gives saving back. No save holds them [design].

use fnv_script::vm::XVal;
use std::collections::BTreeMap;

/// One mod's `SetSaveRules`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveRules {
    pub mod_id: String,
    /// Saves by hand, by key, by the game and by scripts are refused.
    pub block: bool,
    /// Leaving the game makes an exit save, which is used up once it has been loaded.
    pub exit: bool,
    /// What the player is told when a save is refused.
    pub text: String,
}

/// The most characters a refusal may have.
pub const MAX_TEXT: usize = 160;

/// Every running mod's save rules, and the saves they asked for.
#[derive(Debug, Default)]
pub struct SaveRulesState {
    held: BTreeMap<u64, SaveRules>,
    /// `SaveGameNow` was called, until the engine takes it.
    asked: bool,
    /// `GetExitSaveState`'s answer, as the engine tells it.
    pub exit_state: ExitState,
}

/// What became of the exit save this game was loaded from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExitState {
    /// The game was not loaded from one.
    #[default]
    None,
    /// It was, and the file is still there.
    Loaded,
    /// It was, and the file has been used up; its backup is kept.
    Used,
    /// It could not be backed up, so it was left where it is.
    Kept,
}

impl ExitState {
    fn word(self) -> &'static str {
        match self {
            ExitState::None => "none",
            ExitState::Loaded => "loaded",
            ExitState::Used => "used",
            ExitState::Kept => "kept",
        }
    }
}

impl SaveRulesState {
    /// The words for the player while a mod blocks saving, else `None`.
    pub fn blocked(&self) -> Option<&str> {
        self.held.values().find(|r| r.block).map(|r| r.text.as_str())
    }

    /// The mod whose exit saves are on, if one is.
    pub fn exit_owner(&self) -> Option<&str> {
        self.held.values().find(|r| r.exit).map(|r| r.mod_id.as_str())
    }

    /// Whether a mod asked for a save since the last call.
    pub fn take_asked(&mut self) -> bool {
        std::mem::take(&mut self.asked)
    }

    /// The mod's instance ended: its rules go.
    pub fn release(&mut self, instance: u64) {
        self.held.remove(&instance);
    }

    /// A mod's call, or `None` when the name is another's.
    pub fn call(&mut self, instance: u64, mod_id: &str, name: &str, args: &[XVal]) -> Option<Result<XVal, String>> {
        if name.eq_ignore_ascii_case("SetSaveRules") {
            return Some(self.set(instance, mod_id, args));
        }
        if name.eq_ignore_ascii_case("SaveGameNow") {
            if !args.is_empty() {
                return Some(Err("SaveGameNow takes nothing".into()));
            }
            self.asked = true;
            return Some(Ok(XVal::Num(1.0)));
        }
        if name.eq_ignore_ascii_case("GetExitSaveState") {
            if !args.is_empty() {
                return Some(Err("GetExitSaveState takes nothing".into()));
            }
            return Some(Ok(XVal::Str(self.exit_state.word().into())));
        }
        None
    }

    fn set(&mut self, instance: u64, mod_id: &str, args: &[XVal]) -> Result<XVal, String> {
        const USE: &str = "SetSaveRules takes block 0/1, exit 0/1 and a text of up to 160 characters";
        let flag = |v: Option<&XVal>| match v {
            Some(XVal::Num(n)) if *n == 0.0 || *n == 1.0 => Ok(*n == 1.0),
            _ => Err(USE.to_string()),
        };
        let (block, exit) = (flag(args.first())?, flag(args.get(1))?);
        let text = match args.get(2) {
            None => String::new(),
            Some(XVal::Str(t)) if t.chars().count() <= MAX_TEXT && !t.chars().any(char::is_control) => t.clone(),
            _ => return Err(USE.into()),
        };
        if args.len() > 3 {
            return Err(USE.into());
        }
        if block || exit {
            let text = if text.is_empty() { "a mod has turned saving off".to_string() } else { text };
            self.held.insert(instance, SaveRules { mod_id: mod_id.into(), block, exit, text });
        } else {
            self.held.remove(&instance);
        }
        Ok(XVal::Num(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(s: &mut SaveRulesState, instance: u64, block: f64, exit: f64, text: &str) -> Result<XVal, String> {
        s.call(instance, "a-mod", "SetSaveRules", &[XVal::Num(block), XVal::Num(exit), XVal::Str(text.into())]).unwrap()
    }

    #[test]
    fn rules_are_each_mods_own_and_end_with_it() {
        let mut s = SaveRulesState::default();
        assert_eq!((s.blocked(), s.exit_owner()), (None, None));
        set(&mut s, 1, 1.0, 1.0, "Sleep first").unwrap();
        set(&mut s, 2, 1.0, 0.0, "").unwrap();
        assert_eq!((s.blocked(), s.exit_owner()), (Some("Sleep first"), Some("a-mod")));
        s.release(1);
        assert_eq!((s.blocked(), s.exit_owner()), (Some("a mod has turned saving off"), None));
        set(&mut s, 2, 0.0, 0.0, "").unwrap();
        assert_eq!(s.blocked(), None);
    }

    #[test]
    fn a_wrong_call_changes_nothing() {
        let mut s = SaveRulesState::default();
        assert!(set(&mut s, 1, 2.0, 0.0, "").is_err());
        assert!(set(&mut s, 1, 1.0, 0.0, &"x".repeat(MAX_TEXT + 1)).is_err());
        assert!(set(&mut s, 1, 1.0, 0.0, "two\nlines").is_err());
        assert!(s.call(1, "a-mod", "SetSaveRules", &[]).unwrap().is_err());
        assert_eq!(s.blocked(), None);
        assert!(s.call(1, "a-mod", "Autosave", &[]).is_none());
    }

    #[test]
    fn a_save_asked_for_is_taken_once() {
        let mut s = SaveRulesState::default();
        assert!(!s.take_asked());
        s.call(1, "a-mod", "savegamenow", &[]).unwrap().unwrap();
        assert!(s.take_asked() && !s.take_asked());
        assert_eq!(s.call(1, "a-mod", "GetExitSaveState", &[]), Some(Ok(XVal::Str("none".into()))));
    }
}
