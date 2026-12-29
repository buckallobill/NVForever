//! Runtime name-only script functions, separate from the opcode catalogue.

use super::{lookup_alias, lookup_name, Ctx, Kind};
use crate::game::Game;
use fnv_sim::FormId;
use fnv_script::{
    table::{FunctionTable, ParamEnc, CONSOLE_OPCODE_BASE},
    vm::{ArgValue, Value, XVal},
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SignatureId(u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParamKind {
    Int,
    Number,
    Form,
    Ref,
    Text,
    ActorValue,
    Any,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
    pub optional: bool,
}

#[derive(Clone, Debug)]
pub struct Signature {
    pub params: Vec<Param>,
    pub returns: ParamKind,
}

impl Signature {
    pub fn check_args(&self, args: &[XVal]) -> Result<(), String> {
        if args.len() > self.params.len() {
            return Err("too many arguments".into());
        }
        for (i, param) in self.params.iter().enumerate() {
            match args.get(i) {
                None if param.optional => {}
                Some(value) if param.kind.accepts(value) => {}
                Some(XVal::Ref(0)) if param.optional => {}
                _ => return Err(format!("invalid or missing argument {}", param.name)),
            }
        }
        Ok(())
    }
}

impl ParamKind {
    pub fn accepts(self, value: &XVal) -> bool {
        match (self, value) {
            (Self::Any, XVal::Num(_) | XVal::Ref(_) | XVal::Str(_)) => true,
            (Self::Int, XVal::Num(n)) => {
                n.is_finite()
                    && n.fract() == 0.0
                    && *n >= f64::from(i32::MIN)
                    && *n <= f64::from(i32::MAX)
            }
            (Self::Number, XVal::Num(n)) => n.is_finite(),
            (Self::Form | Self::Ref, XVal::Ref(_)) | (Self::Text, XVal::Str(_)) => true,
            (Self::ActorValue, XVal::Str(name)) => super::av_by_name(name).is_some(),
            _ => false,
        }
    }
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

const MAX_FUNCTIONS_PER_MOD: usize = 64;
const MAX_FUNCTION_PARAMS: usize = 16;
const MAX_IDENTIFIER_BYTES: usize = 64;

/// A code-mod name has no opcode. Static aliases continue to use FunctionTable.
#[derive(Default)]
pub struct Registry {
    by_name: BTreeMap<String, Kind>,
    signatures: BTreeMap<SignatureId, Signature>,
    next_id: u32,
}

impl Registry {
    pub fn by_name(&self, table: &FunctionTable, name: &str) -> Option<Kind> {
        lookup_alias(table, name)
            .copied()
            .or_else(|| self.by_name.get(&name.to_ascii_lowercase()).copied())
    }

    pub fn register(
        &mut self,
        table: &FunctionTable,
        mod_index: usize,
        prefix: &str,
        name: &str,
        signature: Signature,
    ) -> Result<u32, String> {
        if name.len() > MAX_IDENTIFIER_BYTES
            || signature.params.len() > MAX_FUNCTION_PARAMS
            || signature
                .params
                .iter()
                .any(|p| p.name.len() > MAX_IDENTIFIER_BYTES)
        {
            return Err("code-mod function signature exceeds the registration limits".into());
        }
        if self.by_name.values().filter(|kind| {
            matches!(kind, Kind::CodeMod { mod_index: index, .. } if *index == mod_index)
        }).count() >= MAX_FUNCTIONS_PER_MOD {
            return Err("code-mod function registration limit reached".into());
        }
        let lower = name.to_ascii_lowercase();
        if !identifier(prefix)
            || !identifier(name)
            || !lower.starts_with(&prefix.to_ascii_lowercase())
        {
            return Err(
                "function name must be a script identifier starting with the mod's function-prefix"
                    .into(),
            );
        }
        if lookup_name(name).is_some()
            || table.by_name(name).is_some()
            || table.unnumbered.contains_key(&lower)
            || self.by_name.contains_key(&lower)
        {
            return Err(format!("function {name} is already defined"));
        }
        if signature
            .params
            .iter()
            .any(|param| !identifier(&param.name))
        {
            return Err("parameter names must be script identifiers".into());
        }
        let fn_id = self.next_id;
        self.next_id = fn_id.checked_add(1).ok_or("function IDs exhausted")?;
        let sig = SignatureId(fn_id);
        self.signatures.insert(sig, signature);
        self.by_name.insert(
            lower,
            Kind::CodeMod {
                mod_index,
                fn_id,
                sig,
            },
        );
        Ok(fn_id)
    }

    pub fn signature(&self, id: SignatureId) -> Option<&Signature> {
        self.signatures.get(&id)
    }

    pub fn has_mod(&self, index: usize) -> bool {
        self.by_name
            .values()
            .any(|kind| matches!(kind, Kind::CodeMod { mod_index, .. } if *mod_index == index))
    }

    pub fn remove_mod(&mut self, index: usize) {
        self.by_name.retain(|_, kind| {
            if let Kind::CodeMod { mod_index, sig, .. } = kind {
                if *mod_index == index {
                    self.signatures.remove(sig);
                    return false;
                }
            }
            true
        });
    }
}

/// How a runtime's error starts for a name none of its code mods has.
pub const UNKNOWN_FUNCTION: &str = "unknown code-mod function ";

/// An attached runtime services explicit name-only calls from the script VM.
pub trait Runtime: Send + Sync {
    /// Whether a code mod has a function of this name now; `true` when the runtime cannot
    /// tell, so that nothing is reported on a guess.
    fn knows(&self, _game: &Game<'_>, _name: &str) -> bool {
        true
    }

    fn gameplay_stage(&self, _game: &mut Game<'_>, _dt: Option<f32>) {}

    fn hook(&self, _game: &mut Game<'_>, _hook: crate::code_mod::Hook, value: f64) -> f64 {
        value
    }

    fn call(
        &self,
        game: &mut Game<'_>,
        name: &str,
        ctx: &Ctx,
        args: Vec<XVal>,
    ) -> Result<XVal, String>;
}

/// Dispatch a resolved name with the VM's extended values and call context.
/// A code-mod target is delegated to the caller's runtime.
impl Game<'_> {
    pub fn set_code_mod_runtime(&mut self, runtime: Option<std::sync::Arc<dyn Runtime>>) {
        self.scene.track_code_mod_transitions(runtime.is_some());
        self.code_mod_events = runtime.as_ref().map(|_| Default::default());
        self.code_mod_runtime = runtime;
    }

    /// Code mods are installed: one switched on during this game may answer a name that
    /// nothing answers now, so a handler registered by such a name is kept (#9501).
    pub fn expect_code_mods(&mut self) {
        self.code_mods_may_attach = true;
    }

    /// Dispatch extender gameplay operations through the audited in-memory
    /// handlers. The unrestricted legacy dispatcher also has disk and
    /// script-loading commands, so it is outside this API.
    pub fn invoke_gameplay_extender(
        &mut self,
        name: &str,
        ctx: &Ctx,
        args: &[XVal],
    ) -> Option<Result<XVal, String>> {
        let name = name.to_ascii_lowercase();
        let subject = ctx.on.or(ctx.self_ref);
        if let Err(error) = validate_extender_numbers(&self.data.table, &name, args) {
            return Some(Err(error));
        }
        // A ready square can have no LAND. A script must still check for support.
        if name == "getcollisionready" {
            let [XVal::Num(x), XVal::Num(y), XVal::Num(margin)] = args else {
                return Some(Err("GetCollisionReady takes x y margin".into()));
            };
            if subject.is_some() || !(*x as f32).is_finite() || !(*y as f32).is_finite()
                || !(0.0..=4096.0).contains(margin)
            {
                return Some(Err("GetCollisionReady needs finite coordinates, margin 0..4096 and no target".into()));
            }
            let ready = crate::phys_ask::collision_ready([*x as f32, *y as f32], *margin as f32);
            return Some(Ok(XVal::Num(f64::from(u8::from(ready)))));
        }
        // Relative to the local player, for one streaming pass. No world or remote target.
        if name == "requestcollisionahead" {
            let [XVal::Num(dx), XVal::Num(dy)] = args else {
                return Some(Err("RequestCollisionAhead takes dx dy".into()));
            };
            if subject.is_some() || !(0.0..=8192.0).contains(&dx.hypot(*dy)) {
                return Some(Err("RequestCollisionAhead needs a finite offset within 8192 units and no target".into()));
            }
            let queued = crate::phys_ask::request_collision_ahead([*dx as f32, *dy as f32]);
            return Some(Ok(XVal::Num(f64::from(u8::from(queued)))));
        }
        if let Some(result) = self.player_view_call(&name, args) {
            return Some(result);
        }
        // Takes the player's weapon out where the player could, once: not a script's hold.
        if name == "setweaponout" {
            return Some(self.code_mod_weapon_out(subject, args));
        }
        // Ends the actor's special idle, as PlayIdle (callable already) starts one.
        if name == "stopidle" {
            let Some(actor) = subject else {
                return Some(Err("StopIdle needs an actor".to_string()));
            };
            self.stop_idle(actor);
            return Some(Ok(XVal::from_value(Value::ZERO)));
        }
        // As the gameplay query in nvse_showoff5, and a code mod's own prompt counts too.
        if name == "getisactivationpromptshown" {
            let shown = self
                .senses
                .any_prompt_shown
                .or(self.senses.activation_prompt_shown)
                .unwrap_or(self.senses.crosshair_ref.is_some())
                && self.menu.is_none();
            return Some(Ok(XVal::Num(f64::from(u8::from(shown)))));
        }
        // Whether this machine's own player aims: the aim control as the game takes it, held or
        // toggled, with a gun out.
        if name == "isaiming" {
            if subject.is_some_and(|actor| actor != fnv_sim::FormId::PLAYER_REF) {
                return Some(Err("IsAiming answers for the player only".to_string()));
            }
            return Some(Ok(XVal::Num(f64::from(u8::from(self.jip2.told.aiming)))));
        }
        // JIP mode 0 reads this machine's player, including on a co-op guest.
        if name == "getdebugmodestate" {
            if subject.is_some_and(|actor| actor != FormId::PLAYER_REF) {
                return Some(Err("GetDebugModeState answers for the player only".to_string()));
            }
            if !matches!(args, [XVal::Num(n)] if *n == 0.0) {
                return Some(Err("GetDebugModeState expects only mode 0 (god mode)".to_string()));
            }
            return Some(Ok(XVal::Num(f64::from(u8::from(self.toggles.god_mode)))));
        }
        // Whether this machine's own player holds one of the game's controls, as they bound it,
        // on the keyboard, the mouse or a controller. Reading only: none of the functions that
        // press or disable a control is here.
        if name == "iscontrolpressed" {
            if subject.is_some_and(|actor| actor != fnv_sim::FormId::PLAYER_REF) {
                return Some(Err("IsControlPressed answers for the player only".to_string()));
            }
            let control = match args {
                [XVal::Num(n)] if n.fract() == 0.0 && (0.0..crate::script_input::CONTROLS as f64).contains(n) => *n as usize,
                _ => return Some(Err("IsControlPressed expects one control number, 0 to 27".to_string())),
            };
            let held = !self.in_menu() && self.input.control_played(control);
            return Some(Ok(XVal::Num(f64::from(u8::from(held)))));
        }
        // What the player has a control on, and a key's name: for a mod's own text about it.
        // Reading only, as above.
        if name == "getcontrol" || name == "getkeyname" {
            let whole = |a: &XVal| matches!(a, XVal::Num(n) if n.fract() == 0.0 && (0.0..=511.0).contains(n));
            if subject.is_some_and(|actor| actor != fnv_sim::FormId::PLAYER_REF)
                || !(1..=if name == "getcontrol" { 2 } else { 1 }).contains(&args.len())
                || !args.iter().all(whole)
            {
                return Some(Err(format!("{name} takes whole numbers and answers for the player only")));
            }
            return crate::script_input::call(&mut self.input, &name, args).map(Ok);
        }
        // Whether the actor lies knocked down or knocked out, from its fall until it is up
        // again, or is dead: `GetIsRagdolled` as scripts have it.
        if name == "getisragdolled" {
            let Some(actor) = subject else {
                return Some(Err("GetIsRagdolled needs an actor".to_string()));
            };
            let down = self.knockout(actor).is_some() || self.is_dead(actor);
            return Some(Ok(XVal::Num(f64::from(u8::from(down)))));
        }
        // Use the same decision as native passenger pickup and cell changes.
        if name == "istoldtowait" {
            let Some(actor) = subject.filter(|&id| super::misc::is_actor_ref(self, id)) else {
                return Some(Err("IsToldToWait needs an actor".to_string()));
            };
            if !args.is_empty() {
                return Some(Err("IsToldToWait takes no arguments".to_string()));
            }
            if self.coop_guest {
                return Some(Err("IsToldToWait requires the host's game".to_string()));
            }
            return Some(Ok(XVal::Num(f64::from(u8::from(self.told_to_wait(actor))))));
        }
        // [design] The guest a companion follows, by its stand-in here; 0 for the host's own.
        // A number, as a mod gets every reference it compares this with.
        if name == "getcoopleader" {
            let Some(actor) = subject else {
                return Some(Err("GetCoopLeader needs an actor".to_string()));
            };
            if !args.is_empty() {
                return Some(Err("GetCoopLeader takes no arguments".to_string()));
            }
            if self.coop_guest {
                return Some(Err("GetCoopLeader: only the host's game knows who leads whom".to_string()));
            }
            let leader = self.follow_target(actor);
            return Some(Ok(XVal::Num(if leader == FormId::PLAYER_REF { 0.0 } else { f64::from(leader.0) })));
        }
        // Whether the player's interaction with the reference is turned off, by a script or
        // a mod. The setter needs the calling mod's instance and is answered in the host.
        if name == "getinteractiondisabled" {
            let Some(target) = subject else {
                return Some(Err("GetInteractionDisabled needs a reference".to_string()));
            };
            return Some(Ok(XVal::Num(f64::from(u8::from(self.gaps.interaction_off(target))))));
        }
        if let Some(result) = call_vehicle_custom(self, &name, args) {
            return Some(result);
        }
        // [design] Admit only the Pip-Boy toggle from this family. Its existing
        // handler updates the menu and queues the engine request together.
        if name == "togglepipboy" && !matches!(args, [] | [XVal::Num(_)]) {
            return Some(Err("TogglePipBoy expects one optional numeric tab".into()));
        }
        (crate::ext_calls::EXTENDER.gameplay_call)(self, &name, subject, args)
    }

    /// A code mod's `SetWeaponOut` (`script.call`), for this machine's player only. 1 files
    /// one draw as by the player's own key: unlike a script's it holds nothing drawn, and
    /// it is dropped where the player could not draw ([`Game::take_draw_ask`]). 0 is
    /// HolsterWeapon [design].
    fn code_mod_weapon_out(&mut self, subject: Option<FormId>, args: &[XVal]) -> Result<XVal, String> {
        if subject != Some(FormId::PLAYER_REF) {
            return Err("SetWeaponOut from a code mod works on the player only".to_string());
        }
        if matches!(args.first(), Some(XVal::Num(n)) if *n == 0.0) {
            return (crate::ext_calls::EXTENDER.gameplay_call)(self, "holsterweapon", subject, &[]).unwrap_or(Ok(XVal::Num(0.0)));
        }
        self.hud.draw_ask = true;
        Ok(XVal::Num(0.0))
    }

    /// Take the code mods' ask to draw the player's weapon: true when one is filed and the
    /// player is alive, conscious, unrestrained and in no menu or conversation. A refused
    /// ask is gone, not kept for later. The engine checks what only it knows (controls
    /// off, seats, mounts, V.A.T.S.).
    pub fn take_draw_ask(&mut self) -> bool {
        std::mem::take(&mut self.hud.draw_ask)
            && !self.in_menu()
            && !self.extra.get(&FormId::PLAYER_REF).is_some_and(|e| e.dead || e.restrained || e.out_cold())
    }

    /// The mod-callable camera view (`camera.set_pov` / `camera.get_pov` in the Luau host):
    /// `ToggleFirstPerson 1/0` asks the engine for first or third person (the same ask the
    /// NVSE function makes, taken in `nvf_play::control::tell_scripts`). The getter is the
    /// ordinary `IsPC1stPerson`, which reads the view the engine last showed, so a view
    /// asked for this frame reads back from the next. `SetNextHolsterSpeed speed` files how
    /// fast the player's next holster plays, taken at the same place. `SetCameraEase seconds
    /// [keep_aim]` makes the view's next jumps moves (`nvf_play::view_ease`), and
    /// `SetViewKeyEase seconds` every later first/third change, 0 ending that.
    /// `SetKnockdownView 1` lets the mod's camera layers have the view while the player lies knocked
    /// down and gets up, for as long as one of them gives a place; 0 ends that.
    /// `SetRideLean into [up flick accel]` limits how fast the ridden bike's lean moves, in degrees a
    /// second (and a second squared), `into` 0 for no limit; `SetRideRebound share` takes that share
    /// of the damping off after a hard landing. `SetRideWobble from full` sets the first and
    /// full-strength impact speeds for all ridden bikes (0 < from < full <= 10000).
    /// `SetRideWobble 0` cancels it. `GetRideLandingSpeed` reads how fast the bike the player is on
    /// came down at its last touchdown, units a second, 0 while it is in the air. `SetRideRider roll [hips level]` sets the bike rider's
    /// pose in a turn: degrees of torso roll into it at full lean (1.5 unasked, below 0 out of it), units the hips move to the
    /// inside, and the share of the bike's bank the head is held level against (1 unasked, all of it).
    /// `SetRideHandling accel [turnG turnSpeed fall lift air land slide regrip burn lean kick]` changes how ridden bikes handle,
    /// each 0 leaving the engine's own: a share of its acceleration; the most sideways g in a turn and
    /// the speed (units a second) from which it is there; the degrees of wheelie or stoppie that throw
    /// the rider, on the ground only; the degrees a second a held wheelie rises (above 0 a wheel lifts
    /// only with full throttle and the stick held back, which on keys is Run, and Sneak leans forward); a share of the air controls and spin
    /// (up to 1.5; above 1 only a flip turns faster, sideways it stays at the engine's own fastest); and the
    /// degrees off the ground a touchdown survives; the seconds the rear takes to let go under the handbrake,
    /// and to grip again after it; and the radians a second the rear swings round in a burnout, gas and
    /// brake held together at little speed; the degrees of lean at most in a turn (40 unasked, never more than 55); and the
    /// handbrake's swing as a share of the engine's own.
    fn player_view_call(&mut self, name: &str, args: &[XVal]) -> Option<Result<XVal, String>> {
        match name {
            "togglefirstperson" => {
                let first = match args.first() {
                    Some(XVal::Num(n)) => *n != 0.0,
                    None => true,
                    Some(_) => return Some(Err("ToggleFirstPerson takes 0 or 1".to_string())),
                };
                self.gaps.view_request = Some(first);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setcameraease" => {
                let seconds = match args.first() {
                    Some(XVal::Num(n)) if n.is_finite() && *n > 0.0 => *n as f32,
                    _ => return Some(Err("SetCameraEase takes seconds above 0".to_string())),
                };
                let keep_aim = matches!(args.get(1), Some(XVal::Num(n)) if *n != 0.0);
                self.gaps.ease_request = Some((seconds, keep_aim));
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setknockdownview" => {
                match args.first() {
                    Some(XVal::Num(n)) if n.is_finite() => self.gaps.knockdown_view = *n != 0.0,
                    _ => return Some(Err("SetKnockdownView takes 0 or 1".to_string())),
                }
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setviewkeyease" => {
                let seconds = match args.first() {
                    Some(XVal::Num(n)) if n.is_finite() && *n >= 0.0 => *n as f32,
                    _ => return Some(Err("SetViewKeyEase takes seconds, 0 for none".to_string())),
                };
                self.gaps.view_key_ease_request = Some(seconds);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setridelean" => {
                let mut limits = [0.0_f32; 4];
                let most = [720.0, 720.0, 720.0, 20000.0];
                for (i, (limit, most)) in limits.iter_mut().zip(most).enumerate() {
                    match args.get(i) {
                        Some(XVal::Num(n)) if (0.0..=most).contains(n) => *limit = *n as f32,
                        None if i > 0 => {}
                        _ => return Some(Err("SetRideLean takes into [up flick 0..720] [accel 0..20000]".to_string())),
                    }
                }
                self.gaps.ride_lean_request = Some(limits);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setrideairborne" => {
                let aloft = match args.first() {
                    Some(XVal::Num(n)) if n.is_finite() => *n != 0.0,
                    _ => return Some(Err("SetRideAirborne takes 0 or 1".to_string())),
                };
                self.gaps.ride_airborne_request = Some(aloft);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setridewaittext" => {
                let text = match args.first() {
                    Some(XVal::Str(text)) if text.chars().count() <= 160 => text.clone(),
                    _ => return Some(Err("SetRideWaitText takes a text of up to 160 characters".to_string())),
                };
                self.gaps.ride_wait_text_request = Some(text);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setridehandling" => {
                let mut handling = [0.0_f32; 12];
                let most = [1.5, 3.0, 5000.0, 180.0, 360.0, 1.5, 180.0, 3.0, 3.0, 6.0, 90.0, 3.0];
                for (i, (value, most)) in handling.iter_mut().zip(most).enumerate() {
                    match args.get(i) {
                        Some(XVal::Num(n)) if (0.0..=most).contains(n) => *value = *n as f32,
                        None if i > 0 => {}
                        _ => return Some(Err("SetRideHandling takes accel 0..1.5 [turnG 0..3 turnSpeed 0..5000 fall 0..180 lift 0..360 air 0..1.5 land 0..180 slide 0..3 regrip 0..3 burn 0..6 lean 0..90 kick 0..3]".to_string())),
                    }
                }
                self.gaps.ride_handling_request = Some(handling);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setriderider" => {
                let mut style = [0.0_f32, 0.0, 1.0];
                for (i, (value, most)) in style.iter_mut().zip([45.0, 20.0, 1.0]).enumerate() {
                    let least = if i == 0 { -most } else { 0.0 };
                    match args.get(i) {
                        Some(XVal::Num(n)) if (least..=most).contains(n) => *value = *n as f32,
                        None if i > 0 => {}
                        _ => return Some(Err("SetRideRider takes roll -45..45 [hips 0..20] [level 0..1]".to_string())),
                    }
                }
                self.gaps.ride_rider_request = Some(style);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setridewobble" => {
                let usage = "SetRideWobble takes 0 or 0 < from < full <= 10000";
                let limits = match args {
                    [XVal::Num(from)] if *from == 0.0 => [0.0; 2],
                    [XVal::Num(from), XVal::Num(full)]
                        if (0.0..=10000.0).contains(from) && (0.0..=10000.0).contains(full) =>
                    {
                        let pair = [*from as f32, *full as f32];
                        if *from == 0.0 {
                            [0.0; 2]
                        } else if pair[0] > 0.0 && pair[0] < pair[1] {
                            pair
                        } else {
                            return Some(Err(usage.to_string()));
                        }
                    }
                    _ => return Some(Err(usage.to_string())),
                };
                self.gaps.ride_wobble_clear |= limits[0] == 0.0;
                self.gaps.ride_wobble_owner = None;
                self.gaps.ride_wobble_request = Some(limits);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "getridelandingspeed" => Some(match args {
                [] => Ok(XVal::Num(f64::from(self.gaps.ride_landing_speed))),
                _ => Err("GetRideLandingSpeed takes nothing".to_string()),
            }),
            "setriderebound" => {
                let share = match args.first() {
                    Some(XVal::Num(n)) if (0.0..=1.0).contains(n) => *n as f32,
                    _ => return Some(Err("SetRideRebound takes a share, 0 to 1".to_string())),
                };
                self.gaps.ride_rebound_request = Some(share);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            "setnextholsterspeed" => {
                let speed = match args.first() {
                    Some(XVal::Num(n)) if n.is_finite() && *n > 0.0 => *n as f32,
                    _ => return Some(Err("SetNextHolsterSpeed takes a speed above 0".to_string())),
                };
                self.gaps.holster_speed_request = Some(speed);
                Some(Ok(XVal::from_value(Value::ZERO)))
            }
            _ => None,
        }
    }

    pub fn invoke_named<E>(
        &mut self,
        name: &str,
        kind: Kind,
        ctx: &Ctx,
        args: Vec<XVal>,
        code_mod: impl FnOnce(&mut Self, usize, u32, SignatureId, &Ctx, Vec<XVal>) -> Result<XVal, E>,
    ) -> Result<XVal, E>
    where
        E: From<String>,
    {
        match kind {
            Kind::CodeMod {
                mod_index,
                fn_id,
                sig,
            } => code_mod(self, mod_index, fn_id, sig, ctx, args),
            Kind::NoOp(_) => Ok(XVal::from_value(Value::ZERO)),
            Kind::Stub(_) => Err(format!("{name} is unavailable").into()),
            Kind::Impl(f) => {
                let mut ctx = ctx.clone();
                ctx.opcode = static_opcode(&self.data.table, name).unwrap_or(0);
                if ctx.opcode == 0x1025
                    && args.get(1).is_some_and(|arg| match arg {
                        XVal::Num(n) => !(1.0..=1024.0).contains(n),
                        _ => true,
                    })
                {
                    return Err("placement count must be between 1 and 1024"
                        .to_string()
                        .into());
                }
                let args = args
                    .into_iter()
                    .enumerate()
                    .map(|(i, value)| script_arg(&self.data.table, ctx.opcode, i, value))
                    .collect::<Result<Vec<_>, _>>()?;
                let value = super::without_unread(|| f(self, &ctx, &super::Args(&args)));
                value.map(XVal::from_value).map_err(E::from)
            }
        }
    }
}

fn static_opcode(table: &FunctionTable, name: &str) -> Option<u16> {
    table.by_name(name).or_else(|| {
        super::registry()
            .iter()
            .find(|(_, n, _)| n.eq_ignore_ascii_case(name))
            .map(|entry| entry.0)
    })
}

#[derive(Debug, Eq, PartialEq)]
pub enum Capability {
    Gameplay,
    Session,
    Console,
}

/// Resolve aliases before classifying them. Console handlers include entries
/// that have no script implementation and would otherwise appear unknown.
pub fn capability(table: &FunctionTable, name: &str) -> Capability {
    let opcode = static_opcode(table, name);
    let function = opcode.and_then(|op| table.get(op));
    let lower = name.to_ascii_lowercase();
    let canonical = function
        .map(|f| f.name.as_str())
        .or_else(|| table.unnumbered.get(&lower).map(|f| f.name.as_str()))
        .unwrap_or(name)
        .to_ascii_lowercase();
    if matches!(
        opcode,
        Some(0x115E | 0x127B | 0x1217 | 0x11B5 | 0x1270 | 0x10E7)
    ) || matches!(
        canonical.as_str(),
        "autosave"
            | "save"
            | "quicksave"
            | "quickload"
            | "con_save"
            | "con_loadgame"
            | "con_quitgame"
            | "savegame"
            | "load"
            | "loadgame"
            | "quit"
            | "quitgame"
            | "qqq"
            | "exit"
            | "exitgame"
            | "systemsave"
            | "forcesave"
            | "enableloadingmenu"
            | "setinchargen"
    ) {
        return Capability::Session;
    }
    if opcode.is_some_and(|op| op >= CONSOLE_OPCODE_BASE)
        || function.is_some_and(|f| f.console_only)
        || super::lookup_console(&canonical).is_some()
        || super::console::lookup(&canonical).is_some()
        || super::console::ENGINE_WORDS
            .iter()
            .any(|word| word.eq_ignore_ascii_case(&canonical))
        || canonical.starts_with("con_")
        || canonical == "dumplevlist"
    {
        return Capability::Console;
    }
    Capability::Gameplay
}

#[derive(Clone, Copy)]
enum NumberTarget {
    Float,
    Signed,
    SignedByte,
    Unsigned,
    Short,
}

impl NumberTarget {
    fn accepts(self, n: f64) -> bool {
        if !n.is_finite() {
            return false;
        }
        let range = match self {
            Self::Float => return (n as f32).is_finite(),
            Self::SignedByte => f64::from(i8::MIN)..=f64::from(i8::MAX),
            Self::Signed => f64::from(i32::MIN)..=f64::from(i32::MAX),
            Self::Unsigned => 0.0..=f64::from(u32::MAX),
            Self::Short => 0.0..=f64::from(u16::MAX),
        };
        n.fract() == 0.0 && range.contains(&n)
    }
}

fn static_number_target(table: &FunctionTable, opcode: u16, index: usize) -> NumberTarget {
    use NumberTarget::*;
    let function = table.get(opcode);
    let name = function.map_or("", |f| f.name.as_str());
    // These receiving types differ from the catalogue's generic parameter
    // kinds. The original bytecode dispatcher still uses its own conversions.
    match (name, index) {
        ("SetFactionRank" | "AddToFaction", 1) => SignedByte,
        ("GetQuestVariable" | "GetScriptVariable", 1)
        | ("AddItemToLeveledList", 2 | 3)
        | (
            "MenuMode"
            | "GetActorValue"
            | "GetBaseActorValue"
            | "GetPermanentActorValue"
            | "GetIsSex"
            | "GetIsObjectType"
            | "GetPCIsSex"
            | "SexChange"
            | "IsPlayerTagSkill"
            | "SetPlayerTagSkill"
            | "GetPCMiscStat"
            | "ModPCMiscStat"
            | "SetCriticalStage"
            | "IsInCriticalStage"
            | "IsWeaponSkillType"
            | "GetVATSValue"
            | "GetIsAlignment"
            | "GetIsCreatureType",
            0,
        ) => Short,
        (
            "ShowBlackJackMenuParams" | "ShowRouletteMenuParams" | "ShowSlotMachineMenuParams",
            1..=3,
        )
        | ("TriggerScreenSplatter" | "TriggerScreenBlood", 0) => Unsigned,
        ("GetIsUsedItemType", 0) | ("ShowCaravanMenu", 1) | ("RemoveAllItems", 3) => Signed,
        (
            "SetActorValue" | "ModActorValue" | "ForceActorValue" | "DamageActorValue"
            | "RestoreActorValue" | "ModPCMiscStat",
            1,
        ) => Float,
        _ if function
            .and_then(|f| f.params.get(index))
            .is_some_and(|p| p.kind == "int") =>
        {
            Signed
        }
        _ => Float,
    }
}

fn validate_extender_numbers(
    table: &FunctionTable,
    name: &str,
    args: &[XVal],
) -> Result<(), String> {
    use NumberTarget::*;
    let Some(function) = table.unnumbered.get(name) else {
        return Ok(());
    };
    let canonical = function.name.to_ascii_lowercase();
    for (index, value) in args.iter().enumerate() {
        let XVal::Num(n) = value else { continue };
        let target = match (canonical.as_str(), index) {
            ("addnpctoleveledlist", 0 | 1) => Unsigned,
            ("addnpctoleveledlist" | "addcreaturetoleveledlist" | "leveledlistaddform", 2)
            | ("leveledlistaddform", 3)
            | ("setnthlevitemcount" | "setnthlevitemlevel", 2) => Short,
            _ => match function.params.get(index).map(|p| p.kind.as_str()) {
                Some("int") => Signed,
                Some("form" | "reference") => Unsigned,
                _ => Float,
            },
        };
        if !target.accepts(*n) {
            return Err(format!("invalid numeric argument {}", index + 1));
        }
    }
    Ok(())
}

fn script_arg(
    table: &FunctionTable,
    opcode: u16,
    index: usize,
    value: XVal,
) -> Result<ArgValue, String> {
    let target = static_number_target(table, opcode, index);
    if matches!(target, NumberTarget::SignedByte) && !matches!(value, XVal::Num(_)) {
        return Err(format!("invalid argument {}", index + 1));
    }
    match (table.param_enc(opcode, index), value) {
        (ParamEnc::Enum(kind), XVal::Str(name)) => {
            let code = if kind == "actor_value" {
                super::av_by_name(&name)
            } else {
                table.enums.get(&kind).and_then(|values| {
                    values
                        .iter()
                        .find(|(_, value)| value.eq_ignore_ascii_case(&name))
                        .map(|(code, _)| *code)
                })
            };
            code.map(ArgValue::Enum)
                .ok_or_else(|| format!("unknown {kind} {name}"))
        }
        (ParamEnc::Enum(_), XVal::Num(n)) if n.fract() == 0.0 && (0.0..=65535.0).contains(&n) => {
            Ok(ArgValue::Enum(n as u16))
        }
        (ParamEnc::Axis, XVal::Str(axis))
            if axis.len() == 1
                && matches!(axis.as_bytes()[0].to_ascii_uppercase(), b'X'..=b'Z') =>
        {
            Ok(ArgValue::Axis(char::from(
                axis.as_bytes()[0].to_ascii_uppercase(),
            )))
        }
        (ParamEnc::Enum(_) | ParamEnc::Axis, _) => Err(format!("invalid argument {}", index + 1)),
        (_, XVal::Str(s)) => Ok(ArgValue::Str(s)),
        (_, XVal::Num(n)) if target.accepts(n) => Ok(ArgValue::Value(Value::Num(n))),
        (_, XVal::Ref(r)) if !target.accepts(f64::from(r)) => {
            Err(format!("invalid numeric argument {}", index + 1))
        }
        (_, XVal::Ref(r)) => Ok(ArgValue::Value(Value::Ref(r))),
        (_, _) => Err(format!("invalid argument {}", index + 1)),
    }
}

fn xval_u32(val: Option<&XVal>) -> Option<u32> {
    match val? {
        XVal::Ref(r) => Some(*r),
        XVal::Num(n) if n.is_finite() && *n >= 0.0 && *n <= f64::from(u32::MAX) => Some(*n as u32),
        _ => None,
    }
}

fn xval_str(val: Option<&XVal>) -> Option<&str> {
    match val? {
        XVal::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

/// General gameplay extension functions callable via `script.call` from code mods
/// for owned-object theft reporting and live vehicle customization sync.
fn call_vehicle_custom(
    game: &mut Game<'_>,
    name: &str,
    args: &[XVal],
) -> Option<Result<XVal, String>> {
    match name {
        "reportownedtheft" => {
            let Some(owner_raw) = xval_u32(args.first()) else {
                return Some(Err("ReportOwnedTheft requires numeric/form owner id".into()));
            };
            let label = xval_str(args.get(1)).unwrap_or("vehicle");
            let witnesses = game.player_stole_from_owner(fnv_sim::FormId(owner_raw), label);
            Some(Ok(XVal::Num(witnesses as f64)))
        }
        "setvehiclecustomization" => {
            let Some(target) = xval_str(args.first()) else {
                return Some(Err("SetVehicleCustomization requires target string".into()));
            };
            let owner_kind = xval_str(args.get(1)).unwrap_or("none");
            let owner_id = xval_u32(args.get(2)).unwrap_or(0);
            let engine_stage = xval_u32(args.get(3)).unwrap_or(0).min(2) as u8;
            let bobble_asset = xval_str(args.get(4)).unwrap_or("");
            let bobble_marker = xval_str(args.get(5)).unwrap_or("");
            let armor_tier = xval_u32(args.get(6)).unwrap_or(0).min(3) as u8;
            let storage_tier = xval_u32(args.get(7)).unwrap_or(0).min(3) as u8;
            if game.vehicle_custom_cmds.len() < 128 {
                game.vehicle_custom_cmds.push(crate::game::VehicleCustomCmd {
                    target: target.to_owned(),
                    owner_kind: owner_kind.to_owned(),
                    owner_id,
                    engine_stage,
                    bobble_asset: bobble_asset.to_owned(),
                    bobble_marker: bobble_marker.to_owned(),
                    armor_tier,
                    storage_tier,
                });
            }
            Some(Ok(XVal::Num(1.0)))
        }
        "setvehiclepaint" => {
            let Some(target) = xval_str(args.first()) else {
                return Some(Err("SetVehiclePaint requires target string".into()));
            };
            let color = xval_str(args.get(1)).unwrap_or("");
            let stage = xval_u32(args.get(2)).unwrap_or(1).clamp(0, 4) as u8;
            let material = xval_str(args.get(3)).unwrap_or("");
            let dir = xval_str(args.get(4)).unwrap_or("");
            if game.vehicle_paint_cmds.len() < 128 {
                game.vehicle_paint_cmds.push(crate::game::VehiclePaintCmd {
                    target: target.to_owned(),
                    color: color.to_owned(),
                    stage,
                    material: material.to_owned(),
                    dir: dir.to_owned(),
                });
            }
            Some(Ok(XVal::Num(1.0)))
        }
        _ => None,
    }
}
