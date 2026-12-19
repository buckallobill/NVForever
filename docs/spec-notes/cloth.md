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

## Placed cloth admission

[observed 2026-12-12, owner's vanilla install, fnvtool NIF decode of the base mesh archive]
Tent walls and doors are unskinned static shapes with fixed collision. The
Hidden Valley banner has a separate rod shape. The static NCR flag has no skin
or authored animation. Other surveyed flags have bone chains or vertex morphs.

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

[design] A run must prove what cloth did. Worn shapes log one line each: rigged with
the simulated bone count, or rejected with the reason; a rejected outfit region also
logs the counts the region finder saw (drawn vertices, vertices clear of the legs,
regions, the biggest one's depth, support and free hem, the fitted leg radii). Placed
candidates log the first of each step or skip (offered, not an ordinary exterior draw,
terrain-blend shape, no bounds yet, outside range or view, hidden, draw mesh changed)
and, per prepared shape and support kind, one rigged or rejected line.
