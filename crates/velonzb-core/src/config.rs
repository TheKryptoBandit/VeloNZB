use crate::auth;
use crate::error::{Result, VeloError};
use crate::models::{RoutingStrategy, WebhookEvent, WebhookProvider};
use crate::rules::RuleConfig;
use crate::sorter::{default_sorters, SorterConfig};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_TAB_TITLE: &str = "VeloNZB";
pub const MAX_TAB_TITLE_LEN: usize = 64;

/// Sanitizes a custom browser tab title by stripping control characters, trimming whitespace,
/// and enforcing `MAX_TAB_TITLE_LEN`. Returns an empty string when unset/blank.
pub fn sanitize_tab_title(raw: &str) -> String {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        trimmed.chars().take(MAX_TAB_TITLE_LEN).collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub http: HttpConfig,
    pub paths: PathsConfig,
    pub engine: EngineConfig,
    pub tools: ToolsConfig,
    pub updates: UpdateConfig,
    pub servers: Vec<ServerConfig>,
    pub categories: Vec<CategoryConfig>,
    pub rules: Vec<RuleConfig>,
    pub sorters: Vec<SorterConfig>,
    pub rss_feeds: Vec<RssFeedConfig>,
    pub schedules: Vec<ScheduleRuleConfig>,
    pub webhooks: Vec<WebhookConfig>,
    pub watched_folders: Vec<WatchedFolderConfig>,
    pub instances: Vec<SiblingInstanceConfig>,
    pub ui: serde_json::Value,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            http: HttpConfig::default(),
            paths: PathsConfig::default(),
            engine: EngineConfig::default(),
            tools: ToolsConfig::default(),
            updates: UpdateConfig::default(),
            servers: Vec::new(),
            categories: default_categories(),
            rules: default_rules(),
            sorters: default_sorters(),
            rss_feeds: Vec::new(),
            schedules: Vec::new(),
            webhooks: Vec::new(),
            watched_folders: Vec::new(),
            instances: Vec::new(),
            ui: default_ui_preferences(),
        }
    }
}

impl AppConfig {
    pub fn load_or_create(path: &Path) -> Result<Self> {
        let mut cfg = if path.exists() {
            let raw = std::fs::read_to_string(path)
                .map_err(|e| VeloError::Config(format!("failed reading {}: {e}", path.display())))?;
            toml::from_str::<Self>(&raw)
                .map_err(|e| VeloError::Config(format!("invalid TOML in {}: {e}", path.display())))?
        } else {
            Self::default()
        };

        let mut dirty = !path.exists();
        if cfg.http.api_key.trim().is_empty() {
            cfg.http.api_key = generate_api_key();
            dirty = true;
        }
        if cfg.http.nzb_key.trim().is_empty() {
            cfg.http.nzb_key = generate_api_key();
            dirty = true;
        }
        if cfg.http.session_secret.trim().is_empty() {
            cfg.http.session_secret = auth::generate_session_secret();
            dirty = true;
        }
        if cfg.categories.is_empty() {
            cfg.categories = default_categories();
            dirty = true;
        }

        if dirty {
            cfg.save(path)?;
        }
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let content = toml::to_string_pretty(self)
            .map_err(|e| VeloError::Config(format!("failed serializing config: {e}")))?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, content)?;
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn ensure_directories(&self) -> Result<()> {
        for p in [
            &self.paths.data_dir,
            &self.paths.incomplete_dir,
            &self.paths.complete_dir,
            &self.paths.nzb_backup_dir,
            &self.paths.scripts_dir,
            &self.paths.watched_dir,
        ] {
            if !p.as_os_str().is_empty() {
                std::fs::create_dir_all(p)?;
            }
        }
        Ok(())
    }

    pub fn find_category(&self, name: &str) -> Option<&CategoryConfig> {
        self.categories
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn resolve_category_dir(&self, category: &str) -> PathBuf {
        if let Some(cat) = self.find_category(category) {
            if !cat.dir.trim().is_empty() {
                let p = PathBuf::from(&cat.dir);
                return if p.is_absolute() {
                    p
                } else {
                    self.paths.complete_dir.join(p)
                };
            }
        }
        if !category.is_empty() && !category.eq_ignore_ascii_case("default") && category != "*" {
            self.paths.complete_dir.join(sanitize_segment(category))
        } else {
            self.paths.complete_dir.clone()
        }
    }

    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        for s in &mut copy.servers {
            if !s.password.is_empty() {
                s.password = "••••••••".to_string();
            }
        }
        if !copy.http.session_secret.is_empty() {
            copy.http.session_secret = "••••••••".to_string();
        }
        if !copy.http.auth_password_hash.is_empty() {
            copy.http.auth_password_hash = "••••••••".to_string();
        }
        for inst in &mut copy.instances {
            if !inst.api_key.is_empty() {
                inst.api_key = "••••••••".to_string();
            }
        }
        copy
    }

    /// Returns the sanitized custom browser tab title if configured, or `None` for the default.
    pub fn custom_tab_title(&self) -> Option<String> {
        let raw = self
            .ui
            .get("tabTitle")
            .or_else(|| self.ui.get("tab_title"))
            .and_then(|v| v.as_str())?;
        let clean = sanitize_tab_title(raw);
        if clean.is_empty() {
            None
        } else {
            Some(clean)
        }
    }

    /// Returns the effective browser tab title for this instance, falling back to `"VeloNZB"`.
    pub fn effective_tab_title(&self) -> String {
        self.custom_tab_title()
            .unwrap_or_else(|| DEFAULT_TAB_TITLE.to_string())
    }

    /// Sets (or clears, if blank) the custom browser tab title in `ui` preferences.
    pub fn set_tab_title(&mut self, title: &str) {
        let clean = sanitize_tab_title(title);
        if !self.ui.is_object() {
            self.ui = default_ui_preferences();
        }
        if let Some(obj) = self.ui.as_object_mut() {
            obj.insert("tabTitle".to_string(), serde_json::Value::String(clean));
            obj.remove("tab_title");
        }
    }
}

pub fn generate_api_key() -> String {
    let mut rng = rand::thread_rng();
    let bytes: [u8; 16] = rng.gen();
    hex::encode(bytes)
}

fn sanitize_segment(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HttpConfig {
    pub host: String,
    pub port: u16,
    pub base_path: String,
    pub api_key: String,
    pub nzb_key: String,
    pub require_auth_for_ui: bool,
    /// Optional username for Web UI login screen (when `require_auth_for_ui = true` and `auth_password_hash` is set)
    pub auth_username: String,
    /// PBKDF2-HMAC-SHA256 salted password hash (`pbkdf2_sha256$...`)
    pub auth_password_hash: String,
    /// Auto-generated HMAC signing secret for `HttpOnly` session cookies
    pub session_secret: String,
    /// Session cookie lifetime in hours (default 168 = 7 days)
    pub session_ttl_hours: u32,
    /// Optional trusted reverse-proxy header (e.g. `Remote-User` or `X-Auth-Request-User`)
    pub trusted_proxy_header: String,
    /// If non-empty, only users matching this allowlist are accepted from `trusted_proxy_header`
    pub trusted_proxy_users: Vec<String>,
    /// Expose Prometheus metrics at `/metrics`
    pub metrics_enabled: bool,
    /// Require API key / session auth for `/metrics`
    pub metrics_require_auth: bool,
    pub cors_origins: Vec<String>,
    pub sab_compat_version: String,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".to_string(),
            port: 8080,
            base_path: String::new(),
            api_key: String::new(),
            nzb_key: String::new(),
            require_auth_for_ui: false,
            auth_username: "admin".to_string(),
            auth_password_hash: String::new(),
            session_secret: String::new(),
            session_ttl_hours: 168,
            trusted_proxy_header: String::new(),
            trusted_proxy_users: Vec::new(),
            metrics_enabled: true,
            metrics_require_auth: false,
            cors_origins: vec!["*".to_string()],
            sab_compat_version: "4.4.1".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PathsConfig {
    pub data_dir: PathBuf,
    pub incomplete_dir: PathBuf,
    pub complete_dir: PathBuf,
    pub nzb_backup_dir: PathBuf,
    pub scripts_dir: PathBuf,
    pub watched_dir: PathBuf,
}

impl Default for PathsConfig {
    fn default() -> Self {
        let base = PathBuf::from("data");
        Self {
            data_dir: base.clone(),
            incomplete_dir: base.join("incomplete"),
            complete_dir: base.join("downloads"),
            nzb_backup_dir: base.join("nzb-backup"),
            scripts_dir: base.join("scripts"),
            watched_dir: base.join("watched"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnwantedExtensionAction {
    Ignore,
    DeleteFiles,
    Pause,
    Fail,
}

impl Default for UnwantedExtensionAction {
    fn default() -> Self {
        Self::Ignore
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    pub max_speed_kbps: u64,
    pub speed_limit_percent: u8,
    pub article_cache_mb: usize,
    pub disk_write_threads: usize,
    pub preallocate_files: bool,
    pub simd_yenc: bool,
    pub default_pipeline_depth: usize,
    pub auto_pipeline_fallback: bool,
    pub fill_idle_connections: bool,
    pub check_before_download: bool,
    pub check_sample_segments: usize,
    pub smart_par2_hold: bool,
    pub sfv_verify: bool,
    pub direct_unpack: bool,
    pub streaming_direct_unpack: bool,
    pub direct_unpack_threads: usize,
    pub postproc_threads: usize,
    pub recursive_unpack_max_depth: usize,
    pub join_split_files: bool,
    pub flatten_single_subdir: bool,
    pub fail_on_encrypted_no_password: bool,
    pub max_retries_per_segment: u32,
    pub abort_on_unrepairable: bool,
    pub deobfuscate_filenames: bool,
    pub remove_sample_files: bool,
    pub sample_max_mb: u64,
    pub pause_on_low_disk_mb: u64,
    pub routing_strategy: RoutingStrategy,
    pub history_retention_days: u32,
    pub preserve_history_on_arr_delete: bool,
    /// Automatically group queued TV episodes by show and prioritize earlier seasons/episodes
    /// (`S01E01 -> S01E02 -> S02E01`), preempting later in-progress episodes cleanly.
    pub prioritize_episodes_by_season_order: bool,
    pub duplicate_detection: bool,
    pub cleanup_extensions: Vec<String>,
    pub unwanted_extensions: Vec<String>,
    pub unwanted_extension_action: UnwantedExtensionAction,
    pub global_passwords: Vec<String>,
    pub passwords_file: Option<PathBuf>,
    pub create_job_folder: bool,
    pub sanitize_filenames: bool,
    pub posix_file_mode: Option<String>,
    pub posix_dir_mode: Option<String>,
    pub log_buffer_size: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_speed_kbps: 0,
            speed_limit_percent: 100,
            article_cache_mb: 256,
            disk_write_threads: 4,
            preallocate_files: true,
            simd_yenc: true,
            default_pipeline_depth: 4,
            auto_pipeline_fallback: true,
            fill_idle_connections: true,
            check_before_download: false,
            check_sample_segments: 12,
            smart_par2_hold: true,
            sfv_verify: true,
            direct_unpack: true,
            streaming_direct_unpack: true,
            direct_unpack_threads: 2,
            postproc_threads: 2,
            recursive_unpack_max_depth: 4,
            join_split_files: true,
            flatten_single_subdir: true,
            fail_on_encrypted_no_password: false,
            max_retries_per_segment: 3,
            abort_on_unrepairable: true,
            deobfuscate_filenames: true,
            remove_sample_files: true,
            sample_max_mb: 150,
            pause_on_low_disk_mb: 2048,
            routing_strategy: RoutingStrategy::SmartScore,
            history_retention_days: 90,
            preserve_history_on_arr_delete: true,
            prioritize_episodes_by_season_order: false,
            duplicate_detection: true,
            cleanup_extensions: vec![
                ".par2".into(),
                ".sfv".into(),
                ".srr".into(),
                ".srs".into(),
                ".nzb".into(),
            ],
            unwanted_extensions: vec!["exe".into(), "bat".into(), "cmd".into(), "scr".into(), "vbs".into()],
            unwanted_extension_action: UnwantedExtensionAction::Ignore,
            global_passwords: Vec::new(),
            passwords_file: None,
            create_job_folder: true,
            sanitize_filenames: true,
            posix_file_mode: None,
            posix_dir_mode: None,
            log_buffer_size: 1000,
        }
    }
}

impl EngineConfig {
    pub fn effective_speed_limit_bps(&self) -> u64 {
        if self.max_speed_kbps == 0 {
            return 0;
        }
        let pct = self.speed_limit_percent.clamp(1, 100) as u64;
        (self.max_speed_kbps * 1024) * pct / 100
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolsConfig {
    pub par2_path: Option<String>,
    pub unrar_path: Option<String>,
    pub sevenzip_path: Option<String>,
    pub par2_memory_limit_mb: u32,
    pub par2_threads: u32,
    pub par2_extra_args: Vec<String>,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            par2_path: None,
            unrar_path: None,
            sevenzip_path: None,
            par2_memory_limit_mb: 1024,
            par2_threads: 0,
            par2_extra_args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    /// Periodically check GitHub Releases for new VeloNZB versions
    pub check_enabled: bool,
    /// Interval between background checks in hours (1–168)
    pub check_interval_hours: u32,
    /// Include GitHub pre-releases (beta / RC)
    pub include_prereleases: bool,
    /// Automatically download, verify, and apply updates when queue & post-processing are idle
    pub auto_update_on_idle: bool,
    /// GitHub repository (`owner/repo`) to check for releases
    pub github_repo: String,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            check_enabled: true,
            check_interval_hours: 6,
            include_prereleases: false,
            auto_update_on_idle: false,
            github_repo: crate::updater::DEFAULT_GITHUB_REPO.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SiblingInstanceConfig {
    pub id: String,
    pub name: String,
    /// Backend-reachable base URL (e.g. `http://velonzb-movies:8080` or `http://192.168.1.50:8282`)
    pub url: String,
    /// Optional browser URL opened when clicking Switch (defaults to `url` if empty)
    pub web_url: String,
    /// Optional API key if target instance requires authentication
    pub api_key: String,
    pub enabled: bool,
}

impl Default for SiblingInstanceConfig {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "VeloNZB Instance".to_string(),
            url: String::new(),
            web_url: String::new(),
            api_key: String::new(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub tls: bool,
    pub verify_tls: bool,
    pub connections: usize,
    pub priority: u32,
    pub backup: bool,
    pub optional: bool,
    pub retention_days: u32,
    pub pipeline_depth: usize,
    pub timeout_secs: u64,
    pub enabled: bool,
    pub quota_gb_monthly: u64,
    pub notes: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Usenet Server".to_string(),
            host: String::new(),
            port: 563,
            username: String::new(),
            password: String::new(),
            tls: true,
            verify_tls: true,
            connections: 20,
            priority: 0,
            backup: false,
            optional: false,
            retention_days: 0,
            pipeline_depth: 4,
            timeout_secs: 30,
            enabled: true,
            quota_gb_monthly: 0,
            notes: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CategoryConfig {
    pub name: String,
    pub dir: String,
    pub priority: i32,
    pub pp_option: i32,
    pub script: Option<String>,
    pub tags: Vec<String>,
    pub direct_unpack: Option<bool>,
    pub bandwidth_limit_kbps: Option<u64>,
    pub order: i32,
}

impl Default for CategoryConfig {
    fn default() -> Self {
        Self {
            name: "default".to_string(),
            dir: String::new(),
            priority: 0,
            pp_option: 3,
            script: None,
            tags: Vec::new(),
            direct_unpack: None,
            bandwidth_limit_kbps: None,
            order: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RssFeedConfig {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub interval_mins: u64,
    pub category: String,
    pub priority: i32,
    pub pp_option: i32,
    pub script: Option<String>,
    pub include_regex: Vec<String>,
    pub exclude_regex: Vec<String>,
    pub min_size_mb: Option<u64>,
    pub max_size_mb: Option<u64>,
    pub max_age_days: Option<u32>,
    pub paused: bool,
}

impl Default for RssFeedConfig {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "New Feed".to_string(),
            url: String::new(),
            enabled: true,
            interval_mins: 15,
            category: "default".to_string(),
            priority: 0,
            pp_option: 3,
            script: None,
            include_regex: Vec::new(),
            exclude_regex: Vec::new(),
            min_size_mb: None,
            max_size_mb: None,
            max_age_days: None,
            paused: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleAction {
    SetSpeedLimitKbps,
    SetSpeedPercent,
    PauseQueue,
    ResumeQueue,
    PausePostProc,
    ResumePostProc,
    EnableServer,
    DisableServer,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleRuleConfig {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// 0 = Monday .. 6 = Sunday
    pub days: Vec<u8>,
    /// 24-hour "HH:MM"
    pub time_hhmm: String,
    pub action: ScheduleAction,
    /// Speed KB/s, percentage, or server ID depending on action
    pub value: String,
}

impl Default for ScheduleRuleConfig {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Schedule Rule".to_string(),
            enabled: true,
            days: vec![0, 1, 2, 3, 4, 5, 6],
            time_hhmm: "00:00".to_string(),
            action: ScheduleAction::SetSpeedPercent,
            value: "100".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WebhookConfig {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub url: String,
    pub provider: WebhookProvider,
    pub events: Vec<WebhookEvent>,
    pub headers: HashMap<String, String>,
    pub secret: Option<String>,
    pub gotify_token: Option<String>,
    pub pushover_user: Option<String>,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Webhook".to_string(),
            enabled: true,
            url: String::new(),
            provider: WebhookProvider::Generic,
            events: vec![WebhookEvent::JobCompleted, WebhookEvent::JobFailed],
            headers: HashMap::new(),
            secret: None,
            gotify_token: None,
            pushover_user: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchedFolderConfig {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub enabled: bool,
    pub category: String,
    pub subfolder_as_category: bool,
    pub delete_after_import: bool,
    pub scan_interval_secs: u64,
}

impl Default for WatchedFolderConfig {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Default Watched".to_string(),
            path: PathBuf::from("data/watched"),
            enabled: false,
            category: "default".to_string(),
            subfolder_as_category: true,
            delete_after_import: true,
            scan_interval_secs: 10,
        }
    }
}

fn default_categories() -> Vec<CategoryConfig> {
    vec![
        CategoryConfig {
            name: "default".into(),
            dir: String::new(),
            order: 0,
            ..Default::default()
        },
        CategoryConfig {
            name: "tv".into(),
            dir: "tv".into(),
            direct_unpack: Some(true),
            order: 1,
            ..Default::default()
        },
        CategoryConfig {
            name: "movies".into(),
            dir: "movies".into(),
            direct_unpack: Some(true),
            order: 2,
            ..Default::default()
        },
        CategoryConfig {
            name: "music".into(),
            dir: "music".into(),
            order: 3,
            ..Default::default()
        },
        CategoryConfig {
            name: "software".into(),
            dir: "software".into(),
            priority: -1,
            order: 4,
            ..Default::default()
        },
    ]
}

fn default_rules() -> Vec<RuleConfig> {
    use crate::rules::{MatchMode, RuleAction, RuleCondition};
    vec![
        RuleConfig {
            id: "preset-reject-exe-spam".into(),
            name: "Reject Tiny Fake Windows Executables".into(),
            enabled: false,
            order: 0,
            match_mode: MatchMode::All,
            stop_on_match: true,
            conditions: vec![
                RuleCondition::HasExtension {
                    extension: "exe".into(),
                },
                RuleCondition::SizeMaxMb { mb: 15 },
            ],
            actions: vec![RuleAction::Reject {
                reason: "Suspected fake tiny executable".into(),
            }],
            hit_count: 0,
        },
        RuleConfig {
            id: "preset-4k-tag".into(),
            name: "Tag & Prioritize 4K HDR Releases".into(),
            enabled: false,
            order: 1,
            match_mode: MatchMode::Any,
            stop_on_match: false,
            conditions: vec![
                RuleCondition::NameRegex {
                    pattern: r"(?i)\b(2160p|4K|UHD)\b".into(),
                },
            ],
            actions: vec![
                RuleAction::AddTag { tag: "4k".into() },
                RuleAction::SetDirectUnpack { enabled: true },
            ],
            hit_count: 0,
        },
    ]
}

pub fn default_ui_preferences() -> serde_json::Value {
    serde_json::json!({
        "preset": "obsidian-neon",
        "accent": "#22d3ee",
        "accentSecondary": "#818cf8",
        "bgBase": "#090d16",
        "bgSurface": "#111827",
        "bgElevated": "#182235",
        "textPrimary": "#f1f5f9",
        "textMuted": "#94a3b8",
        "borderColor": "#1e293b",
        "radiusPx": 12,
        "density": "comfortable",
        "chartStyle": "area",
        "sidebarStyle": "expanded",
        "fontFamily": "inter",
        "tabTitle": "",
        "showSpeedInTitle": true,
        "desktopNotifications": false,
        "speedUnit": "MB/s",
        "refreshGlow": true,
        "widgets": [
            { "id": "kpi-strip", "title": "Live KPI Strip", "visible": true, "span": 12 },
            { "id": "throughput-chart", "title": "Throughput & Per-Server Graph", "visible": true, "span": 8 },
            { "id": "pipeline-status", "title": "Cache, Disk & Direct-Unpack", "visible": true, "span": 4 },
            { "id": "active-queue", "title": "Active Queue", "visible": true, "span": 8 },
            { "id": "server-matrix", "title": "Server Routing Matrix", "visible": true, "span": 4 },
            { "id": "recent-history", "title": "Recent History", "visible": true, "span": 7 },
            { "id": "storage-gauges", "title": "Storage & Engine Info", "visible": true, "span": 5 }
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_title_sanitization_and_helpers() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.custom_tab_title(), None);
        assert_eq!(cfg.effective_tab_title(), DEFAULT_TAB_TITLE);

        cfg.set_tab_title("  VeloNZB 4K\r\n  ");
        assert_eq!(cfg.custom_tab_title().as_deref(), Some("VeloNZB 4K"));
        assert_eq!(cfg.effective_tab_title(), "VeloNZB 4K");

        // Enforces max length
        let long = "a".repeat(MAX_TAB_TITLE_LEN + 20);
        cfg.set_tab_title(&long);
        assert_eq!(
            cfg.custom_tab_title().unwrap().chars().count(),
            MAX_TAB_TITLE_LEN
        );

        // Clearing resets back to default
        cfg.set_tab_title("   ");
        assert_eq!(cfg.custom_tab_title(), None);
        assert_eq!(cfg.effective_tab_title(), DEFAULT_TAB_TITLE);
    }
}
