//! Compile the shaders the SGSR 2 compute pipelines actually load.

#[test]
fn sgsr2_passes_validate_and_compile_to_spirv() {
    for (entry, source) in [
        ("convert", include_str!("../../vendor/sgsr2/convert.wgsl")),
        ("upscale", include_str!("../../vendor/sgsr2/upscale.wgsl")),
    ] {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        let options = naga::back::spv::PipelineOptions {
            shader_stage: naga::ShaderStage::Compute,
            entry_point: entry.into(),
        };
        naga::back::spv::write_vec(&module, &info, &Default::default(), Some(&options)).unwrap();
    }
}
