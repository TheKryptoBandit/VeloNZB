use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Downloading,
    Paused,
    Verifying,
    Repairing,
    Extracting,
    Moving,
    RunningScript,
    Completed,
    Failed,
    Deleted,
}

impl JobStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Verifying => "verifying",
            Self::Repairing => "repairing",
            Self::Extracting => "extracting",
            Self::Moving => "moving",
            Self::RunningScript => "running_script",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Deleted => "deleted",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "queued" => Self::Queued,
            "downloading" => Self::Downloading,
            "paused" => Self::Paused,
            "verifying" => Self::Verifying,
            "repairing" => Self::Repairing,
            "extracting" => Self::Extracting,
            "moving" => Self::Moving,
            "running_script" => Self::RunningScript,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "deleted" => Self::Deleted,
            _ => Self::Queued,
        }
    }

    pub fn as_sab_status(&self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Downloading => "Downloading",
            Self::Paused => "Paused",
            Self::Verifying => "Verifying",
            Self::Repairing => "Repairing",
            Self::Extracting => "Extracting",
            Self::Moving => "Moving",
            Self::RunningScript => "Running",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Deleted => "Deleted",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Deleted)
    }

    pub fn is_postproc(&self) -> bool {
        matches!(
            self,
            Self::Verifying | Self::Repairing | Self::Extracting | Self::Moving | Self::RunningScript
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Data,
    Archive,
    Par2Index,
    Par2Volume,
    Nfo,
    Sample,
    Other,
}

impl FileKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Data => "data",
            Self::Archive => "archive",
            Self::Par2Index => "par2_index",
            Self::Par2Volume => "par2_volume",
            Self::Nfo => "nfo",
            Self::Sample => "sample",
            Self::Other => "other",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "data" => Self::Data,
            "archive" => Self::Archive,
            "par2_index" => Self::Par2Index,
            "par2_volume" => Self::Par2Volume,
            "nfo" => Self::Nfo,
            "sample" => Self::Sample,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentState {
    Pending = 0,
    InFlight = 1,
    Completed = 2,
    Missing = 3,
    Failed = 4,
    Held = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingStrategy {
    SmartScore,
    StrictPriority,
    RoundRobin,
}

impl Default for RoutingStrategy {
    fn default() -> Self {
        Self::SmartScore
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: String,
    pub nzo_id: String,
    pub name: String,
    pub original_name: String,
    pub nzb_filename: String,
    pub category: String,
    pub tags: Vec<String>,
    pub priority: i32,
    pub pp_option: i32,
    pub script: Option<String>,
    pub password: Option<String>,
    pub status: JobStatus,
    pub queue_order: i64,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub par2_held_bytes: u64,
    pub missing_bytes: u64,
    pub total_segments: u32,
    pub completed_segments: u32,
    pub missing_segments: u32,
    pub direct_unpack: bool,
    pub direct_unpack_status: Option<String>,
    pub direct_unpack_progress: f32,
    pub stage_message: Option<String>,
    pub stage_progress: f32,
    pub avg_age_days: f32,
    pub poster: String,
    pub groups: Vec<String>,
    pub source: String,
    pub output_dir_override: Option<String>,
    pub incomplete_path: String,
    pub final_path: Option<String>,
    pub bandwidth_limit_kbps: Option<u64>,
    pub duplicate_key: String,
    pub error_message: Option<String>,
    pub server_bytes: HashMap<String, u64>,
    pub stage_timings_secs: HashMap<String, f64>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobView {
    #[serde(flatten)]
    pub job: JobRecord,
    pub speed_bps: u64,
    pub eta_secs: Option<u64>,
    pub progress_percent: f32,
    pub health_percent: f32,
    pub files_total: usize,
    pub files_completed: usize,
    #[serde(default)]
    pub par2_recovery_bytes: u64,
    #[serde(default)]
    pub show_group: Option<String>,
    #[serde(default)]
    pub show_key: Option<String>,
    #[serde(default)]
    pub episode_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobFileRecord {
    pub id: i64,
    pub job_id: String,
    pub file_index: u32,
    pub filename: String,
    pub subject: String,
    pub poster: String,
    pub posted_at: i64,
    pub kind: FileKind,
    pub par2_blocks: u32,
    pub held: bool,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub total_segments: u32,
    pub completed_segments: u32,
    pub missing_segments: u32,
    pub crc_valid: Option<bool>,
    pub completed: bool,
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentRecord {
    pub id: i64,
    pub job_id: String,
    pub file_id: i64,
    pub number: u32,
    pub message_id: String,
    pub bytes: u64,
    pub state: SegmentState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub id: String,
    pub nzo_id: String,
    pub name: String,
    pub nzb_filename: String,
    pub category: String,
    pub tags: Vec<String>,
    pub status: JobStatus,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub missing_bytes: u64,
    pub download_secs: f64,
    pub avg_speed_bps: u64,
    pub verify_secs: f64,
    pub repair_secs: f64,
    pub unpack_secs: f64,
    pub script_secs: f64,
    pub direct_unpacked: bool,
    pub par2_repaired: bool,
    pub par2_blocks_missing: u32,
    pub par2_blocks_repaired: u32,
    pub final_path: Option<String>,
    pub script: Option<String>,
    pub script_exit_code: Option<i32>,
    pub script_log: Option<String>,
    pub error_message: Option<String>,
    pub server_bytes: HashMap<String, u64>,
    pub stage_log: Vec<StageLogEntry>,
    pub created_at: DateTime<Utc>,
    pub completed_at: DateTime<Utc>,
    pub nzb_backup_path: Option<String>,
    #[serde(default)]
    pub archived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageLogEntry {
    pub stage: String,
    pub message: String,
    pub duration_secs: Option<f64>,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerRuntimeStats {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub priority: u32,
    pub backup: bool,
    pub enabled: bool,
    pub retention_days: u32,
    pub pipeline_depth: usize,
    pub active_connections: usize,
    pub max_connections: usize,
    pub current_bps: u64,
    pub ewma_latency_ms: f64,
    pub bytes_session: u64,
    pub bytes_today: u64,
    pub bytes_month: u64,
    pub quota_gb_monthly: u64,
    pub articles_ok: u64,
    pub articles_missing: u64,
    pub articles_failed: u64,
    pub health_score: f32,
    pub circuit_open: bool,
    pub circuit_retry_in_secs: Option<u64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub timestamp: i64,
    pub speed_bps: u64,
    pub speed_limit_kbps: u64,
    pub speed_limit_percent: u8,
    pub paused: bool,
    pub postproc_paused: bool,
    pub articles_per_sec: f32,
    pub active_connections: usize,
    pub total_connections: usize,
    pub cache_used_bytes: u64,
    pub cache_limit_bytes: u64,
    pub cache_flushes_total: u64,
    pub disk_write_bps: u64,
    pub cpu_percent: f32,
    pub memory_rss_bytes: u64,
    pub memory_total_bytes: u64,
    pub incomplete_free_bytes: u64,
    pub incomplete_total_bytes: u64,
    pub complete_free_bytes: u64,
    pub complete_total_bytes: u64,
    pub queue_count: usize,
    pub queue_remaining_bytes: u64,
    pub active_direct_unpacks: usize,
    pub active_postprocs: usize,
    pub yenc_simd_backend: String,
    pub per_server_bps: HashMap<String, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: u64,
    pub timestamp: DateTime<Utc>,
    pub level: String,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddNzbOptions {
    pub name: Option<String>,
    pub category: Option<String>,
    pub priority: Option<i32>,
    pub pp_option: Option<i32>,
    pub script: Option<String>,
    pub password: Option<String>,
    pub tags: Vec<String>,
    pub direct_unpack: Option<bool>,
    pub source: Option<String>,
    pub paused: Option<bool>,
    pub output_dir_override: Option<String>,
}

impl Default for AddNzbOptions {
    fn default() -> Self {
        Self {
            name: None,
            category: None,
            priority: None,
            pp_option: None,
            script: None,
            password: None,
            tags: Vec::new(),
            direct_unpack: None,
            source: Some("manual".to_string()),
            paused: None,
            output_dir_override: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalToolStatus {
    pub name: String,
    pub available: bool,
    pub path: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YencBenchmarkResult {
    pub backend: String,
    pub payload_mb: f64,
    pub encoded_mb: f64,
    pub duration_ms: f64,
    pub throughput_mb_s: f64,
    pub crc_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerTestResult {
    pub ok: bool,
    pub latency_ms: f64,
    pub greeting: Option<String>,
    pub tls_active: bool,
    pub capabilities: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum WsEvent {
    Telemetry(TelemetrySnapshot),
    QueueSnapshot(Vec<JobView>),
    JobUpdated(JobView),
    JobRemoved { id: String },
    HistoryAdded(HistoryRecord),
    ServersUpdated(Vec<ServerRuntimeStats>),
    Log(LogEntry),
    ConfigUpdated,
    Warning { message: String, timestamp: DateTime<Utc> },
    PasswordRequired {
        job_id: String,
        nzo_id: String,
        job_name: String,
        filename: String,
        format: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerDailyUsage {
    pub day: String,
    pub bytes: u64,
    pub articles_ok: u64,
    pub articles_missing: u64,
    pub articles_failed: u64,
    pub avg_latency_ms: f64,
    pub completion_percent: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerAnalyticsSummary {
    pub server_id: String,
    pub server_name: String,
    pub backup: bool,
    pub enabled: bool,
    pub quota_gb_monthly: u64,
    pub bytes_period: u64,
    pub bytes_month: u64,
    pub avg_bytes_per_day: u64,
    pub projected_month_bytes: u64,
    pub quota_remaining_bytes: Option<u64>,
    pub quota_eta_days: Option<f64>,
    pub completion_percent: f32,
    pub avg_latency_ms: f64,
    pub daily: Vec<ServerDailyUsage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerAnalyticsResponse {
    pub days: u32,
    pub dates: Vec<String>,
    pub servers: Vec<ServerAnalyticsSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NzbInspectFile {
    pub filename: String,
    pub kind: FileKind,
    pub total_bytes: u64,
    pub segments: usize,
    pub par2_blocks: u32,
    pub would_hold: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerRetentionMatch {
    pub server_id: String,
    pub server_name: String,
    pub backup: bool,
    pub retention_days: u32,
    pub covered: bool,
    pub margin_days: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NzbInspectResult {
    pub name: String,
    pub nzb_filename: String,
    pub category: String,
    pub effective_category: String,
    pub detected_password: bool,
    pub is_duplicate: bool,
    pub total_bytes: u64,
    pub data_bytes: u64,
    pub par2_recovery_bytes: u64,
    pub par2_held_bytes: u64,
    pub par2_overhead_percent: f32,
    pub total_files: usize,
    pub total_segments: u32,
    pub avg_age_days: f32,
    pub poster: String,
    pub groups: Vec<String>,
    pub extensions: Vec<String>,
    pub has_par2: bool,
    pub rejected: Option<(String, String)>,
    pub matched_rules: Vec<String>,
    pub rule_tags: Vec<String>,
    pub rule_priority: Option<i32>,
    pub rule_paused: bool,
    pub rule_direct_unpack: Option<bool>,
    pub sorter_preview_path: Option<String>,
    pub retention_matches: Vec<ServerRetentionMatch>,
    pub files: Vec<NzbInspectFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookEvent {
    JobAdded,
    JobCompleted,
    JobFailed,
    JobRejected,
    RepairStarted,
    DirectUnpackDone,
    DiskLow,
    ServerDown,
    QueueEmpty,
    RssMatched,
    Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookProvider {
    Generic,
    Discord,
    Slack,
    Gotify,
    Pushover,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceLiveStatus {
    pub id: String,
    pub name: String,
    pub url: String,
    pub web_url: String,
    pub online: bool,
    pub version: Option<String>,
    pub tab_title: Option<String>,
    pub speed_bps: u64,
    pub paused: bool,
    pub queue_count: usize,
    pub active_connections: usize,
    pub total_connections: usize,
    pub update_available: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceActionResult {
    pub id: String,
    pub name: String,
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetInstanceSummary {
    pub id: String,
    pub is_self: bool,
    pub name: String,
    pub url: String,
    pub web_url: String,
    pub online: bool,
    pub version: Option<String>,
    pub speed_bps: u64,
    pub speed_limit_kbps: u64,
    pub paused: bool,
    pub postproc_paused: bool,
    pub queue_count: usize,
    pub queue_remaining_bytes: u64,
    pub active_connections: usize,
    pub total_connections: usize,
    pub disk_write_bps: u64,
    pub incomplete_free_bytes: u64,
    pub incomplete_total_bytes: u64,
    pub complete_free_bytes: u64,
    pub complete_total_bytes: u64,
    pub update_available: Option<String>,
    pub day_bytes: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetJobItem {
    pub instance_id: String,
    pub instance_name: String,
    pub is_self: bool,
    pub job: JobView,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetHistoryItem {
    pub instance_id: String,
    pub instance_name: String,
    pub is_self: bool,
    pub record: HistoryRecord,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetOverview {
    pub timestamp: i64,
    pub combined_speed_bps: u64,
    pub combined_disk_write_bps: u64,
    pub combined_queue_count: usize,
    pub combined_queue_remaining_bytes: u64,
    pub combined_active_connections: usize,
    pub combined_total_connections: usize,
    pub combined_day_bytes: u64,
    pub online_count: usize,
    pub total_count: usize,
    pub instances: Vec<FleetInstanceSummary>,
    pub jobs: Vec<FleetJobItem>,
    pub recent_history: Vec<FleetHistoryItem>,
}
