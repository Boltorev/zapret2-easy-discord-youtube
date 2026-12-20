//! Strategy routing for hot swap.
//!
//! An established stream keeps the `(generation, Strategy)` snapshot it took
//! at accept time; a switch only affects streams accepted after it. The Android
//! socket writer plugs into this contract in Stage 2.

use crate::strategy::Strategy;
use std::sync::{Arc, Mutex, RwLock};

#[derive(Clone)]
pub struct HotSwapRouter {
    inner: Arc<RwLock<(u64, Arc<Strategy>)>>,
}

#[derive(Clone)]
pub struct StrategySnapshot {
    pub generation: u64,
    pub strategy: Arc<Strategy>,
}

/// Probe receive buffer used by the hot-swap download test.
pub const HOTSWAP_RCVBUF: usize = 4096;

/// Monotonic timeline for the listener monitor, download and restart events.
#[derive(Debug, Default)]
pub struct HotSwapTimeline {
    events: Mutex<Vec<(u64, &'static str)>>,
}

impl HotSwapTimeline {
    pub fn record(&self, at_ms: u64, kind: &'static str) {
        self.events.lock().expect("timeline").push((at_ms, kind));
    }

    pub fn events(&self) -> Vec<(u64, &'static str)> {
        self.events.lock().expect("timeline").clone()
    }

    pub fn is_monotonic(&self) -> bool {
        self.events().windows(2).all(|w| w[0].0 <= w[1].0)
    }

    pub fn downtime_ms(&self) -> u64 {
        let e = self.events();
        match (
            e.iter().find(|x| x.1 == "stop"),
            e.iter().find(|x| x.1 == "start"),
        ) {
            (Some(stop), Some(start)) if start.0 >= stop.0 => start.0 - stop.0,
            _ => 0,
        }
    }
}

impl HotSwapRouter {
    pub fn new(strategy: Strategy) -> Self {
        Self {
            inner: Arc::new(RwLock::new((0, Arc::new(strategy)))),
        }
    }

    /// Snapshot for one new connection. Established connections never re-read.
    pub fn snapshot(&self) -> (u64, Arc<Strategy>) {
        self.inner.read().expect("router poisoned").clone()
    }

    pub fn snapshot_arc(&self) -> StrategySnapshot {
        let (generation, strategy) = self.snapshot();
        StrategySnapshot {
            generation,
            strategy,
        }
    }

    /// Publish a new strategy atomically. Returns the new generation.
    pub fn switch(&self, strategy: Strategy) -> u64 {
        let mut guard = self.inner.write().expect("router poisoned");
        guard.0 += 1;
        guard.1 = Arc::new(strategy);
        guard.0
    }

    pub fn generation(&self) -> u64 {
        self.inner.read().expect("router poisoned").0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::{Primitive, Strategy};
    use indexmap::IndexMap;

    fn strategy(name: &str) -> Strategy {
        Strategy {
            schema: 1,
            name: name.into(),
            default: vec![Primitive::Split { pos: 1 }],
            position_policy: Default::default(),
            hosts: IndexMap::new(),
        }
    }

    #[test]
    fn timeline_monotonic_and_zero_downtime_target() {
        let t = HotSwapTimeline::default();
        t.record(0, "listener");
        t.record(10, "download");
        t.record(20, "stop");
        t.record(20, "start");
        t.record(30, "restart_broadcast");
        assert!(t.is_monotonic());
        assert_eq!(t.downtime_ms(), 0);
        assert_eq!(t.events().len(), 5);
    }

    #[test]
    fn arc_snapshot_survives_switch() {
        let router = HotSwapRouter::new(strategy("old"));
        let snap = router.snapshot_arc();
        assert_eq!(snap.generation, 0);
        assert_eq!(snap.strategy.name, "old");
        router.switch(strategy("new"));
        assert_eq!(snap.strategy.name, "old");
        assert_eq!(router.snapshot_arc().strategy.name, "new");
    }

    #[test]
    fn switched_strategy_is_used_by_next_connection_only() {
        let router = HotSwapRouter::new(strategy("old"));
        let established = router.snapshot();
        let new_generation = router.switch(strategy("swapped"));
        let next = router.snapshot();
        assert_eq!(new_generation, 1);
        assert_eq!(established.0, 0);
        assert_eq!(established.1.name, "old");
        assert_eq!(next.0, 1);
        assert_eq!(next.1.name, "swapped");
    }

    #[test]
    fn established_snapshot_survives_switch() {
        let router = HotSwapRouter::new(strategy("old"));
        let established = router.snapshot();
        assert_eq!(established.0, 0);
        assert_eq!(established.1.name, "old");

        let gen = router.switch(strategy("new"));
        assert_eq!(gen, 1);
        assert_eq!(router.snapshot().1.name, "new");
        // The established connection still uses the old snapshot.
        assert_eq!(established.1.name, "old");
    }
}
