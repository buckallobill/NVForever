# wasmtime-internal-fiber 51.0.2 (Apache-2.0 WITH LLVM-exception): one change

The published crate (crates.io archive SHA-256
`98e4b3044447d281eee7c7525622b8ab0c8ca5e26dcd412238c3c3c5811ba782`), used through
`[patch.crates-io]` in both `Cargo.toml` and `engine/Cargo.toml`. Only `src/windows.rs` differs,
marked `NVForever patch`; the crate's own `Cargo.lock` is left out.

Every call into a code mod runs on a fiber, whose closure is boxed. On Windows `fiber_start`
moved the closure out of its box and kept the empty box until the function's end. It ends by
switching to the parent fiber and never returns, so the box was never freed: one block of about
90 bytes for every call [observed: a heap log of a game with the horse mods, 84,000 such blocks
in 5 to 10 minutes; the published source alone, 50,000 calls, 50,000 blocks kept and 4.9 MB more
private memory, with the change none]. The closure now leaves its box at once.

Test: `crates/fnv-codemod/tests/calls_keep_no_memory.rs`; it can only fail on Windows. Drop the
patch when wasmtime frees the box itself.
