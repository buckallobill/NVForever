//! CPU Naga validation and backend emission checks for NVForever's standalone `.wgsl` shaders
//! that are not composed through Bevy's WESL cache: FSR auxiliary passes (`fsr_depth.wgsl`,
//! `fsr_fallback.wgsl`, `fsr_reactive.wgsl`), stealth-field composition
//! (`stealth_field/composite.wgsl`), and terrain surface atlas mip generation
//! (`terrain_surface_mips.wgsl`). No render device is created.

use std::path::Path;

use naga::ShaderStage;

struct StandaloneShader {
    relative: &'static str,
    entry_points: &'static [(&'static str, ShaderStage)],
}

const STANDALONE_SHADERS: &[StandaloneShader] = &[
    StandaloneShader {
        relative: "nvforever/src/fsr_depth.wgsl",
        entry_points: &[
            ("vertex", ShaderStage::Vertex),
            ("prepare_depth", ShaderStage::Fragment),
            ("expand_depth", ShaderStage::Fragment),
            ("depth_as_color", ShaderStage::Fragment),
        ],
    },
    StandaloneShader {
        relative: "nvforever/src/fsr_fallback.wgsl",
        entry_points: &[
            ("vertex", ShaderStage::Vertex),
            ("fragment", ShaderStage::Fragment),
            ("alpha", ShaderStage::Fragment),
            ("luma", ShaderStage::Fragment),
        ],
    },
    StandaloneShader {
        relative: "nvforever/src/fsr_reactive.wgsl",
        entry_points: &[
            ("vertex", ShaderStage::Vertex),
            ("presence_pass", ShaderStage::Fragment),
            ("fragment", ShaderStage::Fragment),
        ],
    },
    StandaloneShader {
        relative: "nvforever/src/stealth_field/composite.wgsl",
        entry_points: &[
            ("vertex", ShaderStage::Vertex),
            ("distort", ShaderStage::Fragment),
            ("glass", ShaderStage::Fragment),
            ("add_menu", ShaderStage::Fragment),
        ],
    },
    StandaloneShader {
        relative: "nvforever/src/terrain_surface_mips.wgsl",
        entry_points: &[("downsample", ShaderStage::Compute)],
    },
];

fn validate_wgsl(wgsl: &str) -> Result<(naga::Module, naga::valid::ModuleInfo), String> {
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.emit_to_string(wgsl))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .map_err(|e| e.emit_to_string(wgsl))?;
    Ok((module, info))
}

#[test]
fn standalone_wgsl_shaders_validate_and_emit_all_backends() {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let spv_options = naga::back::spv::Options::default();
    let hlsl_options = naga::back::hlsl::Options::default();
    let msl_options = naga::back::msl::Options::default();

    for shader in STANDALONE_SHADERS {
        let path = engine.join(shader.relative);
        let wgsl = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", shader.relative));
        let (module, info) = validate_wgsl(&wgsl)
            .unwrap_or_else(|e| panic!("{} failed Naga validation:\n{e}", shader.relative));

        let actual_eps: Vec<(&str, ShaderStage)> = module
            .entry_points
            .iter()
            .map(|ep| (ep.name.as_str(), ep.stage))
            .collect();
        assert_eq!(
            actual_eps.as_slice(),
            shader.entry_points,
            "{}: entry point list drifted",
            shader.relative
        );

        for &(ep_name, stage) in shader.entry_points {
            let spv_pipe = naga::back::spv::PipelineOptions {
                shader_stage: stage,
                entry_point: ep_name.into(),
            };
            let words = naga::back::spv::write_vec(&module, &info, &spv_options, Some(&spv_pipe))
                .unwrap_or_else(|e| panic!("{}::{ep_name} SPIR-V failed: {e}", shader.relative));
            assert!(
                words.len() > 5 && words[0] == 0x0723_0203,
                "{}::{ep_name}: invalid SPIR-V header",
                shader.relative
            );

            let mut hlsl = String::new();
            let hlsl_pipe = naga::back::hlsl::PipelineOptions {
                entry_point: Some((stage, ep_name.into())),
            };
            naga::back::hlsl::Writer::new(&mut hlsl, &hlsl_options, &hlsl_pipe)
                .write(&module, &info, None)
                .unwrap_or_else(|e| panic!("{}::{ep_name} HLSL failed: {e}", shader.relative));
            assert!(!hlsl.is_empty(), "{}::{ep_name}: empty HLSL output", shader.relative);

            let msl_pipe = naga::back::msl::PipelineOptions {
                entry_point: Some((stage, ep_name.into())),
                ..Default::default()
            };
            let (msl, _) = naga::back::msl::write_string(&module, &info, &msl_options, &msl_pipe)
                .unwrap_or_else(|e| panic!("{}::{ep_name} MSL failed: {e}", shader.relative));
            assert!(!msl.is_empty(), "{}::{ep_name}: empty MSL output", shader.relative);
        }
    }
}

#[test]
fn standalone_wgsl_validator_rejects_broken_shaders() {
    let parse_bad = "@compute @workgroup_size(1) fn main() { let x = unknown_ident; }";
    assert!(validate_wgsl(parse_bad).is_err(), "undefined identifier must fail parse");

    let valid_bad = "@compute @workgroup_size(0) fn main() {}";
    assert!(validate_wgsl(valid_bad).is_err(), "zero workgroup size must fail validation");
}
