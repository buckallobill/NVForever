//! Compile the shadow filter specializations used by the Battery preset and the Smooth startup default.

use crate::support;
use support::Compiler;

#[test]
fn fast_and_smooth_shadow_pipelines_select_the_expected_sampling_code() {
    let mut compiler = Compiler::new(&[]);
    for (definition, expected) in [
        (
            "SHADOW_FILTER_METHOD_HARDWARE_2X2",
            "sample_shadow_map_hardware",
        ),
        (
            "SHADOW_FILTER_METHOD_GAUSSIAN",
            "sample_shadow_map_castano_thirteen",
        ),
    ] {
        let compiled = compiler.compile("bevy_pbr/render/pbr.wesl", &[definition]);
        let (_, function) = compiled
            .module
            .functions
            .iter()
            .find(|(_, function)| {
                function
                    .name
                    .as_deref()
                    .is_some_and(|name| name.ends_with("sample_shadow_map"))
            })
            .expect("production shadow sampler");
        assert!(
            function.body.iter().any(|statement| {
                let naga::Statement::Call { function, .. } = statement else {
                    return false;
                };
                compiled.module.functions[*function]
                    .name
                    .as_deref()
                    .is_some_and(|name| name.ends_with(expected))
            }),
            "{definition} should call {expected}"
        );
    }
}
