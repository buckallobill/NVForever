# Collision on a skinned rig

Use `nvforever:api/rig-collision@0.2.0` with `world.collide`. The extension is imported by the 0.2 and later worlds. Creating a skinned rig also needs API 0.3 or newer and `anim.rig`. Only the world host may change collision. Pass the token of a live skinned rig owned by the calling mod instance. Luau accepts the handle directly.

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

Offsets and dimensions use game units. Apply any desired model scale in the mod. A missing bone field selects the root. An unresolved named joint contributes no shape that frame. The sampled joint or root rotates the center offset. Optional `local_rot` is an XYZW quaternion applied to the shape around its center. Each offset component has magnitude at most 100000. Dimensions must be finite and between 0.01 and 4096 inclusive.

| Kind | Required dimensions |
| --- | --- |
| sphere | radius |
| box | half_extents along the three local axes |
| capsule | radius and half_height along local Z, excluding the rounded ends |

The default `actors` blocks character movement. `world-only` enables rigid-body contacts and excludes characters. `all` enables both. Kinematic bodies follow the evaluated pose, including clip interpolation, joint overrides and IK. The mod still sweeps its own movement against scenery. Projectile and camera queries do not use these primitives. Targeting rays retain the existing root proxy.

Co-op sends complete resolved shapes on the reliable seat stream at the vehicle pose cadence. Each rig has a session ID independent of the handle. Each packet fits the 1024-byte action limit even with 16 boxes and 64 exclusions including riders. Guests accept host samples only, translate peer IDs, interpolate each primitive and expire stale frames after one second. The host sweeps the simulated stand-in between network positions in the same cell. This does not rewrite a peer's input stream or its independently drawn puppet.
