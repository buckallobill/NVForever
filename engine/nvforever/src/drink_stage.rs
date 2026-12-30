//! The drinking contest's sips and win shot (nvf-minigames `drink_world`, `fnv_game::drink_table::stage`):
//! while a player's win is danced, every drinker at the table sees it through the stage's
//! one camera, and a soft fill light by that camera lights the winner's front.
//!
//! - **The camera** [design]: the player camera is put on `DrinkWorld::stage`'s camera,
//!   looking at its point, each frame after every other system that places it (the
//!   third-person camera, a script's camera, and a knockdown's held view: a drinker who
//!   passed out lies held with the camera on the dancer). When the stage goes, those
//!   systems place the camera again on the next frame. While this player drinks and
//!   before a win, the camera is on `DrinkWorld::shot` the same way: the contest camera
//!   across the counter, the drinkers seen from the front (no fill light).
//! - **The fill light** [design: a co-op frame showed the winner as a
//!   silhouette against the saloon's bright windows; the saloon's own lights over the
//!   tables are north of the table, behind the dancer. Subtle, as the
//!   original's interior fill, no hotspot, nothing on the walls or floor popping on or
//!   off, faded with the dance]: a dim warm point light over the camera, [`FILL_FADE`]
//!   bright, its reach [`FILL_RADIUS`] just past the dancer, so the floor under the light
//!   and the wall behind the dancer (398 away) are out of it. It comes up over
//!   [`FADE_SECONDS`] when the stage starts and goes down as long when it ends, in the
//!   units the cells' lights use (`lights::lumens`, `display_color`). It casts no shadow,
//!   as no cell light does.
//!
//! Log lines start `drink stage:`.

use crate::anim_objects::AnimObjects;
use crate::idles::{self, ActorIdle, IdleSlot, PlayerIdles};
use crate::limbs::ActorRig;
use bevy::prelude::*;
use fnv_actor::idle_play::{IdleKeys, IdlePlay};
use fnv_game::drink_contest::{Event, Who};
use fnv_game::idles::{IdlePov, IdleSource};
use fnv_sim::FormId;
use nvf_assets::actor::{bind_clip, ActorCtx, ActorParts};
use nvf_assets::model::ModelCtx;
use nvf_minigames::drink_contest::{Drink, DrinkEvent, DrinkScreen, Page};
use nvf_minigames::drink_world::DrinkWorld;
use nvf_play::combat::{ActorHit, CombatStats, ForcedHitReaction};
use nvf_play::extra_games::{self, ExtraGames};
use nvf_play::loading::{CoverRequest, Loading, TravelRequest};
use nvf_play::{space, Location, PlayerCamera};
use std::sync::Arc;

/// The fill light's full brightness (a LIGH fade) and reach (game units) [design: under the
/// saloon's own lamps' 1-2; the dancer's chest is about 150 from it, the floor under it
/// 170].
pub const FILL_FADE: f32 = 0.7;
pub const FILL_RADIUS: f32 = 190.0;
/// Its colour, display values [design: a warm white, as the saloon's lamps].
pub const FILL_COLOR: [f32; 3] = [1.0, 0.9, 0.75];
/// How long it takes to come up and to go down (seconds) [design].
pub const FADE_SECONDS: f32 = 0.8;

/// The fill light: its entity, how far up it is (0..1) and where it hangs.
#[derive(Resource, Default)]
struct StageLight {
    entity: Option<Entity>,
    level: f32,
    at: [f32; 3],
}

#[derive(Component)]
struct StageFill;

pub struct DrinkStagePlugin;

impl Plugin for DrinkStagePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<StageLight>()
            .add_systems(Update, (light, camera.after(nvf_play::PlaySet::Physics).after(crate::player_knockdown::follow)))
            .add_systems(
                Update,
                sips.after(nvf_play::PlaySet::Ui)
                    .after(idles::drive)
                    .after(crate::handoff::leave::<crate::coop::HoldLeave>)
                    .before(crate::anim_objects::hold)
                    .before(crate::locomotion::drive),
            );
    }
}

/// [design, #5997] A contest screen can outlast a trip. The bottle's number
/// stays the same, and loading can begin while the old cell is still current.
fn at_bar(bottle: u32, here: Option<&Location>, loading: Option<&Loading>, by_edid: impl FnOnce(&str) -> Option<FormId>) -> bool {
    // The trip ends before the optional wait for a click to uncover the view.
    if loading.is_some_and(|l| l.active() || l.waiting_click) {
        return false;
    }
    let Some(bar) = fnv_game::drink_table::bar_of_bottle(FormId(bottle)) else { return false };
    let Some(cell) = by_edid(bar.cell) else { return false };
    here.and_then(|loc| loc.interior) == Some(cell.0)
}

/// [design, #5997] Every participating screen runs the same shrink plan. Use the
/// screen's final roster (it can filter NPCs at open) and state after the tick:
/// a shrink can also knock its drinker out or settle the contest.
fn drinker(d: &Drink, slot: usize, puppet: impl FnOnce(u8) -> Option<(u32, Entity)>) -> Option<(u32, Option<Entity>)> {
    if d.page != Page::Play || d.contest.slots.get(slot)?.out.is_some() {
        return None;
    }
    match d.contest.drinkers.get(slot)?.who {
        Who::Player(_) if d.me == Some(slot) => (!d.want_leave).then_some((FormId::PLAYER_REF.0, None)),
        Who::Player(id) => puppet(id).map(|(r, root)| (r, Some(root))),
        Who::Npc(r) => Some((r, None)),
    }
}

/// Only ambient idles and our own last sip give way. A script, dialogue or
/// gameplay action (in particular an injection) keeps control of the slot.
fn can_sip<C>(slot: &IdleSlot<C>, actor: Option<Entity>, active: &[Sip]) -> bool {
    slot.playing().is_none_or(|p| {
        matches!(p.source, IdleSource::Fidget | IdleSource::HolsteredFidget | IdleSource::FurnitureFidget | IdleSource::PackageIdles | IdleSource::MarkerIdles)
            || (p.source == IdleSource::Script && active.iter().any(|s| s.actor == actor && s.serial == p.serial && s.idle == p.idle))
    })
}

/// One pass even for a looping record. Start afresh on each drink, retaining
/// the record number for `anim_objects::hold` on both kinds of rig.
fn start_sip<C>(slot: &mut IdleSlot<C>, idle: u32, clip: C, keys: IdleKeys) -> u32 {
    let serial = slot.start_clip(IdleSource::Script, clip, IdlePlay::new(keys, Some(1)));
    if let Some(p) = slot.cur.as_mut() {
        p.idle = idle;
    }
    serial
}

/// A replacement can leave the sip in the outgoing slot, which still holds
/// its prop. Cut only our own playback, never the get-up or dance over it.
fn keep_sip<C>(slot: &mut IdleSlot<C>, sip: &Sip, eligible: bool) -> bool {
    // ActorIdle can be removed when empty. A new component starts counting
    // serials from zero again, even on the same entity.
    let ours = |p: &idles::Playing<C>| p.serial == sip.serial && p.idle == sip.idle;
    if slot.prev.as_ref().is_some_and(ours) {
        slot.prev = None;
    }
    if !slot.cur.as_ref().is_some_and(ours) {
        return false;
    }
    if !eligible {
        slot.cur = None;
    }
    eligible
}

struct Sip {
    slot: usize,
    reference: u32,
    actor: Option<Entity>,
    idle: u32,
    serial: u32,
}

type DrinkerRig = (Entity, &'static ActorRig, Option<&'static mut ActorIdle>, Option<&'static crate::furniture::OnFurniture>);
type Interrupted = Or<(crate::furniture::Fallen, With<crate::furniture::GetUp>)>;

#[allow(clippy::too_many_arguments)]
fn sips(
    mut commands: Commands,
    mut events: MessageReader<DrinkEvent>,
    (screen, extra): (Res<DrinkScreen>, Option<Res<ExtraGames>>),
    (coop, here): (Option<Res<crate::coop::Coop>>, Option<Res<Location>>),
    (loading, mut trips, mut covers): (Option<Res<Loading>>, MessageReader<TravelRequest>, MessageReader<CoverRequest>),
    script: Option<Res<nvf_play::script::ScriptState>>,
    (mut hits, mut forced): (MessageReader<ActorHit>, MessageReader<ForcedHitReaction>),
    (stats, mut last_hits): (Option<Res<CombatStats>>, Local<u32>),
    down: Option<Res<crate::player_knockdown::PlayerKnockdown>>,
    (mut player, player_body): (ResMut<PlayerIdles>, Option<Res<crate::player_body::PlayerBody>>),
    mut actors: Query<DrinkerRig, With<nvf_play::RefVisual>>,
    interrupted: Query<(), Interrupted>,
    objects: Res<AnimObjects>,
    (mut parts, mut models): (ResMut<ActorParts>, ModelCtx),
    mut active: Local<Vec<Sip>>,
) {
    let count = stats.as_ref().map_or(0, |s| s.player_hits);
    let hit = std::mem::replace(&mut *last_hits, count) != count;
    // Loading sets its flags in Sync. Drain our own readers even between contests.
    let requested = !trips.is_empty() || !covers.is_empty();
    trips.clear();
    covers.clear();
    if active.is_empty() && events.is_empty() {
        hits.clear();
        forced.clear();
        return;
    }
    let struck: Vec<_> = hits.read().map(|h| h.form_id).chain(forced.read().map(|h| h.form_id)).collect();
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    // Keep running while away to release our idles and drain missed shrinks.
    let contest = screen.0.as_ref().filter(|d| {
        !requested && extra_games::enabled(extra.as_deref()) && at_bar(d.bottle, here.as_deref(), loading.as_deref(), |edid| game?.data.by_edid(edid))
    });
    let target = |slot| {
        let (r, root) = drinker(contest?, slot, |id| coop.as_deref()?.drinking_puppet(id, here.as_deref()?))?;
        let player_down = r == FormId::PLAYER_REF.0 && (hit || down.as_ref().is_some_and(|k| k.active()));
        let fighting = root.is_none() && r != FormId::PLAYER_REF.0 && game?.awareness.state(FormId(r)).in_combat();
        (!player_down && !fighting && !struck.contains(&r) && !idles::out_cold(game?, r)).then_some((r, root))
    };
    active.retain(|sip| {
        let keep = target(sip.slot).is_some_and(|(r, root)| r == sip.reference && (root.is_none() || root == sip.actor));
        match sip.actor {
            None => keep_sip(&mut player.third, sip, keep),
            Some(e) => {
                let Ok((_, _, Some(mut idle), seat)) = actors.get_mut(e) else { return false };
                keep_sip(&mut idle.0, sip, keep && !interrupted.contains(e) && !seat.is_some_and(|s| s.leaving()))
            }
        }
    });
    for e in events.read() {
        let Event::Shrink { slot, step, .. } = e.event else { continue };
        let Some(game) = game.filter(|_| contest.is_some_and(|d| d.bottle == e.bottle)) else { continue };
        let Some((reference, root)) = target(slot) else { continue };
        let body = if reference == FormId::PLAYER_REF.0 {
            if !can_sip(&player.third, None, &active) {
                continue;
            }
            None
        } else {
            let body = match root {
                Some(e) => actors.get_mut(e).ok().filter(|(_, rig, ..)| rig.reference == reference),
                None => actors.iter_mut().find(|(_, rig, ..)| rig.reference == reference),
            };
            let Some((entity, rig, current, seat)) = body else { continue };
            if interrupted.contains(entity) || seat.is_some_and(|s| s.leaving()) || current.as_ref().is_some_and(|i| !can_sip(&i.0, Some(entity), &active)) {
                continue;
            }
            Some((entity, rig, current))
        };
        let skel = match &body {
            Some((_, rig, _)) => &rig.skel,
            None => {
                let Some((_, skel, _)) = player_body.as_deref().and_then(|b| b.script_rig_ref(false)) else { continue };
                skel
            }
        };
        let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
        let Some((idle, clip)) = ["aoDrinkingStandingA", "aoDrinkingStandingB"].into_iter().find_map(|name| {
            let (idle, model) = objects.idle_for_object(name)?;
            let path = idles::clip_path_for(game, FormId(reference), Some(IdlePov::Third), FormId(idle), |p| ctx.models.data.vfs.exists(p))?;
            let clip = ctx.clip(&path)?;
            if !clip.tracks.iter().any(|(name, _)| nvf_assets::actor::clip_target(skel, name).is_some()) {
                return None;
            }
            // Use hold's cache. Even a model without any drawable shapes can have a rig.
            let prepared = ctx.models.model_for_idle(model, idle, &clip)?;
            if prepared.rig.as_ref()?.shapes.is_empty() && !prepared.particles {
                return None;
            }
            Some((idle, clip))
        }) else {
            warn!("drink stage: no standing drink with a usable clip and prop");
            continue;
        };
        let keys = IdleKeys::read(clip.start, clip.stop, &clip.text_keys);
        let (actor, serial) = if let Some((entity, rig, current)) = body {
            let bound = Arc::new(bind_clip(&rig.skel, clip));
            let serial = match current {
                Some(mut i) => start_sip(&mut i.0, idle, bound, keys),
                None => {
                    let mut i = ActorIdle::default();
                    let serial = start_sip(&mut i.0, idle, bound, keys);
                    commands.entity(entity).insert(i);
                    serial
                }
            };
            (Some(entity), serial)
        } else {
            (None, start_sip(&mut player.third, idle, clip, keys))
        };
        active.push(Sip { slot, reference, actor, idle, serial });
        info!("drink stage: slot {slot} sip {step} on {reference:08X} (idle {idle:08X})");
    }
}

/// The player camera on the stage's camera while a win is danced, else on the contest's
/// camera while this player drinks.
fn camera(world: Option<Res<DrinkWorld>>, mut cams: Query<&mut Transform, With<PlayerCamera>>) {
    let Some(view) = world.as_deref().and_then(|w| w.stage.or(w.shot)) else { return };
    let Ok(mut t) = cams.single_mut() else { return };
    let want = Transform::from_translation(space::to_bevy(view.camera)).looking_at(space::to_bevy(view.look_at), Vec3::Y);
    if want.translation.is_finite() && want.rotation.is_finite() {
        t.translation = want.translation;
        t.rotation = want.rotation;
    }
}

/// The fill light faded up with the stage and down after it.
fn light(mut commands: Commands, time: Res<Time>, world: Option<Res<DrinkWorld>>, mut st: ResMut<StageLight>, mut fills: Query<(&mut Transform, &mut PointLight), With<StageFill>>) {
    let view = world.as_deref().and_then(|w| w.stage);
    if view.is_none() && st.entity.is_none() {
        return;
    }
    if let Some(v) = view {
        st.at = v.light;
    }
    let target = if view.is_some() { 1.0 } else { 0.0 };
    let step = time.delta_secs() / FADE_SECONDS;
    let was = st.level;
    st.level = if target > was { (was + step).min(1.0) } else { (was - step).max(0.0) };
    let full = crate::lights::lumens(FILL_FADE, crate::sky::light_unit());
    // Smooth at both ends.
    let k = st.level * st.level * (3.0 - 2.0 * st.level);
    match st.entity {
        None => {
            let e = commands
                .spawn((
                    Name::new("Drinking contest fill light"),
                    StageFill,
                    PointLight { color: crate::lights::display_color(FILL_COLOR), intensity: full * k, range: FILL_RADIUS, shadow_maps_enabled: false, ..default() },
                    Transform::from_translation(space::to_bevy(st.at)),
                    crate::place_layers::SlotAware,
                ))
                .id();
            st.entity = Some(e);
            let [x, y, z] = st.at;
            info!("drink stage: the fill light comes up at ({x:.0}, {y:.0}, {z:.0}) over {FADE_SECONDS}s, fade {FILL_FADE}, reach {FILL_RADIUS}");
        }
        Some(e) if st.level <= 0.0 && view.is_none() => {
            commands.entity(e).try_despawn();
            st.entity = None;
            info!("drink stage: the fill light is down");
        }
        Some(e) => {
            if let Ok((mut t, mut l)) = fills.get_mut(e) {
                t.translation = space::to_bevy(st.at);
                l.intensity = full * k;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_game::drink_contest::{Drinker, Why};
    use fnv_game::drink_table::BARS;
    use nvf_minigames::drink_contest::{DrinkLink, DrinkStart};

    #[test]
    fn a_known_bottle_only_allows_sips_in_its_own_interior() {
        let bar = &BARS[0];
        let here = Location { world: 7, interior: Some(41) };
        let allowed = |loc: Option<&Location>| at_bar(bar.bottle().0, loc, None, |edid| (edid == bar.cell).then_some(FormId(41)));
        assert!(allowed(Some(&here)));
        assert!(!allowed(Some(&Location { interior: Some(42), ..here })));
        assert!(!allowed(Some(&Location { interior: None, ..here })));
        assert!(!allowed(None));
        assert!(!at_bar(bar.bottle().0, Some(&here), None, |_| None));
    }

    #[test]
    fn loading_cuts_a_sip_even_before_the_cell_changes() {
        let here = Location { world: 7, interior: Some(41) };
        let mut loading = Loading::default();
        let allowed = |loading: &Loading| at_bar(BARS[0].bottle().0, Some(&here), Some(loading), |_| Some(FormId(41)));
        assert!(allowed(&loading));
        let mut slot = IdleSlot::default();
        let keys = IdleKeys { length: 1.0, loop_range: None, blend_in: 0.1, blend_out: 0.1 };
        let serial = start_sip(&mut slot, 42, (), keys);
        let sip = Sip { slot: 0, reference: FormId::PLAYER_REF.0, actor: None, idle: 42, serial };
        loading.cover = true;
        assert!(!keep_sip(&mut slot, &sip, allowed(&loading)));
        assert!(slot.is_empty());
        loading.cover = false;
        loading.waiting_click = true;
        assert!(!allowed(&loading));
        loading.waiting_click = false;
        assert!(allowed(&loading));
        assert!(slot.is_empty());
    }

    #[test]
    fn the_local_slot_can_follow_a_puppet_and_a_fall_beats_the_drink() {
        let drinkers = [Who::Player(3), Who::Player(0), Who::Npc(71)].into_iter()
            .map(|who| Drinker { who, name: String::new(), endurance: 5 }).collect();
        let start = DrinkStart { bottle: 1, drinkers, seed: 7, stake: 0 };
        let link = DrinkLink { on: true, local: Some(1), ..default() };
        let mut d = Drink::new(&start, &link, 0.0);
        let puppet = |id| (id == 3).then_some((41, Entity::PLACEHOLDER));
        assert_eq!(drinker(&d, 0, puppet), Some((41, Some(Entity::PLACEHOLDER))));
        assert_eq!(drinker(&d, 0, |_| None), None);
        assert_eq!(drinker(&d, 1, puppet), Some((FormId::PLAYER_REF.0, None)));
        assert_eq!(drinker(&d, 2, puppet), Some((71, None)));
        assert_eq!(drinker(&d, 3, puppet), None);
        d.want_leave = true;
        assert_eq!(drinker(&d, 1, puppet), None, "no wait for the leader's answer");
        assert!(d.contest.mark_out(2, 1, Why::OffCentre).is_some());
        assert_eq!(drinker(&d, 2, puppet), None);
        assert_eq!(drinker(&d, 0, puppet), Some((41, Some(Entity::PLACEHOLDER))));
        d.page = Page::Result;
        assert_eq!(drinker(&d, 0, puppet), None);
    }

    #[test]
    fn a_shrink_respects_gameplay_and_scripted_idles_but_can_repeat_a_sip() {
        let keys = IdleKeys::read(0.0, 2.0, &[]);
        let mut slot = IdleSlot::default();
        let actor = Some(Entity::PLACEHOLDER);
        let serial = start_sip(&mut slot, 42, (), keys);
        let active = [Sip { slot: 0, reference: 71, actor, idle: 42, serial }];
        assert!(can_sip(&slot, actor, &active));
        assert!(!can_sip(&slot, None, &active));
        for source in [IdleSource::Stimpak, IdleSource::Script, IdleSource::PackageEnd] {
            slot.start_clip(source, (), IdlePlay::new(keys, Some(1)));
            assert!(!can_sip(&slot, actor, &active));
        }
        slot.start_clip(IdleSource::HolsteredFidget, (), IdlePlay::new(keys, Some(1)));
        assert!(can_sip(&slot, actor, &active));
    }

    #[test]
    fn one_pass_per_sip_and_an_interruption_releases_only_its_own_prop() {
        let keys = IdleKeys { length: 1.0, loop_range: Some((0.2, 0.7)), blend_in: 0.1, blend_out: 0.1 };
        let mut slot = IdleSlot::default();
        let first = start_sip(&mut slot, 42, (), keys);
        assert_eq!(slot.playing().unwrap().idle, 42);
        slot.advance(1.0);
        slot.advance(0.2);
        assert!(slot.is_empty());
        let serial = start_sip(&mut slot, 42, (), keys);
        assert_ne!(serial, first);
        let sip = Sip { slot: 0, reference: 71, actor: None, idle: 42, serial };
        assert!(keep_sip(&mut slot, &sip, true));
        assert!(!keep_sip(&mut slot, &sip, false));
        assert!(slot.is_empty());

        let next = start_sip(&mut slot, 42, (), keys);
        slot.prev = slot.cur.take();
        let dance = slot.start_clip(IdleSource::Script, (), IdlePlay::new(keys, Some(1)));
        let outgoing = Sip { serial: next, ..sip };
        assert!(!keep_sip(&mut slot, &outgoing, false));
        assert!(slot.prev.is_none());
        assert_eq!(slot.playing().unwrap().serial, dance);
    }
}
