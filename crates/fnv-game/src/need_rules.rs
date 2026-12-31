//! `SetNeedRules`: a code mod sets how fast Hardcore's needs grow and whether the game's own
//! stage effects apply (docs/codemods/api-0.4.md, "Hardcore needs"). Each running mod holds
//! its own rules, they end with it, and no save holds them [design].

use crate::aid::{DEHYDRATION, HUNGER, SLEEP_DEPRIVATION};
use fnv_script::vm::XVal;
use std::collections::BTreeMap;

/// One mod's rules: seconds of play per point (0: the game's own), and whether the actor
/// effects of the needs' stages stay off.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Rules {
    thirst: f64,
    hunger: f64,
    sleep: f64,
    no_effects: bool,
}

/// Every running mod's need rules.
#[derive(Debug, Default)]
pub struct NeedRules(BTreeMap<u64, Rules>);

impl NeedRules {
    /// The seconds per point a mod set for the need `code`: the first mod's that did.
    pub fn rate(&self, code: u16) -> Option<f64> {
        let of = |r: &Rules| match code {
            DEHYDRATION => r.thirst,
            HUNGER => r.hunger,
            SLEEP_DEPRIVATION => r.sleep,
            _ => 0.0,
        };
        self.0.values().map(of).find(|v| *v > 0.0)
    }

    /// Whether a mod keeps the game's own stage effects off. Radiation's stay.
    pub fn no_effects(&self, code: u16) -> bool {
        [DEHYDRATION, HUNGER, SLEEP_DEPRIVATION].contains(&code) && self.0.values().any(|r| r.no_effects)
    }

    pub fn release(&mut self, instance: u64) {
        self.0.remove(&instance);
    }

    /// A mod's call, or `None` when the name is another's.
    pub fn call(&mut self, instance: u64, name: &str, args: &[XVal]) -> Option<Result<XVal, String>> {
        if !name.eq_ignore_ascii_case("SetNeedRules") {
            return None;
        }
        let mut n = [0.0; 4];
        if args.len() != 4 {
            return Some(Err(USE.into()));
        }
        for (i, (to, v)) in n.iter_mut().zip(args).enumerate() {
            match v {
                XVal::Num(x) if *x == 0.0 || (i < 3 && (0.1..=100_000.0).contains(x)) || (i == 3 && *x == 1.0) => *to = *x,
                _ => return Some(Err(USE.into())),
            }
        }
        let rules = Rules { thirst: n[0], hunger: n[1], sleep: n[2], no_effects: n[3] == 1.0 };
        if rules == Rules::default() {
            self.release(instance);
        } else {
            self.0.insert(instance, rules);
        }
        Some(Ok(XVal::Num(1.0)))
    }
}

const USE: &str = "SetNeedRules takes seconds per point of thirst, hunger and sleep (0.1 to 100000, 0 for the game's own) and 1 to keep the game's stage effects off, else 0";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_each_mods_own_and_end_with_it() {
        let mut r = NeedRules::default();
        let args = |a: [f64; 4]| a.map(XVal::Num);
        assert_eq!((r.rate(HUNGER), r.no_effects(HUNGER)), (None, false));
        r.call(1, "SetNeedRules", &args([8.1, 0.0, 0.0, 1.0])).unwrap().unwrap();
        r.call(2, "SetNeedRules", &args([9.0, 11.5, 0.0, 0.0])).unwrap().unwrap();
        assert_eq!((r.rate(DEHYDRATION), r.rate(HUNGER), r.rate(SLEEP_DEPRIVATION)), (Some(8.1), Some(11.5), None));
        assert!(r.no_effects(SLEEP_DEPRIVATION) && !r.no_effects(crate::aid::RAD_LEVEL), "radiation keeps its effects");
        r.release(1);
        assert_eq!((r.rate(DEHYDRATION), r.no_effects(HUNGER)), (Some(9.0), false));
        assert!(r.call(2, "SetNeedRules", &args([0.0, f64::NAN, 0.0, 0.0])).unwrap().is_err());
        assert_eq!(r.rate(HUNGER), Some(11.5), "a wrong call changes nothing");
        r.call(2, "SetNeedRules", &args([0.0; 4])).unwrap().unwrap();
        assert_eq!(r.rate(HUNGER), None);
    }
}
