//! A call into a code mod leaves nothing allocated. On Windows wasmtime's fibers kept one block
//! of about 90 bytes for every call, some hundred a second in play (`vendor/wasmtime-internal-fiber`).
//! A test program of its own: it counts every allocation.

use std::alloc::{GlobalAlloc, Layout, System};
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicI64, Ordering};
use std::task::{Context, Poll, Waker};

struct Counting;

static HELD: AtomicI64 = AtomicI64::new(0);

// SAFETY: every call goes to the system's allocator as it came.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HELD.fetch_add(1, Ordering::Relaxed);
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        HELD.fetch_sub(1, Ordering::Relaxed);
        System.dealloc(at, layout)
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn finish<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..100 {
        if let Poll::Ready(done) = future.as_mut().poll(&mut cx) {
            return done;
        }
    }
    panic!("the call never ended");
}

#[test]
fn a_thousand_calls_hold_no_more_than_ten() {
    let engine = wasmtime::Engine::default();
    let wasm = wat::parse_str(r#"(module (func (export "add") (param i32) (result i32) local.get 0 i32.const 1 i32.add))"#).unwrap();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = finish(wasmtime::Instance::new_async(&mut store, &module, &[])).unwrap();
    let add = instance.get_typed_func::<i32, i32>(&mut store, "add").unwrap();
    let mut call = |times: i32| {
        for n in 0..times {
            assert_eq!(finish(add.call_async(&mut store, n)).unwrap(), n + 1);
        }
        HELD.load(Ordering::Relaxed)
    };
    let after_ten = call(10);
    let after_more = call(1000);
    // The test runner has a thread of its own that may allocate meanwhile.
    assert!(after_more - after_ten < 50, "{} blocks kept by 1000 calls", after_more - after_ten);
}
