//! Versioned code-mod capability descriptors and import policy.
//!
//! One table names every manifest permission token, the API version that
//! introduced it, its approval label and the WIT interfaces it unlocks.
//! Manifest validation, component preflight and per-store checks share it.

use crate::ApiVersion;
use anyhow::{bail, Result};

/// A manifest permission token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapabilityDescriptor {
    /// Exact token spelled in `codemod.toml`.
    pub token: &'static str,
    /// First API version that accepts the token.
    pub since: ApiVersion,
    /// Human-readable approval label.
    pub label: &'static str,
    /// WIT interfaces whose callable imports need this token. Empty for
    /// tokens reserved ahead of the slice that ships their interfaces.
    pub interfaces: &'static [&'static str],
}

impl CapabilityDescriptor {
    /// Whether a manifest declaring `api` may request this token.
    pub fn available_in(&self, api: ApiVersion) -> bool {
        api >= self.since
    }
}

const fn v01(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V01,
        label,
        interfaces,
    }
}

const fn v02(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V02,
        label,
        interfaces,
    }
}

/// Every capability, 0.1 tokens first, in a stable order.
pub const CAPABILITIES: &[CapabilityDescriptor] = &[
    v01(
        "game.read",
        "Read game data",
        &[
            "forms",
            "refs",
            "actors",
            "inventory",
            "quests",
            "globals",
            "spatial-query",
        ],
    ),
    v01(
        "game.write",
        "Change the game world",
        &["refs", "actors", "inventory", "quests", "globals", "script"],
    ),
    v01("events", "Receive game events", &["events", "events-v02"]),
    v01("script.functions", "Add script functions", &["script"]),
    v01("hooks", "Adjust game calculations", &["hooks"]),
    v01("save", "Store data in saves", &["storage"]),
    v01("config", "Read its settings", &["config"]),
    v01("ui", "Show messages and menus", &["ui"]),
    v01("visual.bones", "Pose skeleton bones", &["visual-bones"]),
    v01("visual.nif-data", "Read model metadata", &["nif-data"]),
    v01("visual.world", "Query the visible world", &["world-query"]),
    v02("weather.write", "Change weather and sky", &["weather-sky"]),
    v02("vfx.draw", "Draw lights and effects", &["vfx-render"]),
    v02("audio.play", "Play sounds and music", &["audio-3d"]),
    v02(
        "physics.write",
        "Change movement and physics",
        &["physics-movement"],
    ),
    v02(
        "input.bind",
        "Add controls and camera changes",
        &["input-camera"],
    ),
    v02("anim.play", "Play animations", &["animations"]),
    v02("ui.overlay", "Draw 2D HUD overlays", &["hud-overlay"]),
    v02(
        "combat.write",
        "Modify combat damage and spawn projectiles",
        &["combat-pipeline"],
    ),
    v02(
        "content.define",
        "Add items, actors and world objects",
        &["content", "quests-world", "rpg-economy", "status-effects"],
    ),
    v02("ai.control", "Direct actors and companions", &["ai-patrols"]),
    v02("dialogue.write", "Add dialogue", &["dialogue-audio"]),
    v02("vehicles.control", "Spawn and drive vehicles", &["vehicles"]),
];

/// Look up a token regardless of API version.
pub fn capability(token: &str) -> Option<&'static CapabilityDescriptor> {
    CAPABILITIES.iter().find(|c| c.token == token)
}

/// Tokens a manifest with `api` may request, in table order.
pub fn tokens(api: ApiVersion) -> impl Iterator<Item = &'static str> {
    CAPABILITIES
        .iter()
        .filter(move |c| c.available_in(api) && !c.interfaces.is_empty())
        .map(|c| c.token)
}

/// Reject unknown tokens and 0.2 tokens in a 0.1 manifest.
pub fn validate_permission(api: ApiVersion, token: &str) -> Result<()> {
    match capability(token) {
        None => bail!("unknown permission {token:?}"),
        Some(c) if !c.available_in(api) => bail!(
            "permission {token:?} requires api = \"{}\" (manifest declares api = \"{}\")",
            c.since.as_str(),
            api.as_str()
        ),
        Some(c) if c.interfaces.is_empty() => {
            bail!("permission {token:?} is reserved and not yet available")
        }
        Some(_) => Ok(()),
    }
}

/// Interfaces in `nvforever:api@0.1.0` that need no manifest token.
const V01_UNGATED: &[&str] = &["types", "log", "game-time", "random", "codemod"];

/// Gated interfaces in `nvforever:api@0.1.0`.
const V01_GATED: &[&str] = &[
    "forms",
    "refs",
    "actors",
    "inventory",
    "quests",
    "globals",
    "script",
    "storage",
    "events",
    "hooks",
    "config",
    "ui",
    "visual-bones",
    "nif-data",
    "world-query",
];

/// Interfaces in `nvforever:api@0.2.0`. Both are ungated: `modifier-types`
/// holds only types and `mod-scope` affects only caller-owned resources.
const V02_UNGATED: &[&str] = &["modifier-types", "mod-scope"];

/// Gated interfaces in `nvforever:api@0.2.0`.
const V02_GATED: &[&str] = &[
    "weather-sky",
    "vfx-render",
    "audio-3d",
    "physics-movement",
    "input-camera",
    "animations",
    "spatial-query",
    "events-v02",
    "hud-overlay",
    "combat-pipeline",
    "content",
    "ai-patrols",
    "dialogue-audio",
    "quests-world",
    "rpg-economy",
    "status-effects",
    "vehicles",
];

/// How preflight treats one `nvforever:api/<interface>@<version>` import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImportRule {
    /// Always linkable.
    Ungated,
    /// Linkable; callable members are checked against [`import_permission`].
    Gated,
}

/// Classify an import by its package line. `line` is `(major, minor)` of a
/// release version; prereleases never reach this function.
pub(crate) fn import_rule(
    api: ApiVersion,
    line: (u64, u64),
    interface: &str,
) -> Result<ImportRule> {
    match line {
        (0, 1) if V01_UNGATED.contains(&interface) => Ok(ImportRule::Ungated),
        (0, 1) if V01_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 1) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (0, 2) if api < ApiVersion::V02 => bail!(
            "nvforever:api/{interface}@0.2 requires api = \"0.2\" (manifest declares api = \"{}\")",
            api.as_str()
        ),
        (0, 2) if V02_UNGATED.contains(&interface) => Ok(ImportRule::Ungated),
        (0, 2) if V02_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 2) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (major, minor) => bail!(
            "nvforever:api/{interface}@{major}.{minor} is incompatible with code-mod API {}",
            api.as_str()
        ),
    }
}

/// The token a callable 0.1 import member needs. `function` is `None` for an
/// interface whose members are unknown.
pub(crate) fn import_permission(interface: &str, function: Option<&str>) -> Option<&'static str> {
    match interface {
        "forms" => Some("game.read"),
        "refs" | "actors" | "inventory" | "quests" | "globals" => match function {
            Some(
                "move-to" | "set-position" | "enable" | "disable" | "place-at" | "set-av"
                | "mod-av" | "damage-av" | "restore-av" | "equip" | "unequip" | "kill"
                | "start-combat" | "add" | "remove" | "set-stage" | "set-variable" | "start"
                | "stop" | "set",
            ) => Some("game.write"),
            _ => Some("game.read"),
        },
        "script" => Some(if function == Some("call") {
            "game.write"
        } else {
            "script.functions"
        }),
        "events" => Some("events"),
        "hooks" => Some("hooks"),
        "storage" => Some("save"),
        "config" => Some("config"),
        "ui" => Some("ui"),
        "visual-bones" | "visual-tick" => Some("visual.bones"),
        "nif-data" => Some("visual.nif-data"),
        "world-query" => Some("visual.world"),
        "weather-sky" => Some("weather.write"),
        "vfx-render" => Some("vfx.draw"),
        "audio-3d" => Some("audio.play"),
        "physics-movement" => Some("physics.write"),
        "input-camera" => Some("input.bind"),
        "animations" => Some("anim.play"),
        "spatial-query" => Some("game.read"),
        "events-v02" => Some("events"),
        "hud-overlay" => Some("ui.overlay"),
        "combat-pipeline" => Some("combat.write"),
        "content" | "quests-world" | "rpg-economy" | "status-effects" => Some("content.define"),
        "ai-patrols" => Some("ai.control"),
        "dialogue-audio" => Some("dialogue.write"),
        "vehicles" => Some("vehicles.control"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_tables_match_the_design() {
        let v01: Vec<_> = tokens(ApiVersion::V01).collect();
        assert_eq!(
            v01,
            [
                "game.read",
                "game.write",
                "events",
                "script.functions",
                "hooks",
                "save",
                "config",
                "ui",
                "visual.bones",
                "visual.nif-data",
                "visual.world",
            ]
        );
        let added: Vec<_> = tokens(ApiVersion::V02).skip(v01.len()).collect();
        assert_eq!(added, ["weather.write", "vfx.draw", "audio.play", "physics.write", "input.bind", "anim.play", "ui.overlay", "combat.write", "content.define", "ai.control", "dialogue.write", "vehicles.control"]);
        assert_eq!(tokens(ApiVersion::V02).count(), 23);
        let mut unique: Vec<_> = CAPABILITIES.iter().map(|c| c.token).collect();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), CAPABILITIES.len());
    }

    #[test]
    fn version_gate_rejects_new_tokens_in_old_manifests() {
        validate_permission(ApiVersion::V01, "game.read").unwrap();
        validate_permission(ApiVersion::V02, "game.read").unwrap();
        for token in CAPABILITIES.iter().filter(|c| c.interfaces.is_empty()) {
            assert!(validate_permission(ApiVersion::V02, token.token)
                .unwrap_err()
                .to_string()
                .contains("reserved"));
        }
        let error = validate_permission(ApiVersion::V01, "vfx.draw").unwrap_err();
        assert!(error.to_string().contains("requires api = \"0.2\""));
        assert!(validate_permission(ApiVersion::V02, "net.http")
            .unwrap_err()
            .to_string()
            .contains("unknown permission"));
    }

    #[test]
    fn every_gated_interface_maps_to_a_token_of_its_line() {
        for interface in V01_GATED {
            let token = import_permission(interface, None).unwrap();
            assert_eq!(capability(token).unwrap().since, ApiVersion::V01);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        for interface in V02_UNGATED {
            assert_eq!(
                import_rule(ApiVersion::V02, (0, 2), interface).unwrap(),
                ImportRule::Ungated
            );
            assert!(import_rule(ApiVersion::V01, (0, 2), interface).is_err());
        }
        for interface in V02_GATED {
            assert_eq!(
                import_rule(ApiVersion::V02, (0, 2), interface).unwrap(),
                ImportRule::Gated
            );
            assert!(import_rule(ApiVersion::V01, (0, 2), interface).is_err());
            let token = import_permission(interface, None).unwrap();
            assert!(capability(token).unwrap().since <= ApiVersion::V02);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        assert!(import_rule(ApiVersion::V02, (0, 2), "forms").is_err());
        assert!(import_rule(ApiVersion::V02, (0, 3), "mod-scope").is_err());
        assert!(import_rule(ApiVersion::V02, (1, 0), "forms").is_err());
        assert_eq!(
            import_rule(ApiVersion::V02, (0, 1), "storage").unwrap(),
            ImportRule::Gated
        );
    }
}
