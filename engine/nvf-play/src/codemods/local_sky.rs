use super::LocalSkyRequest;
use bevy::prelude::Resource;

#[derive(Resource, Clone, Default)]
pub struct LocalSkyBridge(pub(super) fnv_codemod::local_sky::LocalSky);

impl From<fnv_codemod::local_sky::LocalSky> for LocalSkyBridge {
    fn from(inner: fnv_codemod::local_sky::LocalSky) -> Self {
        Self(inner)
    }
}

impl LocalSkyBridge {
    pub fn active(&self) -> Option<LocalSkyRequest> {
        self.0.active()
    }

    pub fn holds_clock_with(&self, others_in_play: bool) -> bool {
        self.0.holds_clock_with(others_in_play)
    }
}
