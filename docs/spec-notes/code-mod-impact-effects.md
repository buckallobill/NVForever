# Local impact effects for Code Mods 0.4

[design] Read the loaded actor, its live race and winning traits. Missing race flags or
creature type leave the profile unknown. Only known non-child actors can lose built-in
effects. Each package can hide sprays, world stains and skin marks independently.
The union applies until the last requesting owner releases it.

[design] A confirmed impact is a local damage resolution, including a relayed hit
processed here. Report part loss only after the simulation accepts it. Use physics
contacts with the environment and sample rolling contacts after movement. Separate
motion observations follow a piece between contacts. No saved or replicated state.

[documented] The engine projects decals onto posed meshes and carries them on a bone
(engine/nvforever/src/decals.rs and impact-decals.md). Code Mod decals use the owner
and lifetime of engine/nvforever/src/codemod_vfx.rs.

[design] Extend that path with a bone override, age, growth time, projection depth,
normal and packed occlusion/roughness/metallic textures and gloss. Sizes, positions
and projection depth are in game units. Texture inputs are confined package assets.
