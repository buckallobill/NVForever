//! Pure text patch for `bevy_pbr/render/pbr_functions.wesl` to route `DISTANCE_FOG` +
//! `NVF_AERIAL_LUT` views through `nvforever::physical_aerial::nvf_apply_physical_aerial`.
//! Standard-library only so `engine/nvf-shader-tests` validates the exact same edit.

pub const IMPORT_ANCHOR: &str = "import bevy_render::maths::{E, powsafe};\n";
pub const IMPORT_INSERT: &str = "// NVForever physical aerial perspective LUT (nvforever physical_aerial.rs).\n@if(DISTANCE_FOG && NVF_AERIAL_LUT) import nvforever::physical_aerial::nvf_apply_physical_aerial;\n";
pub const AERIAL_FOG_CALL: &str = "        return nvf_aerial(fog_params, input_color, view_to_world, distance, nvf_haze(fog_params, view_to_world, view_world_position, distance, scattering));";
pub const BEVY_FOG_CALL: &str = "        return package::render::fog::atmospheric_fog(fog_params, input_color, distance, scattering);";

fn wrap_call(source: &str, call: &str) -> Option<String> {
    if source.matches(IMPORT_ANCHOR).count() != 1 || source.matches(call).count() != 1 {
        return None;
    }
    let replacement = format!(
        "        @if(NVF_AERIAL_LUT)\n        return nvf_apply_physical_aerial(fog_params.base_color.a, input_color, fragment_world_position, distance);\n        @if(!NVF_AERIAL_LUT)\n{call}"
    );
    let out = source
        .replacen(IMPORT_ANCHOR, &format!("{IMPORT_ANCHOR}{IMPORT_INSERT}"), 1)
        .replacen(call, &replacement, 1);
    Some(out)
}

/// Patch `pbr_functions.wesl` after `aerial.rs` has wrapped `nvf_haze` (the game's order).
pub fn aerial_lut_patched(source: &str) -> Option<String> {
    wrap_call(source, AERIAL_FOG_CALL)
}

/// Patch `pbr_functions.wesl` before `haze`/`aerial` (for standalone `nvf-shader-tests`).
#[allow(dead_code)]
pub fn aerial_lut_patched_standalone(source: &str) -> Option<String> {
    wrap_call(source, BEVY_FOG_CALL)
}
