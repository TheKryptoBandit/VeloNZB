use chrono::Utc;
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use sysinfo::{Disks, System};
use tokio::sync::broadcast;
use velonzb_core::models::{LogEntry, TelemetrySnapshot, WsEvent};

const RING_CAPACITY: usize = 300; // 5 minutes at 1-second granularity

pub struct TelemetryHub {
    bytes_window: AtomicU64,
    articles_window: AtomicU64,
    disk_bytes_window: AtomicU64,
    log_seq: AtomicU64,
    history: Mutex<VecDeque<TelemetrySnapshot>>,
    logs: Mutex<VecDeque<LogEntry>>,
    warnings: Mutex<VecDeque<(chrono::DateTime<Utc>, String)>>,
    log_cap: usize,
    sys: Mutex<System>,
    disks: Mutex<Disks>,
    tx: broadcast::Sender<WsEvent>,
}

impl TelemetryHub {
    pub fn new(log_cap: usize) -> Self {
        let (tx, _) = broadcast::channel(512);
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let disks = Disks::new_with_refreshed_list();
        Self {
            bytes_window: AtomicU64::new(0),
            articles_window: AtomicU64::new(0),
            disk_bytes_window: AtomicU64::new(0),
            log_seq: AtomicU64::new(1),
            history: Mutex::new(VecDeque::with_capacity(RING_CAPACITY)),
            logs: Mutex::new(VecDeque::with_capacity(log_cap.max(100))),
            warnings: Mutex::new(VecDeque::with_capacity(100)),
            log_cap: log_cap.max(100),
            sys: Mutex::new(sys),
            disks: Mutex::new(disks),
            tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<WsEvent> {
        self.tx.subscribe()
    }

    pub fn broadcast(&self, event: WsEvent) {
        let _ = self.tx.send(event);
    }

    pub fn add_downloaded_bytes(&self, n: u64) {
        self.bytes_window.fetch_add(n, Ordering::Relaxed);
    }

    pub fn add_article(&self) {
        self.articles_window.fetch_add(1, Ordering::Relaxed);
    }

    pub fn add_disk_written_bytes(&self, n: u64) {
        self.disk_bytes_window.fetch_add(n, Ordering::Relaxed);
    }

    pub fn push_log(&self, level: &str, target: &str, message: impl Into<String>) {
        let msg = message.into();
        let entry = LogEntry {
            id: self.log_seq.fetch_add(1, Ordering::Relaxed),
            timestamp: Utc::now(),
            level: level.to_uppercase(),
            target: target.to_string(),
            message: msg.clone(),
        };
        match entry.level.as_str() {
            "ERROR" => tracing::error!(component = target, "{msg}"),
            "WARN" => tracing::warn!(component = target, "{msg}"),
            "DEBUG" => tracing::debug!(component = target, "{msg}"),
            _ => tracing::info!(component = target, "{msg}"),
        }
        {
            let mut logs = self.logs.lock();
            if logs.len() >= self.log_cap {
                logs.pop_front();
            }
            logs.push_back(entry.clone());
        }
        if level.eq_ignore_ascii_case("WARN") || level.eq_ignore_ascii_case("ERROR") {
            let mut warns = self.warnings.lock();
            if warns.len() >= 100 {
                warns.pop_front();
            }
            warns.push_back((entry.timestamp, msg.clone()));
            self.broadcast(WsEvent::Warning {
                message: msg,
                timestamp: entry.timestamp,
            });
        }
        self.broadcast(WsEvent::Log(entry));
    }

    pub fn recent_logs(&self, limit: usize) -> Vec<LogEntry> {
        let logs = self.logs.lock();
        let skip = logs.len().saturating_sub(limit.max(1));
        logs.iter().skip(skip).cloned().collect()
    }

    pub fn recent_warnings(&self) -> Vec<(chrono::DateTime<Utc>, String)> {
        self.warnings.lock().iter().cloned().collect()
    }

    pub fn clear_warnings(&self) {
        self.warnings.lock().clear();
    }

    pub fn history(&self) -> Vec<TelemetrySnapshot> {
        self.history.lock().iter().cloned().collect()
    }

    pub fn latest(&self) -> Option<TelemetrySnapshot> {
        self.history.lock().back().cloned()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_tick(
        &self,
        speed_limit_kbps: u64,
        speed_limit_percent: u8,
        paused: bool,
        postproc_paused: bool,
        active_connections: usize,
        total_connections: usize,
        cache_used_bytes: u64,
        cache_limit_bytes: u64,
        cache_flushes_total: u64,
        incomplete_dir: &Path,
        complete_dir: &Path,
        queue_count: usize,
        queue_remaining_bytes: u64,
        active_direct_unpacks: usize,
        active_postprocs: usize,
        yenc_simd_backend: String,
        per_server_bps: HashMap<String, u64>,
        refresh_sys: bool,
    ) -> TelemetrySnapshot {
        let speed_bps = self.bytes_window.swap(0, Ordering::Relaxed);
        let articles_per_sec = self.articles_window.swap(0, Ordering::Relaxed) as f32;
        let disk_write_bps = self.disk_bytes_window.swap(0, Ordering::Relaxed);

        let (cpu_percent, mem_rss, mem_total) = {
            let mut sys = self.sys.lock();
            if refresh_sys {
                sys.refresh_cpu_usage();
                sys.refresh_memory();
                if let Ok(pid) = sysinfo::get_current_pid() {
                    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
                }
            }
            let cpu = sys.global_cpu_usage();
            let rss = sysinfo::get_current_pid()
                .ok()
                .and_then(|pid| sys.process(pid))
                .map(|p| p.memory())
                .unwrap_or(0);
            (cpu, rss, sys.total_memory())
        };

        let ((inc_free, inc_total), (cmp_free, cmp_total)) = {
            let mut disks = self.disks.lock();
            if refresh_sys {
                disks.refresh(true);
            }
            (
                disk_space_for(&disks, incomplete_dir),
                disk_space_for(&disks, complete_dir),
            )
        };

        let snap = TelemetrySnapshot {
            timestamp: Utc::now().timestamp(),
            speed_bps,
            speed_limit_kbps,
            speed_limit_percent,
            paused,
            postproc_paused,
            articles_per_sec,
            active_connections,
            total_connections,
            cache_used_bytes,
            cache_limit_bytes,
            cache_flushes_total,
            disk_write_bps,
            cpu_percent: (cpu_percent * 10.0).round() / 10.0,
            memory_rss_bytes: mem_rss,
            memory_total_bytes: mem_total,
            incomplete_free_bytes: inc_free,
            incomplete_total_bytes: inc_total,
            complete_free_bytes: cmp_free,
            complete_total_bytes: cmp_total,
            queue_count,
            queue_remaining_bytes,
            active_direct_unpacks,
            active_postprocs,
            yenc_simd_backend,
            per_server_bps,
        };

        {
            let mut h = self.history.lock();
            if h.len() >= RING_CAPACITY {
                h.pop_front();
            }
            h.push_back(snap.clone());
        }
        self.broadcast(WsEvent::Telemetry(snap.clone()));
        snap
    }
}

fn disk_space_for(disks: &Disks, path: &Path) -> (u64, u64) {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // Strip Windows verbatim prefix `\\?\` when matching mount points
    let target_str = canonical.to_string_lossy();
    let normalized = target_str.strip_prefix(r"\\?\").unwrap_or(&target_str);
    let normalized_path = Path::new(normalized);

    let mut best: Option<(usize, u64, u64)> = None;
    for d in disks.list() {
        let mount = d.mount_point();
        let m_str = mount.to_string_lossy();
        if normalized_path.starts_with(mount)
            || normalized
                .to_lowercase()
                .starts_with(&m_str.to_lowercase())
        {
            let len = m_str.len();
            if best.map(|b| len > b.0).unwrap_or(true) {
                best = Some((len, d.available_space(), d.total_space()));
            }
        }
    }
    best.map(|(_, a, t)| (a, t)).unwrap_or((0, 0))
}
