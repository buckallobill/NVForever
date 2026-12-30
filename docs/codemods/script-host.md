# Script Host authoring

Use an NVForever build and `fnvtool` that ship the bundled script host, plus
a plain text editor. Copy [hello-script](../../examples/codemods/hello-script/)
to a folder named `hello-script`. For the first run, keep the manifest ID
`hello-script` and `function-prefix = "HelloScript_"`. The example registers
`HelloScript_Add` in `main.lua`. Keep these runtime settings.

```toml
api = "0.1"
runtime = "script-host"
scripts = ["main.lua"]
permissions = ["events", "script.functions", "save"]
script-permissions = ["events", "script.functions", "save"]
```

Write UTF-8 Luau/Lua (`.luau` / `.lua`) scripts.
Set `runtime = "luau"` or `runtime = "script-host"` (both select the bundled
Luau host). List additional scripts in the order they
should load. Use forward slashes for paths within the package. A package can list 32 scripts
with up to 128 KiB per file and 512 KiB total. IDE type declarations ship alongside the
bundled host (`crates/fnv-codemod/assets/nvforever.d.luau`), and
`fnvtool codemod init <id> --runtime luau` (or `--api <VERSION>` for `0.1`,
`0.2`, `0.3`, or `0.3.1`, defaulting to the latest supported version `0.3.1`
[design]) scaffolds a starter project with them.
Declare the capability tokens your script needs in `script-permissions = [...]`
matching `permissions = [...]`: any declared capability missing from `permissions`
(or unapproved in `codemods.ini`) fails load before `on_init()` runs, and runtime
permission checks remain active per call. API `0.1` is frozen; APIs `0.2` and `0.3`
are unstable until a named release freezes them.

1. Run `fnvtool codemod check <folder>` to check manifest fields (including
   `script-permissions` against `permissions`) and compile Luau syntax in the
   bundled component before `init`.
2. For development, run NVForever with `--codemod <absolute-folder>`. For
   installation, copy the folder to `<NVForever-home>/codemods/<id>/` or run
   `fnvtool codemod package <folder>` and install the ZIP with Mod Organizer 2.
   `package` refuses the game's own files (see [the Rust SDK guide](rust-sdk.md)).
3. Enable the mod and approve the permissions. For the unchanged example,
   load a game and look for `codemod[hello-script]: Hello from Lua`. Run
   `HelloScript_Add 2 3` in the console to get `5`. Its call count follows
   the save. Use `fnvtool codemod list` to inspect discovery.

For a larger example on `api = "0.3.1"`, read
[bunker-rounds](https://github.com/LootJunkieAzza/NVForever-Codemods/tree/main/mods/bunker-rounds). It is a round-based zombie
mode that builds its map at run time from the game's own pieces, in a Zero-ESP interior
with baked navmesh. It uses spawned creatures under AI orders, a key bound by the mod and
HUD prompts.

After the example works, set your mod's ID, name, author, and description.
Rename the folder to match the new ID. If you change `function-prefix` to
`MyScript_`, register `MyScript_Add` in `main.lua` and run
`MyScript_Add 2 3` in the console.

## Lua callbacks and values

Write only the callbacks your mod needs. Top-level statements run in script
list order before `on_init()`. Put registrations and subscriptions in
`on_init()`.

- `on_event(kind, data)` gets a hyphenated event name such as
  `"game-loaded"` and a table with the event's fields. Multiword field names
  use underscores. For example, a hit includes `data.target`,
  `data.attacker`, and `data.damage`.
- `on_call(id, args, context)` receives the integer ID from
  `script.register_function`, a 1-indexed argument array with its count in
  `args.n`, and the caller's `calling_ref`, `self_ref`, and `unit`.
  Return `nil`, a number, UTF-8 text, or a form value as `{form = id}`.
- `on_hook(kind, data)` receives a hyphenated hook name and `data.base`
  plus the applicable context fields. A `"barter-price"` hook receives
  `vendor`, `item`, and `buying`. Return a number for the next hook or
  `nil` to keep the current value.
- `on_config_changed(key)` receives the key changed by NVForever.

Luau runs in sandbox mode (`table`, `string`, `math`, `bit32`, `utf8`, `buffer`, `pairs`,
`ipairs`, `next`, `pcall`, `xpcall`, `select`, `unpack`, `assert`, `error`, `type`, `typeof`,
`tostring`, `tonumber`) with `math.random` routed through the mod's deterministic host RNG
and wall-clock/OS/I/O globals removed. Use `random.next_u32()` or `random.next_f32()` for
the mod's deterministic random stream.

Under APIs 0.3 and 0.3.1, Luau exposes `coop_net`, `world_builder`, `render_fx`,
`mod_interop`, `anim_ik`, `ui_menus`, `world_sim`, and `events_v03` plus
callbacks `on_event_v03(kind, data)` and `on_interop_call(caller, fn_name, payload)`.
Launch with `--codemod-dev` for live hot-reload. Press `F8` when it is unbound in
Controls to open DevTools and use the sandboxed
Luau REPL. After installing, updating or switching a mod outside the game, press
**Refresh code mods** there (or your refresh key); see the
[API 0.3 authoring guide](api-0.3.md).

## Host bindings and permissions

Declare the capability tokens your package needs in `codemod.toml` under
`script-permissions = [...]` alongside the granted `permissions = [...]`.
`fnvtool codemod check`, session load, and `codemod reload` check every
declared capability in `script-permissions` against `permissions` before
initializing the mod or retiring an active guest on reload, failing with a
diagnostic naming any missing permission. Installed mods still require matching
approval in `codemods.ini` (`[CodeMods]` and `[CodeModPermissions]`), while
`--codemod` loads the explicit development folder directly. Because Luau is
dynamic and NVForever does not scan arbitrary Lua source, undeclared dynamic
calls are not preflighted at load and remain enforced per call at runtime in the
mod's store (`Denied: permission <token> is required`; this is not equivalent to
Wasm link-time import completeness).

- Log with `log.info(text)` and `log.warn(text)`. The same text again is written
  three times, then only counted: the log says when it came 10, 100, 1000 times and
  so on (#10443). A warning or error, a script error included, that comes 10 times
  tells the player once that the mod is not working. The first
  `attempt to index nil with 'name'` gets a line saying what the API knows of `name`:
  a global installed only at a newer API than the manifest declares, or a member of
  `os`, `io` or `debug`, which mods do not have.
- Request `save` for `storage.get(key)`, `storage.set(key, bytes)`, and
  `storage.remove(key)`. Lua strings hold the bytes. A missing key yields
  `nil`.
- Request `config` for `config.get_int`, `get_float`, `get_bool`, and
  `get_text`. Each takes a key and returns its value or `nil`. Declare
  the keys in `config.toml` using the [config schema](../design/code-mods.md#89-config).
- Request `script.functions` for
  `script.register_function(name, parameters, return_kind)`. Each entry
  in `parameters` is a table with `name`, `kind`, and optional
  `optional = true`. Use the manifest's `function-prefix` at the start
  of the name. Kinds are `int`, `number`, `form`, `ref`, `text`,
  `actor-value`, and `any`.
- Request `events` for `events.subscribe(kind, subject, form)` and
  `events.unsubscribe`. Leave the optional ID filters as `nil` to
  subscribe to all instances of an event kind.
- Request `hooks` for `hooks.register(kind)`. Hook callbacks can read
  permitted data and return an adjusted value. Mutations and random
  draws are forbidden during hooks.
- Request `ui` for `ui.show_message(text)`. With `api = "0.4"` also
  `ui.show_message_box(text, buttons)`, `ui.set_text(path, value)`,
  `ui.set_float(path, value)`, and `ui.get_float(path)`
  ([API 0.4](api-0.4.md#12-forms-and-ui-calls-new-to-luau)).
- [design] Request `ai.control` for `ai_patrols.set_aggression`. Pass the
  `ref_id` returned by `content.spawn_world_ref` (requires `content.define`).
  The layer follows the alias to the live actor and ends when its owner retires.
  Check the returned result and error. A successful `pcall` alone does not
  establish that the host accepted a command. Once the spawn is live, `actors.set_av` accepts
  the same `ref_id`. Aggression changes do not cancel forced combat or erase grudges.
- Request `game.read` for read operations on `globals`, `quests`,
  `actors`, `inventory` and `refs` (`refs.position(id)` and the rest, #8681), and for `forms.resolve(plugin, local_id)`
  and `forms.by_editor_id(name)`. Request `game.write` for operations
  such as `globals.set(id, value)`, `quests.set_stage(id, stage)`,
  `actors.set_av(id, av, value)`, `refs.set_position(id, {x, y, z})` or
  `inventory.add(holder, item, count)`.
  Member names follow the [WIT interfaces](../../schemas/codemod/wit/world.wit)
  with underscores in place of hyphens. `forms.value(id)` constructs a
  tagged form value for passing through the script boundary. With
  `api = "0.4"` also `forms.name(id)`, `forms.editor_id(id)`,
  `forms.form_type(id)`, and `nvf.forms_v04.apparel(id)`
  ([API 0.4](api-0.4.md#11-apparel-stats-forms-v04-gameread)).
- `script.call` reaches vanilla gameplay functions, other code mods' functions,
  and [a short list of extender functions](../design/code-mods.md#85-script-calling-and-adding-script-functions).
  Any other extender function answers `NotFound`.

Each mod runs in a separate Wasmtime store. It sees only the script files
supplied at load and uses its own settings, permissions, storage, and
random stream. There are no Lua filesystem, network, system clock, or
external package APIs. An infinite loop consumes the same Wasmtime fuel
budget as other gameplay code. Use the run log to diagnose syntax errors,
permission failures, and fuel exhaustion.

### Luau reference access

[design] Luau exposes the WIT `refs` interface directly. Use `refs.position(id)`
with `game.read` and `refs.place_at(base, at, count)` with `game.write`.
After the engine creates a reference at its next sync, `refs`, `actors` and
`inventory` accept the `ref_id` from `content.spawn_world_ref` (#8461).
The owner can also [queue equipment changes before
placement](api-0.3.md#equipping-a-spawned-actor).
API 0.4 tables such as `nvf.events_v04` and `nvf.world_builder_v04` are fields of `nvf`.

### Reading an item before a trade

In API 0.3 and later with `game.read`, use `local weight = forms.weight(id)` for one unit and
`local flags = forms.keywords_or_flags(id)` for a sorted list. For example,
`if table.find(flags, "Quest Item") then return end` leaves a quest item alone.
Read the weight and flags during gameplay and cache them for audio callbacks.
Calling either form import during audio traps and disables the mod's audio callbacks.
Look for `Weapon` or `Armor` before moving an item whose condition matters.
An unknown form gives nil for weight and an empty list for flags.
In 0.4, `forms.name(id)` reads the display name. `forms.value(id)` wraps the ID for a script call.
