// SPDX-License-Identifier: MIT OR Apache-2.0
//! Local events for Code Mod API 0.3.

/// Event kinds for API 0.3 `events-v03`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EventKindV03 {
    PortalTraversed,
    InteropTopic,
    UiMenu,
    SimAgentTick,
    SimAgentMaterialized,
    SimAgentDematerialized,
}

impl EventKindV03 {
    pub const ALL: [Self; 6] = [
        Self::PortalTraversed,
        Self::InteropTopic,
        Self::UiMenu,
        Self::SimAgentTick,
        Self::SimAgentMaterialized,
        Self::SimAgentDematerialized,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::PortalTraversed => "portal-traversed",
            Self::InteropTopic => "interop-topic",
            Self::UiMenu => "ui-menu",
            Self::SimAgentTick => "sim-agent-tick",
            Self::SimAgentMaterialized => "sim-agent-materialized",
            Self::SimAgentDematerialized => "sim-agent-dematerialized",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    pub const fn bit(self) -> u32 {
        match self {
            Self::PortalTraversed => 1 << 5,
            Self::InteropTopic => 1 << 6,
            Self::UiMenu => 1 << 7,
            Self::SimAgentTick => 1 << 8,
            Self::SimAgentMaterialized => 1 << 9,
            Self::SimAgentDematerialized => 1 << 10,
        }
    }
}

/// Event payloads delivered to API 0.3 mods via `on-event-v03`.
#[derive(Clone, Debug, PartialEq)]
pub enum EventV03 {
    PortalTraversed {
        target_mod_id: Option<String>,
        portal_handle: u64,
        actor: u32,
        dst_cell: Option<String>,
    },
    InteropTopic {
        subscriber_mod_id: String,
        publisher_mod_id: String,
        topic: String,
        payload: Vec<u8>,
    },
    UiMenu(crate::phase3f::UiMenuEvent),
    SimAgentTick(crate::phase3h::SimAgentEvent),
    SimAgentMaterialized(crate::phase3h::SimAgentEvent),
    SimAgentDematerialized(crate::phase3h::SimAgentEvent),
}

impl EventV03 {
    pub const fn kind(&self) -> EventKindV03 {
        match self {
            Self::PortalTraversed { .. } => EventKindV03::PortalTraversed,
            Self::InteropTopic { .. } => EventKindV03::InteropTopic,
            Self::UiMenu(_) => EventKindV03::UiMenu,
            Self::SimAgentTick(_) => EventKindV03::SimAgentTick,
            Self::SimAgentMaterialized(_) => EventKindV03::SimAgentMaterialized,
            Self::SimAgentDematerialized(_) => EventKindV03::SimAgentDematerialized,
        }
    }

    pub fn target_mod_id(&self) -> Option<&str> {
        match self {
            Self::InteropTopic {
                subscriber_mod_id, ..
            } => Some(subscriber_mod_id.as_str()),
            Self::PortalTraversed { target_mod_id, .. } => target_mod_id.as_deref(),
            Self::UiMenu(ev) => Some(ev.target_mod_id.as_str()),
            Self::SimAgentTick(ev)
            | Self::SimAgentMaterialized(ev)
            | Self::SimAgentDematerialized(ev) => Some(ev.target_mod_id.as_str()),
        }
    }
}
