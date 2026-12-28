//! What `nvse_data` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

/// Clone ids: from here for a clone that belongs to no plugin (GetSourceModIndex 255);
/// the calling script's (mod index 0 for a runtime script) from [`CLONE_LOCAL`]
/// [observed: TempCloneForm with and without indexToCallingScript].
pub const CLONE_BASE: u32 = 0xFE00_0000;

pub const CLONE_LOCAL: u32 = 0x00FE_0000;

/// Whether `id` is a temporary clone's identity (from either range above). Each game
/// numbers its own clones, so the host's `0x00FE0018` is not the form a guest's
/// `0x00FE0018` is. Only a described placement can cross games.
pub fn is_clone_alias(id: FormId) -> bool {
    (CLONE_LOCAL + 1..=0x00FF_FFFF).contains(&id.0) || (CLONE_BASE + 1..crate::game::COMPILED_BASE).contains(&id.0)
}

/// A new revision number, never handed out before in this process ([`Game::clones_revision`]).
pub fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Game<'_> {
    /// The original a clone was made from, through clones of clones; `None` if `self.clones`
    /// contains a cycle [design].
    pub fn unclone_checked(&self, mut f: FormId) -> Option<FormId> {
        let mut steps = 0usize;
        while let Some(&o) = self.clones.get(&f) {
            steps += 1;
            if o == f || steps > self.clones.len() {
                return None;
            }
            f = o;
        }
        Some(f)
    }

    /// The original a clone was made from, through clones of clones; the form itself
    /// otherwise (falling back to `f` if a malformed clone cycle is present) [design].
    pub fn unclone(&self, f: FormId) -> FormId {
        self.unclone_checked(f).unwrap_or(f)
    }

    pub fn clones(&self) -> &std::collections::HashMap<FormId, FormId> {
        &self.clones
    }

    /// Snapshot `source`'s session `MODL/` override (if any) onto `clone` at
    /// `TempCloneForm` creation time so pre-clone `SetModelPath` / `SetIdleAnimPath`
    /// edits carry onto `clone`, while post-clone edits to `source` remain isolated
    /// [observed: `w4g_02_tempcloneform_world_proj_csty`,
    /// `w4g_13_isidleplaying_and_idle_replace`].
    pub fn snapshot_model_path(&mut self, source: FormId, clone: FormId) {
        if let Some(val) = self.field_overrides.get(&(source, "MODL/".into())).cloned() {
            self.field_overrides.insert((clone, "MODL/".into()), val);
        }
    }
}

/// Session edits on a directly placeable scene clone. Unchanged fields come from
/// the same authored record on each peer. The frozen placement model can differ
/// from the alias's current MODL after another SetModelPath.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneFields {
    pub model: Option<String>,
    pub name: Option<String>,
    pub edits: std::collections::BTreeMap<String, XVal>,
}

/// The bottom half of the smaller clone range is reserved on the wire.
pub const WIRE_MAX: u32 = 0xFFFF;

pub(crate) struct GuestScene {
    pub local: FormId,
    pub wire: FormId,
    pub bytes: usize,
}

fn safe_model(path: &str) -> bool {
    path.is_empty() || (path.len() <= 260 && path.to_ascii_lowercase().ends_with(".nif")
        && !path.chars().any(|c| c.is_control() || ":*?\"<>|".contains(c))
        && path.split(['/', '\\']).all(|part| !part.is_empty() && !part.ends_with(['.', ' '])))
}

impl SceneFields {
    pub fn supported(&self, data: &crate::GameData, kind: [u8; 4]) -> bool {
        self.model.as_deref().is_none_or(safe_model)
            && self.name.as_ref().is_none_or(|s| s.len() <= 256 && !s.chars().any(char::is_control))
            && self.edits.iter().all(|(key, value)| match (key.as_str(), value) {
                ("MODL/", XVal::Str(path)) => safe_model(path),
                ("DATA/value" | "DATA/weight", XVal::Num(n)) if kind == *b"MISC" => (0.0..=1_000_000.0).contains(n),
                ("DATA/flags", XVal::Num(n)) if kind == *b"PROJ" => n.fract() == 0.0 && (0.0..=65535.0).contains(n),
                ("DATA/speed" | "DATA/impact_force", XVal::Num(n)) if kind == *b"PROJ" => (0.0..=1_000_000.0).contains(n),
                (key, XVal::Ref(raw)) if kind == *b"PROJ" => {
                    let sig = match key {
                        "DATA/light" => *b"LIGH",
                        "DATA/explosion" => *b"EXPL",
                        "DATA/sound" | "DATA/sound_countdown" | "DATA/sound_disable" => *b"SOUN",
                        _ => return false,
                    };
                    *raw == 0 || (!FormId(*raw).is_dynamic() && !is_clone_alias(FormId(*raw))
                        && data.sigs.get(&FormId(*raw)) == Some(&sig))
                }
                _ => false,
            })
    }
}

impl Game<'_> {
    pub fn is_guest_scene_alias(&self, alias: FormId) -> bool {
        self.coop_scene_clones.values().any(|&a| a == alias)
    }

    pub fn scene_fields(&self, alias: FormId, model: Option<String>) -> SceneFields {
        let original = self.unclone(alias);
        let mut edits = std::collections::BTreeMap::new();
        // Mirror live_reads::record_value: only non-projectile, non-model fields inherit
        // subsequent edits to the source. Alias overrides always win.
        let inherit = !self.is_guest_scene_alias(alias) && self.data.sig(original) != Some(*b"PROJ");
        for ((id, key), value) in self.field_overrides.iter() {
            if *id == alias {
                edits.insert(key.clone(), value.clone());
            } else if inherit && *id == original && !key.starts_with("MODL/") {
                edits.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        SceneFields { model, name: self.renamed(alias).map(str::to_owned), edits }
    }

    pub fn guest_scene_ref(&self, host: FormId) -> Option<FormId> {
        Some(self.coop_scene_refs.get(&host)?.local)
    }

    pub fn host_scene_ref(&self, local: FormId) -> Option<FormId> {
        self.coop_scene_refs.iter().find_map(|(&host, p)| (p.local == local).then_some(host))
    }

    /// Project the live budget after replacing this placement.
    pub fn scene_usage(&self, host: FormId, wire: FormId, bytes: usize) -> (usize, usize, usize) {
        let others = self.coop_scene_refs.iter().filter(|(id, _)| **id != host);
        (self.coop_scene_refs.len() + usize::from(!self.coop_scene_refs.contains_key(&host)),
         self.coop_scene_clones.len() + usize::from(!self.coop_scene_clones.contains_key(&wire)),
         bytes + others.map(|(_, p)| p.bytes).sum::<usize>())
    }

    /// Reserve without advancing the script allocator. Imported identities are
    /// leased from the top down and released with their final placement.
    pub fn guest_scene_alias(&self, host: FormId, wire: FormId, original: FormId) -> Option<FormId> {
        let base = if wire.0 < CLONE_BASE { CLONE_LOCAL } else { CLONE_BASE };
        if !self.coop_guest || !self.coop_scene_partition || !host.is_dynamic()
            || !(base + 1..=base + WIRE_MAX).contains(&wire.0)
            || original.0 == 0 || is_clone_alias(original) || original.is_dynamic()
            || !self.world.forms.sigs.get(&original).copied().is_some_and(fnv_sim::world::TemporarySceneBase::supports_kind)
            || self.data.script_of_base(original).is_some() || self.base_script(original).is_some()
            || self.coop_scene_refs.get(&host).is_some_and(|p| p.wire != wire) {
            return None;
        }
        if let Some(&alias) = self.coop_scene_clones.get(&wire) {
            return (self.clones.get(&alias) == Some(&original)).then_some(alias);
        }
        let max = if base == CLONE_LOCAL { 0x1_FFFF } else { crate::retired_scene::MAX_SEQUENCE };
        (self.clone_seq.max(WIRE_MAX) + 1..=max).rev().map(|n| FormId(base + n)).find(|id| {
            self.data.sig(*id).is_none() && self.world.forms.sig(*id).is_none()
                && !self.clones.contains_key(id) && !self.retired_scene_bases.contains_key(id)
        })
    }

    /// Called only after validation and successful placement.
    pub fn bind_guest_scene(&mut self, refs: (FormId, FormId), aliases: (FormId, FormId), original: FormId, fields: SceneFields, bytes: usize) {
        let (host, local) = refs;
        let (wire, alias) = aliases;
        self.coop_scene_refs.insert(host, GuestScene { local, wire, bytes });
        if self.coop_scene_clones.insert(wire, alias).is_none() {
            self.clones.insert(alias, original);
            self.clones_revision = next_revision();
        }
        if let Some(name) = fields.name {
            if self.renamed(alias) != Some(name.as_str()) {
                self.set_name_override(alias, name);
            }
        } else if self.name_overrides.remove(&alias).is_some() {
            self.names_changed();
        }
        let stale: Vec<_> = self.field_overrides.keys()
            .filter(|(id, key)| *id == alias && !fields.edits.contains_key(key))
            .cloned().collect();
        for key in stale {
            self.field_overrides.remove(&key);
        }
        for (key, value) in fields.edits {
            self.field_overrides.insert((alias, key), value);
        }
    }

    pub fn forget_guest_scene(&mut self, host: FormId) -> Option<FormId> {
        let p = self.coop_scene_refs.remove(&host)?;
        let alias = self.coop_scene_clones[&p.wire];
        let last = !self.coop_scene_refs.values().any(|other| other.wire == p.wire);
        self.world.remove_guest_scene(p.local, alias, last);
        if last {
            self.coop_scene_clones.remove(&p.wire);
            self.clones.remove(&alias);
            self.name_overrides.remove(&alias);
            let keys: Vec<_> = self.field_overrides.keys().filter(|(id, _)| *id == alias).cloned().collect();
            for key in keys {
                self.field_overrides.remove(&key);
            }
            self.names_changed();
            self.clones_revision = next_revision();
        }
        Some(p.local)
    }

    pub fn leave_guest_scenes(&mut self) -> Vec<FormId> {
        let hosts: Vec<_> = self.coop_scene_refs.keys().copied().collect();
        hosts.into_iter().filter_map(|id| self.forget_guest_scene(id)).collect()
    }
}
