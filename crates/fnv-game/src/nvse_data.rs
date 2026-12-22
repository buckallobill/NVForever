//! xNVSE's mod local data, GetUserTime, inventory references and temporary clones
//! [documented: their pages; observed: the peer's nvse-data and nvse-inv probes in the
//! original game, 2026-10-26].

use crate::game::Game;
use fnv_script::vm::{ArrayKind, XKey, XVal};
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

fn text(args: &[XVal], k: usize) -> String {
    match args.get(k) {
        Some(XVal::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn form(args: &[XVal], k: usize) -> Option<FormId> {
    match args.get(k)? {
        XVal::Ref(0) => None,
        XVal::Ref(r) => Some(FormId(*r)),
        _ => None,
    }
}

fn yes(b: bool) -> XVal {
    XVal::Num(f64::from(u8::from(b)))
}


/// A new revision number, never handed out before in this process ([`Game::clones_revision`]).
pub(crate) fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Game<'_> {
    /// The original a clone was made from, through clones of clones; the form itself
    /// otherwise.
    pub fn unclone(&self, mut f: FormId) -> FormId {
        while let Some(&o) = self.clones.get(&f) {
            f = o;
        }
        f
    }

    /// Read-only view of active `TempCloneForm` alias -> parent mappings.
    /// A number that changes whenever the clone list does and is never the same in two
    /// games: a reader keyed on it walks `clones` only when it changed (#9315).
    pub fn clones_revision(&self) -> u64 {
        self.clones_revision
    }

    pub fn clones(&self) -> &std::collections::HashMap<FormId, FormId> {
        &self.clones
    }

    /// Snapshot `source`'s session `MODL/` override (if any) onto `clone` at
    /// `TempCloneForm` creation time so pre-clone `SetModelPath` / `SetIdleAnimPath`
    /// edits carry onto `clone`, while post-clone edits to `source` remain isolated
    /// [observed: `w4g_02_tempcloneform_world_proj_csty`,
    /// `w4g_13_isidleplaying_and_idle_replace`].
    pub(crate) fn snapshot_model_path(&mut self, source: FormId, clone: FormId) {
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
    pub(crate) fn is_guest_scene_alias(&self, alias: FormId) -> bool {
        self.coop_scene_clones.values().any(|&a| a == alias)
    }

    pub fn scene_fields(&self, alias: FormId, model: Option<String>) -> SceneFields {
        let original = self.unclone(alias);
        let mut edits = std::collections::BTreeMap::new();
        // Mirror nvse::field: only non-projectile, non-model fields inherit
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

/// The functions of this file; `None` for any other name.
pub(crate) fn call(g: &mut Game, name: &str, subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let v = match name {
        // Keys without regard to case; numbers, strings and forms [observed: nvse-data;
        // the values last for the session, hypothesis].
        "setmodlocaldata" => {
            let v = args.get(1).cloned().unwrap_or(XVal::Num(0.0));
            g.mod_data.insert(text(args, 0).to_lowercase(), (text(args, 0), v));
            XVal::Num(1.0)
        }
        "getmodlocaldata" => g.mod_data.get(&text(args, 0).to_lowercase()).map_or(XVal::Num(0.0), |(_, v)| v.clone()),
        "modlocaldataexists" => yes(g.mod_data.contains_key(&text(args, 0).to_lowercase())),
        "removemodlocaldata" => yes(g.mod_data.remove(&text(args, 0).to_lowercase()).is_some()),
        "getallmodlocaldata" => {
            let entries = g.mod_data.values().map(|(k, v)| (XKey::Str(k.clone()), v.clone())).collect();
            XVal::Array(g.ext.new_array(ArrayKind::StringMap, entries))
        }
        // [documented: GetUserTime; observed: a string map of the 8 keys] the computer's
        // local time.
        "getusertime" => {
            let now = jiff::Timestamp::now().to_zoned_datetime(crate::local_time::system_zone());
            let pairs: [(&str, u32); 8] = [
                ("Year", now.year().max(0) as u32),
                ("Month", now.month() as u32),
                ("DayOfWeek", now.weekday().to_sunday_zero_offset() as u32),
                ("Day", now.day() as u32),
                ("Hour", now.hour() as u32),
                ("Minute", now.minute() as u32),
                ("Second", now.second() as u32),
                ("Millisecond", (now.millisecond() as u32).min(999)),
            ];
            let entries = pairs.iter().map(|(k, v)| (XKey::Str((*k).to_string()), XVal::Num(f64::from(*v)))).collect();
            XVal::Array(g.ext.new_array(ArrayKind::StringMap, entries))
        }
        // [documented: IsInventoryRef; observed: 1 on foreach's reference, 0 on a world
        // reference].
        "isinventoryref" => yes(subject.is_some_and(|r| g.temp_item(r).is_some())),
        // [documented: GetInvRefsForItem] the container's inventory references of an item:
        // one per kind of item here [hypothesis: the original may give one per stack].
        "getinvrefsforitem" => {
            let item = form(args, 0).unwrap_or(FormId(0));
            let c = subject.unwrap_or(FormId(0));
            let has = g.world.inventory_mut(c).map(|inv| inv.iter().any(|(i, n)| i == item && n > 0)).unwrap_or(false);
            let refs = if has { vec![XVal::Ref(g.temp_ref(c, item).0)] } else { Vec::new() };
            let entries = refs.into_iter().enumerate().map(|(i, r)| (XKey::Num(i as f64), r)).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, entries))
        }
        // [documented: IsEquipped; observed: 1 after EquipItem, 0 after UnequipItem] on an
        // inventory reference: its item is worn by its container.
        "isequipped" => match subject.and_then(|r| g.temp_item(r)) {
            Some((c, item)) => yes(g.world.inventory_mut(c).is_ok_and(|inv| inv.is_equipped(item))),
            None => XVal::Num(0.0),
        },
        // [documented: TempCloneForm; IsClonedForm; observed: the clone keeps the
        // original's name, type and fields] a new form standing for the original, for the
        // session.
        "tempcloneform" => {
            // [documented: TempCloneForm; observed: `w6d5p3_27_tempcloneform_caller_clean`]
            // An explicit non-null form overrides the calling reference; an omitted or
            // explicit null (`0`) form falls back to the calling reference's base.
            let original = form(args, 0).or_else(|| subject.and_then(|r| crate::functions::base_of(g, r)));
            let Some(f) = original else { return Some(Ok(XVal::Ref(0))) };
            if g.is_guest_scene_alias(f) {
                return Some(Ok(XVal::Ref(0)));
            }
            let local = args.get(1).is_some_and(XVal::truthy);
            let id = match g.next_clone_identity(local) {
                Ok(id) => id,
                Err(error) => return Some(Err(error)),
            };
            g.snapshot_combat_style(f, id);
            g.snapshot_sound_traits(f, id);
            g.snapshot_explosion_traits(f, id);
            g.snapshot_sound_flags(f, id);
            g.snapshot_magic_traits(f, id);
            g.snapshot_magic_effects(f, id);
            g.snapshot_ammo_traits(f, id);
            g.snapshot_projectile_traits(f, id);
            g.snapshot_weapon_sounds(f, id);
            g.snapshot_object_effect(f, id);
            g.snapshot_weapon_crit_damage(f, id);
            g.snapshot_model_path(f, id);
            g.clones.insert(id, f);
            g.clones_revision = next_revision();
            // A clone of an item goes into containers (MCM's list of mods, `World`).
            g.world.add_clone_item(id, f);
            g.snapshot_armor_overrides(f, id);
            XVal::Ref(id.0)
        }
        // Both the cloned base form and a placed reference whose base is a temporary clone
        // report 1 [observed: `w6d5_28_tempcloneform_scene_bases_placeatme`, icR=1, icB=1].
        "isclonedform" => yes(form(args, 0).or(subject).is_some_and(|f| {
            g.clones.contains_key(&f)
                || crate::functions::base_of(g, f).is_some_and(|b| g.clones.contains_key(&b))
        })),
        _ => return None,
    };
    Some(Ok(v))
}
