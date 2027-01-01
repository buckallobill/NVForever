# Hearing a blast

With API 0.2 and the `events` permission, subscribe once to hear a blast even if
it misses every actor. A blast that hits several actors still emits one event.
A water splash adds no second event. Without a subscription the queue skips it.

```luau
function on_init()
    assert(events_v02.subscribe("explosion"))
end

function on_event_v02(kind, blast)
    if kind == "explosion" then
        log.info("Blast radius " .. blast.radius .. " from " .. blast.shooter_key)
    end
end
```

Use `events_v02.unsubscribe("explosion")` to stop. Compiled guests call
`events_v02::subscribe_explosion(true)` and implement `on_explosion(ExplosionInfo)`.
[design] A missing or incompatible `on-explosion` export only causes an error
when the guest tries to subscribe. Older components can still load and use
other events.

In co-op only detonations simulated by the host emit this event.
Guest effect reports and replayed effects never emit it.

- `point` and `radius` use world game units. `damage` and `force` describe the
  blast before per-target falloff and armour.
- `explosion` identifies the explosion record. `weapon` and `shooter` are
  separate IDs, zero when unknown.
- A mod projectile with a positive impact radius reports its impact once.
  It has no explosion record, weapon or force, so those fields are zero.
- Use the decimal string `shooter_key` for Luau table keys, including high IDs.

For a decision about one actor, see [pre-damage positions](api-0.3.md#pre-damage-positions).
