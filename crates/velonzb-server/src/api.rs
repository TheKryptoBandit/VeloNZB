use crate::auth_util::{self, SESSION_COOKIE_NAME};
use crate::fleet;
use axum::extract::{Multipart, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{any, get, patch, post, put};
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use velonzb_core::auth;
use velonzb_core::config::{
    generate_api_key, AppConfig, CategoryConfig, EngineConfig, HttpConfig, PathsConfig,
    RssFeedConfig, ScheduleRuleConfig, ServerConfig, SiblingInstanceConfig, ToolsConfig,
    UpdateConfig, WatchedFolderConfig, WebhookConfig,
};
use velonzb_core::error::VeloError;
use velonzb_core::models::AddNzbOptions;
use velonzb_core::rules::{RuleConfig, RuleEvalContext};
use velonzb_core::sab_import::SabImportOptions;
use velonzb_core::sorter::{self, SorterConfig};
use velonzb_core::yenc;
use velonzb_engine::DownloadManager;

/// Unauthenticated auth routes (`status`, `login`, `logout`) merged under `/api/v1`.
pub fn build_public_auth_router() -> Router<Arc<DownloadManager>> {
    Router::new()
        .route("/auth/status", get(auth_status))
        .route("/auth/login", post(auth_login))
        .route("/auth/logout", post(auth_logout))
}

pub fn build_api_router(mgr: Arc<DownloadManager>) -> Router<Arc<DownloadManager>> {
    Router::new()
        // Account password management
        .route("/auth/password", post(auth_set_password))
        // System & diagnostics
        .route("/system/info", get(system_info))
        .route("/system/tools", get(system_tools))
        .route("/system/scripts", get(system_scripts))
        .route("/system/logs", get(system_logs))
        .route("/system/telemetry", get(system_telemetry))
        .route("/system/benchmark", post(system_benchmark))
        .route("/system/updates", get(system_updates))
        .route("/system/updates/check", post(system_updates_check))
        .route("/system/updates/apply", post(system_updates_apply))
        .route("/system/updates/cancel", post(system_updates_cancel))
        .route("/system/updates/rollback", post(system_updates_rollback))
        // Queue
        .route("/queue", get(queue_list))
        .route("/queue/upload", post(queue_upload))
        .route("/queue/inspect", post(queue_inspect))
        .route("/queue/inspect-url", post(queue_inspect_url))
        .route("/queue/url", post(queue_add_url))
        .route("/queue/pause", post(queue_pause_all))
        .route("/queue/pause-for", post(queue_pause_for))
        .route("/queue/resume", post(queue_resume_all))
        .route("/queue/postproc/pause", post(postproc_pause))
        .route("/queue/postproc/resume", post(postproc_resume))
        .route("/queue/reorder", post(queue_reorder))
        .route("/queue/sort", post(queue_sort))
        .route("/queue/season-order", post(queue_set_season_order))
        .route("/queue/speedlimit", post(queue_speedlimit))
        .route("/queue/{id}", get(queue_get).patch(queue_patch).delete(queue_delete))
        .route("/queue/{id}/pause", post(queue_pause_one))
        .route("/queue/{id}/resume", post(queue_resume_one))
        .route("/queue/{id}/files", get(queue_files))
        .route(
            "/queue/{id}/files/{file_id}",
            patch(queue_file_patch).delete(queue_file_delete),
        )
        // History
        .route("/history", get(history_list))
        .route("/history/purge", post(history_purge))
        .route("/history/retry-all", post(history_retry_all))
        .route("/history/{id}", get(history_get).delete(history_delete))
        .route("/history/{id}/retry", post(history_retry))
        .route("/history/{id}/mark-completed", post(history_mark_completed))
        // Servers
        .route("/servers", get(servers_list).post(servers_create))
        .route("/servers/analytics", get(servers_analytics))
        .route("/servers/test", post(servers_test))
        .route("/servers/{id}", put(servers_update).delete(servers_delete))
        .route("/servers/{id}/reset-circuit", post(servers_reset_circuit))
        // Categories
        .route("/categories", get(categories_get).put(categories_put))
        // Custom rule engine
        .route("/rules", get(rules_get).put(rules_put))
        .route("/rules/test", post(rules_test))
        // Media sorters (Plex / Jellyfin naming templates)
        .route("/sorters", get(sorters_get).put(sorters_put))
        .route("/sorters/preview", post(sorters_preview))
        // RSS
        .route("/rss", get(rss_get).put(rss_put))
        .route("/rss/preview", post(rss_preview))
        .route("/rss/{id}/poll", post(rss_poll))
        // Scheduler
        .route("/schedules", get(schedules_get).put(schedules_put))
        // Webhooks
        .route("/webhooks", get(webhooks_get).put(webhooks_put))
        .route("/webhooks/{id}/test", post(webhooks_test))
        // Watched folders
        .route("/watched-folders", get(watched_get).put(watched_put))
        // Linked sibling instances (shared fleet dashboard & proxy)
        .route("/instances", get(instances_get).put(instances_put))
        .route("/instances/status", get(instances_status))
        .route("/instances/overview", get(instances_overview))
        .route("/instances/test", post(instances_test))
        .route("/instances/check-updates", post(instances_check_updates))
        .route("/instances/update-all", post(instances_update_all))
        .route("/instances/pause-all", post(instances_pause_all))
        .route("/instances/resume-all", post(instances_resume_all))
        .route("/instances/{id}/proxy/{*rest}", any(instances_proxy))
        // Config & UI prefs
        .route("/config", get(config_get).patch(config_patch))
        .route("/config/rotate-keys", post(config_rotate_keys))
        .route("/config/export", get(config_export))
        .route("/config/import", post(config_import))
        .route("/config/import-sabnzbd", post(config_import_sabnzbd))
        .route("/ui", get(ui_get).put(ui_put))
        .layer(middleware::from_fn_with_state(mgr, auth_middleware))
}

async fn auth_middleware(
    State(mgr): State<Arc<DownloadManager>>,
    req: Request,
    next: Next,
) -> Response {
    let cfg = mgr.config_snapshot();
    if !cfg.http.require_auth_for_ui {
        return next.run(req).await;
    }

    if auth_util::resolve_identity(req.headers(), None, &cfg.http).is_some() {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized: sign in or provide X-Api-Key header" })),
        )
            .into_response()
    }
}

async fn auth_status(
    State(mgr): State<Arc<DownloadManager>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let cfg = mgr.config_snapshot();
    let ident = auth_util::resolve_identity(&headers, None, &cfg.http);
    let authenticated = !cfg.http.require_auth_for_ui || ident.is_some();
    Json(json!({
        "require_auth": cfg.http.require_auth_for_ui,
        "authenticated": authenticated,
        "user": ident.as_ref().map(|i| i.user.as_str()),
        "method": ident.as_ref().map(|i| i.method),
        "password_login_enabled": !cfg.http.auth_password_hash.trim().is_empty(),
        "username_hint": cfg.http.auth_username,
        "proxy_auth_enabled": !cfg.http.trusted_proxy_header.trim().is_empty(),
        "tab_title": cfg.custom_tab_title().unwrap_or_default(),
    }))
}

#[derive(Deserialize)]
struct LoginBody {
    username: Option<String>,
    password: Option<String>,
    api_key: Option<String>,
}

async fn auth_login(
    State(mgr): State<Arc<DownloadManager>>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> Response {
    let cfg = mgr.config_snapshot();
    let authed_user = if let Some(ref key) = body.api_key {
        if auth::constant_time_eq(key.trim(), &cfg.http.api_key) {
            Some(if cfg.http.auth_username.is_empty() {
                "admin".to_string()
            } else {
                cfg.http.auth_username.clone()
            })
        } else {
            None
        }
    } else if let (Some(ref u), Some(ref p)) = (body.username.as_ref(), body.password.as_ref()) {
        let user_ok = !cfg.http.auth_username.is_empty()
            && u.trim().eq_ignore_ascii_case(cfg.http.auth_username.trim());
        let pass_ok = !cfg.http.auth_password_hash.is_empty()
            && auth::verify_password(p, &cfg.http.auth_password_hash);
        if user_ok && pass_ok {
            Some(cfg.http.auth_username.clone())
        } else {
            None
        }
    } else {
        None
    };

    let Some(user) = authed_user else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid credentials" })),
        )
            .into_response();
    };

    let ttl_secs = (cfg.http.session_ttl_hours.max(1) as i64) * 3600;
    let token = auth::issue_session_token(&user, &cfg.http.session_secret, ttl_secs);
    let secure = if auth_util::is_https_request(&headers) {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!(
        "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={ttl_secs}{secure}"
    );
    let mut resp = (StatusCode::OK, Json(json!({ "ok": true, "user": user }))).into_response();
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, hv);
    }
    resp
}

async fn auth_logout(headers: HeaderMap) -> Response {
    let secure = if auth_util::is_https_request(&headers) {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!("{SESSION_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure}");
    let mut resp = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, hv);
    }
    resp
}

#[derive(Deserialize)]
struct SetPasswordBody {
    username: Option<String>,
    password: Option<String>,
    #[serde(default)]
    clear: bool,
    enable_auth: Option<bool>,
}

async fn auth_set_password(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<SetPasswordBody>,
) -> impl IntoResponse {
    if body.clear {
        return match mgr.update_config(|c| {
            c.http.auth_password_hash.clear();
            if let Some(en) = body.enable_auth {
                c.http.require_auth_for_ui = en;
            }
            Ok(())
        }) {
            Ok(_) => (
                StatusCode::OK,
                Json(json!({ "ok": true, "password_login_enabled": false })),
            ),
            Err(e) => err_resp(e),
        };
    }

    let pw = body.password.unwrap_or_default();
    if pw.len() < 6 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Password must be at least 6 characters" })),
        );
    }
    let hashed = tokio::task::spawn_blocking(move || auth::hash_password(&pw))
        .await
        .unwrap_or_default();
    match mgr.update_config(|c| {
        if let Some(ref u) = body.username {
            if !u.trim().is_empty() {
                c.http.auth_username = u.trim().to_string();
            }
        }
        c.http.auth_password_hash = hashed;
        if c.http.session_secret.is_empty() {
            c.http.session_secret = auth::generate_session_secret();
        }
        if let Some(en) = body.enable_auth {
            c.http.require_auth_for_ui = en;
        }
        Ok(())
    }) {
        Ok(cfg) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "username": cfg.http.auth_username,
                "password_login_enabled": true,
                "require_auth": cfg.http.require_auth_for_ui
            })),
        ),
        Err(e) => err_resp(e),
    }
}

pub async fn health_check(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": mgr.uptime_secs()
    }))
}

fn err_resp(e: VeloError) -> (StatusCode, Json<Value>) {
    let code = match e {
        VeloError::NotFound(_) => StatusCode::NOT_FOUND,
        VeloError::Duplicate(_) => StatusCode::CONFLICT,
        VeloError::RejectedByRule { .. } => StatusCode::UNPROCESSABLE_ENTITY,
        VeloError::NzbParse(_) | VeloError::Config(_) | VeloError::Rule(_) => {
            StatusCode::BAD_REQUEST
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (code, Json(json!({ "error": e.to_string() })))
}

async fn system_info(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    let cfg = mgr.config_snapshot();
    let (day, week, month, total) = mgr.history_totals();
    Json(json!({
        "name": "VeloNZB",
        "tab_title": cfg.custom_tab_title().unwrap_or_default(),
        "version": env!("CARGO_PKG_VERSION"),
        "sab_compat_version": cfg.http.sab_compat_version,
        "uptime_secs": mgr.uptime_secs(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "yenc_simd_backend": yenc::active_backend_name(cfg.engine.simd_yenc),
        "paused": mgr.is_paused(),
        "pause_remaining_secs": mgr.pause_remaining_secs(),
        "postproc_paused": mgr.is_postproc_paused(),
        "speed_limit_kbps": mgr.current_speed_limit_kbps(),
        "prioritize_episodes_by_season_order": cfg.engine.prioritize_episodes_by_season_order,
        "update_available": mgr.update_available_version(),
        "totals": {
            "day_bytes": day,
            "week_bytes": week,
            "month_bytes": month,
            "all_time_bytes": total,
        }
    }))
}

async fn system_tools(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.probe_tools().await)
}

async fn system_scripts(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.list_scripts())
}

#[derive(Deserialize)]
struct LogsQuery {
    limit: Option<usize>,
}

async fn system_logs(
    State(mgr): State<Arc<DownloadManager>>,
    Query(q): Query<LogsQuery>,
) -> impl IntoResponse {
    Json(mgr.recent_logs(q.limit.unwrap_or(200).min(2000)))
}

#[derive(Deserialize)]
struct TelemetryQuery {
    latest: Option<String>,
}

async fn system_telemetry(
    State(mgr): State<Arc<DownloadManager>>,
    Query(q): Query<TelemetryQuery>,
) -> impl IntoResponse {
    let hist = mgr.telemetry_history();
    let only_latest = q
        .latest
        .as_deref()
        .map(|v| matches!(v, "1" | "true" | "True" | "yes"))
        .unwrap_or(false);
    if only_latest {
        let one = hist.into_iter().last().into_iter().collect::<Vec<_>>();
        Json(one)
    } else {
        Json(hist)
    }
}

#[derive(Deserialize)]
struct BenchBody {
    size_mb: Option<usize>,
    compare_scalar: Option<bool>,
}

async fn system_benchmark(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<BenchBody>,
) -> impl IntoResponse {
    let size = body.size_mb.unwrap_or(32).clamp(1, 128);
    let simd = mgr.run_yenc_benchmark(size, true).await;
    let scalar = if body.compare_scalar.unwrap_or(true) {
        Some(mgr.run_yenc_benchmark(size, false).await)
    } else {
        None
    };
    let speedup = scalar
        .as_ref()
        .map(|sc| if sc.throughput_mb_s > 0.0 { simd.throughput_mb_s / sc.throughput_mb_s } else { 1.0 });
    Json(json!({
        "simd": simd,
        "scalar": scalar,
        "speedup": speedup
    }))
}

async fn system_updates(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.update_status())
}

async fn system_updates_check(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    match mgr.check_for_updates().await {
        Ok(st) => (StatusCode::OK, Json(json!(st))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct ApplyUpdateBody {
    #[serde(default = "default_wait_idle")]
    wait_for_idle: bool,
}

fn default_wait_idle() -> bool {
    true
}

async fn system_updates_apply(
    State(mgr): State<Arc<DownloadManager>>,
    body: Option<Json<ApplyUpdateBody>>,
) -> impl IntoResponse {
    let wait_for_idle = body.map(|b| b.0.wait_for_idle).unwrap_or(true);
    match mgr.apply_update(wait_for_idle).await {
        Ok(st) => (StatusCode::ACCEPTED, Json(json!(st))),
        Err(e) => err_resp(e),
    }
}

async fn system_updates_cancel(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.cancel_pending_update())
}

async fn system_updates_rollback(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    match mgr.rollback_update().await {
        Ok(st) => (StatusCode::ACCEPTED, Json(json!(st))),
        Err(e) => err_resp(e),
    }
}

async fn queue_list(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    let season_order = mgr
        .config_snapshot()
        .engine
        .prioritize_episodes_by_season_order;
    match mgr.list_queue_views() {
        Ok(list) => (
            StatusCode::OK,
            Json(json!({
                "jobs": list,
                "paused": mgr.is_paused(),
                "pause_remaining_secs": mgr.pause_remaining_secs(),
                "postproc_paused": mgr.is_postproc_paused(),
                "prioritize_episodes_by_season_order": season_order
            })),
        ),
        Err(e) => err_resp(e),
    }
}

async fn queue_upload(
    State(mgr): State<Arc<DownloadManager>>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut opts = AddNzbOptions::default();

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or_default().to_string();
        if let Some(fname) = field.file_name().map(|s| s.to_string()) {
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() {
                    files.push((fname, bytes.to_vec()));
                }
            }
        } else if let Ok(txt) = field.text().await {
            let t = txt.trim().to_string();
            if t.is_empty() {
                continue;
            }
            match name.as_str() {
                "name" => opts.name = Some(t),
                "category" => opts.category = Some(t),
                "priority" => opts.priority = t.parse().ok(),
                "pp_option" => opts.pp_option = t.parse().ok(),
                "script" => opts.script = Some(t),
                "password" => opts.password = Some(t),
                "direct_unpack" => opts.direct_unpack = t.parse().ok(),
                "paused" => opts.paused = t.parse().ok(),
                "tags" => {
                    opts.tags = t
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
                _ => {}
            }
        }
    }

    if files.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "No NZB files provided" })),
        );
    }

    let mut added = Vec::new();
    let mut errors = Vec::new();
    let multi = files.len() > 1;
    for (fname, raw) in files {
        let mut o = opts.clone();
        if multi {
            o.name = None;
        }
        match mgr.add_nzb_bytes(&raw, &fname, o).await {
            Ok(job) => added.push(job),
            Err(e) => errors.push(json!({ "file": fname, "error": e.to_string() })),
        }
    }

    let status = if added.is_empty() {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::CREATED
    };
    (status, Json(json!({ "added": added, "errors": errors })))
}

#[derive(Deserialize)]
struct AddUrlBody {
    url: String,
    #[serde(flatten)]
    opts: AddNzbOptions,
}

async fn queue_add_url(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<AddUrlBody>,
) -> impl IntoResponse {
    match mgr.add_nzb_url(&body.url, body.opts).await {
        Ok(job) => (StatusCode::CREATED, Json(json!(job))),
        Err(e) => err_resp(e),
    }
}

async fn queue_inspect(
    State(mgr): State<Arc<DownloadManager>>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut opts = AddNzbOptions::default();

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or_default().to_string();
        if let Some(fname) = field.file_name().map(|s| s.to_string()) {
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() {
                    files.push((fname, bytes.to_vec()));
                }
            }
        } else if let Ok(txt) = field.text().await {
            let t = txt.trim().to_string();
            if t.is_empty() {
                continue;
            }
            match name.as_str() {
                "name" => opts.name = Some(t),
                "category" => opts.category = Some(t),
                "password" => opts.password = Some(t),
                _ => {}
            }
        }
    }

    if files.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "No NZB files provided" })),
        );
    }

    let mut results = Vec::new();
    let mut errors = Vec::new();
    for (fname, raw) in files {
        match mgr.inspect_nzb_bytes(&raw, &fname, &opts) {
            Ok(res) => results.push(res),
            Err(e) => errors.push(json!({ "file": fname, "error": e.to_string() })),
        }
    }
    (StatusCode::OK, Json(json!({ "items": results, "errors": errors })))
}

async fn queue_inspect_url(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<AddUrlBody>,
) -> impl IntoResponse {
    match mgr.inspect_nzb_url(&body.url, &body.opts).await {
        Ok(res) => (StatusCode::OK, Json(json!(res))),
        Err(e) => err_resp(e),
    }
}

async fn queue_pause_all(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    mgr.set_paused(true);
    Json(json!({ "paused": true }))
}

#[derive(Deserialize)]
struct PauseForBody {
    minutes: u64,
}

async fn queue_pause_for(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<PauseForBody>,
) -> impl IntoResponse {
    mgr.pause_for_minutes(body.minutes);
    Json(json!({
        "paused": mgr.is_paused(),
        "pause_remaining_secs": mgr.pause_remaining_secs()
    }))
}

#[derive(Deserialize)]
struct SortQueueBody {
    sort: String,
    #[serde(default)]
    desc: bool,
}

async fn queue_sort(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<SortQueueBody>,
) -> impl IntoResponse {
    match mgr.sort_queue(&body.sort, body.desc) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct SeasonOrderBody {
    enabled: bool,
}

async fn queue_set_season_order(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<SeasonOrderBody>,
) -> impl IntoResponse {
    match mgr.update_config(|c| {
        c.engine.prioritize_episodes_by_season_order = body.enabled;
        Ok(())
    }) {
        Ok(cfg) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "enabled": cfg.engine.prioritize_episodes_by_season_order
            })),
        ),
        Err(e) => err_resp(e),
    }
}

async fn queue_resume_all(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    mgr.set_paused(false);
    Json(json!({ "paused": false }))
}

async fn postproc_pause(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    mgr.set_postproc_paused(true);
    Json(json!({ "postproc_paused": true }))
}

async fn postproc_resume(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    mgr.set_postproc_paused(false);
    Json(json!({ "postproc_paused": false }))
}

#[derive(Deserialize)]
struct ReorderBody {
    ids: Vec<String>,
}

async fn queue_reorder(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<ReorderBody>,
) -> impl IntoResponse {
    match mgr.reorder_jobs(&body.ids) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct SpeedLimitBody {
    kbps: Option<u64>,
    percent: Option<u8>,
}

async fn queue_speedlimit(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<SpeedLimitBody>,
) -> impl IntoResponse {
    if let Some(kbps) = body.kbps {
        if let Err(e) = mgr.set_speed_limit_kbps(kbps) {
            return err_resp(e);
        }
    }
    if let Some(pct) = body.percent {
        if let Err(e) = mgr.set_speed_limit_percent(pct) {
            return err_resp(e);
        }
    }
    (
        StatusCode::OK,
        Json(json!({
            "speed_limit_kbps": mgr.current_speed_limit_kbps(),
            "speed_limit_percent": mgr.config_snapshot().engine.speed_limit_percent
        })),
    )
}

async fn queue_get(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match mgr.get_job_view(&id) {
        Ok(Some(v)) => (StatusCode::OK, Json(json!(v))),
        Ok(None) => err_resp(VeloError::NotFound(id)),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct PatchJobBody {
    name: Option<String>,
    category: Option<String>,
    priority: Option<i32>,
    pp_option: Option<i32>,
    script: Option<String>,
    password: Option<String>,
    tags: Option<Vec<String>>,
    direct_unpack: Option<bool>,
}

async fn queue_patch(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
    Json(body): Json<PatchJobBody>,
) -> impl IntoResponse {
    match mgr.mutate_job(&id, |j| {
        if let Some(ref n) = body.name {
            if !n.trim().is_empty() {
                j.name = n.trim().to_string();
            }
        }
        if let Some(ref c) = body.category {
            j.category = c.clone();
        }
        if let Some(p) = body.priority {
            j.priority = p;
        }
        if let Some(pp) = body.pp_option {
            j.pp_option = pp;
        }
        if let Some(ref s) = body.script {
            j.script = if s.is_empty() || s == "None" {
                None
            } else {
                Some(s.clone())
            };
        }
        if let Some(ref pw) = body.password {
            j.password = if pw.is_empty() {
                None
            } else {
                Some(pw.clone())
            };
        }
        if let Some(ref tags) = body.tags {
            j.tags = tags.clone();
        }
        if let Some(du) = body.direct_unpack {
            j.direct_unpack = du;
        }
    }) {
        Ok(view) => (StatusCode::OK, Json(json!(view))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct DeleteQuery {
    delete_files: Option<bool>,
}

async fn queue_delete(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> impl IntoResponse {
    match mgr.delete_job(&id, q.delete_files.unwrap_or(true)) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

async fn queue_pause_one(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match mgr.pause_job(&id) {
        Ok(v) => (StatusCode::OK, Json(json!(v))),
        Err(e) => err_resp(e),
    }
}

async fn queue_resume_one(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match mgr.resume_job(&id) {
        Ok(v) => (StatusCode::OK, Json(json!(v))),
        Err(e) => err_resp(e),
    }
}

async fn queue_files(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match mgr.list_job_files(&id) {
        Ok(files) => (StatusCode::OK, Json(json!(files))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct FilePatchBody {
    paused: bool,
}

async fn queue_file_patch(
    State(mgr): State<Arc<DownloadManager>>,
    Path((id, file_id)): Path<(String, i64)>,
    Json(body): Json<FilePatchBody>,
) -> impl IntoResponse {
    match mgr.set_file_paused(&id, file_id, body.paused) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

async fn queue_file_delete(
    State(mgr): State<Arc<DownloadManager>>,
    Path((id, file_id)): Path<(String, i64)>,
) -> impl IntoResponse {
    match mgr.delete_job_file(&id, file_id) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct HistoryQuery {
    start: Option<usize>,
    limit: Option<usize>,
    category: Option<String>,
    search: Option<String>,
    failed_only: Option<bool>,
    include_archived: Option<bool>,
}

async fn history_list(
    State(mgr): State<Arc<DownloadManager>>,
    Query(q): Query<HistoryQuery>,
) -> impl IntoResponse {
    match mgr.list_history(
        q.start.unwrap_or(0),
        q.limit.unwrap_or(50).min(500),
        q.category.as_deref(),
        q.search.as_deref(),
        q.failed_only.unwrap_or(false),
        q.include_archived.unwrap_or(true),
    ) {
        Ok((items, total)) => (StatusCode::OK, Json(json!({ "items": items, "total": total }))),
        Err(e) => err_resp(e),
    }
}

async fn history_get(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match mgr.get_history(&id) {
        Ok(Some(rec)) => (StatusCode::OK, Json(json!(rec))),
        Ok(None) => err_resp(VeloError::NotFound(id)),
        Err(e) => err_resp(e),
    }
}

async fn history_delete(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> impl IntoResponse {
    match mgr.delete_history(&id, q.delete_files.unwrap_or(false)) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct RetryBody {
    password: Option<String>,
}

async fn history_retry(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
    body: Option<Json<RetryBody>>,
) -> impl IntoResponse {
    let pw = body.and_then(|b| b.0.password).filter(|s| !s.is_empty());
    match mgr.retry_history(&id, pw).await {
        Ok(job) => (StatusCode::CREATED, Json(json!(job))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct PurgeBody {
    failed_only: Option<bool>,
}

async fn history_purge(
    State(mgr): State<Arc<DownloadManager>>,
    body: Option<Json<PurgeBody>>,
) -> impl IntoResponse {
    let failed = body.and_then(|b| b.0.failed_only).unwrap_or(false);
    match mgr.purge_history(failed) {
        Ok(removed) => (StatusCode::OK, Json(json!({ "removed": removed }))),
        Err(e) => err_resp(e),
    }
}

async fn history_retry_all(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    let retried = mgr.retry_all_failed().await;
    Json(json!({ "retried": retried }))
}

async fn history_mark_completed(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match mgr.mark_history_completed(&id) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

async fn servers_list(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    let configs = mgr.config_snapshot().redacted().servers;
    let stats = mgr.server_stats();
    Json(json!({ "configs": configs, "stats": stats }))
}

#[derive(Deserialize)]
struct AnalyticsQuery {
    days: Option<u32>,
}

async fn servers_analytics(
    State(mgr): State<Arc<DownloadManager>>,
    Query(q): Query<AnalyticsQuery>,
) -> impl IntoResponse {
    Json(mgr.server_analytics(q.days.unwrap_or(30)))
}

async fn servers_create(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut srv): Json<ServerConfig>,
) -> impl IntoResponse {
    if srv.id.trim().is_empty() {
        srv.id = uuid::Uuid::new_v4().to_string();
    }
    let created_id = srv.id.clone();
    match mgr.update_config(|c| {
        c.servers.push(srv);
        Ok(())
    }) {
        Ok(cfg) => {
            let saved = cfg
                .redacted()
                .servers
                .into_iter()
                .find(|s| s.id == created_id);
            (StatusCode::CREATED, Json(json!(saved)))
        }
        Err(e) => err_resp(e),
    }
}

async fn servers_update(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
    Json(mut srv): Json<ServerConfig>,
) -> impl IntoResponse {
    srv.id = id.clone();
    match mgr.update_config(|c| {
        let Some(existing) = c.servers.iter_mut().find(|s| s.id == id) else {
            return Err(VeloError::NotFound(id.clone()));
        };
        // Preserve existing password if client sent the redacted placeholder
        if srv.password == "••••••••" {
            srv.password = existing.password.clone();
        }
        *existing = srv;
        Ok(())
    }) {
        Ok(cfg) => {
            let saved = cfg.redacted().servers.into_iter().find(|s| s.id == id);
            (StatusCode::OK, Json(json!(saved)))
        }
        Err(e) => err_resp(e),
    }
}

async fn servers_delete(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match mgr.update_config(|c| {
        c.servers.retain(|s| s.id != id);
        Ok(())
    }) {
        Ok(_) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

async fn servers_test(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut srv): Json<ServerConfig>,
) -> impl IntoResponse {
    if srv.password == "••••••••" {
        if let Some(existing) = mgr
            .config_snapshot()
            .servers
            .into_iter()
            .find(|s| s.id == srv.id)
        {
            srv.password = existing.password;
        }
    }
    Json(mgr.test_server(&srv).await)
}

async fn servers_reset_circuit(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    mgr.reset_server_circuit(&id);
    Json(json!({ "ok": true }))
}

async fn categories_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.config_snapshot().categories)
}

async fn categories_put(
    State(mgr): State<Arc<DownloadManager>>,
    Json(cats): Json<Vec<CategoryConfig>>,
) -> impl IntoResponse {
    match mgr.update_config(|c| {
        c.categories = cats;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.categories))),
        Err(e) => err_resp(e),
    }
}

async fn rules_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.config_snapshot().rules)
}

async fn rules_put(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut rules): Json<Vec<RuleConfig>>,
) -> impl IntoResponse {
    for (i, r) in rules.iter_mut().enumerate() {
        r.order = i as i32;
        if r.id.trim().is_empty() {
            r.id = uuid::Uuid::new_v4().to_string();
        }
    }
    match mgr.update_config(|c| {
        c.rules = rules;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.rules))),
        Err(e) => err_resp(e),
    }
}

async fn rules_test(
    State(mgr): State<Arc<DownloadManager>>,
    Json(ctx): Json<RuleEvalContext>,
) -> impl IntoResponse {
    Json(mgr.dry_run_rules(&ctx))
}

async fn sorters_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.config_snapshot().sorters)
}

async fn sorters_put(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut sorters): Json<Vec<SorterConfig>>,
) -> impl IntoResponse {
    for (i, s) in sorters.iter_mut().enumerate() {
        s.order = i as i32;
        if s.id.trim().is_empty() {
            s.id = uuid::Uuid::new_v4().to_string();
        }
    }
    match mgr.update_config(|c| {
        c.sorters = sorters;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.sorters))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct SorterPreviewBody {
    release_name: String,
    category: Option<String>,
    ext: Option<String>,
    sorter: Option<SorterConfig>,
}

async fn sorters_preview(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<SorterPreviewBody>,
) -> impl IntoResponse {
    let sorters = mgr.config_snapshot().sorters;
    let cat = body.category.as_deref().unwrap_or("default");
    let ext = body.ext.as_deref().unwrap_or("mkv");
    Json(sorter::preview_sorter(
        &sorters,
        &body.release_name,
        cat,
        ext,
        body.sorter.as_ref(),
    ))
}

async fn rss_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(json!({
        "feeds": mgr.config_snapshot().rss_feeds,
        "statuses": mgr.rss_statuses()
    }))
}

async fn rss_put(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut feeds): Json<Vec<RssFeedConfig>>,
) -> impl IntoResponse {
    for f in &mut feeds {
        if f.id.trim().is_empty() {
            f.id = uuid::Uuid::new_v4().to_string();
        }
    }
    match mgr.update_config(|c| {
        c.rss_feeds = feeds;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.rss_feeds))),
        Err(e) => err_resp(e),
    }
}

async fn rss_poll(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match mgr.poll_rss_feed(&id).await {
        Ok((found, enqueued)) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "items_found": found, "enqueued": enqueued })),
        ),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "ok": false, "error": e }))),
    }
}

async fn rss_preview(
    State(mgr): State<Arc<DownloadManager>>,
    Json(feed): Json<RssFeedConfig>,
) -> impl IntoResponse {
    match mgr.preview_rss_feed(&feed).await {
        Ok(items) => (StatusCode::OK, Json(json!({ "items": items }))),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))),
    }
}

async fn schedules_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.config_snapshot().schedules)
}

async fn schedules_put(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut rules): Json<Vec<ScheduleRuleConfig>>,
) -> impl IntoResponse {
    for r in &mut rules {
        if r.id.trim().is_empty() {
            r.id = uuid::Uuid::new_v4().to_string();
        }
    }
    match mgr.update_config(|c| {
        c.schedules = rules;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.schedules))),
        Err(e) => err_resp(e),
    }
}

async fn webhooks_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.config_snapshot().webhooks)
}

async fn webhooks_put(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut hooks): Json<Vec<WebhookConfig>>,
) -> impl IntoResponse {
    for h in &mut hooks {
        if h.id.trim().is_empty() {
            h.id = uuid::Uuid::new_v4().to_string();
        }
    }
    match mgr.update_config(|c| {
        c.webhooks = hooks;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.webhooks))),
        Err(e) => err_resp(e),
    }
}

async fn webhooks_test(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match mgr.test_webhook(&id).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "ok": false, "error": e }))),
    }
}

async fn watched_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.config_snapshot().watched_folders)
}

async fn watched_put(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut folders): Json<Vec<WatchedFolderConfig>>,
) -> impl IntoResponse {
    for f in &mut folders {
        if f.id.trim().is_empty() {
            f.id = uuid::Uuid::new_v4().to_string();
        }
    }
    match mgr.update_config(|c| {
        c.watched_folders = folders;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.watched_folders))),
        Err(e) => err_resp(e),
    }
}

async fn instances_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.config_snapshot().redacted().instances)
}

async fn instances_put(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut instances): Json<Vec<SiblingInstanceConfig>>,
) -> impl IntoResponse {
    match mgr.update_config(|c| {
        for inst in &mut instances {
            if inst.id.trim().is_empty() {
                inst.id = uuid::Uuid::new_v4().to_string();
            }
            // Preserve existing secret API key if caller sent the redacted placeholder
            if inst.api_key == "••••••••" {
                if let Some(ex) = c.instances.iter().find(|x| x.id == inst.id) {
                    inst.api_key = ex.api_key.clone();
                } else {
                    inst.api_key.clear();
                }
            }
            inst.url = inst.url.trim().trim_end_matches('/').to_string();
            inst.web_url = inst.web_url.trim().trim_end_matches('/').to_string();
        }
        c.instances = instances;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.redacted().instances))),
        Err(e) => err_resp(e),
    }
}

async fn instances_status(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(fleet::fleet_status(&mgr).await)
}

#[derive(Deserialize)]
struct FleetOverviewQuery {
    history_limit: Option<usize>,
}

async fn instances_overview(
    State(mgr): State<Arc<DownloadManager>>,
    Query(q): Query<FleetOverviewQuery>,
) -> impl IntoResponse {
    Json(fleet::fleet_overview(&mgr, q.history_limit.unwrap_or(25)).await)
}

async fn instances_pause_all(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(fleet::fleet_set_paused_all(&mgr, true).await)
}

async fn instances_resume_all(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(fleet::fleet_set_paused_all(&mgr, false).await)
}

async fn instances_proxy(
    State(mgr): State<Arc<DownloadManager>>,
    Path((id, rest)): Path<(String, String)>,
    req: Request,
) -> Response {
    fleet::proxy_to_sibling(&mgr, &id, &rest, req).await
}

async fn instances_test(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut inst): Json<SiblingInstanceConfig>,
) -> impl IntoResponse {
    if inst.api_key == "••••••••" {
        if let Some(ex) = mgr
            .config_snapshot()
            .instances
            .into_iter()
            .find(|x| x.id == inst.id)
        {
            inst.api_key = ex.api_key;
        } else {
            inst.api_key.clear();
        }
    }
    Json(fleet::probe_instance(&inst).await)
}

async fn instances_check_updates(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(fleet::fleet_check_updates(&mgr).await)
}

async fn instances_update_all(
    State(mgr): State<Arc<DownloadManager>>,
    body: Option<Json<ApplyUpdateBody>>,
) -> impl IntoResponse {
    let wait_for_idle = body.map(|b| b.0.wait_for_idle).unwrap_or(true);
    Json(fleet::fleet_update_all(&mgr, wait_for_idle).await)
}

async fn config_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.config_snapshot().redacted())
}

#[derive(Deserialize)]
struct ConfigPatchBody {
    http: Option<HttpConfig>,
    paths: Option<PathsConfig>,
    engine: Option<EngineConfig>,
    tools: Option<ToolsConfig>,
    updates: Option<UpdateConfig>,
}

async fn config_patch(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<ConfigPatchBody>,
) -> impl IntoResponse {
    match mgr.update_config(|c| {
        if let Some(mut h) = body.http {
            // Preserve redacted secret fields if caller sent placeholders back
            if h.session_secret == "••••••••" || h.session_secret.is_empty() {
                h.session_secret = c.http.session_secret.clone();
            }
            if h.auth_password_hash == "••••••••" {
                h.auth_password_hash = c.http.auth_password_hash.clone();
            }
            c.http = h;
        }
        if let Some(p) = body.paths {
            c.paths = p;
        }
        if let Some(e) = body.engine {
            c.engine = e;
        }
        if let Some(t) = body.tools {
            c.tools = t;
        }
        if let Some(mut u) = body.updates {
            u.check_interval_hours = u.check_interval_hours.clamp(1, 168);
            c.updates = u;
        }
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.redacted()))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct RotateBody {
    which: Option<String>,
}

async fn config_rotate_keys(
    State(mgr): State<Arc<DownloadManager>>,
    body: Option<Json<RotateBody>>,
) -> impl IntoResponse {
    let which = body
        .and_then(|b| b.0.which)
        .unwrap_or_else(|| "both".into());
    match mgr.update_config(|c| {
        if which == "api" || which == "both" {
            c.http.api_key = generate_api_key();
        }
        if which == "nzb" || which == "both" {
            c.http.nzb_key = generate_api_key();
        }
        Ok(())
    }) {
        Ok(cfg) => (
            StatusCode::OK,
            Json(json!({ "api_key": cfg.http.api_key, "nzb_key": cfg.http.nzb_key })),
        ),
        Err(e) => err_resp(e),
    }
}

async fn config_export(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    let cfg = mgr.config_snapshot();
    match toml::to_string_pretty(&cfg) {
        Ok(s) => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/toml; charset=utf-8")],
            s,
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ImportBody {
    toml: String,
}

async fn config_import(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<ImportBody>,
) -> impl IntoResponse {
    let parsed: AppConfig = match toml::from_str(&body.toml) {
        Ok(c) => c,
        Err(e) => return err_resp(VeloError::Config(format!("invalid TOML: {e}"))),
    };
    match mgr.update_config(|c| {
        *c = parsed;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(json!(cfg.redacted()))),
        Err(e) => err_resp(e),
    }
}

#[derive(Deserialize)]
struct SabImportBody {
    ini: String,
    #[serde(default)]
    options: SabImportOptions,
}

async fn config_import_sabnzbd(
    State(mgr): State<Arc<DownloadManager>>,
    Json(body): Json<SabImportBody>,
) -> impl IntoResponse {
    match mgr.import_sabnzbd_ini(&body.ini, &body.options) {
        Ok(report) => (
            StatusCode::OK,
            Json(json!({
                "report": report,
                "config": mgr.config_snapshot().redacted()
            })),
        ),
        Err(e) => err_resp(e),
    }
}

async fn ui_get(State(mgr): State<Arc<DownloadManager>>) -> impl IntoResponse {
    Json(mgr.config_snapshot().ui)
}

async fn ui_put(
    State(mgr): State<Arc<DownloadManager>>,
    Json(mut ui): Json<Value>,
) -> impl IntoResponse {
    if let Some(obj) = ui.as_object_mut() {
        if let Some(raw) = obj
            .get("tabTitle")
            .or_else(|| obj.get("tab_title"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
        {
            obj.insert(
                "tabTitle".to_string(),
                Value::String(velonzb_core::config::sanitize_tab_title(&raw)),
            );
            obj.remove("tab_title");
        }
    }
    match mgr.update_config(|c| {
        c.ui = ui;
        Ok(())
    }) {
        Ok(cfg) => (StatusCode::OK, Json(cfg.ui)),
        Err(e) => err_resp(e),
    }
}
