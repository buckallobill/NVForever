//! `SetCompassActors`: a code mod says when people and creatures have a mark on the compass
//! (docs/codemods/api-0.4.md, "Compass"). Each running mod holds its own word, it ends with
//! the mod, and no save holds it [design].

use fnv_script::vm::XVal;
use std::collections::BTreeMap;

/// Which actors the compass marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CompassActors {
    /// Only with a perk that improves detection (entry point 69), which then gives the
    /// marks at the player's usual range instead of its longer one.
    WithDetection,
    Never,
}

/// Every running mod's word.
#[derive(Debug, Default)]
pub struct CompassRules(BTreeMap<u64, CompassActors>);

impl CompassRules {
    /// The strictest word, else `None` for the game's own way.
    pub fn actors(&self) -> Option<CompassActors> {
        self.0.values().max().copied()
    }

    pub fn release(&mut self, instance: u64) {
        self.0.remove(&instance);
    }

    /// A mod's call, or `None` when the name is another's.
    pub fn call(&mut self, instance: u64, name: &str, args: &[XVal]) -> Option<Result<XVal, String>> {
        if !name.eq_ignore_ascii_case("SetCompassActors") {
            return None;
        }
        let word = match args {
            [XVal::Str(w)] => w.as_str(),
            _ => "",
        };
        match word {
            "usual" => self.release(instance),
            "with-detection" => drop(self.0.insert(instance, CompassActors::WithDetection)),
            "never" => drop(self.0.insert(instance, CompassActors::Never)),
            _ => return Some(Err("SetCompassActors takes \"usual\", \"with-detection\" or \"never\"".into())),
        }
        Some(Ok(XVal::Num(1.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strictest_running_mod_counts() {
        let mut c = CompassRules::default();
        let mut set = |i: u64, w: &str| c.call(i, "SetCompassActors", &[XVal::Str(w.into())]).unwrap().map(|_| c.actors());
        assert_eq!(set(1, "with-detection"), Ok(Some(CompassActors::WithDetection)));
        assert_eq!(set(2, "never"), Ok(Some(CompassActors::Never)));
        assert_eq!(set(2, "usual"), Ok(Some(CompassActors::WithDetection)));
        assert!(set(1, "sometimes").is_err());
        c.release(1);
        assert_eq!(c.actors(), None);
        assert!(c.call(1, "SetCompass", &[]).is_none());
    }
}
