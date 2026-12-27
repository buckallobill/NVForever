//! Count live blocks in a separate test binary. On Windows each async call used
//! to leak the allocation holding the fiber's entry closure.
#![cfg(windows)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::task::{Context, Poll, Waker};

struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);

#[global_allocator]
static ALLOCATOR: Counting = Counting;

// SAFETY: Forward the original layouts and pointers unchanged to System.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(1, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(1, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn finish<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..100 {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
    }
    panic!("guest did not finish");
}

#[test]
fn async_calls_do_not_retain_a_block_per_fiber() {
    let engine = wasmtime::Engine::default();
    let wasm = wat::parse_str(r#"(module (func (export "tick")))"#).unwrap();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = finish(wasmtime::Instance::new_async(&mut store, &module, &[])).unwrap();
    let tick = instance.get_typed_func::<(), ()>(&mut store, "tick").unwrap();
    let mut call = |count| {
        for _ in 0..count {
            finish(tick.call_async(&mut store, ())).unwrap();
        }
        LIVE.load(Ordering::Relaxed)
    };

    let warm = call(10);
    let retained = call(1000) - warm;
    // Allow a few unrelated allocations by the test harness.
    assert!(retained < 50, "{retained} blocks retained by 1000 calls");
}
