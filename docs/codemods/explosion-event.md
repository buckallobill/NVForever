# The `explosion` event

Tells a code mod of every explosion: grenades, mines, charges, missiles, barrels, a script's own.
It does not matter whether anything was hurt, which is where it differs from
`combat.on_pre_damage`: that one runs only when an explosion damages an actor.

- Sent once per explosion, on the host. A co-op guest's own explosions are included. A guest's
  game sends none.
- `point` and `radius` are game units, as in `vehicle-hit`.
- `damage` and `force` are the explosion record's, before distance, armour and perks. Work out
  what reaches your object from its distance to `point`.
- `weapon` and `shooter` are 0 when there is none. A guest's explosion has no `weapon`.
- Permission: `events`. A mod that does not subscribe costs nothing.

## Luau

```lua
function on_init()
    events_v02.subscribe("explosion")
end

function on_event_v02(kind, blast)
    if kind == "explosion" then
        log.info("boom of " .. blast.damage .. " by " .. blast.shooter_key)
    end
end
```

Use `shooter_key`, not `shooter`, as a table key: ids above 2^31 are not found again as number
keys. The whole example is [`examples/codemods/blast-report`](../../examples/codemods/blast-report).

A mod that must also run on a game without the event keeps `combat.on_pre_damage` for that case,
and uses one of the two, never both, so an explosion is not counted twice:

```lua
local ok, subscribed = pcall(events_v02.subscribe, "explosion")
if not (ok and subscribed == true) then
    combat.on_pre_damage(function(e) --[[ e.damage_kind == "explosion", e.blast_center ]] end)
end
```

## Rust

```rust
use nvforever_codemod::v02::{events_v02, ExplosionInfo};

fn init() -> Result<(), String> {
    events_v02::subscribe_explosion(true).map_err(|e| format!("{e:?}"))
}

fn on_explosion(blast: ExplosionInfo) {
    // blast.point, blast.radius, blast.damage, blast.weapon, blast.shooter
}
```

The whole example is [`examples/codemods/blast-report-rust`](../../examples/codemods/blast-report-rust).
