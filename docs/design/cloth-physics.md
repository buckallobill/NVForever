# Native cloth physics

Status 2026-12-12. Design for review. Issue #7503.

[hypothesis] NVForever can add subtle wind and movement response to loose
fabric already present in base-game meshes. Outfit hems lag behind turns.
Tents bow between ties, and flags, banners, curtains and awnings move at
their loose edges. Body attachments and scenery supports stay put.

The feature generates render rigs from installed vanilla data. It ships
no meshes, records or physics sidecars. Cloth affects presentation only.
Gameplay collision, animation state, saves and network state retain their
existing owners.

[documented] Follow the evidence and provenance rules in
[CONTRIBUTING.md](../../CONTRIBUTING.md). The prior sources cited below
document NVForever's implementation. Historical play checks are reported
as such, and new admission rules and tuning are [hypothesis] until tested.
Keep asset surveys and captures private. Use synthetic data in unit tests.

## Prior work and what is reused

[design] NVForever already has its own position-based cloth solver, an
auto-rigging generator and their Bevy wiring, written for the stopped
upstream PR #5273 (which read the NV SMP Physics mod's files). That code
is NVForever's own, with no mod or extender code in it. This feature
moves it to `engine/nvforever/src/cloth/` (`solver.rs`, `gen.rs`,
`mod.rs`), keeps the parts that need no mod data and deletes the rest.
Components, diagnostics and settings use cloth names. Below, "#5273"
names that code as it stood before the move.

The #5273 desktop checks covered a duster at rest, running and in strong
wind, and the stay-rigid smoke. They were run with mod content in the
load order, so they do not establish vanilla-only admission or a native
strength default. Vanilla behaviour is checked afresh (see Verification).

### Keep as-is

[design] From the #5273 `solver.rs`, retain the numerical behavior
of `Bone` and `Bone::driven`, `LinkKind::{Joint, Spring}`, `Link`,
`Capsule::closest`, `Rig::new`, `Rig::dynamic_count`, `substeps` and
`State::{reset, carry, step}`. Keep the integration, projection, rotation
reconstruction and reset tests. Clean up source comments that refer to
external format fields.

[design] From the #5273 `gen.rs`, retain `GenParams`, `GenBone`,
`Generated`, `Shape`, the actor path through `generate`, its smooth
attachment fade and `top4`. The drape and head-anchor inputs assembled in
`rig_generated` in the #5273 `mod.rs` are the starting points for
vanilla selection. Treat the `DRAPE` and `HAIR` presets as starting
calibration. Validate them on vanilla candidates before setting defaults.

[design] From the #5273 `mod.rs`, retain the vanilla skeleton lookup
in `lower_index`, the CPU readers `mesh_positions` and `mesh_weights`,
`BodyCapsule` and the rest clearance calculation in `fit_capsules`.
Retain `cloth_held` and
the gather, independent solve, and writeback structure of `simulate`.

At worn-rig creation, sample the original CPU skin of the candidate and
the actor's other skinned body draws under the same skeleton root. Skip
cap shapes, repeated material layers and vertices receiving generated
weights on the candidate. Map each vertex's strongest positive joint
through its own draw palette. Transform it into skeleton bind space with
that joint's bind world matrix times its inverse bind pose.

For each segment, take vertices dominated by the starting bone whose
axial projection lies between the endpoints. Use the nearest-rank 95th
percentile of perpendicular distance as the radius in rig units. This
includes fitted clothing and limits the influence of isolated protrusions.
Keep the original radius when there is no usable positive estimate or
the segment has zero length, including the skull sphere. Fit once per
rig so actors sharing a generated binding can wear different body parts.

### Keep with changes

- [design] the #5273 `mod.rs` registers `SmpPhysicsPlugin` and
  chains `rig_candidates` and `simulate` after transform propagation and
  before bounds calculation. Rename it `ClothPlugin`. Keep the ordering.
  Make `rig_candidates` consume vanilla candidates and cap its work.
  Retain `SmpNone` as a renamed rejection marker scoped to the current
  draw generation. Adapt `in_view` for placed-object bounds as well as
  the prior actor sphere.
- [design] `rig_generated` appends generated joints and inverse binds,
  creates a derived mesh with skinned bounds, and gives each instance its
  own child joints. Keep that path and its `GeneratedMesh` tuple. Add
  admission validation, original binding for restoration and a second
  input path for placed panels. Rename `SmpRig` and `SmpCache`. Retain
  the per-instance solver state and job snapshot. Replace cache-backed
  settings with native settings and drop XML-only state.
- [design] Keep `mesh_cache_key` keyed by **(drawn source mesh,
  skeleton binding)**, as the later #5273 fix had it.
  The reference uses the mesh asset ID and prepared skeleton identity.
  Two layers can share a generated mesh when both inputs match. Two
  skeletons must get distinct entries. Use a lifetime-safe identity for
  the skeleton and an equivalent binding identity for static cloth.
  Share only compatible generations and anchor recipes.
- [design] #5273 left an unpruned-cache follow-up for per-NPC morphed
  handles. The copied `rig_generated`
  attempts stale-source pruning on insertion. That still leaves cleanup
  dependent on a later miss and asset lifetime. Keep a follow-up for
  explicit, bounded reclamation on unload and replacement. Check rapid
  NPC and cell churn before enabling the feature by default.
- [design] In the #5273 hooks, reuse the `actor.rs`
  `PartShape::inverse_binds` and `PreparedPart::path` metadata.
  Extend the path with resolved base-game provenance. Replace
  `SmpCandidate` and `smp_candidate` with a native candidate and
  classifier. Keep the `spawn_parts` handoff of shape identity,
  skeleton, attachment and drawn CPU mesh. Carry slot context from the
  resolved wearing path.
- [design] Keep `PartUse::meshes` as optional pairs of render handle
  and CPU mesh. Keep `FaceGenCache::morph` returning those pairs,
  `player_body.rs` reading them in `part_mesh` and carrying the cut CPU
  mesh in `build_rig`, and `lips.rs::rig` selecting the handle from the
  pair. Preserve the existing consumers' ownership when a draw is
  replaced. Adapt the `main.rs` plugin registration to the native name.
- [design] FaceGen gives each NPC its own morphed copy of a head-attached
  mesh. Rigging the prepared, unmorphed CPU mesh for such an NPC showed a
  gap in #5273, because the rig drew the unmorphed shape. **Rig the drawn morphed CPU copy.**
  The same rule covers head meshes and partition replacements. Use
  prepared CPU data only when it is the draw's actual source. The prior
  extracted-asset regression test documents why the render handle alone
  is insufficient. Exclude active morph routes until composition is
  verified.

### Drop

[design] The reference's mod branches are in the #5273 `mod.rs`
and the #5273 hooks. Drop `xml.rs`, `ini.rs`, `rig_from_xml`,
`SmpSettings`, `INI_PATH`, system XML lookups and their cache. Omit
`SmpExtra`, `SMP_XML_EXTRA`, the mod bone lists and parsers,
`is_smp_proxy` and mod proxy filtering. Remove the mod-specific item path checks. Omit XML-driven virtual legs, `widen_to_neighbours`
and the outer-layer `under` sphere gather, which used XML-built rigs.
Retire that unused `Env` input and its dedicated test. Keep native
capsule and ground projection. Replace the old smoke's zero-rigs
expectation with the positive and negative checks below.

## Registering cloth with Code Mods (#7503)

With no registrations, all meshes keep their ordinary draws. The
[example mod](../../examples/codemods/cloth/main.luau) registers five
outfits (including ARMO `0x00020429`) and sixteen placed meshes. Its
`base_only` argument limits these registrations to the base mesh archive.

Use API `0.4` with permission `anim.rig`. During gameplay init, call
`cloth.register_outfit(path, base_only, region, drape)` or
`cloth.register_placed(path, base_only, kind, sheet)`. Placed support
kinds are `tent`, `banner` and `flag`. Pass false for `base_only` to
allow loose files and replacement archives. Geometry, skeleton and
static-source checks still apply. The last registration per normalized
mesh path wins in load order. Use `cloth.disable(path)` to suppress an
earlier registration. Removing a mod reveals earlier registrations.

The [WIT records](../../schemas/codemod/wit-v04/cloth.wit) use game
units and normalized weights. Luau uses underscores for hyphens. Copy
the example tables and change fields before registering each path.
`waist_pin` and `hem_pin` range from zero (free) to one (held by the
original skin). `blend` sets the distance below the waist over which
the weight changes smoothly. `near_leg_looseness` scales movement in
the clearance band. `strip_enabled` permits separate skirt strips and
`shared_hem` lets supported regions share a free hem on the same shape.

For worn drapes, `hem_lift` is a finite fraction from 0 to 1 and defaults
to zero in Luau. Each rig measures how far its waist anchor has dropped
below its bind height in actor space. Walking downhill or changing actor
scale does not count as a crouch. The solver interpolates the drop across
substeps and raises each free point's target by
`hem_lift * drop * (row / link_count)`, capped at the waist. The anchor
stays fixed to the skeleton. A soft pull toward this target runs before
body and ground contact, so the actual rise can differ from the target.
At or above standing height there is no lift. The example sets only the
Duster to `0.6`, targeting a 12-unit hem rise for a 20-unit drop.

With `inherit_support` enabled, a split skirt region can inherit support
through connected triangles, including held vertices, or under a supported
waist edge in the same pelvis-centered drape sector. The shape still needs
a directly supported region with a free hem. Size, depth, leg clearance,
skin weights and hem rules still apply. Inherited regions blend from
`waist_pin` to `hem_pin` over their full drop. Held vertices keep their
original skin. The example enables this for ARMO `0x00020429` and the
other registered outfits.

`cloth.set_wind{...}` sets one outdoor field for outfits, placed sheets
and secondary chains. The last mod to set it wins, even if it registers
no meshes. Reloading or removing that layer reveals the preceding field.
With no field, weather contributes zero acceleration. Chains still respond
to motion. The example supplies all fields, including `acceleration` in
game units per second squared, `min_breeze` as a normalized speed floor,
and `subtle`, `medium`, `high` as strength fractions in [0, 1].

Install the example folder under `codemods/`, enable it and grant
`anim.rig`. Run with `--cloth-physics --codemod-dev` and leave
`[CodeMods] File_Reload` enabled. Saving the Luau script replaces the
mod's layer through the usual reload lifecycle. The next frame restores
the source draws and retries classification, including previous rejects.
The bundled Luau host must be rebuilt once to expose the new interface.

## Which items get cloth

[documented] ARMO biped slots and worn models are described in
[actors.md](../spec-notes/actors.md) and parsed in
[records.rs](../../crates/fnv-actor/src/records.rs). Use the equipped
variant resolved by `resolve_wearing` in
[resolve.rs](../../crates/fnv-actor/src/resolve.rs). Skin names, weights
and partitions come from [actor.rs](../../engine/nvf-assets/src/actor.rs)
and [nif_spawn.rs](../../engine/nvf-assets/src/nif_spawn.rs).
[model.rs](../../engine/nvf-assets/src/model.rs) is the placed-model
preparation and binding path.

[hypothesis] Gate the first release on a small reviewed vanilla mesh
and shape allowlist covering the candidates proven in private checks.
Admission requires resolved base-game mesh provenance as well as the
geometry and binding checks below. A replaced asset with a matching
path is ineligible. Use only vanilla bone and NiNode names, skin
weights and partitions, ARMO slots and geometry. Names suggest where to
look. Require multiple kinds of evidence before accepting a panel.
Start narrow and add verified variants individually.

| Candidate | Proposed admission evidence |
| --- | --- |
| Dusters, coats, ponchos, skirts and robes | [hypothesis] Apparel slot and partition context, a stable body attachment, and a connected loose skirt or tail. Inspect weights and shape topology together. |
| Flags and banners | [hypothesis] One supported seam and a free span. Verify supported pole-side geometry and any skin, controller or morph path. |
| Curtains and awnings | [hypothesis] A rod, frame or fixed edge supported by geometry and node ancestry, plus a connected hanging or projecting sheet. |
| Tents | [hypothesis] Identify thin panels between poles, seams or tie points. Require a flexible span and enough separation from rigid frame and collision geometry. |

[hypothesis] Keep first-person arms, fitted trousers, skin, rigid armour,
poles, ropes, signs, billboards, foliage and effect cards on their
ordinary draw paths. Ambiguous partitions, unsupported batch/LOD draws,
unverifiable support or incomplete data fail admission. Cloth can move
while the original scenery collision remains fixed. Reject a panel whose
permitted movement would make that discrepancy conspicuous.

## Anchor detection and generated bindings

### Worn meshes

[design] The prior drape branch in the #5273 `mod.rs` resolves skin
slots against the prepared skeleton case-insensitively. It picks
`Bip01 Spine2`, appending that driven slot and its inverse bind when
needed. It centers sectors on the anchor's bind position, holds the top
45% of the shape height, and starts the drape below that boundary.
Looseness is `1 - clamp(2.5 * held_weight, 0, 1)`, where held weight is
the sum on arm, clavicle, hand, finger, neck and head names. The #5273
head-anchored branch is not used: hair is out of scope.

[hypothesis] Apply those picks to admitted vanilla shapes with the same
attachment geometry. Use the original partitions, connected components
and free boundary to isolate the supported seam and loose region. Keep
ambiguous branches rigid. A pelvis-driven skirt can use a validated
pelvis or waist anchor with the same drape recipe once its lower
panel is distinguishable from fitted leg geometry. Preserve ordinary
deformation across turns, locomotion and crouch. Validate mismatched
binds, missing anchor names and duplicate names before publishing.

[design] the #5273 `gen.rs` works in root bind space with game Z
up. It groups loose vertices into angular sectors, requires at least
six members and enough depth, and places a chain down each populated
sector. Each chain starts at a kinematic pin on the driven anchor.
Successive links sample the mean lateral position near their height.
Neighbour sectors get spring ties. Generated weights interpolate
between links and into a neighbouring sector while fading in below
the seam. `top4` merges, keeps the four largest and normalizes.
Vertices in the held region retain their original deformation for
valid normalized source weights.

[hypothesis] Test the transition in multiple animated poses. Generated
weights can replace original influences in the loose region, so reject
excess weight loss, seam motion, palette overflow or unacceptable strain.
Create the mesh from the actual drawn CPU copy, append inverse binds
from generated rest transforms, and publish mesh, skin and dynamic
bounds together. Rig instances own their joints. Preserve source
topology, UVs, materials, and the original draw for fallback.

[design] The first outfit pass uses the pelvis for every admitted drape.
It estimates thigh and calf envelopes from strongly weighted vertices and
fades in below the hip line. A thin, separate strip can qualify on its
waist support and skin weights. Inactive distant or over-budget outfit
draws restore the source binding. Photo mode and pause hold live rigs.


### Placed meshes

[design] The prepared model retains the drawn CPU geometry for reviewed
base-archive candidates after rejecting skin and authored controllers.
Cell streaming and late script enable attach a candidate to the ordinary
draw. Rig admission checks the actual render cell and accepts exterior
draws only. Disable, redraw and cell unload retire joints with the draw
hierarchy. Billboards, stored poses, damage-stage draws, terrain-blended
draws, distant scenery and interiors stay on their ordinary draw paths.

[design] In model space, tent panels pin the top band, bottom hem and
outer plan-view edges. Banners require a rod whose position overlaps the
cloth's top edge. A static flag requires a clearly straighter vertical
edge. Open strips use the shared solver's joints and adjacent spring ties.
Coordinates give coincident vertices identical weights. The support fade
uses the rigid baseline joint, which has an identity bind in the original
draw's frame. Mesh asset and support kind identify the prepared binding.

[design] Placed joints publish translations. Tent offsets favour panel
normals and remain within four model units and three percent of panel span.
A second four-world-unit limit covers scaled references. Banners and flags
allow eight percent of the drop or fly span respectively. Collision stays
fixed. Placed rigs share the outfit preparation and active-rig caps,
rank on visible panel bounds, and restore the original draw beyond range.
Weather drives the placed rigs, with no gravity, body capsules or ground
plane. Calm panels rest at the original pose.

[hypothesis] Owner captures still need to verify panel selection,
silhouette, lighting, and shadow motion on the reviewed fixtures. The
companion rod check may leave the Hidden Valley banner rigid if its
transformed rod does not line up with the cloth's top edge.

## Solver and wind

[design] The existing step in the #5273 `solver.rs` integrates
point positions with explicit velocities, then projects positions.
The simulated joints are render bones. Their resulting rotations turn
the rest direction toward the first child's solved direction.

1. [design] Choose a maximum step `h_max = 1 / max(min_fps, 1)`.
   Split positive finite frame time into `ceil(dt / h_max)` equal
   substeps up to the cap. When capped, take maximum-sized steps and
   discard extra time. Interpolate driven affines across the steps and
   place kinematic bones on those poses or at rest on their parents.
2. [design] Apply `v = v * clamp(1 - damping, 0, 1)^h + a * h`,
   then `p += v * h`. Acceleration is gravity plus wind scaled by the
   bone's wind response. Moving anchors provide inertial lag. Restore
   toward the joint's rest offset or a tie's rest distance with a
   spring share of `clamp(4 * k * h², 0, 0.5)`. The generator supplies
   mass-scaled stiffness and inverse mass.
3. [design] In each iteration project joint distance and swing cone,
   and project spring ties into their distance/slack interval. Use the
   parent's unswung reference frame when appropriate. Split corrections
   by inverse mass, with zero share for kinematic bones. Project free
   points outside posed body capsules and above the optional ground
   plane, then update turns. Animate the endpoints from the bones each
   pose and scale the fitted radius with the actor. The clamped dot
   product of the posed axis and the root-transformed bind axis weights
   the per-point rest clearance reduction. Folding a limb through 90
   degrees restores full thickness.

   For worn cloth in the same collision budget, follow the stance's
   `Weapon` node as it moves between hand and holster. Each frame, union
   the local mesh boxes of its visible `HeldWeapon` children in the node's
   frame using their current local transforms. Omit separately mounted
   accessories, hidden models and missing, point-sized or invalid boxes.
   With no usable shapes there is no weapon contact.

   Fit one capsule along the longest box axis. Clamp the smaller transverse
   half-extent to 1–5 rig units for thin blades and bulky grips, inset both
   ends by that radius and use a sphere if the ends meet. Transform the
   endpoints and scale the radius with the node. Append this capsule after
   the body contacts, keeping the `bone_r` row width at the body count.
   The full weapon radius applies to every body-colliding cloth point.
   Only cloth moves during pushout.

   Where the two thighs touch or overlap after accounting for clearance
   and point radius, project points between them out of the local thigh
   plane before individual capsule contacts. Preserve the point's side
   and break exact ties using the ordered thigh span crossed with the
   summed hip-to-knee directions. Separated legs and degenerate planes
   use ordinary contact. On an axis, use a perpendicular direction or
   world up for a sphere. Ground projection clamps world Y to plane plus radius.
4. [design] Make a root-outward pass to cap stretched joint links at
   102% of scaled rest length. Reconstruct velocity from corrected
   displacement divided by step length. Reset to rest on the driven
   pose if a dynamic point is nonfinite or exceeds six scaled rest
   lengths from its parent, using a one-unit floor on the rest length.
   The final stretch pass follows collision, so verify contact at the
   published pose. Calm cloth settles under gravity and the rest pull.

[tree.rs](../../engine/nvforever/src/tree.rs) exposes
`tree::wind_vector(&SkyState)`. It returns horizontal Bevy direction
and normalized strength, with weather fades, effective direction and
indoor calm. The weather speed is read in
[fnv-world sky.rs](../../crates/fnv-world/src/sky.rs). Missing or invalid
wind and interiors stay calm. Outdoors the shared multiplier at elapsed
time `t` in seconds is
`gust_base + gust_amplitude * sin(t * gust_frequency) * sin(t * mod_frequency + mod_phase)`.
Both frequencies use radians per second and phase uses radians.
The solver scales weather speed by this multiplier and the field's
acceleration. Outfits and sheets apply the selected strength to wind,
while chains apply it once to final rotation offsets. Keep the native
gravity and damping path. Static pins enter through existing driven
and kinematic bones. Placed rigs use empty body capsules and only use
a ground plane when a reliable local support height is available.

## Schedule, LOD and budget

[design] The prior plugin schedules rig creation and simulation in
`PostUpdate` after `TransformSystems::Propagate` and before
`VisibilitySystems::CalculateBounds` in the #5273 `mod.rs`.
`simulate` gathers posed inputs, steps independent rigs and writes
generated local and global transforms. It holds photo mode, pause,
menus and loading, and can carry a held rig in its root frame on resume.

[hypothesis] Preserve that schedule and verify the result reaches
dynamic bounds, shadows and render extraction in the same frame.
Reuse frustum and distance admission and nearest-first body collision.
Bound candidate preparation separately from simulation. Do mesh
classification and generation once per binding, and draw the original
while a candidate waits. Use a conservative panel bound for placed
objects. Sample posed capsules only for the nearest eligible actors.

| Priority | Proposed work |
| --- | --- |
| Nearby and visible | Full solver, with bounded substeps and projection passes. Include body collision within the collision budget. |
| Farther and visible | Same binding and solver with fewer projection passes. Hold or restore the draw if projection without body collision fails visual checks. |
| Out of range, hidden or over budget | Hold cloth on its root briefly or restore the original draw. Resume from the held pose only if the root and binding are still valid. |

[hypothesis] Start with at most 16 active rigs and 10 colliding actor
roots per frame. Cap generated bones and links per rig and the total
substeps and projection work. Use hysteresis on budget boundaries.
Drop skipped time. A teleport, excessive turn rate or discontinuity
resets the rig on the next valid pose, including after a hold. Profile
collection, solve and publication against a 0.25 ms p95 CPU target and
measure additional skinning and shadow cost for formerly rigid scenery.
Tune ranges and iteration counts with actor crowds and cell churn.

## Settings and co-op

[design] Add **Cloth Physics** and **Cloth Strength** under
**Graphics › World and Animation**. Strength is Subtle, Medium or High,
with Subtle as the proposed default. Strength scales wind within the
same solver limits. Cloth Physics is an optional improvement over the
original, so it is off by default (`--cloth-physics` turns it on). Off restores the original draw and clears simulation history.
On starts from the current pose.

Follow the head-tracking and foot-IK row pattern in
[settings.rs](../../engine/nvforever/src/settings.rs) and
[settings-page.md](settings-page.md), section 0. Register both rows in
shared [SECTIONS](../../crates/nvf-settings-layout/src/lib.rs), use
`NEEDS` to grey strength when disabled, and record the defaults in
[settings-reference.md](../settings-reference.md).

[hypothesis] Guest stand-ins and puppets provide their own interpolated
draw pose through the shared actor path in
[coop.rs](../../engine/nvforever/src/coop.rs). Simulate locally using
each client's settings, weather, view and frame budget. Cloth adds
zero packets, messages or saved state. Keep
[net.rs](../../engine/nvf-coop/src/net.rs) `VERSION` unchanged.

## Failure modes and lifecycle

| Condition | Proposed response |
| --- | --- |
| Weak candidate, missing provenance, bad bind or insufficient support | Keep the source draw and record a bounded rejection reason. |
| Solver reset, invalid transform, or excessive visible strain | Restore a safe pose or original binding. Repeated failure disables that instance until rebuilt. |
| Re-equip, cut, morph replacement, skeleton change or stale queued work | Invalidate the generation, retire its joints and bind only to the current draw. |
| Disable, unload or cloth setting off | Restore or remove the draw as its normal owner dictates. Release instance state and reclaim unused cached bindings. |
| Unsupported bounds, skinning or authored pose path | Keep the original rendering path until covered. |

[hypothesis] Prepare the replacement before publishing it. Restore the
original mesh, skin, transform, parenting and bounds as one operation.
Keep all writes on cloth-owned state and render entities. Gameplay and
loading proceed independently of cloth preparation.

## Verification

- Port the prior solver tests for frame subdivision and dropped time,
  hanging chain length, stiffness, cone limits, capsules and ground,
  per-point rest clearance, carry/resume, running-turn stability and
  pins following their parent. Retain the native portions of the
  generator, cache identity, view, pause and scheduling tests.
- Port the drawn CPU copy regression from the #5273 hooks
  using synthetic prepared and morphed meshes with distinguishable
  positions. Add a player partition case and confirm that shared
  layers share only when their mesh and binding match.
- Add synthetic admission and binding fixtures for drapes versus
  fitted legs, valid support versus rigid scenery, static edge and
  multi-pin cages, duplicated seams, bad weights and palette limits.
  Check anchors remain fixed relative to their inputs, including after
  handoff and yield to the original binding. Test rejection, streaming,
  rebuild, disable, culling and bounded cache reclamation.
- Replace `smp-vanilla-stays-rigid` with
  `cloth-vanilla-stays-correct`. Use vanilla-only data and resolve
  reviewed allowlisted outfit and placed-cloth fixtures in view as
  their routes land. Drive a repeatable turn or wind and require
  measured loose-region displacement relative to the driven pose,
  with anchor displacement within tolerance. Require non-cloth
  controls to keep their original bindings and show zero cloth
  displacement. Require each fixture to be present so an empty
  scene cannot pass. Check the Off path and require zero solver
  blowups. Record admission and motion separately.
- Make private paired captures for calm and windy static cloth and for
  a standing, running and turning wearer. Check silhouette, seams,
  contact, morphs, shadows and normal appearance. Compare crowded
  scene CPU/GPU time and cell churn with cloth on and off. Compare
  co-op protocol and gameplay state under the same inputs.

## PR-sized implementation plan

1. **Reuse solver and generator.** Move native numerical code and its
   tests into `cloth/`. Remove mod-format paths and XML-only helpers.
   Keep the generator's actor chain and weight behavior.
2. **Wire vanilla outfit draws.** Adapt the actor, player-body, FaceGen,
   lips and plugin hooks. Implement conservative vanilla admission,
   generated binding, restoration and the mesh/skeleton cache. Validate
   the outfit seam, capsule behavior and morphed CPU source.
3. **Add placed cloth.** Extend the generator with supported strips and
   static pins. Hook streamed and script-enabled draws. Admit verified
   static fixtures and cover their load and unload lifecycle. Leave
   authored animation and morph paths to their existing drivers.
4. **Finish settings and rollout verification.** Connect engine wind
   and native strength, finalize LOD and work caps, and check the
   cache follow-up under churn. Land the vanilla smoke with motion and
   rigid controls, then validate co-op, visual quality and frame cost.

## Code-mod chains

An owned skinned glTF rig can carry named [secondary chains](../codemods/api-0.4.md#secondary-chains).
The host checks the package scene before committing a declaration, including when
spawn and declaration share a callback. Binding checks the live hierarchy again.
The rig owns its solver states, so handle teardown also removes the chains.

After visual overrides and before propagation, compose the anchor from current
local transforms. Solve in a world-aligned frame translating with that anchor.
Its velocity gives relative airflow and its acceleration supplies inertial lag.
The first pivot follows the anchor at its posed offset. A virtual endpoint
extends the last segment so even a single simulated joint can turn. Each frame
uses the current clip, joint overrides and IK as the rest pose. Only local
rotations are composed onto that pose. The next rig update writes a fresh pose.

The existing cloth joint solver provides springs, distance and cone constraints,
substeps and reset. Chains sample outdoor cloth wind and apply cloth strength to
the final offsets. They have a separate rig budget and use no outfit collision
or mesh generation. Turning cloth off keeps declarations and drops dynamic state.
