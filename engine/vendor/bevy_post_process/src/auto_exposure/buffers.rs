use bevy_ecs::{entity::EntityHashMap, prelude::*};
use bevy_platform::collections::hash_map::Entry;
use bevy_render::{
    render_resource::{StorageBuffer, UniformBuffer},
    renderer::{RenderDevice, RenderQueue},
    sync_world::RenderEntity,
    view::ViewTarget,
    Extract,
};

use super::{pipeline::AutoExposureUniform, AutoExposure, AutoExposureBindGroupCache};

#[derive(Resource, Default)]
pub(super) struct AutoExposureBuffers {
    pub(super) buffers: EntityHashMap<AutoExposureBuffer>,
}

pub(super) struct AutoExposureBuffer {
    pub(super) state: StorageBuffer<f32>,
    pub(super) settings: UniformBuffer<AutoExposureUniform>,
}

#[derive(Resource)]
pub(super) struct ExtractedStateBuffers {
    changed: Vec<(Entity, AutoExposure)>,
    removed: Vec<Entity>,
}

pub(super) fn extract_buffers(
    mut commands: Commands,
    changed: Extract<Query<(RenderEntity, &AutoExposure), Changed<AutoExposure>>>,
    render_entities: Extract<Query<RenderEntity>>,
    mut removed: Extract<RemovedComponents<AutoExposure>>,
) {
    commands.insert_resource(ExtractedStateBuffers {
        changed: changed
            .iter()
            .map(|(entity, settings)| (entity, settings.clone()))
            .collect(),
        // NVForever (#3917): map main-world Entities to RenderEntities so removal matches
        // `AutoExposureBuffers.buffers` (keyed by RenderEntity).
        removed: removed
            .read()
            .filter_map(|entity| render_entities.get(entity).ok())
            .collect(),
    });
}

// NVForever (#5873): Prune cached auto-exposure bind groups for inactive/missing-target views.
fn retain_active_bind_groups<V, T: Component>(
    views: &mut EntityHashMap<V>,
    buffers: &EntityHashMap<AutoExposureBuffer>,
    active: &Query<Has<T>, With<AutoExposure>>,
) {
    views.retain(|entity, _| {
        buffers.contains_key(entity) && active.get(*entity).is_ok_and(|has_target| has_target)
    });
}

pub(super) fn prepare_buffers(
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut extracted: ResMut<ExtractedStateBuffers>,
    mut buffers: ResMut<AutoExposureBuffers>,
    mut bind_group_cache: ResMut<AutoExposureBindGroupCache>,
    active: Query<Has<ViewTarget>, With<AutoExposure>>,
) {
    // NVForever (#3917): remove before inserting `changed` so a same-frame remove+re-add
    // starts with fresh initial state rather than dropping the re-added buffer.
    for entity in extracted.removed.drain(..) {
        buffers.buffers.remove(&entity);
        bind_group_cache.views.remove(&entity);
    }

    for (entity, settings) in extracted.changed.drain(..) {
        let (min_log_lum, max_log_lum) = settings.range.into_inner();
        let (low_percent, high_percent) = settings.filter.into_inner();
        let initial_state = 0.0f32.clamp(min_log_lum, max_log_lum);

        let settings = AutoExposureUniform {
            min_log_lum,
            inv_log_lum_range: 1.0 / (max_log_lum - min_log_lum),
            log_lum_range: max_log_lum - min_log_lum,
            low_percent,
            high_percent,
            speed_up: settings.speed_brighten,
            speed_down: settings.speed_darken,
            exponential_transition_distance: settings.exponential_transition_distance,
        };

        match buffers.buffers.entry(entity) {
            Entry::Occupied(mut entry) => {
                // Update the settings buffer, but skip updating the state buffer.
                // The state buffer is skipped so that the animation stays continuous.
                let value = entry.get_mut();
                value.settings.set(settings);
                value.settings.write_buffer(&device, &queue);
            }
            Entry::Vacant(entry) => {
                let value = entry.insert(AutoExposureBuffer {
                    state: StorageBuffer::from(initial_state),
                    settings: UniformBuffer::from(settings),
                });

                value.state.write_buffer(&device, &queue);
                value.settings.write_buffer(&device, &queue);
            }
        }
    }

    // NVForever (#3917): also prune views whose AutoExposure was removed or despawned.
    buffers.buffers.retain(|entity, _| active.contains(*entity));
    // NVForever (#5873): Prune cached bind groups whenever AutoExposure, its buffer, or ViewTarget
    // is absent so views skipped by the `auto_exposure` pass query never pin a previous ViewTarget.
    retain_active_bind_groups(&mut bind_group_cache.views, &buffers.buffers, &active);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::system::RunSystemOnce;

    #[derive(Component)]
    struct MockViewTarget;

    #[test]
    fn retain_active_bind_groups_prunes_views_missing_view_target() {
        let mut world = World::new();
        let with_target = world.spawn((AutoExposure::default(), MockViewTarget)).id();
        let without_target = world.spawn(AutoExposure::default()).id();
        let no_buffer = world.spawn((AutoExposure::default(), MockViewTarget)).id();

        let make_buf = || AutoExposureBuffer {
            state: StorageBuffer::from(0.0f32),
            settings: UniformBuffer::from(AutoExposureUniform {
                min_log_lum: -8.0,
                inv_log_lum_range: 1.0 / 12.0,
                log_lum_range: 12.0,
                low_percent: 0.1,
                high_percent: 0.9,
                speed_up: 1.0,
                speed_down: 1.0,
                exponential_transition_distance: 1.5,
            }),
        };

        #[derive(Resource)]
        struct TestState {
            buffers: EntityHashMap<AutoExposureBuffer>,
            views: EntityHashMap<u32>,
        }

        let mut buffers = EntityHashMap::default();
        buffers.insert(with_target, make_buf());
        buffers.insert(without_target, make_buf());

        let mut views = EntityHashMap::default();
        views.insert(with_target, 1u32);
        views.insert(without_target, 2u32);
        views.insert(no_buffer, 3u32);
        world.insert_resource(TestState { buffers, views });

        let _ = world.run_system_once(
            |mut state: ResMut<TestState>, active: Query<Has<MockViewTarget>, With<AutoExposure>>| {
                let TestState { buffers, views } = &mut *state;
                retain_active_bind_groups(views, buffers, &active);
            },
        );
        let state = world.resource::<TestState>();
        assert!(state.views.contains_key(&with_target));
        assert!(
            !state.views.contains_key(&without_target),
            "view without ViewTarget must be pruned even while AutoExposure buffer stays"
        );
        assert!(
            !state.views.contains_key(&no_buffer),
            "view without AutoExposureBuffer must be pruned"
        );

        // Removing MockViewTarget from `with_target` prunes its cached bind group on the next pass.
        world.entity_mut(with_target).remove::<MockViewTarget>();
        let _ = world.run_system_once(
            |mut state: ResMut<TestState>, active: Query<Has<MockViewTarget>, With<AutoExposure>>| {
                let TestState { buffers, views } = &mut *state;
                retain_active_bind_groups(views, buffers, &active);
            },
        );
        assert!(
            !world.resource::<TestState>().views.contains_key(&with_target),
            "removing ViewTarget must immediately prune cached bind group"
        );
    }
}
