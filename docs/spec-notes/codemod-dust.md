# Wind-driven dust puffs in code mods

[design] A puff uses three overlapping camera-facing cards from the code mod particle budget. At most 384 dust cards are live within 5600 game units. Cards share the existing soft texture and reuse material handles. The ground normal is the default, with optional camera-facing lighting. Wind, rise and drag determine drift. Growth, swirl and camera distance control size, offset and opacity. The bounds and defaults in the code mod guide are design choices.

[design] API 0.4 stages requests in the calling instance’s transaction.
An uncaught Luau error, an explicit function error or a return value of
the wrong type discards that callback’s pending dust. Unload and session
changes retire the owner’s requests. Travel and seamless crossings clear
live puffs and discard those queued on the crossing frame. Menus retain
puffs, which advance only when the shared world steps.

[design] A full command queue warns once per transaction. The sound start,
sound stop and audio tick callbacks in one audio batch share a transaction.
