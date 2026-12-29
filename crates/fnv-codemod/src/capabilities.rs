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

const fn v03(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V03,
        label,
        interfaces,
    }
}

const fn v031(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V031,
        label,
        interfaces,
    }
}

const fn v04(
    token: &'static str,
    label: &'static str,
    interfaces: &'static [&'static str],
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        token,
        since: ApiVersion::V04,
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
            "actor-query",
            "events-v04",
            "render-ext",
            "actors",
            "inventory",
            "quests",
            "globals",
            "spatial-query",
            "spatial-query-ext",
            "objects",
            "water",
        ],
    ),
    v01(
        "game.write",
        "Change the game world",
        &["refs", "actors", "inventory", "quests", "globals", "script", "objects", "container-rules"],
    ),
    v01(
        "events",
        "Receive game events",
        &["events", "events-v02", "events-v03", "events-v031", "events-v04"],
    ),
    v01("script.functions", "Add script functions", &["script"]),
    v01("hooks", "Adjust game calculations", &["hooks"]),
    v01("save", "Store data in saves", &["storage"]),
    v01("config", "Read its settings", &["config"]),
    v01("ui", "Show messages and menus", &["ui"]),
    v01("visual.bones", "Pose skeleton bones", &["visual-bones", "visual-share"]),
    v01("visual.nif-data", "Read model metadata", &["nif-data"]),
    v01("visual.world", "Query the visible world", &["world-query"]),
    v02("weather.write", "Change weather and sky", &["weather-sky"]),
    v02(
        "vfx.draw",
        "Draw lights and effects",
        &["vfx-render", "vfx-render-v04", "render-ext", "dust"],
    ),
    v02(
        "audio.play",
        "Play sounds and music",
        &["audio-3d", "audio-3d-ext"],
    ),
    v02(
        "physics.write",
        "Change movement and physics",
        &["physics-movement", "player-facing", "render-ext", "limp-bodies"],
    ),
    v02(
        "input.bind",
        "Add controls and camera changes",
        &["input-camera", "pad-input", "input-camera-ext", "render-ext", "light-input"],
    ),
    v02("anim.play", "Play animations", &["animations", "render-ext"]),
    v02(
        "ui.overlay",
        "Draw 2D HUD overlays and activation prompts",
        &["hud-overlay", "render-ext", "crosshair"],
    ),
    v02(
        "combat.write",
        "Modify combat damage and spawn projectiles",
        &["combat-pipeline"],
    ),
    v02(
        "content.define",
        "Add items, actors and world objects",
        &["content", "quests-world", "rpg-economy", "status-effects", "item-looks"],
    ),
    v02("ai.control", "Direct actors and companions", &["ai-patrols"]),
    v02("dialogue.write", "Add dialogue", &["dialogue-audio"]),
    v02("world.collide", "Make owned rigs solid", &["rig-collision", "local-rig-colliders"]),
    v02("actors.attach", "Attach actors to moving anchors", &["attachments"]),
    v02("vehicles.control", "Spawn and drive vehicles, including exterior door travel", &["vehicles", "ride-crash", "vehicle-motion", "vehicle-impacts", "vehicle-shot-boxes"]),
    v03(
        "net.sync",
        "Sync code-mod messages and state in co-op",
        &["coop-net", "coop-players"],
    ),
    v03(
        "world.build",
        "Build interior cells, door portals, navmesh regions, and terrain sculpts",
        &["world-builder", "world-builder-ext", "world-builder-v04"],
    ),
    v03(
        "render.rtt",
        "Create render-to-texture cameras and bind their images",
        &["render-fx", "render-ext"],
    ),
    v03(
        "render.material",
        "Override material properties",
        &["render-fx", "vfx-render-v04", "surface"],
    ),
    v03(
        "interop.export",
        "Export functions and publish interop topics for other code mods",
        &["mod-interop"],
    ),
    v03(
        "interop.call",
        "Call exported functions and subscribe to topics from other code mods",
        &["mod-interop"],
    ),
    v03(
        "anim.rig",
        "Load skinned glTF rigs, declare riders for exterior door travel, set IK targets and blend ragdolls",
        &["anim-ik", "anim-ik-ext", "anim-ik-v04", "rig-joints", "rig-chains"],
    ),
    v03(
        "ui.menus",
        "Open interactive custom UI panels, controls, inventory grids, and 3D model previews",
        &["ui-menus", "balance-game"],
    ),
    v03(
        "world.sim",
        "Run off-screen A-Life simulation agents and spatial audio reverb/occlusion zones",
        &["world-sim", "world-sim-ext"],
    ),
    CapabilityDescriptor {
        token: "render.shader",
        since: ApiVersion::V031,
        label: "Run bounded fullscreen post-processing on the main camera",
        interfaces: &["render-fx", "render-ext"],
    },
    v031(
        "assets.preload",
        "Preload code-mod assets in the background and inspect per-mod asset budgets",
        &["assets", "vfx-render-v04"],
    ),
    v031(
        "audio.control",
        "Control live audio acoustics, declarative category rules, and batched sound hooks",
        &["audio-live"],
    ),
    v04(
        "anim.pose",
        "Animate characters in place of the game",
        &["pose-control", "motion-kernels", "anim-events"],
    ),
    v04(
        "anim.movement",
        "Move characters in place of the game",
        &["movement-control"],
    ),
    v04(
        "physics.rig",
        "Drive physical bodies on living characters",
        &["physical-rig"],
    ),
    v04(
        "debug.draw",
        "Draw debug shapes over the world (development mode only)",
        &["motion-debug"],
    ),
    v04(
        "anim.assets",
        "Read its own animation data files",
        &["anim-assets"],
    ),
    v04(
        "audio.radio",
        "Register Pip-Boy stations, read local picks for your stations, queue DJ lines and control adaptive music",
        &["radio-audio"],
    ),
    v04(
        "combat.vats",
        "Register custom VATS weakpoints on actors, vehicles, and glTF rigs",
        &["combat-vats", "anim-ik-v04"],
    ),
    v04(
        "camera.cinematic",
        "Play declarative multi-track cutscenes with guaranteed state restore",
        &["camera-cinematic"],
    ),
    v04(
        "world.destruct",
        "Register destructible props, fracture stages, and bounded physics debris",
        &["world-destruct"],
    ),
    v04(
        "vfx.procedural",
        "Create dynamic canvas textures and procedural triangle meshes",
        &["procedural-gfx"],
    ),
    v04(
        "net.localhost",
        "Communicate with local loopback services on this computer (off by default)",
        &["external-bridge"],
    ),
    v04(
        "net.http",
        "Make outbound HTTP and WebSocket requests to approved hosts (off by default)",
        &["external-bridge"],
    ),
    v04(
        "dialogue.scene",
        "Open authored modal dialogue scenes with choices and voice lip-sync",
        &["dialogue-v04"],
    ),
    v04("world.walk", "Carry your player in a moving collision space", &["moving-spaces"]),
];

/// Whether a permission token belongs to the compiled-Wasm-only 0.4 motion tier.
pub fn is_motion_tier_token(token: &str) -> bool {
    matches!(
        token,
        "anim.pose" | "anim.movement" | "physics.rig" | "debug.draw" | "anim.assets"
    )
}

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

/// These interfaces contain types or operate on scoped resources.
/// Object creation checks the capability of the requested kind at call time.
const V02_UNGATED: &[&str] = &["modifier-types", "mod-scope", "objects"];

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
    "rig-collision",
    "attachments",
];

/// Gated interfaces in `nvforever:api@0.3.0`.
const V03_GATED: &[&str] = &[
    "coop-net",
    "world-builder",
    "render-fx",
    "mod-interop",
    "anim-ik",
    "ui-menus",
    "world-sim",
    "events-v03",
    "pad-input",
    "player-facing",
    "visual-share",
];

/// Gated interfaces in `nvforever:api@0.3.1`.
const V031_GATED: &[&str] = &[
    "input-camera-ext",
    "assets",
    "world-builder-ext",
    "anim-ik-ext",
    "events-v031",
    "audio-3d-ext",
    "spatial-query-ext",
    "world-sim-ext",
    "actor-query",
    "render-ext",
    "audio-live",
];

/// Interfaces in `nvforever:api@0.4.0` that need no manifest token
/// (`motion-types` holds only types).
const V04_UNGATED: &[&str] = &["motion-types"];

/// Gated interfaces in `nvforever:api@0.4.0`.
const V04_GATED: &[&str] = &[
    "ride-crash",
    "dust",
    "vehicle-motion",
    "pose-control",
    "movement-control",
    "anim-assets",
    "motion-kernels",
    "anim-events",
    "physical-rig",
    "rig-joints",
    "rig-chains",
    "surface",
    "motion-debug",
    "radio-audio",
    "combat-vats",
    "camera-cinematic",
    "world-destruct",
    "procedural-gfx",
    "external-bridge",
    "world-builder-v04",
    "vfx-render-v04",
    "anim-ik-v04",
    "dialogue-v04",
    "events-v04",
    "balance-game",
    "coop-players",
    "item-looks",
    "light-input",
    "crosshair",
    "water",
    "container-rules",
    "limp-bodies",
    "local-rig-colliders",
    "vehicle-impacts",
    "vehicle-shot-boxes",
    "moving-spaces",
];

/// How preflight treats one `nvforever:api/<interface>@<version>` import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImportRule {
    /// Always linkable.
    Ungated,
    /// Linkable; callable members are checked against [`import_any_permissions`].
    Gated,
}

/// Classify an import by its package line. `line` is `(major, minor, patch)` of a
/// release version; prereleases never reach this function.
pub(crate) fn import_rule(
    api: ApiVersion,
    line: (u64, u64, u64),
    interface: &str,
) -> Result<ImportRule> {
    match line {
        (0, 1, 0) if V01_UNGATED.contains(&interface) => Ok(ImportRule::Ungated),
        (0, 1, 0) if V01_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 1, 0) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (0, 2, 0) if api < ApiVersion::V02 => bail!(
            "nvforever:api/{interface}@0.2 requires api = \"0.2\" (manifest declares api = \"{}\")",
            api.as_str()
        ),
        (0, 2, 0) if V02_UNGATED.contains(&interface) => Ok(ImportRule::Ungated),
        (0, 2, 0) if V02_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 2, 0) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (0, 3, 0) if api < ApiVersion::V03 => bail!(
            "nvforever:api/{interface}@0.3 requires api = \"0.3\" (manifest declares api = \"{}\")",
            api.as_str()
        ),
        (0, 3, 0) if V03_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 3, 0) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (0, 3, 1) if api < ApiVersion::V031 => bail!(
            "nvforever:api/{interface}@0.3.1 requires api = \"0.3.1\" (manifest declares api = \"{}\")",
            api.as_str()
        ),
        (0, 3, 1) if V031_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 3, 1) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (0, 4, 0) if api < ApiVersion::V04 => bail!(
            "nvforever:api/{interface}@0.4 requires api = \"0.4\" (manifest declares api = \"{}\")",
            api.as_str()
        ),
        (0, 4, 0) if V04_UNGATED.contains(&interface) => Ok(ImportRule::Ungated),
        (0, 4, 0) if V04_GATED.contains(&interface) => Ok(ImportRule::Gated),
        (0, 4, 0) => bail!(
            "interface {interface} is unavailable in code-mod API {}",
            api.as_str()
        ),
        (major, minor, patch) => bail!(
            "nvforever:api/{interface}@{major}.{minor}.{patch} is incompatible with code-mod API {}",
            api.as_str()
        ),
    }
}

/// Preflight capability tokens that satisfy importing `(interface, function)`.
///
/// Most interfaces require a single token (`&["..."]`). For `external-bridge`:
/// - `telemetry-broadcast` is strictly loopback UDP and requires `net.localhost`.
/// - All other `external-bridge` HTTP/WebSocket functions require **at least one**
///   of `net.localhost` or `net.http` at load time (§6: importing with neither
///   fails the load), while runtime enforces the exact per-target token
///   (`net.localhost` for loopback hosts, `net.http` for public hosts) on top of
///   the per-mod opt-in approval in `codemods.ini`.
pub(crate) fn import_any_permissions(
    interface: &str,
    function: Option<&str>,
) -> &'static [&'static str] {
    match interface {
        "objects" => match function {
            Some("set-owner" | "report-theft") => &["game.write"],
            Some("get-owner") => &["game.read"],
            _ => &[],
        },
        "forms" => &["game.read"],
        "refs" | "actors" | "inventory" | "quests" | "globals" => match function {
            Some(
                "move-to" | "set-position" | "enable" | "disable" | "place-at" | "set-av"
                | "mod-av" | "damage-av" | "restore-av" | "equip" | "unequip" | "kill"
                | "start-combat" | "transact" | "transaction-status" | "add" | "remove" | "set-stage" | "set-variable" | "start"
                | "stop" | "set",
            ) => &["game.write"],
            _ => &["game.read"],
        },
        "script" => {
            if function == Some("call") {
                &["game.write"]
            } else {
                &["script.functions"]
            }
        }
        "events" => &["events"],
        "hooks" => &["hooks"],
        "storage" => &["save"],
        "config" => &["config"],
        "ui" => &["ui"],
        "visual-bones" | "visual-tick" => &["visual.bones"],
        "nif-data" => &["visual.nif-data"],
        "world-query" => &["visual.world"],
        "weather-sky" => &["weather.write"],
        "vfx-render" | "dust" => &["vfx.draw"],
        "audio-3d" => &["audio.play"],
        "physics-movement" | "limp-bodies" => &["physics.write"],
        "input-camera" => &["input.bind"],
        "animations" => &["anim.play"],
        "spatial-query" => &["game.read"],
        "events-v02" => &["events"],
        "hud-overlay" | "crosshair" => &["ui.overlay"],
        "combat-pipeline" => &["combat.write"],
        "content" | "quests-world" | "rpg-economy" | "status-effects" | "item-looks" => {
            &["content.define"]
        }
        "ai-patrols" => &["ai.control"],
        "dialogue-audio" => &["dialogue.write"],
        "rig-collision" | "local-rig-colliders" => &["world.collide"],
        "attachments" => &["actors.attach"],
        "vehicles" | "ride-crash" | "vehicle-motion" | "vehicle-impacts" | "vehicle-shot-boxes" => &["vehicles.control"],
        "coop-net" | "coop-players" => &["net.sync"],
        "world-builder" => &["world.build"],
        "actor-query" => &["game.read"],
        "render-ext" => match function {
            Some("player-view") => &["game.read"],
            Some("menu-code") => &["events"],
            Some("set-camera-post-shader") => &["render.shader"],
            Some("set-input-consumed" | "add-camera-trauma"
                | "set-viewmodel-offset-layer" | "clear-viewmodel-offset-layer") => &["input.bind"],
            Some("set-time-scale-layer") => &["physics.write"],
            Some("attach-prop-to-bone") => &["anim.play"],
            Some("set-vanilla-hud-hidden" | "draw-image" | "draw-line" | "draw-circle") => &["ui.overlay"],
            Some("update-decal") => &["vfx.draw"],
            _ => &["render.rtt"],
        },
        "render-fx" => match function {
            Some("register-post-shader" | "update-post-shader-uniforms" | "remove-post-shader") => {
                &["render.shader"]
            }
            Some("set-material-override-layer" | "clear-material-override-layer") => {
                &["render.material"]
            }
            _ => &["render.rtt"],
        },
        "mod-interop" => match function {
            Some("export-function" | "unexport-function" | "publish-topic") => &["interop.export"],
            _ => &["interop.call"],
        },
        "surface" => &["render.material"],
        "anim-ik" | "anim-ik-ext" | "rig-joints" | "rig-chains" => &["anim.rig"],
        "ui-menus" | "balance-game" => &["ui.menus"],
        "world-sim" => &["world.sim"],
        "events-v03" => &["events"],
        "pad-input" | "light-input" => &["input.bind"],
        "player-facing" => &["physics.write"],
        "visual-share" => &["visual.bones"],
        "input-camera-ext" => &["input.bind"],
        "world-builder-ext" => &["world.build"],
        "assets" => &["assets.preload"],
        "events-v031" => &["events"],
        "audio-3d-ext" => &["audio.play"],
        "spatial-query-ext" | "water" => &["game.read"],
        "container-rules" => &["game.write"],
        "world-sim-ext" => &["world.sim"],
        "audio-live" => &["audio.control"],
        "pose-control" => &["anim.pose"],
        "movement-control" => &["anim.movement"],
        "anim-assets" => &["anim.assets"],
        "motion-kernels" => &["anim.pose"],
        "anim-events" => &["anim.pose"],
        "physical-rig" => &["physics.rig"],
        "motion-debug" => &["debug.draw"],
        "radio-audio" => &["audio.radio"],
        "combat-vats" => &["combat.vats"],
        "camera-cinematic" => &["camera.cinematic"],
        "world-destruct" => &["world.destruct"],
        "procedural-gfx" => &["vfx.procedural"],
        "external-bridge" => match function {
            Some("telemetry-broadcast") => &["net.localhost"],
            _ => &["net.localhost", "net.http"],
        },
        "world-builder-v04" => &["world.build"],
        "vfx-render-v04" => match function {
            Some("register-reflection-probe") => &["render.material"],
            Some("texture-capabilities") => &["assets.preload", "vfx.draw", "render.material"],
            _ => &["vfx.draw"],
        },
        "anim-ik-v04" => match function {
            Some("attach-rig-proxy") => &["anim.rig", "combat.vats"],
            _ => &["anim.rig"],
        },
        "dialogue-v04" => &["dialogue.scene"],
        "moving-spaces" => &["world.walk"],
        "events-v04" => match function {
            Some("effect-profile" | "observe-effects") => &["game.read"],
            _ => &["events"],
        },
        _ => &[],
    }
}

/// Convenience helper for single-token interfaces; returns `None` when an interface
/// accepts multiple alternative tokens (use [`import_any_permissions`] instead).
#[cfg(test)]
pub(crate) fn import_permission(interface: &str, function: Option<&str>) -> Option<&'static str> {
    match import_any_permissions(interface, function) {
        [only] => Some(*only),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_share_is_a_gated_0_3_interface_under_visual_bones() {
        assert_eq!(import_permission("visual-share", Some("publish")), Some("visual.bones"));
        assert_eq!(import_permission("visual-share", Some("latest")), Some("visual.bones"));
        assert!(V03_GATED.contains(&"visual-share"));
    }

    #[test]
    fn new_rig_interfaces_require_v04_even_with_the_inherited_rig_permission() {
        for api in [ApiVersion::V03, ApiVersion::V031] {
            validate_permission(api, "anim.rig").unwrap();
            for interface in ["rig-joints", "rig-chains"] {
                assert!(import_rule(api, (0, 4, 0), interface).is_err());
            }
        }
        for interface in ["rig-joints", "rig-chains"] {
            assert_eq!(import_rule(ApiVersion::V04, (0, 4, 0), interface).unwrap(), ImportRule::Gated);
            assert_eq!(import_permission(interface, None), Some("anim.rig"));
        }
    }

    #[test]
    fn moving_space_is_a_separate_permission() {
        assert!(validate_permission(ApiVersion::V031, "world.walk").is_err());
        validate_permission(ApiVersion::V04, "world.walk").unwrap();
        assert_eq!(import_permission("moving-spaces", None), Some("world.walk"));
    }

    #[test]
    fn surfaces_require_v04_and_the_material_permission() {
        for api in [ApiVersion::V03, ApiVersion::V031] {
            assert!(import_rule(api, (0, 4, 0), "surface").is_err());
        }
        assert_eq!(import_rule(ApiVersion::V04, (0, 4, 0), "surface").unwrap(), ImportRule::Gated);
        assert_eq!(import_permission("surface", None), Some("render.material"));
    }

    #[test]
    fn light_input_uses_the_existing_input_permission_only_in_v04() {
        assert!(import_rule(ApiVersion::V031, (0, 4, 0), "light-input").is_err());
        assert_eq!(import_rule(ApiVersion::V04, (0, 4, 0), "light-input").unwrap(), ImportRule::Gated);
        assert_eq!(import_permission("light-input", Some("take-light-toggle")), Some("input.bind"));
    }

    #[test]
    fn crosshair_queries_and_prompt_require_v04_and_the_overlay_permission() {
        for api in [ApiVersion::V03, ApiVersion::V031] {
            assert!(import_rule(api, (0, 4, 0), "crosshair").is_err());
        }
        assert_eq!(import_rule(ApiVersion::V04, (0, 4, 0), "crosshair").unwrap(), ImportRule::Gated);
        assert_eq!(import_permission("crosshair", None), Some("ui.overlay"));
        assert_eq!(import_permission("crosshair", Some("prompt")), Some("ui.overlay"));
        assert!(import_rule(ApiVersion::V031, (0, 4, 0), "water").is_err());
        assert_eq!(import_rule(ApiVersion::V04, (0, 4, 0), "water").unwrap(), ImportRule::Gated);
        assert_eq!(import_permission("water", None), Some("game.read"));
        assert!(import_rule(ApiVersion::V031, (0, 4, 0), "container-rules").is_err());
        assert_eq!(import_rule(ApiVersion::V04, (0, 4, 0), "container-rules").unwrap(), ImportRule::Gated);
        assert_eq!(import_permission("container-rules", None), Some("game.write"));
        assert!(import_rule(ApiVersion::V031, (0, 4, 0), "limp-bodies").is_err());
        assert_eq!(import_rule(ApiVersion::V04, (0, 4, 0), "limp-bodies").unwrap(), ImportRule::Gated);
        assert_eq!(import_permission("limp-bodies", None), Some("physics.write"));
        assert!(import_rule(ApiVersion::V031, (0, 4, 0), "vehicle-impacts").is_err());
        assert_eq!(import_rule(ApiVersion::V04, (0, 4, 0), "vehicle-impacts").unwrap(), ImportRule::Gated);
        assert_eq!(import_permission("vehicle-impacts", None), Some("vehicles.control"));
        assert!(import_rule(ApiVersion::V031, (0, 4, 0), "vehicle-shot-boxes").is_err());
        assert_eq!(import_rule(ApiVersion::V04, (0, 4, 0), "vehicle-shot-boxes").unwrap(), ImportRule::Gated);
        assert_eq!(import_permission("vehicle-shot-boxes", None), Some("vehicles.control"));
    }

    #[test]
    fn impact_observation_does_not_grant_other_events_or_drawing() {
        for function in ["effect-profile", "observe-effects"] {
            assert_eq!(
                import_permission("events-v04", Some(function)),
                Some("game.read")
            );
        }
        assert_eq!(
            import_permission("events-v04", Some("subscribe-v04")),
            Some("events")
        );
        for function in ["spawn-surface-decal", "set-default-impacts-hidden"] {
            assert_eq!(
                import_permission("vfx-render-v04", Some(function)),
                Some("vfx.draw")
            );
        }
    }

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
        assert_eq!(added, ["weather.write", "vfx.draw", "audio.play", "physics.write", "input.bind", "anim.play", "ui.overlay", "combat.write", "content.define", "ai.control", "dialogue.write", "world.collide", "actors.attach", "vehicles.control"]);
        assert_eq!(tokens(ApiVersion::V02).count(), 25);
        let added_v03: Vec<_> = tokens(ApiVersion::V03).skip(25).collect();
        assert_eq!(
            added_v03,
            [
                "net.sync",
                "world.build",
                "render.rtt",
                "render.material",
                "interop.export",
                "interop.call",
                "anim.rig",
                "ui.menus",
                "world.sim",
            ]
        );
        let v03: Vec<_> = tokens(ApiVersion::V03).collect();
        assert_eq!(v03.len(), 34);
        assert!(tokens(ApiVersion::V031).take(v03.len()).eq(v03.iter().copied()));
        for token in v03 {
            validate_permission(ApiVersion::V031, token).unwrap();
        }
        assert_eq!(
            tokens(ApiVersion::V031).skip(34).collect::<Vec<_>>(),
            ["render.shader", "assets.preload", "audio.control"]
        );
        for token in ["render.shader", "assets.preload", "audio.control"] {
            validate_permission(ApiVersion::V04, token).unwrap();
        }
        for interface in V031_GATED {
            assert_eq!(
                import_rule(ApiVersion::V04, (0, 3, 1), interface).unwrap(),
                ImportRule::Gated
            );
        }
        let added_v04: Vec<_> = tokens(ApiVersion::V04).skip(37).collect();
        assert_eq!(
            added_v04,
            [
                "anim.pose",
                "anim.movement",
                "physics.rig",
                "debug.draw",
                "anim.assets",
                "audio.radio",
                "combat.vats",
                "camera.cinematic",
                "world.destruct",
                "vfx.procedural",
                "net.localhost",
                "net.http",
                "dialogue.scene",
                "world.walk",
            ]
        );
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
            assert!(validate_permission(token.since, token.token)
                .unwrap_err()
                .to_string()
                .contains("reserved"));
        }
        let error = validate_permission(ApiVersion::V01, "vfx.draw").unwrap_err();
        assert!(error.to_string().contains("requires api = \"0.2\""));
        let v03_err = validate_permission(ApiVersion::V02, "net.sync").unwrap_err();
        assert!(v03_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "net.sync").unwrap();
        let wb_err = validate_permission(ApiVersion::V02, "world.build").unwrap_err();
        assert!(wb_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "world.build").unwrap();
        for api in [ApiVersion::V02, ApiVersion::V03] {
            let error = validate_permission(api, "render.shader").unwrap_err();
            assert!(error.to_string().contains("requires api = \"0.3.1\""));
        }
        validate_permission(ApiVersion::V031, "render.shader").unwrap();
        validate_permission(ApiVersion::V03, "render.rtt").unwrap();
        validate_permission(ApiVersion::V03, "render.material").unwrap();
        let ie_err = validate_permission(ApiVersion::V02, "interop.export").unwrap_err();
        assert!(ie_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "interop.export").unwrap();
        let ic_err = validate_permission(ApiVersion::V02, "interop.call").unwrap_err();
        assert!(ic_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "interop.call").unwrap();
        let ar_err = validate_permission(ApiVersion::V02, "anim.rig").unwrap_err();
        assert!(ar_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "anim.rig").unwrap();
        let um_err = validate_permission(ApiVersion::V02, "ui.menus").unwrap_err();
        assert!(um_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "ui.menus").unwrap();
        let ws_err = validate_permission(ApiVersion::V02, "world.sim").unwrap_err();
        assert!(ws_err.to_string().contains("requires api = \"0.3\""));
        validate_permission(ApiVersion::V03, "world.sim").unwrap();
        let ap_err = validate_permission(ApiVersion::V03, "assets.preload").unwrap_err();
        assert!(ap_err.to_string().contains("requires api = \"0.3.1\""));
        validate_permission(ApiVersion::V031, "assets.preload").unwrap();
        let ac_err = validate_permission(ApiVersion::V03, "audio.control").unwrap_err();
        assert!(ac_err.to_string().contains("requires api = \"0.3.1\""));
        validate_permission(ApiVersion::V031, "audio.control").unwrap();
        assert!(
            validate_permission(ApiVersion::V03, "net.http")
                .unwrap_err()
                .to_string()
                .contains("requires api = \"0.4\"")
        );
        validate_permission(ApiVersion::V04, "net.http").unwrap();
        validate_permission(ApiVersion::V04, "net.localhost").unwrap();
        validate_permission(ApiVersion::V04, "vfx.procedural").unwrap();
        assert!(
            validate_permission(ApiVersion::V04, "net.raw-socket")
                .unwrap_err()
                .to_string()
                .contains("unknown permission")
        );
    }

    #[test]
    fn ownership_imports_separate_reads_from_authoritative_writes() {
        assert_eq!(import_permission("objects", Some("get-owner")), Some("game.read"));
        assert_eq!(import_permission("objects", Some("set-owner")), Some("game.write"));
        assert_eq!(import_permission("objects", Some("report-theft")), Some("game.write"));
        assert_eq!(import_permission("objects", Some("spawn")), None);
    }

    #[test]
    fn every_gated_interface_maps_to_a_token_of_its_line() {
        assert!(import_rule(ApiVersion::V01, (0, 1, 0), "rig-collision").is_err());
        assert_eq!(import_rule(ApiVersion::V03, (0, 2, 0), "rig-collision").unwrap(), ImportRule::Gated);
        for interface in V01_GATED {
            let token = import_permission(interface, None).unwrap();
            assert_eq!(capability(token).unwrap().since, ApiVersion::V01);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        for interface in V02_UNGATED {
            assert_eq!(
                import_rule(ApiVersion::V02, (0, 2, 0), interface).unwrap(),
                ImportRule::Ungated
            );
            assert!(import_rule(ApiVersion::V01, (0, 2, 0), interface).is_err());
        }
        for interface in V02_GATED {
            assert_eq!(
                import_rule(ApiVersion::V02, (0, 2, 0), interface).unwrap(),
                ImportRule::Gated
            );
            assert!(import_rule(ApiVersion::V01, (0, 2, 0), interface).is_err());
            let token = import_permission(interface, None).unwrap();
            assert!(capability(token).unwrap().since <= ApiVersion::V02);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        assert!(import_rule(ApiVersion::V02, (0, 2, 0), "forms").is_err());
        assert!(import_rule(ApiVersion::V02, (0, 3, 0), "mod-scope").is_err());
        assert!(import_rule(ApiVersion::V02, (0, 3, 0), "coop-net").is_err());
        for interface in V03_GATED {
            assert_eq!(
                import_rule(ApiVersion::V03, (0, 3, 0), interface).unwrap(),
                ImportRule::Gated
            );
            assert!(import_rule(ApiVersion::V02, (0, 3, 0), interface).is_err());
            assert!(import_rule(ApiVersion::V01, (0, 3, 0), interface).is_err());
            let token = import_permission(interface, None).unwrap();
            assert!(capability(token).unwrap().since <= ApiVersion::V03);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        for interface in V031_GATED {
            assert_eq!(
                import_rule(ApiVersion::V031, (0, 3, 1), interface).unwrap(),
                ImportRule::Gated
            );
            assert!(import_rule(ApiVersion::V03, (0, 3, 1), interface).is_err());
            assert!(import_rule(ApiVersion::V02, (0, 3, 1), interface).is_err());
            let token = import_permission(interface, None).unwrap();
            assert!(capability(token).unwrap().since <= ApiVersion::V031);
            assert!(capability(token).unwrap().interfaces.contains(interface));
        }
        assert!(import_rule(ApiVersion::V03, (0, 3, 0), "mod-scope").is_err());
        for interface in V04_GATED {
            assert_eq!(
                import_rule(ApiVersion::V04, (0, 4, 0), interface).unwrap(),
                ImportRule::Gated
            );
            assert!(import_rule(ApiVersion::V03, (0, 4, 0), interface).is_err());
            let tokens = import_any_permissions(interface, None);
            assert!(!tokens.is_empty(), "V04 gated interface {interface} must map to >=1 token");
            for &token in tokens {
                assert!(capability(token).unwrap().interfaces.contains(interface));
            }
        }
        assert_eq!(
            import_any_permissions("external-bridge", None),
            &["net.localhost", "net.http"]
        );
        assert_eq!(
            import_any_permissions("external-bridge", Some("http-request")),
            &["net.localhost", "net.http"]
        );
        assert_eq!(
            import_any_permissions("external-bridge", Some("ws-connect")),
            &["net.localhost", "net.http"]
        );
        assert_eq!(
            import_any_permissions("external-bridge", Some("telemetry-broadcast")),
            &["net.localhost"]
        );
        assert_eq!(import_permission("external-bridge", None), None);
        assert_eq!(
            import_permission("external-bridge", Some("telemetry-broadcast")),
            Some("net.localhost")
        );
        assert_eq!(
            import_rule(ApiVersion::V04, (0, 4, 0), "motion-types").unwrap(),
            ImportRule::Ungated
        );
        assert!(import_rule(ApiVersion::V03, (0, 4, 0), "motion-types").is_err());
        let pose_err = validate_permission(ApiVersion::V03, "anim.pose").unwrap_err();
        assert!(pose_err.to_string().contains("requires api = \"0.4\""));
        validate_permission(ApiVersion::V04, "anim.pose").unwrap();
        assert!(import_rule(ApiVersion::V03, (1, 0, 0), "forms").is_err());
        assert_eq!(
            import_rule(ApiVersion::V02, (0, 1, 0), "storage").unwrap(),
            ImportRule::Gated
        );
    }

    /// The launcher, the source template and the schema take their lists from here through
    /// the schema, so a new API or permission is added to all of them or a test fails.
    #[test]
    fn the_catalog_schema_lists_what_the_game_takes() {
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../../../schemas/codemod/codemods-index.schema.json"
        ))
        .unwrap();
        let fields = &schema["$defs"]["release"]["properties"];
        assert_eq!(
            fields["api"]["enum"],
            serde_json::json!(crate::manifest::API_VERSIONS)
        );
        // The script rule's list is what a script manifest may ask for.
        let script_rule = schema["$defs"]["release"]["allOf"]
            .as_array()
            .unwrap()
            .iter()
            .find(|rule| rule["if"]["required"][0] == "scripts")
            .unwrap();
        for runtime in ["luau", "script-host"] {
            let taken: Vec<_> = crate::manifest::API_VERSIONS
                .iter()
                .filter(|api| {
                    crate::Manifest::parse(&format!(
                        "id = \"script-mod\"\nname = \"A\"\nversion = \"1.0.0\"\napi = \"{api}\"\n\
                         runtime = \"{runtime}\"\nscripts = [\"main.lua\"]\nauthors = [\"T\"]\n\
                         license = \"MIT\"\ndescription = \"A\"\nfunction-prefix = \"A_\"\n"
                    ))
                    .is_ok()
                })
                .collect();
            assert_eq!(script_rule["then"]["properties"]["api"]["enum"], serde_json::json!(taken), "{runtime}");
        }
        let newest = ApiVersion::parse(crate::manifest::API_VERSIONS.last().unwrap()).unwrap();
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list
        };
        let listed: Vec<String> =
            serde_json::from_value(fields["permissions"]["items"]["enum"].clone()).unwrap();
        assert_eq!(
            sorted(listed),
            sorted(tokens(newest).map(String::from).collect()),
            "update the schema, then the launcher's and the source template's lists"
        );
    }
}
