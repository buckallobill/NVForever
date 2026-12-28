//! The water's fragment shader compiled as DX12 compiles it: to HLSL by naga with the
//! options wgpu gives it, then by Windows' own `d3dcompiler_47.dll` (FXC), which wgpu uses
//! where there is no `dxcompiler.dll`. FXC unrolls some loops that every other compiler
//! keeps, for minutes, and then refuses them (#10203: error X3511 on the reflection's march,
//! and a flat picture for the player). Windows only: no other system has the compiler.

#![cfg(windows)]

use crate::support::{Compiled, Compiler};
use std::{
    ffi::{c_char, c_void},
    sync::mpsc,
    time::{Duration, Instant},
};

/// `D3DCOMPILE_SKIP_OPTIMIZATION`: loops are unrolled or refused before the optimiser runs,
/// so this keeps the check and leaves out most of its time.
const SKIP_OPTIMIZATION: u32 = 1 << 2;
/// `D3DCOMPILE_ENABLE_STRICTNESS`, which wgpu sets.
const STRICT: u32 = 1 << 11;

/// Time for one shader: about 20 s on a slow desktop [observed: 2026-12-27], with room for
/// a busy machine.
const LIMIT: Duration = Duration::from_secs(300);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}

type D3DCompile = unsafe extern "system" fn(
    *const c_void,
    usize,
    *const c_char,
    *const c_void,
    *mut c_void,
    *const c_char,
    *const c_char,
    u32,
    u32,
    *mut *mut Blob,
    *mut *mut Blob,
) -> i32;

/// `ID3DBlob`: its table holds IUnknown's three functions, then these two.
#[repr(C)]
struct Blob {
    table: *const BlobTable,
}

#[repr(C)]
struct BlobTable {
    unknown: [*const c_void; 3],
    pointer: unsafe extern "system" fn(*mut Blob) -> *const u8,
    size: unsafe extern "system" fn(*mut Blob) -> usize,
}

/// The HLSL wgpu would hand to FXC for `fragment` (Bevy's modules run without the runtime
/// checks: vendored bevy_render render_device.rs).
fn hlsl(compiled: &Compiled) -> String {
    let options = naga::back::hlsl::Options {
        shader_model: naga::back::hlsl::ShaderModel::V5_1,
        fake_missing_bindings: true,
        restrict_indexing: false,
        force_loop_bounding: false,
        ..Default::default()
    };
    let pipeline = naga::back::hlsl::PipelineOptions { entry_point: Some((naga::ShaderStage::Fragment, "fragment".into())) };
    let mut out = String::new();
    naga::back::hlsl::Writer::new(&mut out, &options, &pipeline).write(&compiled.module, &compiled.info, None).expect("HLSL");
    out
}

/// FXC's verdict on a pixel shader: its first error, if any.
fn fxc(source: &str) -> Result<(), String> {
    // SAFETY: the library and function are Windows' own, called as d3dcompiler.h declares
    // them; every pointer outlives the call, and a blob is read only when one was given.
    unsafe {
        let library = LoadLibraryA(c"d3dcompiler_47.dll".as_ptr());
        assert!(!library.is_null(), "d3dcompiler_47.dll is part of Windows");
        let function = GetProcAddress(library, c"D3DCompile".as_ptr());
        assert!(!function.is_null(), "D3DCompile");
        let compile: D3DCompile = std::mem::transmute(function);
        let (mut code, mut messages) = (std::ptr::null_mut(), std::ptr::null_mut());
        let result = compile(
            source.as_ptr().cast(),
            source.len(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            c"fragment".as_ptr(),
            c"ps_5_1".as_ptr(),
            STRICT | SKIP_OPTIMIZATION,
            0,
            &mut code,
            &mut messages,
        );
        if result >= 0 {
            return Ok(());
        }
        if messages.is_null() {
            return Err(format!("0x{result:08X}"));
        }
        let table = &*(*messages).table;
        let text = std::slice::from_raw_parts((table.pointer)(messages), (table.size)(messages));
        let text = String::from_utf8_lossy(text);
        Err(text.lines().find(|l| l.contains("error")).unwrap_or(&text).to_owned())
    }
}

/// The water as a world view draws it, with the reflection's march in it.
#[test]
fn fxc_compiles_the_waters_reflection_march() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    let compiled = compiler.compile("nvforever/water.wesl", &WATER);
    let source = hlsl(&compiled);
    assert!(source.contains("SsrHit ssr("), "the march is in this variant");
    let (done, verdict) = mpsc::channel();
    let start = Instant::now();
    std::thread::spawn(move || done.send(fxc(&source)));
    match verdict.recv_timeout(LIMIT) {
        Ok(v) => assert_eq!(v, Ok(()), "FXC refused the water after {:?}", start.elapsed()),
        Err(_) => panic!("FXC was not done with the water after {LIMIT:?}"),
    }
}

/// The defs the game's water has with 4x MSAA and a depth prepass.
const WATER: [&str; 7] = ["VIEW_TRANSMISSION_TEXTURE", "DEPTH_PREPASS", "MULTISAMPLED", "NVF_WATER_SEEN_BUFFER", "DISTANCE_FOG", "VIEW_PROJECTION_PERSPECTIVE", "SHADOW_FILTER_METHOD_GAUSSIAN"];
