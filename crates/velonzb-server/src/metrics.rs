use crate::auth_util;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::fmt::Write;
use std::sync::Arc;
use velonzb_core::yenc;
use velonzb_engine::DownloadManager;

#[derive(Deserialize)]
pub struct MetricsQuery {
    pub apikey: Option<String>,
}

/// Prometheus text exposition endpoint (`GET /metrics`).
pub async fn prometheus_metrics(
    State(mgr): State<Arc<DownloadManager>>,
    headers: HeaderMap,
    Query(q): Query<MetricsQuery>,
) -> Response {
    let cfg = mgr.config_snapshot();
    if !cfg.http.metrics_enabled {
        return (StatusCode::NOT_FOUND, "Prometheus metrics disabled").into_response();
    }
    if cfg.http.metrics_require_auth
        && auth_util::resolve_identity(&headers, q.apikey.as_deref(), &cfg.http).is_none()
    {
        return (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    }

    let snap = mgr.telemetry().latest();
    let servers = mgr.server_stats();
    let (day, week, month, all_time) = mgr.history_totals();
    let (hist_ok, hist_fail) = mgr.history_status_counts();
    let backend = yenc::active_backend_name(cfg.engine.simd_yenc);

    let mut out = String::with_capacity(4096);
    let _ = writeln!(out, "# HELP velonzb_info Static build and runtime metadata.");
    let _ = writeln!(out, "# TYPE velonzb_info gauge");
    let _ = writeln!(
        out,
        "velonzb_info{{version=\"{}\",os=\"{}\",arch=\"{}\",yenc_backend=\"{}\"}} 1",
        esc(env!("CARGO_PKG_VERSION")),
        esc(std::env::consts::OS),
        esc(std::env::consts::ARCH),
        esc(backend),
    );

    let _ = writeln!(out, "# HELP velonzb_uptime_seconds Process uptime in seconds.");
    let _ = writeln!(out, "# TYPE velonzb_uptime_seconds counter");
    let _ = writeln!(out, "velonzb_uptime_seconds {}", mgr.uptime_secs());

    let _ = writeln!(out, "# HELP velonzb_paused Whether the global download queue is paused (1=yes).");
    let _ = writeln!(out, "# TYPE velonzb_paused gauge");
    let _ = writeln!(out, "velonzb_paused {}", if mgr.is_paused() { 1 } else { 0 });

    let _ = writeln!(out, "# HELP velonzb_postproc_paused Whether post-processing is paused (1=yes).");
    let _ = writeln!(out, "# TYPE velonzb_postproc_paused gauge");
    let _ = writeln!(
        out,
        "velonzb_postproc_paused {}",
        if mgr.is_postproc_paused() { 1 } else { 0 }
    );

    let speed_bps = snap.as_ref().map(|s| s.speed_bps).unwrap_or(0);
    let limit_bps = mgr.current_speed_limit_kbps().saturating_mul(1024);
    let art_s = snap.as_ref().map(|s| s.articles_per_sec).unwrap_or(0.0);
    let active_conn = snap.as_ref().map(|s| s.active_connections).unwrap_or(0);
    let total_conn = snap.as_ref().map(|s| s.total_connections).unwrap_or(0);
    let cache_used = snap.as_ref().map(|s| s.cache_used_bytes).unwrap_or(0);
    let cache_lim = snap.as_ref().map(|s| s.cache_limit_bytes).unwrap_or(0);
    let cache_flush = snap.as_ref().map(|s| s.cache_flushes_total).unwrap_or(0);
    let disk_bps = snap.as_ref().map(|s| s.disk_write_bps).unwrap_or(0);
    let cpu = snap.as_ref().map(|s| s.cpu_percent).unwrap_or(0.0);
    let rss = snap.as_ref().map(|s| s.memory_rss_bytes).unwrap_or(0);
    let inc_free = snap.as_ref().map(|s| s.incomplete_free_bytes).unwrap_or(0);
    let inc_tot = snap.as_ref().map(|s| s.incomplete_total_bytes).unwrap_or(0);
    let cmp_free = snap.as_ref().map(|s| s.complete_free_bytes).unwrap_or(0);
    let cmp_tot = snap.as_ref().map(|s| s.complete_total_bytes).unwrap_or(0);
    let q_cnt = snap.as_ref().map(|s| s.queue_count).unwrap_or(0);
    let q_rem = snap.as_ref().map(|s| s.queue_remaining_bytes).unwrap_or(0);
    let du_act = snap.as_ref().map(|s| s.active_direct_unpacks).unwrap_or(0);
    let pp_act = snap.as_ref().map(|s| s.active_postprocs).unwrap_or(0);

    gauge(&mut out, "velonzb_speed_bytes_per_second", "Current download throughput in bytes/s.", speed_bps);
    gauge(&mut out, "velonzb_speed_limit_bytes_per_second", "Effective speed limit in bytes/s (0=unlimited).", limit_bps);
    gauge(&mut out, "velonzb_articles_per_second", "Current decoded articles per second.", art_s);
    gauge(&mut out, "velonzb_connections_active", "Active NNTP connections across all servers.", active_conn);
    gauge(&mut out, "velonzb_connections_total", "Total configured enabled NNTP connection slots.", total_conn);
    gauge(&mut out, "velonzb_article_cache_used_bytes", "Current RAM article write cache usage in bytes.", cache_used);
    gauge(&mut out, "velonzb_article_cache_limit_bytes", "Configured RAM article write cache cap in bytes.", cache_lim);
    let _ = writeln!(out, "# HELP velonzb_article_cache_flushes_total Total coalesced cache flushes to disk.");
    let _ = writeln!(out, "# TYPE velonzb_article_cache_flushes_total counter");
    let _ = writeln!(out, "velonzb_article_cache_flushes_total {cache_flush}");
    gauge(&mut out, "velonzb_disk_write_bytes_per_second", "Current sequential disk write throughput in bytes/s.", disk_bps);
    gauge(&mut out, "velonzb_cpu_percent", "Host global CPU usage percent.", cpu);
    gauge(&mut out, "velonzb_memory_rss_bytes", "VeloNZB process resident memory in bytes.", rss);
    gauge(&mut out, "velonzb_queue_jobs", "Number of jobs currently in the queue.", q_cnt);
    gauge(&mut out, "velonzb_queue_remaining_bytes", "Remaining non-held bytes in the queue.", q_rem);
    gauge(&mut out, "velonzb_direct_unpack_active", "Active Direct-Unpack workers.", du_act);
    gauge(&mut out, "velonzb_postproc_active", "Active post-processing workers.", pp_act);

    let _ = writeln!(out, "# HELP velonzb_disk_free_bytes Available disk bytes per volume.");
    let _ = writeln!(out, "# TYPE velonzb_disk_free_bytes gauge");
    let _ = writeln!(out, "velonzb_disk_free_bytes{{volume=\"incomplete\"}} {inc_free}");
    let _ = writeln!(out, "velonzb_disk_free_bytes{{volume=\"complete\"}} {cmp_free}");
    let _ = writeln!(out, "# HELP velonzb_disk_total_bytes Total disk bytes per volume.");
    let _ = writeln!(out, "# TYPE velonzb_disk_total_bytes gauge");
    let _ = writeln!(out, "velonzb_disk_total_bytes{{volume=\"incomplete\"}} {inc_tot}");
    let _ = writeln!(out, "velonzb_disk_total_bytes{{volume=\"complete\"}} {cmp_tot}");

    let _ = writeln!(out, "# HELP velonzb_history_bytes Downloaded history bytes by rolling window.");
    let _ = writeln!(out, "# TYPE velonzb_history_bytes gauge");
    let _ = writeln!(out, "velonzb_history_bytes{{window=\"day\"}} {day}");
    let _ = writeln!(out, "velonzb_history_bytes{{window=\"week\"}} {week}");
    let _ = writeln!(out, "velonzb_history_bytes{{window=\"month\"}} {month}");
    let _ = writeln!(out, "velonzb_history_bytes{{window=\"all_time\"}} {all_time}");

    let _ = writeln!(out, "# HELP velonzb_history_jobs_total History job counts by terminal status.");
    let _ = writeln!(out, "# TYPE velonzb_history_jobs_total gauge");
    let _ = writeln!(out, "velonzb_history_jobs_total{{status=\"completed\"}} {hist_ok}");
    let _ = writeln!(out, "velonzb_history_jobs_total{{status=\"failed\"}} {hist_fail}");

    if !servers.is_empty() {
        let _ = writeln!(out, "# HELP velonzb_server_speed_bytes_per_second Live throughput per NNTP server.");
        let _ = writeln!(out, "# TYPE velonzb_server_speed_bytes_per_second gauge");
        for s in &servers {
            let lbl = srv_lbl(s);
            let _ = writeln!(out, "velonzb_server_speed_bytes_per_second{{{lbl}}} {}", s.current_bps);
        }
        let _ = writeln!(out, "# HELP velonzb_server_latency_ms EWMA article latency per server in ms.");
        let _ = writeln!(out, "# TYPE velonzb_server_latency_ms gauge");
        for s in &servers {
            let lbl = srv_lbl(s);
            let _ = writeln!(out, "velonzb_server_latency_ms{{{lbl}}} {:.2}", s.ewma_latency_ms);
        }
        let _ = writeln!(out, "# HELP velonzb_server_connections_active Active connections per server.");
        let _ = writeln!(out, "# TYPE velonzb_server_connections_active gauge");
        for s in &servers {
            let lbl = srv_lbl(s);
            let _ = writeln!(out, "velonzb_server_connections_active{{{lbl}}} {}", s.active_connections);
        }
        let _ = writeln!(out, "# HELP velonzb_server_connections_max Configured max connections per server.");
        let _ = writeln!(out, "# TYPE velonzb_server_connections_max gauge");
        for s in &servers {
            let lbl = srv_lbl(s);
            let _ = writeln!(out, "velonzb_server_connections_max{{{lbl}}} {}", s.max_connections);
        }
        let _ = writeln!(out, "# HELP velonzb_server_health_score Computed server health score (0-100).");
        let _ = writeln!(out, "# TYPE velonzb_server_health_score gauge");
        for s in &servers {
            let lbl = srv_lbl(s);
            let _ = writeln!(out, "velonzb_server_health_score{{{lbl}}} {:.1}", s.health_score);
        }
        let _ = writeln!(out, "# HELP velonzb_server_circuit_open Whether circuit breaker is open (1=open).");
        let _ = writeln!(out, "# TYPE velonzb_server_circuit_open gauge");
        for s in &servers {
            let lbl = srv_lbl(s);
            let _ = writeln!(out, "velonzb_server_circuit_open{{{lbl}}} {}", if s.circuit_open { 1 } else { 0 });
        }
        let _ = writeln!(out, "# HELP velonzb_server_bytes Downloaded bytes per server and window.");
        let _ = writeln!(out, "# TYPE velonzb_server_bytes gauge");
        for s in &servers {
            let lbl = srv_lbl(s);
            let _ = writeln!(out, "velonzb_server_bytes{{{lbl},window=\"session\"}} {}", s.bytes_session);
            let _ = writeln!(out, "velonzb_server_bytes{{{lbl},window=\"today\"}} {}", s.bytes_today);
            let _ = writeln!(out, "velonzb_server_bytes{{{lbl},window=\"month\"}} {}", s.bytes_month);
        }
        let _ = writeln!(out, "# HELP velonzb_server_articles_total Session articles by outcome.");
        let _ = writeln!(out, "# TYPE velonzb_server_articles_total counter");
        for s in &servers {
            let lbl = srv_lbl(s);
            let _ = writeln!(out, "velonzb_server_articles_total{{{lbl},result=\"ok\"}} {}", s.articles_ok);
            let _ = writeln!(out, "velonzb_server_articles_total{{{lbl},result=\"missing\"}} {}", s.articles_missing);
            let _ = writeln!(out, "velonzb_server_articles_total{{{lbl},result=\"failed\"}} {}", s.articles_failed);
        }
    }

    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        out,
    )
        .into_response()
}

fn gauge<V: std::fmt::Display>(out: &mut String, name: &str, help: &str, val: V) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} gauge");
    let _ = writeln!(out, "{name} {val}");
}

fn srv_lbl(s: &velonzb_core::models::ServerRuntimeStats) -> String {
    format!(
        "id=\"{}\",name=\"{}\",host=\"{}\",backup=\"{}\"",
        esc(&s.id),
        esc(&s.name),
        esc(&s.host),
        s.backup
    )
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out
}
