# Hello code mod

Install the guest target with `fnvtool codemod doctor --install`, then run
`fnvtool codemod build` from this folder. The command writes `mod.wasm`
and validates it against `codemod.toml`.

The guest logs a greeting during initialization using the code-mod ID,
version, simulation time, and a random number from the host. It registers
`Hello_Add a b` and stores the number of successful calls in the save. After
loading a save, its `game-loaded` log reports the restored counter. The call log
shows both that saved counter and the number of calls to the current instance.

To run the game smoke, build this example in place and set
`NVF_SMOKE_CODEMOD_HELLO=1` when running `codemod-hello` with the smoke runner.
Use `fnvtool codemod watch . --once` for a non-interactive build and check,
or `fnvtool codemod package .` to make a mod-manager ZIP in the parent directory. Use `--out` for a different
location outside the input directory.

To create a standalone project with the same guest, run
`fnvtool codemod new <id>`.
