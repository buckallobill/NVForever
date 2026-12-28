//! One111's damage events (`One:OnDamageCalc` and the others) around a hit's calculation:
//! the engine's shots, blows and blasts raise them as `fnv_combat::damage` works the hit
//! out, and take what a handler set (docs/spec-notes/ext-one111.md §2.1). With no handler
//! for any of them a hit does nothing here but look for one.

use super::*;
use fnv_combat::damage::{HitSteps, Running};
use fnv_extender::nvse_one111::{additional, flag, number, DamageCalc, DamageEvent};

/// What is known of a hit before its calculation.
pub(super) struct About {
    pub source: Option<FormId>,
    pub target: FormId,
    pub weapon: Option<FormId>,
    pub projectile: Option<FormId>,
    /// GetHitLocation's index.
    pub location: i32,
    pub fatigue: f32,
    pub vats: bool,
    pub explosion: bool,
    pub sneak_attack: bool,
    /// The target holds a block up, wherever it faces.
    pub blocking: bool,
}

impl About {
    /// A hit on `target` nothing else is known of.
    pub fn on(target: FormId) -> About {
        About { source: None, target, weapon: None, projectile: None, location: 0, fatigue: 0.0, vats: false, explosion: false, sneak_attack: false, blocking: false }
    }
}

/// The events of one hit: nothing when no script listens.
pub(super) struct Events(Option<Box<Hit>>);

struct Hit {
    about: About,
    calc: DamageCalc,
}

/// The number a handler left in slot `id`, `was` when it is as it was given, or is no
/// number a damage can be; never below 0 [design].
fn left(d: &DamageCalc, id: usize, was: f32) -> f32 {
    match d.numbers[id] {
        Some(x) if x != f64::from(was) && x.is_finite() => x.clamp(0.0, f64::from(f32::MAX)) as f32,
        _ => was,
    }
}

impl Events {
    pub fn of(script: Option<&ScriptState>, about: About) -> Events {
        let heard = script.and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.one111_damage_heard());
        Events(heard.then(|| {
            let mut calc = DamageCalc { flags: if about.explosion { flag::EXPLOSION } else { 0 }, ..DamageCalc::default() };
            calc.refs = [about.source, Some(about.target), about.weapon, about.projectile];
            calc.numbers[number::LOCATION] = Some(f64::from(about.location));
            calc.numbers[number::FATIGUE] = Some(f64::from(about.fatigue));
            calc.numbers[number::VATS] = Some(f64::from(u8::from(about.vats)));
            Box::new(Hit { about, calc })
        }))
    }

    /// The events inside the calculation, for `damage::hit_with_steps`.
    pub fn steps<'a>(&'a mut self, script: Option<&'a mut ScriptState>, sim: &'a mut SimState) -> Steps<'a> {
        Steps(self.0.as_deref_mut().zip(script.and_then(|s| s.rt.as_mut())).map(|(hit, rt)| (hit, rt, sim)))
    }

    /// One:OnDamageCalc, with the damage `dealt` and the `wear` it does to the armour (0
    /// with fatigue damage). Returns the damage to deal, and the wear when a handler
    /// changed it.
    pub fn dealt(&mut self, script: Option<&mut ScriptState>, sim: &mut SimState, dealt: f32, wear: impl FnOnce() -> f32) -> (f32, Option<f32>) {
        let Some((hit, rt)) = self.0.as_deref_mut().zip(script.and_then(|s| s.rt.as_mut())) else { return (dealt, None) };
        let wear = if hit.calc.numbers[number::FATIGUE].is_some_and(|f| f > 0.0) { 0.0 } else { wear() };
        hit.calc.numbers[number::HEALTH_DAMAGE] = Some(f64::from(dealt));
        hit.calc.numbers[number::ARMOUR_DAMAGE] = Some(f64::from(wear));
        hit.raise(rt, sim, DamageEvent::Calc, None);
        let worn = left(&hit.calc, number::ARMOUR_DAMAGE, wear);
        (left(&hit.calc, number::HEALTH_DAMAGE, dealt), (worn != wear).then_some(worn))
    }

    /// One:OnDamageLimbCalc, for a hit that damages the limb it struck; `mult` is the
    /// weapon's Limb Dmg Mult.
    pub fn limb(&mut self, script: Option<&mut ScriptState>, sim: &mut SimState, limb: &mut Option<LimbHit>, mult: f32) {
        let Some((hit, rt)) = self.0.as_deref_mut().zip(script.and_then(|s| s.rt.as_mut())) else { return };
        let Some(l) = limb else { return };
        let was = l.damage as f32;
        hit.calc.numbers[number::LIMB_DAMAGE] = Some(f64::from(was));
        hit.calc.numbers[number::LIMB_MULT] = Some(f64::from(mult));
        hit.raise(rt, sim, DamageEvent::Limb, None);
        let now = left(&hit.calc, number::LIMB_DAMAGE, was);
        if now != was {
            l.damage = f64::from(now);
        }
    }

    /// One:OnHitLimbExpl, once for each limb a blast damages.
    pub fn blast_limbs(&mut self, mut script: Option<&mut ScriptState>, sim: &mut SimState, limbs: &mut [LimbHit]) {
        let Some(hit) = self.0.as_deref_mut() else { return };
        for l in limbs {
            let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
            hit.calc.additional[additional::EXPLOSION_LIMB] = Some(f64::from(l.condition));
            let was = l.damage as f32;
            let now = hit.raise(rt, sim, DamageEvent::LimbExplosion, Some(was)).unwrap_or(was);
            if now != was {
                l.damage = f64::from(now);
            }
        }
        hit.calc.additional[additional::EXPLOSION_LIMB] = None;
    }

    /// The fatigue the hit takes, as the handlers left it.
    pub fn fatigue(&self, fatigue: f32) -> f32 {
        self.0.as_deref().map_or(fatigue, |h| left(&h.calc, number::FATIGUE, fatigue))
    }
}

impl Hit {
    /// Raise `event` with `own` as its own value (number 9); what the handlers left there.
    fn raise(&mut self, rt: &mut crate::script::Runtime, sim: &mut SimState, event: DamageEvent, own: Option<f32>) -> Option<f32> {
        self.calc.numbers[number::EVENT] = own.map(f64::from);
        let (target, calc) = (self.about.target, &mut self.calc);
        with_world(rt, sim, |rt| rt.game.one111_damage_event(event, target, calc));
        let now = own.map(|v| left(&self.calc, number::EVENT, v));
        self.calc.numbers[number::EVENT] = None;
        now
    }
}

/// The events inside one calculation ([`Events::steps`]).
pub(super) struct Steps<'a>(Option<(&'a mut Hit, &'a mut crate::script::Runtime, &'a mut SimState)>);

impl Steps<'_> {
    /// Raise `event` in the middle of the calculation: the damage and the base of the
    /// armour floor go to the handlers and come back into `run`; returns the event's own
    /// value.
    fn raise(&mut self, event: DamageEvent, run: &mut Running, own: Option<f32>) -> Option<f32> {
        let Some((hit, rt, sim)) = self.0.as_mut() else { return own };
        hit.calc.numbers[number::HEALTH_DAMAGE] = Some(f64::from(run.damage));
        hit.calc.numbers[number::BASE_DAMAGE] = Some(f64::from(run.floor_base));
        let now = hit.raise(rt, sim, event, own);
        run.damage = left(&hit.calc, number::HEALTH_DAMAGE, run.damage);
        run.floor_base = left(&hit.calc, number::BASE_DAMAGE, run.floor_base);
        now
    }

    fn set(&mut self, id: usize, value: f32) {
        if let Some((hit, ..)) = self.0.as_mut() {
            hit.calc.additional[id] = Some(f64::from(value));
        }
    }

    fn flags(&mut self, of: impl FnOnce(&About, &crate::script::Runtime) -> u32) {
        if let Some((hit, rt, _)) = self.0.as_mut() {
            hit.calc.flags |= of(&hit.about, rt);
        }
    }
}

impl HitSteps for Steps<'_> {
    fn begin(&mut self, run: &mut Running) {
        self.raise(DamageEvent::Pre, run, None);
    }

    fn crit_chance(&mut self, run: &mut Running, chance: f32) -> f32 {
        self.set(additional::CRIT_CHANCE, chance);
        let now = self.raise(DamageEvent::CritChance, run, Some(chance)).unwrap_or(chance);
        self.set(additional::CRIT_CHANCE, now);
        self.flags(|a, _| if a.sneak_attack { flag::SNEAK_ATTACK } else { 0 });
        now
    }

    fn crit_damage(&mut self, run: &mut Running, bonus: f32) -> f32 {
        self.flags(|_, _| flag::CRITICAL);
        self.set(additional::CRIT_DAMAGE, bonus);
        let now = self.raise(DamageEvent::CritDamage, run, Some(bonus)).unwrap_or(bonus);
        self.set(additional::CRIT_DAMAGE, now);
        now
    }

    fn dt_get(&mut self, run: &mut Running, dt: f32) -> f32 {
        self.set(additional::DT, dt);
        let now = self.raise(DamageEvent::DtGet, run, Some(dt)).unwrap_or(dt);
        self.flags(|a, rt| {
            let out = rt.game.extra.get(&a.target).is_some_and(|e| e.weapon_out);
            (if a.blocking { flag::TARGET_BLOCKING } else { 0 }) | (if out { flag::TARGET_WEAPON_OUT } else { 0 })
        });
        now
    }

    fn dt_calc(&mut self, run: &mut Running, dt: f32, dr: f32) -> f32 {
        self.set(additional::DT, dt);
        self.set(additional::DR, dr / 100.0);
        let now = self.raise(DamageEvent::DtCalc, run, Some(dt)).unwrap_or(dt);
        self.set(additional::DT, now);
        now
    }

    fn after_armour(&mut self, run: &mut Running) {
        self.flags(|_, _| flag::ARMOUR_PENETRATED);
        // No multiplier is applied here yet (the weapon vector of type 3, §3.1).
        self.set(additional::AFTER_ARMOUR, 1.0);
        self.raise(DamageEvent::AfterArmour, run, None);
    }
}
