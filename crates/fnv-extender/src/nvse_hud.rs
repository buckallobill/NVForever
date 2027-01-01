//! The HUD's script reads that need no menu, and the weapon-out functions (the peer's
//! split, hud1 and controls1; docs/spec-notes/ext-hud.md) [documented: their pages;
//! observed: hud1 and controls1 in the original game, 2026-10-27]. The engine takes the
//! weapon asks ([`HudState::weapon_asks`]) as it takes `gaps.view_request`.

use crate::traits::*;
use fnv_game::game::Game;
use fnv_script::vm::{ArrayKind, XKey, XVal};
use fnv_sim::FormId;
use std::collections::BTreeMap;
// This module's state in `Game` is defined in `fnv_game::ext_state` (#9648).
pub use fnv_game::ext_state::nvse_hud::HudState;
// Shared with the rules, so defined in `fnv_game::ext_state` (#9648).
pub use fnv_game::ext_state::nvse_hud::CORNER_SECONDS;
pub use fnv_game::ext_state::nvse_hud::HUD_ALL;

/// Frames a scripted draw or holster takes before IsWeaponOut changes [observed:
/// controls1, SetWeaponOut 1 reads 0 at 10 frames and 1 at 30; the draw after
/// HolsterWeapon reads 0 at 10 and 1 at 15; SetWeaponOut 0 reads 1 at 10 and 0 at 30.
/// 12 fits all three; hypothesis: the length is the animation's].
pub const WEAPON_FRAMES: u64 = 12;

fn num(args: &[XVal], k: usize, dflt: f64) -> f64 {
    match args.get(k) {
        Some(XVal::Num(x)) => *x,
        _ => dflt,
    }
}

fn list(g: &mut Game, items: Vec<XVal>) -> XVal {
    let entries = items.into_iter().enumerate().map(|(i, v)| (XKey::Num(i as f64), v)).collect();
    XVal::Array(g.ext.new_array(ArrayKind::List, entries))
}

/// What this module adds to `Game`.
pub trait NvseHudGame {
    fn notify_corner_message(&mut self, text: &str, icon: &str, seconds: f64);
}

impl NvseHudGame for Game<'_> {
    /// A corner message's handlers: ShowOff's `SetShowOffOnCornerMessageEventHandler`
    /// functions, then `ITR:OnCornerMessage`'s, both inside the call that queued it, for
    /// every message (MessageEx, MessageExAlt, the engine's own lines, `nvf-play`'s
    /// corner lines such as `AddItem`'s notice) [observed: o49e_quest_or_challenge_9041,
    /// both handlers' counts moved together, in the frame, for every message, MessageExAlt
    /// too (#9310)]. Does not touch `hud.corner_queue` (the engine syncs it from
    /// `CornerMessages::total()`). Nothing when no handler listens [design]. ShowOff's
    /// before ITR's [design: the capture counted both, not their order]. The text's codes
    /// are replaced first (`&PCName;`, `&sUActnVats;`), so a handler gets the words the
    /// corner shows [design, #11134: what the original hands them was not captured].
    fn notify_corner_message(&mut self, text: &str, icon: &str, seconds: f64) {
        let shown = text.contains('&').then(|| self.expand_shown_codes(text));
        let text = shown.as_deref().unwrap_or(text);
        self.showoff_corner_message(text, icon, seconds);
        self.itr_corner_message(text, icon, seconds);
        if self.handled(crate::nvse_showoff::ON_SHOW_CORNER_MESSAGE) {
            // [hypothesis] Use the displayed default when no icon was supplied.
            let icon = if icon.is_empty() { r"Interface\Icons\Message Icons\glow_message_vaultboy_neutral.dds" } else { icon };
            self.dispatch_event("ShowOff:OnShowCornerMessage", vec![XVal::Str(text.into()), XVal::Str(icon.into()), XVal::Str(String::new()), XVal::Num(seconds)], None);
        }
    }
}

/// The `Game` methods of this module that only this crate uses.
pub(crate) trait NvseHudOwn {
    fn queue_corner_message(&mut self, text: &str, icon: &str, seconds: f64);
    fn itr_corner_message(&mut self, text: &str, icon: &str, seconds: f64);
    fn count_corner_message(&mut self);
    fn hud_tick(&mut self);
    fn compass_hostiles(&self) -> Vec<(FormId, f32)>;
    fn weapon_change(&mut self, a: FormId, out: bool, ask_at_due: bool);
}

impl NvseHudOwn for Game<'_> {
    /// A corner message joins the queue (MessageEx, ShowMessage without a box)
    /// [documented: GetNumQueuedCornerMessages counts the one shown too; observed: hud1,
    /// three MessageEx calls raise the count by 3 in their frame].
    /// ShowOff's and ITR's corner-message handlers get it at once
    /// ([`NvseHudGame::notify_corner_message`]).
    fn queue_corner_message(&mut self, text: &str, icon: &str, seconds: f64) {
        self.notify_corner_message(text, icon, seconds);
        self.count_corner_message();
    }

    /// `ITR:OnCornerMessage`'s handlers for one corner message, run at once, inside the
    /// call that queued it, every message (a duplicate too) [observed:
    /// o48a_itr_corner_and_version_9040_9041: a counting handler's count rose by one in
    /// the frame of each MessageEx, MessageExAlt, a duplicate MessageEx and AddItem,
    /// before the call returned (#9310)]. A quest's notices are not corner messages: no
    /// handler ran for "Quest added" or "Quest FAILED" [observed:
    /// o49e_quest_or_challenge_9041; o48a's count at a quest's completion was the challenge
    /// line it also shows]. Six arguments: the text, the type, the icon path, the sound
    /// path, the seconds and the meta value [observed: ELMO 1.2.0's `ln_ELMO.txt` handler
    /// takes `string text, int type, string icon, string sound, float seconds, int meta`
    /// (#9041)]. The type and the meta value 0, and an icon or sound that is none `""`
    /// (ShowOff's `"<void>"`) [observed: o49e, MessageEx and MessageExAlt]. An item notice
    /// passes its icon and a sound in the original [observed: o49e, `player.AddItem f 7`:
    /// a 54-character icon path and a 15-character sound]; NVForever passes `""` for the
    /// sound, its corner lines carry none [design; which sound is not known]. Nothing when
    /// no handler listens.
    fn itr_corner_message(&mut self, text: &str, icon: &str, seconds: f64) {
        if !self.handled("itr:oncornermessage") {
            return;
        }
        let args = vec![XVal::Str(text.to_string()), XVal::Num(0.0), XVal::Str(icon.to_string()), XVal::Str(String::new()), XVal::Num(seconds), XVal::Num(0.0)];
        self.dispatch_event("ITR:OnCornerMessage", args, None);
    }

    /// Increment the corner-message queue count (and arm the headless fallback timer when
    /// unsynced), without running the handlers [design]. `MessageExAlt` counts with it and
    /// runs the handlers itself (`Game::notify_corner_message`), so a same-frame
    /// `GetNumQueuedCornerMessages` stays accurate.
    fn count_corner_message(&mut self) {
        if !self.hud.corner_queue_synced && self.hud.corner_queue == 0 {
            self.hud.corner_until = self.time + CORNER_SECONDS;
        }
        self.hud.corner_queue += 1;
    }

    /// Each frame (`Game::tick`): the shown corner message ends after its time, and the
    /// weapon changes due take effect.
    fn hud_tick(&mut self) {
        if !self.hud.corner_queue_synced && self.hud.corner_queue > 0 && self.time >= self.hud.corner_until {
            self.hud.corner_queue -= 1;
            self.hud.corner_until = self.time + CORNER_SECONDS;
        }
        if self.hud.weapon_due.is_empty() {
            return;
        }
        let frame = self.frame;
        let (due, wait): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut self.hud.weapon_due).into_iter().partition(|(_, (_, f, _))| *f <= frame);
        self.hud.weapon_due = wait;
        for (a, (out, _, ask)) in due {
            let was = self.extra.get(&a).is_some_and(|e| e.weapon_out);
            let already_fired = self.showoff.unholster_pending.remove(&a).is_some();
            if !was && out && !already_fired {
                self.showoff_on_weapon_unholster(a);
            } else if was && !out {
                self.showoff_on_weapon_holster(a);
            }
            self.script_weapon_out(a, out);
            if ask {
                self.hud.weapon_asks.push((a, out));
            }
        }
    }

    /// The actors fighting the player that the compass shows, nearest first, with their
    /// distance [documented: GetCompassHostiles; hypothesis: every loaded, enabled, living
    /// actor whose combat targets hold the player, at any range].
    fn compass_hostiles(&self) -> Vec<(FormId, f32)> {
        let Some(me) = fnv_game::awareness::position(self, FormId::PLAYER_REF) else { return Vec::new() };
        let mut out: Vec<(FormId, f32)> = self
            .awareness
            .actors
            .iter()
            .filter(|(&a, w)| w.state.in_combat() && w.targets.contains_key(&FormId::PLAYER_REF) && !self.is_dead(a) && self.world.is_enabled(a).unwrap_or(false))
            .filter_map(|(&a, _)| {
                let p = fnv_game::awareness::position(self, a)?;
                Some((a, ((p[0] - me[0]).powi(2) + (p[1] - me[1]).powi(2) + (p[2] - me[2]).powi(2)).sqrt()))
            })
            .collect();
        out.sort_by(|x, y| x.1.total_cmp(&y.1).then(x.0.cmp(&y.0)));
        out
    }

    /// Start a scripted draw or holster: IsWeaponOut changes [`WEAPON_FRAMES`] later.
    /// When starting an unholster immediately (`out && !ask_at_due`), dispatches
    /// `ShowOff:OnWeaponUnholster` at draw start while `IsWeaponOut` still reads `0`
    /// [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + ShowOffNVSE Plugin 184,
    /// 2026-11-23, GSDocMitchellHouse (0x00103DF9), 10 official base masters, probe
    /// `w1_3656_objectives_unholster_imod` (`Player.SetWeaponOut 0` /
    /// `Player.SetWeaponOut 1` armed with `Weap10mmPistol` `0x0000434F` and unarmed) in
    /// #3679].
    fn weapon_change(&mut self, a: FormId, out: bool, ask_at_due: bool) {
        if out && !ask_at_due {
            self.showoff_begin_unholster(a);
        } else if !out {
            self.showoff.unholster_pending.remove(&a);
        }
        let due = self.frame + WEAPON_FRAMES;
        self.hud.weapon_due.insert(a, (out, due, ask_at_due));
    }
}

/// The functions; `None` for any other name.
pub(crate) fn call(g: &mut Game, name: &str, subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let who = subject.unwrap_or(FormId::PLAYER_REF);
    let v = match name {
        // ---- the HUD ----
        "gethudvisibilityoverride" => XVal::Num(f64::from(g.hud.visibility)),
        // [observed: hud1, 3 reads back in its frame and the next]
        "sethudvisibilityoverride" => {
            g.hud.visibility = (num(args, 0, f64::from(HUD_ALL)) as i64) as u32;
            XVal::Num(0.0)
        }
        // Nothing shakes the HUD yet [observed: hud1 reads 0 at rest].
        "gethudshudderpower" => XVal::Num(0.0),
        // [documented: GetReticlePos, X Y Z, ar_Null when the spot is not valid] The point
        // the engine's crosshair ray hits; a headless run has none.
        "getreticlepos" => match g.senses.reticle.and_then(|r| r.point(fnv_game::functions::senses::RETICLE_REACH)) {
            Some(p) => {
                let items = p.iter().map(|&c| XVal::Num(f64::from(c))).collect();
                list(g, items)
            }
            None => XVal::Array(0),
        },
        // Body part location (0..=14) of the actor under the crosshair within optional
        // maxRange, else -1 [documented: GetReticleTargetLimb; observed: hud1 reads -1
        // with no actor; observed: 2026-11-23, GSDocMitchellHouse (0x00103DF9), Fallout:
        // New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30 (10 official base masters),
        // #3678 / PR #3679 probe `w1_3606_hit_3d_dir_and_base_damage`: pitching Player
        // Angle X across restrained Doc Mitchell reads 1 (Head), 0 (Torso), 10 (Right
        // Leg), and -1 on empty space / non-actor statics / above-head miss].
        "getreticletargetlimb" => {
            let range = num(args, 0, 0.0);
            let limb = g
                .senses
                .reticle
                .filter(|r| range <= 0.0 || r.hit.is_some_and(|d| f64::from(d) <= range))
                .and_then(|r| r.limb)
                .unwrap_or(-1);
            XVal::Num(f64::from(limb))
        }
        // ---- corner messages ----
        "getnumqueuedcornermessages" => XVal::Num(g.hud.corner_queue as f64),
        // [documented: GECK wiki ClearMessageQueue; observed: hud1, 0 in its frame and the next]
        "clearmessagequeue" => {
            g.hud.corner_queue = 0;
            g.hud.corner_clears += 1;
            g.hud.corner_clear_pending = true;
            g.hud.corner_clear_event_index = Some(g.events.len());
            g.note_notices.clear();
            XVal::Num(0.0)
        }
        // ---- the compass ----
        // `GetNumCompassHostiles [maxRange] [flags]`; no range, or 0, counts all
        // [documented; observed: hud1, a fighting NPC 500 units off counts 1, and 0 within
        // 100]. Flag 1 (no invisible actors) changes nothing: nothing is invisible to the
        // compass yet [hypothesis].
        "getnumcompasshostiles" => {
            let range = num(args, 0, 0.0);
            XVal::Num(g.compass_hostiles().iter().filter(|(_, d)| range <= 0.0 || f64::from(*d) <= range).count() as f64)
        }
        "getcompasshostiles" => {
            let items = g.compass_hostiles().into_iter().map(|(a, _)| XVal::Ref(a.0)).collect();
            list(g, items)
        }
        "getnearestcompasshostile" => XVal::Ref(g.compass_hostiles().first().map_or(0, |(a, _)| a.0)),
        // ShowOff's list stays empty, in a fight too [observed: hud1, sizes 0 for 0, 1 and
        // 2 while GetCompassHostiles held the NPC; the page lists bugs].
        "getcompasstargets" => list(g, Vec::new()),
        // ---- the weapon ----
        // `SetWeaponOut 1/0` [documented]; IsWeaponOut follows [`WEAPON_FRAMES`] later
        // [observed: controls1]. The engine is asked at once.
        "setweaponout" => {
            let out = num(args, 0, 1.0) != 0.0;
            if out {
                g.hud.forced_out.insert(who);
            } else {
                g.hud.forced_out.remove(&who);
            }
            g.weapon_change(who, out, false);
            g.hud.weapon_asks.push((who, out));
            XVal::Num(0.0)
        }
        // [documented: holsters a weapon that is out] IsWeaponOut reads 0 in the same frame
        // [observed: controls1]; an actor SetWeaponOut 1 holds drawn draws again.
        "holsterweapon" => {
            if g.extra.get(&who).is_some_and(|e| e.weapon_out) {
                g.showoff_on_weapon_holster(who);
            }
            g.script_weapon_out(who, false);
            g.showoff.unholster_pending.remove(&who);
            g.hud.weapon_due.remove(&who);
            g.hud.weapon_asks.push((who, false));
            if g.hud.forced_out.contains(&who) {
                g.weapon_change(who, true, true);
            }
            XVal::Num(0.0)
        }
        _ => return None,
    };
    Some(Ok(v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_game::game::{Game, GameConfig, RunCtx};
    use fnv_game::GameData;
    use fnv_esm::{LoadOrder, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    struct EmptyFixture {
        data: GameData,
        forms: FormStore,
        refs: RefTable,
    }

    fn fixture() -> EmptyFixture {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let lo = LoadOrder::new(&[]).unwrap();
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let functions = root.join("script/functions.json");
        let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&functions).unwrap(), &json, &refs);
        EmptyFixture { data, forms, refs }
    }

    fn game(f: &EmptyFixture) -> Game<'_> {
        Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default())
    }

    fn eval(g: &mut Game<'_>, body: &str) -> f64 {
        let src = format!("Begin Function {{}}\n{body}\nEnd\n");
        match g.run_query(&src, RunCtx::default()).unwrap() {
            XVal::Num(x) => x,
            other => panic!("expected number, got {other:?}"),
        }
    }

    #[test]
    fn headless_corner_queue_counts_expires_and_clears() {
        let f = fixture();
        let mut g = game(&f);
        assert_eq!(eval(&mut g, "SetFunctionValue (GetNumQueuedCornerMessages)"), 0.0);

        // MessageEx and MessageExAlt both increment the queue count immediately in their frame.
        let count = eval(
            &mut g,
            "MessageEx \"one\"\nMessageEx \"two\"\nMessageExAlt 3 \"three\"\nSetFunctionValue (GetNumQueuedCornerMessages)",
        );
        assert_eq!(count, 3.0);
        assert!(!g.hud.corner_queue_synced);

        // Headless fallback timer expires one message after CORNER_SECONDS.
        g.time += CORNER_SECONDS;
        g.tick();
        assert_eq!(eval(&mut g, "SetFunctionValue (GetNumQueuedCornerMessages)"), 2.0);

        // ClearMessageQueue zeroes the count, latches the engine clear request + watermark,
        // and clears pending note notices.
        g.note_notices.push(FormId(0x1234));
        let after_clear = eval(
            &mut g,
            "ClearMessageQueue\nSetFunctionValue (GetNumQueuedCornerMessages)",
        );
        assert_eq!(after_clear, 0.0);
        assert_eq!(g.hud.corner_clears, 1);
        assert!(g.note_notices.is_empty());
        // Consuming the live-HUD clear latch leaves the event watermark intact until
        // run_scripts drains Game::events.
        assert!(g.hud.take_corner_clear());
        assert!(!g.hud.take_corner_clear());
        assert_eq!(g.hud.take_corner_clear_event_index(), Some(g.events.len()));
        assert_eq!(g.hud.take_corner_clear_event_index(), None);
    }

    #[test]
    fn synced_corner_queue_defers_expiry_to_engine_and_records_intra_frame_watermark() {
        let f = fixture();
        let mut g = game(&f);

        // Simulate nvf-play syncing 2 engine-queued corner messages.
        g.hud.sync_corner_queue(2);
        assert!(g.hud.corner_queue_synced);
        assert_eq!(eval(&mut g, "SetFunctionValue (GetNumQueuedCornerMessages)"), 2.0);

        // Headless hud_tick must not expire synced messages on its 2-second timer.
        g.time += CORNER_SECONDS * 5.0;
        g.tick();
        assert_eq!(eval(&mut g, "SetFunctionValue (GetNumQueuedCornerMessages)"), 2.0);

        // Same-frame MessageEx -> ClearMessageQueue -> MessageEx records the watermark
        // between the two emitted events and leaves the count at 1.
        g.events.clear();
        let after = eval(
            &mut g,
            "MessageEx \"before\"\nClearMessageQueue\nMessageEx \"after\"\nSetFunctionValue (GetNumQueuedCornerMessages)",
        );
        assert_eq!(after, 1.0);
        assert_eq!(g.events.len(), 2);
        assert_eq!(g.hud.corner_clears, 1);
        assert!(g.hud.take_corner_clear());
        assert_eq!(g.hud.take_corner_clear_event_index(), Some(1));
    }

    #[test]
    fn message_ex_alt_counts_and_runs_showoff_corner_handlers_at_once() {
        let f = fixture();
        let mut g = game(&f);
        let handler = r#"SetShowOffOnCornerMessageEventHandler 1 (Begin Function {string_var text, int kind, string_var icon, string_var sound, float seconds}
PrintC "%z|%g|%z|%z|%g" text kind icon sound seconds
End)"#;
        g.run_source(handler, RunCtx::default()).unwrap();

        // MessageExAlt counts in GetNumQueuedCornerMessages and ShowOff's handler hears it
        // inside the call [observed: o49e, ShowOff 184, #9310].
        let count = eval(&mut g, "MessageExAlt 3 \"alt notice\"\nSetFunctionValue (GetNumQueuedCornerMessages)");
        assert_eq!(count, 1.0);
        assert_eq!(g.console_out, ["alt notice|0|<void>|<void>|3"]);

        let count2 = eval(&mut g, "MessageEx \"plain notice\"\nPrintC \"after the call\"\nSetFunctionValue (GetNumQueuedCornerMessages)");
        assert_eq!(count2, 2.0);
        assert_eq!(g.console_out[1..], ["plain notice|0|<void>|<void>|2", "after the call"]);
        // Nothing is left for the next frame.
        g.hud_tick();
        assert_eq!(g.console_out.len(), 3);

        let cleared = eval(&mut g, "ClearMessageQueue\nSetFunctionValue (GetNumQueuedCornerMessages)");
        assert_eq!(cleared, 0.0);
        assert!(g.hud.take_corner_clear());
    }

    #[test]
    fn itr_on_corner_message_runs_inside_the_queueing_call_for_every_message() {
        let f = fixture();
        let mut g = game(&f);
        // No listener: nothing runs (an unmodded game pays nothing).
        g.notify_corner_message("before", "", 2.0);
        assert!(g.console_out.is_empty());

        // ELMO 1.2.0's handler shape (#9041).
        let handler = r#"SetEventHandler "ITR:OnCornerMessage" (Begin Function {string_var text, int type, string_var icon, string_var sound, float seconds, int meta}
PrintC "%z|%g|%z|%z|%g|%g" text type icon sound seconds meta
End)"#;
        g.run_source(handler, RunCtx::default()).unwrap();
        // The handler has run before the call returns: the script reads its output on the
        // next line [observed: o48a, the count up in the same frame, #9310].
        eval(&mut g, "MessageEx \"Picked up a stimpak\"\nPrintC \"after the call\"\nSetFunctionValue 0");
        assert_eq!(g.console_out, ["Picked up a stimpak|0|||2|0", "after the call"]);
        // A duplicate is sent again, and MessageExAlt's message is sent too [observed: o48a].
        eval(&mut g, "MessageEx \"Picked up a stimpak\"\nMessageExAlt 5 \"alt probe\"\nSetFunctionValue 0");
        assert_eq!(g.console_out[2..], ["Picked up a stimpak|0|||2|0", "alt probe|0|||5|0"]);
        // An engine line (nvf-play's corner) runs them at once too.
        g.notify_corner_message("Critical hit on Mudroach's torso", "interface\\icons\\pain.dds", 3.5);
        assert_eq!(g.console_out[4], "Critical hit on Mudroach's torso|0|interface\\icons\\pain.dds||3.5|0");
        // Nothing is left for the next frame.
        g.hud_tick();
        assert_eq!(g.console_out.len(), 5, "each message is sent once");
    }

    /// A handler that queues a corner message runs itself again inside that call: the
    /// nesting limit ends it with a script error, never the game.
    #[test]
    fn a_corner_handler_that_queues_a_message_is_stopped() {
        let f = fixture();
        let mut g = game(&f);
        for handler in [
            "SetShowOffOnCornerMessageEventHandler 1 (Begin Function {string_var text, int kind, string_var icon, string_var sound, float seconds}\nMessageEx \"again\"\nEnd)",
            "SetEventHandler \"ITR:OnCornerMessage\" (Begin Function {string_var text, int type, string_var icon, string_var sound, float seconds, int meta}\nMessageExAlt 3 \"again\"\nEnd)",
        ] {
            g.run_source(handler, RunCtx::default()).unwrap();
            g.notify_corner_message("first", "", 2.0);
            g.showoff.corner_handlers.clear();
        }
        assert!(g.hud.corner_queue < 1000, "{}", g.hud.corner_queue);
        assert_eq!(eval(&mut g, "SetFunctionValue 7"), 7.0, "scripts still run");
    }

    #[test]
    fn notify_corner_message_runs_showoff_without_double_counting_hud_queue() {
        let f = fixture();
        let mut g = game(&f);

        // No handlers registered: no-op (vanilla untouched).
        g.notify_corner_message("Caps (10) added", "", 2.0);
        assert!(g.console_out.is_empty());
        assert_eq!(g.hud.corner_queue, 0);

        // With a registered handler: it runs at once, and corner_queue is not counted.
        let handler = r#"SetShowOffOnCornerMessageEventHandler 1 (Begin Function {string_var text, int kind, string_var icon, string_var sound, float seconds}
PrintC "%z|%z|%g" text icon seconds
End)"#;
        g.run_source(handler, RunCtx::default()).unwrap();
        g.notify_corner_message("7mm Round (30) added", "", 2.0);
        assert_eq!(g.console_out, ["7mm Round (30) added|<void>|2"]);
        assert_eq!(g.hud.corner_queue, 0);
    }
}
