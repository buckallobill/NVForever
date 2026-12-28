//! Track the guard's original String buffer separately from the recorder's clone.
use bevy::render::diagnostic::{DiagnosticsRecorder, RecordDiagnostics};
use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

struct WatchName;

#[global_allocator]
static ALLOCATOR: WatchName = WatchName;
static NAME: AtomicPtr<u8> = AtomicPtr::new(ptr::null_mut());

// SAFETY: Forward all operations to System unchanged. Never dereference the watched pointer.
unsafe impl GlobalAlloc for WatchName {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if NAME.load(Ordering::Relaxed) == ptr {
            NAME.store(ptr::null_mut(), Ordering::Relaxed);
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[test]
fn ending_a_pass_frees_its_owned_name_without_a_recorder() {
    let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
    let recorder: Option<&DiagnosticsRecorder> = None;
    let mut name = String::from("fullscreen_material_pass<ImageSpaceGrade>");
    NAME.store(name.as_mut_ptr(), Ordering::Relaxed);
    let span = recorder.pass_span(&mut pass, name);
    span.end(&mut pass);
    assert!(NAME.load(Ordering::Relaxed).is_null(), "pass name leaked");
}
