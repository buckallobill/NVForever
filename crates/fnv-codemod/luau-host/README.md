# NVForever Luau Script Host (`luau_host.wasm`)

Standalone `wasm32-wasip2` component implementing NVForever's unified Luau script
host for `.lua` and `.luau` code mods (`runtime = "luau"` or `runtime = "script-host"`).
The manifest API version selects the bindings, including the 0.3.1 extensions.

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
$env:LUAU_CXXFLAGS = "-fno-strict-float-cast-overflow -fexceptions -fwasm-exceptions -mllvm -wasm-use-legacy-eh=false $prefixMap"
$env:CFLAGS_wasm32_wasip2 = "-fwasm-exceptions -mllvm -wasm-use-legacy-eh=false $prefixMap"
$env:CXXFLAGS_wasm32_wasip2 = $env:LUAU_CXXFLAGS
$env:RUSTFLAGS = "--remap-path-prefix=$cargoSrc=/cargo-registry --remap-path-prefix=$repo=/nvf-src -L native=$wasi\share\wasi-sysroot\lib\wasm32-wasip2\eh -L native=$wasi\share\wasi-sysroot\lib\wasm32-wasip2 -l static=c++abi -l static=unwind"

cargo build --manifest-path crates/fnv-codemod/luau-host/Cargo.toml --target wasm32-wasip2 --release --locked
Copy-Item crates/fnv-codemod/luau-host/target/wasm32-wasip2/release/nvforever_luau_host.wasm crates/fnv-codemod/assets/luau_host.wasm -Force
```

Keep `-fno-strict-float-cast-overflow` in both C++ flag sets. Luau uses a cast and
comparison to recognize integer table keys. Assuming the cast always fits can
make lookups miss keys such as `0xFF000000`.
