//! The render world's side of the entry (docs/design/rtgi-entry.md "The device"): stage one's
//! answer, once a device, with its handles for the entry's thread; the kernels, made once on a
//! thread of their own; and the word back, from an issued draw of a pipeline that reads the volume
//! with the solved request's texture (bevy_pbr's `NvfRtgiDrawn`).

use super::super::admit::{stage_one, FORMAT, LIVE_USAGE};
use super::live::{LiveCounts, Owned, RoomShown};
use super::super::gpu::{reads, RtgiGpu};
use super::super::plan::Key;
use super::super::{hook_state, HookState, Place};
use super::visit::SOLVED;
use bevy::pbr::{MeshPipelineViewLayouts, NvfRtgiDrawWatch};
use bevy::prelude::*;
use bevy::render::render_resource::{CachedPipelineState, CachedRenderPipelineId, PipelineCache, RENDER_DEVICE_API_GATE};
use bevy::render::renderer::{RenderAdapter, RenderDevice, RenderQueue};
use bevy::render::RenderSystems;
use nvf_rtgi_live::{Budget, Kernel, Target};
use std::sync::{Arc, Mutex, PoisonError, RwLockReadGuard};
use std::time::{Duration, Instant};

/// The device's handles, and the kernels once made.
#[derive(Clone)]
pub(super) struct Gpu {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
}

/// What the two worlds share.
#[derive(Default)]
pub(super) struct Shared {
    /// Stage one's answer; none until asked.
    pub(super) capability: Option<Result<(), String>>,
    pub(super) gpu: Option<Gpu>,
    /// The reach and the moments kernels; none while they are made.
    pub(super) kernels: Option<Result<[Arc<Kernel>; 2], String>>,
    /// The last solved request an issued reader's draw was bound with.
    pub(super) acked: Option<(Place, u64)>,
    /// The visit whose light the render world ended, and why (plan.rs `Why`).
    pub(super) ended: Option<(Place, String)>,
    /// The visit whose admitted line the main world has said (entry.rs `conclude`), for the RT
    /// effects' contact count, which waits for it ([`Link::admitted`]).
    pub(super) admitted: Option<Place>,
    /// Test aid: stage one says no.
    pub(super) refuse: bool,
    /// The kernels' thread was started.
    kernels_asked: bool,
    /// Live updates are asked for (entry/live.rs); the device's answer to them, apart from stage
    /// one's: a refusal takes the live updates away alone; and their kernel, made after the other two.
    pub(super) live_wanted: bool,
    pub(super) live: Option<Result<(), String>>,
    pub(super) texture_kernel: Option<Result<Arc<Kernel>, String>>,
    /// Rooms the entry's thread kept for live updates, for the render world alone to take.
    pub(super) kept: Vec<Owned>,
    /// The entry's ceiling, which live updates draw on too.
    pub(super) budget: Budget,
    pub(super) counts: LiveCounts,
    /// The round on in the render world after its first batch, while it is unfinished (for the
    /// travel aid), and since when no live batch was recorded (since the first room's points were
    /// made, before any).
    pub(super) round_on: Option<(Place, u64)>,
    pub(super) quiet_since: Option<Instant>,
    /// The visit whose transient lane (8L, live.rs) the render world refused: the main world
    /// leaves the Pip-Boy light out of its light from then on.
    pub(super) lane_refused: Option<Place>,
    /// 8L's full lane: the visit whose far sweep is unfinished after a ring is whole (for the turn
    /// aid), its far points left, its cursor and its points.
    pub(super) sweep_open: Option<(Place, usize, usize, usize)>,
    /// The live room for the debug line (entry.rs `debug_line`), written by the render world a few
    /// times a second; none without one.
    pub(super) shown: Option<RoomShown>,
}

impl Shared {
    /// A failure to make the kernels, latched as the device's answer: from then on no visit warms
    /// or takes its room (visit.rs), where it would otherwise capture and prepare it and only then
    /// fail at [`Link::wait_for_kernels`] (#7337). The reason the first time, for the one line and
    /// the settings page; none before the kernels' answer, when they were made, or once latched.
    pub(super) fn latch_kernels(&mut self) -> Option<String> {
        let Some(Err(why)) = &self.kernels else { return None };
        if matches!(self.capability, Some(Err(_))) {
            return None;
        }
        let why = format!("the kernels: {why}");
        (self.capability, self.gpu) = (Some(Err(why.clone())), None);
        Some(why)
    }
}

#[derive(Resource, Clone, Default)]
pub(crate) struct Link(pub(super) Arc<Mutex<Shared>>);

impl Link {
    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The visit whose admitted line the main world has said, read in the render world
    /// (rt_shadows/render.rs `may_count`).
    pub(crate) fn admitted(&self) -> Option<Place> {
        self.lock().admitted
    }

    /// The handles and the kernels for the entry's thread, waited for there (never in a frame) up to
    /// the deadline.
    pub(super) fn wait_for_kernels(&self, deadline: Instant, cancel: &(dyn Fn() -> bool + Sync)) -> Result<(Gpu, [Arc<Kernel>; 2]), String> {
        loop {
            {
                let s = self.lock();
                match (&s.gpu, &s.kernels) {
                    (Some(gpu), Some(Ok(k))) => return Ok((gpu.clone(), k.clone())),
                    (_, Some(Err(why))) => return Err(format!("the kernels: {why}")),
                    _ => {}
                }
            }
            if cancel() || Instant::now() >= deadline {
                return Err("the kernels were not made in time".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The read side of the gate that pipeline creation and the poll thread hold (gpu_poll.rs), around
/// each driver call of the entry's thread.
pub(super) fn gate() -> RwLockReadGuard<'static, ()> {
    RENDER_DEVICE_API_GATE.read().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn add(render_app: &mut bevy::app::SubApp, link: Link) {
    render_app
        .insert_resource(link)
        .init_resource::<NvfRtgiDrawWatch>()
        .add_systems(bevy::render::Render, (watch.in_set(RenderSystems::Prepare), (answer, heard).in_set(RenderSystems::Cleanup)));
}

/// The device's handles, as stage one needs them.
#[derive(bevy::ecs::system::SystemParam)]
struct Device<'w> {
    device: Option<Res<'w, RenderDevice>>,
    queue: Option<Res<'w, RenderQueue>>,
    adapter: Option<Res<'w, RenderAdapter>>,
    layouts: Option<Res<'w, MeshPipelineViewLayouts>>,
    /// Its driver cache, kept on disk (pipeline_disk_cache.rs), for the kernels too.
    pipelines: Option<Res<'w, PipelineCache>>,
}

/// Once a frame: stage one, once the lighting hook is known (a hook that failed refuses it); and
/// what 5b's extraction ended.
fn answer(link: Res<Link>, gpu: Device, state: Option<Res<RtgiGpu>>, mut told: Local<Option<(Place, u64)>>) {
    let mut s = link.lock();
    // [observed 2026-11-26, smoke, three games loading at once] Made cold the kernels took 2.6 s,
    // and a first visit ran out of its limit waiting for them: they are made as soon as the device
    // has ray queries, before the rest of stage one (the hook) can be asked.
    if !s.kernels_asked && !s.refuse {
        if let (Some(device), Some(adapter)) = (gpu.device.as_deref().filter(|d| nvf_rtgi_live::supported(d.wgpu_device()).is_ok()), gpu.adapter.as_deref()) {
            s.kernels_asked = true;
            if s.live_wanted {
                let live = live_writes(adapter.get_texture_format_features(FORMAT), &device.limits());
                match &live {
                    Ok(()) => info!("rtgi live: the device: admitted (stores to {FORMAT:?}, a storage texture in a stage)"),
                    Err(why) => info!("rtgi live: the device: refused, {why}; the entry light alone, no live updates"),
                }
                s.live = Some(live);
            }
            let cache = gpu.pipelines.as_deref().and_then(PipelineCache::wgpu_pipeline_cache).cloned();
            if let Err(e) = make_kernels(link.clone(), device.wgpu_device().clone(), cache) {
                s.kernels = Some(Err(e));
            }
        }
    }
    if s.capability.is_none() && hook_state() != HookState::Pending {
        if let (Some(device), Some(queue), Some(adapter), Some(layouts)) = (&gpu.device, &gpu.queue, &gpu.adapter, &gpu.layouts) {
            let answer = if s.refuse {
                Err("test aid NVF_PLAY_DEBUG_RTGI_ENTRY_UNSUPPORTED".to_string())
            } else if hook_state() == HookState::Failed {
                Err("the lighting hook is not installed".to_string())
            } else {
                stage_one(device, adapter, layouts)
            };
            // For the settings page (rt_settings.rs): the device's answer (a test aid's refusal as
            // a short one); a hook that failed is none.
            if s.refuse || hook_state() != HookState::Failed {
                let rays = s.refuse || crate::rt_settings::has_ray_queries(device.wgpu_device());
                crate::rt_settings::heard(crate::rt_settings::Feature::Bounce, crate::rt_settings::Answer::of_result(&answer, rays));
            }
            match &answer {
                Ok(()) => {
                    info!("rtgi entry: the device: admitted (ray queries, the kernels' limits, the lighting hook, the fullest view's layout and the format)");
                    s.gpu = Some(Gpu { device: device.wgpu_device().clone(), queue: wgpu::Queue::clone(queue) });
                }
                Err(why) => info!("rtgi entry: the device: refused, {why}; stock light in every interior, nothing taken"),
            }
            s.capability = Some(answer);
        }
    }
    // The kernels' answer comes on their own thread, before or after stage one's: a failure is the
    // device's refusal, said once ([`Shared::latch_kernels`]). Made only where the device has ray
    // queries, so the page says the short kind.
    if let Some(why) = s.latch_kernels() {
        info!("rtgi entry: the device: refused, {why}; stock light in every interior, nothing taken");
        if hook_state() != HookState::Failed {
            crate::rt_settings::heard(crate::rt_settings::Feature::Bounce, crate::rt_settings::Answer::Short);
        }
    }
    let Some(state) = state else { return };
    s.ended = state.ended.map(|(place, why)| (place, format!("{why:?}")));
    // The visit whose solved request the render world holds, said once: what the smoke keys by visit.
    let held = state.held.as_ref().and_then(|h| word(Some(h.key), true));
    if let Some((place, _)) = held.filter(|h| Some(*h) != *told) {
        info!("rtgi entry: {:08X} visit {}: its volume bound in the render world", place.cell, place.travels);
    }
    *told = held;
}

/// The word: the solved request of `held`, whose texture a watched reader's issued draw was bound
/// with (bevy_pbr's `NvfRtgiDrawn`, the last command of its `DrawMaterial`).
pub(super) fn word(held: Option<Key>, drawn_with_it: bool) -> Option<(Place, u64)> {
    let key = held.filter(|k| k.solved && k.revision == SOLVED)?;
    drawn_with_it.then_some((key.place, key.revision))
}

/// The solved request held and not said yet.
fn waiting(link: &Link, state: Option<&RtgiGpu>) -> Option<(Place, u64)> {
    let key = state?.held.as_ref()?.key;
    word(Some(key), true).filter(|w| link.lock().acked != Some(*w))
}

/// Before the frame is drawn: the pipelines to watch, those ready that read the volume, while a
/// solved request waits for its first draw; none otherwise, and nothing is watched.
fn watch(link: Res<Link>, state: Option<Res<RtgiGpu>>, cache: Res<PipelineCache>, mut watch: ResMut<NvfRtgiDrawWatch>) {
    if waiting(&link, state.as_deref()).is_none() {
        if !watch.readers.is_empty() {
            watch.readers.clear();
        }
        return;
    }
    let ready = cache.pipelines().enumerate().filter(|(_, p)| matches!(p.state, CachedPipelineState::Ok(_)) && reads(&p.descriptor));
    watch.readers = ready.map(|(i, _)| CachedRenderPipelineId::new(i)).collect();
}

/// After the frame was drawn: the word, where a watched reader's issued draw was bound with the
/// held texture. A frame that drew none (no view, every reader's draw skipped) says nothing.
fn heard(link: Res<Link>, state: Option<Res<RtgiGpu>>, watch: Res<NvfRtgiDrawWatch>) {
    let drawn = watch.drawn.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some(wanted) = waiting(&link, state.as_deref()) else { return };
    let held = state.as_ref().and_then(|s| s.held.as_ref()).expect("waiting holds one");
    if word(Some(held.key), drawn == Some(held.texture().id())) == Some(wanted) {
        link.lock().acked = Some(wanted);
    }
}

/// Whether live updates can write the volume's texture: the format's features as the adapter has
/// them and the device's limits (`nvf_rtgi_live::live_writes`), and the usages the texture is made
/// with ([`LIVE_USAGE`]).
pub(super) fn live_writes(features: wgpu::TextureFormatFeatures, limits: &wgpu::Limits) -> Result<(), String> {
    nvf_rtgi_live::live_writes(features, limits)?;
    if !features.allowed_usages.contains(LIVE_USAGE) {
        return Err(format!("{FORMAT:?} is not allowed {LIVE_USAGE:?}"));
    }
    Ok(())
}

/// The two kernels, each on a thread of its own at once, under the gate as Bevy's pipelines are
/// made; in no list of pipelines (`nvf_rtgi_live::Kernel`) but through the renderer's driver cache
/// where it has one (`cache`, kept on disk by pipeline_disk_cache.rs), so that a start after the
/// first finds them there; then, where live updates were admitted, theirs on another thread, so
/// that an entry never waits for it ([observed 2026-11-26] a cold build of a kernel took 1.2-2.6
/// s; [observed 2026-11-28] 1.4-2.2 s for the two on every start, the driver's own cache not
/// answering). Made at once, the two take about the longer one's time, not both. An error where
/// no thread is to be had.
fn make_kernels(link: Link, device: wgpu::Device, cache: Option<wgpu::PipelineCache>) -> Result<(), String> {
    std::thread::Builder::new().name("rtgi entry kernels".into()).spawn(move || {
        let start = Instant::now();
        let made = |target: Target| {
            let _gate = gate();
            Kernel::cached(&device, target, cache.as_ref()).map(Arc::new)
        };
        let kernels = std::thread::scope(|s| {
            let moments = std::thread::Builder::new().name("rtgi entry kernel".into()).spawn_scoped(s, || made(Target::Moments));
            let reach = made(Target::Reach);
            let moments = match moments {
                Ok(handle) => handle.join().unwrap_or_else(|_| Err("the moments kernel's thread panicked".into())),
                // No second thread: made here after the first.
                Err(_) => made(Target::Moments),
            };
            Ok::<_, String>([reach?, moments?])
        });
        info!("rtgi entry: the kernels: {:.1} ms on a thread of their own ({})", start.elapsed().as_secs_f64() * 1e3, kernels.as_ref().map_or_else(String::as_str, |_| "made"));
        if kernels.is_ok() {
            crate::pipeline_disk_cache::outside_pipelines_made();
        }
        let live = kernels.is_ok() && link.lock().live == Some(Ok(()));
        link.lock().kernels = Some(kernels);
        if live {
            let theirs = link.clone();
            let made = std::thread::Builder::new().name("rtgi live kernel".into()).spawn(move || {
                let start = Instant::now();
                let kernel = {
                    let _gate = gate();
                    Kernel::cached(&device, Target::Texture, cache.as_ref()).map(Arc::new)
                };
                info!("rtgi live: the kernel: {:.1} ms on a thread of its own ({})", start.elapsed().as_secs_f64() * 1e3, kernel.as_ref().map_or_else(String::as_str, |_| "made"));
                if kernel.is_ok() {
                    crate::pipeline_disk_cache::outside_pipelines_made();
                }
                theirs.lock().texture_kernel = Some(kernel);
            });
            if let Err(e) = made {
                link.lock().texture_kernel = Some(Err(format!("no thread: {e}")));
            }
        }
    })
    .map(|_| ())
    .map_err(|e| format!("no thread: {e}"))
}
