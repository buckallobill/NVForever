# Collision on a skinned rig

Use `nvforever:api/rig-collision@0.2.0` with `world.collide`. The extension is imported by the 0.2 and later worlds. Creating a skinned rig also needs API 0.3 or newer and `anim.rig`. Only the world host may change collision; for a rig only the own player bumps into, on a guest too, see `set_local_rig_colliders` in [the 0.4 API](../codemods/api-0.4.md). Pass the token of a live skinned rig owned by the calling mod instance. Luau accepts the handle directly.

```lua
local ok, err = rig_collision.set_rig_colliders(rig, {
    shapes = {
        {kind="box", local_offset={x=0,y=0,z=25}, half_extents={x=50,y=80,z=25}},
        {kind="sphere", bone="boom", local_offset={x=0,y=0,z=10}, radius=12},
    },
    collides_with="actors",
    ignore={},
})
if not ok then error(err.message) end
-- Later, replace the whole set with another set call, or remove it.
assert(rig_collision.clear_rig_colliders(rig))
```

Each mod can make eight rigs solid. A set takes 1–16 shapes and up to 32 nonzero actor reference IDs to ignore. Attached actors are excluded automatically on their own rig. Clearing is idempotent for a live rig. Releasing or destroying the rig or retiring the owner removes its shapes on the next physics synchronization. Changes participate in the mod transaction.

## The box every spawned rig has

A rig gets one upright box, sized from the model at rest (bind pose for skinned parts) times the rig's scale, and turned with the rig's heading; a tilt only widens it. It is a target for weapon fire only: shots and swings stop on it and NPCs walk round it, but it stops no body, sweep or overlap, makes no contacts, and every other ray (activation, prompts, sight, camera, a mod's probes) passes it. A mod that wants the rig solid gives it shapes of its own. A shot from inside the box does not meet it, and while a character or living actor is in it none does, so it cannot shield a rider. A model with no vertices gets 48 by 48 by 128 units times its scale, the scale held between 0.25 and 4. The same size decides a mounted rig's use range.

## Sizes of the shapes a mod sets

Offsets and dimensions use game units. Apply any desired model scale in the mod. A missing bone field selects the root. An unresolved named joint contributes no shape that frame. The sampled joint or root rotates the center offset. Optional `local_rot` is an XYZW quaternion applied to the shape around its center. Each offset component has magnitude at most 100000. Dimensions must be finite and between 0.01 and 4096 inclusive.

| Kind | Required dimensions |
| --- | --- |
| sphere | radius |
| box | half_extents along the three local axes |
| capsule | radius and half_height along local Z, excluding the rounded ends |

The default `actors` blocks character movement. `world-only` enables rigid-body contacts and excludes characters. `all` enables both. Kinematic bodies follow the evaluated pose, including clip interpolation, joint overrides and IK. The mod still sweeps its own movement against scenery. Projectile and camera queries do not use these primitives. Targeting rays retain the existing root proxy.

Co-op sends complete resolved shapes on the reliable seat stream at the vehicle pose cadence. Each rig has a session ID independent of the handle. Each packet fits the 1024-byte action limit even with 16 boxes and 64 exclusions including riders. Guests accept host samples only, translate peer IDs, interpolate each primitive and expire stale frames after one second. The host sweeps the simulated stand-in between network positions in the same cell. This does not rewrite a peer's input stream or its independently drawn puppet.
