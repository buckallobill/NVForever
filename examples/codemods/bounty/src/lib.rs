// SPDX-License-Identifier: MIT OR Apache-2.0

wit_bindgen::generate!({
    path: "../../../schemas/codemod/wit",
    world: "code-mod-gameplay",
});

use nvforever::api::{config, events, forms, hooks, inventory, refs};

struct Bounty;

impl Guest for Bounty {
    fn init() -> Result<(), String> {
        hooks::register(hooks::Hook::Damage).map_err(|e| e.message)?;
        events::subscribe(events::Filter {
            kind: events::Kind::Hit,
            subject: None,
            form: None,
        })
        .map_err(|e| e.message)
    }

    fn on_hook(hook: hooks::Hook, input: Vec<u8>) -> Vec<u8> {
        if hook != hooks::Hook::Damage || input.len() != 21 || input[0] != 1 {
            return Vec::new();
        }
        let base = input[1..9].try_into().expect("checked damage input length");
        let damage =
            f64::from_le_bytes(base) * config::get_float("damage_multiplier").unwrap_or(1.0);
        let mut result = vec![1];
        result.extend(damage.to_le_bytes());
        result
    }

    fn on_event(event: events::Event) {
        let events::Event::Hit(hit) = event else {
            return;
        };
        let player = refs::player();
        if hit.attacker == Some(player)
            && f64::from(hit.damage) > config::get_float("cap_threshold").unwrap_or(f64::INFINITY)
        {
            if let Some(caps) = forms::by_editor_id("Caps001") {
                let _ = inventory::add(player, caps, 1, true);
            }
        }
    }

    fn on_config_changed(_: String) {}
    fn on_visual_tick(_: f32) {}
    fn on_shutdown() {}
}

export!(Bounty);
