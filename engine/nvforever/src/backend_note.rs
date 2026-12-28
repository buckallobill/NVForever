//! Why the renderer is not on Vulkan (#7294).
//!
//! NVForever sets no backends of its own (`dlss::render_plugin`): Bevy starts wgpu with every
//! backend `WGPU_BACKEND` allows, all of them without it [documented: vendored bevy_render
//! `settings.rs`, `WgpuSettings::default`], and takes the adapter wgpu picks among them. On
//! Windows a GPU with a working Vulkan driver gets Vulkan; when Vulkan has no adapter (no
//! driver or loader, or its instance could not be made) wgpu goes to DX12 without a word
//! [observed: two player logs quoted in #7294, an RTX 3060 on `backend: Dx12` with nothing
//! setting `WGPU_BACKEND` in the launcher or the engine]. DX12 costs the player DLSS, frame
//! generation and low latency (all Vulkan-only here, docs/dlss.md) and compiles shaders
//! much more slowly (no pipeline cache, `pipeline_disk_cache.rs`).
//!
//! So at start, when the adapter's backend is not Vulkan (on Windows and Linux, where Vulkan is
//! the expected one), one line says why:
//!
//! - `renderer: <backend>, not Vulkan: WGPU_BACKEND=<value> leaves Vulkan out`, or
//! - `renderer: <backend>, not Vulkan: Vulkan was among the backends but wgpu found no Vulkan
//!   adapter (…)`, or the Vulkan adapters it found when another was chosen; for that a
//!   Vulkan-only wgpu instance is made on a thread of its own and its adapters listed, so the
//!   start does not wait on a driver that hangs.
//!
//! On DX12 it adds which shader compiler wgpu was given, read as Bevy reads it
//! (`WGPU_DX12_COMPILER`, else DXC when `dxcompiler.dll` is beside the exe, else FXC)
//! [documented: vendored bevy_render `settings.rs`, `dx12_compiler_choice`]. Only the exe's
//! own folder is looked at, never the working folder, which whoever starts the game picks
//! (#10259); the Windows release ships the file there (docs/releasing.md).

use bevy::prelude::*;
use bevy::render::renderer::RenderAdapterInfo;

pub struct BackendNotePlugin;

impl Plugin for BackendNotePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, note);
    }
}

/// What the Vulkan-only probe found: the adapters' names, or none.
type Probe = Vec<String>;

/// The line for a renderer on `backend`, with `WGPU_BACKEND` as `env` (`None`: not set) and
/// `probe` listing the Vulkan adapters; `None` on Vulkan. `probe` is asked only when
/// `WGPU_BACKEND` did not leave Vulkan out.
fn explain(backend: wgpu::Backend, chosen: &str, env: Option<&str>, probe: impl FnOnce() -> Probe) -> Option<String> {
    if backend == wgpu::Backend::Vulkan {
        return None;
    }
    let head = format!("renderer: {backend:?} ({chosen}), not Vulkan");
    if let Some(v) = env {
        let allowed = wgpu::Backends::from_comma_list(v);
        if !allowed.contains(wgpu::Backends::VULKAN) {
            return Some(format!("{head}: WGPU_BACKEND={v} leaves Vulkan out"));
        }
    }
    let found = probe();
    let cost = "no DLSS, frame generation or low latency, and slower shader compiles";
    Some(if found.is_empty() {
        format!("{head}: Vulkan was among the backends but wgpu found no Vulkan adapter (no Vulkan driver or loader, or its instance could not be made: see wgpu's lines above); {cost}")
    } else {
        format!("{head}: Vulkan was among the backends and has {} adapter(s) ({}), but another was chosen; {cost}", found.len(), found.join(", "))
    })
}

/// The DX12 shader compiler wgpu was given, as Bevy chooses it (module notes): `env` is
/// `WGPU_DX12_COMPILER`, `dxc` the `dxcompiler.dll` found beside the exe.
fn dx12_compiler(env: Option<&str>, dxc: Option<&std::path::Path>) -> String {
    match (env, dxc) {
        (Some(v), _) => format!("WGPU_DX12_COMPILER={v}"),
        (None, Some(p)) => format!("DXC ({})", p.display()),
        (None, None) => "FXC (no dxcompiler.dll beside the exe)".into(),
    }
}

/// The Vulkan adapters a Vulkan-only instance lists.
fn vulkan_adapters() -> Probe {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(desc);
    bevy::tasks::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN)).iter().map(|a| a.get_info().name).collect()
}

fn note(info: Option<Res<RenderAdapterInfo>>) {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let Some(info) = info else { return };
    let (backend, name) = (info.backend, info.name.clone());
    if backend == wgpu::Backend::Vulkan {
        return;
    }
    let env = std::env::var("WGPU_BACKEND").ok();
    let dx12 = (backend == wgpu::Backend::Dx12).then(|| {
        let exe = std::env::current_exe().ok();
        let dxc = bevy::render::settings::dxc_beside(exe.as_deref(), |p| std::fs::metadata(p).is_ok_and(|m| m.is_file()));
        dx12_compiler(std::env::var("WGPU_DX12_COMPILER").ok().as_deref(), dxc.as_deref())
    });
    // On a thread: a driver that hangs must not hold the start.
    let spawned = std::thread::Builder::new().name("nvf-backend-note".into()).spawn(move || {
        if let Some(line) = explain(backend, &name, env.as_deref(), vulkan_adapters) {
            warn!("{line}");
        }
        if let Some(c) = dx12 {
            info!("renderer: DX12 shader compiler {c}");
        }
    });
    if let Err(e) = spawned {
        warn!("renderer: {backend:?}, not Vulkan; could not look for why ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vulkan_says_nothing() {
        assert_eq!(explain(wgpu::Backend::Vulkan, "GPU", None, || panic!("no probe")), None);
    }

    #[test]
    fn wgpu_backend_leaving_vulkan_out_is_named_without_a_probe() {
        let line = explain(wgpu::Backend::Dx12, "RTX", Some("dx12"), || panic!("no probe")).unwrap();
        assert_eq!(line, "renderer: Dx12 (RTX), not Vulkan: WGPU_BACKEND=dx12 leaves Vulkan out");
    }

    #[test]
    fn a_silent_fallback_says_whether_vulkan_had_an_adapter() {
        let none = explain(wgpu::Backend::Dx12, "RTX", None, Vec::new).unwrap();
        assert!(none.contains("wgpu found no Vulkan adapter"), "{none}");
        let listed = explain(wgpu::Backend::Dx12, "RTX", Some("vulkan,dx12"), || vec!["A".into(), "B".into()]).unwrap();
        assert!(listed.contains("has 2 adapter(s) (A, B), but another was chosen"), "{listed}");
    }

    #[test]
    fn the_dx12_compiler_is_read_as_bevy_reads_it() {
        let dll = std::path::Path::new("C:/Games/NVForever/dxcompiler.dll");
        assert_eq!(dx12_compiler(Some("fxc"), Some(dll)), "WGPU_DX12_COMPILER=fxc");
        assert_eq!(dx12_compiler(Some("dxc"), None), "WGPU_DX12_COMPILER=dxc");
        assert_eq!(dx12_compiler(None, Some(dll)), "DXC (C:/Games/NVForever/dxcompiler.dll)");
        assert_eq!(dx12_compiler(None, None), "FXC (no dxcompiler.dll beside the exe)");
    }

    // The renderer's choice (vendored bevy_render `dx12_compiler_choice`, #10259). Tested
    // here: the patched crate is no workspace member, so its own tests do not run.
    mod renderer_choice {
        use bevy::render::settings::{dx12_compiler_choice, Dx12Compiler};
        use std::path::{Path, PathBuf};

        const EXE: &str = "C:/Games/NVForever/nvforever.exe";

        fn beside() -> PathBuf {
            Path::new("C:/Games/NVForever").join("dxcompiler.dll")
        }

        #[test]
        fn dxc_beside_the_exe_is_taken_by_its_full_path() {
            let want = beside();
            match dx12_compiler_choice(None, false, true, Some(Path::new(EXE)), |p| p == want) {
                Dx12Compiler::DynamicDxc { dxc_path } => assert_eq!(dxc_path, want.to_string_lossy()),
                other => panic!("{other:?}"),
            }
        }

        #[test]
        fn without_the_file_beside_the_exe_it_is_fxc() {
            // A dxcompiler.dll in the working folder only is not looked at.
            let got = dx12_compiler_choice(None, false, true, Some(Path::new(EXE)), |p| p == Path::new("dxcompiler.dll"));
            assert!(matches!(got, Dx12Compiler::Fxc), "{got:?}");
            assert!(matches!(dx12_compiler_choice(None, false, true, None, |_| true), Dx12Compiler::Fxc));
        }

        #[test]
        fn wgpu_dx12_compiler_still_wins() {
            let got = dx12_compiler_choice(Some(Dx12Compiler::Fxc), false, true, Some(Path::new(EXE)), |_| true);
            assert!(matches!(got, Dx12Compiler::Fxc), "{got:?}");
            let got = dx12_compiler_choice(Some(Dx12Compiler::default_dynamic_dxc()), false, true, None, |_| false);
            assert!(matches!(got, Dx12Compiler::DynamicDxc { .. }), "{got:?}");
        }

        #[test]
        fn only_windows_uses_the_dll_and_static_dxc_comes_first() {
            assert!(matches!(dx12_compiler_choice(None, false, false, Some(Path::new(EXE)), |_| true), Dx12Compiler::Fxc));
            assert!(matches!(dx12_compiler_choice(None, true, true, Some(Path::new(EXE)), |_| false), Dx12Compiler::StaticDxc));
        }
    }

    #[test]
    fn the_note_looks_where_bevy_looks() {
        // The same lookup as the renderer's: the exe's folder, not the working folder.
        let exe = std::path::Path::new("C:/Games/NVForever/nvforever.exe");
        let found = bevy::render::settings::dxc_beside(Some(exe), |p| p.ends_with("NVForever/dxcompiler.dll"));
        assert_eq!(found.as_deref(), Some(std::path::Path::new("C:/Games/NVForever/dxcompiler.dll")));
        assert_eq!(bevy::render::settings::dxc_beside(Some(exe), |p| p == std::path::Path::new("dxcompiler.dll")), None);
    }
}
