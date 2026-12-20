# Bounty

Build the component with `cargo build --locked --target wasm32-wasip2 --release`
and place the resulting `bounty.wasm` in the package as `mod.wasm` alongside
`codemod.toml` and `config.toml`. Enable the package and grant its declared
permissions.

The damage hook reads `damage_multiplier`. The hit handler awards a cap when
the player deals more damage than `cap_threshold`. To override either setting,
put it in the `[bounty]` section of `codemods.ini` in the game home directory.
