//! Host-scoped strategy hedging with strict budgets and phase-pure history.
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureClass {
    Connect,
    Tls,
    App,
    PlannerError,
    StrategyInvalid,
}

impl FailureClass {
    pub fn counts_for_strategy(self) -> bool {
        matches!(self, FailureClass::Tls | FailureClass::App)
    }
    pub fn service_neutral(self) -> bool {
        matches!(
            self,
            FailureClass::PlannerError | FailureClass::StrategyInvalid
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AttemptOutcome {
    pub strategy: usize,
    pub ok: bool,
    pub bytes: usize,
    pub latency_ms: u64,
    pub failure: Option<FailureClass>,
}

impl AttemptOutcome {
    pub fn success(strategy: usize, bytes: usize, latency_ms: u64) -> Self {
        Self {
            strategy,
            ok: true,
            bytes,
            latency_ms,
            failure: None,
        }
    }
    pub fn failure(strategy: usize, bytes: usize, latency_ms: u64, failure: FailureClass) -> Self {
        Self {
            strategy,
            ok: false,
            bytes,
            latency_ms,
            failure: Some(failure),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HedgeConfig {
    pub max_parallel: usize,
    pub min_interval_ms: u64,
    pub recent_failure_ms: u64,
    pub success_ttl_ms: u64,
}

impl Default for HedgeConfig {
    fn default() -> Self {
        Self {
            max_parallel: 3,
            min_interval_ms: 60_000,
            recent_failure_ms: 60_000,
            success_ttl_ms: 600_000,
        }
    }
}

#[derive(Debug, Default, Clone)]
struct HostState {
    last_success: Option<(usize, u64)>,
    last_failure_ms: Option<u64>,
    last_race_ms: Option<u64>,
    strategy_failures: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaceResult {
    pub winner: usize,
    pub bytes_winner: usize,
    pub bytes_losers: usize,
    pub attempts: usize,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HedgeError {
    NoHistory,
    BudgetExceeded,
    Cooldown,
    NoSuccess,
}

pub type AttemptFuture = Pin<Box<dyn Future<Output = AttemptOutcome> + Send + 'static>>;

pub struct HedgingRouter {
    config: HedgeConfig,
    hosts: Mutex<HashMap<String, HostState>>,
}

impl HedgingRouter {
    pub fn new(config: HedgeConfig) -> Self {
        Self {
            config,
            hosts: Mutex::new(HashMap::new()),
        }
    }

    pub fn config(&self) -> &HedgeConfig {
        &self.config
    }

    pub fn note_success(&self, host: &str, strategy: usize, now_ms: u64) {
        let mut h = self.hosts.lock().unwrap();
        let s = h.entry(host.to_string()).or_default();
        s.last_success = Some((strategy, now_ms));
        s.strategy_failures = 0;
    }

    pub fn note_failure(&self, host: &str, class: FailureClass, now_ms: u64) {
        let mut h = self.hosts.lock().unwrap();
        let s = h.entry(host.to_string()).or_default();
        if class.counts_for_strategy() {
            s.strategy_failures += 1;
            s.last_failure_ms = Some(now_ms);
        } else if class.service_neutral() {
            // Configuration errors are shown, not counted and not escalated.
        } else {
            // Connect/pre-flight: no strategy credit.
        }
    }

    fn ready(&self, host: &str, now_ms: u64) -> Result<HostState, HedgeError> {
        let h = self.hosts.lock().unwrap();
        let s = h.get(host).cloned().unwrap_or_default();
        let Some((_, success_at)) = s.last_success else {
            return Err(HedgeError::NoHistory);
        };
        if now_ms.saturating_sub(success_at) > self.config.success_ttl_ms {
            return Err(HedgeError::NoSuccess);
        }
        let Some(fail_at) = s.last_failure_ms else {
            return Err(HedgeError::NoHistory);
        };
        if now_ms.saturating_sub(fail_at) > self.config.recent_failure_ms {
            return Err(HedgeError::NoHistory);
        }
        if let Some(last) = s.last_race_ms {
            if now_ms.saturating_sub(last) < self.config.min_interval_ms {
                return Err(HedgeError::Cooldown);
            }
        }
        Ok(s)
    }

    pub fn should_hedge(&self, host: &str, now_ms: u64) -> bool {
        self.ready(host, now_ms).is_ok()
    }

    /// Race attempts in parallel. The first TLS/app success wins; the rest are
    /// aborted immediately. At most `max_parallel` attempts are observed.
    pub async fn race<F>(
        &self,
        host: &str,
        strategies: &[usize],
        now_ms: u64,
        attempt: F,
    ) -> Result<RaceResult, HedgeError>
    where
        F: Fn(usize) -> AttemptFuture + Send + Sync + 'static,
    {
        let _state = self.ready(host, now_ms)?;
        if strategies.len() > self.config.max_parallel {
            return Err(HedgeError::BudgetExceeded);
        }
        if let Ok(mut h) = self.hosts.lock() {
            h.entry(host.to_string()).or_default().last_race_ms = Some(now_ms);
        }
        let attempt = Arc::new(attempt);
        let mut join = tokio::task::JoinSet::new();
        for &strategy in strategies.iter().take(self.config.max_parallel) {
            let attempt = attempt.clone();
            join.spawn(async move { attempt(strategy).await });
        }
        let mut bytes_losers = 0usize;
        while let Some(joined) = join.join_next().await {
            let outcome = match joined {
                Ok(o) => o,
                Err(_) => continue,
            };
            if outcome.ok {
                join.abort_all();
                self.note_success(host, outcome.strategy, now_ms);
                return Ok(RaceResult {
                    winner: outcome.strategy,
                    bytes_winner: outcome.bytes,
                    bytes_losers,
                    attempts: strategies.len().min(self.config.max_parallel),
                    latency_ms: outcome.latency_ms,
                });
            }
            bytes_losers += outcome.bytes;
            if let Some(class) = outcome.failure {
                self.note_failure(host, class, now_ms);
            }
        }
        Err(HedgeError::NoSuccess)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    fn ready_router(max_parallel: usize) -> HedgingRouter {
        let r = HedgingRouter::new(HedgeConfig {
            max_parallel,
            min_interval_ms: 0,
            ..Default::default()
        });
        r.note_success("pbs.twimg.com", 0, 1_000);
        r.note_failure("pbs.twimg.com", FailureClass::Tls, 2_000);
        r
    }

    #[tokio::test]
    async fn hedging_picks_fastest_success() {
        let r = ready_router(3);
        let out = r
            .race("pbs.twimg.com", &[1, 2], 3_000, |strategy| {
                Box::pin(async move {
                    let delay = if strategy == 1 { 50 } else { 10 };
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    AttemptOutcome::success(strategy, 1000, delay)
                })
            })
            .await
            .unwrap();
        assert_eq!(out.winner, 2);
        assert_eq!(out.bytes_losers, 0);
    }

    #[tokio::test]
    async fn hedging_cancels_losers() {
        let r = ready_router(3);
        let loser_completed = Arc::new(AtomicBool::new(false));
        let flag = loser_completed.clone();
        let out = r
            .race("pbs.twimg.com", &[1, 2], 3_000, move |strategy| {
                let flag = flag.clone();
                Box::pin(async move {
                    if strategy == 1 {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        flag.store(true, Ordering::SeqCst);
                        AttemptOutcome::failure(strategy, 500, 100, FailureClass::Tls)
                    } else {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                        AttemptOutcome::success(strategy, 800, 5)
                    }
                })
            })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(out.winner, 2);
        assert!(
            !loser_completed.load(Ordering::SeqCst),
            "loser must be aborted"
        );
    }

    #[tokio::test]
    async fn hedging_respects_budget_cap() {
        let r = ready_router(2);
        let e = r
            .race("pbs.twimg.com", &[1, 2, 3], 3_000, |strategy| {
                Box::pin(async move { AttemptOutcome::success(strategy, 1, 1) })
            })
            .await;
        assert_eq!(e, Err(HedgeError::BudgetExceeded));
    }

    #[tokio::test]
    async fn hedging_skips_all_failing_host() {
        let r = HedgingRouter::new(HedgeConfig::default());
        r.note_failure("redirector.googlevideo.com", FailureClass::Tls, 5_000);
        assert!(!r.should_hedge("redirector.googlevideo.com", 6_000));
        let e = r
            .race("redirector.googlevideo.com", &[1, 2], 6_000, |strategy| {
                Box::pin(async move { AttemptOutcome::failure(strategy, 0, 1, FailureClass::Tls) })
            })
            .await;
        assert_eq!(e, Err(HedgeError::NoHistory));
    }

    #[tokio::test]
    async fn planner_error_does_not_escalate() {
        let r = HedgingRouter::new(HedgeConfig::default());
        r.note_failure("pbs.twimg.com", FailureClass::PlannerError, 5_000);
        assert!(!r.should_hedge("pbs.twimg.com", 6_000));
    }
}
