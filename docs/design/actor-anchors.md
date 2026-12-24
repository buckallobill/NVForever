# Attaching an actor

The `attachments` module requires `actors.attach` in the manifest and in any
separate script permission list. A rig also requires API 0.3 or later and
`anim.rig`. Only the world host creates attachments. The host sends resolved
poses and releases on the vehicle seat channel with the host's world or interior
ID. Guests ignore other spaces, clear old seats on travel and map player IDs to
their local stand-ins. Camera settings stay local.

```lua
local h, err = attachments.attach_actor({
    actor = actor_id,
    anchor = { rig = rig, bone = "seat" },
    local_offset = { x = 0, y = 0, z = -40 },
    exit_offset = { x = 90, y = 0, z = 12 },
    gunner = true, yaw_limit = math.pi / 2, pitch_limit = math.pi / 3,
    camera_smoothing = 0.08,
})
if not h then error(err.message) end
-- Later, while seated
assert(attachments.update_attachment(h, { first_person = true }))
-- On leaving
local landing, failure = attachments.detach_actor(h)
if failure then error(failure.message) end
```

Use exactly one anchor. `{ref = id}` follows an enabled world reference.
`{vehicle = handle, seat = 0}` reserves a zero-based vehicle slot and uses
its position and exit defaults. Omit `bone` to use the rig root. A bone
uses its evaluated world orientation after animation and IK. Supply offsets
in game units along the anchor's axes, with no extra scale factor.
`actor_offset` replaces `local_offset` for this occupant. `local_rot` is an
optional XYZW quaternion. Both offsets, rotation, exit and camera options
can be patched. Omitted fields retain their values.

The seat holds the actor's feet. A local player retains the normal body and
weapon animation paths. Use a pose claim for custom joints, including a
straddle. The optional `pose` label is returned with transitions. The value
`"sit"` selects the chair clip for drawn NPCs and remote stand-ins. Other
labels leave joint control with the mod. Set `gunner = true` for aim and
fire. Angular limits are radians. Leave `first_person` unset to preserve
the player's choice. A forced perspective is restored on release. Third-person
smoothing uses seconds (0–10), before normal camera collision queries. Zero
disables damping. First person remains at the body eye. Visual geometry
without physics shapes cannot block those queries.

Each handle belongs to one mod generation, up to 32 per owner. Gameplay
commands commit together. Poll `attachments.take_events()` for the owner's
last 128 transitions. Each has `kind` (`"attach"` or `"detach"`), `actor`,
`position`, `reason` and optional `pose`. Wait for `"attach"` before assuming
the slot was acquired. A rejected reservation or missing anchor may yield
only a detach. Releasing the handle with `mod_scope.release_handle(h)`,
retiring the owner, removing or inverting the anchor, or crossing an optional
downward `fall_speed` in game units per second ends the hold. Release
explicitly when finished. Lua garbage collection does not retire engine handles.

Detach checks the requested exit, its mirror, behind, above and the original
position for dry walkable support and capsule clearance. An explicit
`exit_offset` overrides the seat default. `safe_drop = false` skips checks.
The immediate result is the queried point when available. A nil point with
no error means no point was available synchronously. Physics rechecks on
commit and the detach event reports the actual position. With no valid
support, the actor is released at the last seat and falls normally.
`ragdoll = {impulse = {x = 0, y = 0, z = 80}}` requests the game's knockdown
and recovery with this world-space velocity increment. Omit the impulse to
inherit anchor motion alone. Set `carry_velocity = false` to suppress that
motion. Ordinary exits clear velocity.

The WIT module uses an opaque generation-checked token for this handle and a
rig token for the rig variant. This keeps the existing shared handle enum
compatible with earlier components.
