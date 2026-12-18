//! [design] NVForever pool, inspired by Luke2172's Pool Tables Of The Mojave.
//! Generated balls roll on the cloth and the base game's pool cue follows the aim.
//! [observed: docs/spec-notes/pool.md §7] The tip trails the white by 18 + 42 power.
//!
//! - **The stage**: the camera looks down on the table (nvf-play `pool_camera`); the
//!   player is put in third person with the weapon away meanwhile, so no first-person
//!   arms hang in that view.
//! - **The cloth cleared**: the mod pushes the loose things lying on the table (a vanilla
//!   table's rack and balls) off it as a game starts [observed: ClearTable.txt: what is
//!   within 125 by 72 table units of its middle, 18 to 100 above it]; NVForever puts them
//!   out of sight while the table is played and shows them again after [design: nothing
//!   is moved for good].
//! - **The balls** share a UV sphere. Each skin uses cream from the game's billiards
//!   sheet, tinted for solids and stripes, with two Monofonto number discs [design].
//! - **Watchers**: a co-op player near a table another player plays sees its balls too, as
//!   replayed from each shot's strike (`nvf_play::pool::PoolWatch`).
//! - **The lamp** ([`table_light`]): a soft warm downlight over the cloth while a table is
//!   played (one's own or one watched), fading in as the game starts and out after, so the
//!   balls read in dim rooms [design].

use crate::world::WorldRoot;
use bevy::prelude::*;
use fnv_game::pool;
use nvf_assets::model::{ModelCtx, PreparedModel};
use nvf_play::control::{PlayerControl, Pov};
use nvf_play::pool::{PoolScreen, PoolWatch, TableFrame};
mod balls;
use std::sync::Arc;

/// The cue's tip height, table units [observed: Cue3D.txt].
const CUE_Z: f32 = 28.1;
/// How far the cue's butt is lifted, degrees: clear of the cushion [design; the mod lifts
/// it by what is behind the white, at most 25 degrees, CueLift.txt].
const CUE_LIFT: f32 = 9.0;
/// Model 16 is the cue.
const CUE: usize = 16;

/// [design] The longest bounds axis separates the ends. Compare their transverse
/// spans to find the tapered end, then align the line through the two centres
/// with -X. Using both centres also handles a slightly tilted shaft.
fn cue_alignment((lo, hi): (Vec3, Vec3), points: impl Iterator<Item = Vec3>) -> Option<Mat4> {
    let extent = hi - lo;
    let axis = if extent.x >= extent.y && extent.x >= extent.z { 0 } else if extent.y >= extent.z { 1 } else { 2 };
    let depth = extent[axis] * 0.06;
    let mut ends = [(Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)); 2];
    for p in points {
        let end = if p[axis] <= lo[axis] + depth {
            0
        } else if p[axis] >= hi[axis] - depth {
            1
        } else {
            continue;
        };
        let (min, max) = &mut ends[end];
        *min = (*min).min(p);
        *max = (*max).max(p);
    }
    let mut centres = [Vec3::ZERO; 2];
    let mut widths = [0.0; 2];
    for (i, (min, max)) in ends.into_iter().enumerate() {
        if !min.is_finite() || !max.is_finite() {
            return None;
        }
        centres[i] = (min + max) * 0.5;
        centres[i][axis] = if i == 0 { lo[axis] } else { hi[axis] };
        let mut span = max - min;
        span[axis] = 0.0;
        widths[i] = span.length_squared();
    }
    let i = usize::from(widths[1] < widths[0]);
    let tip = centres[i];
    let shaft = (centres[1 - i] - tip).try_normalize()?;
    Some(Mat4::from_quat(Quat::from_rotation_arc(shaft, Vec3::NEG_X)) * Mat4::from_translation(-tip))
}

fn prepare_cue(models: &mut ModelCtx) -> Option<(Arc<PreparedModel>, Mat4)> {
    let model = models.model_with_cpu(r"meshes\weapons\2handmelee\poolcue.nif")?;
    // PreparedModel bounds include the root as well as each shape's transform.
    let points = model.shapes.iter().filter_map(|s| {
        let bevy::mesh::VertexAttributeValues::Float32x3(vertices) = s.cpu.as_ref()?.attribute(Mesh::ATTRIBUTE_POSITION)? else { return None };
        let transform = model.root * s.transform;
        Some(vertices.iter().map(move |v| transform.transform_point3(Vec3::from_array(*v))))
    }).flatten();
    let align = cue_alignment(model.bounds?, points)? * Mat4::from(model.root);
    Some((model, align))
}

#[derive(Component)]
struct PoolHolder;

#[derive(Resource, Default)]
struct PoolModels {
    sphere: Handle<Mesh>,
    skins: Vec<Handle<StandardMaterial>>,
    cue: Option<(Arc<PreparedModel>, Mat4)>,
    /// Each model's holders, one per table it is drawn on.
    holders: Vec<Vec<Entity>>,
}

#[derive(Resource, Default)]
struct Stage {
    pov: Option<Pov>,
}

pub struct PoolWorldPlugin;

impl Plugin for PoolWorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PoolModels>()
            .init_resource::<Stage>()
            .add_systems(Startup, prepare)
            .add_systems(Update, stage.before(nvf_play::player::BodySet).before(crate::idles::drive))
            .add_systems(PostUpdate, place.before(bevy::transform::TransformSystems::Propagate))
            .add_systems(Update, (clear_cloth, table_light));
    }
}

fn prepare(mut st: ResMut<PoolModels>, mut models: ModelCtx, mut materials: ResMut<Assets<StandardMaterial>>) {
    st.sphere = models.meshes.add(balls::sphere());
    st.skins = balls::materials(&models.data, &mut models.images, &mut materials);
    st.cue = prepare_cue(&mut models);
    if st.cue.is_none() {
        warn!("pool: could not load or align the pool cue");
    }
    st.holders = vec![Vec::new(); CUE + 1];
}

/// Third person with the weapon away while a pool table is open.
fn stage(mut st: ResMut<Stage>, screen: Res<PoolScreen>, mut control: ResMut<PlayerControl>) {
    if screen.0.as_ref().filter(|p| p.frame.is_some()).is_none() {
        if let Some(pov) = st.pov.take() {
            control.pov = pov;
            info!("pool stage: the view is the player's again");
        }
        return;
    }
    if st.pov.is_none() {
        st.pov = Some(control.pov);
        info!("pool stage: the camera over the table, the weapon away");
    }
    control.pov = Pov::Third;
    control.weapon_out = false;
}

/// A ball on the cloth: at its point, turned as it has rolled, the table's scale.
fn ball_at(f: &TableFrame, b: &pool::Ball) -> Transform {
    let [w, x, y, z] = b.rot;
    Transform { translation: Vec3::from(f.sim_to_world(b.pos, pool::BALL_Z)), rotation: f.rotation() * Quat::from_xyzw(x, y, z, w).normalize(), scale: Vec3::splat(f.k) }
}

/// The cue: its tip behind the white along the aim, its shaft (the model's -X) back from
/// there, the butt lifted.
fn cue_at(f: &TableFrame, white: [f32; 2], dir: [f32; 2], power: f32) -> Transform {
    let back = 18.0 + 42.0 * power.clamp(0.0, 1.0);
    let tip = f.sim_to_world([white[0] - dir[0] * back, white[1] - dir[1] * back], CUE_Z);
    // Table units: y is the cloth's -y.
    let yaw = (-dir[1]).atan2(dir[0]);
    let local = Quat::from_rotation_z(yaw) * Quat::from_rotation_y(CUE_LIFT.to_radians());
    Transform { translation: Vec3::from(tip), rotation: f.rotation() * local, scale: Vec3::splat(f.k) }
}

/// The lamp's height over the cloth's middle, table units [design].
const LAMP_UP: f32 = 120.0;
/// Its brightness in the game's light units (as a LIGH's fade) and reach [design: soft,
/// the poker table's lamp is 1.25].
const LAMP: f32 = 0.9;
const LAMP_RANGE: f32 = 300.0;
/// Seconds to fade in or out.
const LAMP_FADE: f32 = 0.6;

#[derive(Component)]
struct TableLamp {
    table: u32,
    level: f32,
}

/// The tables being played here: one's own (its play page) and those watched.
fn played_tables(screen: &PoolScreen, watch: &PoolWatch) -> Vec<(u32, TableFrame)> {
    let mut live: Vec<(u32, TableFrame)> = Vec::new();
    if let Some(p) = screen.0.as_ref().filter(|p| p.page == nvf_play::pool::Page::Play) {
        if let Some(f) = p.frame {
            live.push((p.table_ref, f));
        }
    }
    for r in watch.0.values().filter(|r| r.view.playing) {
        if let (Some(f), false) = (r.frame, live.iter().any(|l| l.0 == r.table_ref)) {
            live.push((r.table_ref, f));
        }
    }
    live
}

/// A warm spot over each table being played, fading in and out, gone when faded out.
fn table_light(
    mut commands: Commands,
    screen: Res<PoolScreen>,
    watch: Res<PoolWatch>,
    time: Res<Time>,
    root: Query<Entity, With<WorldRoot>>,
    mut lamps: Query<(Entity, &mut TableLamp, &mut SpotLight)>,
) {
    let live = played_tables(&screen, &watch);
    let step = time.delta_secs() / LAMP_FADE;
    let full = crate::lights::lumens(LAMP, crate::sky::light_unit());
    for (e, mut l, mut spot) in &mut lamps {
        let on = live.iter().any(|t| t.0 == l.table);
        l.level = if on { (l.level + step).min(1.0) } else { l.level - step };
        if l.level <= 0.0 {
            commands.entity(e).despawn();
            info!("pool world: the lamp over table 0x{:08X} is out", l.table);
            continue;
        }
        spot.intensity = full * l.level * l.level * (3.0 - 2.0 * l.level);
    }
    let Ok(root) = root.single() else { return };
    for (table, f) in live {
        if lamps.iter().any(|(_, l, _)| l.table == table) {
            continue;
        }
        let top = Vec3::from(f.to_world([0.0, 0.0, pool::BALL_Z + LAMP_UP]));
        let mid = Vec3::from(f.to_world([0.0, 0.0, pool::BALL_Z]));
        // Wide enough for the cloth and its rails (half-diagonal ~150 at 120 below).
        commands.spawn((
            Name::new("Pool table lamp"),
            TableLamp { table, level: 0.0 },
            SpotLight { color: Color::srgb(1.0, 0.9, 0.75), intensity: 0.0, range: LAMP_RANGE * f.k, radius: 8.0, shadow_maps_enabled: true, inner_angle: 0.6, outer_angle: 0.95, ..default() },
            Transform::from_translation(top).looking_at(mid, Vec3::Y),
            ChildOf(root),
        ));
        info!("pool world: a lamp over table 0x{table:08X}");
    }
}

/// Whether a placed thing lies on a table's cloth, as the mod clears it [observed:
/// ClearTable.txt].
fn on_cloth(f: &TableFrame, at: [f32; 3]) -> bool {
    let l = f.to_local(at);
    l[0].abs() <= 125.0 && l[1].abs() <= 72.0 && (18.0..=100.0).contains(&l[2])
}

/// The loose things on each table being played are out of sight (found once as its game
/// starts), and shown again once it is over.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn clear_cloth(screen: Res<PoolScreen>, watch: Res<PoolWatch>, sim: Option<Res<nvf_play::sim::SimState>>, script: Option<Res<nvf_play::script::ScriptState>>, mut cleared: Local<Vec<(u32, Vec<(Entity, u32)>)>>, refs: Query<(Entity, &nvf_play::RefVisual, &GlobalTransform)>, mut shown: Query<&mut Visibility>) {
    let live = played_tables(&screen, &watch);
    // Whether the game draws a reference now (enabled, not culled by a script): what is put
    // back is shown only if so, and only drawn things are taken off. Putting every one back
    // as shown drew references the game hides [observed: buckallobill, in game: grey slabs over
    // the Lucky 38 table on the guest after a game].
    let drawn = |r: u32| sim.as_deref().is_some_and(|sim| nvf_play::activate::drawn(sim, script.as_deref(), r));
    cleared.retain(|(table, hidden)| {
        if live.iter().any(|l| l.0 == *table) {
            return true;
        }
        for (e, r) in hidden {
            if let Ok(mut v) = shown.get_mut(*e) {
                v.set_if_neq(if drawn(*r) { Visibility::Inherited } else { Visibility::Hidden });
            }
        }
        info!("pool world: the things on table 0x{table:08X}'s cloth are back ({})", hidden.len());
        false
    });
    // Placed things only: not people (a player or a resident standing at the rail).
    let loose = |r: u32| {
        sim.as_deref().is_some_and(|sim| {
            sim.refs.get(fnv_sim::FormId(r)).is_some() && !sim.base_of(r).and_then(|b| sim.forms.get(b)).is_some_and(|b| matches!(b.data, fnv_sim::forms::BaseData::Actor(_)))
        })
    };
    for (table, f) in live {
        if !cleared.iter().any(|c| c.0 == table) {
            // Where each thing is placed (its reference, as the mod's GetPos reads it; the
            // drawn entity's origin may sit elsewhere).
            let placed = |r: u32| {
                sim.as_deref().and_then(|sim| {
                    let id = fnv_sim::FormId(r);
                    sim.world.peek(id).map(|x| x.pos).or_else(|| sim.refs.get(id).map(|x| x.pos))
                })
            };
            let mut names: Vec<String> = Vec::new();
            let found: Vec<(Entity, u32)> = refs
                .iter()
                .filter(|(e, r, _)| r.0 != table && loose(r.0) && drawn(r.0) && placed(r.0).is_some_and(|at| on_cloth(&f, at)) && shown.get(*e).is_ok_and(|v| *v != Visibility::Hidden))
                .map(|(e, r, _)| {
                    let name = sim.as_deref().and_then(|s| s.base_of(r.0).and_then(|b| s.forms.get(b)).and_then(|b| b.edid.clone())).unwrap_or_else(|| format!("0x{:08X}", r.0));
                    if !names.contains(&name) {
                        names.push(name);
                    }
                    (e, r.0)
                })
                .collect();
            info!("pool world: cleared off table 0x{table:08X}'s cloth: {} ({} drawn parts)", names.join(", "), found.len());
            cleared.push((table, found));
        }
    }
    for (_, hidden) in cleared.iter() {
        for (e, _) in hidden {
            if let Ok(mut v) = shown.get_mut(*e) {
                v.set_if_neq(Visibility::Hidden);
            }
        }
    }
}

fn place(
    mut commands: Commands,
    mut st: ResMut<PoolModels>,
    screen: Res<PoolScreen>,
    watch: Res<PoolWatch>,
    root: Query<Entity, With<WorldRoot>>,
    mut holders: Query<(&mut Transform, &mut Visibility), With<PoolHolder>>,
) {
    // What to draw: (model, where).
    let mut want: Vec<(usize, Transform)> = Vec::new();
    let table = |f: &TableFrame, t: &pool::Table, cue: Option<([f32; 2], f32)>, want: &mut Vec<(usize, Transform)>| {
        for (i, b) in t.balls.iter().enumerate() {
            if b.on {
                want.push((i, ball_at(f, b)));
            }
        }
        if let (Some((dir, power)), true) = (cue, t.balls[0].on) {
            want.push((CUE, cue_at(f, t.balls[0].pos, dir, power)));
        }
    };
    let own = screen.0.as_ref().filter(|p| p.page == nvf_play::pool::Page::Play || p.joined.is_some());
    if let Some(p) = own {
        if let Some(f) = p.frame {
            let mut t = p.table.clone();
            // The white from the hand: where it is moved, then where it was put down (this
            // player's, or the other player's as they sent it).
            if p.in_hand() && (p.my_shot() || p.remote_place.is_some()) {
                match p.hand_white() {
                    Some(at) => {
                        t.balls[0].pos = at;
                        t.balls[0].on = true;
                    }
                    None => t.balls[0].on = false,
                }
            }
            table(&f, &t, p.cue(p.now), &mut want);
        }
    }
    // The table this player's own screen draws (its game, or the one it watches as a
    // joined player); any other table watched is drawn from its replay, with its cue
    //.
    let own_ref = own.map(|p| p.table_ref);
    for r in watch.0.values() {
        if Some(r.table_ref) == own_ref || !r.view.playing {
            continue;
        }
        if let Some(f) = r.frame {
            table(&f, &r.table, r.view.aim.filter(|_| r.view.shot.is_none() && !r.table.moving()), &mut want);
        }
    }
    let shown = st.holders.iter().any(|h| !h.is_empty());
    if want.is_empty() && !shown {
        return;
    }
    let Ok(root) = root.single() else { return };
    let mut used = [0usize; CUE + 1];
    for (m, t) in &want {
        let k = used[*m];
        used[*m] += 1;
        if k == st.holders[*m].len() {
            let h = commands.spawn((PoolHolder, *t, Visibility::Inherited, ChildOf(root))).id();
            if *m == CUE {
                if let Some((pm, align)) = &st.cue {
                    for s in &pm.shapes {
                        let local = Transform::from_matrix(*align * Mat4::from(s.transform));
                        commands.spawn((Mesh3d(s.mesh.clone()), MeshMaterial3d(s.material.clone()), local, ChildOf(h)));
                    }
                }
            } else {
                commands.entity(h).insert((Mesh3d(st.sphere.clone()), MeshMaterial3d(st.skins[*m].clone())));
            }
            st.holders[*m].push(h);
            continue;
        }
        if let Ok((mut tr, mut vis)) = holders.get_mut(st.holders[*m][k]) {
            *tr = *t;
            vis.set_if_neq(Visibility::Inherited);
        }
    }
    for (m, hs) in st.holders.iter().enumerate() {
        for h in hs.iter().skip(used[m]) {
            if let Ok((_, mut vis)) = holders.get_mut(*h) {
                vis.set_if_neq(Visibility::Hidden);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_end_becomes_the_origin_and_shaft_runs_back() {
        for sign in [-1.0, 1.0] {
            let tip = Vec3::new(2.0, 50.0 * sign, 7.0);
            let butt = Vec3::new(2.0, -50.0 * sign, 7.0);
            let vertices = [tip - Vec3::X, tip + Vec3::X, butt - 2.0 * Vec3::X, butt + 2.0 * Vec3::X];
            let bounds = (Vec3::new(0.0, -50.0, 7.0), Vec3::new(4.0, 50.0, 7.0));
            let m = cue_alignment(bounds, vertices.into_iter()).unwrap();
            assert!(m.transform_point3(tip).length() < 0.001);
            assert!(m.transform_point3(butt).distance(-100.0 * Vec3::X) < 0.001);
        }
    }

    #[test]
    fn the_cue_lies_behind_the_white_pointing_at_it() {
        let f = TableFrame::of([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], None);
        let white = [500.0, 250.0];
        let t = cue_at(&f, white, [1.0, 0.0], 0.0);
        let w = Vec3::from(f.sim_to_world(white, CUE_Z));
        // The tip 18 sim units (4 table units) short of the white, along +x.
        assert!((w.x - t.translation.x - 4.0).abs() < 1e-3 && (w.y - t.translation.y).abs() < 1e-3);
        // The shaft (-X) runs back and up.
        let shaft = t.rotation * Vec3::NEG_X;
        assert!(shaft.x < -0.9 && shaft.z > 0.0, "{shaft:?}");
        // Aiming down the cloth (sim +y is the table's -y), the shaft runs back up it.
        let t = cue_at(&f, white, [0.0, 1.0], 0.5);
        let shaft = t.rotation * Vec3::NEG_X;
        assert!(shaft.y > 0.9, "{shaft:?}");
    }
}
