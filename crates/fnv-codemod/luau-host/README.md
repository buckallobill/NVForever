# NVForever Luau Script Host (`luau_host.wasm`)

Standalone `wasm32-wasip2` component implementing the unified Luau host.
It imports the 0.3.1 script world and API 0.4 interfaces including ride-crash, dust, surface, vehicle-motion, vehicle-impacts, vehicle-shot-boxes, radio-audio, item-looks, light-input, crosshair, container-rules, rig-chains, rig-joints, local-rig-colliders, moving-spaces and movement-control.
The manifest version gates Luau modules and individual additions such as
`vehicles.set_crash_tolerance` before sandboxing.

The compiled, stripped release artifact is checked in at
`crates/fnv-codemod/assets/luau_host.wasm` so regular NVForever builds and tests
never require `wasi-sdk` or a C++ cross-compiler.

## Build instructions (`wasi-sdk 34.0`)

These steps are not yet a reproducibility guarantee: the Rust toolchain and
byte-for-byte verification are not pinned. The prebuilt artifacts remain subject
to the owner decision.

Install `wasi-sdk 34.0` (e.g. `C:\path\to\wasi-sdk`) and ensure the
`wasm32-wasip2` Rust target is installed (`rustup target add wasm32-wasip2`).

PowerShell (Windows):

```powershell
$wasi = "C:\path\to\wasi-sdk"
$repo = (Get-Location).Path
$cargoSrc = "$env:USERPROFILE\.cargo\registry\src"
$prefixMap = "-ffile-prefix-map=$cargoSrc=/cargo-registry -fmacro-prefix-map=$cargoSrc=/cargo-registry -ffile-prefix-map=$repo=/nvf-src -fmacro-prefix-map=$repo=/nvf-src"

$env:WASI_SDK_PATH = $wasi
$env:CC_wasm32_wasip2 = "$wasi\bin\wasm32-wasip2-clang.exe"
$env:CXX_wasm32_wasip2 = "$wasi\bin\wasm32-wasip2-clang++.exe"
$env:AR_wasm32_wasip2 = "$wasi\bin\llvm-ar.exe"
$env:CXXSTDLIB_wasm32_wasip2 = "c++"
$env:CXXSTDLIB = "c++"
$env:LUAU_CXXFLAGS = "-fexceptions -fwasm-exceptions -mllvm -wasm-use-legacy-eh=false -fno-strict-float-cast-overflow $prefixMap"
$env:CFLAGS_wasm32_wasip2 = "-fwasm-exceptions -mllvm -wasm-use-legacy-eh=false $prefixMap"
$env:CXXFLAGS_wasm32_wasip2 = "-fexceptions -fwasm-exceptions -mllvm -wasm-use-legacy-eh=false -fno-strict-float-cast-overflow $prefixMap"
$env:RUSTFLAGS = "--remap-path-prefix=$cargoSrc=/cargo-registry --remap-path-prefix=$repo=/nvf-src -L native=$wasi\share\wasi-sysroot\lib\wasm32-wasip2\eh -L native=$wasi\share\wasi-sysroot\lib\wasm32-wasip2 -l static=c++abi -l static=unwind"

cargo build --manifest-path crates/fnv-codemod/luau-host/Cargo.toml --target wasm32-wasip2 --release --locked
Copy-Item crates/fnv-codemod/luau-host/target/wasm32-wasip2/release/nvforever_luau_host.wasm crates/fnv-codemod/assets/luau_host.wasm -Force
```

`-fno-strict-float-cast-overflow` is needed: without it a table lookup misses every
whole-number key outside an `int`'s range, form ids from `0x80000000` up included.
