# Native cloth admission (#7503)

[design] For a worn upper-body model from the base mesh archive, compare lower-body
vertices with fitted thigh and calf envelopes estimated from strongly weighted
vertices in the drawn triangles. Require a connected panel with a free lower edge.
A separate skirt strip can qualify when it is thin, hangs from the waist, and
uses pelvis and thigh weights. Pin the generated chains to the pelvis, fade in below
the waist, and preserve the original weights wherever no chain contributes.

[design] The path table limits the first candidates. A path match still requires
base archive provenance, matching skin and skeleton binds, supported topology,
and a panel that clears the geometric checks. See
[the cloth design](../design/cloth-physics.md) for the solver and lifecycle.

[observed 2026-12-19, real run] The vanilla duster (ARMO 0x00129254,
combatranger.nif) has a 110-vertex, 45-unit-deep supported region whose lowest loose
row is not an open edge: the true hem rows hug the legs, so they are not loose. [design]
A free hem is therefore any open mesh edge, with both ends in the lowest quarter of the
region's depth (at least 2 units), that touches the region or a vertex next to it.
Size, depth, support and leg clearance limits are unchanged, so bare legs and body
shapes still do not rig.

## Placed cloth admission

[observed 2026-12-12, owner's vanilla install, fnvtool NIF decode of the base mesh archive]
Tent walls and doors are unskinned static shapes with fixed collision. The
Hidden Valley banner has a separate rod shape. The static NCR flag has no skin
or authored animation. Other surveyed flags have bone chains or vertex morphs.

[observed 2026-12-19, real run] The Bitter Springs refugee tent was listed but refused for
carrying controllers. [design] Only skin and controllers, interpolators or data that
move nodes or vertices (transform, keyframe, path, look-at, morph) disqualify a model;
visibility, alpha, colour and texture controllers and their manager and sequences do
not. The list also names the NCR flipped flag and the three Great Khan tents (base
archive; the generic tent anchoring decides per shape and refuses what does not fit).
DLC tents (dlcanch, another archive) and flagpole01 (a pole) stay out.

[design] Ordinary exterior reference draws can become candidates only for a
reviewed path from the resolved base mesh archive. Reject models with skin or
authored controllers before copying any cloth geometry. Leave curtains, tent
poles, roof ridge strips, terrain-blended draws and distant scenery on their ordinary paths. Cell and
reference ownership retire attached joints with the draw.

[design] Derive supports in model space. Tent frame edges, ridge and bottom hem
stay fixed, and wind drives a small, predominantly panel-normal displacement.
Compare the banner rod and cloth in the same frame before accepting the top
edge. The static flag requires one clearly straighter vertical side. Fade the
weights in from support bands. Simulate open strips with adjacent spring ties.
Publish capped translations against the rigid rest binding, with a tent cap of
four model units or three percent of the span, whichever is smaller. Scaled
placements also cap at four world units. Keep the original collision and
restore the draw when it leaves the shared cloth budget.

## Code-mod chains

- [design] 2–8 nodes including the pin, up to 8 named chains per rig. Simulate
  up to 16 rigs in owner/token order independently of the outfit budget.
- [design] Use 70 world units/m and 9.81 m/s². Clamp positive frame time to
  1/240–1/20 s, subdivide at 120 Hz (6 steps maximum), 5 constraint iterations.
  Reset above 40 m/s and cap inertial acceleration at 50 m/s².
- [design] Stiffness 0–1 multiplies a root joint coefficient of 100 (solver
  spring scale 4), tapering linearly to 35% at the tip. Swing limit 0.30 rad
  per segment. Extend the final incoming vector for the virtual end. Degenerate
  offsets below 1e-10 m² use 0.15 m along local +Y.
- [design] Damping 0–15/s uses exponential retention. Drag 0–20/s multiplies
  relative air velocity. Interpret the existing full-strength outdoor gust
  sample divided by 70 as m/s. Wind multiplier 0–2, gravity fraction 0–1.
  Apply existing strength gains 0.5, 0.75, 1 to local angles once.
- [design] Drive acceleration ±100 m/s² per world component. Agitation 0–1
  adds a lateral sinusoid on world X at 11 rad/s and up to 3 m/s².
- [hypothesis] The API example's stiffness 0.55, damping 7/s, drag 2/s,
  gravity 0.3 and wind scale 1 are starting values for a light tail. Check
  visually at rest and during acceleration before treating them as tuned.

[design] A run must prove what cloth did. Worn shapes log one line each: rigged with
the simulated bone count, or rejected with the reason; a rejected outfit region also
logs the counts the region finder saw (drawn vertices, vertices clear of the legs,
regions, the biggest one's depth, support and free hem, the fitted leg radii). Placed
candidates log the first of each step or skip (offered, not an ordinary exterior draw,
terrain-blend shape, no bounds yet, outside range or view, hidden, draw mesh changed)
and, per prepared shape and support kind, one rigged or rejected line.
