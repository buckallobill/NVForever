use std::sync::{Arc, Mutex};

pub(super) const MAX_VISUAL_LOG_CALLS: usize = 16;
pub(super) const MAX_VISUAL_LOG_BYTES: usize = 8192;

pub(super) type SharedLog = Arc<Mutex<VisualLog>>;

pub(super) struct VisualLog {
    calls: usize,
    bytes: usize,
}

impl Default for VisualLog {
    fn default() -> Self {
        Self {
            calls: MAX_VISUAL_LOG_CALLS,
            bytes: MAX_VISUAL_LOG_BYTES,
        }
    }
}

impl VisualLog {
    #[cfg(test)]
    pub(super) fn remaining(&self) -> (usize, usize) {
        (self.calls, self.bytes)
    }
    pub(super) fn allow(&mut self, bytes: usize) -> bool {
        if self.calls == 0 || self.bytes < bytes {
            return false;
        }
        self.calls -= 1;
        self.bytes -= bytes;
        true
    }
}
