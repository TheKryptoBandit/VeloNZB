use crate::config::ServerConfig;
use crate::models::{RoutingStrategy, ServerRuntimeStats};
use dashmap::DashMap;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct ServerHealthState {
    config: ServerConfig,
    active_connections: AtomicUsize,
    bytes_session: AtomicU64,
    bytes_today: AtomicU64,
    bytes_month: AtomicU64,
    bytes_window: AtomicU64,
    current_bps: AtomicU64,
    articles_ok: AtomicU64,
    articles_missing: AtomicU64,
    articles_failed: AtomicU64,
    mutable: Mutex<HealthMutable>,
}

struct HealthMutable {
    ewma_latency_ms: f64,
    consecutive_errors: u32,
    trip_count: u32,
    circuit_open_until: Option<Instant>,
    last_error: Option<String>,
}

/// Multi-server smart router with priority tiers, backup pools, retention filtering,
/// monthly quota checks, EWMA latency scoring, and circuit breakers.
pub struct ServerRouter {
    servers: DashMap<String, ServerHealthState>,
    rr_counter: AtomicUsize,
}

impl Default for ServerRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerRouter {
    pub fn new() -> Self {
        Self {
            servers: DashMap::new(),
            rr_counter: AtomicUsize::new(0),
        }
    }

    pub fn sync_configs(
        &self,
        configs: &[ServerConfig],
        persisted_usage: &[(String, u64, u64)],
    ) {
        let keep: HashSet<&str> = configs.iter().map(|c| c.id.as_str()).collect();
        self.servers.retain(|k, _| keep.contains(k.as_str()));

        for cfg in configs {
            let usage = persisted_usage
                .iter()
                .find(|(id, _, _)| id == &cfg.id)
                .map(|(_, d, m)| (*d, *m));

            if let Some(mut existing) = self.servers.get_mut(&cfg.id) {
                existing.config = cfg.clone();
            } else {
                let (today, month) = usage.unwrap_or((0, 0));
                self.servers.insert(
                    cfg.id.clone(),
                    ServerHealthState {
                        config: cfg.clone(),
                        active_connections: AtomicUsize::new(0),
                        bytes_session: AtomicU64::new(0),
                        bytes_today: AtomicU64::new(today),
                        bytes_month: AtomicU64::new(month),
                        bytes_window: AtomicU64::new(0),
                        current_bps: AtomicU64::new(0),
                        articles_ok: AtomicU64::new(0),
                        articles_missing: AtomicU64::new(0),
                        articles_failed: AtomicU64::new(0),
                        mutable: Mutex::new(HealthMutable {
                            ewma_latency_ms: 40.0,
                            consecutive_errors: 0,
                            trip_count: 0,
                            circuit_open_until: None,
                            last_error: None,
                        }),
                    },
                );
            }
        }
    }

    /// Selects ordered candidate server IDs for an article of age `article_age_days`,
    /// skipping any servers in `tried`, disabled servers, over-quota servers,
    /// servers whose retention cannot cover the article, and open circuit breakers.
    pub fn rank_servers(
        &self,
        article_age_days: f32,
        tried: &HashSet<String>,
        strategy: RoutingStrategy,
    ) -> Vec<ServerConfig> {
        let now = Instant::now();
        let mut candidates: Vec<(bool, u32, f64, ServerConfig)> = Vec::new();

        for entry in self.servers.iter() {
            let st = entry.value();
            let cfg = &st.config;
            if !cfg.enabled || cfg.host.trim().is_empty() || cfg.connections == 0 {
                continue;
            }
            if tried.contains(&cfg.id) {
                continue;
            }
            if cfg.retention_days > 0 && article_age_days > cfg.retention_days as f32 {
                continue;
            }
            if cfg.quota_gb_monthly > 0 {
                let quota_bytes = cfg.quota_gb_monthly.saturating_mul(1024 * 1024 * 1024);
                if st.bytes_month.load(Ordering::Relaxed) >= quota_bytes {
                    continue;
                }
            }

            let m = st.mutable.lock();
            if let Some(until) = m.circuit_open_until {
                if until > now {
                    continue;
                }
            }
            let latency = m.ewma_latency_ms.max(1.0);
            let errs = m.consecutive_errors;
            drop(m);

            let active = st.active_connections.load(Ordering::Relaxed);
            let max_c = cfg.connections.max(1);
            let headroom = ((max_c.saturating_sub(active)) as f64) / (max_c as f64);

            let ok = st.articles_ok.load(Ordering::Relaxed) as f64;
            let miss = st.articles_missing.load(Ordering::Relaxed) as f64;
            let fail = st.articles_failed.load(Ordering::Relaxed) as f64;
            let total = ok + miss + fail;
            let success_rate = if total > 20.0 {
                (ok + 5.0) / (total + 5.0)
            } else {
                0.95
            };

            // Lower score = preferred within the same (backup, priority) tier
            let score = match strategy {
                RoutingStrategy::SmartScore => {
                    let latency_penalty = latency / 100.0;
                    let load_penalty = (1.0 - headroom) * 1.5;
                    let reliability_penalty = (1.0 - success_rate) * 5.0 + (errs as f64) * 2.0;
                    latency_penalty + load_penalty + reliability_penalty
                }
                RoutingStrategy::StrictPriority => 1.0 - headroom,
                RoutingStrategy::RoundRobin => 0.0,
            };

            candidates.push((cfg.backup, cfg.priority, score, cfg.clone()));
        }

        match strategy {
            RoutingStrategy::RoundRobin => {
                candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.3.id.cmp(&b.3.id)));
                let rot = self.rr_counter.fetch_add(1, Ordering::Relaxed);
                let primary_len = candidates.iter().take_while(|c| !c.0).count();
                if primary_len > 1 {
                    candidates[..primary_len].rotate_left(rot % primary_len);
                }
            }
            _ => {
                candidates.sort_by(|a, b| {
                    a.0.cmp(&b.0)
                        .then_with(|| a.1.cmp(&b.1))
                        .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
                });
            }
        }

        candidates.into_iter().map(|c| c.3).collect()
    }

    /// Returns the shortest remaining circuit-breaker cooldown among enabled, untried,
    /// retention-eligible, under-quota servers. Callers MUST wait rather than mark a
    /// segment permanently missing when this returns `Some(_)`.
    pub fn next_circuit_retry(
        &self,
        article_age_days: f32,
        tried: &HashSet<String>,
    ) -> Option<Duration> {
        let now = Instant::now();
        let mut min_wait: Option<Duration> = None;

        for entry in self.servers.iter() {
            let st = entry.value();
            let cfg = &st.config;
            if !cfg.enabled || cfg.host.trim().is_empty() || cfg.connections == 0 {
                continue;
            }
            if tried.contains(&cfg.id) {
                continue;
            }
            if cfg.retention_days > 0 && article_age_days > cfg.retention_days as f32 {
                continue;
            }
            if cfg.quota_gb_monthly > 0 {
                let quota_bytes = cfg.quota_gb_monthly.saturating_mul(1024 * 1024 * 1024);
                if st.bytes_month.load(Ordering::Relaxed) >= quota_bytes {
                    continue;
                }
            }
            let m = st.mutable.lock();
            if let Some(until) = m.circuit_open_until {
                if let Some(rem) = until.checked_duration_since(now) {
                    min_wait = Some(match min_wait {
                        Some(cur) => cur.min(rem),
                        None => rem,
                    });
                }
            }
        }
        min_wait
    }

    /// Returns `true` if at least one enabled, untried, retention-eligible server was
    /// excluded solely because its monthly quota is exhausted.
    pub fn has_quota_blocked_server(
        &self,
        article_age_days: f32,
        tried: &HashSet<String>,
    ) -> bool {
        for entry in self.servers.iter() {
            let st = entry.value();
            let cfg = &st.config;
            if !cfg.enabled || cfg.host.trim().is_empty() || cfg.connections == 0 {
                continue;
            }
            if tried.contains(&cfg.id) {
                continue;
            }
            if cfg.retention_days > 0 && article_age_days > cfg.retention_days as f32 {
                continue;
            }
            if cfg.quota_gb_monthly > 0 {
                let quota_bytes = cfg.quota_gb_monthly.saturating_mul(1024 * 1024 * 1024);
                if st.bytes_month.load(Ordering::Relaxed) >= quota_bytes {
                    return true;
                }
            }
        }
        false
    }

    pub fn set_active_connections(&self, server_id: &str, count: usize) {
        if let Some(st) = self.servers.get(server_id) {
            st.active_connections.store(count, Ordering::Relaxed);
        }
    }

    pub fn inc_active(&self, server_id: &str) {
        if let Some(st) = self.servers.get(server_id) {
            st.active_connections.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn dec_active(&self, server_id: &str) {
        if let Some(st) = self.servers.get(server_id) {
            let mut cur = st.active_connections.load(Ordering::Relaxed);
            while cur > 0 {
                match st.active_connections.compare_exchange_weak(
                    cur,
                    cur - 1,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(next) => cur = next,
                }
            }
        }
    }

    pub fn record_success(&self, server_id: &str, bytes: u64, latency_ms: f64) {
        if let Some(st) = self.servers.get(server_id) {
            st.bytes_session.fetch_add(bytes, Ordering::Relaxed);
            st.bytes_today.fetch_add(bytes, Ordering::Relaxed);
            st.bytes_month.fetch_add(bytes, Ordering::Relaxed);
            st.bytes_window.fetch_add(bytes, Ordering::Relaxed);
            st.articles_ok.fetch_add(1, Ordering::Relaxed);
            let mut m = st.mutable.lock();
            m.ewma_latency_ms = m.ewma_latency_ms * 0.85 + latency_ms * 0.15;
            m.consecutive_errors = 0;
            m.trip_count = 0;
            m.circuit_open_until = None;
        }
    }

    pub fn record_missing(&self, server_id: &str, latency_ms: f64) {
        if let Some(st) = self.servers.get(server_id) {
            st.articles_missing.fetch_add(1, Ordering::Relaxed);
            let mut m = st.mutable.lock();
            m.ewma_latency_ms = m.ewma_latency_ms * 0.9 + latency_ms * 0.1;
            m.consecutive_errors = 0;
            m.trip_count = 0;
            m.circuit_open_until = None;
        }
    }

    /// Records a transport/auth failure and trips the circuit breaker after 5 consecutive errors.
    /// Escalates cooldown once per trip window (`5s -> 10s -> 20s -> 40s -> 60s`) so a burst of
    /// concurrent socket errors does not immediately jump to max backoff.
    /// Returns `true` if the circuit breaker just transitioned to open.
    pub fn record_failure(&self, server_id: &str, error: String) -> bool {
        if let Some(st) = self.servers.get(server_id) {
            st.articles_failed.fetch_add(1, Ordering::Relaxed);
            let mut m = st.mutable.lock();
            m.consecutive_errors = m.consecutive_errors.saturating_add(1);
            m.last_error = Some(error);
            if m.consecutive_errors >= 5 {
                let now = Instant::now();
                let was_open = m
                    .circuit_open_until
                    .map(|u| u > now)
                    .unwrap_or(false);
                if !was_open {
                    m.trip_count = m.trip_count.saturating_add(1);
                    let shift = m.trip_count.saturating_sub(1).min(4);
                    let backoff_secs = (5u64 * (1u64 << shift)).min(60);
                    m.circuit_open_until = Some(now + Duration::from_secs(backoff_secs));
                    return true;
                }
            }
        }
        false
    }

    pub fn reset_circuit(&self, server_id: &str) {
        if let Some(st) = self.servers.get(server_id) {
            let mut m = st.mutable.lock();
            m.consecutive_errors = 0;
            m.trip_count = 0;
            m.circuit_open_until = None;
            m.last_error = None;
        }
    }

    /// Called once per second by telemetry collector to compute per-server B/s.
    pub fn sample_second(&self) -> std::collections::HashMap<String, u64> {
        let mut map = std::collections::HashMap::new();
        for entry in self.servers.iter() {
            let bps = entry.value().bytes_window.swap(0, Ordering::Relaxed);
            entry.value().current_bps.store(bps, Ordering::Relaxed);
            map.insert(entry.key().clone(), bps);
        }
        map
    }

    pub fn snapshot_stats(&self) -> Vec<ServerRuntimeStats> {
        let now = Instant::now();
        let mut out: Vec<ServerRuntimeStats> = self
            .servers
            .iter()
            .map(|entry| {
                let st = entry.value();
                let cfg = &st.config;
                let m = st.mutable.lock();
                let retry_in = m
                    .circuit_open_until
                    .and_then(|u| u.checked_duration_since(now))
                    .map(|d| d.as_secs());
                let circuit_open = retry_in.is_some();
                let ok = st.articles_ok.load(Ordering::Relaxed);
                let missing = st.articles_missing.load(Ordering::Relaxed);
                let failed = st.articles_failed.load(Ordering::Relaxed);
                let total = ok + missing + failed;
                let health_score = if !cfg.enabled {
                    0.0
                } else if circuit_open {
                    10.0
                } else if total == 0 {
                    100.0
                } else {
                    let ratio = (ok as f32 + missing as f32 * 0.4) / (total as f32);
                    (ratio * 100.0 - (m.consecutive_errors as f32 * 10.0)).clamp(0.0, 100.0)
                };

                ServerRuntimeStats {
                    id: cfg.id.clone(),
                    name: cfg.name.clone(),
                    host: cfg.host.clone(),
                    port: cfg.port,
                    tls: cfg.tls,
                    priority: cfg.priority,
                    backup: cfg.backup,
                    enabled: cfg.enabled,
                    retention_days: cfg.retention_days,
                    pipeline_depth: cfg.pipeline_depth,
                    active_connections: st.active_connections.load(Ordering::Relaxed),
                    max_connections: cfg.connections,
                    current_bps: st.current_bps.load(Ordering::Relaxed),
                    ewma_latency_ms: (m.ewma_latency_ms * 10.0).round() / 10.0,
                    bytes_session: st.bytes_session.load(Ordering::Relaxed),
                    bytes_today: st.bytes_today.load(Ordering::Relaxed),
                    bytes_month: st.bytes_month.load(Ordering::Relaxed),
                    quota_gb_monthly: cfg.quota_gb_monthly,
                    articles_ok: ok,
                    articles_missing: missing,
                    articles_failed: failed,
                    health_score,
                    circuit_open,
                    circuit_retry_in_secs: retry_in,
                    last_error: m.last_error.clone(),
                }
            })
            .collect();

        out.sort_by(|a, b| {
            a.backup
                .cmp(&b.backup)
                .then_with(|| a.priority.cmp(&b.priority))
                .then_with(|| a.name.cmp(&b.name))
        });
        out
    }

    pub fn total_enabled_connections(&self) -> usize {
        self.servers
            .iter()
            .filter(|e| e.value().config.enabled && !e.value().config.host.trim().is_empty())
            .map(|e| e.value().config.connections)
            .sum()
    }

    pub fn active_connections_total(&self) -> usize {
        self.servers
            .iter()
            .map(|e| e.value().active_connections.load(Ordering::Relaxed))
            .sum()
    }

    /// Returns `true` if at least one enabled primary (non-backup) server — or any enabled server
    /// when only backup servers exist — currently has an unused connection slot and a closed circuit.
    pub fn has_idle_dispatch_slot(&self) -> bool {
        let now = Instant::now();
        let mut has_primary = false;
        let mut primary_idle = false;
        let mut any_idle = false;
        for entry in self.servers.iter() {
            let st = entry.value();
            let cfg = &st.config;
            if !cfg.enabled || cfg.host.trim().is_empty() || cfg.connections == 0 {
                continue;
            }
            if !cfg.backup {
                has_primary = true;
            }
            let open = st
                .mutable
                .lock()
                .circuit_open_until
                .map(|u| u > now)
                .unwrap_or(false);
            if open {
                continue;
            }
            if st.active_connections.load(Ordering::Relaxed) < cfg.connections {
                any_idle = true;
                if !cfg.backup {
                    primary_idle = true;
                }
            }
        }
        if has_primary {
            primary_idle
        } else {
            any_idle
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_server(id: &str, priority: u32, backup: bool, retention: u32) -> ServerConfig {
        ServerConfig {
            id: id.into(),
            name: id.into(),
            host: "news.example.com".into(),
            connections: 10,
            priority,
            backup,
            retention_days: retention,
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn filters_retention_respects_backup_and_latency() {
        let router = ServerRouter::new();
        router.sync_configs(
            &[
                mk_server("backup", 0, true, 5000),
                mk_server("short_ret", 0, false, 300),
                mk_server("slow_pri", 0, false, 3000),
                mk_server("fast_pri", 0, false, 3000),
            ],
            &[],
        );

        for _ in 0..10 {
            router.record_success("slow_pri", 1024, 180.0);
            router.record_success("fast_pri", 1024, 15.0);
        }

        let ranked = router.rank_servers(1000.0, &HashSet::new(), RoutingStrategy::SmartScore);
        let ids: Vec<&str> = ranked.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["fast_pri", "slow_pri", "backup"]);
    }

    #[test]
    fn circuit_breaker_opens_after_five_failures() {
        let router = ServerRouter::new();
        router.sync_configs(&[mk_server("s1", 0, false, 0)], &[]);
        for i in 0..5 {
            let tripped = router.record_failure("s1", "timeout".into());
            assert_eq!(tripped, i == 4);
        }
        assert!(router
            .rank_servers(1.0, &HashSet::new(), RoutingStrategy::SmartScore)
            .is_empty());
        // Must report remaining cooldown instead of looking permanently missing,
        // and burst errors while already open must NOT jump straight to max backoff.
        for _ in 0..15 {
            assert!(!router.record_failure("s1", "burst".into()));
        }
        let retry = router
            .next_circuit_retry(1.0, &HashSet::new())
            .expect("circuit retry should be present");
        assert!(retry <= Duration::from_secs(5));
        router.reset_circuit("s1");
        assert!(router.next_circuit_retry(1.0, &HashSet::new()).is_none());
        assert_eq!(
            router
                .rank_servers(1.0, &HashSet::new(), RoutingStrategy::SmartScore)
                .len(),
            1
        );
    }
}
