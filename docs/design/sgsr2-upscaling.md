# SGSR 2 upscaling

Choose **Settings > Display > Upscaling and Anti-Aliasing > Upscaler > SGSR 2**, or pass
`--upscaler sgsr2 --upscaler-quality quality`. Off is the default. Native AA,
Quality, Balanced, Performance and Ultra Performance use 1×, 1.5×, 1.7×, 2× and
3× scaling per axis. Changes apply live. The built-in sharpening switch uses
the existing post-processing pass. The Anti-Aliasing row is shown only when
Upscaler is Off. [design]

The two compute passes port Qualcomm's BSD-3-Clause reference to WGSL
[documented: https://github.com/SnapdragonGameStudios/snapdragon-gsr/tree/d926f074bcb9d714e179f1ce0fcb9ee2eeb5074e/sgsr/v2/include/glsl_2_pass_cs].
The engine compiles them through wgpu. They use standard compute and texture
formats and have no Vulkan-only shader or driver extension requirement.
Device qualification is reported separately from shader validation. [design]

The shared temporal preparation supplies jitter, motion, corrected reverse-Z
depth and history resets. SGSR 2 owns its render-sized intermediates and two
display-sized history textures only while its view draws. Like FSR and DLSS,
it reconstructs before bloom and UI, restores tagged alpha and expands depth
for later effects. Its GPU span is `nvf_sgsr_2`. The overlay reports, for
example, `SGSR 2 Quality  853x480 -> 1280x720`. [design]

See the [spec notes](../spec-notes/sgsr2-upscaling.md) for the shader contract
and the [vendor inventory](../../engine/vendor/README.md) for provenance.
