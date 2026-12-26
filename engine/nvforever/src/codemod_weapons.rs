//! The weapons code mods define (`content.define_weapon`), drawn.
//!
//! A weapon without a record had no entry in the renderer's weapon table
//! (`ActorWorld::actors`), so whoever held one stood there with their fists. Each defined
//! weapon gets the entry of the weapon it was cloned from: stance, grip, holster place and
//! clips, for the player, NPCs and other players alike. Its own `model` takes the place of
//! the cloned one in the hand, on the hip and on the ground, and its `icon` that of the
//! menu picture.
//!
//! A mod's files are read through the package reader every mod asset goes through, checked
//! by loading them once, and provided to the game's file system under a name made of what
//! they hold (`Vfs::provide`), so the code that draws a weapon needs no other way in. A file
//! that is missing or broken leaves the cloned look, with one line in the log.
//!
//! `item-looks.set-held-shown` hides one weapon on one actor ([`hide_held`]).

use crate::actors::ActorWorld;
use crate::codemod_weapon_model as convert;
use crate::limbs::ActorRig;
use crate::outfits::{CreatureArms, Dressed, PuppetEquipment};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use fnv_actor::records::{ActorForms, Weapon};
use fnv_extender::nvse_gaps::EQUIP_SLOT_WEAPON_BIT;
use fnv_sim::FormId;
use nvf_assets::data::GameData;
use nvf_assets::model::ModelCtx;
use nvf_play::codemod_p2a::{Phase2aBridge, MAX_MOD_ASSET_BYTES};
use nvf_play::codemod_p2c::{DefinedLook, Phase2cBridge, ResolvedLook};
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use std::collections::{BTreeMap, BTreeSet};

/// How long a hidden weapon may take to reach its actor's hand before it counts as put
/// away: a mod may equip a weapon and hide it in the same tick [design].
const TAKING: f32 = 2.0;

pub struct CodemodWeaponsPlugin;

impl Plugin for CodemodWeaponsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                draw_defined.run_if(resource_exists::<GameData>).run_if(resource_exists::<ActorWorld>),
                hide_held.before(crate::weapons::reparent),
            )
                .after(crate::codemod_devtools::CodemodHotReloadEvictSet)
                .after(nvf_play::PlaySet::Scripts)
                .run_if(resource_exists::<nvf_play::codemods::Launch>)
                .run_if(resource_exists::<Phase2cBridge>),
        );
    }
}

/// On an actor whose held weapon a mod hides: `weapons::reparent` draws none of its shapes.
#[derive(Component)]
pub struct HeldUnseen;

/// What [`draw_defined`] did.
#[derive(Default)]
pub(crate) struct Drawn {
    /// The bridge's count of changes this was made for.
    seen: Option<u64>,
    /// The weapons given an entry.
    weapons: BTreeSet<FormId>,
    /// The files provided.
    files: BTreeSet<String>,
    /// The lines already logged about files that could not be used.
    told: BTreeSet<String>,
}

/// The two alternate texture lists that belong to a weapon's own models
/// (`ActorForms::weapon_alt_textures`).
const TEXTURE_LISTS: [[u8; 4]; 2] = [*b"MODL", *b"MOD4"];

/// The table entry of a weapon drawn as `source`, with `model` (an archive path) in place
/// of its models.
fn entry(source: &Weapon, key: &str, model: Option<&str>) -> Weapon {
    let mut w = source.clone();
    w.edid = Some(key.to_string());
    if let Some(model) = model {
        w.model = Some(model.to_string());
        w.held_world_model = None;
        w.first_person = None;
        w.first_person_model = None;
        w.mod_models = Default::default();
        w.mod_first_person = Default::default();
        w.mod_first_person_models = Default::default();
        // A hand model worn by the body belongs to the cloned weapon's look.
        w.addons = Vec::new();
    }
    w
}

/// Puts the weapons of `looks` in the table and takes out those `before` that are gone.
/// Returns the ones whose drawing changed; `before` becomes the ones that have an entry.
fn fill_table(actors: &mut ActorForms, looks: &[DefinedLook], files: &BTreeMap<u32, ResolvedLook>, before: &mut BTreeSet<FormId>) -> BTreeSet<FormId> {
    let mut changed = BTreeSet::new();
    let mut now = BTreeSet::new();
    for look in looks.iter().filter(|l| l.weapon) {
        let Some(from) = look.clone_from.map(FormId) else { continue };
        let Some(source) = actors.weapons.get(&from) else { continue };
        let id = FormId(look.form_id);
        let model = files.get(&look.form_id).and_then(|f| f.model.as_deref());
        let drawn = entry(source, &look.key, model);
        let mut same = actors.weapons.get(&id) == Some(&drawn);
        for list in TEXTURE_LISTS {
            // The cloned look's texture changes go with the cloned model.
            let textures = actors.alt_textures.get(&(from, list)).filter(|_| model.is_none()).cloned();
            same &= actors.alt_textures.get(&(id, list)) == textures.as_ref();
            match textures {
                Some(t) => actors.alt_textures.insert((id, list), t),
                None => actors.alt_textures.remove(&(id, list)),
            };
        }
        if !same {
            actors.weapons.insert(id, drawn);
            changed.insert(id);
        }
        now.insert(id);
    }
    for gone in before.difference(&now) {
        actors.weapons.remove(gone);
        for list in TEXTURE_LISTS {
            actors.alt_textures.remove(&(*gone, list));
        }
        changed.insert(*gone);
    }
    *before = now;
    changed
}

impl Drawn {
    /// Provides `file` as `path`.
    fn provide(&mut self, data: &GameData, path: &str, file: Vec<u8>) -> Result<(), String> {
        if !data.vfs.provide(path, file) {
            return Err(format!("{path} could not be provided"));
        }
        self.files.insert(path.to_string());
        Ok(())
    }

    /// The archive path of a look's own model, its files provided and tried.
    fn model(&mut self, look: &DefinedLook, asset: &str, assets: &Phase2aBridge, models: &mut ModelCtx, used: &mut BTreeSet<String>) -> Result<String, String> {
        let lower = asset.to_ascii_lowercase();
        if lower.starts_with("procedural:") {
            return Err("a procedural shape cannot be held".to_string());
        }
        if lower.starts_with("meshes\\") || lower.starts_with("meshes/") {
            let path = fnv_actor::resolve::mesh_path(&lower.replace('/', "\\"));
            return if models.data.vfs.exists(&path) { Ok(path) } else { Err("it is not among the game's files".to_string()) };
        }
        let model = if lower.ends_with(".nif") {
            convert::ConvertedModel { nif: assets.read_mod_asset(&look.mod_id, asset, &[".nif"], MAX_MOD_ASSET_BYTES)?, textures: Vec::new() }
        } else {
            convert::gltf_to_nif(&crate::codemod_gltf::load_mod_gltf(Default::default(), assets, &look.mod_id, asset, None)?)?
        };
        let path = format!(r"meshes\codemod\provided\{}.nif", convert::content_name(&model.nif));
        let mut files = Vec::new();
        for (texture, file) in model.textures {
            let texture = format!(r"textures\{texture}");
            self.provide(&models.data, &texture, file)?;
            files.push(texture);
        }
        let tried = models.model_from_bytes(&path, &model.nif)?;
        if tried.shapes.is_empty() {
            return Err("the model draws nothing".to_string());
        }
        self.provide(&models.data, &path, model.nif)?;
        used.insert(path.clone());
        used.extend(files);
        Ok(path)
    }

    /// The picture of a look, as a path under `textures\`.
    fn icon(&mut self, look: &DefinedLook, asset: &str, assets: &Phase2aBridge, data: &GameData, used: &mut BTreeSet<String>) -> Result<String, String> {
        let bytes = assets.read_mod_asset(&look.mod_id, asset, &[".png", ".dds"], MAX_MOD_ASSET_BYTES)?;
        let picture = crate::codemod_vfx::decode_mod_texture_bytes(asset, &bytes).ok_or("the picture could not be read")?;
        let file = if asset.to_ascii_lowercase().ends_with(".dds") { bytes } else { convert::image_dds(&picture, |_| ())? };
        let path = convert::texture_path(&file);
        let whole = format!(r"textures\{path}");
        self.provide(data, &whole, file)?;
        used.insert(whole);
        Ok(path)
    }

    /// Logs why `asset` is not used, once for each reason.
    fn say(&mut self, look: &DefinedLook, asset: &str, why: &str) {
        let line = format!("code mod {} weapon or item {:?}: {asset} is not used, it looks as what it was cloned from: {why}", look.mod_id, look.key);
        if self.told.insert(line.clone()) {
            warn!("{line}");
        }
    }
}

/// Whether `actor` has an item equipped that is `wanted`, by the rules.
fn has_equipped(sim: Option<&SimState>, actor: FormId, wanted: impl Fn(FormId) -> bool) -> bool {
    sim.and_then(|s| s.world.peek(actor)).and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.equipped().into_iter().any(wanted))
}

/// Who may hold a mod's weapon, and what else [`draw_defined`] needs of the running game.
#[derive(SystemParam)]
pub(crate) struct Holders<'w, 's> {
    script: Option<ResMut<'w, ScriptState>>,
    sim: Option<Res<'w, SimState>>,
    dressed: Query<'w, 's, (&'static ActorRig, Option<&'static Dressed>, Option<&'static CreatureArms>)>,
}

impl Holders<'_, '_> {
    /// Whoever holds one of `changed` takes it up again with its new look.
    fn take_up_again(&mut self, changed: &BTreeSet<FormId>) {
        let Some(rt) = self.script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
        let holds = |w: Option<FormId>| w.is_some_and(|w| changed.contains(&w));
        for (rig, dressed, arms) in &self.dressed {
            if holds(dressed.and_then(|d| d.weapon)) || holds(arms.and_then(|a| a.weapon)) {
                rt.game.gaps.queue_equipped_model_reload(FormId(rig.reference), EQUIP_SLOT_WEAPON_BIT);
            }
        }
        if has_equipped(self.sim.as_deref(), FormId::PLAYER_REF, |w| changed.contains(&w)) {
            rt.game.gaps.queue_equipped_model_reload(FormId::PLAYER_REF, EQUIP_SLOT_WEAPON_BIT);
        }
    }
}

/// Follows the weapons and pictured items the mods defined.
pub(crate) fn draw_defined(
    bridge: Res<Phase2cBridge>,
    assets: Option<Res<Phase2aBridge>>,
    mut world: ResMut<ActorWorld>,
    mut models: ModelCtx,
    mut holders: Holders,
    mut drawn: Local<Drawn>,
) {
    // A new table or a new set of game files starts without what was put in.
    if world.is_added() || models.data.is_added() {
        drawn.seen = None;
    }
    let Some((epoch, looks)) = bridge.defined_looks(drawn.seen) else { return };
    drawn.seen = Some(epoch);
    if looks.is_empty() && drawn.weapons.is_empty() && drawn.files.is_empty() {
        return;
    }
    let mut used = BTreeSet::new();
    let mut files = BTreeMap::new();
    for look in &looks {
        let mut found = ResolvedLook::default();
        if let (Some(asset), Some(assets)) = (&look.model, assets.as_deref()) {
            match drawn.model(look, asset, assets, &mut models, &mut used) {
                Ok(path) => found.model = Some(path),
                Err(why) => drawn.say(look, asset, &why),
            }
        }
        if let (Some(asset), Some(assets)) = (&look.icon, assets.as_deref()) {
            match drawn.icon(look, asset, assets, &models.data, &mut used) {
                Ok(path) => found.icon = Some(path),
                Err(why) => drawn.say(look, asset, &why),
            }
        }
        files.insert(look.form_id, found);
    }
    let changed = fill_table(&mut world.actors, &looks, &files, &mut drawn.weapons);
    bridge.set_resolved_looks(files);
    for path in drawn.files.difference(&used) {
        models.data.vfs.withdraw(path);
    }
    drawn.files = used;
    if changed.is_empty() {
        return;
    }
    info!("code mod weapons: {} drawn, {} changed", drawn.weapons.len(), changed.len());
    holders.take_up_again(&changed);
}

/// Whether a hidden weapon stays hidden: `held` now, seen held before (`was`), hidden for
/// `age` seconds.
fn stays_hidden(held: bool, was: bool, age: f32) -> bool {
    held || (!was && age < TAKING)
}

/// Hides the weapons mods asked to hide on the actors that hold them, and forgets those an
/// actor no longer holds.
pub(crate) fn hide_held(
    mut commands: Commands,
    time: Res<Time>,
    bridge: Res<Phase2cBridge>,
    sim: Option<Res<SimState>>,
    mut body: Option<ResMut<crate::player_body::PlayerBody>>,
    actors: Query<(Entity, &ActorRig, Option<&PuppetEquipment>, Has<HeldUnseen>)>,
    mut known: Local<BTreeMap<(u32, u32), (bool, f32)>>,
) {
    let mut hidden = bridge.held_hidden();
    if hidden.is_empty() && known.is_empty() {
        return;
    }
    known.retain(|pair, _| hidden.contains(pair));
    hidden.retain(|&(actor, weapon)| {
        let equipped = has_equipped(sim.as_deref(), FormId(actor), |w| w == FormId(weapon));
        let held = equipped || actors.iter().any(|(_, rig, friend, _)| rig.reference == actor && friend.is_some_and(|f| f.0.weapon == Some(FormId(weapon))));
        let (was, age) = known.entry((actor, weapon)).or_default();
        *was |= held;
        let stays = stays_hidden(held, *was, *age);
        *age += time.delta_secs();
        if !stays {
            bridge.show_held_again(actor, weapon);
        }
        stays
    });
    let player = hidden.iter().find(|(actor, _)| *actor == FormId::PLAYER_REF.0).map(|&(_, weapon)| FormId(weapon));
    if let Some(body) = body.as_mut().filter(|b| b.unseen_weapon != player) {
        body.unseen_weapon = player;
    }
    for (entity, rig, _, unseen) in &actors {
        let hide = rig.reference != FormId::PLAYER_REF.0 && hidden.iter().any(|(actor, _)| *actor == rig.reference);
        if hide && !unseen {
            commands.entity(entity).insert(HeldUnseen);
        } else if !hide && unseen {
            commands.entity(entity).remove::<HeldUnseen>();
        }
    }
}

#[cfg(test)]
#[path = "codemod_weapons/tests.rs"]
pub(crate) mod tests;
