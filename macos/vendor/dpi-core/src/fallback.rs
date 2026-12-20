//! Instant engine fallback flag. The Android service reads it before starting
//! a new engine process; established sockets keep their current owner.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct FallbackSwitch {
    ciadpi: Arc<AtomicBool>,
}

impl FallbackSwitch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Switch to the legacy ciadpi binary without restarting the app.
    pub fn use_ciadpi(&self) {
        self.ciadpi.store(true, Ordering::Release);
    }

    /// Switch back to the Rust engine.
    pub fn use_native(&self) {
        self.ciadpi.store(false, Ordering::Release);
    }

    pub fn is_ciadpi(&self) -> bool {
        self.ciadpi.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_flag_switches_without_restart_state() {
        let f = FallbackSwitch::new();
        assert!(!f.is_ciadpi());
        f.use_ciadpi();
        assert!(f.is_ciadpi());
        f.use_native();
        assert!(!f.is_ciadpi());
    }
}
