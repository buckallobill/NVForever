use super::*;
use crate::codemod_gltf::parse_gltf_bytes;
use crate::codemod_gltf::tests::build_minimal_glb;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use fnv_nif::scene::Decoded;
use fnv_nif::{NifFile, Schema};

/// One triangle (0,0,0) (10,0,0) (0,10,0) below a node at (1,2,3), double sided.
fn triangle() -> ParsedGltfAsset {
    parse_gltf_bytes(&build_minimal_glb([0.0, 0.5, 0.0]), true, "assets", None, &|_, _| Err("no other file".into())).unwrap()
}

fn read(nif: &[u8]) -> (NifFile, Decoded) {
    let schema = Schema::load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/nif")).unwrap();
    let file = NifFile::parse(nif, Some(&schema)).unwrap();
    assert!(!file.size_table_ignored && file.trailing == 0);
    let decoded = Decoded::new(&file, nif, &schema);
    for (i, block) in decoded.blocks.iter().enumerate() {
        assert!(block.is_ok(), "block {i} {}: {block:?}", file.blocks[i].type_name);
    }
    (file, decoded)
}

fn block_of(file: &NifFile, kind: &str) -> i32 {
    let at = file.blocks.iter().position(|b| b.type_name == kind).unwrap_or_else(|| panic!("no {kind}"));
    i32::try_from(at).unwrap()
}

fn picture(texels: Vec<u8>) -> Image {
    let size = Extent3d { width: 1, height: (texels.len() / 4) as u32, depth_or_array_layers: 1 };
    Image::new(size, TextureDimension::D2, texels, TextureFormat::Rgba8Unorm, RenderAssetUsages::default())
}

#[test]
fn a_glb_becomes_a_nif_every_block_of_which_reads_back() {
    let made = gltf_to_nif(&triangle()).unwrap();
    let (file, decoded) = read(&made.nif);
    let data = decoded.get(block_of(&file, "NiTriShapeData")).unwrap();
    // The node's place is baked in; up is the game's Z.
    assert_eq!(data.floats("vertices").unwrap(), [1.0, -3.0, 2.0, 11.0, -3.0, 2.0, 1.0, -3.0, 12.0]);
    assert_eq!(data.int("num_triangles"), Some(1));
    assert!(decoded.get(block_of(&file, "NiStencilProperty")).is_some(), "double sided");
    assert!(!file.blocks.iter().any(|b| b.type_name == "NiAlphaProperty"), "opaque");
    // A part without a picture names a plain one, provided with it.
    assert_eq!(made.textures.len(), 1);
    assert!(fnv_dds::Dds::parse(&made.textures[0].1).is_ok());
    assert_eq!(made.textures[0].0, texture_path(&made.textures[0].1));
}

#[test]
fn a_mirrored_node_keeps_its_front_sides() {
    let mut asset = triangle();
    let parts = |asset: &ParsedGltfAsset| {
        let mut reader = Reader { asset, parts: Vec::new(), textures: Vec::new() };
        reader.node(&asset.roots[0], Mat4::IDENTITY).unwrap();
        reader.parts
    };
    assert_eq!(parts(&asset)[0].triangles, [[0, 1, 2]]);
    asset.roots[0].transform.scale.x = -1.0;
    let mirrored = parts(&asset);
    assert_eq!(mirrored[0].triangles, [[0, 2, 1]]);
    // The front of the triangle and its normals still agree.
    let face = face_normals(&mirrored[0].positions, &mirrored[0].triangles);
    assert!(face.iter().zip(&mirrored[0].normals).all(|(f, n)| f.dot(*n) > 0.99));
}

#[test]
fn models_the_game_cannot_hold_are_refused() {
    let mut asset = triangle();
    asset.roots[0].skin = Some(0);
    assert!(gltf_to_nif(&asset).unwrap_err().contains("skinned"));

    let mut asset = triangle();
    let mesh = &mut asset.roots[0].primitives[0].mesh;
    *mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()).with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; MAX_POINTS + 1]);
    assert!(gltf_to_nif(&asset).unwrap_err().contains("65536 points"));

    let mut asset = triangle();
    asset.roots[0].primitives[0].mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3])
        .with_inserted_indices(Indices::U32(vec![0, 1, 3]));
    assert!(gltf_to_nif(&asset).unwrap_err().contains("does not have"));

    let mut asset = triangle();
    asset.roots.clear();
    assert!(gltf_to_nif(&asset).unwrap_err().contains("draws nothing"));
}

#[test]
fn cut_out_and_glass_parts_are_drawn_as_such() {
    for (mode, wanted) in [(AlphaMode::Mask(0.5), Some(AlphaMode::Mask(0.5))), (AlphaMode::Blend, Some(AlphaMode::Blend)), (AlphaMode::Opaque, None)] {
        let mut asset = triangle();
        asset.roots[0].primitives[0].material.alpha_mode = mode;
        let (file, decoded) = read(&gltf_to_nif(&asset).unwrap().nif);
        let drawn = decoded.blocks.iter().zip(&file.blocks).find(|(_, b)| b.type_name == "NiAlphaProperty").map(|(b, _)| {
            let b = b.as_ref().unwrap();
            nvf_assets::nif_spawn::alpha_mode(b.int("flags").unwrap(), b.int("threshold").unwrap())
        });
        assert_eq!(drawn, wanted);
    }
}

#[test]
fn pictures_become_textures_and_normal_maps_turn_over() {
    let color = image_dds(&picture(vec![1, 2, 3, 4, 5, 6, 7, 8]), |_| ()).unwrap();
    assert_eq!(color[128..], [3, 2, 1, 4, 7, 6, 5, 8], "blue first");
    assert!(image_dds(&Image::default_uninit(), |_| ()).is_err());

    let mut asset = triangle();
    let key = crate::codemod_gltf_pbr::ImageRoleKey {
        image_idx: 0,
        is_srgb: false,
        mip_kind: crate::codemod_gltf_pbr::MipKind::NormalMap,
        sampler: Default::default(),
    };
    asset.images.insert(key, picture(vec![10, 20, 30, 255]).into());
    let part = &mut asset.roots[0].primitives[0];
    part.normal_image = Some(key);
    part.material.perceptual_roughness = 0.0;
    let made = gltf_to_nif(&asset).unwrap();
    assert_eq!(made.textures.len(), 2);
    assert_eq!(made.textures[1].1[128..], [30, 235, 10, 255]);
}

#[test]
fn a_file_is_named_after_what_it_holds() {
    assert_eq!(content_name(b"one"), content_name(b"one"));
    assert_ne!(content_name(b"one"), content_name(b"two"));
}
