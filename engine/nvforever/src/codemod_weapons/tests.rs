use super::*;
use crate::codemod_gltf::tests::build_minimal_glb;
use crate::outfits::tests::{asset_fixture, spawn_fixture_as, TestFiles, WEAPON};
use crate::outfits::{follow_inventory, Equipment};
use crate::weapons::{HeldWeapon, WeaponHold};
use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2c::{Phase2cAction, Phase2cCommand, Phase2cHost, RuntimeFormKind, RuntimeFormSpec, WeaponDef};
use fnv_codemod::{RetireReason, ScopeEvent};
use fnv_sim::Inventory;
use nvf_play::codemod_p2a::fnv_codemod;

/// The game's baton of these tests: a one-handed melee weapon.
pub(crate) const BATON: FormId = FormId(20);
const MOD: &str = "tools";

fn owner() -> OwnerScope {
    OwnerScope::new(SessionEpoch(1), MOD.to_owned(), InstanceGeneration(1), TierKind::Gameplay)
}

/// Has the mod define a weapon; returns its form.
pub(crate) fn define(bridge: &Phase2cBridge, key: &str, clone_from: Option<FormId>, model: Option<&str>) -> FormId {
    let form_id = bridge.allocate_runtime_form(MOD, key, RuntimeFormKind::Weapon).unwrap();
    bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
        owner: owner(),
        token: HandleToken::new(u64::from(form_id)).unwrap(),
        form_id,
        spec: RuntimeFormSpec::Weapon(WeaponDef {
            key: key.into(),
            clone_from: clone_from.map(|f| f.0),
            name: key.into(),
            model: model.map(str::to_owned),
            damage: None,
            fire_rate: None,
            spread: None,
            clip_size: None,
            ammo: None,
            value: None,
            weight: None,
        }),
    })]);
    FormId(form_id)
}

pub(crate) fn hide(bridge: &Phase2cBridge, actor: u32, weapon: FormId) {
    bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetHeldShown { owner: owner(), actor, weapon: weapon.0, shown: false })]);
}

#[test]
fn without_mod_launch_skips_held_weapon_expiry() {
    let mut app = App::new();
    let bridge = Phase2cBridge::default();
    let weapon = define(&bridge, "coil", Some(BATON), None);
    hide(&bridge, 42, weapon);
    assert!(bridge.held_hidden().contains(&(42, weapon.0)));
    let mut time = Time::<()>::default();
    time.advance_by(std::time::Duration::from_secs_f32(TAKING));
    app.insert_resource(bridge.clone()).insert_resource(time).add_plugins(CodemodWeaponsPlugin);
    app.update();
    app.update();
    assert!(bridge.held_hidden().contains(&(42, weapon.0)));
}

fn end_mod(bridge: &Phase2cBridge) {
    bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired { owner: owner(), reason: RetireReason::Unload, targets: Vec::new(), released: Vec::new() })]);
}

/// The baton among the game's weapons.
pub(crate) fn with_baton(world: &mut ActorWorld) {
    let mut baton = world.actors.weapons[&WEAPON].clone();
    baton.anim_type = Some("Melee (1 Hand)".into());
    baton.mod_models = Default::default();
    world.actors.weapons.insert(BATON, baton);
}

/// The mod's folder: a model, a broken one, and a picture.
pub(crate) fn package() -> (tempfile::TempDir, Phase2aBridge) {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("coil.glb"), build_minimal_glb([0.0; 3])).unwrap();
    std::fs::write(assets.join("broken.glb"), b"not a model").unwrap();
    std::fs::write(assets.join("broken.nif"), b"not a model").unwrap();
    let picture = Image::new_fill(Default::default(), bevy::render::render_resource::TextureDimension::D2, &[1, 2, 3, 4], bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb, Default::default());
    std::fs::write(assets.join("coil.dds"), convert::image_dds(&picture, |_| ()).unwrap()).unwrap();
    let bridge = Phase2aBridge::default();
    bridge.register_package_root(MOD, dir.path().to_path_buf());
    (dir, bridge)
}

fn give(app: &mut App, actor: u32, weapon: FormId) {
    let mut inv = Inventory::new();
    inv.add(weapon, 1);
    inv.set_equipped(weapon);
    app.world_mut().resource_mut::<SimState>().world.get(FormId(actor)).unwrap().inventory = Some(inv);
}

/// An NPC drawn holding [`WEAPON`], and a mod that may give it others.
struct Scene {
    app: App,
    actor: Entity,
    reference: u32,
    bridge: Phase2cBridge,
    _files: TestFiles,
    _package: tempfile::TempDir,
}

fn scene() -> Scene {
    let (mut app, actor, files) = spawn_fixture_as(false, with_baton);
    let bridge = Phase2cBridge::default();
    let (package, assets) = package();
    app.insert_resource(bridge.clone()).insert_resource(assets).insert_resource(ScriptState::over_plugins(&[])).init_resource::<Time>();
    app.add_systems(Update, (draw_defined, follow_inventory, hide_held).chain());
    let reference = app.world().get::<ActorRig>(actor).unwrap().reference;
    Scene { app, actor, reference, bridge, _files: files, _package: package }
}

impl Scene {
    /// How the actor holds its weapon: the prefix of its clips.
    fn held_as(&self) -> String {
        self.app.world().get::<WeaponHold>(self.actor).map(|h| h.stance.prefix.to_string()).unwrap_or_default()
    }

    /// The weapon and the names of the shapes in the actor's hand.
    fn in_hand(&mut self) -> Vec<(FormId, String)> {
        let w = self.app.world_mut();
        w.query::<(&HeldWeapon, Option<&nvf_assets::actor::ShapeName>)>().iter(w).map(|(h, name)| (h.weapon, name.map_or_else(String::new, |n| n.0.to_string()))).collect()
    }

    fn entry(&self, id: FormId) -> Option<Weapon> {
        self.app.world().resource::<ActorWorld>().actors.weapons.get(&id).cloned()
    }

    fn provided(&self, path: &str) -> bool {
        self.app.world().resource::<GameData>().vfs.exists(path)
    }
}

#[test]
fn a_cloned_rifle_is_held_as_a_rifle_and_a_cloned_baton_as_a_baton_by_an_npc() {
    let mut s = scene();
    let rifle = define(&s.bridge, "rifle", Some(WEAPON), None);
    let baton = define(&s.bridge, "baton", Some(BATON), None);
    for (weapon, prefix) in [(baton, "1hm"), (rifle, "2hr")] {
        give(&mut s.app, s.reference, weapon);
        s.app.update();
        assert_eq!(s.held_as(), prefix);
        assert_eq!(s.in_hand(), [(weapon, "weapon".to_string())], "the cloned weapon's model");
    }
    // Without a weapon to clone there is nothing to hold it as: the fists.
    let plain = define(&s.bridge, "plain", None, None);
    give(&mut s.app, s.reference, plain);
    s.app.update();
    assert!(s.entry(plain).is_none());
    assert_eq!(s.held_as(), "h2h");
}

#[test]
fn another_player_holds_them_the_same_way() {
    let mut s = scene();
    let rifle = define(&s.bridge, "rifle", Some(WEAPON), None);
    let baton = define(&s.bridge, "baton", Some(BATON), Some("assets/coil.glb"));
    for (weapon, prefix) in [(baton, "1hm"), (rifle, "2hr")] {
        s.app.world_mut().entity_mut(s.actor).insert(PuppetEquipment(Equipment { worn: Vec::new(), weapon: Some(weapon), weapon_mods: 0 }));
        s.app.update();
        assert_eq!(s.held_as(), prefix);
        assert!(s.in_hand().iter().all(|(w, _)| *w == weapon) && !s.in_hand().is_empty());
    }
}

#[test]
fn a_mods_own_model_is_held_and_taken_away_with_it() {
    let mut s = scene();
    let coil = define(&s.bridge, "coil", Some(BATON), Some("assets/coil.glb"));
    give(&mut s.app, s.reference, coil);
    s.app.update();
    assert_eq!(s.held_as(), "1hm", "the cloned weapon's hold");
    let held = s.in_hand();
    assert!(!held.is_empty() && held.iter().all(|(w, name)| *w == coil && name != "weapon"), "{held:?}");
    let path = s.entry(coil).unwrap().model.unwrap();
    assert!(path.starts_with(r"meshes\codemod\provided\") && s.provided(&path), "{path}");

    // Defined again without a model, it looks as the baton, in the hand as well.
    define(&s.bridge, "coil", Some(BATON), None);
    s.app.update();
    assert_eq!(s.in_hand(), [(coil, "weapon".to_string())]);
    assert!(!s.provided(&path), "the file no longer named is taken back");

    // With the mod gone, so is all of it.
    end_mod(&s.bridge);
    s.app.update();
    assert!(s.entry(coil).is_none() && s.entry(BATON).is_some());
}

#[test]
fn a_missing_or_broken_file_leaves_the_cloned_look() {
    let mut s = scene();
    for model in ["assets/none.glb", "assets/none.nif", "assets/broken.glb", "assets/broken.nif", "procedural:box", r"meshes\none.nif"] {
        let id = define(&s.bridge, "coil", Some(BATON), Some(model));
        give(&mut s.app, s.reference, id);
        s.app.update();
        assert_eq!(s.entry(id).unwrap().model.as_deref(), Some("weapon.nif"), "{model}");
        assert_eq!(s.held_as(), "1hm", "{model}");
    }
    // A model of the game itself.
    let id = define(&s.bridge, "coil", Some(BATON), Some(r"meshes\modded.nif"));
    s.app.update();
    assert_eq!(s.entry(id).unwrap().model.as_deref(), Some(r"meshes\modded.nif"));

    // Said once for each reason.
    let mut drawn = Drawn::default();
    let look = DefinedLook { form_id: id.0, mod_id: MOD.into(), key: "coil".into(), weapon: true, clone_from: Some(BATON.0), model: None, icon: None };
    drawn.say(&look, "assets/none.glb", "not there");
    drawn.say(&look, "assets/none.glb", "not there");
    assert_eq!(drawn.told.len(), 1);
}

#[test]
fn a_mods_picture_is_provided_for_the_menus() {
    let mut s = scene();
    let coil = define(&s.bridge, "coil", Some(BATON), None);
    let icon = |s: &mut Scene, path: &str| {
        s.bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetItemIcon { owner: owner(), item: coil.0, icon: Some(path.into()) })]);
        s.app.update();
        s.bridge.resolved_look(coil.0).unwrap_or_default().icon
    };
    let path = icon(&mut s, "assets/coil.dds").unwrap();
    assert!(s.provided(&format!(r"textures\{path}")), "{path}");
    assert_eq!(icon(&mut s, "assets/none.png"), None);
    assert!(!s.provided(&format!(r"textures\{path}")));
}

#[test]
fn a_look_of_its_own_drops_what_belongs_to_the_cloned_models() {
    let mut app = asset_fixture().0;
    let mut world = app.world_mut().resource_mut::<ActorWorld>();
    with_baton(&mut world);
    let source = world.actors.weapons.get_mut(&BATON).unwrap();
    source.first_person = Some(FormId(21));
    source.first_person_model = Some("first.nif".into());
    source.held_world_model = Some("held.nif".into());
    source.addons = vec![FormId(22)];
    let swap = fnv_world::alt_textures::AltTexture { shape: "Shape".into(), index: 0, texture_set: 1, textures: Default::default() };
    world.actors.alt_textures.insert((BATON, *b"MODL"), vec![swap.clone()]);
    let look = |model: bool| DefinedLook { form_id: 0xFE7F_8000, mod_id: MOD.into(), key: "coil".into(), weapon: true, clone_from: Some(BATON.0), model: model.then(|| "assets/coil.glb".into()), icon: None };
    let id = FormId(0xFE7F_8000);
    let mut before = BTreeSet::new();
    assert_eq!(fill_table(&mut world.actors, &[look(false)], &BTreeMap::new(), &mut before), BTreeSet::from([id]));
    let w = &world.actors.weapons[&id];
    assert_eq!((w.model_for(true, 0), w.model_for(false, 0)), (Some("first.nif"), Some("held.nif")));
    assert_eq!(world.actors.alt_textures[&(id, *b"MODL")], [swap]);
    // Nothing new: nobody takes it up again.
    assert!(fill_table(&mut world.actors, &[look(false)], &BTreeMap::new(), &mut before).is_empty());

    let own = BTreeMap::from([(id.0, ResolvedLook { model: Some(r"meshes\own.nif".into()), icon: None })]);
    assert_eq!(fill_table(&mut world.actors, &[look(true)], &own, &mut before), BTreeSet::from([id]));
    let w = &world.actors.weapons[&id];
    assert_eq!((w.model_for(true, 7), w.model_for(false, 7)), (Some(r"meshes\own.nif"), Some(r"meshes\own.nif")));
    assert!(w.addons.is_empty() && !world.actors.alt_textures.contains_key(&(id, *b"MODL")));

    assert_eq!(fill_table(&mut world.actors, &[], &BTreeMap::new(), &mut before), BTreeSet::from([id]));
    assert!(!world.actors.weapons.contains_key(&id));
}

#[test]
fn a_hidden_weapon_is_shown_again_when_put_away_or_when_the_mod_ends() {
    let mut s = scene();
    let coil = define(&s.bridge, "coil", Some(BATON), None);
    let unseen = |s: &Scene| s.app.world().get::<HeldUnseen>(s.actor).is_some();
    give(&mut s.app, s.reference, coil);
    hide(&s.bridge, s.reference, coil);
    s.app.update();
    assert!(unseen(&s));
    // Another weapon in the hand is never hidden, nor the first one when taken up again.
    give(&mut s.app, s.reference, WEAPON);
    s.app.update();
    assert!(!unseen(&s) && s.bridge.held_hidden().is_empty());
    give(&mut s.app, s.reference, coil);
    s.app.update();
    assert!(!unseen(&s));

    hide(&s.bridge, s.reference, coil);
    s.app.update();
    assert!(unseen(&s));
    end_mod(&s.bridge);
    s.app.update();
    assert!(!unseen(&s) && s.bridge.held_hidden().is_empty());
}

#[test]
fn a_weapon_may_be_hidden_just_before_it_is_in_the_hand() {
    assert!(stays_hidden(false, false, 0.0), "on its way to the hand");
    assert!(!stays_hidden(false, false, TAKING), "it never came");
    assert!(stays_hidden(true, true, 100.0), "held");
    assert!(!stays_hidden(false, true, 0.1), "put away");
}
