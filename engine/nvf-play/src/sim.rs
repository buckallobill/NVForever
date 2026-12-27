//! The simulation as a resource: `fnv_sim::World` over the loaded plugins, its game clock
//! running in real time while the player is in the world.

use crate::{PlaySet, PlayState};
use bevy::prelude::*;
use fnv_sim::FormId;
// What the tests below build their simulations from.
#[cfg(test)]
use fnv_esm::{LoadOrder, Schema};
#[cfg(test)]
use fnv_sim::{FormStore, RefTable, SimConfig, World};
#[cfg(test)]
use fnv_world::WorldIndex;

// The resource and what reads it are in `nvf-base` (#9334), under their old names here.
pub use nvf_base::sim::{actor_ref, creature_ref, SimState, MIN_DRAWN_SCALE};

/// Run condition: a game setting changed at run time (or a load put other changes in place)
/// since the system last looked, for what is read from the settings into a resource.
pub(crate) fn settings_changed(sim: Option<Res<SimState>>, mut seen: Local<u64>) -> bool {
    sim.is_some_and(|s| std::mem::replace(&mut *seen, s.world.settings_generation()) != *seen)
}

/// The name a placed reference goes by, with the names this crate gives itself.
pub trait RefNames {
    /// [`SimState::ref_name_with`], naming NVForever's poker tables (blackjack tables in
    /// the plugins, `crate::poker_tables`).
    fn ref_name<'s>(&'s self, game: Option<&'s fnv_game::Game<'_>>, form_id: u32) -> Option<std::borrow::Cow<'s, str>>;
}

impl RefNames for SimState {
    fn ref_name<'s>(&'s self, game: Option<&'s fnv_game::Game<'_>>, form_id: u32) -> Option<std::borrow::Cow<'s, str>> {
        self.ref_name_with(game, form_id, |sim| crate::poker_tables::is_poker_table(sim, FormId(form_id)).then(crate::poker_tables::name))
    }
}

/// A placed reference of nothing in particular, for [`SimState::over_placed`].
#[cfg(test)]
pub(crate) fn placed_ref(id: u32) -> fnv_sim::refs::PlacedRef {
    fnv_sim::refs::PlacedRef {
        id: FormId(id),
        sig: *b"REFR",
        edid: None,
        base: FormId(0x100),
        cell: Some(FormId(0x200)),
        stored_in: Some(FormId(0x200)),
        plugin: 0,
        flags: 0,
        in_persistent_group: false,
        pos: [0.0; 3],
        rot: [0.0; 3],
        scale: None,
        count: None,
        ammo: None,
        health: None,
        owner: None,
        lock: None,
        teleport: None,
        enable_parent: None,
        linked: None,
        patrol_idle: None,
        patrol_topic: None,
        merchant_container: None,
        marker_reputation: None,
        open_by_default: false,
        primitive: None,
        activate_parents: Vec::new(),
        parent_activate_only: false, ignored_by_sandbox: false,
        prompt: None,
        radiation: None,
        radius: None,
        encounter_zone: None,
        level_modifier: None,
        map_marker: None,
        radio: None,
    }
}


pub struct SimPlugin;

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        // Before the scripts, so a frame's scripts all see that frame's game time (one
        // order every frame; which comes first in the game is [hypothesis]: the capture of
        // docs/spec-notes/layer5-captures.md §9 only shows a quest script's own clock
        // change reaching object scripts in the same frame).
        app.init_resource::<crate::coop_hold::CoopHold>().add_systems(Update, advance_clock.run_if(in_state(PlayState::Playing).or_else(coop_world_runs)).before(PlaySet::Scripts));
    }
}

/// Game time runs at TimeScale while the player is in the world, not in the container
/// and inventory menus (`PlayState::Menu`) [observed for the container menu: the game
/// clock stopped there, docs/spec-notes/layer5-captures.md §8.3 e; it kept running in the
/// console and Wait menus, docs/spec-notes/simulation.md §5b]. It stops in a conversation
/// with the player as well (`PlayState::Dialogue`) [owner ruling 2026-10-10: a
/// conversation with the player pauses the game; `crate::dialogue`].
/// Another co-op player is in play: this player's menu does not stop game time (a loading
/// screen still does).
fn coop_world_runs(hold: Res<crate::coop_hold::CoopHold>, state: Res<State<PlayState>>) -> bool {
    hold.world_runs() && *state.get() != PlayState::Loading
}

fn advance_clock(time: Res<Time>, mut sim: ResMut<SimState>) {
    if let Err(e) = sim.world.advance_real_seconds(time.delta_secs_f64()) {
        warn_once!("game clock: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is read into a resource is read again after a script changed a setting, once
    /// for each change (#9723).
    #[test]
    fn settings_changed_runs_a_system_once_for_each_change() {
        #[derive(Resource, Default)]
        struct Runs(u32);
        let mut app = App::new();
        app.init_resource::<Runs>().insert_resource(test_world::sim(Vec::new(), Vec::new()));
        app.add_systems(Update, (|mut runs: ResMut<Runs>| runs.0 += 1).run_if(settings_changed));
        let mut runs = |change: Option<f32>| {
            if let Some(v) = change {
                let mut sim = app.world_mut().resource_mut::<SimState>();
                sim.world.change_setting("fRepairMax", fnv_sim::settings::Setting::Float(v)).unwrap();
            }
            app.update();
            app.world().resource::<Runs>().0
        };
        assert_eq!([runs(None), runs(None), runs(Some(3.0)), runs(None), runs(Some(4.0))], [0, 0, 1, 1, 2]);
    }

    /// #3124: a created creature (PlaceAtMe of a CREA, PlaceLeveledActorAtMe of an LVLC) is a
    /// creature as a placed ACRE is; a created NPC, a placed ACHR and an item are not.
    #[test]
    fn created_creatures_are_creatures_as_placed_ones_are() {
        assert!(creature_ref(Some(*b"ACRE"), None));
        assert!(!creature_ref(Some(*b"ACHR"), None) && !creature_ref(Some(*b"REFR"), None));
        assert!(creature_ref(None, Some(*b"CREA")) && creature_ref(None, Some(*b"LVLC")));
        assert!(!creature_ref(None, Some(*b"NPC_")) && !creature_ref(None, Some(*b"LVLN")) && !creature_ref(None, Some(*b"MISC")) && !creature_ref(None, None));

        // Over a simulation: a creature and an NPC made at run time (bases known by their
        // signatures alone, as hitvol's tests make them).
        let mut forms = FormStore::default();
        forms.sigs.insert(FormId(0x10), *b"CREA");
        forms.sigs.insert(FormId(0x11), *b"NPC_");
        let forms: &'static FormStore = Box::leak(Box::new(forms));
        let refs: &'static RefTable = Box::leak(Box::default());
        let mut sim = SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) };
        let creature = sim.world.place(FormId(0x10), None, [0.0; 3], [0.0; 3], 1).unwrap().0;
        let npc = sim.world.place(FormId(0x11), None, [0.0; 3], [0.0; 3], 1).unwrap().0;
        assert!(sim.is_creature(creature) && sim.is_actor(creature));
        assert!(!sim.is_creature(npc) && sim.is_actor(npc));
    }

    /// #3445: the screen never shows an Editor ID as a reference's name.
    #[test]
    fn a_nameless_base_is_shown_without_a_name() {
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm};
        let actor = |id: u32, name: Option<&str>| BaseForm {
            id: FormId(id),
            sig: *b"CREA",
            edid: Some(format!("Edid{id:X}")),
            name: name.map(str::to_string),
            script: None,
            prompt: None,
            voice_filter: false,
            data: BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None }),
        };
        let sim = test_world::sim(vec![actor(0x10, None), actor(0x11, Some("Deathclaw")), actor(0x12, Some(""))], vec![test_world::placed(0x20, 0x10), test_world::placed(0x21, 0x11), test_world::placed(0x22, 0x12)]);
        // The log's name falls back on the Editor ID; the screen's does not.
        assert_eq!(sim.ref_name(None, 0x20).as_deref(), Some("Edid10"));
        assert_eq!(sim.ref_shown_name(None, 0x20), None);
        assert_eq!(sim.ref_shown_name(None, 0x21).as_deref(), Some("Deathclaw"));
        assert_eq!(sim.ref_shown_name(None, 0x22), None);
        assert_eq!(sim.ref_shown_name(None, 0x99), None);
    }

    #[test]
    fn created_actors_are_actors_as_placed_ones_are() {
        assert!(actor_ref(Some(*b"ACHR"), None) && actor_ref(Some(*b"ACRE"), None));
        assert!(!actor_ref(Some(*b"REFR"), None));
        // PlaceAtMe of an NPC, a creature or a leveled list of either.
        for base in [b"NPC_", b"CREA", b"LVLN", b"LVLC"] {
            assert!(actor_ref(None, Some(*base)), "{base:?}");
        }
        // A created item or container is not.
        assert!(!actor_ref(None, Some(*b"MISC")) && !actor_ref(None, Some(*b"CONT")) && !actor_ref(None, None));
    }

    #[test]
    fn new_with_mod_roots_applies_modular_game_settings_without_touching_vanilla_when_absent() {
        fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
            let mut out = sig.to_vec();
            out.extend_from_slice(&(data.len() as u16).to_le_bytes());
            out.extend_from_slice(data);
            out
        }
        fn rec(sig: &[u8; 4], id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
            let body: Vec<u8> = subs.iter().flatten().copied().collect();
            let mut out = sig.to_vec();
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&body);
            out
        }
        fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut out = b"GRUP".to_vec();
            out.extend_from_slice(&((body.len() + 24) as u32).to_le_bytes());
            out.extend_from_slice(sig);
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(body);
            out
        }

        let tes4 = rec(b"TES4", 0, &[sub(b"HEDR", &[0u8; 12])]);
        let gmsts = [
            rec(b"GMST", 0x201, &[sub(b"EDID", b"fSimModularFloat\0"), sub(b"DATA", &4.5f32.to_le_bytes())]),
            rec(b"GMST", 0x202, &[sub(b"EDID", b"iSimModularInt\0"), sub(b"DATA", &3i32.to_le_bytes())]),
            rec(b"GMST", 0x203, &[sub(b"EDID", b"sSimModularLabel\0"), sub(b"DATA", b"Vanilla\0")]),
        ]
        .concat();
        let bytes = [tes4, top(b"GMST", &gmsts)].concat();
        let plugins = [fnv_esm::Plugin::parse(&bytes, "SimModularGmst.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let schema = Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap();
        let index = WorldIndex::default();

        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("nvf-sim-gmst-{}-{stamp}", std::process::id()));
        let empty = root.join("EmptyData");
        let modded = root.join("ModData");
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(modded.join("NVSE/Plugins/Tweaks/GameSettings")).unwrap();
        std::fs::write(
            modded.join("NVSE/Plugins/Tweaks/GameSettings/10_override.ini"),
            "[GameSettings]\nfSimModularFloat = 18.25\niSimModularInt = 11\nsSimModularLabel = \"Modded\"\n",
        )
        .unwrap();

        let vanilla = SimState::new_with_mod_roots(&lo, &schema, &index, &[empty]);
        assert_eq!(vanilla.world.setting_f32("fSimModularFloat"), Some(4.5));
        assert_eq!(vanilla.world.setting_f32("iSimModularInt"), Some(3.0));
        assert_eq!(vanilla.world.setting_value("sSimModularLabel"), Some(&fnv_sim::settings::Setting::Str("Vanilla".into())));

        let overridden = SimState::new_with_mod_roots(&lo, &schema, &index, &[modded]);
        assert_eq!(overridden.world.setting_f32("fSimModularFloat"), Some(18.25));
        assert_eq!(overridden.world.setting_f32("iSimModularInt"), Some(11.0));
        assert_eq!(overridden.world.setting_value("sSimModularLabel"), Some(&fnv_sim::settings::Setting::Str("Modded".into())));

        let _ = std::fs::remove_dir_all(&root);
    }
}

/// A simulation made by hand for tests: forms and references in memory, no game data.
#[cfg(test)]
pub(crate) mod test_world {
    use super::*;
    use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Door, Item, ItemKind};
    use fnv_sim::refs::PlacedRef;

    fn base(id: u32, data: BaseData) -> BaseForm {
        BaseForm { id: FormId(id), sig: *b"MISC", edid: Some(format!("Edid{id:X}")), name: None, script: None, prompt: None, voice_filter: false, data }
    }

    pub(crate) fn item_base(id: u32) -> BaseForm {
        base(id, BaseData::Item(Item { kind: ItemKind::Aid, value: Some(1), money: None, auto_worth: None, weight: Some(0.5), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None }))
    }

    pub(crate) fn door_base(id: u32) -> BaseForm {
        base(id, BaseData::Door(Door { automatic: false, minimal_use: false }))
    }

    /// A plain reference of `base` nowhere in particular.
    pub(crate) fn placed(id: u32, base: u32) -> PlacedRef {
        PlacedRef {
            id: FormId(id),
            sig: *b"REFR",
            edid: None,
            base: FormId(base),
            cell: None,
            stored_in: None,
            plugin: 0,
            flags: 0,
            in_persistent_group: false,
            pos: [0.0; 3],
            rot: [0.0; 3],
            scale: None,
            count: None,
            ammo: None,
            health: None,
            owner: None,
            lock: None,
            teleport: None,
            enable_parent: None,
            linked: None,
            patrol_idle: None,
            patrol_topic: None,
            merchant_container: None,
            marker_reputation: None,
            open_by_default: false,
            primitive: None,
            activate_parents: Vec::new(),
            parent_activate_only: false, ignored_by_sandbox: false,
            prompt: None,
            radiation: None,
            radius: None,
            encounter_zone: None,
            level_modifier: None,
            map_marker: None,
            radio: None,
        }
    }

    /// These bases (and the player's) and references.
    pub(crate) fn sim(bases: Vec<BaseForm>, placed: Vec<PlacedRef>) -> SimState {
        let mut forms = FormStore::default();
        for b in bases.into_iter().chain([base(FormId::PLAYER_BASE.0, BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None }))]) {
            // `World::place` knows a form by its signature.
            forms.sigs.insert(b.id, b.sig);
            forms.bases.insert(b.id, b);
        }
        let mut refs = RefTable::default();
        for r in placed {
            // In its cell's list, as `RefTable::from_index` puts it (what a cell reset
            // walks).
            if let Some(c) = r.cell {
                refs.by_cell.entry(c).or_default().push(r.id);
            }
            refs.refs.insert(r.id, r);
        }
        let forms: &'static FormStore = Box::leak(Box::new(forms));
        let refs: &'static RefTable = Box::leak(Box::new(refs));
        SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) }
    }
}
