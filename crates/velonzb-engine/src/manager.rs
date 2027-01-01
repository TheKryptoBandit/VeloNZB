use crate::db::Database;
use crate::direct_unpack::DirectUnpackCoordinator;
use crate::disk::ArticleCacheWriter;
use crate::postproc;
use crate::rss::{self, RssFeedStatus, RssItem};
use crate::scheduler::ScheduleTracker;
use crate::telemetry::TelemetryHub;
use crate::updater::{
    install_staged_binary, perform_rollback, staged_binary_path, UpdateManager,
};
use crate::watcher;
use crate::webhooks::WebhookDispatcher;
use chrono::Utc;
use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use reqwest::Client;
use serde_json::json;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use velonzb_core::archive_probe;
use velonzb_core::codec;
use velonzb_core::config::{
    AppConfig, RssFeedConfig, ScheduleAction, ServerConfig, UnwantedExtensionAction,
};
use velonzb_core::error::{Result, VeloError};
use velonzb_core::models::{
    AddNzbOptions, ExternalToolStatus, FileKind, HistoryRecord, JobFileRecord, JobRecord,
    JobStatus, JobView, LogEntry, NzbInspectFile, NzbInspectResult, SegmentRecord, SegmentState,
    ServerAnalyticsResponse, ServerAnalyticsSummary, ServerDailyUsage, ServerRetentionMatch,
    ServerRuntimeStats, ServerTestResult, StageLogEntry, TelemetrySnapshot, WebhookEvent, WsEvent,
    YencBenchmarkResult,
};
use velonzb_core::nntp::{self, BodyResult, NntpPool};
use velonzb_core::nzb;
use velonzb_core::par2;
use velonzb_core::router::ServerRouter;
use velonzb_core::rules::{self, RuleEvalContext, RuleOutcome};
use velonzb_core::sab_import::{self, SabImportOptions, SabImportReport};
use velonzb_core::sfv;
use velonzb_core::sorter;
use velonzb_core::throttle::BandwidthLimiter;
use velonzb_core::updater::{
    managed_binary_path, UpdatePhase, UpdateStatus, UPDATE_RESTART_EXIT_CODE,
};
use velonzb_core::yenc;

#[derive(Default)]
struct ServerUsageDelta {
    bytes: u64,
    ok: u64,
    missing: u64,
    failed: u64,
    latency_sum_ms: f64,
    latency_samples: u64,
}

struct ActiveJobRuntime {
    job: Mutex<JobRecord>,
    files: DashMap<i64, JobFileRecord>,
    pending: Mutex<VecDeque<PendingSegment>>,
    inflight: AtomicUsize,
    bytes_window: AtomicU64,
    speed_bps: AtomicU64,
    cancelled: AtomicBool,
    paused: AtomicBool,
    par2_unhold_attempted: AtomicBool,
    precheck_done: AtomicBool,
    job_limiter: Option<Arc<BandwidthLimiter>>,
    stage_log: Mutex<Vec<StageLogEntry>>,
    download_start: Mutex<Option<Instant>>,
    download_elapsed_secs: Mutex<f64>,
    pending_db_segments: Mutex<Vec<(i64, SegmentState)>>,
    header_names: DashMap<i64, String>,
}

#[derive(Debug, Clone)]
struct PendingSegment {
    seg: SegmentRecord,
    filename: String,
    fallback_offset: u64,
    age_days: f32,
    tried_servers: HashSet<String>,
    retries: u32,
}

pub struct DownloadManager {
    config_path: PathBuf,
    config: RwLock<AppConfig>,
    db: Arc<Database>,
    router: Arc<ServerRouter>,
    pool: Arc<NntpPool>,
    limiter: Arc<BandwidthLimiter>,
    disk: Arc<ArticleCacheWriter>,
    direct_unpack: Arc<DirectUnpackCoordinator>,
    telemetry: Arc<TelemetryHub>,
    webhooks: WebhookDispatcher,
    http_client: Client,
    global_paused: AtomicBool,
    pause_until: Mutex<Option<Instant>>,
    postproc_paused: AtomicBool,
    shutdown: AtomicBool,
    shutdown_notify: Notify,
    work_notify: Notify,
    active_jobs: DashMap<String, Arc<ActiveJobRuntime>>,
    server_pipeline_override: DashMap<String, usize>,
    server_connect_backoff: DashMap<String, Instant>,
    server_limit_logged: DashMap<String, Instant>,
    postproc_sem: Arc<Semaphore>,
    move_sem: Arc<Semaphore>,
    active_postprocs: AtomicUsize,
    rss_status: DashMap<String, RssFeedStatus>,
    rss_last_poll: DashMap<String, Instant>,
    started_at: Instant,
    speed_override_kbps: AtomicU64,
    server_usage_delta: Mutex<HashMap<String, ServerUsageDelta>>,
    low_disk_warned: AtomicBool,
    updater: Arc<UpdateManager>,
}

impl DownloadManager {
    pub fn new(config_path: PathBuf, config: AppConfig) -> Result<Arc<Self>> {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        config.ensure_directories()?;
        let db_path = config.paths.data_dir.join("velonzb.db");
        let db = Arc::new(Database::open(&db_path)?);
        db.reset_inflight_on_startup()?;
        let _ = db.prune_old_history(config.engine.history_retention_days);

        let usage = db.load_server_usage_summary()?;
        let router = Arc::new(ServerRouter::new());
        router.sync_configs(&config.servers, &usage);

        let pool = Arc::new(NntpPool::default());
        pool.sync_configs(&config.servers);

        let telemetry = Arc::new(TelemetryHub::new(config.engine.log_buffer_size));
        let limiter = Arc::new(BandwidthLimiter::new(
            config.engine.effective_speed_limit_bps(),
        ));
        let disk = Arc::new(ArticleCacheWriter::new(
            config.engine.article_cache_mb,
            config.engine.preallocate_files,
            Arc::clone(&telemetry),
        ));
        let direct_unpack = Arc::new(DirectUnpackCoordinator::new(
            config.engine.direct_unpack_threads,
        ));
        let postproc_sem = Arc::new(Semaphore::new(config.engine.postproc_threads.max(1)));
        let move_sem = Arc::new(Semaphore::new(2));

        let http_client = Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(format!("VeloNZB/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| Client::new());

        let mgr = Arc::new(Self {
            config_path,
            config: RwLock::new(config),
            db,
            router,
            pool,
            limiter,
            disk,
            direct_unpack,
            telemetry,
            webhooks: WebhookDispatcher::new(),
            http_client,
            global_paused: AtomicBool::new(false),
            pause_until: Mutex::new(None),
            postproc_paused: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            shutdown_notify: Notify::new(),
            work_notify: Notify::new(),
            active_jobs: DashMap::new(),
            server_pipeline_override: DashMap::new(),
            server_connect_backoff: DashMap::new(),
            server_limit_logged: DashMap::new(),
            postproc_sem,
            move_sem,
            active_postprocs: AtomicUsize::new(0),
            rss_status: DashMap::new(),
            rss_last_poll: DashMap::new(),
            started_at: Instant::now(),
            speed_override_kbps: AtomicU64::new(0),
            server_usage_delta: Mutex::new(HashMap::new()),
            low_disk_warned: AtomicBool::new(false),
            updater: Arc::new(UpdateManager::new()),
        });

        if mgr.config.read().engine.prioritize_episodes_by_season_order {
            let _ = mgr.apply_season_order_sort(false);
        }

        mgr.telemetry.push_log(
            "INFO",
            "engine",
            format!(
                "VeloNZB engine initialized (yEnc backend: {})",
                yenc::active_backend_name(mgr.config.read().engine.simd_yenc)
            ),
        );

        Ok(mgr)
    }

    /// Spawns background worker loops (telemetry, scheduler, RSS, watched folders, download dispatcher).
    pub fn start(self: &Arc<Self>) {
        // 1. Telemetry + Scheduler + Low-disk guard + Usage persistence + Idle pool reaper
        let m1 = Arc::clone(self);
        tokio::spawn(async move {
            let mut sched = ScheduleTracker::new();
            let mut tick_count: u64 = 0;
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                    _ = m1.shutdown_notify.notified() => break,
                }
                if m1.shutdown.load(Ordering::Relaxed) {
                    break;
                }
                tick_count += 1;

                // Auto-resume if timed pause has expired
                let expired = {
                    let mut pu = m1.pause_until.lock();
                    if let Some(until) = *pu {
                        if Instant::now() >= until {
                            *pu = None;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if expired && m1.is_paused() {
                    m1.telemetry
                        .push_log("INFO", "queue", "Timed pause elapsed — resuming queue");
                    m1.set_paused(false);
                }

                // Update per-job speed windows
                for entry in m1.active_jobs.iter() {
                    let rt = entry.value();
                    let bps = rt.bytes_window.swap(0, Ordering::Relaxed);
                    rt.speed_bps.store(bps, Ordering::Relaxed);
                }

                let per_server_bps = m1.router.sample_second();
                let cfg = m1.config.read().clone();
                let jobs = m1.db.list_jobs().unwrap_or_default();
                let queue_count = jobs.len();
                let remaining_bytes: u64 = jobs
                    .iter()
                    .filter(|j| !j.status.is_terminal())
                    .map(|j| {
                        let live_dl = m1
                            .active_jobs
                            .get(&j.id)
                            .map(|r| r.job.lock().downloaded_bytes)
                            .unwrap_or(j.downloaded_bytes);
                        j.total_bytes
                            .saturating_sub(j.par2_held_bytes)
                            .saturating_sub(live_dl)
                    })
                    .sum();

                let effective_kbps = m1.current_speed_limit_kbps();
                let snap = m1.telemetry.record_tick(
                    effective_kbps,
                    cfg.engine.speed_limit_percent,
                    m1.is_paused(),
                    m1.is_postproc_paused(),
                    m1.router.active_connections_total(),
                    m1.router.total_enabled_connections(),
                    m1.disk.used_bytes(),
                    m1.disk.limit_bytes(),
                    m1.disk.flushes_total(),
                    &cfg.paths.incomplete_dir,
                    &cfg.paths.complete_dir,
                    queue_count,
                    remaining_bytes,
                    m1.direct_unpack.active_count(),
                    m1.active_postprocs.load(Ordering::Relaxed),
                    yenc::active_backend_name(cfg.engine.simd_yenc).to_string(),
                    per_server_bps,
                    tick_count % 2 == 1,
                );

                // Broadcast server stats every 2 seconds
                if tick_count % 2 == 0 {
                    m1.telemetry
                        .broadcast(WsEvent::ServersUpdated(m1.router.snapshot_stats()));
                }

                // Low-disk auto-pause guard every 10 seconds
                if tick_count % 10 == 0 && cfg.engine.pause_on_low_disk_mb > 0 {
                    let threshold = cfg.engine.pause_on_low_disk_mb * 1024 * 1024;
                    if snap.incomplete_total_bytes > 0
                        && snap.incomplete_free_bytes < threshold
                        && !m1.is_paused()
                    {
                        m1.set_paused(true);
                        if !m1.low_disk_warned.swap(true, Ordering::Relaxed) {
                            let msg = format!(
                                "Queue auto-paused: incomplete disk free ({} MiB) below {} MiB threshold",
                                snap.incomplete_free_bytes / (1024 * 1024),
                                cfg.engine.pause_on_low_disk_mb
                            );
                            m1.telemetry.push_log("WARN", "disk", msg.clone());
                            m1.emit_webhook(
                                WebhookEvent::DiskLow,
                                "Low Disk Space — Queue Paused",
                                msg,
                                json!({ "free_bytes": snap.incomplete_free_bytes }),
                            );
                        }
                    } else if snap.incomplete_free_bytes >= threshold {
                        m1.low_disk_warned.store(false, Ordering::Relaxed);
                    }
                }

                // Persist batched server usage & active job DB checkpoints every 5s
                if tick_count % 5 == 0 {
                    m1.flush_server_usage_to_db();
                    m1.checkpoint_active_jobs();
                }

                // Run bandwidth/queue scheduler every 10s
                if tick_count % 10 == 0 {
                    let due = sched.due_rules(&cfg.schedules);
                    for (_, name, action, value) in due {
                        m1.apply_schedule_action(&name, action, &value);
                    }
                }

                // Reap stale idle NNTP sockets every 30s
                if tick_count % 30 == 0 {
                    m1.pool.reap_idle().await;
                }

                // Periodically enforce `history_retention_days` once every 24h on long-running instances
                if tick_count % 86_400 == 0 {
                    let retention = m1.config.read().engine.history_retention_days;
                    if retention > 0 {
                        if let Ok(pruned) = m1.db.prune_old_history(retention) {
                            if pruned > 0 {
                                m1.telemetry.push_log(
                                    "INFO",
                                    "history",
                                    format!(
                                        "Pruned {pruned} history entry(ies) older than {retention} day(s)"
                                    ),
                                );
                            }
                        }
                    }
                }
            }
        });

        // 2. RSS Feed Poller loop
        let m2 = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(30)) => {}
                    _ = m2.shutdown_notify.notified() => break,
                }
                if m2.shutdown.load(Ordering::Relaxed) {
                    break;
                }
                let feeds = m2.config.read().rss_feeds.clone();
                for feed in feeds {
                    if !feed.enabled || feed.url.trim().is_empty() {
                        continue;
                    }
                    let interval = Duration::from_secs(feed.interval_mins.max(1) * 60);
                    let should_poll = m2
                        .rss_last_poll
                        .get(&feed.id)
                        .map(|t| t.elapsed() >= interval)
                        .unwrap_or(true);
                    if should_poll {
                        let _ = m2.poll_rss_feed(&feed.id).await;
                    }
                }
            }
        });

        // 3. Watched folders scanner loop
        let m3 = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(8)) => {}
                    _ = m3.shutdown_notify.notified() => break,
                }
                if m3.shutdown.load(Ordering::Relaxed) {
                    break;
                }
                let folders = m3.config.read().watched_folders.clone();
                for folder in folders {
                    if !folder.enabled {
                        continue;
                    }
                    let discovered = watcher::scan_watched_folder(&folder);
                    for item in discovered {
                        match std::fs::read(&item.path) {
                            Ok(bytes) => {
                                let opts = AddNzbOptions {
                                    category: Some(item.category.clone()),
                                    source: Some("watched_folder".into()),
                                    ..Default::default()
                                };
                                match m3.add_nzb_bytes(&bytes, &item.filename, opts).await {
                                    Ok(job) => {
                                        m3.telemetry.push_log(
                                            "INFO",
                                            "watcher",
                                            format!("Imported {} -> {}", item.filename, job.name),
                                        );
                                        if item.delete_after_import {
                                            let _ = std::fs::remove_file(&item.path);
                                        } else {
                                            let done = item.path.with_extension("nzb.imported");
                                            let _ = std::fs::rename(&item.path, done);
                                        }
                                    }
                                    Err(e) => {
                                        m3.telemetry.push_log(
                                            "WARN",
                                            "watcher",
                                            format!("Skipped {}: {e}", item.filename),
                                        );
                                        let failed = item.path.with_extension("nzb.skipped");
                                        let _ = std::fs::rename(&item.path, failed);
                                    }
                                }
                            }
                            Err(e) => {
                                m3.telemetry.push_log(
                                    "WARN",
                                    "watcher",
                                    format!("Failed reading {}: {e}", item.path.display()),
                                );
                            }
                        }
                    }
                }
            }
        });

        // 4. Primary Download Dispatcher loop
        let m4 = Arc::clone(self);
        tokio::spawn(async move {
            m4.dispatcher_loop().await;
        });

        // 5. Background GitHub Release Checker & Optional Auto-Update on Idle
        let m5 = Arc::clone(self);
        tokio::spawn(async move {
            // Brief startup delay so boot & initial queue hydration stay crisp
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(45)) => {}
                _ = m5.shutdown_notify.notified() => return,
            }
            loop {
                if m5.shutdown.load(Ordering::Relaxed) {
                    break;
                }
                let ucfg = m5.config.read().updates.clone();
                if ucfg.check_enabled {
                    let interval_secs = (ucfg.check_interval_hours.clamp(1, 168) as i64) * 3600;
                    let due = m5
                        .updater
                        .last_checked_at()
                        .map(|t| (Utc::now() - t).num_seconds() >= interval_secs)
                        .unwrap_or(true);
                    if due {
                        let _ = m5.check_for_updates().await;
                    }

                    if ucfg.auto_update_on_idle && !m5.updater.is_in_progress() {
                        let status = m5.update_status();
                        let ready_asset = status
                            .latest
                            .as_ref()
                            .map(|r| r.asset_url.is_some() && r.checksums_url.is_some())
                            .unwrap_or(false);
                        if status.self_update_supported
                            && status.update_available
                            && ready_asset
                            && !m5.is_busy_for_update()
                        {
                            if let Some(ref latest) = status.latest {
                                if !m5.updater.should_skip_auto_version(&latest.version) {
                                    m5.telemetry.push_log(
                                        "INFO",
                                        "updater",
                                        format!(
                                            "Auto-update on idle: starting verified update to v{}",
                                            latest.version
                                        ),
                                    );
                                    let _ = m5.apply_update(true).await;
                                }
                            }
                        }
                    }
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                    _ = m5.shutdown_notify.notified() => break,
                }
            }
        });

        // Kick dispatcher once in case jobs survived restart
        self.work_notify.notify_one();
    }

    pub async fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.shutdown_notify.notify_waiters();
        self.work_notify.notify_waiters();
        self.checkpoint_active_jobs();
        self.flush_server_usage_to_db();
        let _ = self.disk.flush_all().await;
        self.telemetry
            .push_log("INFO", "engine", "VeloNZB shut down cleanly");
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub fn update_status(&self) -> UpdateStatus {
        let data_dir = self.config.read().paths.data_dir.clone();
        self.updater.snapshot(&data_dir)
    }

    pub fn update_available_version(&self) -> Option<String> {
        self.updater.update_available_version()
    }

    /// Returns `true` while downloads, direct-unpack, or post-processing are actively running.
    pub fn is_busy_for_update(&self) -> bool {
        if self.active_postprocs.load(Ordering::Relaxed) > 0
            || self.direct_unpack.active_count() > 0
        {
            return true;
        }
        for entry in self.active_jobs.iter() {
            let st = entry.value().job.lock().status;
            if st == JobStatus::Downloading || st.is_postproc() {
                return true;
            }
        }
        if let Ok(jobs) = self.db.list_jobs() {
            if jobs
                .iter()
                .any(|j| j.status == JobStatus::Downloading || j.status.is_postproc())
            {
                return true;
            }
        }
        false
    }

    pub async fn check_for_updates(&self) -> Result<UpdateStatus> {
        let (ucfg, data_dir) = {
            let g = self.config.read();
            (g.updates.clone(), g.paths.data_dir.clone())
        };
        let status = self.updater.check(&ucfg, &data_dir).await?;
        self.telemetry.broadcast(WsEvent::ConfigUpdated);
        Ok(status)
    }

    pub fn cancel_pending_update(&self) -> UpdateStatus {
        self.updater.request_cancel();
        let data_dir = self.config.read().paths.data_dir.clone();
        if let Some(mb) = managed_binary_path(&data_dir) {
            let _ = std::fs::remove_file(staged_binary_path(&mb));
        }
        if self.updater.is_in_progress() {
            self.updater.set_phase(
                UpdatePhase::Idle,
                0.0,
                Some("Update cancelled".into()),
                None,
            );
        }
        self.telemetry.broadcast(WsEvent::ConfigUpdated);
        self.update_status()
    }

    pub async fn apply_update(self: &Arc<Self>, wait_for_idle: bool) -> Result<UpdateStatus> {
        let (ucfg, data_dir) = {
            let g = self.config.read();
            (g.updates.clone(), g.paths.data_dir.clone())
        };
        let Some(managed_bin) = managed_binary_path(&data_dir) else {
            return Err(VeloError::Config(
                "In-app self-update is only available inside the managed VeloNZB Docker container (v0.3.0+ entrypoint)."
                    .into(),
            ));
        };

        // Ensure we have release metadata
        if self.updater.latest_release().is_none() {
            let _ = self.updater.check(&ucfg, &data_dir).await?;
        }
        let release = self.updater.latest_release().ok_or_else(|| {
            VeloError::Config("No release metadata available; run Check for Updates first".into())
        })?;
        if release.asset_url.is_none() || release.checksums_url.is_none() {
            return Err(VeloError::Config(format!(
                "Release {} does not include verified binary assets for {}/{} (GitHub Actions may still be publishing, or this release predates v0.3.0).",
                release.tag,
                std::env::consts::OS,
                std::env::consts::ARCH
            )));
        }

        if !self.updater.try_begin_operation() {
            return Err(VeloError::Config("An update operation is already in progress".into()));
        }
        self.updater.clear_cancel();
        self.updater.set_phase(
            UpdatePhase::Downloading,
            0.0,
            Some(format!("Starting verified update to {}...", release.tag)),
            Some(release.version.clone()),
        );

        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            let ver = release.version.clone();
            let staged = match mgr.updater.download_and_verify(&release, &managed_bin).await {
                Ok(p) => p,
                Err(e) => {
                    let msg = e.to_string();
                    mgr.telemetry
                        .push_log("ERROR", "updater", format!("Update to v{ver} failed: {msg}"));
                    mgr.updater.set_error(msg, Some(ver));
                    mgr.updater.end_operation();
                    return;
                }
            };

            if wait_for_idle && mgr.is_busy_for_update() {
                mgr.updater.set_phase(
                    UpdatePhase::WaitingForIdle,
                    100.0,
                    Some(format!(
                        "Verified v{ver} — waiting for active downloads & post-processing to finish..."
                    )),
                    Some(ver.clone()),
                );
                mgr.telemetry.push_log(
                    "INFO",
                    "updater",
                    format!("Verified v{ver}; waiting for active jobs to finish before restarting"),
                );
                while mgr.is_busy_for_update() {
                    if mgr.updater.is_cancelled() || mgr.shutdown.load(Ordering::Relaxed) {
                        let _ = std::fs::remove_file(&staged);
                        mgr.updater.set_phase(
                            UpdatePhase::Idle,
                            0.0,
                            Some("Update cancelled".into()),
                            None,
                        );
                        mgr.updater.end_operation();
                        return;
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }

            if mgr.updater.is_cancelled() {
                let _ = std::fs::remove_file(&staged);
                mgr.updater.set_phase(
                    UpdatePhase::Idle,
                    0.0,
                    Some("Update cancelled".into()),
                    None,
                );
                mgr.updater.end_operation();
                return;
            }

            mgr.updater.set_phase(
                UpdatePhase::Installing,
                100.0,
                Some(format!("Installing verified v{ver} binary...")),
                Some(ver.clone()),
            );
            if let Err(e) = install_staged_binary(&managed_bin, &staged) {
                let _ = std::fs::remove_file(&staged);
                let msg = format!("Failed installing binary: {e}");
                mgr.telemetry.push_log("ERROR", "updater", msg.clone());
                mgr.updater.set_error(msg, Some(ver));
                mgr.updater.end_operation();
                return;
            }

            mgr.updater.set_phase(
                UpdatePhase::Restarting,
                100.0,
                Some(format!("Installed v{ver} — restarting VeloNZB...")),
                Some(ver.clone()),
            );
            mgr.telemetry.push_log(
                "INFO",
                "updater",
                format!("Installed verified v{ver}; restarting cleanly (exit {UPDATE_RESTART_EXIT_CODE})"),
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
            mgr.shutdown().await;
            std::process::exit(UPDATE_RESTART_EXIT_CODE);
        });

        Ok(self.update_status())
    }

    pub async fn rollback_update(self: &Arc<Self>) -> Result<UpdateStatus> {
        let data_dir = self.config.read().paths.data_dir.clone();
        let Some(managed_bin) = managed_binary_path(&data_dir) else {
            return Err(VeloError::Config(
                "Rollback is only available inside the managed VeloNZB Docker container".into(),
            ));
        };
        if !self.updater.try_begin_operation() {
            return Err(VeloError::Config("An update operation is already in progress".into()));
        }

        let target = match perform_rollback(&managed_bin) {
            Ok(t) => t,
            Err(e) => {
                self.updater.end_operation();
                return Err(e);
            }
        };

        self.updater.set_phase(
            UpdatePhase::Restarting,
            100.0,
            Some(format!("Rolled back to {target} — restarting VeloNZB...")),
            None,
        );
        self.telemetry.push_log(
            "WARN",
            "updater",
            format!("Rolled back binary to {target}; restarting cleanly (exit {UPDATE_RESTART_EXIT_CODE})"),
        );

        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            mgr.shutdown().await;
            std::process::exit(UPDATE_RESTART_EXIT_CODE);
        });

        Ok(self.update_status())
    }

    pub fn telemetry(&self) -> &Arc<TelemetryHub> {
        &self.telemetry
    }

    pub fn config_snapshot(&self) -> AppConfig {
        self.config.read().clone()
    }

    pub fn update_config<F>(&self, mutator: F) -> Result<AppConfig>
    where
        F: FnOnce(&mut AppConfig) -> Result<()>,
    {
        let (was_season_order, updated) = {
            let mut guard = self.config.write();
            let prev_season = guard.engine.prioritize_episodes_by_season_order;
            mutator(&mut guard)?;
            guard.ensure_directories()?;
            guard.save(&self.config_path)?;
            (prev_season, guard.clone())
        };

        let usage = self.db.load_server_usage_summary().unwrap_or_default();
        self.router.sync_configs(&updated.servers, &usage);
        self.pool.sync_configs(&updated.servers);
        self.disk.update_config(
            updated.engine.article_cache_mb,
            updated.engine.preallocate_files,
        );
        self.recompute_limiter();
        if !was_season_order && updated.engine.prioritize_episodes_by_season_order {
            let _ = self.apply_season_order_sort(true);
        }
        self.telemetry.broadcast(WsEvent::ConfigUpdated);
        self.telemetry
            .broadcast(WsEvent::ServersUpdated(self.router.snapshot_stats()));
        self.work_notify.notify_one();
        Ok(updated)
    }

    pub fn is_paused(&self) -> bool {
        self.global_paused.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        if !paused {
            *self.pause_until.lock() = None;
        }
        self.global_paused.store(paused, Ordering::Relaxed);
        self.telemetry.push_log(
            "INFO",
            "queue",
            if paused {
                "Global queue paused"
            } else {
                "Global queue resumed"
            },
        );
        if !paused {
            self.work_notify.notify_one();
        }
        self.broadcast_queue_snapshot();
    }

    /// Pauses global queue for `minutes` (0 resumes immediately), matching SABnzbd `set_pause`.
    pub fn pause_for_minutes(&self, minutes: u64) {
        if minutes == 0 {
            self.set_paused(false);
            return;
        }
        let capped = minutes.min(10_080); // up to 7 days
        *self.pause_until.lock() = Some(Instant::now() + Duration::from_secs(capped * 60));
        self.global_paused.store(true, Ordering::Relaxed);
        self.telemetry.push_log(
            "INFO",
            "queue",
            format!("Global queue paused for {capped} minute(s)"),
        );
        self.broadcast_queue_snapshot();
    }

    pub fn pause_remaining_secs(&self) -> u64 {
        if !self.is_paused() {
            return 0;
        }
        self.pause_until
            .lock()
            .and_then(|u| u.checked_duration_since(Instant::now()))
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    pub fn sort_queue(&self, sort_by: &str, descending: bool) -> Result<()> {
        let mut jobs = self.db.list_jobs()?;
        let lower = sort_by.to_lowercase();
        let is_episode_sort = matches!(lower.as_str(), "episode" | "season" | "season_order");
        let ids: Vec<String> = if is_episode_sort {
            compute_season_order_ids(&jobs, descending)
        } else {
            jobs.sort_by(|a, b| {
                let ord = match lower.as_str() {
                    "avg_age" | "age" => a
                        .avg_age_days
                        .partial_cmp(&b.avg_age_days)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    "size" | "bytes" => a.total_bytes.cmp(&b.total_bytes),
                    "priority" => a.priority.cmp(&b.priority),
                    _ => nzb::natural_cmp(&a.name, &b.name),
                };
                if descending { ord.reverse() } else { ord }
            });
            jobs.into_iter().map(|j| j.id).collect()
        };
        self.reorder_jobs(&ids)?;
        if is_episode_sort {
            self.preempt_lower_downloading_jobs(&ids);
        }
        self.work_notify.notify_one();
        Ok(())
    }

    /// Groups queued TV/anime episodes by show (within each priority tier) in chronological
    /// `S01E01 -> S01E02 -> S02E01` order. When `preempt_downloading` is `true`, any later episode
    /// currently `Downloading` is cleanly yielded back to `Queued` (with zero lost progress) so
    /// connections switch immediately to the earlier episode.
    pub fn apply_season_order_sort(&self, preempt_downloading: bool) -> Result<bool> {
        let jobs = self.db.list_jobs()?;
        if jobs.len() < 2 {
            return Ok(false);
        }
        let ordered = compute_season_order_ids(&jobs, false);
        let unchanged = jobs.iter().zip(ordered.iter()).all(|(j, id)| j.id == *id);
        if unchanged {
            return Ok(false);
        }
        self.reorder_jobs(&ordered)?;
        if preempt_downloading {
            self.preempt_lower_downloading_jobs(&ordered);
        }
        self.work_notify.notify_one();
        Ok(true)
    }

    fn preempt_lower_downloading_jobs(&self, ordered_ids: &[String]) {
        let Ok(jobs) = self.db.list_jobs() else {
            return;
        };
        let mut by_id: HashMap<&str, &JobRecord> = HashMap::with_capacity(jobs.len());
        for j in &jobs {
            by_id.insert(j.id.as_str(), j);
        }

        let mut top_runnable: Option<(usize, String)> = None;
        for (idx, id) in ordered_ids.iter().enumerate() {
            if let Some(j) = by_id.get(id.as_str()) {
                if matches!(j.status, JobStatus::Queued | JobStatus::Downloading) {
                    top_runnable = Some((idx, j.name.clone()));
                    break;
                }
            }
        }
        let Some((top_idx, top_name)) = top_runnable else {
            return;
        };

        let mut preempted_any = false;
        for id in ordered_ids.iter().skip(top_idx + 1) {
            let Some(rt) = self.active_jobs.get(id) else {
                continue;
            };
            // Don't interrupt a job that has zero pending segments left (draining into post-proc)
            if rt.pending.lock().is_empty() {
                continue;
            }
            let preempted_name = {
                let mut jg = rt.job.lock();
                if jg.status != JobStatus::Downloading {
                    None
                } else {
                    if let Some(start) = rt.download_start.lock().take() {
                        *rt.download_elapsed_secs.lock() += start.elapsed().as_secs_f64();
                    }
                    rt.speed_bps.store(0, Ordering::Relaxed);
                    jg.status = JobStatus::Queued;
                    let _ = self.db.update_job(&jg);
                    Some(jg.name.clone())
                }
            };
            if let Some(name) = preempted_name {
                preempted_any = true;
                self.telemetry.push_log(
                    "INFO",
                    "queue",
                    format!("Yielded '{name}' back to queue to prioritize '{top_name}'"),
                );
            }
        }

        if preempted_any {
            self.broadcast_queue_snapshot();
            self.work_notify.notify_one();
        }
    }

    pub fn delete_job_file(&self, id_or_nzo: &str, file_id: i64) -> Result<()> {
        let job = self
            .db
            .get_job(id_or_nzo)?
            .ok_or_else(|| VeloError::NotFound(id_or_nzo.to_string()))?;
        self.disk.discard_file(file_id);
        self.db.delete_job_file(&job.id, file_id)?;
        if let Some(rt) = self.active_jobs.get(&job.id) {
            rt.files.remove(&file_id);
            rt.pending.lock().retain(|p| p.seg.file_id != file_id);
        }
        Ok(())
    }

    pub fn mark_history_completed(&self, id_or_nzo: &str) -> Result<()> {
        self.db.mark_history_completed(id_or_nzo)
    }

    pub async fn retry_all_failed(&self) -> usize {
        let Ok((failed, _)) = self.db.list_history(0, 500, None, None, true, false) else {
            return 0;
        };
        let mut count = 0usize;
        for item in failed {
            if self.retry_history(&item.id, None).await.is_ok() {
                count += 1;
            }
        }
        count
    }

    pub fn server_usage_extended(&self) -> HashMap<String, (u64, u64, u64, u64)> {
        self.db.load_server_usage_extended().unwrap_or_default()
    }

    pub fn import_sabnzbd_ini(
        &self,
        ini: &str,
        opts: &SabImportOptions,
    ) -> Result<SabImportReport> {
        let mut report = None;
        self.update_config(|cfg| {
            report = Some(sab_import::import_sabnzbd_ini(ini, cfg, opts));
            Ok(())
        })?;
        let rep = report.unwrap();
        self.telemetry.push_log(
            "INFO",
            "config",
            format!(
                "Imported sabnzbd.ini ({} server(s), {} category(ies))",
                rep.servers_imported, rep.categories_imported
            ),
        );
        Ok(rep)
    }

    pub fn reload_runtime(&self) {
        self.server_pipeline_override.clear();
        self.server_connect_backoff.clear();
        self.server_limit_logged.clear();
        let cfg = self.config.read().clone();
        let usage = self.db.load_server_usage_summary().unwrap_or_default();
        self.router.sync_configs(&cfg.servers, &usage);
        self.pool.sync_configs(&cfg.servers);
        self.recompute_limiter();
        self.work_notify.notify_one();
        self.telemetry
            .push_log("INFO", "engine", "Runtime pools & router reloaded");
    }

    pub fn is_postproc_paused(&self) -> bool {
        self.postproc_paused.load(Ordering::Relaxed)
    }

    pub fn set_postproc_paused(&self, paused: bool) {
        self.postproc_paused.store(paused, Ordering::Relaxed);
        self.telemetry.push_log(
            "INFO",
            "postproc",
            if paused {
                "Post-processing paused"
            } else {
                "Post-processing resumed"
            },
        );
    }

    pub fn set_speed_limit_kbps(&self, kbps: u64) -> Result<()> {
        self.speed_override_kbps.store(0, Ordering::Relaxed);
        self.update_config(|cfg| {
            cfg.engine.max_speed_kbps = kbps;
            cfg.engine.speed_limit_percent = 100;
            Ok(())
        })?;
        Ok(())
    }

    pub fn set_speed_limit_percent(&self, pct: u8) -> Result<()> {
        self.update_config(|cfg| {
            cfg.engine.speed_limit_percent = pct.clamp(1, 100);
            Ok(())
        })?;
        Ok(())
    }

    pub fn current_speed_limit_kbps(&self) -> u64 {
        let ov = self.speed_override_kbps.load(Ordering::Relaxed);
        if ov > 0 {
            return ov;
        }
        self.limiter.rate_bps() / 1024
    }

    fn recompute_limiter(&self) {
        let ov = self.speed_override_kbps.load(Ordering::Relaxed);
        if ov > 0 {
            self.limiter.set_rate_bps(ov * 1024);
        } else {
            let bps = self.config.read().engine.effective_speed_limit_bps();
            self.limiter.set_rate_bps(bps);
        }
    }

    fn apply_schedule_action(&self, name: &str, action: ScheduleAction, value: &str) {
        self.telemetry.push_log(
            "INFO",
            "scheduler",
            format!("Triggered rule '{name}': {action:?} ({value})"),
        );
        match action {
            ScheduleAction::SetSpeedLimitKbps => {
                if let Ok(kbps) = value.trim().parse::<u64>() {
                    let _ = self.set_speed_limit_kbps(kbps);
                }
            }
            ScheduleAction::SetSpeedPercent => {
                if let Ok(pct) = value.trim().parse::<u8>() {
                    let _ = self.set_speed_limit_percent(pct);
                }
            }
            ScheduleAction::PauseQueue => self.set_paused(true),
            ScheduleAction::ResumeQueue => self.set_paused(false),
            ScheduleAction::PausePostProc => self.set_postproc_paused(true),
            ScheduleAction::ResumePostProc => self.set_postproc_paused(false),
            ScheduleAction::EnableServer => {
                let id = value.trim().to_string();
                let _ = self.update_config(|c| {
                    if let Some(s) = c.servers.iter_mut().find(|s| s.id == id || s.name == id) {
                        s.enabled = true;
                    }
                    Ok(())
                });
            }
            ScheduleAction::DisableServer => {
                let id = value.trim().to_string();
                let _ = self.update_config(|c| {
                    if let Some(s) = c.servers.iter_mut().find(|s| s.id == id || s.name == id) {
                        s.enabled = false;
                    }
                    Ok(())
                });
            }
        }
    }

    pub async fn add_nzb_url(&self, url: &str, opts: AddNzbOptions) -> Result<JobRecord> {
        let resp = self
            .http_client
            .get(url.trim())
            .send()
            .await
            .map_err(|e| VeloError::NzbParse(format!("failed downloading NZB URL: {e}")))?;
        if !resp.status().is_success() {
            return Err(VeloError::NzbParse(format!(
                "NZB URL returned HTTP {}",
                resp.status()
            )));
        }
        let cd_name = resp
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_disposition_filename);
        let url_name = url
            .split('?')
            .next()
            .unwrap_or(url)
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let filename = opts
            .name
            .clone()
            .map(|n| {
                if n.to_lowercase().ends_with(".nzb") {
                    n
                } else {
                    format!("{n}.nzb")
                }
            })
            .or(cd_name)
            .or(url_name)
            .unwrap_or_else(|| "download.nzb".to_string());

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| VeloError::NzbParse(format!("failed reading NZB body: {e}")))?;
        self.add_nzb_bytes(&bytes, &filename, opts).await
    }

    pub async fn add_nzb_bytes(
        &self,
        raw: &[u8],
        nzb_filename: &str,
        opts: AddNzbOptions,
    ) -> Result<JobRecord> {
        let parsed = nzb::parse_nzb_bytes(raw, nzb_filename)?;
        let cfg = self.config.read().clone();

        let (explicit_name, explicit_pw) = opts
            .name
            .as_deref()
            .map(nzb::extract_password_from_name)
            .unwrap_or((String::new(), None));

        let mut job_name = if !explicit_name.trim().is_empty() {
            explicit_name
        } else {
            parsed
                .title
                .clone()
                .unwrap_or_else(|| nzb::strip_nzb_extension(nzb_filename).to_string())
        };
        if cfg.engine.sanitize_filenames {
            let clean = nzb::sanitize_filename(&job_name);
            if !clean.is_empty() {
                job_name = clean;
            }
        }
        let original_name = job_name.clone();

        let mut category = opts
            .category
            .clone()
            .filter(|c| !c.trim().is_empty() && c != "*")
            .or_else(|| parsed.category_hint.clone())
            .unwrap_or_else(|| "default".to_string());

        let mut password = opts
            .password
            .clone()
            .filter(|p| !p.is_empty())
            .or(explicit_pw)
            .or(parsed.password.clone());

        let source = opts.source.clone().unwrap_or_else(|| "manual".to_string());

        // Evaluate custom rule engine!
        let eval_ctx = RuleEvalContext {
            name: job_name.clone(),
            subjects: parsed.files.iter().take(64).map(|f| f.subject.clone()).collect(),
            poster: parsed.primary_poster.clone(),
            groups: parsed.groups.clone(),
            category: category.clone(),
            size_bytes: parsed.total_bytes,
            age_days: parsed.avg_age_days,
            extensions: parsed.extensions.clone(),
            has_par2: parsed.has_par2,
            is_passworded: password.is_some(),
            source: source.clone(),
            file_count: parsed.files.len(),
        };
        let rule_out = rules::evaluate_rules(&cfg.rules, &eval_ctx, false);

        if !rule_out.matched_rule_ids.is_empty() {
            let matched = rule_out.matched_rule_ids.clone();
            let _ = self.update_config(|c| {
                for r in &mut c.rules {
                    if matched.contains(&r.id) {
                        r.hit_count = r.hit_count.saturating_add(1);
                    }
                }
                Ok(())
            });
        }

        if let Some((rule_name, reason)) = rule_out.rejected {
            self.telemetry.push_log(
                "WARN",
                "rules",
                format!("Rejected '{job_name}' by rule '{rule_name}': {reason}"),
            );
            self.emit_webhook(
                WebhookEvent::JobRejected,
                "NZB Rejected by Rule",
                format!("**{job_name}** was rejected by rule `{rule_name}`: {reason}"),
                json!({ "name": job_name, "rule": rule_name, "reason": reason }),
            );
            return Err(VeloError::RejectedByRule {
                rule: rule_name,
                reason,
            });
        }

        if let Some(new_name) = rule_out.new_name {
            let clean = nzb::sanitize_filename(&new_name);
            if !clean.is_empty() {
                job_name = clean;
            }
        }
        if let Some(cat) = rule_out.category {
            category = cat;
        }
        if let Some(pw) = rule_out.password {
            password = Some(pw);
        }

        let dup_key = format!(
            "{}:{}",
            job_name.to_lowercase(),
            parsed.total_bytes / (1024 * 1024)
        );
        if cfg.engine.duplicate_detection && self.db.is_duplicate(&dup_key)? {
            return Err(VeloError::Duplicate(job_name));
        }

        let cat_cfg = cfg.find_category(&category);
        let priority = rule_out
            .priority
            .or(opts.priority)
            .or_else(|| cat_cfg.map(|c| c.priority))
            .unwrap_or(0);
        let pp_option = rule_out
            .pp_option
            .or(opts.pp_option)
            .or_else(|| cat_cfg.map(|c| c.pp_option))
            .unwrap_or(3);
        let script = rule_out
            .script
            .or(opts.script)
            .or_else(|| cat_cfg.and_then(|c| c.script.clone()))
            .filter(|s| !s.is_empty() && s != "None" && s != "Default");
        let direct_unpack = rule_out
            .direct_unpack
            .or(opts.direct_unpack)
            .or_else(|| cat_cfg.and_then(|c| c.direct_unpack))
            .unwrap_or(cfg.engine.direct_unpack);
        let output_dir_override = rule_out.output_dir.or(opts.output_dir_override);
        let bandwidth_limit_kbps = rule_out
            .bandwidth_cap_kbps
            .or_else(|| cat_cfg.and_then(|c| c.bandwidth_limit_kbps));

        let mut tags = Vec::new();
        if let Some(c) = cat_cfg {
            tags.extend(c.tags.clone());
        }
        tags.extend(opts.tags);
        for t in rule_out.tags {
            if !tags.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
                tags.push(t);
            }
        }

        let start_paused = opts.paused.unwrap_or(false) || rule_out.paused || priority == -2;
        let id = uuid::Uuid::new_v4().to_string();
        let short = &id.replace('-', "")[..10];
        let nzo_id = format!("SABnzbd_nzo_{short}");
        let incomplete_path = cfg.paths.incomplete_dir.join(format!("{job_name}_{short}"));
        std::fs::create_dir_all(&incomplete_path)?;

        // Backup raw NZB for retry from history
        let _ = std::fs::create_dir_all(&cfg.paths.nzb_backup_dir);
        let backup_path = cfg.paths.nzb_backup_dir.join(format!("{nzo_id}.nzb"));
        let _ = std::fs::write(&backup_path, raw);

        let hold_par2 = cfg.engine.smart_par2_hold && parsed.par2_recovery_bytes > 0;
        let par2_held_bytes = if hold_par2 {
            parsed.par2_recovery_bytes
        } else {
            0
        };

        let job = JobRecord {
            id: id.clone(),
            nzo_id: nzo_id.clone(),
            name: job_name.clone(),
            original_name,
            nzb_filename: nzb_filename.to_string(),
            category: category.clone(),
            tags,
            priority,
            pp_option,
            script,
            password,
            status: if start_paused {
                JobStatus::Paused
            } else {
                JobStatus::Queued
            },
            queue_order: self.db.next_queue_order()?,
            total_bytes: parsed.total_bytes,
            downloaded_bytes: 0,
            par2_held_bytes,
            missing_bytes: 0,
            total_segments: parsed.total_segments,
            completed_segments: 0,
            missing_segments: 0,
            direct_unpack,
            direct_unpack_status: if direct_unpack {
                Some("Armed".into())
            } else {
                None
            },
            direct_unpack_progress: 0.0,
            stage_message: None,
            stage_progress: 0.0,
            avg_age_days: parsed.avg_age_days,
            poster: parsed.primary_poster,
            groups: parsed.groups,
            source,
            output_dir_override,
            incomplete_path: incomplete_path.to_string_lossy().into_owned(),
            final_path: None,
            bandwidth_limit_kbps,
            duplicate_key: dup_key,
            error_message: None,
            server_bytes: HashMap::new(),
            stage_timings_secs: HashMap::new(),
            created_at: Utc::now(),
            started_at: None,
            completed_at: None,
        };

        self.db
            .insert_job_with_files(&job, &parsed.files, hold_par2)?;

        self.telemetry.push_log(
            "INFO",
            "queue",
            format!(
                "Added '{}' ({:.1} MiB, {} files, {} segments{})",
                job.name,
                job.total_bytes as f64 / (1024.0 * 1024.0),
                parsed.files.len(),
                job.total_segments,
                if !rule_out.matched_rule_names.is_empty() {
                    format!(", rules: {}", rule_out.matched_rule_names.join(", "))
                } else {
                    String::new()
                }
            ),
        );

        self.emit_webhook(
            WebhookEvent::JobAdded,
            "Download Queued",
            format!("Queued **{}** in `{}`", job.name, job.category),
            json!({ "id": job.id, "nzo_id": job.nzo_id, "name": job.name, "category": job.category, "bytes": job.total_bytes }),
        );

        let reordered = if cfg.engine.prioritize_episodes_by_season_order {
            self.apply_season_order_sort(true).unwrap_or(false)
        } else {
            false
        };

        if !reordered {
            let view = self.to_job_view(job.clone());
            self.telemetry.broadcast(WsEvent::JobUpdated(view));
        }
        self.work_notify.notify_one();
        Ok(self.db.get_job(&job.id)?.unwrap_or(job))
    }

    pub fn list_queue_views(&self) -> Result<Vec<JobView>> {
        let jobs = self.db.list_jobs()?;
        Ok(jobs
            .into_iter()
            .map(|j| {
                let merged = if let Some(rt) = self.active_jobs.get(&j.id) {
                    rt.job.lock().clone()
                } else {
                    j
                };
                self.to_job_view(merged)
            })
            .collect())
    }

    pub fn get_job_view(&self, id_or_nzo: &str) -> Result<Option<JobView>> {
        let Some(j) = self.db.get_job(id_or_nzo)? else {
            return Ok(None);
        };
        let merged = if let Some(rt) = self.active_jobs.get(&j.id) {
            rt.job.lock().clone()
        } else {
            j
        };
        Ok(Some(self.to_job_view(merged)))
    }

    pub fn list_job_files(&self, id_or_nzo: &str) -> Result<Vec<JobFileRecord>> {
        let job = self
            .db
            .get_job(id_or_nzo)?
            .ok_or_else(|| VeloError::NotFound(id_or_nzo.to_string()))?;
        if let Some(rt) = self.active_jobs.get(&job.id) {
            let mut list: Vec<JobFileRecord> = rt.files.iter().map(|e| e.value().clone()).collect();
            list.sort_by_key(|f| f.file_index);
            return Ok(list);
        }
        self.db.list_job_files(&job.id)
    }

    pub fn set_file_paused(&self, id_or_nzo: &str, file_id: i64, paused: bool) -> Result<()> {
        let job = self
            .db
            .get_job(id_or_nzo)?
            .ok_or_else(|| VeloError::NotFound(id_or_nzo.to_string()))?;
        self.db.set_file_paused(file_id, paused)?;
        if let Some(rt) = self.active_jobs.get(&job.id) {
            if let Some(mut f) = rt.files.get_mut(&file_id) {
                f.paused = paused;
            }
        }
        Ok(())
    }

    pub fn mutate_job<F>(&self, id_or_nzo: &str, f: F) -> Result<JobView>
    where
        F: FnOnce(&mut JobRecord),
    {
        let mut job = self
            .db
            .get_job(id_or_nzo)?
            .ok_or_else(|| VeloError::NotFound(id_or_nzo.to_string()))?;

        if let Some(rt) = self.active_jobs.get(&job.id) {
            let mut g = rt.job.lock();
            f(&mut g);
            rt.paused
                .store(g.status == JobStatus::Paused, Ordering::Relaxed);
            job = g.clone();
        } else {
            f(&mut job);
        }
        self.db.update_job(&job)?;
        let view = self.to_job_view(job);
        self.telemetry.broadcast(WsEvent::JobUpdated(view.clone()));
        self.work_notify.notify_one();
        Ok(view)
    }

    pub fn pause_job(&self, id_or_nzo: &str) -> Result<JobView> {
        self.mutate_job(id_or_nzo, |j| {
            if !j.status.is_postproc() && !j.status.is_terminal() {
                j.status = JobStatus::Paused;
            }
        })
    }

    pub fn resume_job(&self, id_or_nzo: &str) -> Result<JobView> {
        self.mutate_job(id_or_nzo, |j| {
            if j.status == JobStatus::Paused {
                j.status = JobStatus::Queued;
            }
        })
    }

    pub fn reorder_jobs(&self, ordered_ids: &[String]) -> Result<()> {
        self.db.reorder_jobs(ordered_ids)?;
        for (idx, id) in ordered_ids.iter().enumerate() {
            let new_order = (idx as i64) + 1;
            if let Some(rt) = self.active_jobs.get(id) {
                rt.job.lock().queue_order = new_order;
            } else {
                for entry in self.active_jobs.iter() {
                    let mut jg = entry.value().job.lock();
                    if jg.nzo_id == *id {
                        jg.queue_order = new_order;
                        break;
                    }
                }
            }
        }
        self.broadcast_queue_snapshot();
        Ok(())
    }

    pub fn move_job_to_index(&self, id_or_nzo: &str, target_index: usize) -> Result<()> {
        let mut jobs = self.db.list_jobs()?;
        if let Some(pos) = jobs
            .iter()
            .position(|j| j.id == id_or_nzo || j.nzo_id == id_or_nzo)
        {
            let item = jobs.remove(pos);
            let idx = target_index.min(jobs.len());
            jobs.insert(idx, item);
            let ids: Vec<String> = jobs.into_iter().map(|j| j.id).collect();
            self.reorder_jobs(&ids)?;
        }
        Ok(())
    }

    pub fn delete_job(&self, id_or_nzo: &str, delete_files: bool) -> Result<()> {
        let Some(job) = self.db.get_job(id_or_nzo)? else {
            return Ok(());
        };
        if let Some((_, rt)) = self.active_jobs.remove(&job.id) {
            rt.cancelled.store(true, Ordering::SeqCst);
            for f in rt.files.iter() {
                self.disk.discard_file(*f.key());
            }
        }
        self.direct_unpack.remove_job(&job.id);
        self.db.delete_job(&job.id)?;
        if delete_files {
            let _ = std::fs::remove_dir_all(&job.incomplete_path);
        }
        self.telemetry
            .broadcast(WsEvent::JobRemoved { id: job.id.clone() });
        self.telemetry.push_log(
            "INFO",
            "queue",
            format!("Deleted job '{}'", job.name),
        );
        Ok(())
    }

    pub fn list_history(
        &self,
        start: usize,
        limit: usize,
        category: Option<&str>,
        search: Option<&str>,
        failed_only: bool,
        include_archived: bool,
    ) -> Result<(Vec<HistoryRecord>, usize)> {
        self.db
            .list_history(start, limit, category, search, failed_only, include_archived)
    }

    pub fn get_history(&self, id_or_nzo: &str) -> Result<Option<HistoryRecord>> {
        self.db.get_history(id_or_nzo)
    }

    pub fn delete_history(&self, id_or_nzo: &str, delete_files: bool) -> Result<()> {
        if delete_files {
            if let Ok(Some(rec)) = self.db.get_history(id_or_nzo) {
                if let Some(ref p) = rec.final_path {
                    let _ = std::fs::remove_dir_all(p);
                }
            }
        }
        self.db.delete_history(id_or_nzo)
    }

    /// Handles SABnzbd-API history deletion (`mode=history&name=delete` from Sonarr/Radarr).
    /// When `preserve_history_on_arr_delete` is enabled, files are still cleaned if requested
    /// and the entry is soft-archived (hidden from SAB API, preserved in VeloNZB's History tab).
    pub fn delete_history_from_sab(&self, id_or_nzo: &str, delete_files: bool) -> Result<()> {
        if delete_files {
            if let Ok(Some(rec)) = self.db.get_history(id_or_nzo) {
                if let Some(ref p) = rec.final_path {
                    let _ = std::fs::remove_dir_all(p);
                }
            }
        }
        if self.config.read().engine.preserve_history_on_arr_delete {
            self.db.archive_history(id_or_nzo)
        } else {
            self.db.delete_history(id_or_nzo)
        }
    }

    pub fn purge_history(&self, failed_only: bool) -> Result<usize> {
        self.db.purge_history(failed_only)
    }

    pub fn purge_history_from_sab(&self, failed_only: bool) -> Result<usize> {
        if self.config.read().engine.preserve_history_on_arr_delete {
            self.db.archive_all_history(failed_only)
        } else {
            self.db.purge_history(failed_only)
        }
    }

    pub async fn retry_history(&self, id_or_nzo: &str, password: Option<String>) -> Result<JobRecord> {
        let rec = self
            .db
            .get_history(id_or_nzo)?
            .ok_or_else(|| VeloError::NotFound(id_or_nzo.to_string()))?;
        let backup = rec
            .nzb_backup_path
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                self.config
                    .read()
                    .paths
                    .nzb_backup_dir
                    .join(format!("{}.nzb", rec.nzo_id))
            });
        let raw = std::fs::read(&backup).map_err(|_| {
            VeloError::NotFound(format!("NZB backup not found at {}", backup.display()))
        })?;
        // Remove old failed history entry before re-adding so duplicate detection allows retry
        let _ = self.db.delete_history(&rec.id);
        self.add_nzb_bytes(
            &raw,
            &rec.nzb_filename,
            AddNzbOptions {
                name: Some(rec.name),
                category: Some(rec.category),
                script: rec.script,
                password,
                tags: rec.tags,
                source: Some("retry".into()),
                ..Default::default()
            },
        )
        .await
    }

    pub fn history_totals(&self) -> (u64, u64, u64, u64) {
        self.db.history_totals().unwrap_or((0, 0, 0, 0))
    }

    pub fn history_status_counts(&self) -> (u64, u64) {
        self.db.history_status_counts().unwrap_or((0, 0))
    }

    /// Computes historical per-server daily usage, latency, completion %, burn rate & quota ETA.
    pub fn server_analytics(&self, days: u32) -> ServerAnalyticsResponse {
        let days = days.clamp(1, 90);
        // Ensure latest in-memory counters are reflected in SQLite before querying
        self.flush_server_usage_to_db();

        let now = Utc::now().date_naive();
        let dates: Vec<String> = (0..days)
            .rev()
            .map(|offset| {
                (now - chrono::Duration::days(offset as i64))
                    .format("%Y-%m-%d")
                    .to_string()
            })
            .collect();

        let raw_rows = self.db.query_server_daily_usage(days).unwrap_or_default();
        let mut by_key: HashMap<(String, String), (u64, u64, u64, u64, f64, u64)> = HashMap::new();
        for (sid, day, bytes, ok, miss, fail, lat_sum, lat_n) in raw_rows {
            by_key.insert((sid, day), (bytes, ok, miss, fail, lat_sum, lat_n));
        }

        let live_stats = self.router.snapshot_stats();
        let mut servers = Vec::with_capacity(live_stats.len());

        for st in live_stats {
            let mut daily = Vec::with_capacity(dates.len());
            let mut bytes_period = 0u64;
            let mut ok_sum = 0u64;
            let mut miss_sum = 0u64;
            let mut fail_sum = 0u64;
            let mut lat_sum_total = 0.0f64;
            let mut lat_n_total = 0u64;
            let mut active_days = 0u64;

            for d in &dates {
                let (b, ok, miss, fail, ls, ln) = by_key
                    .get(&(st.id.clone(), d.clone()))
                    .copied()
                    .unwrap_or((0, 0, 0, 0, 0.0, 0));
                if b > 0 || ok > 0 {
                    active_days += 1;
                }
                bytes_period = bytes_period.saturating_add(b);
                ok_sum = ok_sum.saturating_add(ok);
                miss_sum = miss_sum.saturating_add(miss);
                fail_sum = fail_sum.saturating_add(fail);
                lat_sum_total += ls;
                lat_n_total = lat_n_total.saturating_add(ln);

                let tot = ok + miss + fail;
                let comp = if tot == 0 {
                    100.0
                } else {
                    (ok as f32 / tot as f32) * 100.0
                };
                let avg_lat = if ln > 0 {
                    ((ls / ln as f64) * 10.0).round() / 10.0
                } else {
                    0.0
                };
                daily.push(ServerDailyUsage {
                    day: d.clone(),
                    bytes: b,
                    articles_ok: ok,
                    articles_missing: miss,
                    articles_failed: fail,
                    avg_latency_ms: avg_lat,
                    completion_percent: (comp * 10.0).round() / 10.0,
                });
            }

            let denom_days = active_days.max(1);
            let avg_bytes_per_day = bytes_period / denom_days;
            let projected_month_bytes = avg_bytes_per_day.saturating_mul(30);

            let (quota_remaining_bytes, quota_eta_days) = if st.quota_gb_monthly > 0 {
                let cap = st.quota_gb_monthly.saturating_mul(1024 * 1024 * 1024);
                let rem = cap.saturating_sub(st.bytes_month);
                let eta = if rem == 0 {
                    Some(0.0)
                } else if avg_bytes_per_day > 0 {
                    Some(((rem as f64 / avg_bytes_per_day as f64) * 10.0).round() / 10.0)
                } else {
                    None
                };
                (Some(rem), eta)
            } else {
                (None, None)
            };

            let tot_all = ok_sum + miss_sum + fail_sum;
            let completion_percent = if tot_all == 0 {
                100.0
            } else {
                (((ok_sum as f32 / tot_all as f32) * 100.0) * 10.0).round() / 10.0
            };
            let avg_latency_ms = if lat_n_total > 0 {
                ((lat_sum_total / lat_n_total as f64) * 10.0).round() / 10.0
            } else {
                st.ewma_latency_ms
            };

            servers.push(ServerAnalyticsSummary {
                server_id: st.id,
                server_name: st.name,
                backup: st.backup,
                enabled: st.enabled,
                quota_gb_monthly: st.quota_gb_monthly,
                bytes_period,
                bytes_month: st.bytes_month,
                avg_bytes_per_day,
                projected_month_bytes,
                quota_remaining_bytes,
                quota_eta_days,
                completion_percent,
                avg_latency_ms,
                daily,
            });
        }

        ServerAnalyticsResponse {
            days,
            dates,
            servers,
        }
    }

    /// Parses and inspects an NZB in memory without enqueuing or touching disk:
    /// evaluates rules, checks duplicates, compares age vs server retention, and previews sorters.
    pub fn inspect_nzb_bytes(
        &self,
        raw: &[u8],
        nzb_filename: &str,
        opts: &AddNzbOptions,
    ) -> Result<NzbInspectResult> {
        let parsed = nzb::parse_nzb_bytes(raw, nzb_filename)?;
        let cfg = self.config.read().clone();

        let (explicit_name, explicit_pw) = opts
            .name
            .as_deref()
            .map(nzb::extract_password_from_name)
            .unwrap_or((String::new(), None));
        let mut job_name = if !explicit_name.trim().is_empty() {
            explicit_name
        } else {
            parsed
                .title
                .clone()
                .unwrap_or_else(|| nzb::strip_nzb_extension(nzb_filename).to_string())
        };
        if cfg.engine.sanitize_filenames {
            let clean = nzb::sanitize_filename(&job_name);
            if !clean.is_empty() {
                job_name = clean;
            }
        }

        let category = opts
            .category
            .clone()
            .filter(|c| !c.trim().is_empty() && c != "*")
            .or_else(|| parsed.category_hint.clone())
            .unwrap_or_else(|| "default".to_string());
        let detected_password = opts
            .password
            .as_deref()
            .map(|p| !p.is_empty())
            .unwrap_or(false)
            || explicit_pw.is_some()
            || parsed.password.is_some();

        let eval_ctx = RuleEvalContext {
            name: job_name.clone(),
            subjects: parsed.files.iter().take(64).map(|f| f.subject.clone()).collect(),
            poster: parsed.primary_poster.clone(),
            groups: parsed.groups.clone(),
            category: category.clone(),
            size_bytes: parsed.total_bytes,
            age_days: parsed.avg_age_days,
            extensions: parsed.extensions.clone(),
            has_par2: parsed.has_par2,
            is_passworded: detected_password,
            source: opts.source.clone().unwrap_or_else(|| "manual".into()),
            file_count: parsed.files.len(),
        };
        let rule_out = rules::evaluate_rules(&cfg.rules, &eval_ctx, false);

        if let Some(ref nn) = rule_out.new_name {
            let clean = nzb::sanitize_filename(nn);
            if !clean.is_empty() {
                job_name = clean;
            }
        }
        let effective_category = rule_out.category.clone().unwrap_or_else(|| category.clone());
        let dup_key = format!(
            "{}:{}",
            job_name.to_lowercase(),
            parsed.total_bytes / (1024 * 1024)
        );
        let is_duplicate = self.db.is_duplicate(&dup_key).unwrap_or(false);

        let hold_par2 = cfg.engine.smart_par2_hold && parsed.par2_recovery_bytes > 0;
        let par2_held_bytes = if hold_par2 {
            parsed.par2_recovery_bytes
        } else {
            0
        };
        let data_bytes = parsed.total_bytes.saturating_sub(parsed.par2_recovery_bytes);
        let par2_overhead_percent = if parsed.total_bytes > 0 {
            (((parsed.par2_recovery_bytes as f64 / parsed.total_bytes as f64) * 100.0) * 10.0)
                .round() as f32
                / 10.0
        } else {
            0.0
        };

        let retention_matches: Vec<ServerRetentionMatch> = cfg
            .servers
            .iter()
            .filter(|s| s.enabled && !s.host.trim().is_empty())
            .map(|s| {
                if s.retention_days == 0 {
                    ServerRetentionMatch {
                        server_id: s.id.clone(),
                        server_name: s.name.clone(),
                        backup: s.backup,
                        retention_days: 0,
                        covered: true,
                        margin_days: None,
                    }
                } else {
                    let margin = (s.retention_days as i64) - (parsed.avg_age_days.ceil() as i64);
                    ServerRetentionMatch {
                        server_id: s.id.clone(),
                        server_name: s.name.clone(),
                        backup: s.backup,
                        retention_days: s.retention_days,
                        covered: margin >= 0,
                        margin_days: Some(margin),
                    }
                }
            })
            .collect();

        let sorter_preview_path =
            sorter::preview_sorter(&cfg.sorters, &job_name, &effective_category, "mkv", None)
                .rendered_relative_path;

        let files: Vec<NzbInspectFile> = parsed
            .files
            .iter()
            .map(|f| NzbInspectFile {
                filename: f.filename.clone(),
                kind: f.kind,
                total_bytes: f.total_bytes,
                segments: f.segments.len(),
                par2_blocks: f.par2_blocks,
                would_hold: hold_par2 && f.kind == FileKind::Par2Volume,
            })
            .collect();

        Ok(NzbInspectResult {
            name: job_name,
            nzb_filename: nzb_filename.to_string(),
            category,
            effective_category,
            detected_password,
            is_duplicate,
            total_bytes: parsed.total_bytes,
            data_bytes,
            par2_recovery_bytes: parsed.par2_recovery_bytes,
            par2_held_bytes,
            par2_overhead_percent,
            total_files: files.len(),
            total_segments: parsed.total_segments,
            avg_age_days: (parsed.avg_age_days * 10.0).round() / 10.0,
            poster: parsed.primary_poster,
            groups: parsed.groups,
            extensions: parsed.extensions,
            has_par2: parsed.has_par2,
            rejected: rule_out.rejected,
            matched_rules: rule_out.matched_rule_names,
            rule_tags: rule_out.tags,
            rule_priority: rule_out.priority,
            rule_paused: rule_out.paused,
            rule_direct_unpack: rule_out.direct_unpack,
            sorter_preview_path,
            retention_matches,
            files,
        })
    }

    pub async fn inspect_nzb_url(&self, url: &str, opts: &AddNzbOptions) -> Result<NzbInspectResult> {
        let resp = self
            .http_client
            .get(url.trim())
            .send()
            .await
            .map_err(|e| VeloError::NzbParse(format!("failed fetching NZB URL: {e}")))?;
        if !resp.status().is_success() {
            return Err(VeloError::NzbParse(format!(
                "NZB URL returned HTTP {}",
                resp.status()
            )));
        }
        let cd_name = resp
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_disposition_filename);
        let url_name = url
            .split('?')
            .next()
            .unwrap_or(url)
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let fname = cd_name
            .or(url_name)
            .unwrap_or_else(|| "remote.nzb".to_string());
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| VeloError::NzbParse(format!("failed reading NZB body: {e}")))?;
        self.inspect_nzb_bytes(&bytes, &fname, opts)
    }

    pub fn server_stats(&self) -> Vec<ServerRuntimeStats> {
        self.router.snapshot_stats()
    }

    pub fn reset_server_circuit(&self, server_id: &str) {
        self.router.reset_circuit(server_id);
        self.pool.invalidate_server(server_id);
        self.telemetry
            .broadcast(WsEvent::ServersUpdated(self.router.snapshot_stats()));
        self.work_notify.notify_one();
    }

    pub async fn test_server(&self, cfg: &ServerConfig) -> ServerTestResult {
        nntp::test_server_connection(cfg).await
    }

    pub async fn probe_tools(&self) -> Vec<ExternalToolStatus> {
        let t = self.config.read().tools.clone();
        postproc::probe_external_tools(&t).await
    }

    pub fn list_scripts(&self) -> Vec<String> {
        let dir = self.config.read().paths.scripts_dir.clone();
        postproc::list_available_scripts(&dir)
    }

    pub async fn run_yenc_benchmark(&self, size_mb: usize, simd: bool) -> YencBenchmarkResult {
        tokio::task::spawn_blocking(move || yenc::run_benchmark(size_mb, simd))
            .await
            .unwrap_or(YencBenchmarkResult {
                backend: "error".into(),
                payload_mb: 0.0,
                encoded_mb: 0.0,
                duration_ms: 0.0,
                throughput_mb_s: 0.0,
                crc_verified: false,
            })
    }

    pub fn dry_run_rules(&self, ctx: &RuleEvalContext) -> RuleOutcome {
        let rules = self.config.read().rules.clone();
        rules::evaluate_rules(&rules, ctx, true)
    }

    pub fn rss_statuses(&self) -> Vec<RssFeedStatus> {
        self.rss_status.iter().map(|e| e.value().clone()).collect()
    }

    pub async fn preview_rss_feed(&self, feed: &RssFeedConfig) -> std::result::Result<Vec<RssItem>, String> {
        let mut items = rss::fetch_and_parse_feed(&self.http_client, feed).await?;
        for item in &mut items {
            item.already_seen = self.db.rss_is_seen(&feed.id, &item.guid).unwrap_or(false);
        }
        Ok(items)
    }

    pub async fn poll_rss_feed(&self, feed_id: &str) -> std::result::Result<(usize, usize), String> {
        let feed = self
            .config
            .read()
            .rss_feeds
            .iter()
            .find(|f| f.id == feed_id)
            .cloned()
            .ok_or_else(|| format!("RSS feed '{feed_id}' not found"))?;

        self.rss_last_poll.insert(feed.id.clone(), Instant::now());
        let res = rss::fetch_and_parse_feed(&self.http_client, &feed).await;
        match res {
            Ok(items) => {
                let total = items.len();
                let mut enqueued = 0usize;
                for item in items {
                    if self.db.rss_is_seen(&feed.id, &item.guid).unwrap_or(false) {
                        continue;
                    }
                    let _ = self
                        .db
                        .rss_mark_seen(&feed.id, &item.guid, &item.title, item.matched);
                    if item.matched {
                        let opts = AddNzbOptions {
                            name: Some(item.title.clone()),
                            category: Some(feed.category.clone()),
                            priority: Some(feed.priority),
                            pp_option: Some(feed.pp_option),
                            script: feed.script.clone(),
                            paused: Some(feed.paused),
                            source: Some(format!("rss:{}", feed.name)),
                            ..Default::default()
                        };
                        match self.add_nzb_url(&item.link, opts).await {
                            Ok(_) => {
                                enqueued += 1;
                                self.emit_webhook(
                                    WebhookEvent::RssMatched,
                                    "RSS Match Queued",
                                    format!("Feed `{}` matched **{}**", feed.name, item.title),
                                    json!({ "feed": feed.name, "title": item.title }),
                                );
                            }
                            Err(e) => {
                                self.telemetry.push_log(
                                    "WARN",
                                    "rss",
                                    format!("Feed '{}' skip '{}': {e}", feed.name, item.title),
                                );
                            }
                        }
                    }
                }
                let prev_matched = self
                    .rss_status
                    .get(&feed.id)
                    .map(|s| s.items_matched_session)
                    .unwrap_or(0);
                self.rss_status.insert(
                    feed.id.clone(),
                    RssFeedStatus {
                        feed_id: feed.id,
                        last_checked: Some(Utc::now()),
                        last_error: None,
                        items_found: total,
                        items_matched_session: prev_matched + enqueued as u64,
                    },
                );
                Ok((total, enqueued))
            }
            Err(err) => {
                let prev_matched = self
                    .rss_status
                    .get(&feed.id)
                    .map(|s| s.items_matched_session)
                    .unwrap_or(0);
                self.rss_status.insert(
                    feed.id.clone(),
                    RssFeedStatus {
                        feed_id: feed.id,
                        last_checked: Some(Utc::now()),
                        last_error: Some(err.clone()),
                        items_found: 0,
                        items_matched_session: prev_matched,
                    },
                );
                self.telemetry
                    .push_log("WARN", "rss", format!("Feed '{}' failed: {err}", feed.name));
                Err(err)
            }
        }
    }

    pub async fn test_webhook(&self, hook_id: &str) -> std::result::Result<(), String> {
        let hook = self
            .config
            .read()
            .webhooks
            .iter()
            .find(|h| h.id == hook_id)
            .cloned()
            .ok_or_else(|| format!("Webhook '{hook_id}' not found"))?;
        self.webhooks
            .send_one(
                &hook,
                WebhookEvent::Test,
                "VeloNZB Test Notification",
                "Your webhook integration is wired up and delivering correctly!",
                &json!({ "version": env!("CARGO_PKG_VERSION") }),
            )
            .await
    }

    pub fn recent_logs(&self, limit: usize) -> Vec<LogEntry> {
        self.telemetry.recent_logs(limit)
    }

    pub fn telemetry_history(&self) -> Vec<TelemetrySnapshot> {
        self.telemetry.history()
    }

    fn emit_webhook(
        &self,
        event: WebhookEvent,
        title: impl Into<String>,
        message: impl Into<String>,
        details: serde_json::Value,
    ) {
        let hooks = self.config.read().webhooks.clone();
        self.webhooks
            .dispatch_many(hooks, event, title.into(), message.into(), details);
    }

    fn broadcast_queue_snapshot(&self) {
        if let Ok(views) = self.list_queue_views() {
            self.telemetry.broadcast(WsEvent::QueueSnapshot(views));
        }
    }

    fn to_job_view(&self, job: JobRecord) -> JobView {
        let speed_bps = self
            .active_jobs
            .get(&job.id)
            .map(|r| r.speed_bps.load(Ordering::Relaxed))
            .unwrap_or(0);
        let active_total = job.total_bytes.saturating_sub(job.par2_held_bytes);
        let progress_percent = if active_total == 0 {
            if job.status.is_postproc() || job.status == JobStatus::Completed {
                100.0
            } else {
                0.0
            }
        } else {
            (((job.downloaded_bytes + job.missing_bytes) as f64 / active_total as f64) * 100.0)
                .clamp(0.0, 100.0) as f32
        };
        let remaining = active_total.saturating_sub(job.downloaded_bytes + job.missing_bytes);
        let eta_secs = if speed_bps > 0 && remaining > 0 {
            Some(remaining / speed_bps)
        } else {
            None
        };
        let health_percent = if job.total_bytes == 0 {
            100.0
        } else {
            let lost = job.missing_bytes as f64;
            ((1.0 - (lost / job.total_bytes as f64)) * 100.0).clamp(0.0, 100.0) as f32
        };
        let (files_total, files_completed, par2_recovery_bytes) =
            if let Some(rt) = self.active_jobs.get(&job.id) {
                let total = rt.files.len();
                let mut done = 0usize;
                let mut par2_bytes = 0u64;
                for e in rt.files.iter() {
                    let f = e.value();
                    if f.completed {
                        done += 1;
                    }
                    if f.kind == FileKind::Par2Volume
                        || (f.kind == FileKind::Par2Index && f.total_bytes >= 512 * 1024)
                    {
                        par2_bytes = par2_bytes.saturating_add(f.total_bytes);
                    }
                }
                (total, done, par2_bytes)
            } else {
                self.db.job_file_counts(&job.id).unwrap_or((0, 0, job.par2_held_bytes))
            };

        let ep_key =
            sorter::extract_job_episode_key(&job.name, &job.original_name, &job.nzb_filename);
        let (show_group, show_key, episode_tag) = match ep_key {
            Some(k) => {
                let tag = k.episode_tag();
                (
                    Some(k.display_title),
                    Some(k.show_key),
                    if tag.is_empty() { None } else { Some(tag) },
                )
            }
            None => (None, None, None),
        };

        JobView {
            job,
            speed_bps,
            eta_secs,
            progress_percent,
            health_percent,
            files_total,
            files_completed,
            par2_recovery_bytes,
            show_group,
            show_key,
            episode_tag,
        }
    }

    fn flush_server_usage_to_db(&self) {
        let drained = {
            let mut g = self.server_usage_delta.lock();
            std::mem::take(&mut *g)
        };
        for (sid, d) in drained {
            let _ = self.db.add_server_usage(
                &sid,
                d.bytes,
                d.ok,
                d.missing,
                d.failed,
                d.latency_sum_ms,
                d.latency_samples,
            );
        }
    }

    fn checkpoint_active_jobs(&self) {
        for entry in self.active_jobs.iter() {
            let rt = entry.value();
            let seg_updates = {
                let mut g = rt.pending_db_segments.lock();
                std::mem::take(&mut *g)
            };
            if !seg_updates.is_empty() {
                let _ = self.db.mark_segments_batch(&seg_updates);
            }
            let job_snap = rt.job.lock().clone();
            let _ = self.db.update_job(&job_snap);
            self.telemetry
                .broadcast(WsEvent::JobUpdated(self.to_job_view(job_snap)));
        }
    }

    /// Core dispatcher: finds highest-priority active jobs and dispatches pipelined NNTP batches.
    async fn dispatcher_loop(self: Arc<Self>) {
        loop {
            if self.shutdown.load(Ordering::Relaxed) {
                break;
            }
            if self.is_paused() {
                tokio::select! {
                    _ = self.work_notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                    _ = self.shutdown_notify.notified() => break,
                }
                continue;
            }

            let jobs = self.db.list_jobs().unwrap_or_default();
            let mut dispatched_any = false;

            for job in jobs {
                if self.shutdown.load(Ordering::Relaxed) || self.is_paused() {
                    break;
                }
                if !matches!(job.status, JobStatus::Queued | JobStatus::Downloading) {
                    continue;
                }
                if self.router.total_enabled_connections() == 0 {
                    break;
                }

                let rt = match self.ensure_job_loaded(&job) {
                    Ok(r) => r,
                    Err(e) => {
                        self.telemetry.push_log(
                            "ERROR",
                            "queue",
                            format!("Failed loading job '{}': {e}", job.name),
                        );
                        continue;
                    }
                };
                if rt.paused.load(Ordering::Relaxed) || rt.cancelled.load(Ordering::Relaxed) {
                    continue;
                }

                // Transition Queued -> Downloading on first activation (with optional STAT pre-check!)
                let need_precheck = {
                    let mut jg = rt.job.lock();
                    if jg.status == JobStatus::Queued {
                        let do_pc = self.config.read().engine.check_before_download
                            && !rt.precheck_done.swap(true, Ordering::Relaxed)
                            && jg.completed_segments == 0;
                        jg.status = JobStatus::Downloading;
                        if jg.started_at.is_none() {
                            jg.started_at = Some(Utc::now());
                        }
                        if do_pc {
                            jg.stage_message = Some("Probing article availability (STAT)...".into());
                        }
                        *rt.download_start.lock() = Some(Instant::now());
                        let _ = self.db.update_job(&jg);
                        self.telemetry
                            .broadcast(WsEvent::JobUpdated(self.to_job_view(jg.clone())));
                        do_pc
                    } else {
                        false
                    }
                };

                if need_precheck {
                    if let Err(reason) = self.run_stat_precheck(&rt).await {
                        rt.cancelled.store(true, Ordering::SeqCst);
                        let snap = {
                            let mut jg = rt.job.lock();
                            jg.status = JobStatus::Failed;
                            jg.error_message = Some(reason);
                            jg.clone()
                        };
                        self.finalize_failed_job(&snap, &rt).await;
                        continue;
                    }
                    rt.job.lock().stage_message = None;
                }

                // Dispatch batches across available server connections
                let (strategy, default_pipe, fill_idle) = {
                    let e = &self.config.read().engine;
                    (
                        e.routing_strategy,
                        e.default_pipeline_depth.clamp(1, 16),
                        e.fill_idle_connections,
                    )
                };

                loop {
                    if self.is_paused()
                        || rt.paused.load(Ordering::Relaxed)
                        || rt.cancelled.load(Ordering::Relaxed)
                    {
                        break;
                    }

                    // Peek first pending segment to select the optimal eligible server
                    let peek_info = {
                        let pq = rt.pending.lock();
                        pq.front().map(|p| (p.age_days, p.tried_servers.clone()))
                    };
                    let Some((age_days, tried)) = peek_info else {
                        break;
                    };

                    let candidates = self.router.rank_servers(age_days, &tried, strategy);
                    if candidates.is_empty() {
                        // Never mark segments permanently missing when an eligible server is only
                        // waiting out a temporary circuit-breaker cooldown or monthly quota block!
                        if let Some(wait) = self.router.next_circuit_retry(age_days, &tried) {
                            let msg = format!(
                                "Server circuit open; retrying in {}s...",
                                wait.as_secs().max(1)
                            );
                            let mut jg = rt.job.lock();
                            if jg.stage_message.as_deref() != Some(msg.as_str()) {
                                jg.stage_message = Some(msg);
                                self.telemetry
                                    .broadcast(WsEvent::JobUpdated(self.to_job_view(jg.clone())));
                            }
                            break;
                        }
                        if self.router.has_quota_blocked_server(age_days, &tried) {
                            let msg = "Waiting: eligible server monthly quota reached";
                            let mut jg = rt.job.lock();
                            if jg.stage_message.as_deref() != Some(msg) {
                                jg.stage_message = Some(msg.to_string());
                                self.telemetry
                                    .broadcast(WsEvent::JobUpdated(self.to_job_view(jg.clone())));
                            }
                            break;
                        }
                        // Pop and mark permanently missing across all eligible servers!
                        let missing_seg = rt.pending.lock().pop_front();
                        if let Some(seg) = missing_seg {
                            self.handle_segment_missing(&rt, seg).await;
                            dispatched_any = true;
                            continue;
                        }
                        break;
                    }

                    // Pick first candidate that currently has an open connection slot
                    let mut acquired = None;
                    let now_inst = Instant::now();
                    for srv in candidates {
                        let in_backoff = self
                            .server_connect_backoff
                            .get(&srv.id)
                            .map(|u| *u > now_inst)
                            .unwrap_or(false);
                        if in_backoff {
                            // Still reuse healthy already-open idle sockets while dialing is paused
                            if let Some(conn) = self.pool.try_acquire_idle(&srv).await {
                                acquired = Some((srv, conn));
                                break;
                            }
                            continue;
                        }
                        match self.pool.try_acquire(&srv).await {
                            Ok(Some(conn)) => {
                                acquired = Some((srv, conn));
                                break;
                            }
                            Ok(None) => continue,
                            Err(VeloError::ServerUnavailable(msg)) => {
                                self.server_connect_backoff
                                    .insert(srv.id.clone(), Instant::now() + Duration::from_secs(2));
                                let should_log = self
                                    .server_limit_logged
                                    .get(&srv.id)
                                    .map(|t| t.elapsed() >= Duration::from_secs(30))
                                    .unwrap_or(true);
                                if should_log {
                                    self.server_limit_logged.insert(srv.id.clone(), Instant::now());
                                    self.telemetry.push_log(
                                        "WARN",
                                        "nntp",
                                        format!(
                                            "Server '{}' hit temporary connection limit ({msg}); backing off new sockets",
                                            srv.name
                                        ),
                                    );
                                }
                                continue;
                            }
                            Err(e) => {
                                let tripped = self.router.record_failure(&srv.id, e.to_string());
                                if tripped {
                                    self.telemetry.push_log(
                                        "ERROR",
                                        "nntp",
                                        format!("Circuit breaker opened for server '{}': {e}", srv.name),
                                    );
                                    self.emit_webhook(
                                        WebhookEvent::ServerDown,
                                        "Usenet Server Unavailable",
                                        format!("Circuit breaker tripped for **{}**: {e}", srv.name),
                                        json!({ "server": srv.name, "error": e.to_string() }),
                                    );
                                }
                            }
                        }
                    }

                    let Some((srv, conn)) = acquired else {
                        // All eligible server connection slots are saturated (full line-rate utilization!)
                        break;
                    };

                    // Clear any temporary wait banner once a connection slot succeeds
                    {
                        let mut jg = rt.job.lock();
                        if let Some(ref sm) = jg.stage_message {
                            if sm.starts_with("Server circuit open;")
                                || sm.starts_with("Waiting: eligible server monthly quota")
                            {
                                jg.stage_message = None;
                                self.telemetry
                                    .broadcast(WsEvent::JobUpdated(self.to_job_view(jg.clone())));
                            }
                        }
                    }

                    let configured_pipe = if srv.pipeline_depth > 0 {
                        srv.pipeline_depth.clamp(1, 16)
                    } else {
                        default_pipe
                    };
                    let pipe_depth = self
                        .server_pipeline_override
                        .get(&srv.id)
                        .map(|v| (*v).min(configured_pipe).max(1))
                        .unwrap_or(configured_pipe);

                    // Pop up to `pipe_depth` pending segments eligible for `srv.id`
                    let mut batch = Vec::with_capacity(pipe_depth);
                    {
                        let mut pq = rt.pending.lock();
                        let mut skipped = VecDeque::new();
                        while batch.len() < pipe_depth {
                            let Some(item) = pq.pop_front() else {
                                break;
                            };
                            let ret_ok = srv.retention_days == 0
                                || item.age_days <= srv.retention_days as f32;
                            if !item.tried_servers.contains(&srv.id) && ret_ok {
                                batch.push(item);
                            } else {
                                skipped.push_back(item);
                            }
                        }
                        while let Some(s) = skipped.pop_back() {
                            pq.push_front(s);
                        }
                    }

                    if batch.is_empty() {
                        drop(conn);
                        break;
                    }

                    rt.inflight.fetch_add(batch.len(), Ordering::Relaxed);
                    self.router.inc_active(&srv.id);
                    dispatched_any = true;

                    let mgr = Arc::clone(&self);
                    let rt_clone = Arc::clone(&rt);
                    tokio::spawn(async move {
                        mgr.execute_pipelined_batch(rt_clone, srv, conn, batch)
                            .await;
                    });
                }

                // Check if all non-held segments for this job are finished
                let is_drained =
                    rt.pending.lock().is_empty() && rt.inflight.load(Ordering::Relaxed) == 0;
                if is_drained && !rt.cancelled.load(Ordering::Relaxed) {
                    self.maybe_start_postproc(Arc::clone(&rt));
                }

                // Unless `fill_idle_connections` is enabled AND primary dispatch slots are actually
                // idle, keep all sockets focused on the highest-ordered job (avoiding prematurely
                // flipping lower queued or preempted episodes back into `Downloading`).
                if !is_drained && (!fill_idle || !self.router.has_idle_dispatch_slot()) {
                    break;
                }
            }

            if !dispatched_any {
                tokio::select! {
                    _ = self.work_notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(200)) => {}
                    _ = self.shutdown_notify.notified() => break,
                }
            } else {
                tokio::task::yield_now().await;
            }
        }
    }

    fn ensure_job_loaded(&self, job: &JobRecord) -> Result<Arc<ActiveJobRuntime>> {
        if let Some(existing) = self.active_jobs.get(&job.id) {
            return Ok(Arc::clone(existing.value()));
        }
        let files = self.db.list_job_files(&job.id)?;
        let pending_segs = self.db.list_pending_segments(&job.id)?;
        let now = Utc::now().timestamp();

        let files_map = DashMap::new();
        for f in &files {
            files_map.insert(f.id, f.clone());
        }

        if job.direct_unpack {
            self.direct_unpack
                .register_job(&job.id, Path::new(&job.incomplete_path), &files);
        }

        let mut pq = VecDeque::with_capacity(pending_segs.len());
        let mut offset_acc: HashMap<i64, u64> = HashMap::new();
        for seg in pending_segs {
            if let Some(f) = files_map.get(&seg.file_id) {
                let age = ((now - f.posted_at).max(0) as f32) / 86400.0;
                let off = offset_acc.entry(seg.file_id).or_insert(0);
                let fallback_offset = *off;
                *off = off.saturating_add(seg.bytes);
                pq.push_back(PendingSegment {
                    seg,
                    filename: f.filename.clone(),
                    fallback_offset,
                    age_days: age,
                    tried_servers: HashSet::new(),
                    retries: 0,
                });
            }
        }

        let job_limiter = job
            .bandwidth_limit_kbps
            .filter(|&k| k > 0)
            .map(|k| Arc::new(BandwidthLimiter::new(k.saturating_mul(1024))));

        let rt = Arc::new(ActiveJobRuntime {
            job: Mutex::new(job.clone()),
            files: files_map,
            pending: Mutex::new(pq),
            inflight: AtomicUsize::new(0),
            bytes_window: AtomicU64::new(0),
            speed_bps: AtomicU64::new(0),
            cancelled: AtomicBool::new(false),
            paused: AtomicBool::new(job.status == JobStatus::Paused),
            par2_unhold_attempted: AtomicBool::new(false),
            precheck_done: AtomicBool::new(false),
            job_limiter,
            stage_log: Mutex::new(Vec::new()),
            download_start: Mutex::new(None),
            download_elapsed_secs: Mutex::new(0.0),
            pending_db_segments: Mutex::new(Vec::new()),
            header_names: DashMap::new(),
        });
        self.active_jobs.insert(job.id.clone(), Arc::clone(&rt));
        Ok(rt)
    }

    async fn execute_pipelined_batch(
        self: Arc<Self>,
        rt: Arc<ActiveJobRuntime>,
        srv: ServerConfig,
        mut pooled: nntp::PooledConnection,
        batch: Vec<PendingSegment>,
    ) {
        let batch_len = batch.len();
        let simd_enabled = self.config.read().engine.simd_yenc;
        let max_retries = self.config.read().engine.max_retries_per_segment;
        let incomplete_dir = PathBuf::from(rt.job.lock().incomplete_path.clone());

        let msg_ids: Vec<&str> = batch.iter().map(|b| b.seg.message_id.as_str()).collect();
        let t0 = Instant::now();
        let fetch_res = pooled.conn_mut().fetch_bodies_pipelined(&msg_ids).await;
        let elapsed_ms = (t0.elapsed().as_secs_f64() * 1000.0) / (batch_len.max(1) as f64);

        match fetch_res {
            Ok(results) => {
                drop(pooled);
                self.router.dec_active(&srv.id);

                for (mut item, body_res) in batch.into_iter().zip(results.into_iter()) {
                    if rt.cancelled.load(Ordering::Relaxed) {
                        continue;
                    }
                    match body_res {
                        BodyResult::Found(raw_body) => {
                            let raw_len = raw_body.len();
                            self.limiter.acquire(raw_len).await;
                            if let Some(ref jl) = rt.job_limiter {
                                jl.acquire(raw_len).await;
                            }

                            // Offload SIMD yEnc (or UUencode/Base64 fallback) + CRC32 to blocking pool
                            let fallback_off = item.fallback_offset;
                            let decoded_res = tokio::task::spawn_blocking(move || {
                                codec::decode_any_article(&raw_body, simd_enabled, true, fallback_off)
                            })
                            .await;

                            match decoded_res {
                                Ok(Ok(decoded)) => {
                                    let dec_len = decoded.data.len() as u64;
                                    // Use exact decoded header size (`=ybegin size=`) for pre-allocation.
                                    // Never pre-allocate to raw NZB `<segment bytes>` (`item.file_size`), which includes
                                    // ~3% yEnc (or ~33% Base64/UU) wire-encoding overhead and leaves trailing zero bytes!
                                    let expected_size = decoded.file_size.unwrap_or(0);

                                    // Upgrade generic `file_0001.bin` names using decoded header filename when safe
                                    let resolved_name = self.resolve_header_filename(
                                        &rt,
                                        item.seg.file_id,
                                        &item.filename,
                                        decoded.filename.as_deref(),
                                    );
                                    let target_path = incomplete_dir.join(&resolved_name);

                                    if let Err(e) = self
                                        .disk
                                        .write_segment(
                                            item.seg.file_id,
                                            target_path,
                                            expected_size,
                                            decoded.offset,
                                            decoded.data,
                                        )
                                        .await
                                    {
                                        self.telemetry.push_log(
                                            "ERROR",
                                            "disk",
                                            format!("Write failed for {}: {e}", item.filename),
                                        );
                                        item.retries += 1;
                                        if item.retries <= max_retries {
                                            rt.pending.lock().push_back(item);
                                        } else {
                                            self.handle_segment_missing(&rt, item).await;
                                        }
                                        continue;
                                    }

                                    self.router.record_success(&srv.id, raw_len as u64, elapsed_ms);
                                    self.telemetry.add_downloaded_bytes(raw_len as u64);
                                    self.telemetry.add_article();
                                    rt.bytes_window.fetch_add(raw_len as u64, Ordering::Relaxed);
                                    {
                                        let mut u = self.server_usage_delta.lock();
                                        let e = u.entry(srv.id.clone()).or_default();
                                        e.bytes += raw_len as u64;
                                        e.ok += 1;
                                        e.latency_sum_ms += elapsed_ms;
                                        e.latency_samples += 1;
                                    }
                                    {
                                        let mut jg = rt.job.lock();
                                        jg.downloaded_bytes =
                                            jg.downloaded_bytes.saturating_add(item.seg.bytes.max(dec_len));
                                        jg.completed_segments = jg.completed_segments.saturating_add(1);
                                        *jg.server_bytes.entry(srv.id.clone()).or_insert(0) +=
                                            raw_len as u64;
                                    }
                                    rt.pending_db_segments
                                        .lock()
                                        .push((item.seg.id, SegmentState::Completed));

                                    self.advance_file_completion(&rt, item.seg.file_id, dec_len, false, true)
                                        .await;
                                }
                                Ok(Err(e)) => {
                                    // CRC mismatch or corrupt yEnc: try another server!
                                    tracing::debug!(
                                        server = %srv.name,
                                        msg_id = %item.seg.message_id,
                                        error = %e,
                                        "yEnc decode/CRC error; retrying next server"
                                    );
                                    item.tried_servers.insert(srv.id.clone());
                                    rt.pending.lock().push_front(item);
                                }
                                Err(_) => {
                                    item.retries += 1;
                                    rt.pending.lock().push_back(item);
                                }
                            }
                        }
                        BodyResult::Missing => {
                            self.router.record_missing(&srv.id, elapsed_ms);
                            {
                                let mut u = self.server_usage_delta.lock();
                                let e = u.entry(srv.id.clone()).or_default();
                                e.missing += 1;
                                e.latency_sum_ms += elapsed_ms;
                                e.latency_samples += 1;
                            }
                            item.tried_servers.insert(srv.id.clone());
                            rt.pending.lock().push_front(item);
                        }
                    }
                }
            }
            Err(e) => {
                let was_reused = pooled.is_reused();
                pooled.discard();
                self.router.dec_active(&srv.id);

                let auto_fb = self.config.read().engine.auto_pipeline_fallback;
                let is_transient_limit = matches!(e, VeloError::ServerUnavailable(_));
                let is_stale_idle_close = was_reused
                    && matches!(
                        e,
                        VeloError::Io(ref ioe)
                            if matches!(
                                ioe.kind(),
                                std::io::ErrorKind::UnexpectedEof
                                    | std::io::ErrorKind::ConnectionReset
                                    | std::io::ErrorKind::BrokenPipe
                                    | std::io::ErrorKind::ConnectionAborted
                            )
                    )
                    || (was_reused
                        && matches!(e, VeloError::NntpProtocol(ref msg) if msg == "server closed connection"));

                if is_stale_idle_close {
                    // Server silently closed an idle keep-alive/TLS socket without close_notify;
                    // discard & re-queue seamlessly without penalizing server health or retries.
                    tracing::debug!(
                        server = %srv.name,
                        error = %e,
                        "Discarded stale idle NNTP socket; retrying batch on fresh connection"
                    );
                } else if auto_fb && batch_len > 1 && matches!(e, VeloError::NntpProtocol(_)) {
                    let prev = self.server_pipeline_override.insert(srv.id.clone(), 1);
                    if prev != Some(1) {
                        self.telemetry.push_log(
                            "WARN",
                            "nntp",
                            format!(
                                "Server '{}' rejected pipelined batch ({batch_len}x: {e}); auto-falling back to 1x sequential BODY",
                                srv.name
                            ),
                        );
                    }
                } else if !is_transient_limit {
                    {
                        let mut u = self.server_usage_delta.lock();
                        u.entry(srv.id.clone()).or_default().failed += batch_len as u64;
                    }
                    let tripped = self.router.record_failure(&srv.id, e.to_string());
                    if tripped {
                        self.telemetry.push_log(
                            "ERROR",
                            "nntp",
                            format!("Circuit breaker opened for '{}': {e}", srv.name),
                        );
                        self.emit_webhook(
                            WebhookEvent::ServerDown,
                            "Usenet Server Unavailable",
                            format!("Circuit breaker opened for **{}**: {e}", srv.name),
                            json!({ "server": srv.name, "error": e.to_string() }),
                        );
                    }
                } else {
                    // Brief pause on 502/503 transient connection-limit response
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }

                // Re-queue batch segments
                let mut pq = rt.pending.lock();
                for mut item in batch.into_iter().rev() {
                    if !is_transient_limit && !is_stale_idle_close {
                        item.retries += 1;
                        if item.retries > max_retries {
                            item.tried_servers.insert(srv.id.clone());
                            item.retries = 0;
                        }
                    }
                    pq.push_front(item);
                }
            }
        }

        rt.inflight.fetch_sub(batch_len, Ordering::Relaxed);
        self.work_notify.notify_one();
    }

    async fn handle_segment_missing(&self, rt: &Arc<ActiveJobRuntime>, item: PendingSegment) {
        rt.pending_db_segments
            .lock()
            .push((item.seg.id, SegmentState::Missing));
        let abort_reason = {
            let mut jg = rt.job.lock();
            jg.missing_bytes = jg.missing_bytes.saturating_add(item.seg.bytes);
            jg.missing_segments = jg.missing_segments.saturating_add(1);
            let cfg = self.config.read();
            if cfg.engine.abort_on_unrepairable {
                // Count explicit `.volXX+YY.par2` recovery volumes PLUS any `.par2` file >= 512 KiB
                // (obfuscated NZBs often name multi-MB recovery files `<hash>.par2` without `.vol`).
                let par2_recovery_bytes: u64 = rt
                    .files
                    .iter()
                    .filter(|f| {
                        f.value().kind == FileKind::Par2Volume
                            || (f.value().kind == FileKind::Par2Index
                                && f.value().total_bytes >= 512 * 1024)
                    })
                    .map(|f| f.value().total_bytes)
                    .sum();
                let has_explicit_par2 = rt.files.iter().any(|f| {
                    f.value().kind == FileKind::Par2Volume
                        || (f.value().kind == FileKind::Par2Index
                            && f.value().total_bytes >= 512 * 1024)
                });
                let looks_obfuscated = !has_explicit_par2
                    && rt.files.len() >= 5
                    && rt.files.iter().any(|f| {
                        f.value().kind == FileKind::Other
                            || nzb::is_generic_or_counter_filename(&f.value().filename)
                    });
                evaluate_early_abort(
                    jg.total_bytes,
                    jg.completed_segments,
                    jg.missing_segments,
                    jg.missing_bytes,
                    par2_recovery_bytes,
                    looks_obfuscated,
                )
            } else {
                None
            }
        };

        self.advance_file_completion(rt, item.seg.file_id, 0, true, false)
            .await;

        if let Some(reason) = abort_reason {
            if !rt.cancelled.swap(true, Ordering::SeqCst) {
                let job_snap = {
                    let mut jg = rt.job.lock();
                    jg.status = JobStatus::Failed;
                    jg.error_message = Some(reason);
                    jg.clone()
                };
                self.finalize_failed_job(&job_snap, rt).await;
            }
        }
    }

    async fn advance_file_completion(
        &self,
        rt: &Arc<ActiveJobRuntime>,
        file_id: i64,
        bytes_added: u64,
        missing: bool,
        crc_ok: bool,
    ) {
        let completed_info = {
            let Some(mut f) = rt.files.get_mut(&file_id) else {
                return;
            };
            f.downloaded_bytes = f.downloaded_bytes.saturating_add(bytes_added);
            if missing {
                f.missing_segments = f.missing_segments.saturating_add(1);
                f.crc_valid = Some(false);
            } else {
                f.completed_segments = f.completed_segments.saturating_add(1);
                if f.crc_valid.is_none() {
                    f.crc_valid = Some(crc_ok);
                } else if !crc_ok {
                    f.crc_valid = Some(false);
                }
            }
            if f.completed_segments + f.missing_segments >= f.total_segments && !f.completed {
                f.completed = true;
                Some(f.clone())
            } else {
                None
            }
        };

        if let Some(f) = completed_info {
            let _ = self.disk.flush_file(file_id, true).await;
            let _ = self.db.update_file_progress(
                f.id,
                f.downloaded_bytes,
                f.completed_segments,
                f.missing_segments,
                f.crc_valid,
                true,
            );

            let (job_id, inc_dir, do_du, job_pw) = {
                let jg = rt.job.lock();
                (
                    jg.id.clone(),
                    PathBuf::from(&jg.incomplete_path),
                    jg.direct_unpack && jg.pp_option >= 2,
                    jg.password.clone(),
                )
            };

            if f.kind == FileKind::Archive {
                let intact = f.missing_segments == 0 && f.crc_valid != Some(false);
                let cfg = self.config.read().clone();
                let passwords = postproc::collect_passwords(job_pw.as_deref(), &cfg.engine);

                // Early encrypted-archive header probe on volume 1
                if intact {
                    let is_entry = crate::direct_unpack::classify_archive_volume(&f.filename)
                        .map(|(_, ep)| ep)
                        .unwrap_or(false);
                    if is_entry {
                        let fpath = inc_dir.join(&f.filename);
                        if let Some(probe) = archive_probe::probe_archive_file(&fpath) {
                            if probe.is_encrypted() && passwords.is_empty() {
                                let msg = format!(
                                    "Encrypted {:?} archive detected in '{}' with no password configured",
                                    probe.format, f.filename
                                );
                                self.telemetry.push_log("WARN", "archive", msg.clone());
                                {
                                    let jg = rt.job.lock();
                                    self.telemetry.broadcast(WsEvent::PasswordRequired {
                                        job_id: jg.id.clone(),
                                        nzo_id: jg.nzo_id.clone(),
                                        job_name: jg.name.clone(),
                                        filename: f.filename.clone(),
                                        format: format!("{:?}", probe.format),
                                    });
                                }
                                if cfg.engine.fail_on_encrypted_no_password
                                    && !rt.cancelled.swap(true, Ordering::SeqCst)
                                {
                                    let snap = {
                                        let mut jg = rt.job.lock();
                                        jg.status = JobStatus::Failed;
                                        jg.error_message = Some(msg);
                                        jg.clone()
                                    };
                                    self.finalize_failed_job(&snap, rt).await;
                                    return;
                                }
                                if do_du {
                                    self.direct_unpack
                                        .abort_job(&job_id, "Password required — Direct-Unpack skipped");
                                    rt.job.lock().direct_unpack_status =
                                        Some("Encrypted (password needed)".into());
                                    return;
                                }
                            }
                        }
                    }
                }

                if do_du {
                    let rt_weak = Arc::downgrade(rt);
                    let telemetry = Arc::clone(&self.telemetry);
                    self.direct_unpack.on_file_completed(
                        &job_id,
                        inc_dir,
                        &f.filename,
                        intact,
                        cfg.engine.streaming_direct_unpack,
                        cfg.tools,
                        passwords,
                        move |status, pct| {
                            if let Some(r) = rt_weak.upgrade() {
                                let mut jg = r.job.lock();
                                jg.direct_unpack_status = Some(status.clone());
                                jg.direct_unpack_progress = pct;
                                telemetry.push_log(
                                    "INFO",
                                    "direct_unpack",
                                    format!("[{}] {status}", jg.name),
                                );
                            }
                        },
                    );
                }
            }
        }
    }

    fn maybe_start_postproc(self: &Arc<Self>, rt: Arc<ActiveJobRuntime>) {
        let should_launch = {
            let mut jg = rt.job.lock();
            if jg.status != JobStatus::Downloading {
                return;
            }
            if let Some(start) = rt.download_start.lock().take() {
                *rt.download_elapsed_secs.lock() += start.elapsed().as_secs_f64();
            }
            jg.status = JobStatus::Verifying;
            jg.stage_message = Some("Queued for verification".into());
            jg.stage_progress = 0.0;
            let _ = self.db.update_job(&jg);
            true
        };
        if !should_launch {
            return;
        }
        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            mgr.run_postproc_pipeline(rt).await;
        });
    }

    async fn run_postproc_pipeline(self: Arc<Self>, rt: Arc<ActiveJobRuntime>) {
        // Respect postproc pause toggle
        while self.is_postproc_paused() && !self.shutdown.load(Ordering::Relaxed) {
            if rt.cancelled.load(Ordering::Relaxed) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        let Ok(permit) = Arc::clone(&self.postproc_sem).acquire_owned().await else {
            return;
        };
        self.active_postprocs.fetch_add(1, Ordering::Relaxed);
        let result = self.run_postproc_inner(&rt, Some(permit)).await;
        self.active_postprocs.fetch_sub(1, Ordering::Relaxed);

        match result {
            PostProcOutcome::ResumeForPar2 => {
                // Unheld PAR2 volumes queued; let dispatcher download them!
                self.work_notify.notify_one();
            }
            PostProcOutcome::Completed(history) => {
                let job_id = history.id.clone();
                let dup_key = rt.job.lock().duplicate_key.clone();
                let _ = self.db.insert_history(&history, &dup_key);
                let _ = self.db.delete_job(&job_id);
                self.active_jobs.remove(&job_id);
                self.telemetry.broadcast(WsEvent::JobRemoved { id: job_id });
                self.telemetry
                    .broadcast(WsEvent::HistoryAdded(history.clone()));
                self.telemetry.push_log(
                    "INFO",
                    "postproc",
                    format!(
                        "Completed '{}' in {:.1}s -> {}",
                        history.name,
                        history.download_secs + history.verify_secs + history.repair_secs + history.unpack_secs,
                        history.final_path.as_deref().unwrap_or("")
                    ),
                );
                self.emit_webhook(
                    WebhookEvent::JobCompleted,
                    "Download Completed",
                    format!(
                        "**{}** ({:.1} MiB) completed in `{}`{}",
                        history.name,
                        history.total_bytes as f64 / (1024.0 * 1024.0),
                        history.category,
                        if history.direct_unpacked {
                            " ⚡ Direct-Unpacked"
                        } else {
                            ""
                        }
                    ),
                    json!({
                        "nzo_id": history.nzo_id,
                        "name": history.name,
                        "category": history.category,
                        "path": history.final_path,
                        "direct_unpacked": history.direct_unpacked,
                        "par2_repaired": history.par2_repaired,
                    }),
                );

                if self.db.list_jobs().map(|v| v.is_empty()).unwrap_or(false) {
                    self.emit_webhook(
                        WebhookEvent::QueueEmpty,
                        "Queue Empty",
                        "All queued downloads have finished.",
                        json!({}),
                    );
                }
            }
            PostProcOutcome::Failed(err_msg) => {
                let snap = {
                    let mut jg = rt.job.lock();
                    jg.status = JobStatus::Failed;
                    jg.error_message = Some(err_msg);
                    jg.clone()
                };
                self.finalize_failed_job(&snap, &rt).await;
            }
            PostProcOutcome::Cancelled => {}
        }
    }

    async fn run_postproc_inner(
        self: &Arc<Self>,
        rt: &Arc<ActiveJobRuntime>,
        mut postproc_permit: Option<OwnedSemaphorePermit>,
    ) -> PostProcOutcome {
        if rt.cancelled.load(Ordering::Relaxed) {
            return PostProcOutcome::Cancelled;
        }
        // Flush any remaining cached chunks for this job's files
        let file_ids: Vec<i64> = rt.files.iter().map(|e| *e.key()).collect();
        for fid in file_ids {
            let _ = self.disk.flush_file(fid, true).await;
        }
        let seg_updates = std::mem::take(&mut *rt.pending_db_segments.lock());
        let _ = self.db.mark_segments_batch(&seg_updates);

        let cfg = self.config.read().clone();
        let job_snap = rt.job.lock().clone();
        let inc_dir = PathBuf::from(&job_snap.incomplete_path);

        // Apply any decoded yEnc/UUencode header filename hints for extensionless/counter files
        // safely now that all disk write buffers for this job are flushed.
        for entry in rt.header_names.iter() {
            let fid = *entry.key();
            let hint = entry.value().clone();
            if let Some(mut f) = rt.files.get_mut(&fid) {
                let needs_upgrade = nzb::is_generic_or_counter_filename(&f.filename)
                    || !f.filename.contains('.');
                if needs_upgrade && hint != f.filename && hint.contains('.') {
                    let old_path = inc_dir.join(&f.filename);
                    let new_path = inc_dir.join(&hint);
                    if old_path.is_file() && !new_path.exists() && std::fs::rename(&old_path, &new_path).is_ok() {
                        let old_name = f.filename.clone();
                        f.filename = hint.clone();
                        let _ = self.db.update_file_filename(fid, &hint);
                        self.push_stage_log(
                            rt,
                            "deobfuscate",
                            format!("Applied yEnc header name {old_name} -> {hint}"),
                            None,
                        );
                    }
                }
            }
        }

        let mut verify_secs = 0.0f64;
        let mut repair_secs = 0.0f64;
        let mut unpack_secs = 0.0f64;
        let mut script_secs = 0.0f64;
        let mut par2_repaired = false;
        let mut par2_blocks_missing = 0u32;
        let mut par2_blocks_repaired = 0u32;
        let mut direct_unpacked = false;
        let mut script_exit_code = None;
        let mut script_log = None;

        // Stage 1: Native PAR2 Verification + Deobfuscation (when pp_option >= 1)
        if job_snap.pp_option >= 1 {
            self.set_job_stage(rt, JobStatus::Verifying, "Running native parallel PAR2 verification", 15.0);
            let t_ver = Instant::now();
            let dir_c = inc_dir.clone();
            let deob = cfg.engine.deobfuscate_filenames;
            let verify_res = tokio::task::spawn_blocking(
                move || -> Result<(Vec<(String, String)>, Vec<par2::Par2VerifyReport>)> {
                    // Rename obfuscated/extensionless files carrying `PAR2\0PKT` magic (e.g. `14`, `1_14`)
                    let par2_revealed = par2::reveal_obfuscated_par2_files(&dir_c);
                    let sets = par2::load_par2_sets(&dir_c)?;
                    let mut reports = Vec::new();
                    for s in sets {
                        reports.push(s.verify_directory(&dir_c, deob)?);
                    }
                    Ok((par2_revealed, reports))
                },
            )
            .await;

            verify_secs = t_ver.elapsed().as_secs_f64();
            if let Ok(Ok((par2_revealed, reports))) = verify_res {
                if !par2_revealed.is_empty() {
                    self.telemetry.push_log(
                        "INFO",
                        "par2",
                        format!(
                            "'{}': identified {} obfuscated PAR2 file(s) by magic bytes",
                            job_snap.name,
                            par2_revealed.len()
                        ),
                    );
                    for (old, new) in par2_revealed {
                        self.push_stage_log(rt, "deobfuscate", format!("PAR2 magic {old} -> {new}"), None);
                    }
                }
                for rep in reports {
                    if !rep.renames_applied.is_empty() {
                        self.telemetry.push_log(
                            "INFO",
                            "par2",
                            format!(
                                "'{}': deobfuscated {} file(s) via PAR2 signatures",
                                job_snap.name,
                                rep.renames_applied.len()
                            ),
                        );
                    }
                    for (old, new) in &rep.renames_applied {
                        self.push_stage_log(rt, "deobfuscate", format!("Renamed {old} -> {new}"), None);
                    }
                    if rep.repair_needed {
                        par2_blocks_missing += rep.needed_blocks;
                        // Smart PAR2 Hold: if not enough blocks locally and held blocks exist, unhold exact count and resume download!
                        if !rep.repairable {
                            let deficit = rep.needed_blocks.saturating_sub(rep.available_recovery_blocks);
                            if let Ok((released_cnt, released_bytes)) =
                                self.db.unhold_par2_files(&job_snap.id, deficit)
                            {
                                if released_cnt > 0 {
                                    let unhold_msg = format!(
                                        "Unholding {released_cnt} PAR2 recovery file(s) ({:.1} MiB) for {deficit} needed block(s)",
                                        released_bytes as f64 / (1024.0 * 1024.0)
                                    );
                                    self.telemetry.push_log(
                                        "INFO",
                                        "par2",
                                        format!("'{}': {unhold_msg}", job_snap.name),
                                    );
                                    self.push_stage_log(rt, "par2_hold", unhold_msg, None);
                                    if let Ok(fresh_files) = self.db.list_job_files(&job_snap.id) {
                                        for f in fresh_files {
                                            rt.files.insert(f.id, f);
                                        }
                                    }
                                    if let Ok(new_segs) = self.db.list_pending_segments(&job_snap.id) {
                                        let now = Utc::now().timestamp();
                                        let mut pq = rt.pending.lock();
                                        for seg in new_segs {
                                            if let Some(f) = rt.files.get(&seg.file_id) {
                                                let age = ((now - f.posted_at).max(0) as f32) / 86400.0;
                                                pq.push_back(PendingSegment {
                                                    seg,
                                                    filename: f.filename.clone(),
                                                    fallback_offset: 0,
                                                    age_days: age,
                                                    tried_servers: HashSet::new(),
                                                    retries: 0,
                                                });
                                            }
                                        }
                                    }
                                    {
                                        let mut jg = rt.job.lock();
                                        jg.par2_held_bytes =
                                            jg.par2_held_bytes.saturating_sub(released_bytes);
                                        jg.status = JobStatus::Downloading;
                                        jg.stage_message = Some(format!(
                                            "Downloading {released_cnt} PAR2 recovery file(s)"
                                        ));
                                        *rt.download_start.lock() = Some(Instant::now());
                                        let _ = self.db.update_job(&jg);
                                        self.telemetry.broadcast(WsEvent::JobUpdated(
                                            self.to_job_view(jg.clone()),
                                        ));
                                    }
                                    rt.par2_unhold_attempted.store(true, Ordering::Relaxed);
                                    return PostProcOutcome::ResumeForPar2;
                                }
                            }
                            return PostProcOutcome::Failed(format!(
                                "PAR2 repair impossible: need {} blocks, only {} available",
                                rep.needed_blocks, rep.available_recovery_blocks
                            ));
                        }

                        // Stage 2: External PAR2 Repair
                        self.set_job_stage(
                            rt,
                            JobStatus::Repairing,
                            &format!("Repairing {} damaged/missing block(s)", rep.needed_blocks),
                            0.0,
                        );
                        self.emit_webhook(
                            WebhookEvent::RepairStarted,
                            "PAR2 Repair Started",
                            format!("Repairing **{}** ({} blocks)", job_snap.name, rep.needed_blocks),
                            json!({ "name": job_snap.name, "needed_blocks": rep.needed_blocks }),
                        );
                        let t_rep = Instant::now();
                        let Some(idx_file) = rep.index_file else {
                            return PostProcOutcome::Failed("PAR2 index file missing for repair".into());
                        };
                        let rt_c = Arc::clone(rt);
                        let rep_res =
                            postproc::run_par2_repair(&cfg.tools, &idx_file, &inc_dir, |pct, msg| {
                                let mut jg = rt_c.job.lock();
                                jg.stage_progress = pct;
                                jg.stage_message = Some(msg);
                            })
                            .await;
                        repair_secs += t_rep.elapsed().as_secs_f64();
                        match rep_res {
                            Ok(_) => {
                                par2_repaired = true;
                                par2_blocks_repaired += rep.needed_blocks;
                                self.telemetry.push_log(
                                    "INFO",
                                    "par2",
                                    format!(
                                        "'{}': repaired {} block(s) in {:.1}s",
                                        job_snap.name, rep.needed_blocks, repair_secs
                                    ),
                                );
                                self.push_stage_log(
                                    rt,
                                    "repair",
                                    format!("Repaired {} block(s)", rep.needed_blocks),
                                    Some(repair_secs),
                                );
                            }
                            Err(e) => {
                                return PostProcOutcome::Failed(format!("PAR2 repair failed: {e}"));
                            }
                        }
                    } else {
                        self.push_stage_log(
                            rt,
                            "verify",
                            format!(
                                "All {}/{} files verified intact (saved {:.1} MiB held PAR2)",
                                rep.intact_files,
                                rep.total_files,
                                job_snap.par2_held_bytes as f64 / (1024.0 * 1024.0)
                            ),
                            Some(verify_secs),
                        );
                    }
                }
            }
            // SFV-based CRC32 deobfuscation (handles PAR2-less `-xpost` releases carrying an extensionless `.sfv`)
            if cfg.engine.deobfuscate_filenames {
                let dir_sfv = inc_dir.clone();
                if let Ok(sfv_renames) =
                    tokio::task::spawn_blocking(move || sfv::deobfuscate_from_sfv(&dir_sfv)).await
                {
                    if !sfv_renames.is_empty() {
                        self.telemetry.push_log(
                            "INFO",
                            "sfv",
                            format!(
                                "'{}': deobfuscated {} file(s) via SFV CRC32",
                                job_snap.name,
                                sfv_renames.len()
                            ),
                        );
                        for (old, new) in sfv_renames {
                            self.push_stage_log(
                                rt,
                                "deobfuscate",
                                format!("SFV CRC32 {old} -> {new}"),
                                None,
                            );
                        }
                    }
                }
            }
            // Parallel SFV hardware CRC32 verification (for releases shipping .sfv alongside or without .par2)
            if cfg.engine.sfv_verify {
                let dir_sfv = inc_dir.clone();
                if let Ok(sfv_reports) =
                    tokio::task::spawn_blocking(move || sfv::verify_sfv_in_directory(&dir_sfv))
                        .await
                {
                    for srep in sfv_reports {
                        self.push_stage_log(
                            rt,
                            "sfv",
                            format!(
                                "{}: {}/{} intact ({} corrupt, {} missing)",
                                srep.sfv_file, srep.intact, srep.total, srep.failed, srep.missing
                            ),
                            None,
                        );
                    }
                }
            }
        }

        // Stage 3: Finalize Direct-Unpack, join .001 splits, & recursively extract nested archives
        let (du_extracted, du_dir, du_all_done) = self.direct_unpack.finalize_job(&job_snap.id).await;
        if job_snap.pp_option >= 2 {
            let t_unp = Instant::now();
            if let Some(ref d_path) = du_dir {
                if d_path.exists() {
                    direct_unpacked = true;
                    let _ = postproc::move_directory_contents(d_path, &inc_dir);
                    if du_all_done {
                        self.push_stage_log(
                            rt,
                            "direct_unpack",
                            "All outer archives already extracted during download via Direct-Unpack"
                                .to_string(),
                            Some(0.0),
                        );
                        self.emit_webhook(
                            WebhookEvent::DirectUnpackDone,
                            "Direct-Unpack Finished",
                            format!("**{}** unpacked in parallel during download", job_snap.name),
                            json!({ "name": job_snap.name }),
                        );
                    }
                }
            }

            // Join generic `.001/.002` binary split files prior to extraction (in case a RAR/MKV was split)
            if cfg.engine.join_split_files {
                let d = inc_dir.clone();
                let del_parts = job_snap.pp_option >= 3;
                if let Ok(Ok(joined)) =
                    tokio::task::spawn_blocking(move || postproc::join_split_files(&d, del_parts))
                        .await
                {
                    for name in joined {
                        self.push_stage_log(rt, "join", format!("Joined split file -> {name}"), None);
                    }
                }
            }

            // Magic-byte archive/media fallback for PAR2-less obfuscated `-xpost` releases
            if cfg.engine.deobfuscate_filenames {
                let d = inc_dir.clone();
                let jname = job_snap.name.clone();
                if let Ok(revealed) = tokio::task::spawn_blocking(move || {
                    postproc::reveal_obfuscated_archives_and_media(&d, &jname, false)
                })
                .await
                {
                    if !revealed.is_empty() {
                        self.telemetry.push_log(
                            "INFO",
                            "unpack",
                            format!(
                                "'{}': identified {} obfuscated file(s) via magic bytes",
                                job_snap.name,
                                revealed.len()
                            ),
                        );
                        for (old, new) in revealed {
                            self.push_stage_log(
                                rt,
                                "deobfuscate",
                                format!("Magic sniff {old} -> {new}"),
                                None,
                            );
                        }
                    }
                }
            }

            let passwords = postproc::collect_passwords(job_snap.password.as_deref(), &cfg.engine);
            let max_depth = cfg.engine.recursive_unpack_max_depth.clamp(1, 8);
            let mut processed_archives: HashSet<PathBuf> = du_extracted
                .iter()
                .map(|name| inc_dir.join(name))
                .collect();
            let mut total_extracted_sets = 0usize;

            for pass in 0..max_depth {
                let entrypoints: Vec<PathBuf> =
                    postproc::find_archive_entrypoints_recursive(&inc_dir, true)
                        .into_iter()
                        .filter(|p| !processed_archives.contains(p))
                        .collect();

                if entrypoints.is_empty() {
                    break;
                }
                let total_ep = entrypoints.len();
                for (i, ep) in entrypoints.iter().enumerate() {
                    processed_archives.insert(ep.clone());
                    let label = ep
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("archive")
                        .to_string();
                    let pass_note = if pass > 0 {
                        format!(" [nested pass {}]", pass + 1)
                    } else {
                        String::new()
                    };
                    self.set_job_stage(
                        rt,
                        JobStatus::Extracting,
                        &format!("Extracting {label} ({}/{total_ep}){pass_note}", i + 1),
                        (i as f32 / total_ep as f32) * 100.0,
                    );
                    let rt_c = Arc::clone(rt);
                    let target_parent = ep.parent().unwrap_or(&inc_dir).to_path_buf();
                    let extract_dir = inc_dir.join(format!("_unpack_tmp_{pass}_{i}"));
                    if let Err(e) = postproc::extract_archive(
                        &cfg.tools,
                        ep,
                        &extract_dir,
                        &passwords,
                        |pct, _| {
                            let mut jg = rt_c.job.lock();
                            jg.stage_progress =
                                ((i as f32 + pct / 100.0) / total_ep as f32) * 100.0;
                        },
                    )
                    .await
                    {
                        let _ = std::fs::remove_dir_all(&extract_dir);
                        return PostProcOutcome::Failed(format!("Extraction failed ({label}): {e}"));
                    }
                    let _ = postproc::move_directory_contents(&extract_dir, &target_parent);
                    total_extracted_sets += 1;
                }

                // Clean extracted volume files immediately after each pass if pp >= 3 (exposes nested archives cleanly)
                if job_snap.pp_option >= 3 {
                    // Remove only archive volumes matching already-processed sets when nested pass may have created new ones
                    for ep in &entrypoints {
                        let _ = std::fs::remove_file(ep);
                    }
                }
            }

            if total_extracted_sets > 0 {
                self.push_stage_log(
                    rt,
                    "unpack",
                    format!("Extracted {total_extracted_sets} archive set(s)"),
                    Some(t_unp.elapsed().as_secs_f64()),
                );
            }

            // Second-pass split join in case extracted archive revealed `.001/.002` files
            if cfg.engine.join_split_files {
                let d = inc_dir.clone();
                let del_parts = job_snap.pp_option >= 3;
                if let Ok(Ok(joined)) =
                    tokio::task::spawn_blocking(move || postproc::join_split_files(&d, del_parts))
                        .await
                {
                    for name in joined {
                        self.push_stage_log(rt, "join", format!("Joined extracted split -> {name}"), None);
                    }
                }
            }

            unpack_secs = t_unp.elapsed().as_secs_f64();

            // Delete remaining archive source volumes & junk files when pp_option >= 3
            if job_snap.pp_option >= 3 {
                if total_extracted_sets > 0 || direct_unpacked {
                    postproc::cleanup_archive_volumes_recursive(&inc_dir, true);
                }
                postproc::cleanup_artifacts(&inc_dir, &cfg.engine);
            }
        }

        // Unwanted extension guard (SABnzbd-style safety filter)
        if cfg.engine.unwanted_extension_action != UnwantedExtensionAction::Ignore {
            let hits = postproc::find_unwanted_files(&inc_dir, &cfg.engine.unwanted_extensions);
            if !hits.is_empty() {
                let names: Vec<String> = hits
                    .iter()
                    .take(5)
                    .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()))
                    .collect();
                match cfg.engine.unwanted_extension_action {
                    UnwantedExtensionAction::DeleteFiles => {
                        for p in &hits {
                            let _ = std::fs::remove_file(p);
                        }
                        self.push_stage_log(
                            rt,
                            "safety",
                            format!("Deleted {} unwanted file(s): {}", hits.len(), names.join(", ")),
                            None,
                        );
                    }
                    UnwantedExtensionAction::Fail => {
                        return PostProcOutcome::Failed(format!(
                            "Blocked unwanted extension(s): {}",
                            names.join(", ")
                        ));
                    }
                    UnwantedExtensionAction::Pause => {
                        let msg = format!(
                            "Paused due to unwanted file(s): {}",
                            names.join(", ")
                        );
                        self.telemetry.push_log("WARN", "safety", msg.clone());
                        let mut jg = rt.job.lock();
                        jg.status = JobStatus::Paused;
                        jg.stage_message = Some(msg);
                        let _ = self.db.update_job(&jg);
                        self.telemetry
                            .broadcast(WsEvent::JobUpdated(self.to_job_view(jg.clone())));
                        return PostProcOutcome::Cancelled;
                    }
                    UnwantedExtensionAction::Ignore => {}
                }
            }
        }

        // Flatten redundant single nested directory & heuristically deobfuscate primary media filename
        if cfg.engine.flatten_single_subdir {
            postproc::flatten_single_subdir(&inc_dir);
        }
        if cfg.engine.deobfuscate_filenames {
            // Re-run magic-byte sniffing in case an archive extracted an extensionless media file
            for (old, new) in
                postproc::reveal_obfuscated_archives_and_media(&inc_dir, &job_snap.name, true)
            {
                self.push_stage_log(
                    rt,
                    "deobfuscate",
                    format!("Magic sniff extracted {old} -> {new}"),
                    None,
                );
            }
            for (old, new) in postproc::deobfuscate_final_media_files(&inc_dir, &job_snap.name) {
                self.push_stage_log(
                    rt,
                    "deobfuscate",
                    format!("Renamed obfuscated media {old} -> {new}"),
                    None,
                );
            }
        }

        // Output eligibility guard: fail cleanly rather than handing empty/junk/unextracted folders
        // to Sonarr/Radarr where they get stuck as "No files found are eligible for import".
        if let Err(reason) =
            postproc::validate_postproc_output(&inc_dir, &job_snap.category, job_snap.pp_option)
        {
            return PostProcOutcome::Failed(reason);
        }

        // Stage 4: Optional Media Sorter template rename/move OR streaming cross-drive move.
        // Release the CPU-heavy PAR2/unpack worker permit BEFORE acquiring a separate I/O move permit
        // so the next completed episode can verify & unpack on SSD/NVMe while a large movie copies to HDD.
        drop(postproc_permit.take());
        let Ok(_move_permit) = Arc::clone(&self.move_sem).acquire_owned().await else {
            return PostProcOutcome::Cancelled;
        };
        self.set_job_stage(rt, JobStatus::Moving, "Moving to destination folder", 0.0);
        let base_dest = if let Some(ref ov) = job_snap.output_dir_override {
            PathBuf::from(ov)
        } else {
            cfg.resolve_category_dir(&job_snap.category)
        };
        let sorters_cfg = cfg.sorters.clone();
        let inc_for_sort = inc_dir.clone();
        let base_for_sort = base_dest.clone();
        let name_for_sort = job_snap.name.clone();
        let cat_for_sort = job_snap.category.clone();
        let sorted_res = tokio::task::spawn_blocking(move || {
            sorter::apply_sorters_to_directory(
                &sorters_cfg,
                &inc_for_sort,
                &base_for_sort,
                &name_for_sort,
                &cat_for_sort,
            )
        })
        .await
        .ok()
        .flatten();

        let final_dir = if let Some((sorter_name, moved_pairs)) = sorted_res {
            for (old_f, new_rel) in &moved_pairs {
                self.push_stage_log(
                    rt,
                    "sorter",
                    format!("[{sorter_name}] {old_f} -> {new_rel}"),
                    None,
                );
            }
            let inc_rm = inc_dir.clone();
            let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(&inc_rm)).await;
            // Point final_path at the sorted first file's parent directory (or base_dest)
            moved_pairs
                .first()
                .and_then(|(_, rel)| base_dest.join(rel).parent().map(|p| p.to_path_buf()))
                .unwrap_or(base_dest)
        } else {
            let target = if cfg.engine.create_job_folder {
                unique_dest_dir(&base_dest, &job_snap.name)
            } else {
                base_dest
            };
            let src_mv = inc_dir.clone();
            let dst_mv = target.clone();
            let rt_mv = Arc::clone(rt);
            let mgr_mv = Arc::clone(self);
            let move_res = tokio::task::spawn_blocking(move || {
                let mut last_bcast = Instant::now() - Duration::from_secs(1);
                postproc::move_directory_contents_with_progress(
                    &src_mv,
                    &dst_mv,
                    |copied, total, bps| {
                        let pct = if total > 0 {
                            ((copied as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
                        } else {
                            100.0
                        };
                        let mb_s = bps as f64 / (1024.0 * 1024.0);
                        let msg = if total >= 1024 * 1024 * 1024 {
                            format!(
                                "Moving across drives ({pct:.0}% · {:.2}/{:.2} GiB · {mb_s:.0} MB/s)",
                                copied as f64 / (1024.0 * 1024.0 * 1024.0),
                                total as f64 / (1024.0 * 1024.0 * 1024.0),
                            )
                        } else {
                            format!(
                                "Moving across drives ({pct:.0}% · {:.0}/{:.0} MiB · {mb_s:.0} MB/s)",
                                copied as f64 / (1024.0 * 1024.0),
                                total as f64 / (1024.0 * 1024.0),
                            )
                        };
                        let snap = {
                            let mut jg = rt_mv.job.lock();
                            jg.stage_progress = pct;
                            jg.stage_message = Some(msg);
                            if last_bcast.elapsed() >= Duration::from_millis(500) {
                                last_bcast = Instant::now();
                                Some(jg.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(s) = snap {
                            mgr_mv
                                .telemetry
                                .broadcast(WsEvent::JobUpdated(mgr_mv.to_job_view(s)));
                        }
                    },
                )
            })
            .await;

            match move_res {
                Ok(Ok(stats)) => {
                    if stats.cross_device && stats.copied_bytes > 0 {
                        let mb_s = if stats.elapsed_secs > 0.001 {
                            (stats.copied_bytes as f64 / stats.elapsed_secs) / (1024.0 * 1024.0)
                        } else {
                            0.0
                        };
                        self.push_stage_log(
                            rt,
                            "move",
                            format!(
                                "Moved {:.2} GiB across drives in {:.1}s ({mb_s:.0} MB/s)",
                                stats.copied_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                                stats.elapsed_secs
                            ),
                            Some(stats.elapsed_secs),
                        );
                    }
                }
                Ok(Err(e)) => {
                    return PostProcOutcome::Failed(format!(
                        "Failed moving output to {}: {e}",
                        target.display()
                    ));
                }
                Err(e) => {
                    return PostProcOutcome::Failed(format!("Move worker panicked: {e}"));
                }
            }
            target
        };
        let chmod_dir = final_dir.clone();
        let fmode = cfg.engine.posix_file_mode.clone();
        let dmode = cfg.engine.posix_dir_mode.clone();
        let _ = tokio::task::spawn_blocking(move || {
            postproc::apply_posix_permissions(&chmod_dir, fmode.as_deref(), dmode.as_deref());
        })
        .await;

        // Stage 5: Optional custom post-processing script
        if let Some(ref script_name) = job_snap.script {
            if !script_name.trim().is_empty() {
                self.set_job_stage(
                    rt,
                    JobStatus::RunningScript,
                    &format!("Running script {script_name}"),
                    25.0,
                );
                let t_sc = Instant::now();
                match postproc::run_postproc_script(
                    &cfg.paths.scripts_dir,
                    script_name,
                    &job_snap,
                    &final_dir,
                    0,
                )
                .await
                {
                    Ok((code, out)) => {
                        script_secs = t_sc.elapsed().as_secs_f64();
                        script_exit_code = Some(code);
                        script_log = Some(out);
                        self.push_stage_log(
                            rt,
                            "script",
                            format!("Script '{script_name}' exited with code {code}"),
                            Some(script_secs),
                        );
                    }
                    Err(e) => {
                        script_secs = t_sc.elapsed().as_secs_f64();
                        script_exit_code = Some(-1);
                        script_log = Some(e.to_string());
                        self.push_stage_log(
                            rt,
                            "script",
                            format!("Script '{script_name}' error: {e}"),
                            Some(script_secs),
                        );
                    }
                }
            }
        }

        let dl_secs = (*rt.download_elapsed_secs.lock()).max(0.01);
        let final_job = rt.job.lock().clone();
        let avg_speed_bps = (final_job.downloaded_bytes as f64 / dl_secs) as u64;
        let backup_path = cfg
            .paths
            .nzb_backup_dir
            .join(format!("{}.nzb", final_job.nzo_id));

        PostProcOutcome::Completed(HistoryRecord {
            id: final_job.id,
            nzo_id: final_job.nzo_id,
            name: final_job.name,
            nzb_filename: final_job.nzb_filename,
            category: final_job.category,
            tags: final_job.tags,
            status: JobStatus::Completed,
            total_bytes: final_job.total_bytes,
            downloaded_bytes: final_job.downloaded_bytes,
            missing_bytes: final_job.missing_bytes,
            download_secs: dl_secs,
            avg_speed_bps,
            verify_secs,
            repair_secs,
            unpack_secs,
            script_secs,
            direct_unpacked,
            par2_repaired,
            par2_blocks_missing,
            par2_blocks_repaired,
            final_path: Some(final_dir.to_string_lossy().into_owned()),
            script: final_job.script,
            script_exit_code,
            script_log,
            error_message: None,
            server_bytes: final_job.server_bytes,
            stage_log: rt.stage_log.lock().clone(),
            created_at: final_job.created_at,
            completed_at: Utc::now(),
            nzb_backup_path: backup_path
                .exists()
                .then(|| backup_path.to_string_lossy().into_owned()),
            archived: false,
        })
    }

    async fn finalize_failed_job(&self, job: &JobRecord, rt: &Arc<ActiveJobRuntime>) {
        self.direct_unpack.remove_job(&job.id);
        for f in rt.files.iter() {
            self.disk.discard_file(*f.key());
        }
        if let Some(started) = rt.download_start.lock().take() {
            *rt.download_elapsed_secs.lock() += started.elapsed().as_secs_f64();
        }
        let cfg = self.config.read().clone();
        let dl_secs = (*rt.download_elapsed_secs.lock()).max(0.01);
        let backup_path = cfg.paths.nzb_backup_dir.join(format!("{}.nzb", job.nzo_id));
        let rec = HistoryRecord {
            id: job.id.clone(),
            nzo_id: job.nzo_id.clone(),
            name: job.name.clone(),
            nzb_filename: job.nzb_filename.clone(),
            category: job.category.clone(),
            tags: job.tags.clone(),
            status: JobStatus::Failed,
            total_bytes: job.total_bytes,
            downloaded_bytes: job.downloaded_bytes,
            missing_bytes: job.missing_bytes,
            download_secs: dl_secs,
            avg_speed_bps: (job.downloaded_bytes as f64 / dl_secs) as u64,
            verify_secs: 0.0,
            repair_secs: 0.0,
            unpack_secs: 0.0,
            script_secs: 0.0,
            direct_unpacked: false,
            par2_repaired: false,
            par2_blocks_missing: 0,
            par2_blocks_repaired: 0,
            final_path: Some(job.incomplete_path.clone()),
            script: job.script.clone(),
            script_exit_code: None,
            script_log: None,
            error_message: job.error_message.clone(),
            server_bytes: job.server_bytes.clone(),
            stage_log: rt.stage_log.lock().clone(),
            created_at: job.created_at,
            completed_at: Utc::now(),
            nzb_backup_path: backup_path
                .exists()
                .then(|| backup_path.to_string_lossy().into_owned()),
            archived: false,
        };
        let _ = self.db.insert_history(&rec, &job.duplicate_key);
        let _ = self.db.delete_job(&job.id);
        self.active_jobs.remove(&job.id);
        self.telemetry
            .broadcast(WsEvent::JobRemoved { id: job.id.clone() });
        self.telemetry.broadcast(WsEvent::HistoryAdded(rec.clone()));
        self.telemetry.push_log(
            "ERROR",
            "postproc",
            format!(
                "Failed '{}': {}",
                job.name,
                job.error_message.as_deref().unwrap_or("unknown error")
            ),
        );
        self.emit_webhook(
            WebhookEvent::JobFailed,
            "Download Failed",
            format!(
                "**{}** failed: {}",
                job.name,
                job.error_message.as_deref().unwrap_or("unknown error")
            ),
            json!({ "nzo_id": job.nzo_id, "name": job.name, "error": job.error_message }),
        );
    }

    fn resolve_header_filename(
        &self,
        rt: &ActiveJobRuntime,
        file_id: i64,
        current_name: &str,
        header_name: Option<&str>,
    ) -> String {
        let Some(hn) = header_name else {
            return rt
                .files
                .get(&file_id)
                .map(|f| f.filename.clone())
                .unwrap_or_else(|| current_name.to_string());
        };
        let clean = nzb::sanitize_filename(hn);
        let is_generic =
            nzb::is_generic_or_counter_filename(current_name) || !current_name.contains('.');
        if !is_generic || clean.is_empty() || clean == current_name {
            return rt
                .files
                .get(&file_id)
                .map(|f| f.filename.clone())
                .unwrap_or_else(|| current_name.to_string());
        }
        // Record valid header filename hint (with extension) so post-processing can also apply it
        // after flush if an earlier parallel segment already opened the file under its original name.
        if clean.contains('.') && !nzb::is_generic_or_counter_filename(&clean) {
            rt.header_names.entry(file_id).or_insert_with(|| clean.clone());
        }
        // Only perform immediate mid-download rename before any segments complete to avoid splitting writes
        let clash = rt
            .files
            .iter()
            .any(|e| *e.key() != file_id && e.value().filename.eq_ignore_ascii_case(&clean));
        if clash {
            return rt
                .files
                .get(&file_id)
                .map(|f| f.filename.clone())
                .unwrap_or_else(|| current_name.to_string());
        }
        if let Some(mut f) = rt.files.get_mut(&file_id) {
            let can_upgrade = (nzb::is_generic_or_counter_filename(&f.filename)
                || !f.filename.contains('.'))
                && f.completed_segments == 0
                && clean.contains('.');
            if can_upgrade {
                f.filename = clean.clone();
                let (kind, blocks) = nzb::classify_filename(&clean);
                f.kind = kind;
                f.par2_blocks = blocks;
                let _ = self.db.update_file_filename(file_id, &clean);
            }
            return f.filename.clone();
        }
        current_name.to_string()
    }

    /// Samples up to `check_sample_segments` evenly distributed articles using lightweight NNTP `STAT`
    /// before downloading multi-GB jobs; fails fast if missing ratio exceeds PAR2 margin.
    async fn run_stat_precheck(&self, rt: &ActiveJobRuntime) -> std::result::Result<(), String> {
        let (sample_count, strategy) = {
            let e = &self.config.read().engine;
            (e.check_sample_segments.clamp(3, 50), e.routing_strategy)
        };
        let samples: Vec<(String, f32)> = {
            let pq = rt.pending.lock();
            let total = pq.len();
            if total < 4 {
                return Ok(());
            }
            let take = sample_count.min(total);
            let step = (total / take).max(1);
            pq.iter()
                .step_by(step)
                .take(take)
                .map(|p| (p.seg.message_id.clone(), p.age_days))
                .collect()
        };
        let total = samples.len();
        if total == 0 {
            return Ok(());
        }
        let mut missing = 0usize;
        let mut checked = 0usize;
        for (msg_id, age) in samples {
            // Skip pre-check penalty if any eligible server is temporarily paused by circuit breaker
            if self.router.next_circuit_retry(age, &HashSet::new()).is_some() {
                continue;
            }
            let servers = self.router.rank_servers(age, &HashSet::new(), strategy);
            if servers.is_empty() {
                continue;
            }
            let mut found = false;
            let mut had_transport_error = false;
            for srv in servers {
                match self.pool.acquire(&srv).await {
                    Ok(mut conn) => match conn.conn_mut().stat(&msg_id).await {
                        Ok(true) => {
                            found = true;
                            break;
                        }
                        Ok(false) => continue,
                        Err(_) => {
                            conn.discard();
                            had_transport_error = true;
                            continue;
                        }
                    },
                    Err(_) => {
                        had_transport_error = true;
                        continue;
                    }
                }
            }
            if found {
                checked += 1;
            } else if !had_transport_error {
                checked += 1;
                missing += 1;
            }
        }
        if checked < 3 {
            return Ok(());
        }
        let miss_ratio = missing as f64 / checked as f64;
        // Allow up to max(20%, PAR2 ratio + 10%)
        let (total_bytes, par2_bytes) = {
            let jg = rt.job.lock();
            let p2: u64 = rt
                .files
                .iter()
                .filter(|f| f.value().kind == FileKind::Par2Volume)
                .map(|f| f.value().total_bytes)
                .sum();
            (jg.total_bytes.max(1), p2)
        };
        let par2_ratio = par2_bytes as f64 / total_bytes as f64;
        let threshold = (par2_ratio + 0.12).max(0.25);
        if miss_ratio > threshold {
            return Err(format!(
                "Pre-check failed: {missing}/{checked} sampled articles missing ({:.0}% > {:.0}% threshold)",
                miss_ratio * 100.0,
                threshold * 100.0
            ));
        }
        Ok(())
    }

    fn set_job_stage(&self, rt: &Arc<ActiveJobRuntime>, status: JobStatus, msg: &str, pct: f32) {
        let snap = {
            let mut jg = rt.job.lock();
            jg.status = status;
            jg.stage_message = Some(msg.to_string());
            jg.stage_progress = pct;
            let _ = self.db.update_job(&jg);
            jg.clone()
        };
        self.telemetry
            .broadcast(WsEvent::JobUpdated(self.to_job_view(snap)));
    }

    fn push_stage_log(
        &self,
        rt: &Arc<ActiveJobRuntime>,
        stage: &str,
        message: String,
        duration_secs: Option<f64>,
    ) {
        rt.stage_log.lock().push(StageLogEntry {
            stage: stage.to_string(),
            message,
            duration_secs,
            timestamp: Utc::now(),
        });
    }
}

enum PostProcOutcome {
    ResumeForPar2,
    Completed(HistoryRecord),
    Failed(String),
    Cancelled,
}

fn unique_dest_dir(base: &Path, name: &str) -> PathBuf {
    let candidate = base.join(name);
    if !candidate.exists() {
        return candidate;
    }
    for i in 1..1000 {
        let next = base.join(format!("{name}.{i}"));
        if !next.exists() {
            return next;
        }
    }
    base.join(format!("{name}_{}", Utc::now().timestamp()))
}

fn evaluate_early_abort(
    total_bytes: u64,
    completed_segments: u32,
    missing_segments: u32,
    missing_bytes: u64,
    par2_recovery_bytes: u64,
    looks_obfuscated: bool,
) -> Option<String> {
    const MIN_MARGIN_BYTES: u64 = 4 * 1024 * 1024;
    const MAX_OBFUSCATED_ALLOWANCE: u64 = 250 * 1024 * 1024;

    if completed_segments == 0 && missing_segments >= 15 {
        return Some(format!(
            "Aborted early: all first {missing_segments} segments missing on server ({:.1} MiB)",
            missing_bytes as f64 / (1024.0 * 1024.0)
        ));
    }

    // For obfuscated posts using a synthetic recovery allowance (no explicit PAR2 sizes yet),
    // abort early if a large share of fetched segments are missing (partial DMCA / takedown).
    let attempted = completed_segments.saturating_add(missing_segments);
    if par2_recovery_bytes == 0
        && missing_segments >= 15
        && missing_bytes > MIN_MARGIN_BYTES
        && attempted > 0
    {
        let miss_ratio = missing_segments as f64 / attempted as f64;
        if miss_ratio >= 0.40 {
            return Some(format!(
                "Aborted early: {:.0}% of fetched segments missing ({:.1} MiB; likely incomplete/DMCA)",
                miss_ratio * 100.0,
                missing_bytes as f64 / (1024.0 * 1024.0)
            ));
        }
    }

    let allowed_missing = if par2_recovery_bytes == 0 && looks_obfuscated {
        (total_bytes / 10).clamp(MIN_MARGIN_BYTES, MAX_OBFUSCATED_ALLOWANCE)
    } else {
        par2_recovery_bytes.saturating_add(MIN_MARGIN_BYTES)
    };

    if missing_segments >= 10 && missing_bytes > allowed_missing {
        return Some(format!(
            "Aborted early: missing {:.1} MiB exceeds available PAR2 recovery blocks",
            missing_bytes as f64 / (1024.0 * 1024.0)
        ));
    }

    None
}

fn compute_season_order_ids(jobs: &[JobRecord], descending: bool) -> Vec<String> {
    let mut out = Vec::with_capacity(jobs.len());
    let mut start = 0;
    while start < jobs.len() {
        let prio = jobs[start].priority;
        let mut end = start + 1;
        while end < jobs.len() && jobs[end].priority == prio {
            end += 1;
        }
        let slice = &jobs[start..end];
        let order = sorter::sort_indices_by_season_order(
            slice.len(),
            |i| {
                let j = &slice[i];
                sorter::extract_job_episode_key(&j.name, &j.original_name, &j.nzb_filename)
            },
            descending,
        );
        for idx in order {
            out.push(slice[idx].id.clone());
        }
        start = end;
    }
    out
}

fn parse_content_disposition_filename(header: &str) -> Option<String> {
    for part in header.split(';') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("filename=") {
            let clean = rest.trim_matches('"').trim();
            if !clean.is_empty() {
                return Some(clean.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_abort_handles_dmca_vs_healthy_obfuscated_and_large_par2() {
        let gib = 1024 * 1024 * 1024u64;
        let mib = 1024 * 1024u64;

        // 1. 100%-dead post aborts fast at 15 misses even when obfuscated
        assert!(evaluate_early_abort(2 * gib, 0, 15, 10 * mib, 0, true).is_some());

        // 2. Partial DMCA obfuscated post (4 OK, 15 missing = 79% miss) aborts fast
        let dmca = evaluate_early_abort(2 * gib, 4, 15, 10 * mib, 0, true).unwrap();
        assert!(dmca.contains("DMCA"));

        // 3. Healthy obfuscated post (500 OK, 10 missing = 2%, 6 MiB on 2.5 GiB) keeps going
        assert!(evaluate_early_abort(2560 * mib, 500, 10, 6 * mib, 0, true).is_none());

        // 4. Multi-MB `.par2` recovery bytes cover 50 MiB missing without aborting, fail at 60 MiB
        assert!(evaluate_early_abort(2 * gib, 2000, 70, 50 * mib, 50 * mib, false).is_none());
        assert!(evaluate_early_abort(2 * gib, 2000, 85, 60 * mib, 50 * mib, false).is_some());

        // 5. Explicit PAR2 (50 MiB) is NOT falsely aborted by an early burst of missing segments (10 OK, 15 missing = 10 MiB)
        assert!(evaluate_early_abort(2 * gib, 10, 15, 10 * mib, 50 * mib, false).is_none());
    }

    #[tokio::test]
    async fn season_order_auto_sorts_respects_priority_and_preempts_later_episode() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        let mut cfg = AppConfig::default();
        cfg.paths.data_dir = tmp.path().join("data");
        cfg.paths.incomplete_dir = tmp.path().join("inc");
        cfg.paths.complete_dir = tmp.path().join("cmp");
        cfg.paths.nzb_backup_dir = tmp.path().join("bak");
        cfg.paths.scripts_dir = tmp.path().join("scripts");
        cfg.paths.watched_dir = tmp.path().join("watch");
        cfg.engine.prioritize_episodes_by_season_order = true;
        cfg.engine.duplicate_detection = false;
        cfg.save(&cfg_path).unwrap();

        let mgr = DownloadManager::new(cfg_path, cfg).unwrap();

        let make_nzb = |title: &str| {
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
                <nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
                  <head><meta type="title">{title}</meta></head>
                  <file poster="p@test" date="1760000000" subject='"{title}.mkv" yEnc (1/2)'>
                    <groups><group>alt.test</group></groups>
                    <segments>
                      <segment bytes="1024" number="1">{title}-1@test</segment>
                      <segment bytes="1024" number="2">{title}-2@test</segment>
                    </segments>
                  </file>
                </nzb>"#
            )
        };

        let add = |title: &str, prio: Option<i32>, paused: Option<bool>| {
            let m = Arc::clone(&mgr);
            let xml = make_nzb(title);
            let fname = format!("{title}.nzb");
            async move {
                m.add_nzb_bytes(
                    xml.as_bytes(),
                    &fname,
                    AddNzbOptions {
                        priority: prio,
                        paused,
                        category: Some("tv".into()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap()
            }
        };

        // Queue a paused high-priority movie (must remain #1 and must not interfere with preemption),
        // then out-of-order episodes across 2 shows
        add("Dune.Part.Two.2024.2160p", Some(1), Some(true)).await;
        add("Charmed.S02E05.1080p", Some(0), None).await;
        add("Severance.S01E03.1080p", Some(0), None).await;
        let ep10 = add("Charmed.S01E10.1080p", Some(0), None).await;

        // Simulate Charmed S01E10 actively downloading (loaded in active_jobs with pending segments)
        let rt_ep10 = mgr.ensure_job_loaded(&ep10).unwrap();
        {
            let mut jg = rt_ep10.job.lock();
            jg.status = JobStatus::Downloading;
            *rt_ep10.download_start.lock() = Some(Instant::now());
            mgr.db.update_job(&jg).unwrap();
        }

        // Now Sonarr delivers Charmed S01E01 — it must jump ahead of S01E10 and preempt it cleanly!
        add("Charmed.S01E01.1080p", Some(0), None).await;
        add("Severance.S01E01.1080p", Some(0), None).await;

        let views = mgr.list_queue_views().unwrap();
        let names: Vec<&str> = views.iter().map(|v| v.job.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Dune.Part.Two.2024.2160p",
                "Charmed.S01E01.1080p",
                "Charmed.S01E10.1080p",
                "Charmed.S02E05.1080p",
                "Severance.S01E01.1080p",
                "Severance.S01E03.1080p",
            ]
        );

        // Charmed S01E10 must have been cleanly yielded back to Queued with updated in-memory queue_order
        let ep10_view = views
            .iter()
            .find(|v| v.job.id == ep10.id)
            .expect("S01E10 still in queue");
        assert_eq!(ep10_view.job.status, JobStatus::Queued);
        assert_eq!(rt_ep10.job.lock().queue_order, 3);
    }
}
