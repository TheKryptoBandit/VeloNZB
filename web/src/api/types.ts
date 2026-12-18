export type JobStatus =
  | 'queued'
  | 'downloading'
  | 'paused'
  | 'verifying'
  | 'repairing'
  | 'extracting'
  | 'moving'
  | 'running_script'
  | 'completed'
  | 'failed'
  | 'deleted';

export type FileKind =
  | 'data'
  | 'archive'
  | 'par2_index'
  | 'par2_volume'
  | 'nfo'
  | 'sample'
  | 'other';

export interface JobView {
  id: string;
  nzo_id: string;
  name: string;
  original_name: string;
  nzb_filename: string;
  category: string;
  tags: string[];
  priority: number;
  pp_option: number;
  script: string | null;
  password: string | null;
  status: JobStatus;
  queue_order: number;
  total_bytes: number;
  downloaded_bytes: number;
  par2_held_bytes: number;
  missing_bytes: number;
  total_segments: number;
  completed_segments: number;
  missing_segments: number;
  direct_unpack: boolean;
  direct_unpack_status: string | null;
  direct_unpack_progress: number;
  stage_message: string | null;
  stage_progress: number;
  avg_age_days: number;
  poster: string;
  groups: string[];
  source: string;
  output_dir_override: string | null;
  incomplete_path: string;
  final_path: string | null;
  bandwidth_limit_kbps: number | null;
  error_message: string | null;
  server_bytes: Record<string, number>;
  created_at: string;
  started_at: string | null;
  completed_at: string | null;
  speed_bps: number;
  eta_secs: number | null;
  progress_percent: number;
  health_percent: number;
  files_total: number;
  files_completed: number;
  par2_recovery_bytes?: number;
  show_group?: string | null;
  show_key?: string | null;
  episode_tag?: string | null;
}

export interface JobFileRecord {
  id: number;
  job_id: string;
  file_index: number;
  filename: string;
  subject: string;
  poster: string;
  posted_at: number;
  kind: FileKind;
  par2_blocks: number;
  held: boolean;
  total_bytes: number;
  downloaded_bytes: number;
  total_segments: number;
  completed_segments: number;
  missing_segments: number;
  crc_valid: boolean | null;
  completed: boolean;
  paused: boolean;
}

export interface StageLogEntry {
  stage: string;
  message: string;
  duration_secs: number | null;
  timestamp: string;
}

export interface HistoryRecord {
  id: string;
  nzo_id: string;
  name: string;
  nzb_filename: string;
  category: string;
  tags: string[];
  status: JobStatus;
  total_bytes: number;
  downloaded_bytes: number;
  missing_bytes: number;
  download_secs: number;
  avg_speed_bps: number;
  verify_secs: number;
  repair_secs: number;
  unpack_secs: number;
  script_secs: number;
  direct_unpacked: boolean;
  par2_repaired: boolean;
  par2_blocks_missing: number;
  par2_blocks_repaired: number;
  final_path: string | null;
  script: string | null;
  script_exit_code: number | null;
  script_log: string | null;
  error_message: string | null;
  server_bytes: Record<string, number>;
  stage_log: StageLogEntry[];
  created_at: string;
  completed_at: string;
  nzb_backup_path: string | null;
  archived?: boolean;
}

export interface ServerConfig {
  id: string;
  name: string;
  host: string;
  port: number;
  username: string;
  password: string;
  tls: boolean;
  verify_tls: boolean;
  connections: number;
  priority: number;
  backup: boolean;
  optional: boolean;
  retention_days: number;
  pipeline_depth: number;
  timeout_secs: number;
  enabled: boolean;
  quota_gb_monthly: number;
  notes: string;
}

export interface ServerRuntimeStats {
  id: string;
  name: string;
  host: string;
  port: number;
  tls: boolean;
  priority: number;
  backup: boolean;
  enabled: boolean;
  retention_days: number;
  pipeline_depth: number;
  active_connections: number;
  max_connections: number;
  current_bps: number;
  ewma_latency_ms: number;
  bytes_session: number;
  bytes_today: number;
  bytes_month: number;
  quota_gb_monthly: number;
  articles_ok: number;
  articles_missing: number;
  articles_failed: number;
  health_score: number;
  circuit_open: boolean;
  circuit_retry_in_secs: number | null;
  last_error: string | null;
}

export interface TelemetrySnapshot {
  timestamp: number;
  speed_bps: number;
  speed_limit_kbps: number;
  speed_limit_percent: number;
  paused: boolean;
  postproc_paused: boolean;
  articles_per_sec: number;
  active_connections: number;
  total_connections: number;
  cache_used_bytes: number;
  cache_limit_bytes: number;
  cache_flushes_total: number;
  disk_write_bps: number;
  cpu_percent: number;
  memory_rss_bytes: number;
  memory_total_bytes: number;
  incomplete_free_bytes: number;
  incomplete_total_bytes: number;
  complete_free_bytes: number;
  complete_total_bytes: number;
  queue_count: number;
  queue_remaining_bytes: number;
  active_direct_unpacks: number;
  active_postprocs: number;
  yenc_simd_backend: string;
  per_server_bps: Record<string, number>;
}

export interface LogEntry {
  id: number;
  timestamp: string;
  level: string;
  target: string;
  message: string;
}

export interface CategoryConfig {
  name: string;
  dir: string;
  priority: number;
  pp_option: number;
  script: string | null;
  tags: string[];
  direct_unpack: boolean | null;
  bandwidth_limit_kbps: number | null;
  order: number;
}

export type RuleCondition =
  | { type: 'name_regex'; pattern: string }
  | { type: 'subject_regex'; pattern: string }
  | { type: 'poster_regex'; pattern: string }
  | { type: 'group_regex'; pattern: string }
  | { type: 'category_equals'; category: string }
  | { type: 'size_min_mb'; mb: number }
  | { type: 'size_max_mb'; mb: number }
  | { type: 'age_min_days'; days: number }
  | { type: 'age_max_days'; days: number }
  | { type: 'has_extension'; extension: string }
  | { type: 'has_par2'; value: boolean }
  | { type: 'is_passworded'; value: boolean }
  | { type: 'source_equals'; source: string }
  | { type: 'file_count_min'; count: number };

export type RuleAction =
  | { type: 'set_category'; category: string }
  | { type: 'add_tag'; tag: string }
  | { type: 'set_priority'; priority: number }
  | { type: 'pause' }
  | { type: 'reject'; reason: string }
  | { type: 'set_script'; script: string }
  | { type: 'set_pp_option' | 'set_post_proc'; pp_option: number }
  | { type: 'set_direct_unpack'; enabled: boolean }
  | { type: 'set_output_dir'; dir: string }
  | { type: 'set_password'; password: string }
  | { type: 'set_bandwidth_cap_kbps'; kbps: number }
  | { type: 'rename_regex'; pattern: string; replacement: string };

export interface RuleConfig {
  id: string;
  name: string;
  enabled: boolean;
  order: number;
  match_mode: 'all' | 'any';
  stop_on_match: boolean;
  conditions: RuleCondition[];
  actions: RuleAction[];
  hit_count: number;
}

export interface RuleOutcome {
  matched_rule_ids: string[];
  matched_rule_names: string[];
  rejected: [string, string] | null;
  new_name: string | null;
  category: string | null;
  tags: string[];
  priority: number | null;
  paused: boolean;
  script: string | null;
  pp_option: number | null;
  direct_unpack: boolean | null;
  output_dir: string | null;
  password: string | null;
  bandwidth_cap_kbps: number | null;
  traces: {
    rule_id: string;
    rule_name: string;
    enabled: boolean;
    matched: boolean;
    condition_results: boolean[];
    error: string | null;
  }[];
}

export interface RssFeedConfig {
  id: string;
  name: string;
  url: string;
  enabled: boolean;
  interval_mins: number;
  category: string;
  priority: number;
  pp_option: number;
  script: string | null;
  include_regex: string[];
  exclude_regex: string[];
  min_size_mb: number | null;
  max_size_mb: number | null;
  max_age_days: number | null;
  paused: boolean;
}

export interface RssFeedStatus {
  feed_id: string;
  last_checked: string | null;
  last_error: string | null;
  items_found: number;
  items_matched_session: number;
}

export interface RssItem {
  guid: string;
  title: string;
  link: string;
  size_bytes: number | null;
  published_at: string | null;
  category: string | null;
  matched: boolean;
  match_reason: string;
  already_seen: boolean;
}

export type ScheduleAction =
  | 'set_speed_limit_kbps'
  | 'set_speed_percent'
  | 'pause_queue'
  | 'resume_queue'
  | 'pause_post_proc'
  | 'resume_post_proc'
  | 'enable_server'
  | 'disable_server';

export interface ScheduleRuleConfig {
  id: string;
  name: string;
  enabled: boolean;
  days: number[];
  time_hhmm: string;
  action: ScheduleAction;
  value: string;
}

export type WebhookProvider = 'generic' | 'discord' | 'slack' | 'gotify' | 'pushover';

export type WebhookEvent =
  | 'job_added'
  | 'job_completed'
  | 'job_failed'
  | 'job_rejected'
  | 'repair_started'
  | 'direct_unpack_done'
  | 'disk_low'
  | 'server_down'
  | 'queue_empty'
  | 'rss_matched'
  | 'test';

export interface WebhookConfig {
  id: string;
  name: string;
  enabled: boolean;
  url: string;
  provider: WebhookProvider;
  events: WebhookEvent[];
  headers: Record<string, string>;
  secret: string | null;
  gotify_token: string | null;
  pushover_user: string | null;
}

export interface WatchedFolderConfig {
  id: string;
  name: string;
  path: string;
  enabled: boolean;
  category: string;
  subfolder_as_category: boolean;
  delete_after_import: boolean;
  scan_interval_secs: number;
}

export interface ExternalToolStatus {
  name: string;
  available: boolean;
  path: string | null;
  version: string | null;
}

export interface YencBenchmarkResult {
  backend: string;
  payload_mb: number;
  encoded_mb: number;
  duration_ms: number;
  throughput_mb_s: number;
  crc_verified: boolean;
}

export interface ServerTestResult {
  ok: boolean;
  latency_ms: number;
  greeting: string | null;
  tls_active: boolean;
  capabilities: string[];
  error: string | null;
}

export interface AppConfig {
  http: {
    host: string;
    port: number;
    base_path: string;
    api_key: string;
    nzb_key: string;
    require_auth_for_ui: boolean;
    auth_username: string;
    auth_password_hash: string;
    session_secret: string;
    session_ttl_hours: number;
    trusted_proxy_header: string;
    trusted_proxy_users: string[];
    metrics_enabled: boolean;
    metrics_require_auth: boolean;
    cors_origins: string[];
    sab_compat_version: string;
  };
  paths: {
    data_dir: string;
    incomplete_dir: string;
    complete_dir: string;
    nzb_backup_dir: string;
    scripts_dir: string;
    watched_dir: string;
  };
  engine: {
    max_speed_kbps: number;
    speed_limit_percent: number;
    article_cache_mb: number;
    disk_write_threads: number;
    preallocate_files: boolean;
    simd_yenc: boolean;
    default_pipeline_depth: number;
    auto_pipeline_fallback: boolean;
    fill_idle_connections: boolean;
    check_before_download: boolean;
    check_sample_segments: number;
    smart_par2_hold: boolean;
    sfv_verify: boolean;
    direct_unpack: boolean;
    streaming_direct_unpack: boolean;
    direct_unpack_threads: number;
    postproc_threads: number;
    recursive_unpack_max_depth: number;
    join_split_files: boolean;
    flatten_single_subdir: boolean;
    fail_on_encrypted_no_password: boolean;
    max_retries_per_segment: number;
    abort_on_unrepairable: boolean;
    deobfuscate_filenames: boolean;
    remove_sample_files: boolean;
    sample_max_mb: number;
    pause_on_low_disk_mb: number;
    routing_strategy: 'smart_score' | 'strict_priority' | 'round_robin';
    history_retention_days: number;
    preserve_history_on_arr_delete: boolean;
    prioritize_episodes_by_season_order: boolean;
    duplicate_detection: boolean;
    cleanup_extensions: string[];
    unwanted_extensions: string[];
    unwanted_extension_action: 'ignore' | 'delete_files' | 'pause' | 'fail';
    global_passwords: string[];
    passwords_file: string | null;
    create_job_folder: boolean;
    sanitize_filenames: boolean;
    posix_file_mode: string | null;
    posix_dir_mode: string | null;
    log_buffer_size: number;
  };
  tools: {
    par2_path: string | null;
    unrar_path: string | null;
    sevenzip_path: string | null;
    par2_memory_limit_mb: number;
    par2_threads: number;
    par2_extra_args: string[];
  };
  updates: UpdateConfig;
  servers: ServerConfig[];
  categories: CategoryConfig[];
  rules: RuleConfig[];
  sorters: SorterConfig[];
  rss_feeds: RssFeedConfig[];
  schedules: ScheduleRuleConfig[];
  webhooks: WebhookConfig[];
  watched_folders: WatchedFolderConfig[];
  instances: SiblingInstanceConfig[];
  ui: Partial<UiPreferences>;
}

export interface WidgetConfig {
  id: string;
  title: string;
  visible: boolean;
  span: number;
}

export interface UiPreferences {
  preset: string;
  accent: string;
  accentSecondary: string;
  bgBase: string;
  bgSurface: string;
  bgElevated: string;
  textPrimary: string;
  textMuted: string;
  borderColor: string;
  radiusPx: number;
  density: 'compact' | 'comfortable' | 'spacious';
  chartStyle: 'area' | 'line' | 'bars';
  sidebarStyle: 'expanded' | 'rail' | 'top';
  fontFamily: 'inter' | 'system' | 'mono';
  tabTitle: string;
  showSpeedInTitle: boolean;
  desktopNotifications: boolean;
  speedUnit: 'MB/s' | 'MiB/s' | 'Mbps';
  refreshGlow: boolean;
  widgets: WidgetConfig[];
}

export interface AuthStatus {
  require_auth: boolean;
  authenticated: boolean;
  user: string | null;
  method: string | null;
  password_login_enabled: boolean;
  username_hint: string;
  proxy_auth_enabled: boolean;
  tab_title?: string;
}

export type SorterKind = 'tv' | 'movie' | 'date' | 'generic';

export interface SorterConfig {
  id: string;
  name: string;
  enabled: boolean;
  order: number;
  kind: SorterKind;
  categories: string[];
  template: string;
  min_size_mb: number;
  replace_spaces: string;
  include_subtitles: boolean;
  lower_case: boolean;
}

export interface SorterPreviewResult {
  matched_sorter: string | null;
  parsed: {
    detected_kind: SorterKind;
    title: string;
    year: number | null;
    season: number | null;
    episode: number | null;
    quality: string;
    group: string;
  };
  rendered_relative_path: string | null;
}

export interface ServerDailyUsage {
  day: string;
  bytes: number;
  articles_ok: number;
  articles_missing: number;
  articles_failed: number;
  avg_latency_ms: number;
  completion_percent: number;
}

export interface ServerAnalyticsSummary {
  server_id: string;
  server_name: string;
  backup: boolean;
  enabled: boolean;
  quota_gb_monthly: number;
  bytes_period: number;
  bytes_month: number;
  avg_bytes_per_day: number;
  projected_month_bytes: number;
  quota_remaining_bytes: number | null;
  quota_eta_days: number | null;
  completion_percent: number;
  avg_latency_ms: number;
  daily: ServerDailyUsage[];
}

export interface ServerAnalyticsResponse {
  days: number;
  dates: string[];
  servers: ServerAnalyticsSummary[];
}

export interface NzbInspectFile {
  filename: string;
  kind: FileKind;
  total_bytes: number;
  segments: number;
  par2_blocks: number;
  would_hold: boolean;
}

export interface ServerRetentionMatch {
  server_id: string;
  server_name: string;
  backup: boolean;
  retention_days: number;
  covered: boolean;
  margin_days: number | null;
}

export interface NzbInspectResult {
  name: string;
  nzb_filename: string;
  category: string;
  effective_category: string;
  detected_password: boolean;
  is_duplicate: boolean;
  total_bytes: number;
  data_bytes: number;
  par2_recovery_bytes: number;
  par2_held_bytes: number;
  par2_overhead_percent: number;
  total_files: number;
  total_segments: number;
  avg_age_days: number;
  poster: string;
  groups: string[];
  extensions: string[];
  has_par2: boolean;
  rejected: [string, string] | null;
  matched_rules: string[];
  rule_tags: string[];
  rule_priority: number | null;
  rule_paused: boolean;
  rule_direct_unpack: boolean | null;
  sorter_preview_path: string | null;
  retention_matches: ServerRetentionMatch[];
  files: NzbInspectFile[];
}

export interface SabImportReport {
  servers_imported: number;
  categories_imported: number;
  api_keys_imported: boolean;
  paths_imported: boolean;
  notes: string[];
}

export interface UpdateConfig {
  check_enabled: boolean;
  check_interval_hours: number;
  include_prereleases: boolean;
  auto_update_on_idle: boolean;
  github_repo: string;
}

export interface SiblingInstanceConfig {
  id: string;
  name: string;
  url: string;
  web_url: string;
  api_key: string;
  enabled: boolean;
}

export interface InstanceLiveStatus {
  id: string;
  name: string;
  url: string;
  web_url: string;
  online: boolean;
  version: string | null;
  tab_title: string | null;
  speed_bps: number;
  paused: boolean;
  queue_count: number;
  active_connections: number;
  total_connections: number;
  update_available: string | null;
  error: string | null;
}

export interface InstanceActionResult {
  id: string;
  name: string;
  ok: boolean;
  message: string;
}

export interface FleetInstanceSummary {
  id: string;
  is_self: boolean;
  name: string;
  url: string;
  web_url: string;
  online: boolean;
  version: string | null;
  speed_bps: number;
  speed_limit_kbps: number;
  paused: boolean;
  postproc_paused: boolean;
  queue_count: number;
  queue_remaining_bytes: number;
  active_connections: number;
  total_connections: number;
  disk_write_bps: number;
  incomplete_free_bytes: number;
  incomplete_total_bytes: number;
  complete_free_bytes: number;
  complete_total_bytes: number;
  update_available: string | null;
  day_bytes: number;
  error: string | null;
}

export interface FleetJobItem {
  instance_id: string;
  instance_name: string;
  is_self: boolean;
  job: JobView;
}

export interface FleetHistoryItem {
  instance_id: string;
  instance_name: string;
  is_self: boolean;
  record: HistoryRecord;
}

export interface FleetOverview {
  timestamp: number;
  combined_speed_bps: number;
  combined_disk_write_bps: number;
  combined_queue_count: number;
  combined_queue_remaining_bytes: number;
  combined_active_connections: number;
  combined_total_connections: number;
  combined_day_bytes: number;
  online_count: number;
  total_count: number;
  instances: FleetInstanceSummary[];
  jobs: FleetJobItem[];
  recent_history: FleetHistoryItem[];
}

export interface ReleaseInfo {
  tag: string;
  version: string;
  name: string;
  body: string;
  html_url: string;
  published_at: string | null;
  prerelease: boolean;
  asset_name: string | null;
  asset_url: string | null;
  asset_size: number | null;
  checksums_url: string | null;
}

export type UpdatePhase =
  | 'idle'
  | 'checking'
  | 'downloading'
  | 'verifying'
  | 'waiting_for_idle'
  | 'installing'
  | 'restarting'
  | 'error';

export interface UpdateStatus {
  current_version: string;
  image_version: string | null;
  running_override: boolean;
  platform: string;
  expected_asset: string | null;
  self_update_supported: boolean;
  self_update_reason: string | null;
  can_rollback: boolean;
  rollback_version: string | null;
  update_available: boolean;
  latest: ReleaseInfo | null;
  checked_at: string | null;
  phase: UpdatePhase;
  progress_percent: number;
  message: string | null;
  last_error: string | null;
  pending_version: string | null;
}

export interface SystemInfo {
  name: string;
  tab_title?: string;
  version: string;
  sab_compat_version: string;
  uptime_secs: number;
  os: string;
  arch: string;
  yenc_simd_backend: string;
  paused: boolean;
  pause_remaining_secs?: number;
  postproc_paused: boolean;
  speed_limit_kbps: number;
  prioritize_episodes_by_season_order?: boolean;
  update_available?: string | null;
  totals: {
    day_bytes: number;
    week_bytes: number;
    month_bytes: number;
    all_time_bytes: number;
  };
}

export type PageId =
  | 'fleet'
  | 'dashboard'
  | 'queue'
  | 'history'
  | 'servers'
  | 'rules'
  | 'automation'
  | 'customize'
  | 'settings';
