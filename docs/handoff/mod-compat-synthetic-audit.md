# Mod Compatibility Capability -> Synthetic CI Audit

Audit of the core engine capabilities exercised by real-mod Wave 1 (flagship FNV/TTW
modlists) and Wave 2 (200+ popular Nexus mods) testing against upstream `main`, identifying
existing clean-room synthetic regression coverage and gaps backfilled in
`crates/fnv-game/tests/mod_compat_capabilities.rs`.

## Coverage Matrix

| Capability | Mod-Ecosystem Consumers | Existing Synthetic CI Coverage on `main` | Gap / Action |
|---|---|---|---|
| Script Runner `gr_`/`ln_`/`gn_`/`gl_`/`zz_` ordering | JIP LN, ISControl, B42 Inertia/Leaning/Interact | `crates/fnv-game/tests/script_runner.rs` (`ln_order.rs`) | Covered |
| `SetPersistent` cold-load contract (#9128) | JIP LN persistence mods | Unit checks on `nvse_gaps` | **Backfilled** end-to-end `snapshot`/`restore` non-persistence & prior-save isolation |
| `ExtraMiscStat` (`Init`/`Mod`/`Get`) cold reload | JohnnyGuitar / TTW / stats mods | Unit tests in `nvse_ttw` / `synthetic.rs` | **Backfilled** end-to-end JSON `snapshot`/`restore` round-trip & prior-save isolation |
| `AuxTimer` permanent vs `*temp` cold reload | ShowOff NVSE mods | `crates/fnv-game/tests/showoff_aux_timer_frames.rs` + `save_extender_sections.rs` | **Backfilled** real script `AuxTimerStart` permanent survival + `*temp` exclusion across JSON cold reload |
| Base-form `field_overrides` across same-session load | Economy Overhaul, ESPless stat reworks | `take_session`/`put_session` unit tests | **Backfilled** `SetValueAlt` same-session retention vs cold-reload reset |
| Winning plugin override & renamed display name | All ESP/ESM override patches & translations | `form_override_queries.rs` | **Backfilled** two-plugin synthetic `SynthBase.esm` + `SynthOverride.esp` generality control (`GetValueAlt` + `GetName`) |
| Climate Control `GetOutgoingWeather` & interior hold | Climate Control NVSE, DNWeathers | `crates/fnv-game/src/weather/tests/climate_control.rs` | Covered |
| MCM Extender JSON menus & `gx_` flush | MCM, MCM Extender | `crates/fnv-game/tests/native_mcm.rs`, `script_runner.rs` | Covered |
| ySI folder counts & yUI data-gated version (`140`) | yUI, ySI, JAM, Pip-Boy UI Tweaks | `crates/fnv-game/tests/yui_plugin_version.rs`, `ui_ysi_duplicate_row_tests.rs`, `ysi_categories_tests.rs` | Covered |
| Stewie modular INIs & `StewVal` whitespace guard | lStewieAl's Tweaks 9.70–9.75 | `crates/fnv-game/tests/stewie_modular_inis.rs`, `small_libs/stewie_get_value_whitespace.rs` | Covered |
| `MoonlightNVSE.ini` / `CloudUpgrade.ini` | MoonlightNVSE, Cloud Upgrade NVSE | `engine/nvforever/src/sky_ini.rs` (9 unit tests) | Covered |
| `BetterFlashlightNVSE.ini` + Tweaks precedence | Better Flashlight NVSE | `engine/nvforever/src/flashlight_ini.rs` (6 unit tests) | Covered |
| `BetterCaravan.ini` | Better Caravan | `crates/fnv-game/src/caravan.rs` (23 unit tests) | Covered |
| `ManOnFireNVSE.ini` | Man On Fire NVSE | `crates/fnv-game/tests/man_on_fire.rs` | Covered |
| `HighResLocalMaps.ini` | High Resolution Local Maps | `engine/nvf-play/src/pipboy/data/outline.rs` + `synthetic.rs` | Covered |
| `AttachModel` & `ExtraCamera` / `SetSightFOV` | B42 Optics, ISControl | `crates/fnv-game/tests/jg_nif.rs`, `model_has_block.rs`, `extra_camera.rs` | Covered |
| `PipBoy::timing` reading `.kf` duration | Faster Pip-Boy Animation, EA Pip-Boy | `engine/nvforever/src/player_body/sequence_consumer_tests.rs` | Covered |
| `ContainerRespawns` effective override | Container Respawns Warning | `crates/fnv-game/tests/get_respawn.rs`, `respawn.rs` | Covered |
| Standalone `BookMenu` | BookMenuRestored | `crates/fnv-game/tests/book_menu.rs` | Covered |
| Sound Extender rules | Sound Extender | `engine/nvf-play/src/combat/weapon_sound_bridge_tests.rs` | Covered |
| ppNVSE / Plugins+ Devkit loader | ppNVSE | `crates/fnv-game/tests/pp.rs`, `pp_devkit_data.rs` | Covered |
| Shared lambda capture in stateless runs | Iron Sights Aligned, UDF mods | `crates/fnv-game/tests/delayed_calls.rs` | Covered |
