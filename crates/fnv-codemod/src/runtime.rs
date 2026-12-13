use crate::cache::Cache;
use crate::capabilities::{self, ImportRule};
use crate::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use crate::{
    ApiVersion, CacheTrust, Discovery, Manifest, Package, Plan, Runtime, MAX_COMPONENT_BYTES,
};
use anyhow::{bail, ensure, Context, Result};
use fnv_game::{
    functions::{
        codemod::{capability, Capability, Registry, SignatureId},
        Ctx,
    },
    game::Game,
};
use fnv_save::CodeModSaveState;
use fnv_script::vm::XVal;
use fnv_vfs::Vfs;
use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use semver::Version;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};
use wasmtime::component::types::{ComponentItem, Type};
use wasmtime::component::{Component, HasSelf, Linker, TypedFunc};
use wasmtime::{Config, Engine, ResourceLimiter, Store, Strategy};

mod bridge;
mod epoch;
mod extensions;
mod gameplay;
mod ownership;
mod persistence;
mod script_host;
mod v02;
use bridge::{Bridge, GuestCall};
pub use ownership::{
    NullScopeAdapter, RecordingScopeAdapter, RetireReason, ScopeAdapter, ScopeError, ScopeEvent,
    ScopeState, ScopeTarget,
};
pub use bridge::{ErrorCode, GuestError};
pub use persistence::MAX_STORAGE_BYTES;
mod visual;
pub use visual::{
    BoneRotation, BoneTransform, NifDataHost, RaycastHit, VisualBonesHost, VisualHost,
    VisualSkeletonView, VisualVec3, WorldQueryHost,
};
mod visual_log;
mod wasi;

use epoch::{TickerLease, TICKERS};
use visual_log::{SharedLog, VisualLog};

wasmtime::component::bindgen!({
    path: "../../schemas/codemod/wit",
    world: "code-mod-host",
    imports: {
        "nvforever:api/forms": async | trappable,
        "nvforever:api/refs": async | trappable,
        "nvforever:api/actors": async | trappable,
        "nvforever:api/inventory": async | trappable,
        "nvforever:api/quests": async | trappable,
        "nvforever:api/globals": async | trappable,
        "nvforever:api/script": async | trappable,
        "nvforever:api/random": trappable,
        "nvforever:api/storage": trappable,
        "nvforever:api/ui": async | trappable,
        "nvforever:api/config": trappable,
        "nvforever:api/visual-bones": trappable,
        "nvforever:api/nif-data": trappable,
        "nvforever:api/world-query": trappable,
    },
    exports: { default: async },
});

use nvforever::api::{codemod, game_time, log, random, storage, types};

pub const INIT_FUEL: u64 = 200_000_000;
pub const CALL_FUEL: u64 = 10_000_000;
pub const FRAME_FUEL: u64 = 20_000_000;
/// Canonical-lift fuel per visual host call. Wasmtime 51 charges the encoded
/// byte length before validating or copying a guest string.
pub const VISUAL_HOSTCALL_FUEL: usize = 16 * 1024;
/// Per canonical transfer, with room for the full code-mod storage budget.
const GAMEPLAY_HOSTCALL_FUEL: usize = 2 * 1024 * 1024;
pub const EPOCH_PERIOD: Duration = Duration::from_micros(500);
const VISUAL_EPOCHS: u64 = 2;

#[derive(Clone, Copy, Debug, Default)]
pub struct GameTime {
    pub frame: u64,
    pub game_days_passed: f64,
    pub game_hour: f32,
    pub time_scale: f32,
    pub in_menu_mode: bool,
}

pub type RandomState = ChaCha8Rng;
type SharedRng = Arc<Mutex<RandomState>>;
type Loaded = Arc<RwLock<BTreeMap<String, String>>>;
static NEXT_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

fn next_instance_id() -> Result<u64> {
    NEXT_INSTANCE_ID
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .ok()
        .context("code-mod instance IDs exhausted")
}

fn rng(seed: u64, id: &str, tier: &[u8]) -> RandomState {
    let mut hash = Sha256::new();
    hash.update(tier);
    hash.update(seed.to_le_bytes());
    hash.update(id.as_bytes());
    ChaCha8Rng::from_seed(hash.finalize().into())
}

struct InitialRngs {
    guest: RandomState,
    wasi: Option<RandomState>,
    wasi_seed: u128,
}

fn initial_rngs(seed: u64, id: &str, runtime: Runtime, visual: bool) -> InitialRngs {
    let mut guest = rng(seed, id, if visual { b"visual" } else { b"gameplay" });
    // Script hosts' internal table hashing uses WASI randomness independently of the
    // saved gameplay stream. Regular Wasm guests share the two streams.
    let mut wasi = runtime
        .is_script()
        .then(|| rng(seed, id, b"script-host-wasi"));
    let wasi_seed = wasi::insecure_seed(wasi.as_mut().unwrap_or(&mut guest));
    InitialRngs {
        guest,
        wasi,
        wasi_seed,
    }
}

type VisualSlot = Mutex<Option<Tier>>;

struct MemoryBudget {
    used: AtomicUsize,
    cap: usize,
}

impl MemoryBudget {
    fn reserve(&self, bytes: usize) -> bool {
        self.used
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(bytes).filter(|&total| total <= self.cap)
            })
            .is_ok()
    }
}

struct InstanceIdentity {
    index: usize,
    id: u64,
}

struct Limits {
    used: usize,
    total: Arc<MemoryBudget>,
    // Gameplay can reclaim the visual store. The visual limiter never evicts.
    reclaim: Option<Weak<VisualSlot>>,
}

impl Drop for Limits {
    fn drop(&mut self) {
        self.total.used.fetch_sub(self.used, Ordering::Relaxed);
    }
}

impl ResourceLimiter for Limits {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        max: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let growth = desired.saturating_sub(current);
        let exhausted = || {
            wasmtime::Error::msg(format!(
                "linear memory limit exceeded ({} bytes)",
                self.total.cap
            ))
        };
        if self.used.saturating_add(growth) > self.total.cap || max.is_some_and(|max| desired > max)
        {
            return Err(exhausted());
        }
        if !self.total.reserve(growth) {
            if let Some(visual) = self.reclaim.as_ref().and_then(Weak::upgrade) {
                let displaced = visual.lock().unwrap().take();
                if let Some(tier) = &displaced {
                    tier.store.data().scope.retire(RetireReason::VisualEviction);
                }
                drop(displaced);
            }
            if !self.total.reserve(growth) {
                return Err(exhausted());
            }
        }
        self.used += growth;
        Ok(true)
    }

    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        Err(error.context("linear memory growth failed"))
    }

    fn table_growing(
        &mut self,
        _: usize,
        desired: usize,
        _: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > 100_000 {
            return Err(wasmtime::Error::msg("table element limit exceeded"));
        }
        Ok(true)
    }

    fn instances(&self) -> usize {
        64
    }
    fn memories(&self) -> usize {
        64
    }
    fn tables(&self) -> usize {
        64
    }
}

struct Data {
    id: String,
    time: GameTime,
    rng: SharedRng,
    loaded: Loaded,
    limits: Limits,
    wasi: wasi::State,
    visual_log: Option<SharedLog>,
    visual_state: Option<visual::State>,
    bridge: Bridge,
    permissions: std::collections::BTreeSet<String>,
    prefix: String,
    mod_index: usize,
    instance_id: u64,
    init: bool,
    storage: BTreeMap<String, Vec<u8>>,
    extensions: extensions::State,
    in_hook: bool,
    in_shutdown: bool,
    api: ApiVersion,
    scope: ownership::TierScope,
}

impl types::Host for Data {}
impl log::Host for Data {
    fn write(&mut self, level: log::Level, msg: String) {
        if let Some(budget) = &self.visual_log {
            if !budget.lock().unwrap().allow(msg.len()) {
                return;
            }
        }
        let id = &self.id;
        match level {
            log::Level::Trace => tracing::trace!("codemod[{id}]: {msg}"),
            log::Level::Debug => tracing::debug!("codemod[{id}]: {msg}"),
            log::Level::Info => tracing::info!("codemod[{id}]: {msg}"),
            log::Level::Warn => tracing::warn!("codemod[{id}]: {msg}"),
            log::Level::Error => tracing::error!("codemod[{id}]: {msg}"),
        }
    }
}

impl game_time::Host for Data {
    fn frame(&mut self) -> u64 {
        self.time.frame
    }
    fn game_days_passed(&mut self) -> f64 {
        self.time.game_days_passed
    }
    fn game_hour(&mut self) -> f32 {
        self.time.game_hour
    }
    fn time_scale(&mut self) -> f32 {
        self.time.time_scale
    }
    fn in_menu_mode(&mut self) -> bool {
        self.time.in_menu_mode
    }
}

impl random::Host for Data {
    fn next_u32(&mut self) -> wasmtime::Result<u32> {
        self.check_random_stage()?;
        Ok(self.rng.lock().unwrap().next_u32())
    }
    fn next_f32(&mut self) -> wasmtime::Result<f32> {
        Ok((random::Host::next_u32(self)? >> 8) as f32 / 16_777_216.0)
    }
}

impl Data {
    fn check_random_stage(&self) -> wasmtime::Result<()> {
        if self.in_hook {
            return Err(gameplay::trap(gameplay::error(
                ErrorCode::WrongStage,
                "random imports cannot run in a hook",
            )));
        }
        Ok(())
    }
}

impl codemod::Host for Data {
    fn self_id(&mut self) -> String {
        self.id.clone()
    }
    fn is_loaded(&mut self, id: String) -> Option<String> {
        self.loaded.read().unwrap().get(&id).cloned()
    }
    fn api_version(&mut self) -> String {
        self.api.as_str().into()
    }
}

fn engine_config(fuel: bool, exceptions: bool) -> Config {
    let mut config = Config::new();
    config
        .strategy(Strategy::Cranelift)
        .wasm_component_model(true)
        .wasm_exceptions(exceptions)
        .wasm_gc(false)
        .cranelift_nan_canonicalization(true)
        .wasm_simd(true)
        .wasm_relaxed_simd(false)
        // The Cargo features for either threads proposal are disabled, so neither
        // shared linear memories nor shared-everything threads can be validated.
        .consume_fuel(fuel)
        .epoch_interruption(true);
    config
}

fn engine() -> Result<&'static Engine> {
    static ENGINE: OnceLock<Result<Engine, wasmtime::Error>> = OnceLock::new();
    ENGINE
        .get_or_init(|| Engine::new(&engine_config(true, false)))
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e:#}"))
}

fn script_host_engine() -> Result<&'static Engine> {
    static ENGINE: OnceLock<Result<Engine, wasmtime::Error>> = OnceLock::new();
    ENGINE
        .get_or_init(|| Engine::new(&engine_config(true, true)))
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e:#}"))
}

fn v02_linker(engine: &Engine) -> Result<Linker<Data>> {
    let mut linker = Linker::new(engine);
    v02::CodeModHostV02::add_to_linker::<_, HasSelf<_>>(&mut linker, |data| data)?;
    wasi::link(&mut linker)?;
    Ok(linker)
}

/// A linked, export-checked component for one manifest API version.
/// Each variant comes from its own linker; the 0.1 legacy void
/// `storage.remove` shim exists only on the `V01` path.
enum Prepared {
    V01(CodeModHostPre<Data>),
    V02(v02::CodeModHostV02Pre<Data>),
}

impl Prepared {
    fn instance_pre(&self) -> &wasmtime::component::InstancePre<Data> {
        match self {
            Self::V01(pre) => pre.instance_pre(),
            Self::V02(pre) => pre.instance_pre(),
        }
    }
}

#[derive(Debug)]
pub struct ComponentInfo {
    pub imports: Vec<String>,
    pub exports: Vec<String>,
    pub cache_hit: bool,
}

pub struct Host {
    config_home: Option<PathBuf>,
    engine: &'static Engine,
    script_engine: &'static Engine,
    linker: Linker<Data>,
    linker_v02: Linker<Data>,
    script_linker_v02: Linker<Data>,
    cache: Option<Cache>,
    loaded: Loaded,
    save_seed: u64,
    start_time: Duration,
    time: GameTime,
    engine_frame: Option<u32>,
    mods: Vec<RunningMod>,
    pending_box_purges: Vec<InstanceIdentity>,
    registry: Registry,
    call_stack: Vec<usize>,
    saved: BTreeMap<String, CodeModSaveState>,
    visual_start: usize,
    /// Epochs a visual tick may run ([`VISUAL_EPOCHS`]); a test that checks something
    /// other than time raises it, as the tests share one engine whose epoch every
    /// parallel test's frame advances (#7120).
    visual_epochs: u64,
    ticker: Option<TickerLease<'static>>,
    visual_host: Option<Arc<dyn VisualHost>>,
    scope: ownership::SharedScope,
    session: SessionEpoch,
    generations: BTreeMap<String, InstanceGeneration>,
}

/// Owns the host borrow while a store runs. The active frame always ends
/// before the caller handles a guest error or disposes of the store.
struct CallFrame<'a> {
    host: &'a mut Host,
}

impl<'a> CallFrame<'a> {
    fn new(host: &'a mut Host, index: usize) -> Self {
        host.call_stack.push(index);
        Self { host }
    }
}

impl Drop for CallFrame<'_> {
    fn drop(&mut self) {
        self.host.call_stack.pop();
    }
}

/// Owns the detached tier while its guest is running. A failed or unwound call
/// preserves persistent data and retires this store before its frame ends.
struct GameplayStore<'a> {
    frame: CallFrame<'a>,
    index: usize,
    tier: Option<Tier>,
}

impl Drop for GameplayStore<'_> {
    fn drop(&mut self) {
        if let Some(tier) = self.tier.take() {
            // Gameplay retirement retires both of the generation's scopes.
            tier.store.data().scope.retire(RetireReason::GameplayTrap);
            let host = &mut self.frame.host;
            if let Some(visual) = host.mods[self.index]
                .visual
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
            {
                visual.store.data().scope.retire(RetireReason::GameplayTrap);
            }
            host.pending_box_purges.push(InstanceIdentity {
                index: self.index,
                id: tier.store.data().instance_id,
            });
            let module = &host.mods[self.index];
            host.saved.insert(
                module.id.clone(),
                persistence::snapshot_tier(&module.version, &tier),
            );
            *module.visual.lock().unwrap_or_else(|e| e.into_inner()) = None;
            host.loaded
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&module.id);
            host.registry.remove_mod(self.index);
        }
    }
}

fn contain_host_panic<T>(call: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call))
        .map_err(|_| anyhow::anyhow!("code-mod host operation panicked"))?
}

struct VmDispatch(Arc<Mutex<Host>>);

impl fnv_game::functions::codemod::Runtime for VmDispatch {
    fn gameplay_stage(&self, game: &mut Game<'_>, dt: Option<f32>) {
        if let Ok(mut host) = self.0.try_lock() {
            host.gameplay_stage(game, dt);
        }
    }

    fn hook(&self, game: &mut Game<'_>, hook: fnv_game::code_mod::Hook, value: f64) -> f64 {
        self.0
            .try_lock()
            .map_or(value, |mut host| host.apply_hook(game, hook, value))
    }

    fn call(
        &self,
        game: &mut Game<'_>,
        name: &str,
        ctx: &Ctx,
        args: Vec<XVal>,
    ) -> std::result::Result<XVal, String> {
        let mut host = match self.0.try_lock() {
            Ok(host) => host,
            Err(std::sync::TryLockError::Poisoned(error)) => {
                self.0.clear_poison();
                error.into_inner()
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err("code-mod VM re-entry denied".into());
            }
        };
        host.purge_faulted_boxes(Some(game));
        if !matches!(
            host.registry.by_name(&game.data.table, name),
            Some(fnv_game::functions::Kind::CodeMod { .. })
        ) {
            return Err(format!("unknown code-mod function {name}"));
        }
        host.call_function(game, name, ctx, args)
            .map_err(|e| e.to_string())
    }
}

impl Host {
    /// Connect name-only script VM calls to this host for the life of the game.
    pub fn attach_to_game(host: Arc<Mutex<Self>>, game: &mut Game<'_>) {
        game.set_code_mod_runtime(Some(Arc::new(VmDispatch(host))));
    }

    pub fn new(
        cache_trust: Option<CacheTrust<'_>>,
        save_seed: u64,
        start_time: Duration,
    ) -> Result<Self> {
        let engine = engine()?;
        let mut linker = Linker::new(engine);
        CodeModHost::add_to_linker::<_, HasSelf<_>>(&mut linker, |data| data)?;
        wasi::link(&mut linker)?;
        let linker_v02 = v02_linker(engine)?;
        let script_engine = script_host_engine()?;
        let script_linker_v02 = v02_linker(script_engine)?;
        let cache = cache_trust.and_then(|trust| match Cache::open(trust) {
            Ok(cache) => Some(cache),
            Err(e) => {
                tracing::warn!("codemod[host]: cache unavailable: {e:#}");
                None
            }
        });
        Ok(Self {
            config_home: None,
            engine,
            script_engine,
            linker,
            linker_v02,
            script_linker_v02,
            cache,
            save_seed,
            start_time,
            loaded: Loaded::default(),
            time: GameTime::default(),
            engine_frame: None,
            mods: Vec::new(),
            pending_box_purges: Vec::new(),
            registry: Registry::default(),
            call_stack: Vec::new(),
            saved: BTreeMap::new(),
            visual_start: 0,
            visual_epochs: VISUAL_EPOCHS,
            ticker: None,
            visual_host: None,
            scope: Arc::default(),
            session: SessionEpoch::FIRST,
            generations: BTreeMap::new(),
        })
    }

    /// Install the API 0.2 scope adapter before loading any guest instances.
    /// The default keeps layers and handles in the host's in-memory registries.
    pub fn set_scope_adapter(&mut self, adapter: Box<dyn ScopeAdapter>) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the scope adapter before loading code mods"
        );
        ownership::lock(&self.scope).set_adapter(adapter);
        Ok(())
    }

    /// Install the API 0.2 Phase 2A (`weather-sky`, `vfx-render`, `audio-3d`)
    /// engine bridge before loading any guest instances.
    pub fn set_phase2a_host(&mut self, adapter: Arc<dyn crate::phase2a::Phase2aHost>) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the Phase 2A host before loading code mods"
        );
        ownership::lock(&self.scope).set_phase2a(adapter);
        Ok(())
    }

    /// Install the API 0.2 Phase 2B (`physics-movement`, `input-camera`,
    /// `animations`, `spatial-query`, `events-v02`) engine bridge before loading
    /// any guest instances.
    pub fn set_phase2b_host(&mut self, adapter: Arc<dyn crate::phase2b::Phase2bHost>) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the Phase 2B host before loading code mods"
        );
        ownership::lock(&self.scope).set_phase2b(adapter);
        Ok(())
    }

    /// Install the API 0.2 Phase 2B.1 (`hud-overlay`, `combat-pipeline`) engine
    /// bridge before loading any guest instances.
    pub fn set_phase2b1_host(
        &mut self,
        adapter: Arc<dyn crate::phase2b1::Phase2b1Host>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the Phase 2B.1 host before loading code mods"
        );
        ownership::lock(&self.scope).set_phase2b1(adapter);
        Ok(())
    }

    /// Install the Phase 2C engine bridge (`content`, `ai-patrols`, `dialogue-audio`).
    pub fn set_phase2c_host(
        &mut self,
        adapter: Arc<dyn crate::phase2c::Phase2cHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 2C host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase2c(adapter);
        Ok(())
    }

    /// Install the Phase 2C.1 engine bridge (`quests-world`, `rpg-economy`, `status-effects`).
    pub fn set_phase2c1_host(
        &mut self,
        adapter: Arc<dyn crate::phase2c1::Phase2c1Host>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 2C.1 host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase2c1(adapter);
        Ok(())
    }

    /// Install the Phase 2D engine bridge (`vehicles`).
    pub fn set_phase2d_host(
        &mut self,
        adapter: Arc<dyn crate::phase2d::Phase2dHost>,
    ) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "phase 2D host must be configured before loading mods"
        );
        ownership::lock(&self.scope).set_phase2d(adapter);
        Ok(())
    }

    /// Install the render adapter before loading any guest instances.
    pub fn set_visual_host(&mut self, adapter: Arc<dyn VisualHost>) -> Result<()> {
        ensure!(
            self.mods.is_empty(),
            "attach the visual host before loading code mods"
        );
        self.visual_host = Some(adapter);
        Ok(())
    }

    fn prepare(
        &self,
        manifest: &Manifest,
        source: script_host::Source<'_>,
    ) -> Result<(Prepared, ComponentInfo)> {
        let api = manifest.api_version()?;
        let bytes = source.component();
        ensure!(
            bytes.len() <= MAX_COMPONENT_BYTES,
            "component exceeds {MAX_COMPONENT_BYTES} bytes"
        );
        let is_script_host = source.scripts().is_some();
        if is_script_host {
            ensure!(
                manifest.runtime.is_script(),
                "script source requires runtime = \"script-host\" or \"luau\""
            );
            for permission in &manifest.script_permissions {
                capabilities::validate_permission(api, permission)?;
                ensure!(
                    manifest.permissions.contains(permission),
                    "script declaration requires permission {permission}"
                );
            }
        } else {
            ensure!(
                manifest.script_permissions.is_empty(),
                "script-permissions require runtime = \"script-host\" or \"luau\""
            );
        }
        let engine = if is_script_host {
            self.script_engine
        } else {
            self.engine
        };
        let (component, cache_hit) = match &self.cache {
            Some(cache) => cache.compile(engine, bytes)?,
            None if is_script_host => (script_host::component(engine)?, false),
            None => (Component::new(engine, bytes)?, false),
        };
        // Trusted bundled script hosts import the unified 0.2 world and gate 0.2
        // APIs at runtime on `codemod.api-version()` (with host defense-in-depth).
        // Untrusted Wasm components are strictly checked against their manifest API.
        let import_api = if is_script_host { ApiVersion::V02 } else { api };
        let ty = component.component_type();
        let mut imports = Vec::new();
        let mut legacy_remove = false;
        for (name, item) in ty.imports(engine) {
            imports.push(name.to_owned());
            let Some(name) = name.strip_prefix("nvforever:api/") else {
                continue;
            };
            let (interface, version) = name
                .split_once('@')
                .context("NVForever import has no API version")?;
            let version = Version::parse(version)?;
            ensure!(
                version.pre.is_empty(),
                "{name} is incompatible with code-mod API {api}"
            );
            if capabilities::import_rule(import_api, (version.major, version.minor), interface)?
                == ImportRule::Ungated
            {
                continue;
            }
            let (functions, type_only): (Vec<_>, _) = match item.ty {
                ComponentItem::ComponentInstance(instance) => {
                    if interface == "storage" {
                        legacy_remove |=
                            instance
                                .get_export(engine, "remove")
                                .is_some_and(|export| {
                                    matches!(export.ty, ComponentItem::ComponentFunc(func)
                                if func.results().next().is_none())
                                });
                    }
                    let members: Vec<_> = instance.exports(engine).collect();
                    // A guest may need a WIT type in an export signature
                    // without importing a callable capability from that interface.
                    let type_only = !members.is_empty()
                        && members
                            .iter()
                            .all(|(_, item)| matches!(item.ty, ComponentItem::Type(_)));
                    let functions = members
                        .into_iter()
                        .filter_map(|(name, item)| {
                            matches!(item.ty, ComponentItem::ComponentFunc(_))
                                .then(|| Some(name.to_owned()))
                        })
                        .collect();
                    (functions, type_only)
                }
                _ => (Vec::new(), false),
            };
            // The bundled interpreter imports APIs for every script mod, so its
            // shared superset is not per-package declarations. Script packages check
            // declared `script-permissions` against `manifest.permissions` above, and
            // every exposed operation enforces this store's permissions per call.
            if !is_script_host {
                for function in functions
                    .iter()
                    .map(|f| f.as_deref())
                    .chain((functions.is_empty() && !type_only).then_some(None))
                {
                    if let Some(permission) = capabilities::import_permission(interface, function) {
                        ensure!(
                            manifest.permissions.contains(permission),
                            "interface {interface} requires permission {permission}"
                        );
                    }
                }
            }
        }
        let mut exports = Vec::new();
        for (name, item) in ty.exports(engine) {
            if name == "on-visual-tick" {
                ensure!(
                    matches!(item.ty, ComponentItem::ComponentFunc(func)
                        if func.params().len() == 1
                            && matches!(func.params().next(), Some((_, Type::Float32)))
                            && func.results().len() == 0),
                    "invalid on-visual-tick export signature"
                );
            }
            exports.push(name.to_owned());
        }
        // Check required lifecycle signatures without executing the component
        // or its core start functions during `fnvtool codemod check`.
        let pre = match (api, is_script_host) {
            (ApiVersion::V01, false) => {
                let pre = if legacy_remove {
                    // M2a guests imported remove without a result. Keep that ABI for
                    // those 0.1 guests and enforce the same permission and stage checks.
                    let mut linker = self.linker.clone();
                    linker.allow_shadowing(true);
                    linker.instance("nvforever:api/storage@0.1.0")?.func_wrap(
                        "remove",
                        |mut store: wasmtime::StoreContextMut<'_, Data>, (key,): (String,)| {
                            storage::Host::remove(store.data_mut(), key)?
                                .map_err(gameplay::trap)
                        },
                    )?;
                    linker.instantiate_pre(&component)
                } else {
                    self.linker.instantiate_pre(&component)
                }
                .map_err(|e| e.context("link component imports"))?;
                Prepared::V01(
                    CodeModHostPre::new(pre)
                        .map_err(|e| e.context("validate code-mod lifecycle exports"))?,
                )
            }
            (ApiVersion::V02, false) | (_, true) => {
                let linker = if is_script_host {
                    &self.script_linker_v02
                } else {
                    &self.linker_v02
                };
                let pre = linker
                    .instantiate_pre(&component)
                    .map_err(|e| e.context("link component imports"))?;
                Prepared::V02(
                    v02::CodeModHostV02Pre::new(pre)
                        .map_err(|e| e.context("validate code-mod lifecycle exports"))?,
                )
            }
        };
        Ok((
            pre,
            ComponentInfo {
                imports,
                exports,
                cache_hit,
            },
        ))
    }

    pub fn check(&self, package: &Package) -> Result<ComponentInfo> {
        let source = script_host::PackageSource::read(package, None)?;
        let (pre, info) = self.prepare(&package.manifest, source.borrow())?;
        if let Some(scripts) = source.borrow().scripts() {
            let mut checker = Self::new(None, self.save_seed, self.start_time)?;
            checker.instantiate(
                &pre,
                &package.manifest,
                Limits {
                    used: 0,
                    total: Arc::new(MemoryBudget {
                        used: AtomicUsize::new(0),
                        cap: package.manifest.limits.memory_bytes(),
                    }),
                    reclaim: Some(Weak::new()),
                },
                None,
                Default::default(),
                script_host::GuestStart {
                    identity: InstanceIdentity {
                        index: 0,
                        id: next_instance_id()?,
                    },
                    scripts: Some(scripts),
                    check_only: true,
                    generation: InstanceGeneration(1),
                },
            )?;
        }
        Ok(info)
    }

    pub fn load_plan(
        &mut self,
        discovery: &Discovery,
        plan: &Plan,
        vfs: Option<&Vfs>,
    ) -> BTreeMap<String, String> {
        self.load_plan_with_game(discovery, plan, vfs, None)
    }

    pub fn load_plan_in_game(
        &mut self,
        discovery: &Discovery,
        plan: &Plan,
        vfs: Option<&Vfs>,
        game: &mut Game<'_>,
    ) -> BTreeMap<String, String> {
        self.load_plan_with_game(discovery, plan, vfs, Some(game))
    }

    fn load_plan_with_game(
        &mut self,
        discovery: &Discovery,
        plan: &Plan,
        vfs: Option<&Vfs>,
        mut game: Option<&mut Game<'_>>,
    ) -> BTreeMap<String, String> {
        self.purge_faulted_boxes(game.as_deref_mut());
        let mut failed = BTreeMap::new();
        self.config_home.clone_from(&discovery.home);
        let ini = self.config_home.as_deref()
            .map(crate::config::overrides)
            .unwrap_or_default();
        for (id, reason) in &plan.disabled {
            tracing::info!("codemod[{id}]: {reason}");
        }
        for warning in &plan.warnings {
            tracing::warn!("{warning}");
        }
        for id in &plan.order {
            let result = (|| {
                let package = discovery
                    .packages
                    .get(id)
                    .context("package missing from discovery")?;
                for r in &package.manifest.load.requires {
                    let loaded = self.loaded.read().unwrap();
                    let valid = loaded
                        .get(&r.id)
                        .and_then(|s| Version::parse(s).ok())
                        .is_some_and(|v| r.version.matches(&v));
                    ensure!(valid, "requirement {} {} did not load", r.id, r.version);
                }
                let source = script_host::PackageSource::read(package, vfs)?;
                let reactivate = self.mods.iter().any(|module| module.id == *id && module.gameplay.is_none());
                self.load_impl(
                    &package.manifest,
                    source.borrow(),
                    game.as_deref_mut(),
                    extensions::State::from_package(package, &ini)?,
                    reactivate,
                    |engine| TICKERS.acquire(engine),
                )
            })();
            if let Err(e) = result {
                tracing::warn!("codemod[{id}]: {e:?}");
                failed.insert(id.clone(), format!("{e:?}"));
            }
        }
        failed
    }

    pub fn load(&mut self, manifest: &Manifest, bytes: &[u8]) -> Result<()> {
        self.load_with_ticker(manifest, bytes, |engine| TICKERS.acquire(engine))
    }

    pub fn load_in_game(
        &mut self,
        manifest: &Manifest,
        bytes: &[u8],
        game: &mut Game<'_>,
    ) -> Result<()> {
        self.purge_faulted_boxes(Some(game));
        self.load_impl(
            manifest,
            script_host::Source::wasm(manifest, bytes)?,
            Some(game),
            Default::default(),
            false,
            |engine| TICKERS.acquire(engine),
        )
    }

    fn load_with_ticker(
        &mut self,
        manifest: &Manifest,
        bytes: &[u8],
        acquire: impl FnOnce(&Engine) -> Result<TickerLease<'static>>,
    ) -> Result<()> {
        self.load_impl(
            manifest,
            script_host::Source::wasm(manifest, bytes)?,
            None,
            Default::default(),
            false,
            acquire,
        )
    }

    fn load_impl(
        &mut self,
        manifest: &Manifest,
        source: script_host::Source<'_>,
        mut game: Option<&mut Game<'_>>,
        extensions: extensions::State,
        replace: bool,
        acquire: impl FnOnce(&Engine) -> Result<TickerLease<'static>>,
    ) -> Result<()> {
        let id = &manifest.id;
        let existing = self.mods.iter().position(|module| module.id == *id);
        ensure!(
            replace || existing.is_none(),
            "code mod {id} already loaded this session"
        );
        let index = existing.unwrap_or(self.mods.len());
        ensure!(
            self.saved.len()
                + self
                    .mods
                    .iter()
                    .filter(|m| m.id != *id
                        && m.gameplay.is_some()
                        && !self.saved.contains_key(&m.id))
                    .count()
                < fnv_save::MAX_CODE_MODS
                || self.saved.contains_key(id),
            "too many code-mod save records"
        );
        ensure!(
            manifest.version.to_string().len() <= fnv_save::MAX_CODE_MOD_VERSION_BYTES,
            "code-mod version exceeds the save length limit"
        );
        let (pre, info) = self.prepare(manifest, source)?;
        let instance_id = next_instance_id()?;
        let generation = self.generations.get(id).map_or(InstanceGeneration(1), |g| {
            InstanceGeneration(g.0.saturating_add(1))
        });
        self.generations.insert(id.clone(), generation);
        if let Some(index) = existing {
            let module = &mut self.mods[index];
            if let Some(tier) = module.gameplay.take() {
                tier.store.data().scope.retire(RetireReason::Reload);
                self.saved.insert(
                    id.clone(),
                    persistence::snapshot_tier(&module.version, &tier),
                );
                if let Some(game) = game.as_deref_mut() {
                    game.code_mod_purge_boxes(tier.store.data().instance_id);
                }
            }
            let old_visual = module.visual.lock().unwrap().take();
            if let Some(tier) = &old_visual {
                tier.store.data().scope.retire(RetireReason::Reload);
            }
            drop(old_visual);
            self.loaded.write().unwrap().remove(id);
            self.registry.remove_mod(index);
        }
        let total = Arc::new(MemoryBudget {
            used: AtomicUsize::new(0),
            cap: manifest.limits.memory_bytes(),
        });
        let visual = Arc::new(VisualSlot::default());
        self.loaded
            .write()
            .unwrap()
            .insert(id.clone(), manifest.version.to_string());
        let gameplay = contain_host_panic(|| {
            self.instantiate(
                &pre,
                manifest,
                Limits {
                    used: 0,
                    total: Arc::clone(&total),
                    reclaim: Some(Arc::downgrade(&visual)),
                },
                game.as_deref_mut(),
                extensions,
                script_host::GuestStart {
                    identity: InstanceIdentity {
                        index,
                        id: instance_id,
                    },
                    scripts: source.scripts(),
                    check_only: false,
                    generation,
                },
            )
        });
        let gameplay = match gameplay {
            Ok(gameplay) => gameplay,
            Err(e) => {
                self.loaded.write().unwrap().remove(id);
                self.registry.remove_mod(index);
                if let Some(game) = game {
                    game.code_mod_purge_boxes(instance_id);
                }
                return Err(e).with_context(|| format!("codemod[{id}]: init failed"));
            }
        };
        if source.scripts().is_none()
            && manifest.permissions.contains("visual.bones")
            && info.exports.iter().any(|name| name == "on-visual-tick")
        {
            let start = || -> Result<Tier> {
                if self.ticker.is_none() {
                    self.ticker = Some(acquire(self.engine)?);
                }
                self.instantiate(
                    &pre,
                    manifest,
                    Limits {
                        used: 0,
                        total,
                        reclaim: None,
                    },
                    None,
                    gameplay.store.data().extensions.visual_config(),
                    script_host::GuestStart {
                        identity: InstanceIdentity {
                            index,
                            id: next_instance_id()?,
                        },
                        scripts: None,
                        check_only: false,
                        generation,
                    },
                )
            };
            match contain_host_panic(start) {
                Ok(tier) => *visual.lock().unwrap() = Some(tier),
                Err(e) => tracing::warn!("codemod[{id}]: visual init failed: {e:?}"),
            }
        } else if source.scripts().is_some() && manifest.permissions.contains("visual.bones") {
            // Once per successful load/reload admission (this branch runs
            // only after the gameplay tier instantiated; it is not a frame
            // path). Script guests keep their permission and gameplay tier
            // (the raw Wasm path above is unchanged); no visual tier.
            tracing::warn!(
                "codemod[{id}]: visual.bones requested by a script mod; script mods \
                 run without a visual tier, so bone animation is not applied"
            );
        }
        let module = RunningMod {
            id: id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.to_string(),
            runtime: manifest.runtime,
            gameplay: Some(gameplay),
            visual,
            frame_fuel: existing.map_or(FRAME_FUEL, |i| self.mods[i].frame_fuel),
            frame_time: existing.map_or(Duration::ZERO, |i| self.mods[i].frame_time),
            last_frame_time: existing.map_or(Duration::ZERO, |i| self.mods[i].last_frame_time),
        };
        if let Some(index) = existing {
            self.mods[index] = module;
        } else {
            self.mods.push(module);
        }
        Ok(())
    }

    fn instantiate(
        &mut self,
        pre: &Prepared,
        manifest: &Manifest,
        limits: Limits,
        mut game: Option<&mut Game<'_>>,
        extensions: extensions::State,
        start: script_host::GuestStart<'_>,
    ) -> Result<Tier> {
        let id = &manifest.id;
        let visual = limits.reclaim.is_none();
        let visual_log = visual.then(SharedLog::default);
        let initial = initial_rngs(self.save_seed, id, manifest.runtime, visual);
        let rng = Arc::new(Mutex::new(initial.guest));
        let wasi_rng = initial
            .wasi
            .map_or_else(|| Arc::clone(&rng), |rng| Arc::new(Mutex::new(rng)));
        let wasi = wasi::State::new(
            id,
            self.start_time,
            wasi_rng,
            initial.wasi_seed,
            visual_log.clone(),
        );
        let bridge = Bridge::default();
        let saved = if visual { None } else { self.saved.get(id) };
        let storage = match saved {
            Some(saved) => {
                *rng.lock().unwrap() = persistence::restore_rng(&saved.rng)?;
                saved.storage.clone()
            }
            None => BTreeMap::new(),
        };
        let mut store = Store::new(
            pre.instance_pre().engine(),
            Data {
                id: id.clone(),
                api: manifest.api_version()?,
                scope: ownership::TierScope::new(
                    Arc::clone(&self.scope),
                    OwnerScope::new(
                        self.session,
                        id.as_str(),
                        start.generation,
                        if visual {
                            TierKind::Visual
                        } else {
                            TierKind::Gameplay
                        },
                    ),
                ),
                time: self.time,
                wasi,
                visual_log,
                visual_state: visual
                    .then(|| visual::State::new(self.visual_host.clone(), id.clone())),
                rng,
                loaded: Arc::clone(&self.loaded),
                bridge: bridge.clone(),
                permissions: manifest.permissions.clone(),
                prefix: manifest.function_prefix.clone(),
                mod_index: start.identity.index,
                instance_id: start.identity.id,
                init: false,
                storage,
                extensions,
                in_hook: false,
                in_shutdown: false,
                limits,
            },
        );
        store.limiter(|data| &mut data.limits);
        store.set_epoch_deadline(u64::MAX / 2);
        store.set_hostcall_fuel(if visual {
            VISUAL_HOSTCALL_FUEL
        } else {
            GAMEPLAY_HOSTCALL_FUEL
        });
        store.set_fuel(INIT_FUEL)?;
        let instance = bridge.drive(
            self,
            game.as_deref_mut(),
            pre.instance_pre().instantiate_async(&mut store),
        )?;
        let bindings = CodeModHost::new(&mut store, &instance)?;
        let call_function = instance
            .get_func(&mut store, "call-function")
            .map(|f| f.typed::<_, _>(&store))
            .transpose()?;
        let on_visual_tick = instance
            .get_func(&mut store, "on-visual-tick")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_event = instance
            .get_func(&mut store, "on-event")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_event_v02 = instance
            .get_func(&mut store, "on-event-v02")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_pre_damage = instance
            .get_func(&mut store, "on-pre-damage")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_dialogue_choice = instance
            .get_func(&mut store, "on-dialogue-choice")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_hook = instance
            .get_func(&mut store, "on-hook")
            .map(|f| f.typed(&store))
            .transpose()?;
        let on_config = instance
            .get_func(&mut store, "on-config-changed")
            .map(|f| f.typed(&store))
            .transpose()?;
        let mod_index = start.identity.index;
        let game_loaded = instance
            .get_func(&mut store, "on-game-loaded")
            .map(|f| f.typed::<(), ()>(&store))
            .transpose()?;
        let tick = instance
            .get_func(&mut store, "on-tick")
            .map(|f| f.typed::<(), ()>(&store))
            .transpose()?;
        store.data_mut().init = true;
        store.data().scope.begin();
        let outcome = {
            let frame = CallFrame::new(self, mod_index);
            bridge.drive(frame.host, game, async {
                if let Some(files) = start.scripts {
                    if let Err(message) = script_host::prepare(&instance, &mut store, files).await?
                    {
                        return Ok(Err(message));
                    }
                }
                if start.check_only {
                    return Ok(Ok(()));
                }
                bindings.call_init(&mut store).await
            })
        };
        store.data_mut().init = false;
        if let Some(state) = &mut store.data_mut().visual_state {
            state.end_call();
        }
        if let Err(message) = outcome? {
            bail!("guest init: {message}");
        }
        ensure!(
            call_function.is_some() || !self.registry.has_mod(mod_index),
            "guest registered functions without a call-function export"
        );
        ensure!(
            on_hook.is_some() || store.data().extensions.hooks == 0,
            "guest registered hooks without an on-hook export"
        );
        // Init succeeded: publish its staged scope changes. A store dropped
        // from here on without an explicit reason is a host-drop backstop.
        store.data().scope.commit();
        store.data_mut().scope.reason = ownership::RetireReason::Dropped;
        Ok(Tier {
            store,
            bindings,
            on_visual_tick,
            call_function,
            on_event,
            on_event_v02,
            on_pre_damage,
            on_dialogue_choice,
            on_hook,
            on_config,
            game_loaded,
            tick,
        })
    }

    /// Replace a dev instance in its original load position. Preparation errors
    /// leave the previous instance running. A failed init leaves the saved data
    /// available for a retry, with no live registrations from either instance.
    pub fn reload_in_game(&mut self, package: &Package, game: &mut Game<'_>) -> Result<()> {
        self.purge_faulted_boxes(Some(game));
        let manifest = &package.manifest;
        for requirement in &manifest.load.requires {
            let loaded = self.loaded.read().unwrap();
            let valid = loaded
                .get(&requirement.id)
                .and_then(|version| Version::parse(version).ok())
                .is_some_and(|version| requirement.version.matches(&version));
            ensure!(
                valid,
                "requirement {} {} did not load",
                requirement.id,
                requirement.version
            );
        }
        let ini = self.config_home.as_deref().map(crate::config::overrides).unwrap_or_default();
        let source = script_host::PackageSource::read(package, None)?;
        self.load_impl(
            manifest,
            source.borrow(),
            Some(game),
            extensions::State::from_package(package, &ini)?,
            true,
            |engine| TICKERS.acquire(engine),
        )
    }

    /// Reconcile a live plan without restarting guests that remain enabled.
    /// Returns `None` if preserving existing store indices would change the plan order;
    /// the caller must defer that selection until a normal game load.
    pub fn sync_plan_in_game(
        &mut self,
        discovery: &Discovery,
        plan: &Plan,
        vfs: Option<&Vfs>,
        game: &mut Game<'_>,
    ) -> Option<BTreeMap<String, String>> {
        let desired: std::collections::BTreeSet<_> = plan.order.iter().cloned().collect();
        let mut projected: Vec<_> = self.mods.iter().filter(|m| desired.contains(&m.id)).map(|m| m.id.clone()).collect();
        for id in &plan.order {
            if !projected.contains(id) {
                projected.push(id.clone());
            }
        }
        if projected != plan.order {
            return None;
        }
        let removed: Vec<_> = self.mods.iter().rev().filter(|m| m.gameplay.is_some() && !desired.contains(&m.id)).map(|m| m.id.clone()).collect();
        for id in removed {
            let _ = self.unload_in_game(&id, game);
        }
        let added: Vec<_> = plan.order.iter().filter(|id| !self.gameplay_active(id)).cloned().collect();
        let selected = Plan { order: added.clone(), disabled: BTreeMap::new(), warnings: Vec::new() };
        let failed = self.load_plan_in_game(discovery, &selected, vfs, game);
        for id in added.iter().filter(|id| !failed.contains_key(*id)) {
            if self.mods.iter().find(|m| m.id == *id).and_then(|m| m.gameplay.as_ref())
                .is_some_and(|tier| GuestCall::GameLoaded.is_exported(tier))
            {
                let _ = self.lifecycle_call(id, Some(game), GuestCall::GameLoaded);
            }
            self.deliver_game_loaded_to(game, id);
        }
        Some(failed)
    }

    /// Deliver the restored game's lifecycle notification in load order.
    pub fn game_loaded(&mut self, game: &mut Game<'_>) {
        self.run_stage(game, || GuestCall::GameLoaded);
    }

    /// Deliver the gameplay tick after the VM has finished its frame.
    /// Deliver one Phase 2B (`events-v02`) event to subscribed API 0.2 mods.
    pub fn dispatch_event_v02(
        &mut self,
        game: Option<&mut Game<'_>>,
        event: crate::phase2b::EventV02,
    ) {
        if !self.call_stack.is_empty() {
            return;
        }
        let kind_bit = event.kind().bit();
        let target_mod_id = match &event {
            crate::phase2b::EventV02::InputAction { owner_mod_id, .. }
            | crate::phase2b::EventV02::RadialSelect { owner_mod_id, .. }
            | crate::phase2b::EventV02::CustomActivate { owner_mod_id, .. }
            | crate::phase2b::EventV02::TerminalChoice { owner_mod_id, .. }
            | crate::phase2b::EventV02::EffectTick { owner_mod_id, .. }
            | crate::phase2b::EventV02::EffectEnd { owner_mod_id, .. }
            | crate::phase2b::EventV02::VehicleImpact { owner_mod_id, .. }
            | crate::phase2b::EventV02::VehicleAiArrived { owner_mod_id, .. }
            | crate::phase2b::EventV02::VehicleJointBroken { owner_mod_id, .. } => owner_mod_id.clone(),
            _ => None,
        };
        let wit_event = v02::to_wit_event_v02(&event);
        let mut game = game;
        for index in 0..self.mods.len() {
            let Some(tier) = self.mods[index].gameplay.as_ref() else {
                continue;
            };
            if tier.on_event_v02.is_none() {
                continue;
            }
            let data = tier.store.data();
            if data.api < ApiVersion::V02 || !data.permissions.contains("events") {
                continue;
            }
            if let Some(ref owner_mod) = target_mod_id {
                if &data.id != owner_mod {
                    continue;
                }
            }
            if (data.extensions.events_v02_mask & kind_bit) == 0 {
                continue;
            }
            let _ = self.run_gameplay(
                index,
                game.as_deref_mut(),
                GuestCall::EventV02(wit_event.clone()),
            );
        }
    }

    /// Drain queued Phase 2B events from the attached [`crate::phase2b::Phase2bHost`]
    /// and radial-select events from [`crate::phase2b1::Phase2b1Host`] and deliver
    /// each to subscribed API 0.2 mods.
    pub fn drain_phase2b_events(&mut self, mut game: Option<&mut Game<'_>>) {
        let events = ownership::lock(&self.scope)
            .phase2b()
            .map(|host| host.drain_events())
            .unwrap_or_default();
        for event in events {
            self.dispatch_event_v02(game.as_deref_mut(), event);
        }
        let radial_events = ownership::lock(&self.scope)
            .phase2b1()
            .map(|host| host.drain_radial_events())
            .unwrap_or_default();
        for (owner_mod_id, handle, entry_id) in radial_events {
            self.dispatch_event_v02(
                game.as_deref_mut(),
                crate::phase2b::EventV02::RadialSelect {
                    owner_mod_id: Some(owner_mod_id),
                    handle,
                    entry_id,
                },
            );
        }
    }

    /// Whether any loaded API 0.2 mod is currently subscribed to `on-pre-damage`.
    pub fn has_pre_damage_subscribers(&self) -> bool {
        self.mods.iter().any(|m| {
            m.gameplay.as_ref().is_some_and(|tier| {
                tier.on_pre_damage.is_some()
                    && tier.store.data().api >= ApiVersion::V02
                    && tier.store.data().permissions.contains("combat.write")
                    && tier.store.data().extensions.pre_damage_subscribed
            })
        })
    }

    /// Run `on-pre-damage` across all subscribed API 0.2 mods in deterministic
    /// ascending mod load order and fold their decisions.
    ///
    /// Returns `None` when zero mods subscribe or when called re-entrantly (e.g.
    /// from reflected damage or nested combat calls), leaving vanilla damage
    /// completely untouched.
    pub fn run_pre_damage(
        &mut self,
        mut game: Option<&mut Game<'_>>,
        event: &crate::phase2b1::PreDamageEvent,
    ) -> Option<crate::phase2b1::FoldedDamageDecision> {
        if !self.call_stack.is_empty() || !self.has_pre_damage_subscribers() {
            return None;
        }
        let wit_event = v02::to_wit_pre_damage_event(event);
        let mut decisions = Vec::new();
        for index in 0..self.mods.len() {
            let Some(tier) = self.mods[index].gameplay.as_ref() else {
                continue;
            };
            if tier.on_pre_damage.is_none() {
                continue;
            }
            let data = tier.store.data();
            if data.api < ApiVersion::V02
                || !data.permissions.contains("combat.write")
                || !data.extensions.pre_damage_subscribed
            {
                continue;
            }
            if let Ok((bridge::GuestOutput::PreDamage(decision), _)) = self.run_gameplay(
                index,
                game.as_deref_mut(),
                GuestCall::PreDamage(wit_event),
            ) {
                decisions.push(v02::from_wit_damage_decision(decision));
            }
        }
        if decisions.is_empty() {
            return None;
        }
        Some(crate::phase2b1::fold_damage_decisions(
            event.base_damage,
            decisions,
        ))
    }

    /// Invoke `on-dialogue-choice` on the owning API 0.2 mod for a programmatic
    /// dialogue tree. Returns `None` if the mod is absent, lacks `dialogue.write`,
    /// does not export `on-dialogue-choice`, or traps.
    pub fn run_dialogue_choice(
        &mut self,
        owner_mod_id: &str,
        game: Option<&mut Game<'_>>,
        event: &crate::phase2c::DialogueChoiceEvent,
    ) -> Option<crate::phase2c::DialogueResponse> {
        if !self.call_stack.is_empty() {
            return None;
        }
        let index = self.mods.iter().position(|m| m.id == owner_mod_id)?;
        let tier = self.mods[index].gameplay.as_ref()?;
        tier.on_dialogue_choice?;
        let data = tier.store.data();
        if data.api < ApiVersion::V02 || !data.permissions.contains("dialogue.write") {
            return None;
        }
        let wit_event = v02::to_wit_dialogue_choice_event(event);
        match self.run_gameplay(
            index,
            game,
            GuestCall::DialogueChoice(wit_event),
        ) {
            Ok((bridge::GuestOutput::DialogueChoice(resp), _)) => {
                let domain = v02::from_wit_dialogue_response(resp);
                if crate::phase2c::validate_dialogue_response(&domain).is_ok() {
                    Some(domain)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn gameplay_frame(&mut self, game: &mut Game<'_>) {
        self.run_stage(game, || GuestCall::Tick);
    }

    fn run_stage(&mut self, game: &mut Game<'_>, call: impl Fn() -> GuestCall<'static>) {
        self.purge_faulted_boxes(Some(game));
        for index in 0..self.mods.len() {
            let Some(tier) = &self.mods[index].gameplay else {
                continue;
            };
            let call = call();
            if call.is_exported(tier) {
                let _ = self.run_gameplay(index, Some(game), call);
            }
        }
    }

    pub fn frame_times(&self) -> impl Iterator<Item = (&str, Duration)> {
        self.mods
            .iter()
            .map(|module| (module.id.as_str(), module.frame_time))
    }

    pub fn last_frame_times(&self) -> impl Iterator<Item = (&str, Duration)> {
        self.mods
            .iter()
            .map(|module| (module.id.as_str(), module.last_frame_time))
    }

    /// Drain finished transient Phase 2A handles (one-shot sounds, expired decals)
    /// reported by the engine adapter so per-mod handle quotas stay recycled.
    pub fn drain_finished_phase2a_handles(&self) -> usize {
        ownership::lock(&self.scope).drain_finished_phase2a_handles()
    }

    pub fn begin_frame(&mut self, time: GameTime) {
        self.drain_finished_phase2a_handles();
        if time.frame != self.time.frame {
            for module in &mut self.mods {
                module.frame_fuel = FRAME_FUEL;
                if self.engine_frame.is_none() {
                    module.last_frame_time = std::mem::take(&mut module.frame_time);
                }
            }
        }
        self.time = time;
    }

    /// The engine samples host time once per render frame. The game's inline
    /// stages still update simulation time and reset their own fuel budget.
    pub fn begin_engine_frame(&mut self, time: GameTime, frame: u32) {
        self.drain_finished_phase2a_handles();
        if self.engine_frame != Some(frame) {
            for module in &mut self.mods {
                module.last_frame_time = std::mem::take(&mut module.frame_time);
            }
            self.engine_frame = Some(frame);
        }
        self.begin_frame(time);
    }

    pub fn gameplay_active(&self, id: &str) -> bool {
        self.loaded.read().unwrap().contains_key(id)
    }

    pub fn visual_active(&self, id: &str) -> bool {
        self.mods
            .iter()
            .any(|m| m.id == id && m.visual.lock().unwrap().is_some())
    }

    pub fn random_state(&self, id: &str) -> Option<RandomState> {
        let store = &self
            .mods
            .iter()
            .find(|m| m.id == id)?
            .gameplay
            .as_ref()?
            .store;
        Some(store.data().rng.lock().unwrap().clone())
    }

    pub fn restore_random(&mut self, id: &str, state: RandomState) -> bool {
        let Some(store) = self
            .mods
            .iter_mut()
            .find(|m| m.id == id)
            .and_then(|m| m.gameplay.as_mut())
            .map(|tier| &mut tier.store)
        else {
            return false;
        };
        *store.data().rng.lock().unwrap() = state;
        true
    }

    pub fn config_changed(&mut self, id: &str, key: &str) -> Result<Option<u64>> {
        self.lifecycle_call(id, None, GuestCall::Config(key))
    }

    pub fn config_changed_in_game(
        &mut self,
        id: &str,
        key: &str,
        game: &mut Game<'_>,
    ) -> Result<Option<u64>> {
        self.lifecycle_call(id, Some(game), GuestCall::Config(key))
    }

    pub fn shutdown(&mut self) {
        self.shutdown_impl(None);
    }

    pub fn shutdown_in_game(&mut self, game: &mut Game<'_>) {
        self.shutdown_impl(Some(game));
    }

    fn shutdown_impl(&mut self, mut game: Option<&mut Game<'_>>) {
        self.purge_faulted_boxes(game.as_deref_mut());
        for i in 0..self.mods.len() {
            let id = self.mods[i].id.clone();
            let _ = self.lifecycle_call(&id, game.as_deref_mut(), GuestCall::Shutdown);
        }
        self.saved = self.snapshot();
        for module in &self.mods {
            module.retire(RetireReason::Shutdown);
        }
        self.mods.clear();
        self.registry = Registry::default();
        self.ticker = None;
        self.loaded.write().unwrap().clear();
    }

    fn lifecycle_call(
        &mut self,
        id: &str,
        mut game: Option<&mut Game<'_>>,
        call: GuestCall<'_>,
    ) -> Result<Option<u64>> {
        self.purge_faulted_boxes(game.as_deref_mut());
        let Some(index) = self
            .mods
            .iter()
            .position(|m| m.id == id && m.gameplay.is_some())
        else {
            return Ok(None);
        };
        let (_, used) = self.run_gameplay(index, game, call)?;
        Ok(Some(used))
    }

    pub fn function_signature<'a>(
        &'a self,
        game: &Game<'_>,
        name: &str,
    ) -> Option<(&'a str, &'a fnv_game::functions::codemod::Signature)> {
        let fnv_game::functions::Kind::CodeMod { mod_index, sig, .. } =
            self.registry.by_name(&game.data.table, name)?
        else {
            return None;
        };
        Some((&self.mods.get(mod_index)?.id, self.registry.signature(sig)?))
    }

    /// Invoke the game's named function registry using VM values.
    pub fn call_function(
        &mut self,
        game: &mut Game<'_>,
        name: &str,
        ctx: &Ctx,
        args: Vec<XVal>,
    ) -> std::result::Result<XVal, GuestError> {
        self.purge_faulted_boxes(Some(game));
        let kind = self.registry.by_name(&game.data.table, name);
        if !matches!(kind, Some(fnv_game::functions::Kind::CodeMod { .. }))
            && capability(&game.data.table, name) != Capability::Gameplay
        {
            return Err(GuestError::new(
                types::ErrorCode::Denied,
                format!("{name} is outside the gameplay capability"),
            ));
        }
        let Some(kind) = kind else {
            return match game.invoke_gameplay_extender(name, ctx, &args) {
                Some(result) => result.map_err(GuestError::from),
                None => Err(GuestError::new(
                    types::ErrorCode::NotFound,
                    format!("unknown gameplay function {name}"),
                )),
            };
        };
        game.invoke_named(name, kind, ctx, args, |game, index, id, sig, ctx, args| {
            self.call_mod_function(game, index, id, sig, ctx, args)
        })
    }

    fn call_mod_function(
        &mut self,
        game: &mut Game<'_>,
        index: usize,
        id: u32,
        sig: SignatureId,
        ctx: &Ctx,
        args: Vec<XVal>,
    ) -> std::result::Result<XVal, GuestError> {
        if self.call_stack.len() >= 8 || self.call_stack.contains(&index) {
            return Err(GuestError::new(
                types::ErrorCode::Denied,
                "code-mod function re-entry denied",
            ));
        }
        let signature = self
            .registry
            .signature(sig)
            .cloned()
            .ok_or_else(|| GuestError::from("function signature missing".to_string()))?;
        signature
            .check_args(&args)
            .map_err(|message| GuestError::new(types::ErrorCode::InvalidArg, message))?;
        let args = args
            .into_iter()
            .zip(&signature.params)
            .map(|(value, param)| bridge::to_wit(value, param.kind))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let context = nvforever::api::script::CallCtx {
            calling_ref: ctx.on.map(|r| r.0),
            self_ref: ctx.self_ref.map(|r| r.0),
            unit: ctx.unit.to_string(),
        };
        let (returned, _) = self
            .run_gameplay(
                index,
                Some(game),
                GuestCall::Function {
                    id,
                    args: &args,
                    context: &context,
                },
            )
            .map_err(|err| GuestError::from(err.to_string()))?;
        let bridge::GuestOutput::Function(value) = returned else {
            unreachable!("function result");
        };
        let value = bridge::from_wit(value.map_err(GuestError::from)?);
        if !signature.returns.accepts(&value) {
            return Err(GuestError::new(
                types::ErrorCode::WrongType,
                "code-mod return value does not match its signature",
            ));
        }
        Ok(value)
    }

    fn purge_faulted_boxes(&mut self, game: Option<&mut Game<'_>>) {
        if let Some(game) = game {
            for identity in self.pending_box_purges.drain(..) {
                game.code_mod_purge_boxes(identity.id);
            }
        }
    }

    fn run_gameplay(
        &mut self,
        index: usize,
        mut game: Option<&mut Game<'_>>,
        call: GuestCall<'_>,
    ) -> Result<(bridge::GuestOutput, u64)> {
        let module = &mut self.mods[index];
        let mut tier = module
            .gameplay
            .take()
            .context("gameplay instance is unavailable")?;
        let budget = CALL_FUEL.min(module.frame_fuel);
        tier.set_time(self.time);
        let mut running = GameplayStore {
            frame: CallFrame::new(self, index),
            index,
            tier: Some(tier),
        };
        let tier = running.tier.as_mut().expect("running tier");
        let start = Instant::now();
        let result = contain_host_panic(|| {
            tier.store.set_fuel(budget)?;
            ensure!(budget != 0, "gameplay frame fuel exhausted");
            let bridge = tier.store.data().bridge.clone();
            tier.store.data_mut().in_hook = matches!(call, GuestCall::Hook(..));
            tier.store.data_mut().in_shutdown = matches!(call, GuestCall::Shutdown);
            tier.store.data().scope.begin();
            let result = bridge.drive(running.frame.host, game.as_deref_mut(), call.run(tier));
            tier.store.data_mut().in_hook = false;
            tier.store.data_mut().in_shutdown = false;
            let result = result?;
            tier.store.data().scope.commit();
            Ok(result)
        });
        let used = budget - tier.store.get_fuel()?;
        let module = &mut running.frame.host.mods[index];
        module.frame_fuel -= used;
        module.frame_time += start.elapsed();
        match result {
            Ok(value) => {
                module.gameplay = running.tier.take();
                Ok((value, used))
            }
            Err(e) => {
                tracing::error!(
                    "codemod[{}]: gameplay stopped after {used} fuel: {e:?}",
                    module.id
                );
                let message = game.as_ref().map(|_| {
                    format!("Code mod {} stopped. See the log.", module.name)
                });
                drop(running);
                self.purge_faulted_boxes(game.as_deref_mut());
                if let (Some(game), Some(message)) = (game, message) {
                    game.code_mod_show_message(message);
                }
                Err(e)
            }
        }
    }

    pub fn visual_frame(&mut self, dt: f32, budget: Duration) -> Result<()> {
        let start = Instant::now();
        self.visual_frame_with_clock(dt, budget, || start.elapsed());
        Ok(())
    }

    fn visual_frame_with_clock(
        &mut self,
        dt: f32,
        budget: Duration,
        mut elapsed: impl FnMut() -> Duration,
    ) {
        let Some(ticker) = &self.ticker else { return };
        let count = self.mods.len();
        if count == 0 {
            return;
        }
        let first = self.visual_start;
        self.visual_start = (first + 1) % count;
        for offset in 0..count {
            let module = &self.mods[(first + offset) % count];
            let mut visual = module.visual.lock().unwrap();
            let Some(tier) = visual.as_mut() else {
                continue;
            };
            if budget.saturating_sub(elapsed()) < EPOCH_PERIOD * VISUAL_EPOCHS as u32 {
                break;
            }
            tier.set_time(self.time);
            tier.store.data().scope.begin();
            let result = {
                let _epoch = ticker.enter();
                let epochs = self.visual_epochs;
                contain_host_panic(|| Ok(tier.call_visual(dt, epochs)?))
            };
            match result {
                Ok(()) => tier.store.data().scope.commit(),
                Err(e) => {
                    tracing::error!("codemod[{}]: visual tier stopped: {e:?}", module.id);
                    // Rolls back the staged call, then retires the visual scope only.
                    tier.store.data().scope.retire(RetireReason::VisualFault);
                    *visual = None;
                }
            }
        }
    }
}

struct Tier {
    store: Store<Data>,
    bindings: CodeModHost,
    on_visual_tick: Option<TypedFunc<(f32,), ()>>,
    on_event: Option<TypedFunc<(nvforever::api::events::Event,), ()>>,
    on_event_v02: Option<TypedFunc<(v02::events_v02::EventV02,), ()>>,
    on_pre_damage: Option<
        TypedFunc<
            (v02::combat_pipeline::PreDamageEvent,),
            (v02::combat_pipeline::DamageDecision,),
        >,
    >,
    on_dialogue_choice: Option<
        TypedFunc<
            (v02::dialogue_audio::DialogueChoiceEvent,),
            (v02::dialogue_audio::DialogueResponse,),
        >,
    >,
    on_hook: Option<extensions::HookFunc>,
    on_config: Option<TypedFunc<(String,), ()>>,
    call_function:
        Option<TypedFunc<bridge::FunctionArgs, (std::result::Result<types::Value, String>,)>>,
    game_loaded: Option<TypedFunc<(), ()>>,
    tick: Option<TypedFunc<(), ()>>,
}

impl Tier {
    fn call_visual(&mut self, dt: f32, epochs: u64) -> wasmtime::Result<()> {
        if let Some(log) = &self.store.data().visual_log {
            *log.lock().unwrap() = VisualLog::default();
        }
        self.store.set_fuel(u64::MAX)?;
        self.store.set_epoch_deadline(epochs);
        let tick = self
            .on_visual_tick
            .as_ref()
            .expect("visual tier requires a tick export");
        if let Some(state) = &mut self.store.data_mut().visual_state {
            state.in_tick = true;
        }
        let result = Bridge::without_game(tick.call_async(&mut self.store, (dt,)));
        if let Some(state) = &mut self.store.data_mut().visual_state {
            state.end_call();
        }
        result
    }
    fn set_time(&mut self, time: GameTime) {
        self.store.data_mut().time = time;
    }
}

struct RunningMod {
    id: String,
    name: String,
    version: String,
    runtime: Runtime,
    gameplay: Option<Tier>,
    visual: Arc<VisualSlot>,
    frame_fuel: u64,
    frame_time: Duration,
    last_frame_time: Duration,
}

impl RunningMod {
    /// Retire both scopes of the live generation without dropping the stores.
    fn retire(&self, reason: RetireReason) {
        if let Some(tier) = &self.gameplay {
            tier.store.data().scope.retire(reason);
        }
        if let Some(tier) = self.visual.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            tier.store.data().scope.retire(reason);
        }
    }
}

#[cfg(test)]
mod v02_tests;

#[cfg(test)]
mod phase2a_tests;

#[cfg(test)]
mod phase2b_tests;
#[cfg(test)]
mod phase2b1_tests;
#[cfg(test)]
mod phase2c_tests;
#[cfg(test)]
mod phase2c1_tests;
#[cfg(test)]
mod phase2d_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod gameplay_tests;

#[cfg(test)]
mod reentry_tests;

#[cfg(test)]
mod m3a_tests;

#[cfg(test)]
mod script_host_tests;

#[cfg(test)]
mod visual_tests;
