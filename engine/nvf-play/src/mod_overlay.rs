//! What the code mods draw over the game's view waits until the view can be seen.
//!
//! Mods run behind a load's picture ([`crate::loading::Loading::covers_view`]) and a co-op
//! guest's syncing screen ([`SyncingScreen`]), and their layers lie over both: a prompt crossed
//! the turning emblem. Hidden until the cover is gone, they show in the first frame without it.

use crate::coop_downed::SyncingScreen;
use crate::loading::Loading;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

/// Whether something covers the game's view.
#[derive(SystemParam)]
pub struct ViewCover<'w> {
    loading: Option<Res<'w, Loading>>,
    syncing: Option<Res<'w, SyncingScreen>>,
}

impl ViewCover<'_> {
    pub fn up(&self) -> bool {
        self.loading.as_deref().is_some_and(Loading::covers_view) || self.syncing.as_deref().is_some_and(|s| s.0)
    }
}

/// The root of a mod's layer whose own systems leave its [`Visibility`] alone.
#[derive(Component, Default)]
pub struct ModOverlay {
    /// What it was before the cover came.
    was: Option<Visibility>,
}

/// Hide the mods' layers while the view is covered.
pub(crate) fn hide_under_cover(cover: ViewCover, mut layers: Query<(&mut ModOverlay, &mut Visibility)>) {
    let up = cover.up();
    for (mut layer, mut shown) in &mut layers {
        if up && layer.was.is_none() {
            layer.was = Some(*shown);
            shown.set_if_neq(Visibility::Hidden);
        } else if !up && layer.was.is_some() {
            if let Some(was) = layer.was.take() {
                shown.set_if_neq(was);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mods_layers_wait_for_the_view_and_come_back_as_they_were() {
        let mut app = App::new();
        app.init_resource::<Loading>().init_resource::<SyncingScreen>().add_systems(Update, hide_under_cover);
        let open = app.world_mut().spawn((ModOverlay::default(), Visibility::Inherited)).id();
        let shut = app.world_mut().spawn((ModOverlay::default(), Visibility::Hidden)).id();
        let seen = |app: &mut App| {
            app.update();
            [open, shut].map(|e| *app.world().get::<Visibility>(e).unwrap())
        };
        let (on, off) = (Visibility::Inherited, Visibility::Hidden);
        assert_eq!(seen(&mut app), [on, off]);
        for still in [false, true] {
            app.insert_resource(Loading::mods_picture_for_test(still));
            assert_eq!(seen(&mut app), [off, off], "behind the picture");
        }
        // Opened behind it.
        let late = app.world_mut().spawn((ModOverlay::default(), Visibility::Inherited)).id();
        app.update();
        assert_eq!(*app.world().get::<Visibility>(late).unwrap(), off);
        app.insert_resource(Loading::default());
        assert_eq!(seen(&mut app), [on, off], "at once, as they were");
        assert_eq!(*app.world().get::<Visibility>(late).unwrap(), on);
        app.insert_resource(SyncingScreen(true));
        assert_eq!(seen(&mut app), [off, off], "a friend's syncing screen");
        app.insert_resource(SyncingScreen(false));
        assert_eq!(seen(&mut app), [on, off]);
    }
}
