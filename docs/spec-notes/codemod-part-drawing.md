# Named pivots and render time

[design] A vehicle can drive up to 16 named pivots within its 64 part overrides.
A name uses 1 to 44 bytes without control characters. Pitch rotates around X,
yaw around Z. Finite limits lie within ±1000 radians and span at most one turn
with 0.00001 radians of input tolerance. Rate is positive and at most 500 radians
per second. The host clamps the target, returns the current angle and stages the
change. A new pivot starts at zero, constrained to its stops on application.

[design] During play the angle advances by at most rate times elapsed frame seconds,
capped at 0.25 seconds per frame. Spans within 0.00001 radians of a full turn
in either direction take the shortest route.
A direct transform on the node releases the pivot. Travel resets driven rotations.
Releasing a vehicle removes its pivots. An uncaught Luau error, an explicit function
error or a return value of the wrong type discards that callback's pending targets.

[design] The compiled motion tier reads the number of completed physics steps
minus one plus the render fraction. The result is nonnegative and defaults to
zero before a measurement or outside motion. Prepare sees the previous measurement.
Finalize sees the current frame. Only playing frames with pose or movement claims
publish the clock, even if no skeleton is loaded. Capture appends a clock answer
only for a query, preserving the earlier answer order and tags.
