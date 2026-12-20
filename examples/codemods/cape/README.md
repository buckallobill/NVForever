# Cape Physics

Cape Physics is a visual-only code mod for a player cape rig with a contiguous
parented chain named `Cape1` through `CapeN`. The parent of `Cape1` is the
attachment point. The host supplies animated base transforms and the worn model
for the player reference.

The example discovers the loaded chain and reads its model settings on each
eligible visual tick. This picks up new 3D and equipment at the next visual tick
while keeping simulation state in the visual instance. Optional
`NiFloatExtraData` values on the cape model are `stiffness` (default 0.9),
`damping` (0.08), and `gravity` (220 model units per second squared).

The Verlet solver uses world wind, actor velocity, static raycasts, and body
capsules when the rig supplies the pelvis, spine, thigh, and calf anchors. It
clears its overrides in first person, while ragdolled, or beyond 700 model units.

## Build

From this directory, with Rust's `wasm32-wasip2` target installed:

```sh
cargo build --locked --target wasm32-wasip2
```

Copy `target/wasm32-wasip2/debug/cape.wasm` (or the corresponding file under
`CARGO_TARGET_DIR`) as `mod.wasm` next to `codemod.toml` in the code-mod
package. The example needs a visual host adapter and a cape rig. Its host tests
use a synthetic four-bone chain with no game assets.

To run the compiled-component tests, also build the fixture at
`crates/fnv-codemod/tests/fixtures/visual/Cargo.toml` with `--locked --target
wasm32-wasip2`. Set `NVF_CAPE_COMPONENT` and `NVF_VISUAL_FIXTURE_COMPONENT`
to the resulting `cape.wasm` and `codemod_visual_fixture.wasm`, then run from
the repository root:

```sh
cargo nextest run -p fnv-codemod --run-ignored all -E 'test(visual_tests::)'
```

## Authored cape smoke fixture

The smoke cape NIF (`nvf_smoke/cape.nif`) is a procedural, skinned ribbon with
four extra bones attached to the actor's spine. Its root holds the stiffness,
damping and gravity values. It is synthesized on demand rather than tracked in
git: write a standalone copy with `python examples/codemods/cape/make_fixture.py --out PATH`,
or stage a small armor plugin and the NIF in a fresh test home. It writes only
to the requested destination.

Build NVForever with cargo quick --features dev-aids and build the cape
component in place using the steps above. Stage a new home with
python examples/codemods/cape/make_fixture.py --stage-home PATH,
set NVF_SMOKE_CODEMOD_CAPE_HOME to its absolute path, then run
python tools/smoke run --only codemod-cape --exe EXE --data DATA.
The staged armor is equipped by the scenario. The test observes the recorded
bind poses, movement on each of the four bones and restoration in first person.

The engine integration test uses test-component.wasm, a build of this example
with --locked --release --target wasm32-wasip2 and CARGO_PROFILE_RELEASE_STRIP=symbols.
Refresh that file from release/cape.wasm after changing the guest.
