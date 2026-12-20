use super::*;
use bevy::camera::primitives::Frustum;
use bevy::ecs::entity::EntityHashMap;
use bevy::light::{cluster::Clusters, GlobalAmbientLight, PointLightShadowMap};
use bevy::pbr::{
    prepare_lights, ExtractedClusterConfig, ExtractedDirectionalLight, GlobalClusterableObjectMeta,
    GpuDirectionalLight, GpuLights, LightEntity, LightKeyCache, LightMeta, Shadow,
    SpecializedShadowMaterialPipelineCache, ViewLightEntities, ViewLightsUniformOffset,
};
use bevy::render::{
    batching::gpu_preprocessing::{GpuPreprocessingMode, GpuPreprocessingSupport},
    camera::{SortedCamera, SortedCameras},
    render_phase::ViewBinnedRenderPhases,
    render_resource::{BufferBindingType, BufferUsages, ShaderType},
    renderer::{RenderDevice, RenderQueue},
    sync_world::MainEntity,
    texture::TextureCache,
    view::{ExtractedView, RetainedViewEntity},
};

#[test]
fn active_minimap_keeps_direct_sun_in_render_preparation_without_shadow_views() {
    let (app, sun, shadowed, [minimap, ..]) = shadow_scene();
    let scene = app.world();
    let config = scene.get::<CascadeShadowConfig>(sun).unwrap().clone();
    let expected_cascades = config.bounds.len();
    let input_cascades = &scene.get::<Cascades>(sun).unwrap().cascades;
    let input_light = scene.get::<DirectionalLight>(sun).unwrap();

    let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
    let device = RenderDevice::from(device);
    let queue = RenderQueue::new(queue);
    let mut render = World::new();
    render.insert_resource(device.clone());
    render.insert_resource(queue.clone());
    render.init_resource::<TextureCache>();
    render.insert_resource(GlobalClusterableObjectMeta::new(BufferBindingType::Uniform));
    let mut light_meta = LightMeta::default();
    light_meta
        .view_gpu_lights
        .add_usages(BufferUsages::COPY_SRC);
    render.insert_resource(light_meta);
    render.init_resource::<GlobalAmbientLight>();
    render.insert_resource(PointLightShadowMap { size: 16 });
    render.insert_resource(DirectionalLightShadowMap { size: 16 });
    render.init_resource::<ViewBinnedRenderPhases<Shadow>>();
    render.init_resource::<LightKeyCache>();
    render.init_resource::<SpecializedShadowMaterialPipelineCache>();
    render.insert_resource(GpuPreprocessingSupport {
        max_supported_mode: GpuPreprocessingMode::None,
    });

    let mut sorted = SortedCameras::default();
    let mut cascades = EntityHashMap::default();
    let mut frusta = EntityHashMap::default();
    let clusters = Clusters {
        dimensions: UVec3::ONE,
        near: 1.0,
        far: 100.0,
        ..default()
    };
    let views = [minimap, shadowed[0], shadowed[1], shadowed[2]].map(|camera| {
        assert!(scene.get::<Camera>(camera).unwrap().is_active);
        let main = MainEntity::from(camera);
        let layers = scene
            .get::<RenderLayers>(camera)
            .cloned()
            .unwrap_or_default();
        let view = render
            .spawn((
                Camera3d::default(),
                main,
                layers,
                ExtractedView {
                    retained_view_entity: RetainedViewEntity::new(main, None, 0),
                    clip_from_view: scene
                        .get::<Projection>(camera)
                        .unwrap()
                        .get_clip_from_view(),
                    world_from_view: *scene.get::<GlobalTransform>(camera).unwrap(),
                    clip_from_world: None,
                    target_format: TextureFormat::Rgba8UnormSrgb,
                    viewport: UVec4::new(0, 0, 32, 32),
                    color_grading: default(),
                    invert_culling: false,
                },
                ExtractedClusterConfig::from(&clusters),
            ))
            .id();
        sorted.0.push(SortedCamera {
            entity: view,
            order: 0,
            target: None,
            output_mode: default(),
        });
        if let Some(input) = input_cascades.get(&camera) {
            cascades.insert(view, input.clone());
            frusta.insert(
                view,
                input
                    .iter()
                    .map(|c| {
                        Frustum(bevy::shape::ViewFrustum::from_clip_from_world(
                            &c.clip_from_world,
                        ))
                    })
                    .collect(),
            );
        }
        view
    });
    render.insert_resource(sorted);
    let light = render
        .spawn((
            MainEntity::from(sun),
            scene.get::<RenderLayers>(sun).unwrap().clone(),
            ExtractedDirectionalLight {
                color: input_light.color.into(),
                illuminance: input_light.illuminance,
                transform: *scene.get::<GlobalTransform>(sun).unwrap(),
                shadow_maps_enabled: input_light.shadow_maps_enabled,
                contact_shadows_enabled: false,
                volumetric: false,
                affects_lightmapped_mesh_diffuse: false,
                shadow_depth_bias: input_light.shadow_depth_bias,
                shadow_normal_bias: input_light.shadow_normal_bias,
                cascade_shadow_config: config,
                cascades,
                frusta,
                soft_shadow_size: None,
                occlusion_culling: false,
                sun_disk_angular_size: 0.0,
                sun_disk_intensity: 0.0,
            },
        ))
        .id();
    let mut prepare = Schedule::default();
    prepare.add_systems(prepare_lights);
    prepare.run(&mut render);

    let uploaded = read_light_uniforms(&render, &device, &queue);
    for (i, view) in views.into_iter().enumerate() {
        let expected = if i == 0 { 0 } else { expected_cascades };
        let shadows = &render.get::<ViewLightEntities>(view).unwrap().lights;
        assert_eq!(shadows.len(), expected, "view {i} shadow entities");
        for (index, &shadow) in shadows.iter().enumerate() {
            assert!(matches!(render.get::<LightEntity>(shadow),
                Some(LightEntity::Directional { light_entity, cascade_index })
                    if *light_entity == light && *cascade_index == index));
        }
        let offset = render.get::<ViewLightsUniformOffset>(view).unwrap().offset as usize;
        let bytes = &uploaded[offset..];
        // Field order comes from GpuLights and GpuDirectionalLight. Use ShaderType
        // offsets so this also checks the actual bytes sent to the shader.
        let word = |offset: u64| {
            let offset = offset as usize;
            u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
        };
        let light_offset = GpuLights::METADATA.offset(0);
        let color_offset = light_offset + GpuDirectionalLight::METADATA.offset(1);
        let flags = word(light_offset + GpuDirectionalLight::METADATA.offset(3));
        let count = word(light_offset + GpuDirectionalLight::METADATA.offset(7));
        assert_eq!(
            word(GpuLights::METADATA.offset(4)),
            1,
            "view {i} direct sun count"
        );
        assert_eq!(
            [0, 4, 8].map(|c| f32::from_bits(word(color_offset + c))),
            [2.0, 4.0, 8.0],
            "view {i} direct sun irradiance"
        );
        assert_eq!(count as usize, expected, "view {i} uniform cascade count");
        assert_eq!(flags & 1 != 0, expected > 0, "view {i} shadow-map flag");
    }
    assert_eq!(
        render.query::<&LightEntity>().iter(&render).count(),
        expected_cascades * 3
    );
}

fn read_light_uniforms(render: &World, device: &RenderDevice, queue: &RenderQueue) -> Vec<u8> {
    let meta = render.resource::<LightMeta>();
    let input = meta.view_gpu_lights.buffer().unwrap();
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("light uniform readback"),
        size: input.size(),
        usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_buffer_to_buffer(input, 0, &readback, 0, input.size());
    queue.submit([encoder.finish()]);
    let (send, receive) = std::sync::mpsc::channel();
    readback
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            send.send(result).unwrap()
        });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    receive.recv().unwrap().unwrap();
    let bytes = readback
        .slice(..)
        .get_mapped_range()
        .expect("the submitted light readback buffer is mapped")
        .to_vec();
    readback.unmap();
    bytes
}
